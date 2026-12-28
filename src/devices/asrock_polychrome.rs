use crate::config::{AppConfig, Rgb};
use crate::devices::{DeviceDescriptor, RgbDevice, ZoneInfo};
use hidapi::{HidApi, HidDevice};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const ASROCK_VID: u16 = 0x26CE;
pub const ASROCK_PID: u16 = 0x01A2;

const CMD_SET_ZONE: u8 = 0x10;
const CMD_READ_HEADER: u8 = 0x14;
const CMD_WRITE_HEADER: u8 = 0x15;
const CMD_COMMIT: u8 = 0x12;

const CFG_LEDCOUNT: u8 = 0x02;
const CFG_RGSWAP: u8 = 0x03;
const ZONE_UNAVAILABLE: u8 = 0x1E;

const REPLY_TIMEOUT_MS: i32 = 300;
const CONFIG_READ_ATTEMPTS: usize = 3;

const MODE_DIRECT_INIT_CHUNK: u8 = 0xE3;
const MODE_DIRECT_CONT_CHUNK: u8 = 0xE4;
const MODE_STATIC: u8 = 0x01;
const MODE_OFF: u8 = 0x00;

const ZONE_NAMES: [&str; 8] = [
    "RGB LED 1 Header",
    "RGB LED 2 Header",
    "Addressable Header 1",
    "Addressable Header 2",
    "PCH",
    "IO Cover",
    "PCB",
    "Addressable Header 3 / Audio",
];

#[derive(Debug, Clone)]
struct PolychromeZone {
    zone_type: u8,
    name: String,
    led_count: usize,
    leds_max: usize,
    addressable: bool,
    rgswap: bool,
}

pub struct AsrockPolychromeUsb {
    dev: HidDevice,
    id: String,
    name: String,
    config_table: [u8; 10],
    zones: Vec<PolychromeZone>,
    direct_mode_active: bool,
}

/// Opens every Polychrome controller. Problems are returned as messages for the engine log.
pub fn discover(api: &HidApi) -> (Vec<AsrockPolychromeUsb>, Vec<String>) {
    let mut found = Vec::new();
    let mut warnings = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();

    for info in api.device_list() {
        if info.vendor_id() != ASROCK_VID || info.product_id() != ASROCK_PID {
            continue;
        }
        let path_str = info.path().to_string_lossy().to_string();
        if !seen_paths.insert(path_str.clone()) {
            continue;
        }
        let hid_product = info.product_string().unwrap_or("").trim().to_string();
        let display_name =
            if hid_product.is_empty() || hid_product.eq_ignore_ascii_case("LED Controller") {
                "ASRock Polychrome USB".to_string()
            } else {
                format!("ASRock {hid_product}")
            };
        match info.open_device(api) {
            Ok(dev) => match AsrockPolychromeUsb::init(dev, path_str, display_name) {
                Ok(ctrl) => {
                    warnings.extend(ctrl.skipped_zone_warnings());
                    found.push(ctrl);
                }
                Err(e) => warnings.push(format!("ASRock Polychrome init failed: {e}")),
            },
            Err(e) => warnings.push(format!(
                "Could not open ASRock Polychrome USB (is OpenRGB or Polychrome Sync open?): {e}"
            )),
        }
    }

    (found, warnings)
}

/// The app clears the controller's RG-swap mask while streaming, so on later scans the
/// controller reports 0 instead of the board's real setting. Remember the last real one.
fn remembered_rgswap(path: &Path, id: &str, reported: u8) -> u8 {
    let mut masks: BTreeMap<String, u8> = fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    if reported == 0 {
        return masks.get(id).copied().unwrap_or(0);
    }
    if masks.insert(id.to_string(), reported) != Some(reported) {
        if let Ok(json) = serde_json::to_string_pretty(&masks) {
            if let Err(e) = fs::write(path, json) {
                log::warn!("Could not save ASRock RG-swap setting: {e}");
            }
        }
    }
    reported
}

