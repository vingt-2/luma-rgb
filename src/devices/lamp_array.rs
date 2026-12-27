use crate::config::Rgb;
use crate::devices::{DeviceDescriptor, RgbDevice, ZoneInfo};
use hidapi::{HidApi, HidDevice};

const HID_USAGE_PAGE_LIGHTING: u16 = 0x0059;
const HID_USAGE_LAMP_ARRAY: u16 = 0x0001;

const REPORT_LAMP_ARRAY_ATTRIBUTES: u8 = 0x01;
const REPORT_LAMP_MULTI_UPDATE: u8 = 0x05;
const REPORT_LAMP_ARRAY_CONTROL: u8 = 0x07;

/// Generic USB-IF HID LampArray (Windows Dynamic Lighting standard) driver.
/// Works automatically with any USB HID keyboard, mouse, motherboard, or controller
/// implementing Usage Page 0x59 (Lighting and Illumination).
pub struct HidLampArrayDevice {
    dev: HidDevice,
    id: String,
    name: String,
    vendor: String,
    lamp_count: usize,
    autonomous_disabled: bool,
}

pub fn discover(api: &HidApi) -> Vec<HidLampArrayDevice> {
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for info in api.device_list() {
        if info.usage_page() == HID_USAGE_PAGE_LIGHTING && info.usage() == HID_USAGE_LAMP_ARRAY {
            let path = info.path().to_string_lossy().to_string();
            if !seen.insert(path.clone()) {
                continue;
            }
            if let Ok(dev) = info.open_device(api) {
                let mut attr_buf = [0u8; 32];
                attr_buf[0] = REPORT_LAMP_ARRAY_ATTRIBUTES;
                let lamp_count = match dev.get_feature_report(&mut attr_buf) {
                    Ok(n) if n >= 3 => u16::from_le_bytes([attr_buf[1], attr_buf[2]]) as usize,
                    _ => continue,
                };
                if lamp_count == 0 || lamp_count > 1024 {
                    continue;
                }
                let vendor = info
                    .manufacturer_string()
                    .unwrap_or("USB HID")
                    .trim()
                    .to_string();
                let product = info
                    .product_string()
                    .unwrap_or("LampArray Device")
                    .trim()
                    .to_string();

                found.push(HidLampArrayDevice {
                    dev,
                    id: format!(
                        "lamparray:{:04x}:{:04x}:if{}:n{}",
                        info.vendor_id(),
                        info.product_id(),
                        info.interface_number(),
                        lamp_count
                    ),
                    name: format!("{product} ({lamp_count} LEDs)"),
                    vendor,
                    lamp_count,
                    autonomous_disabled: false,
                });
            }
        }
    }

    found
}

impl HidLampArrayDevice {
    fn set_autonomous_mode(&mut self, autonomous: bool) {
        let report = [REPORT_LAMP_ARRAY_CONTROL, u8::from(autonomous)];
        let _ = self.dev.send_feature_report(&report);
        self.autonomous_disabled = !autonomous;
    }
}

impl RgbDevice for HidLampArrayDevice {
    fn descriptor(&self) -> DeviceDescriptor {
        DeviceDescriptor {
            id: self.id.clone(),
            name: self.name.clone(),
            vendor: self.vendor.clone(),
            backend: "Native HID LampArray (0x59)".to_string(),
            zones: vec![ZoneInfo {
                index: 0,
                name: "LampArray".to_string(),
                led_count: self.lamp_count,
                leds_min: self.lamp_count,
                leds_max: self.lamp_count,
                resizable: false,
            }],
        }
    }

    fn apply_leds(&mut self, colors: &[Rgb]) -> Result<(), String> {
        if !self.autonomous_disabled {
            self.set_autonomous_mode(false);
        }

        // Standard HID LampMultiUpdateReport: up to 8 lamps per feature report
        // Layout: [report_id(1), lamp_count(1), flags(1), lamp_ids[8](16), rgbi[8](32)] = 51 bytes
        let mut idx = 0usize;
        while idx < self.lamp_count {
            let batch = (self.lamp_count - idx).min(8);
            let is_last = idx + batch >= self.lamp_count;
            let mut report = [0u8; 51];
            report[0] = REPORT_LAMP_MULTI_UPDATE;
            report[1] = batch as u8;
            report[2] = u8::from(is_last); // LampUpdateComplete flag on final batch

            for i in 0..batch {
                let lamp_id = (idx + i) as u16;
                let id_off = 3 + i * 2;
                report[id_off..id_off + 2].copy_from_slice(&lamp_id.to_le_bytes());

                let c = colors.get(idx + i).copied().unwrap_or(Rgb::BLACK);
                let c_off = 19 + i * 4;
                report[c_off] = c.r;
                report[c_off + 1] = c.g;
                report[c_off + 2] = c.b;
                report[c_off + 3] = 255; // Intensity
            }

            self.dev
                .send_feature_report(&report)
                .map_err(|e| format!("LampArray update failed: {e}"))?;
            idx += batch;
        }
        Ok(())
    }
}
