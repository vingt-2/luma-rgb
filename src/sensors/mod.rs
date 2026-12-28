pub mod aquacomputer;
pub mod nvml;
pub mod system;

use std::collections::{BTreeMap, VecDeque};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, RwLock,
};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct SignalReading {
    pub id: String,
    pub source: String,
    pub label: String,
    pub unit: String,
    pub value: f32,
    pub min_seen: f32,
    pub max_seen: f32,
    pub history: VecDeque<f32>,
    pub updated_at: Instant,
}

#[derive(Debug, Clone, Default)]
pub struct TelemetryState {
    pub signals: BTreeMap<String, SignalReading>,
    pub aquacomputer_devices: Vec<aquacomputer::AqcDeviceSummary>,
    pub gpu_name: Option<String>,
    pub status_notes: Vec<String>,
}

impl TelemetryState {
    pub fn upsert(&mut self, id: &str, source: &str, label: &str, unit: &str, value: f32) {
        let now = Instant::now();
        if let Some(entry) = self.signals.get_mut(id) {
            entry.value = value;
            if value < entry.min_seen {
                entry.min_seen = value;
            }
            if value > entry.max_seen {
                entry.max_seen = value;
            }
            entry.history.push_back(value);
            if entry.history.len() > 90 {
                entry.history.pop_front();
            }
            entry.updated_at = now;
        } else {
            let mut history = VecDeque::with_capacity(90);
            history.push_back(value);
            self.signals.insert(
                id.to_string(),
                SignalReading {
                    id: id.to_string(),
                    source: source.to_string(),
                    label: label.to_string(),
                    unit: unit.to_string(),
                    value,
                    min_seen: value,
                    max_seen: value,
                    history,
                    updated_at: now,
                },
            );
        }
    }

    #[allow(dead_code)]
    pub fn value_of(&self, signal_id: &str) -> Option<f32> {
        self.signals.get(signal_id).map(|s| s.value)
    }

    /// Value of exactly the configured signal. Never substitutes another sensor: thresholds
    /// chosen for coolant are meaningless for a GPU temperature or a CPU load.
    pub fn resolve_signal_value(&self, signal_id: &str) -> Option<(String, f32, String)> {
        self.signals
            .get(signal_id)
            .map(|s| (s.id.clone(), s.value, s.unit.clone()))
    }

    /// Drops signals that stopped updating (unplugged device, disconnected probe).
    pub fn drop_stale(&mut self, max_age: Duration) {
        self.signals.retain(|_, s| s.updated_at.elapsed() <= max_age);
    }
}

/// Every source reports about once per second, so this tolerates a few missed reports.
const SIGNAL_MAX_AGE: Duration = Duration::from_secs(5);

pub struct SensorHub {
    pub state: Arc<RwLock<TelemetryState>>,
    stop_flag: Arc<AtomicBool>,
}

impl SensorHub {
    pub fn start() -> Self {
        let state = Arc::new(RwLock::new(TelemetryState::default()));
        let stop_flag = Arc::new(AtomicBool::new(false));

        // Thread 1: Aquacomputer HID telemetry reader (blocking/timed reads at ~1 Hz)
        {
            let st = Arc::clone(&state);
            let stop = Arc::clone(&stop_flag);
            thread::Builder::new()
                .name("aqc-sensors".to_string())
                .spawn(move || aquacomputer::run_sensor_loop(st, stop))
                .expect("spawn aquacomputer sensor thread");
        }

        // Thread 2: System (CPU/RAM) + NVIDIA NVML GPU telemetry at 1 Hz
        {
            let st = Arc::clone(&state);
            let stop = Arc::clone(&stop_flag);
            thread::Builder::new()
                .name("sys-sensors".to_string())
                .spawn(move || {
                    let mut sys = system::SystemMonitor::new();
                    let gpu = nvml::NvmlMonitor::try_init();
                    if let Ok(mut guard) = st.write() {
                        if let Some(ref g) = gpu {
                            guard.gpu_name = Some(g.gpu_name.clone());
                            guard
                                .status_notes
                                .push(format!("NVIDIA NVML active: {}", g.gpu_name));
                        }
                    }

                    while !stop.load(Ordering::Relaxed) {
                        let sys_sample = sys.sample();
                        let gpu_sample = gpu.as_ref().and_then(|g| g.sample());

                        if let Ok(mut guard) = st.write() {
                            guard.drop_stale(SIGNAL_MAX_AGE);
                            guard.upsert(
                                "system:cpu_usage",
                                "System",
                                "CPU Usage",
                                "%",
                                sys_sample.cpu_usage_pct,
                            );
                            guard.upsert(
                                "system:ram_usage",
                                "System",
                                "Memory Usage",
                                "%",
                                sys_sample.ram_usage_pct,
                            );
                            if let Some(g) = gpu_sample {
                                guard.upsert(
                                    "nvidia:gpu0:temp",
                                    "NVIDIA GPU",
                                    "GPU Temperature",
                                    "°C",
                                    g.temp_c,
                                );
                                guard.upsert(
                                    "nvidia:gpu0:util",
                                    "NVIDIA GPU",
                                    "GPU Load",
                                    "%",
                                    g.util_pct,
                                );
                                if let Some(w) = g.power_w {
                                    guard.upsert(
                                        "nvidia:gpu0:power",
                                        "NVIDIA GPU",
                                        "GPU Power",
                                        "W",
                                        w,
                                    );
                                }
                            }
                        }

                        for _ in 0..10 {
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            thread::sleep(Duration::from_millis(100));
                        }
                    }
                })
                .expect("spawn system sensor thread");
        }

        Self { state, stop_flag }
    }
}

impl Drop for SensorHub {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_signal_is_not_replaced_by_another_sensor() {
        let mut t = TelemetryState::default();
        t.upsert("system:cpu_usage", "System", "CPU Usage", "%", 90.0);
        assert!(t.resolve_signal_value("aquacomputer:octo:temp1").is_none());
    }

    #[test]
    fn stale_signals_are_dropped() {
        let mut t = TelemetryState::default();
        t.upsert("old", "", "", "", 1.0);
        std::thread::sleep(Duration::from_millis(60));
        t.upsert("new", "", "", "", 1.0);
        t.drop_stale(Duration::from_millis(30));
        assert!(!t.signals.contains_key("old"));
        assert!(t.signals.contains_key("new"));
    }
}