/// ASRock Polychrome USB echoes the requested config table ID in `resp[3]`
/// (for example `[00, 00, 00, 02, ...]`). Reject mismatched/interleaved replies
/// so another process or late direct-mode packet cannot produce bogus 0-LED zones.
fn validate_header_reply(cfg: u8, resp: &[u8; 64]) -> Result<(), String> {
    if resp[3] != cfg {
        return Err(format!(
            "ASRock header reply mismatch (expected cfg 0x{cfg:02X}, got 0x{:02X})",
            resp[3]
        ));
    }
    Ok(())
}

/// LED count to store for a requested size. The controller uses 30 for "no such zone", so a
/// 30-LED strip is driven as 31; the extra LED does not exist and is harmless.
fn storable_led_count(requested: usize) -> u8 {
    match requested.min(100) as u8 {
        ZONE_UNAVAILABLE => ZONE_UNAVAILABLE + 1,
        n => n,
    }
}

impl AsrockPolychromeUsb {
    fn init(dev: HidDevice, path: String, name: String) -> Result<Self, String> {
        let mut ctrl = Self {
            dev,
            id: format!("asrock_usb:{}", path.chars().rev().take(12).collect::<String>()),
            name,
            config_table: [0u8; 10],
            zones: Vec::new(),
            direct_mode_active: false,
        };
        let mut read = ctrl.read_config_tables();
        for _ in 1..CONFIG_READ_ATTEMPTS {
            if read.is_ok() {
                break;
            }
            read = ctrl.read_config_tables();
        }
        read?;
        let state_file = AppConfig::config_path().with_file_name("asrock_rgswap.json");
        ctrl.config_table[8] = remembered_rgswap(&state_file, &ctrl.id, ctrl.config_table[8]);
        ctrl.build_zones();
        Ok(ctrl)
    }

    /// Headers the controller calls available but whose LED count reads as "no such zone".
    fn skipped_zone_warnings(&self) -> Vec<String> {
        [2usize, 3, 7]
            .into_iter()
            .filter(|&z| {
                self.config_table[z] == ZONE_UNAVAILABLE && (self.config_table[9] >> z) & 1 != 0
            })
            .map(|z| {
                format!(
                    "{} skipped: its LED count is 30, which the controller also uses for \"not present\"",
                    ZONE_NAMES[z]
                )
            })
            .collect()
    }

    fn xfer(&self, packet: &[u8; 65]) -> Result<[u8; 64], String> {
        let mut resp = [0u8; 64];
        // Discard late replies to earlier requests so they are not taken for this one's.
        while self
            .dev
            .read_timeout(&mut resp, 0)
            .map_err(|e| format!("HID read failed: {e}"))?
            > 0
        {}
        self.dev
            .write(packet)
            .map_err(|e| format!("HID write failed: {e}"))?;
        let n = self
            .dev
            .read_timeout(&mut resp, REPLY_TIMEOUT_MS)
            .map_err(|e| format!("HID read failed: {e}"))?;
        if n == 0 {
            return Err("ASRock controller did not reply".to_string());
        }
        Ok(resp)
    }

    fn read_header(&self, cfg: u8) -> Result<[u8; 64], String> {
        let mut buf = [0u8; 65];
        buf[0x01] = CMD_READ_HEADER;
        buf[0x03] = cfg;
        let resp = self.xfer(&buf)?;
        validate_header_reply(cfg, &resp)?;
        Ok(resp)
    }

    fn write_header(&self, cfg: u8, data: &[u8]) -> Result<(), String> {
        let mut buf = [0u8; 65];
        buf[0x01] = CMD_WRITE_HEADER;
        buf[0x03] = cfg;
        let len = data.len().min(60);
        buf[4..4 + len].copy_from_slice(&data[..len]);
        self.xfer(&buf)?;
        Ok(())
    }

    fn read_config_tables(&mut self) -> Result<(), String> {
        // 1. Max LED counts per zone
        let resp_leds = self.read_header(CFG_LEDCOUNT)?;
        self.config_table[0..8].copy_from_slice(&resp_leds[4..12]);

        // 2. RGSwap bitmask
        let resp_rg = self.read_header(CFG_RGSWAP)?;
        self.config_table[8] = resp_rg[4];

        // 3. Header availability bitmask
        let resp_avail = self.read_header(0x01)?;
        self.config_table[9] = resp_avail[4];

        Ok(())
    }

