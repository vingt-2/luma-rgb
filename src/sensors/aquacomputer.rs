use crate::sensors::TelemetryState;
use hidapi::{HidApi, HidDevice};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, RwLock,
};
use std::thread;
use std::time::Duration;

pub const AQUACOMPUTER_VID: u16 = 0x0C70;

const PID_AQUAERO: u16 = 0xF001;
const PID_FARBWERK: u16 = 0xF00A;
const PID_QUADRO: u16 = 0xF00D;
const PID_D5NEXT: u16 = 0xF00E;
const PID_FARBWERK360: u16 = 0xF010;
const PID_OCTO: u16 = 0xF011;
const PID_HIGHFLOWNEXT: u16 = 0xF012;
const PID_LEAKSHIELD: u16 = 0xF014;

const STATUS_REPORT_ID: u8 = 0x01;
const SENSOR_NA: u16 = 0x7FFF;

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct AqcDeviceSummary {
    pub kind_slug: String,
    pub display_name: String,
    pub serial: String,
    pub firmware: u16,
    pub connected: bool,
}

#[derive(Debug, Clone, Copy)]
struct AqcSpec {
    pid: u16,
    slug: &'static str,
    name: &'static str,
    serial_offset: usize,
    fw_offset: usize,
    temp_start: usize,
    num_temps: usize,
    virt_temp_start: usize,
    num_virt_temps: usize,
    flow_offset: Option<usize>,
    fan_offsets: &'static [usize],
    fan_speed_rel: usize,
    fan_power_rel: Option<usize>,
    min_report_len: usize,
}

const OCTO_FANS: &[usize] = &[0x7D, 0x8A, 0x97, 0xA4, 0xB1, 0xBE, 0xCB, 0xD8];
const QUADRO_FANS: &[usize] = &[0x70, 0x7D, 0x8A, 0x97];
const D5NEXT_FANS: &[usize] = &[0x6C, 0x5F];
const AQUAERO_FANS: &[usize] = &[0x167, 0x173, 0x17F, 0x18B];

const AQC_SPECS: &[AqcSpec] = &[
    AqcSpec {
        pid: PID_OCTO,
        slug: "octo",
        name: "Aquacomputer OCTO",
        serial_offset: 0x03,
        fw_offset: 0x0D,
        temp_start: 0x3D,
        num_temps: 4,
        virt_temp_start: 0x45,
        num_virt_temps: 16,
        flow_offset: Some(0x7B),
        fan_offsets: OCTO_FANS,
        fan_speed_rel: 0x08,
        fan_power_rel: Some(0x06),
        min_report_len: 0xD8 + 0x0A,
    },
    AqcSpec {
        pid: PID_QUADRO,
        slug: "quadro",
        name: "Aquacomputer QUADRO",
        serial_offset: 0x03,
        fw_offset: 0x0D,
        temp_start: 0x34,
        num_temps: 4,
        virt_temp_start: 0x3C,
        num_virt_temps: 16,
        flow_offset: Some(0x6E),
        fan_offsets: QUADRO_FANS,
        fan_speed_rel: 0x08,
        fan_power_rel: Some(0x06),
        min_report_len: 0x97 + 0x0A,
    },
    AqcSpec {
        pid: PID_D5NEXT,
        slug: "d5next",
        name: "Aquacomputer D5 NEXT",
        serial_offset: 0x03,
        fw_offset: 0x0D,
        temp_start: 0x57,
        num_temps: 1,
        virt_temp_start: 0x3F,
        num_virt_temps: 8,
        flow_offset: None,
        fan_offsets: D5NEXT_FANS,
        fan_speed_rel: 0x08,
        fan_power_rel: Some(0x06),
        min_report_len: 0x6C + 0x0A,
    },
    AqcSpec {
        pid: PID_FARBWERK360,
        slug: "farbwerk360",
        name: "Aquacomputer Farbwerk 360",
        serial_offset: 0x03,
        fw_offset: 0x0D,
        temp_start: 0x32,
        num_temps: 4,
        virt_temp_start: 0x3A,
        num_virt_temps: 16,
        flow_offset: None,
        fan_offsets: &[],
        fan_speed_rel: 0,
        fan_power_rel: None,
        min_report_len: 0x3A + 32,
    },
    AqcSpec {
        pid: PID_FARBWERK,
        slug: "farbwerk",
        name: "Aquacomputer Farbwerk",
        serial_offset: 0x03,
        fw_offset: 0x0D,
        temp_start: 0x2F,
        num_temps: 4,
        virt_temp_start: 0,
        num_virt_temps: 0,
        flow_offset: None,
        fan_offsets: &[],
        fan_speed_rel: 0,
        fan_power_rel: None,
        min_report_len: 0x2F + 8,
    },
    AqcSpec {
        pid: PID_HIGHFLOWNEXT,
        slug: "highflownext",
        name: "Aquacomputer High Flow NEXT",
        serial_offset: 0x03,
        fw_offset: 0x0D,
        temp_start: 85,
        num_temps: 2,
        virt_temp_start: 0,
        num_virt_temps: 0,
        flow_offset: Some(81),
        fan_offsets: &[],
        fan_speed_rel: 0,
        fan_power_rel: None,
        min_report_len: 101,
    },
    AqcSpec {
        pid: PID_AQUAERO,
        slug: "aquaero",
        name: "Aquacomputer Aquaero",
        serial_offset: 0x07,
        fw_offset: 0x0B,
        temp_start: 0x65,
        num_temps: 8,
        virt_temp_start: 0x85,
        num_virt_temps: 8,
        flow_offset: Some(0xF9),
        fan_offsets: AQUAERO_FANS,
        fan_speed_rel: 0x00,
        fan_power_rel: Some(0x08),
        min_report_len: 0x18B + 10,
    },
    AqcSpec {
        pid: PID_LEAKSHIELD,
        slug: "leakshield",
        name: "Aquacomputer LEAKSHIELD",
        serial_offset: 0x03,
        fw_offset: 0x0D,
        temp_start: 265,
        num_temps: 1,
        virt_temp_start: 0,
        num_virt_temps: 0,
        flow_offset: Some(111),
        fan_offsets: &[],
        fan_speed_rel: 0,
        fan_power_rel: None,
        min_report_len: 315,
    },
];

