use crate::config::Rgb;
use crate::devices::{DeviceDescriptor, RgbDevice, ZoneInfo};

pub struct VirtualRgbDevice {
    leds: usize,
}

impl VirtualRgbDevice {
    pub fn new() -> Self {
        Self { leds: 24 }
    }
}

impl RgbDevice for VirtualRgbDevice {
    fn descriptor(&self) -> DeviceDescriptor {
        DeviceDescriptor {
            id: "virtual:preview_strip".to_string(),
            name: "Virtual Preview Strip".to_string(),
            vendor: "LumaRGB".to_string(),
            backend: "Software Preview".to_string(),
            zones: vec![ZoneInfo {
                index: 0,
                name: "24-LED ARGB Strip".to_string(),
                led_count: self.leds,
                leds_min: 1,
                leds_max: 100,
                resizable: true,
            }],
        }
    }

    fn apply_leds(&mut self, _colors: &[Rgb]) -> Result<(), String> {
        Ok(())
    }

    fn resize_zone(&mut self, _zone_idx: usize, new_count: usize) -> Result<(), String> {
        self.leds = new_count.clamp(1, 100);
        Ok(())
    }
}
