pub mod asrock_polychrome;
pub mod lamp_array;
pub mod openrgb_sdk;
pub mod virtual_dev;

use crate::config::{OpenRgbBridgeConfig, Rgb};
use hidapi::HidApi;

#[derive(Debug, Clone)]
pub struct ZoneInfo {
    pub index: usize,
    pub name: String,
    pub led_count: usize,
    pub leds_min: usize,
    pub leds_max: usize,
    pub resizable: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct DeviceDescriptor {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub backend: String,
    pub zones: Vec<ZoneInfo>,
}

impl DeviceDescriptor {
    pub fn total_leds(&self) -> usize {
        self.zones.iter().map(|z| z.led_count).sum()
    }
}

pub trait RgbDevice: Send {
    fn descriptor(&self) -> DeviceDescriptor;
    /// Apply per-LED colors across all zones (length matches `descriptor().total_leds()`).
    fn apply_leds(&mut self, colors: &[Rgb]) -> Result<(), String>;
    /// Resize an addressable zone if supported.
    fn resize_zone(&mut self, _zone_idx: usize, _new_count: usize) -> Result<(), String> {
        Err("Zone resizing not supported by this device".to_string())
    }
}

pub struct ManagedDevice {
    pub driver: Box<dyn RgbDevice>,
    pub desc: DeviceDescriptor,
    pub last_sent: Vec<Rgb>,
    pub last_error: Option<String>,
}

pub struct DeviceManager {
    pub devices: Vec<ManagedDevice>,
    pub openrgb_status: String,
    pub logs: Vec<String>,
}

impl DeviceManager {
    pub fn new() -> Self {
        Self {
            devices: Vec::new(),
            openrgb_status: "Disconnected".to_string(),
            logs: Vec::new(),
        }
    }

    pub fn log(&mut self, msg: impl Into<String>) {
        let s = msg.into();
        log::info!("{s}");
        let ts = chrono::Local::now().format("%H:%M:%S");
        self.logs.push(format!("[{ts}] {s}"));
        if self.logs.len() > 200 {
            self.logs.drain(0..(self.logs.len() - 200));
        }
    }

    pub fn rescan(
        &mut self,
        api: &HidApi,
        openrgb_cfg: &OpenRgbBridgeConfig,
        include_virtual: bool,
    ) {
        self.devices.clear();
        self.log("Scanning for RGB lighting hardware...");

        // 1. ASRock Polychrome USB (VID 0x26CE, PID 0x01A2)
        match asrock_polychrome::discover(api) {
            Ok(found) => {
                for drv in found {
                    let desc = drv.descriptor();
                    self.log(format!(
                        "Found native ASRock controller: {} ({} zones, {} LEDs)",
                        desc.name,
                        desc.zones.len(),
                        desc.total_leds()
                    ));
                    self.devices.push(ManagedDevice {
                        driver: Box::new(drv),
                        desc,
                        last_sent: Vec::new(),
                        last_error: None,
                    });
                }
            }
            Err(e) => self.log(format!("ASRock scan warning: {e}")),
        }

        // 2. Standard USB-IF HID LampArray devices (Usage Page 0x59)
        for drv in lamp_array::discover(api) {
            let desc = drv.descriptor();
            self.log(format!(
                "Found HID LampArray device: {} ({} LEDs)",
                desc.name,
                desc.total_leds()
            ));
            self.devices.push(ManagedDevice {
                driver: Box::new(drv),
                desc,
                last_sent: Vec::new(),
                last_error: None,
            });
        }

        // 3. Optional OpenRGB SDK Bridge
        if openrgb_cfg.enabled {
            match openrgb_sdk::discover(&openrgb_cfg.host, openrgb_cfg.port) {
                Ok(found) => {
                    self.openrgb_status = format!(
                        "Connected ({}:{}, {} device(s))",
                        openrgb_cfg.host,
                        openrgb_cfg.port,
                        found.len()
                    );
                    for drv in found {
                        let desc = drv.descriptor();
                        self.log(format!(
                            "Found via OpenRGB SDK: {} ({} LEDs)",
                            desc.name,
                            desc.total_leds()
                        ));
                        self.devices.push(ManagedDevice {
                            driver: Box::new(drv),
                            desc,
                            last_sent: Vec::new(),
                            last_error: None,
                        });
                    }
                }
                Err(e) => {
                    self.openrgb_status = format!("Offline ({e})");
                    self.log(format!("OpenRGB SDK bridge: {e}"));
                }
            }
        } else {
            self.openrgb_status = "Disabled".to_string();
        }

        // 4. Optional virtual preview strip
        if include_virtual {
            let drv = virtual_dev::VirtualRgbDevice::new();
            let desc = drv.descriptor();
            self.devices.push(ManagedDevice {
                driver: Box::new(drv),
                desc,
                last_sent: Vec::new(),
                last_error: None,
            });
        }

        if self.devices.is_empty() {
            self.log("No physical RGB devices active. Enable 'Virtual Preview Strip' or OpenRGB SDK if needed.");
        }
    }

    pub fn resize_zone(&mut self, device_id: &str, zone_idx: usize, new_count: usize) {
        let mut msg = None;
        for dev in &mut self.devices {
            if dev.desc.id == device_id {
                match dev.driver.resize_zone(zone_idx, new_count) {
                    Ok(()) => {
                        dev.desc = dev.driver.descriptor();
                        dev.last_sent.clear();
                        msg = Some(format!(
                            "Resized {} zone #{zone_idx} to {new_count} LEDs",
                            dev.desc.name
                        ));
                    }
                    Err(e) => {
                        dev.last_error = Some(e.clone());
                        msg = Some(format!("Resize failed: {e}"));
                    }
                }
                break;
            }
        }
        if let Some(m) = msg {
            self.log(m);
        }
    }
}
