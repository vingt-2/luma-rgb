use crate::config::{AppConfig, Rgb};
use crate::devices::{DeviceDescriptor, DeviceManager};
use crate::effects;
use crate::hid_db::{scan_hid_devices, ScannedHidDevice};
use crate::sensors::TelemetryState;
use crate::solar::{self, SolarStatus};
use chrono::Local;
use hidapi::HidApi;
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, Sender},
    Arc, RwLock,
};
use std::thread;
use std::time::{Duration, Instant};

pub enum EngineCommand {
    UpdateConfig(AppConfig),
    Rescan,
    ResizeZone {
        device_id: String,
        zone_idx: usize,
        new_count: usize,
    },
    SetPaused(bool),
}

#[derive(Debug, Clone)]
pub struct EngineSnapshot {
    pub devices: Vec<DeviceDescriptor>,
    pub device_errors: BTreeMap<String, Option<String>>,
    /// Latest rendered RGB colors per device_id
    pub previews: BTreeMap<String, Vec<Rgb>>,
    pub scanned_hids: Vec<ScannedHidDevice>,
    pub openrgb_status: String,
    pub logs: Vec<String>,
    pub solar: SolarStatus,
    pub signal_brightness_mult: f32,
    pub effective_brightness: f32,
    pub paused: bool,
}

impl Default for EngineSnapshot {
    fn default() -> Self {
        let cfg = AppConfig::default();
        let solar = solar::evaluate(&cfg.day_night, Local::now());
        Self {
            devices: Vec::new(),
            device_errors: BTreeMap::new(),
            previews: BTreeMap::new(),
            scanned_hids: Vec::new(),
            openrgb_status: "Disabled".to_string(),
            logs: Vec::new(),
            solar,
            signal_brightness_mult: 1.0,
            effective_brightness: 1.0,
            paused: false,
        }
    }
}

pub struct RgbEngine {
    pub cmd_tx: Sender<EngineCommand>,
    pub snapshot: Arc<RwLock<EngineSnapshot>>,
    stop_flag: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl RgbEngine {
    pub fn start(initial_cfg: AppConfig, telemetry: Arc<RwLock<TelemetryState>>) -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let snapshot = Arc::new(RwLock::new(EngineSnapshot::default()));
        let stop_flag = Arc::new(AtomicBool::new(false));

        let snap_bg = Arc::clone(&snapshot);
        let stop_bg = Arc::clone(&stop_flag);

        let thread = thread::Builder::new()
            .name("rgb-engine".to_string())
            .spawn(move || {
                run_engine_loop(initial_cfg, cmd_rx, telemetry, snap_bg, stop_bg);
            })
            .expect("spawn rgb engine thread");

        Self {
            cmd_tx,
            snapshot,
            stop_flag,
            thread: Some(thread),
        }
    }
}

