pub mod asrock_polychrome;
pub mod lamp_array;
pub mod openrgb_sdk;
pub mod virtual_dev;

use crate::config::{AppConfig, OpenRgbBridgeConfig, Rgb};
use crate::hid_db::{scan_hid_devices, ScannedHidDevice};
use hidapi::HidApi;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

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
    /// False while the device needs more time before it can take another frame.
    fn ready(&self) -> bool {
        true
    }
    /// Apply per-LED colors across all zones (length matches `descriptor().total_leds()`).
    fn apply_leds(&mut self, colors: &[Rgb]) -> Result<(), String>;
    /// Turns all LEDs off (used before Windows sleep or shutdown).
    fn turn_off(&mut self) -> Result<(), String> {
        let count = self.descriptor().total_leds();
        self.apply_leds(&vec![Rgb::BLACK; count])
    }
    /// Resize an addressable zone if supported.
    fn resize_zone(&mut self, _zone_idx: usize, _new_count: usize) -> Result<(), String> {
        Err("Zone resizing not supported by this device".to_string())
    }
}

/// Where a device comes from. The order is the order devices are listed in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Backend {
    Asrock,
    LampArray,
    OpenRgb,
    Virtual,
}

impl Backend {
    pub const ALL: [Backend; 4] = [
        Backend::Asrock,
        Backend::LampArray,
        Backend::OpenRgb,
        Backend::Virtual,
    ];
}

/// Unchanged frames are sent again after this long, so a controller that was reset (for
/// example by sleep) gets its colors back and a dead one is noticed.
const REFRESH_INTERVAL: Duration = Duration::from_secs(2);
/// How often a failing device is tried again. Failed transfers can block for a while.
const ERROR_RETRY_INTERVAL: Duration = Duration::from_millis(500);
/// Same, for devices that have refused every frame. Some receivers advertise lighting for
/// products that have none; reopening those would not help, so they are left mostly alone.
const REFUSED_RETRY_INTERVAL: Duration = Duration::from_secs(30);

#[cfg(not(test))]
mod timing {
    use super::Duration;
    /// How long a device must keep failing before it is reopened.
    pub const LOST_AFTER: Duration = Duration::from_secs(2);
    pub const FIRST_RETRY: Duration = Duration::from_secs(5);
    pub const MAX_RETRY: Duration = Duration::from_secs(30);
}
#[cfg(test)]
mod timing {
    use super::Duration;
    pub const LOST_AFTER: Duration = Duration::from_millis(50);
    pub const FIRST_RETRY: Duration = Duration::from_millis(100);
    pub const MAX_RETRY: Duration = Duration::from_millis(400);
}

pub struct ManagedDevice {
    pub driver: Box<dyn RgbDevice>,
    pub desc: DeviceDescriptor,
    pub last_error: Option<String>,
    backend: Backend,
    last_sent: Vec<Rgb>,
    last_attempt: Option<Instant>,
    failing_since: Option<Instant>,
    /// Whether any frame was ever accepted
    worked: bool,
}

impl ManagedDevice {
    fn new(backend: Backend, driver: impl RgbDevice + 'static) -> Self {
        Self {
            desc: driver.descriptor(),
            driver: Box::new(driver),
            last_error: None,
            backend,
            last_sent: Vec::new(),
            last_attempt: None,
            failing_since: None,
            worked: false,
        }
    }

    /// Sends the frame if the device needs it.
    pub fn send(&mut self, frame: Vec<Rgb>) {
        let since_attempt = self.last_attempt.map(|t| t.elapsed());
        let due = match since_attempt {
            None => true,
            Some(t) if self.is_refusing() => t >= REFUSED_RETRY_INTERVAL,
            Some(t) if self.failing_since.is_some() => t >= ERROR_RETRY_INTERVAL,
            Some(t) => frame != self.last_sent || t >= REFRESH_INTERVAL,
        };
        if !due || !self.driver.ready() {
            return;
        }
        self.last_attempt = Some(Instant::now());
        match self.driver.apply_leds(&frame) {
            Ok(()) => {
                self.last_sent = frame;
                self.worked = true;
                self.last_error = None;
                self.failing_since = None;
            }
            Err(e) => {
                self.last_error = Some(e);
                self.failing_since.get_or_insert_with(Instant::now);
            }
        }
    }