    fn build_zones(&mut self) {
        self.zones.clear();
        let rgswap_bits = self.config_table[8];
        let avail_bits = self.config_table[9];

        for z in 0..8usize {
            let count = self.config_table[z];
            let available = ((avail_bits >> z) & 1) != 0;
            if count == ZONE_UNAVAILABLE || !available {
                continue;
            }
            let addressable = matches!(z, 2 | 3 | 7);
            let leds_max = if addressable { 100 } else { count as usize };
            let rgswap = ((rgswap_bits >> z) & 1) != 0;

            self.zones.push(PolychromeZone {
                zone_type: z as u8,
                name: ZONE_NAMES[z].to_string(),
                led_count: count as usize,
                leds_max,
                addressable,
                rgswap,
            });
        }
    }

    #[allow(dead_code)]
    pub fn write_static_zone(&self, zone_idx: usize, color: Rgb) -> Result<(), String> {
        let z = self
            .zones
            .get(zone_idx)
            .ok_or_else(|| "Invalid zone index".to_string())?;
        let mut buf = [0u8; 65];
        buf[0x01] = CMD_SET_ZONE;
        buf[0x03] = z.zone_type;
        buf[0x04] = if color == Rgb::BLACK {
            MODE_OFF
        } else {
            MODE_STATIC
        };
        if z.rgswap {
            buf[0x05] = color.r;
            buf[0x06] = color.g;
        } else {
            buf[0x05] = color.g;
            buf[0x06] = color.r;
        }
        buf[0x07] = color.b;
        buf[0x08] = 0xE0;
        buf[0x09] = 0xFF;
        buf[0x10] = 0x00;
        self.xfer(&buf)?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn commit(&self) -> Result<(), String> {
        let mut buf = [0u8; 65];
        buf[0x01] = CMD_COMMIT;
        self.xfer(&buf)?;
        Ok(())
    }
}

impl Drop for AsrockPolychromeUsb {
    fn drop(&mut self) {
        // Restore the controller's hardware RG-swap mask so other tools see the board's real setting.
        if self.direct_mode_active && self.config_table[8] != 0 {
            let _ = self.write_header(CFG_RGSWAP, &[self.config_table[8]]);
        }
    }
}

impl RgbDevice for AsrockPolychromeUsb {
    fn descriptor(&self) -> DeviceDescriptor {
        DeviceDescriptor {
            id: self.id.clone(),
            name: self.name.clone(),
            vendor: "ASRock".to_string(),
            backend: "Native USB HID (26CE:01A2)".to_string(),
            zones: self
                .zones
                .iter()
                .enumerate()
                .map(|(i, z)| ZoneInfo {
                    index: i,
                    name: z.name.clone(),
                    led_count: z.led_count,
                    leds_min: if z.addressable { 0 } else { z.led_count },
                    leds_max: z.leds_max,
                    resizable: z.addressable,
                })
                .collect(),
        }
    }