fn spec_for_pid(pid: u16) -> Option<&'static AqcSpec> {
    AQC_SPECS.iter().find(|s| s.pid == pid)
}

fn be16(data: &[u8], off: usize) -> Option<u16> {
    let b = data.get(off..off + 2)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

struct OpenAqc {
    spec: &'static AqcSpec,
    dev: HidDevice,
    serial: String,
    firmware: u16,
}

fn open_all_aqc(api: &HidApi) -> Vec<OpenAqc> {
    let mut opened = Vec::new();
    let mut seen_paths = std::collections::HashSet::new();

    for info in api.device_list() {
        if info.vendor_id() != AQUACOMPUTER_VID {
            continue;
        }
        let Some(spec) = spec_for_pid(info.product_id()) else {
            continue;
        };
        let path = info.path().to_string_lossy().to_string();
        if !seen_paths.insert(path) {
            continue;
        }
        if let Ok(dev) = info.open_device(api) {
            opened.push(OpenAqc {
                spec,
                dev,
                serial: info
                    .serial_number()
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                firmware: 0,
            });
        }
    }
    opened
}

fn parse_status_report(aqc: &mut OpenAqc, data: &[u8], state: &mut TelemetryState) -> bool {
    if data.is_empty() || data[0] != STATUS_REPORT_ID || data.len() < aqc.spec.min_report_len {
        return false;
    }

    if let (Some(s0), Some(s1)) = (
        be16(data, aqc.spec.serial_offset),
        be16(data, aqc.spec.serial_offset + 2),
    ) {
        if s0 != 0 || s1 != 0 {
            aqc.serial = format!("{s0:05}-{s1:05}");
        }
    }
    if let Some(fw) = be16(data, aqc.spec.fw_offset) {
        aqc.firmware = fw;
    }

    let slug = aqc.spec.slug;
    let src = aqc.spec.name;

    // Physical temperature sensors (0.01 °C per unit, signed 16-bit big-endian, 0x7FFF = N/A)
    for i in 0..aqc.spec.num_temps {
        if let Some(raw) = be16(data, aqc.spec.temp_start + i * 2) {
            if raw != SENSOR_NA {
                let temp_c = (raw as i16) as f32 / 100.0;
                if (-40.0..=125.0).contains(&temp_c) {
                    let id = format!("aquacomputer:{slug}:temp{}", i + 1);
                    let label = if aqc.spec.num_temps == 1 {
                        "Coolant Temp".to_string()
                    } else {
                        format!("Temp Sensor {}", i + 1)
                    };
                    state.upsert(&id, src, &label, "°C", temp_c);
                }
            }
        }
    }

    // Virtual temperature sensors (often populated by Aquasuite / delta-T)
    for j in 0..aqc.spec.num_virt_temps {
        if let Some(raw) = be16(data, aqc.spec.virt_temp_start + j * 2) {
            if raw != SENSOR_NA {
                let temp_c = (raw as i16) as f32 / 100.0;
                if (-40.0..=125.0).contains(&temp_c) {
                    let id = format!("aquacomputer:{slug}:vtemp{}", j + 1);
                    let label = format!("Virtual Sensor {}", j + 1);
                    state.upsert(&id, src, &label, "°C", temp_c);
                }
            }
        }
    }

    // Flow sensor (dL/h -> L/h)
    if let Some(off) = aqc.spec.flow_offset {
        if let Some(raw) = be16(data, off) {
            // Zero is a real reading: it means the coolant stopped.
            if raw != SENSOR_NA {
                let lph = raw as f32 / 10.0;
                let id = format!("aquacomputer:{slug}:flow");
                state.upsert(&id, src, "Coolant Flow", "L/h", lph);
            }
        }
    }

    // Fan RPMs and power
    for (idx, &fan_off) in aqc.spec.fan_offsets.iter().enumerate() {
        if let Some(rpm) = be16(data, fan_off + aqc.spec.fan_speed_rel) {
            let id = format!("aquacomputer:{slug}:fan{}_rpm", idx + 1);
            // Empty headers always read 0, so only report 0 for a fan that has been seen spinning.
            if rpm < 30000 && (rpm > 0 || state.signals.contains_key(&id)) {
                let label = if slug == "d5next" && idx == 0 {
                    "Pump Speed".to_string()
                } else {
                    format!("Fan {} Speed", idx + 1)
                };
                state.upsert(&id, src, &label, "RPM", rpm as f32);
            }
        }
        if let Some(pwr_rel) = aqc.spec.fan_power_rel {
            if let Some(raw_p) = be16(data, fan_off + pwr_rel) {
                let watts = raw_p as f32 / 100.0;
                let id = format!("aquacomputer:{slug}:fan{}_power", idx + 1);
                if watts < 200.0 && (watts > 0.05 || state.signals.contains_key(&id)) {
                    let label = format!("Fan {} Power", idx + 1);
                    state.upsert(&id, src, &label, "W", watts);
                }
            }
        }
    }

    true
}

/// Runs a dedicated background polling loop reading 1 Hz HID input reports from all Aquacomputer controllers.
pub fn run_sensor_loop(state: Arc<RwLock<TelemetryState>>, stop: Arc<AtomicBool>) {
    let mut devices: Vec<OpenAqc> = Vec::new();
    let mut buf = [0u8; 512];
    let mut rescan_ticks = 0u32;

    while !stop.load(Ordering::Relaxed) {
        if devices.is_empty() || rescan_ticks >= 30 {
            rescan_ticks = 0;
            if let Ok(api) = HidApi::new() {
                if devices.is_empty() {
                    devices = open_all_aqc(&api);
                    if let Ok(mut guard) = state.write() {
                        guard.aquacomputer_devices = devices
                            .iter()
                            .map(|d| AqcDeviceSummary {
                                kind_slug: d.spec.slug.to_string(),
                                display_name: d.spec.name.to_string(),
                                serial: d.serial.clone(),
                                firmware: d.firmware,
                                connected: true,
                            })
                            .collect();
                    }
                }
            }
        }

        if devices.is_empty() {
            rescan_ticks += 1;
            thread::sleep(Duration::from_millis(500));
            continue;
        }

        let mut had_error = false;
        let mut updated_summaries = Vec::with_capacity(devices.len());

        for aqc in &mut devices {
            match aqc.dev.read_timeout(&mut buf, 400) {
                Ok(n) if n > 0 => {
                    if let Ok(mut guard) = state.write() {
                        parse_status_report(aqc, &buf[..n], &mut guard);
                    }
                }
                Ok(_) => {} // Timeout, device publishes every ~1000ms
                Err(_) => {
                    had_error = true;
                }
            }
            updated_summaries.push(AqcDeviceSummary {
                kind_slug: aqc.spec.slug.to_string(),
                display_name: aqc.spec.name.to_string(),
                serial: aqc.serial.clone(),
                firmware: aqc.firmware,
                connected: !had_error,
            });
        }

        if let Ok(mut guard) = state.write() {
            guard.aquacomputer_devices = updated_summaries;
        }

        if had_error {
            devices.clear();
            thread::sleep(Duration::from_secs(1));
        }
    }
}

/// One-shot diagnostic helper (used by CLI `--probe`) to read a single Aquacomputer HID packet.
pub fn probe_once(api: &HidApi) -> Vec<(String, Vec<(String, f32, String)>)> {
    let mut out = Vec::new();
    let mut opened = open_all_aqc(api);
    let mut buf = [0u8; 512];
    for aqc in &mut opened {
        let mut tmp_state = TelemetryState::default();
        // Device emits report once per second; wait up to 2.2s for a status report
        for _ in 0..3 {
            if let Ok(n) = aqc.dev.read_timeout(&mut buf, 800) {
                if n > 0 && parse_status_report(aqc, &buf[..n], &mut tmp_state) {
                    break;
                }
            }
        }
        let readings = tmp_state
            .signals
            .values()
            .map(|s| (s.label.clone(), s.value, s.unit.clone()))
            .collect();
        out.push((
            format!(
                "{} (SN: {}, FW: {})",
                aqc.spec.name, aqc.serial, aqc.firmware
            ),
            readings,
        ));
    }
    out
}