    /// Immediately turns all LEDs off (bypasses normal rate limits for sleep/shutdown).
    pub fn turn_off(&mut self) {
        if let Err(e) = self.driver.turn_off() {
            log::warn!("Could not turn off {}: {e}", self.desc.name);
        } else {
            self.last_sent = vec![Rgb::BLACK; self.desc.total_leds()];
        }
    }

    /// Forces the next rendered frame to be pushed even if unchanged (used after wake from sleep).
    pub fn invalidate(&mut self) {
        self.last_sent.clear();
        self.last_attempt = None;
    }

    fn keeps_failing(&self) -> bool {
        self.failing_since
            .is_some_and(|t| t.elapsed() >= timing::LOST_AFTER)
    }

    /// Worked before (or is a network OpenRGB device) and stopped: worth reopening.
    fn is_lost(&self) -> bool {
        (self.worked || self.backend == Backend::OpenRgb) && self.keeps_failing()
    }

    /// Local HID device that never accepted a single frame.
    fn is_refusing(&self) -> bool {
        !self.worked && self.backend != Backend::OpenRgb && self.keeps_failing()
    }
}

struct ScanResult {
    backends: Vec<Backend>,
    devices: Vec<ManagedDevice>,
    warnings: Vec<String>,
    scanned_hids: Option<Vec<ScannedHidDevice>>,
    openrgb_status: Option<String>,
    /// False if the scan itself failed, as opposed to finding nothing.
    ok: bool,
    automatic: bool,
}

/// Owns the open devices. Scanning can take over a second, so it runs on background threads
/// and `poll` picks up the results; animations keep running meanwhile.
pub struct DeviceManager {
    pub devices: Vec<ManagedDevice>,
    pub openrgb_status: String,
    pub scanned_hids: Vec<ScannedHidDevice>,
    pub logs: Vec<String>,
    results_tx: Sender<ScanResult>,
    results_rx: Receiver<ScanResult>,
    scanning: BTreeSet<Backend>,
    /// Asked for while already scanning: the running scan is outdated and must be repeated.
    rescan_after: BTreeSet<Backend>,
    /// Devices that have been found, so ones that disappear can be looked for again.
    expected: BTreeMap<String, Backend>,
    openrgb_connected: bool,
    /// Independent reconnect backoff per backend so an offline OpenRGB server cannot delay HID recovery.
    retry_state: BTreeMap<Backend, (Instant, Duration)>,
}

