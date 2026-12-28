use crate::config::Rgb;
use crate::devices::{DeviceDescriptor, RgbDevice, ZoneInfo};
use hidapi::{HidApi, HidDevice};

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

/// Packs Direct Mode LED bytes in standard WS2812B GRB order (`[G, R, B]`).
/// When hardware `CFG_RGSWAP` is cleared to `0x00` during Direct Mode, the MCU transmits
/// these bytes straight out without swapping; any non-GRB strip uses the UI's per-zone toggle.
fn pack_direct_payload(zones: &[PolychromeZone], colors: &[Rgb]) -> Vec<u8> {
    let mut payload = Vec::new();
    let mut cursor = 0usize;
    let mut max_led_count = 0usize;

    for z in zones {
        for _ in 0..z.led_count {
            let c = colors.get(cursor).copied().unwrap_or(Rgb::BLACK);
            cursor += 1;
            payload.push(c.g);
            payload.push(c.r);
            payload.push(c.b);
        }
        max_led_count += z.leds_max;
    }

    let target_len = (max_led_count + 8) * 3;
    if payload.len() < target_len {
        payload.resize(target_len, 0);
    }
    payload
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
        let avail_bits = self.config_table[9];

        for z in 0..8usize {
            let count = self.config_table[z];
            let available = ((avail_bits >> z) & 1) != 0;
            if count == ZONE_UNAVAILABLE || !available {
                continue;
            }
            let addressable = matches!(z, 2 | 3 | 7);
            let leds_max = if addressable { 100 } else { count as usize };

            self.zones.push(PolychromeZone {
                zone_type: z as u8,
                name: ZONE_NAMES[z].to_string(),
                led_count: count as usize,
                leds_max,
                addressable,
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
        buf[0x05] = color.g;
        buf[0x06] = color.r;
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
            // Disable hardware RG-swap during Direct Mode to prevent flashing on each frame;
            // LEDs are always packed in native GRB order below (user overrides are applied earlier).
            self.write_header(CFG_RGSWAP, &[0x00])?;
            self.direct_mode_active = true;
        }

        let payload = pack_direct_payload(&self.zones, colors);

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
    fn direct_payload_always_uses_grb_order() {
        let zones = vec![PolychromeZone {
            zone_type: 2,
            name: "Addressable Header 1".to_string(),
            led_count: 2,
            leds_max: 2,
            addressable: true,
        }];
        let payload = pack_direct_payload(&zones, &[Rgb::new(255, 10, 20), Rgb::new(1, 2, 3)]);
        assert_eq!(&payload[..6], &[10, 255, 20, 2, 1, 3]);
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