    fn apply_leds(&mut self, colors: &[Rgb]) -> Result<(), String> {
        if !self.direct_mode_active {
            // OpenRGB disables hardware RG swap during direct mode to prevent flashing;
            // red and green are swapped per zone below instead.
            self.write_header(CFG_RGSWAP, &[0x00])?;
            self.direct_mode_active = true;
        }

        // Pack LEDs across all zones matching OpenRGB's WriteAllZones format
        let mut payload = Vec::new();
        let mut cursor = 0usize;
        let mut max_led_count = 0usize;

        for z in &self.zones {
            for _ in 0..z.led_count {
                let c = colors.get(cursor).copied().unwrap_or(Rgb::BLACK);
                cursor += 1;
                if z.rgswap {
                    payload.push(c.r);
                    payload.push(c.g);
                } else {
                    payload.push(c.g);
                    payload.push(c.r);
                }
                payload.push(c.b);
            }
            max_led_count += z.leds_max;
        }

        let target_len = (max_led_count + 8) * 3;
        if payload.len() < target_len {
            payload.resize(target_len, 0);
        }

        // Send initial chunk (18 LEDs = 54 bytes starting at offset 9)
        let mut buf = [0u8; 65];
        buf[0x01] = CMD_SET_ZONE;
        buf[0x03] = 0xFF;
        buf[0x04] = MODE_DIRECT_INIT_CHUNK;
        buf[0x07] = 0xFF;
        buf[0x40] = 0x65;

        let mut offset = 9usize;
        let mut cap = 54usize;
        let mut idx = 0usize;

        while idx < payload.len() {
            let take = (payload.len() - idx).min(cap);
            buf[offset..offset + take].copy_from_slice(&payload[idx..idx + take]);
            idx += take;

            self.xfer(&buf)?;

            buf.fill(0);
            buf[0x01] = CMD_SET_ZONE;
            buf[0x03] = 0xFF;
            buf[0x04] = MODE_DIRECT_CONT_CHUNK;
            buf[0x40] = 0x65;
            offset = 5;
            cap = 57; // 19 LEDs * 3 bytes
        }

        Ok(())
    }

    fn turn_off(&mut self) -> Result<(), String> {
        // 1. Blank the Direct Mode per-LED buffer so LEDs go dark immediately.
        let total = self.descriptor().total_leds();
        let _ = self.apply_leds(&vec![Rgb::BLACK; total]);

        // 2. Restore hardware RG-swap and switch every zone to hardware MODE_OFF (0x00),
        //    so onboard chipset/PCB LEDs powered by +5VSB stay completely dark during S3/S4/S5
        //    instead of freezing on the last Direct Mode frame or reverting to Rainbow.
        if self.config_table[8] != 0 {
            let _ = self.write_header(CFG_RGSWAP, &[self.config_table[8]]);
        }
        let mut first_err: Option<String> = None;
        for z_idx in 0..self.zones.len() {
            if let Err(e) = self.write_static_zone(z_idx, Rgb::BLACK) {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
        self.direct_mode_active = false;
        match first_err {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    fn resize_zone(&mut self, zone_idx: usize, new_count: usize) -> Result<(), String> {
        let z = self
            .zones
            .get(zone_idx)
            .ok_or_else(|| "Zone index out of range".to_string())?;
        if !z.addressable {
            return Err("This zone has a fixed LED count".to_string());
        }
        let clamped = storable_led_count(new_count);
        let ztype = z.zone_type as usize;
        self.config_table[ztype] = clamped;
        let zonecfg: [u8; 8] = self.config_table[0..8].try_into().unwrap();
        self.write_header(CFG_LEDCOUNT, &zonecfg)?;
        self.zones[zone_idx].led_count = clamped as usize;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thirty_leds_never_becomes_the_unavailable_marker() {
        for n in 0..=120 {
            assert_ne!(storable_led_count(n), ZONE_UNAVAILABLE);
        }
        assert_eq!(storable_led_count(30), 31);
        assert_eq!(storable_led_count(29), 29);
        assert_eq!(storable_led_count(120), 100);
    }

    #[test]
    fn rgswap_survives_the_app_clearing_it() {
        let path = std::env::temp_dir().join(format!("luma-rgswap-{}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        assert_eq!(remembered_rgswap(&path, "a", 0), 0);
        assert_eq!(remembered_rgswap(&path, "a", 0x70), 0x70);
        assert_eq!(remembered_rgswap(&path, "a", 0), 0x70);
        assert_eq!(remembered_rgswap(&path, "b", 0), 0);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn header_reply_validation_catches_interleaved_packets() {
        let mut ok = [0u8; 64];
        ok[3] = CFG_LEDCOUNT;
        assert!(validate_header_reply(CFG_LEDCOUNT, &ok).is_ok());

        let mut wrong = [0u8; 64];
        wrong[3] = 0xFF; // direct-mode reply
        assert!(validate_header_reply(CFG_LEDCOUNT, &wrong).is_err());

        let zeroed = [0u8; 64];
        assert!(validate_header_reply(CFG_LEDCOUNT, &zeroed).is_err());
    }
}