impl DeviceManager {
    pub fn new() -> Self {
        let (results_tx, results_rx) = mpsc::channel();
        Self {
            devices: Vec::new(),
            openrgb_status: "Disconnected".to_string(),
            scanned_hids: Vec::new(),
            logs: Vec::new(),
            results_tx,
            results_rx,
            scanning: BTreeSet::new(),
            rescan_after: BTreeSet::new(),
            expected: BTreeMap::new(),
            openrgb_connected: false,
            retry_state: BTreeMap::new(),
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

    /// Closes all devices of the given backends and looks for them from scratch.
    pub fn rescan(&mut self, backends: &[Backend], cfg: &AppConfig) {
        self.devices.retain(|d| !backends.contains(&d.backend));
        self.expected.retain(|_, b| !backends.contains(b));
        for b in backends {
            self.retry_state.remove(b);
        }
        self.start_scan(backends, cfg, false);
    }

    fn start_scan(&mut self, backends: &[Backend], cfg: &AppConfig, automatic: bool) {
        let mut hid = Vec::new();
        for &backend in backends {
            if self.scanning.contains(&backend) {
                self.rescan_after.insert(backend);
                continue;
            }
            match backend {
                Backend::Asrock | Backend::LampArray => hid.push(backend),
                Backend::OpenRgb => {
                    self.openrgb_connected = false;
                    if cfg.openrgb_bridge.enabled {
                        if !automatic {
                            self.openrgb_status = "Connecting...".to_string();
                        }
                        let bridge = cfg.openrgb_bridge.clone();
                        self.spawn_scan(vec![backend], move || scan_openrgb(&bridge, automatic));
                    } else {
                        self.openrgb_status = "Disabled".to_string();
                    }
                }
                Backend::Virtual => {
                    if cfg.enable_virtual_preview {
                        self.devices.push(ManagedDevice::new(
                            backend,
                            virtual_dev::VirtualRgbDevice::new(),
                        ));
                    }
                }
            }
        }
        if !hid.is_empty() {
            if !automatic {
                self.log("Scanning for RGB lighting hardware...");
            }
            self.spawn_scan(hid.clone(), move || scan_hid(hid, automatic));
        }
    }

    fn spawn_scan(
        &mut self,
        backends: Vec<Backend>,
        scan: impl FnOnce() -> ScanResult + Send + 'static,
    ) {
        let tx = self.results_tx.clone();
        let spawned = thread::Builder::new()
            .name("device-scan".to_string())
            .spawn(move || {
                let _ = tx.send(scan());
            });
        match spawned {
            Ok(_) => self.scanning.extend(backends),
            Err(e) => self.log(format!("Could not start device scan: {e}")),
        }
    }

    /// Picks up finished scans and looks again for devices that stopped responding.
    pub fn poll(&mut self, cfg: &AppConfig) {
        while let Ok(result) = self.results_rx.try_recv() {
            self.finish_scan(result, cfg);
        }
        self.recover(cfg);
    }

    fn finish_scan(&mut self, mut result: ScanResult, cfg: &AppConfig) {
        let mut repeat = Vec::new();
        for backend in &result.backends {
            self.scanning.remove(backend);
            if self.rescan_after.remove(backend) {
                repeat.push(*backend);
            }
        }
        // Close outdated devices before opening them again.
        result.devices.retain(|d| !repeat.contains(&d.backend));

        if let Some(hids) = result.scanned_hids {
            self.scanned_hids = hids;
        }
        if result.backends == [Backend::OpenRgb] && repeat.is_empty() {
            self.openrgb_connected = result.ok;
            if result.ok {
                // Device numbers may have changed, so only the new list counts.
                self.expected.retain(|_, b| *b != Backend::OpenRgb);
            }
            if let Some(status) = result.openrgb_status {
                self.openrgb_status = status;
            }
        }
        if !result.automatic {
            for w in result.warnings {
                self.log(w);
            }
        }

        // An automatic scan also finds the devices that never went away; keep those.
        let known: BTreeSet<String> = self.devices.iter().map(|d| d.desc.id.clone()).collect();
        for dev in result.devices {
            if known.contains(&dev.desc.id) {
                continue;
            }
            self.log(format!(
                "Found {} via {} ({} zones, {} LEDs)",
                dev.desc.name,
                dev.desc.backend,
                dev.desc.zones.len(),
                dev.desc.total_leds()
            ));
            self.expected.insert(dev.desc.id.clone(), dev.backend);
            self.devices.push(dev);
        }
        self.devices.sort_by_key(|d| d.backend);

        if !repeat.is_empty() {
            self.rescan(&repeat, cfg);
        } else if self.scanning.is_empty() && self.devices.is_empty() && !result.automatic {
            self.log("No physical RGB devices active. Enable 'Virtual Preview Strip' or OpenRGB SDK if needed.");
        }
    }

    fn recover(&mut self, cfg: &AppConfig) {
        let present: BTreeSet<&str> = self
            .devices
            .iter()
            .filter(|d| !d.is_lost())
            .map(|d| d.desc.id.as_str())
            .collect();
        let mut missing: BTreeSet<Backend> = self
            .expected
            .iter()
            .filter(|(id, _)| !present.contains(id.as_str()))
            .map(|(_, backend)| *backend)
            .collect();
        if cfg.openrgb_bridge.enabled && !self.openrgb_connected {
            missing.insert(Backend::OpenRgb);
        }

        // Reset backoff for any backend that is healthy and idle.
        for b in Backend::ALL {
            if !missing.contains(&b) && !self.scanning.contains(&b) {
                self.retry_state.remove(&b);
            }
        }

        missing.retain(|b| !self.scanning.contains(b));
        if missing.is_empty() {
            return;
        }

        let now = Instant::now();
        let mut due_backends = Vec::new();
        for b in missing {
            let (next_at, delay) = self
                .retry_state
                .get(&b)
                .copied()
                .unwrap_or((now, timing::FIRST_RETRY));
            if now >= next_at {
                due_backends.push(b);
                let next_delay = (delay * 2).min(timing::MAX_RETRY);
                self.retry_state.insert(b, (now + delay, next_delay));
            }
        }

        if due_backends.is_empty() {
            return;
        }

        let (lost, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.devices)
            .into_iter()
            .partition(|d| d.is_lost() && due_backends.contains(&d.backend));
        self.devices = kept;
        for dev in &lost {
            self.log(format!(
                "Lost {} ({}); trying to reconnect",
                dev.desc.name,
                dev.last_error.as_deref().unwrap_or("no response")
            ));
        }
        drop(lost); // close the handles before reopening
        self.start_scan(&due_backends, cfg, true);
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

fn scan_hid(backends: Vec<Backend>, automatic: bool) -> ScanResult {
    let mut result = ScanResult {
        backends: backends.clone(),
        devices: Vec::new(),
        warnings: Vec::new(),
        scanned_hids: None,
        openrgb_status: None,
        ok: true,
        automatic,
    };
    let api = match HidApi::new() {
        Ok(api) => api,
        Err(e) => {
            result.ok = false;
            result.warnings.push(format!("HID API init error: {e}"));
            return result;
        }
    };
    result.scanned_hids = Some(scan_hid_devices(&api));
    if backends.contains(&Backend::Asrock) {
        let (found, warnings) = asrock_polychrome::discover(&api);
        result.warnings.extend(warnings);
        result
            .devices
            .extend(found.into_iter().map(|d| ManagedDevice::new(Backend::Asrock, d)));
    }
    if backends.contains(&Backend::LampArray) {
        let (found, warnings) = lamp_array::discover(&api);
        result.warnings.extend(warnings);
        result
            .devices
            .extend(found.into_iter().map(|d| ManagedDevice::new(Backend::LampArray, d)));
    }
    result
}

fn scan_openrgb(cfg: &OpenRgbBridgeConfig, automatic: bool) -> ScanResult {
    let mut result = ScanResult {
        backends: vec![Backend::OpenRgb],
        devices: Vec::new(),
        warnings: Vec::new(),
        scanned_hids: None,
        openrgb_status: None,
        ok: true,
        automatic,
    };
    match openrgb_sdk::discover(&cfg.host, cfg.port) {
        Ok(found) => {
            result.openrgb_status = Some(format!(
                "Connected ({}:{}, {} device(s))",
                cfg.host,
                cfg.port,
                found.len()
            ));
            result
                .devices
                .extend(found.into_iter().map(|d| ManagedDevice::new(Backend::OpenRgb, d)));
        }
        Err(e) => {
            result.ok = false;
            result.openrgb_status = Some(format!("Offline ({e})"));
            result.warnings.push(format!("OpenRGB SDK bridge: {e}"));
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::openrgb_sdk::test_server::FakeServer;
    use super::*;

    fn run_until(m: &mut DeviceManager, cfg: &AppConfig, done: impl Fn(&DeviceManager) -> bool) {
        let start = Instant::now();
        while !done(m) {
            assert!(start.elapsed() < Duration::from_secs(15), "logs: {:?}", m.logs);
            m.poll(cfg);
            for dev in &mut m.devices {
                let n = dev.desc.total_leds();
                dev.send(vec![Rgb::WHITE; n]);
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn openrgb_devices_come_back_after_the_server_restarts() {
        let server = FakeServer::start(0);
        let port = server.port;
        let mut cfg = AppConfig::default();
        cfg.openrgb_bridge.enabled = true;
        cfg.openrgb_bridge.port = port;

        let mut m = DeviceManager::new();
        m.rescan(&[Backend::OpenRgb], &cfg);
        run_until(&mut m, &cfg, |m| m.devices.len() == 1);
        run_until(&mut m, &cfg, |_| server.updates() > 0);

        server.stop();
        run_until(&mut m, &cfg, |m| m.devices.is_empty());
        run_until(&mut m, &cfg, |m| m.openrgb_status.starts_with("Offline"));

        let server = FakeServer::start(port);
        run_until(&mut m, &cfg, |m| m.devices.len() == 1);
        run_until(&mut m, &cfg, |_| server.updates() > 0);

        cfg.openrgb_bridge.enabled = false;
        m.rescan(&[Backend::OpenRgb], &cfg);
        assert!(m.devices.is_empty());
        assert_eq!(m.openrgb_status, "Disabled");
    }

    #[test]
    fn device_that_refuses_every_frame_is_left_alone() {
        struct Refuses(std::sync::Arc<std::sync::atomic::AtomicUsize>);
        impl RgbDevice for Refuses {
            fn descriptor(&self) -> DeviceDescriptor {
                virtual_dev::VirtualRgbDevice::new().descriptor()
            }
            fn apply_leds(&mut self, _colors: &[Rgb]) -> Result<(), String> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Err("refused".to_string())
            }
        }
        let attempts = std::sync::Arc::default();
        let mut m = DeviceManager::new();
        let dev = ManagedDevice::new(Backend::LampArray, Refuses(std::sync::Arc::clone(&attempts)));
        m.expected.insert(dev.desc.id.clone(), dev.backend);
        m.devices.push(dev);
        let start = Instant::now();
        let cfg = AppConfig::default();
        run_until(&mut m, &cfg, |_| start.elapsed() > Duration::from_millis(1200));
        assert_eq!(m.devices.len(), 1);
        assert!(m.logs.is_empty(), "{:?}", m.logs);
        assert_eq!(attempts.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    #[test]
    fn openrgb_device_list_change_triggers_a_new_scan() {
        let server = FakeServer::start(0);
        let mut cfg = AppConfig::default();
        cfg.openrgb_bridge.enabled = true;
        cfg.openrgb_bridge.port = server.port;
        let mut m = DeviceManager::new();
        m.rescan(&[Backend::OpenRgb], &cfg);
        run_until(&mut m, &cfg, |m| m.devices.len() == 1);
        server.announce_list_change();
        run_until(&mut m, &cfg, |_| server.connections() >= 2);
        run_until(&mut m, &cfg, |m| m.devices.len() == 1);
    }

    #[test]
    fn openrgb_recovers_even_when_first_frame_fails() {
        let server = FakeServer::start(0);
        let port = server.port;
        let mut cfg = AppConfig::default();
        cfg.openrgb_bridge.enabled = true;
        cfg.openrgb_bridge.port = port;

        let mut m = DeviceManager::new();
        m.rescan(&[Backend::OpenRgb], &cfg);
        // Wait until discovered, without sending a single LED frame yet (`worked == false`)
        let start = Instant::now();
        while m.devices.is_empty() {
            assert!(start.elapsed() < Duration::from_secs(5));
            m.poll(&cfg);
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!m.devices[0].worked);

        // Kill server before any frame ever succeeded
        server.stop();
        run_until(&mut m, &cfg, |m| m.devices.is_empty());
        run_until(&mut m, &cfg, |m| m.openrgb_status.starts_with("Offline"));

        // Server returns -> must reconnect cleanly
        let server = FakeServer::start(port);
        run_until(&mut m, &cfg, |m| m.devices.len() == 1);
        run_until(&mut m, &cfg, |_| server.updates() > 0);
    }

    #[test]
    fn turn_off_and_invalidate_reset_device_state() {
        let off_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let apply_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        struct Dummy {
            off: std::sync::Arc<std::sync::atomic::AtomicUsize>,
            apply: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        }
        impl RgbDevice for Dummy {
            fn descriptor(&self) -> DeviceDescriptor {
                virtual_dev::VirtualRgbDevice::new().descriptor()
            }
            fn apply_leds(&mut self, _colors: &[Rgb]) -> Result<(), String> {
                self.apply.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }
            fn turn_off(&mut self) -> Result<(), String> {
                self.off.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok(())
            }
        }
        let mut dev = ManagedDevice::new(
            Backend::Virtual,
            Dummy {
                off: std::sync::Arc::clone(&off_calls),
                apply: std::sync::Arc::clone(&apply_calls),
            },
        );
        let n = dev.desc.total_leds();
        dev.send(vec![Rgb::WHITE; n]);
        assert_eq!(apply_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        dev.turn_off();
        assert_eq!(off_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // After invalidate (wake from sleep), sending even BLACK pushes immediately
        dev.invalidate();
        dev.send(vec![Rgb::BLACK; n]);
        assert_eq!(apply_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    }
}