impl Drop for RgbEngine {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        // Let the current frame finish so the controller is not left with half an update.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run_engine_loop(
    mut cfg: AppConfig,
    cmd_rx: Receiver<EngineCommand>,
    telemetry: Arc<RwLock<TelemetryState>>,
    snapshot: Arc<RwLock<EngineSnapshot>>,
    stop: Arc<AtomicBool>,
) {
    let mut manager = DeviceManager::new();
    let mut scanned_hids: Vec<ScannedHidDevice> = Vec::new();
    let mut paused = false;

    let do_rescan = |mgr: &mut DeviceManager, c: &AppConfig, hids: &mut Vec<ScannedHidDevice>| {
        match HidApi::new() {
            Ok(api) => {
                *hids = scan_hid_devices(&api);
                mgr.rescan(&api, &c.openrgb_bridge, c.enable_virtual_preview);
            }
            Err(e) => {
                mgr.log(format!("HID API init error: {e}"));
            }
        }
    };

    do_rescan(&mut manager, &cfg, &mut scanned_hids);

    let start_time = Instant::now();

    while !stop.load(Ordering::Relaxed) {
        let frame_start = Instant::now();
        let mut need_rescan = false;

        // Drain pending UI/tray commands
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                EngineCommand::UpdateConfig(new_cfg) => {
                    let bridge_changed = new_cfg.openrgb_bridge.enabled
                        != cfg.openrgb_bridge.enabled
                        || new_cfg.openrgb_bridge.host != cfg.openrgb_bridge.host
                        || new_cfg.openrgb_bridge.port != cfg.openrgb_bridge.port;
                    let virt_changed =
                        new_cfg.enable_virtual_preview != cfg.enable_virtual_preview;
                    cfg = new_cfg;
                    if bridge_changed || virt_changed {
                        need_rescan = true;
                    }
                }
                EngineCommand::Rescan => {
                    need_rescan = true;
                }
                EngineCommand::ResizeZone {
                    device_id,
                    zone_idx,
                    new_count,
                } => {
                    manager.resize_zone(&device_id, zone_idx, new_count);
                }
                EngineCommand::SetPaused(p) => {
                    paused = p;
                }
            }
        }

        if need_rescan {
            do_rescan(&mut manager, &cfg, &mut scanned_hids);
        }

        let time_s = start_time.elapsed().as_secs_f32();
        let solar_status = solar::evaluate(&cfg.day_night, Local::now());

        let telem_clone = telemetry
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();

        let signal_bright_mult =
            effects::evaluate_signal_brightness(&cfg.signal_brightness, &telem_clone);
        let effective_brightness = (cfg.master_brightness
            * cfg.global_effect.brightness
            * solar_status.brightness_multiplier
            * signal_bright_mult)
            .clamp(0.0, 1.0);

        let mut previews = BTreeMap::new();
        let mut device_errors = BTreeMap::new();

        for dev in &mut manager.devices {
            let mut frame = Vec::with_capacity(dev.desc.total_leds());
            let mut preview = Vec::with_capacity(dev.desc.total_leds());
            for z in &dev.desc.zones {
                let key = format!("{}::{}", dev.desc.id, z.name);
                let eff = cfg
                    .zone_overrides
                    .get(&key)
                    .unwrap_or(&cfg.global_effect);
                let disabled = cfg.disabled_zones.get(&key).copied().unwrap_or(false);
                let z_colors = effects::render_zone(
                    eff,
                    z.led_count,
                    time_s,
                    &cfg,
                    &telem_clone,
                    solar_status.brightness_multiplier,
                    signal_bright_mult,
                    disabled,
                );
                preview.extend_from_slice(&z_colors);
                if cfg.swapped_rg_zones.contains(&key) {
                    frame.extend(z_colors.into_iter().map(|c| Rgb::new(c.g, c.r, c.b)));
                } else {
                    frame.extend(z_colors);
                }
            }

            if !paused && frame != dev.last_sent {
                match dev.driver.apply_leds(&frame) {
                    Ok(()) => {
                        dev.last_sent = frame;
                        dev.last_error = None;
                    }
                    Err(e) => {
                        dev.last_error = Some(e);
                    }
                }
            }

            previews.insert(dev.desc.id.clone(), preview);
            device_errors.insert(dev.desc.id.clone(), dev.last_error.clone());
        }

        if let Ok(mut snap) = snapshot.write() {
            snap.devices = manager.devices.iter().map(|d| d.desc.clone()).collect();
            snap.device_errors = device_errors;
            snap.previews = previews;
            snap.scanned_hids = scanned_hids.clone();
            snap.openrgb_status = manager.openrgb_status.clone();
            snap.logs = manager.logs.clone();
            snap.solar = solar_status;
            snap.signal_brightness_mult = signal_bright_mult;
            snap.effective_brightness = effective_brightness;
            snap.paused = paused;
        }

        let target_dt = Duration::from_millis((1000 / cfg.fps.clamp(5, 60)) as u64);
        let elapsed = frame_start.elapsed();
        if elapsed < target_dt {
            thread::sleep(target_dt - elapsed);
        }
    }
}
