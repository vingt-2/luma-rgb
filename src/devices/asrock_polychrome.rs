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

fn read_motherboard_name() -> String {
    #[cfg(windows)]
    {
        // Try reading motherboard product name from registry (fast, no WMI/shell overhead)
        // Fallback cleanly to "ASRock Polychrome USB"
        use std::process::Command;
        if let Ok(out) = Command::new("reg")
            .args([
                "query",
                r"HKLM\HARDWARE\DESCRIPTION\System\BIOS",
                "/v",
                "BaseBoardProduct",
            ])
            .output()
        {
            if let Ok(text) = String::from_utf8(out.stdout) {
                for line in text.lines() {
                    if let Some(idx) = line.find("REG_SZ") {
                        let prod = line[idx + 6..].trim();
                        if !prod.is_empty() {
                            return format!("ASRock {prod}");
                        }
                    }
                }
            }
        }
    }
    "ASRock Polychrome USB".to_string()
}

pub fn discover(api: &HidApi) -> Result<Vec<AsrockPolychromeUsb>, String> {
    let mut found = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();

    for info in api.device_list() {
        if info.vendor_id() == ASROCK_VID && info.product_id() == ASROCK_PID {
            let path_str = info.path().to_string_lossy().to_string();
            if !seen_paths.insert(path_str.clone()) {
                continue;
            }
            match info.open_device(api) {
                Ok(dev) => match AsrockPolychromeUsb::init(dev, path_str) {
                    Ok(ctrl) => found.push(ctrl),
                    Err(e) => log::warn!("ASRock Polychrome init failed: {e}"),
                },
                Err(e) => {
                    return Err(format!(
                        "Could not open ASRock Polychrome USB (is OpenRGB or Polychrome Sync open?): {e}"
                    ));
                }
            }
        }
    }

    Ok(found)
}

impl AsrockPolychromeUsb {
    fn init(dev: HidDevice, path: String) -> Result<Self, String> {
        let name = read_motherboard_name();
        let mut ctrl = Self {
            dev,
            id: format!("asrock_usb:{}", path.chars().rev().take(12).collect::<String>()),
            name,
            config_table: [0u8; 10],
            zones: Vec::new(),
            direct_mode_active: false,
        };
        ctrl.read_config_tables()?;
        ctrl.build_zones();
        Ok(ctrl)
    }

    fn xfer(&self, packet: &[u8; 65]) -> Result<[u8; 64], String> {
        self.dev
            .write(packet)
            .map_err(|e| format!("HID write failed: {e}"))?;
        let mut resp = [0u8; 64];
        let _ = self
            .dev
            .read_timeout(&mut resp, 150)
            .map_err(|e| format!("HID read failed: {e}"))?;
        Ok(resp)
    }

    fn read_header(&self, cfg: u8) -> Result<[u8; 64], String> {
        let mut buf = [0u8; 65];
        buf[0x01] = CMD_READ_HEADER;
        buf[0x03] = cfg;
        self.xfer(&buf)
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
            // OpenRGB keeps onboard PCH/IO/PCB hardware rgswap bits and defaults headers to false
            let rgswap = if matches!(z, 4 | 5 | 6) {
                ((rgswap_bits >> z) & 1) != 0
            } else {
                false
            };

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

    fn write_rg_swap_mask(&self, mask: u8) -> Result<(), String> {
        self.write_header(CFG_RGSWAP, &[mask])
    }

    fn set_rg_swap_for_direct(&mut self, enable_direct: bool) -> Result<(), String> {
        if enable_direct {
            // OpenRGB disables hardware RGSwap during direct mode to prevent flashing;
            // software swaps R/G per zone when packing the payload.
            self.write_rg_swap_mask(0x00)?;
            self.direct_mode_active = true;
        } else {
            let mut mask = 0u8;
            for z in &self.zones {
                if z.rgswap {
                    mask |= 1 << z.zone_type;
                }
            }
            self.write_rg_swap_mask(mask)?;
            self.direct_mode_active = false;
        }
        Ok(())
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
            self.set_rg_swap_for_direct(true)?;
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

    fn resize_zone(&mut self, zone_idx: usize, new_count: usize) -> Result<(), String> {
        let z = self
            .zones
            .get(zone_idx)
            .ok_or_else(|| "Zone index out of range".to_string())?;
        if !z.addressable {
            return Err("This zone has a fixed LED count".to_string());
        }
        let clamped = new_count.min(100) as u8;
        let ztype = z.zone_type as usize;
        self.config_table[ztype] = clamped;
        let zonecfg: [u8; 8] = self.config_table[0..8].try_into().unwrap();
        self.write_header(CFG_LEDCOUNT, &zonecfg)?;
        self.zones[zone_idx].led_count = clamped as usize;
        Ok(())
    }
}
