#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod devices;
mod effects;
mod engine;
mod hid_db;
mod platform;
mod sensors;
mod shared;
mod solar;
mod tray;
mod ui;

use crate::config::AppConfig;
use crate::devices::RgbDevice;
use chrono::Local;
use hidapi::HidApi;
use std::sync::Arc;

#[cfg(windows)]
fn attach_parent_console() {
    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn run_probe() {
    println!("=== LumaRGB Hardware & Sensor Probe ===");
    let api = match HidApi::new() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Failed to initialize HID API: {e}");
            return;
        }
    };

    println!("\n[1] USB HID Devices Matched in RGB/Cooling Database:");
    let scanned = hid_db::scan_hid_devices(&api);
    for d in &scanned {
        println!(
            "  {:04X}:{:04X} | {:<14} | {:<40} | UP=0x{:04X} U=0x{:02X} | {}",
            d.vid,
            d.pid,
            d.manufacturer,
            d.db_match.as_deref().unwrap_or(&d.product),
            d.usage_page,
            d.usage,
            d.support.map(|s| s.label()).unwrap_or("-")
        );
    }

    println!("\n[2] Native RGB Controllers:");
    match devices::asrock_polychrome::discover(&api) {
        (asrocks, warnings) => {
            for w in &warnings {
                println!("  ASRock probe warning: {w}");
            }
            if asrocks.is_empty() {
                println!("  (none found for ASRock Polychrome USB)");
            }
            for dev in asrocks {
                let desc = dev.descriptor();
                println!("  Controller: {} [{}]", desc.name, desc.backend);
                for z in &desc.zones {
                    println!(
                        "    Zone {}: {} — {} LEDs (resizable={})",
                        z.index, z.name, z.led_count, z.resizable
                    );
                }
            }
        }
    }

    let (lamps, warnings) = devices::lamp_array::discover(&api);
    for w in &warnings {
        println!("  {w}");
    }
    for l in lamps {
        let desc = l.descriptor();
        println!(
            "  LampArray: {} ({} LEDs)",
            desc.name,
            desc.total_leds()
        );
    }

    println!("\n[3] Aquacomputer Live HID Telemetry:");
    let aqc_readings = sensors::aquacomputer::probe_once(&api);
    if aqc_readings.is_empty() {
        println!("  (no Aquacomputer HID controllers found)");
    } else {
        for (name, readings) in aqc_readings {
            println!("  {name}:");
            if readings.is_empty() {
                println!("    (no active sensors reported within timeout)");
            }
            for (label, val, unit) in readings {
                println!("    {label:<20}: {val:.2} {unit}");
            }
        }
    }

    println!("\n[4] NVIDIA GPU (NVML):");
    if let Some(gpu) = sensors::nvml::NvmlMonitor::try_init() {
        if let Some(s) = gpu.sample() {
            println!(
                "  {} — Temp: {:.1} °C, Load: {:.0}%, Power: {}",
                gpu.gpu_name,
                s.temp_c,
                s.util_pct,
                s.power_w
                    .map(|w| format!("{w:.1} W"))
                    .unwrap_or_else(|| "N/A".to_string())
            );
        }
    } else {
        println!("  (NVML unavailable)");
    }

    println!("\n[5] Day/Night Solar Calculation:");
    let cfg = AppConfig::load();
    let st = solar::evaluate(&cfg.day_night, Local::now());
    println!(
        "  Location: {} ({:.4}, {:.4})",
        cfg.day_night.location_name, cfg.day_night.latitude, cfg.day_night.longitude
    );
    println!(
        "  Now: {} | Sunrise: {} | Sunset: {} | Elevation: {:+.1}° | Phase: {} | Brightness Mult: {:.0}%",
        solar::format_hour(st.local_hour),
        st.sunrise_hour
            .map(solar::format_hour)
            .unwrap_or_else(|| "N/A".to_string()),
        st.sunset_hour
            .map(solar::format_hour)
            .unwrap_or_else(|| "N/A".to_string()),
        st.solar_elevation_deg,
        st.phase_label,
        st.brightness_multiplier * 100.0
    );
}

fn main() -> eframe::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--probe") {
        #[cfg(windows)]
        attach_parent_console();
        run_probe();
        return Ok(());
    }

    let start_minimized = args.iter().any(|a| a == "--minimized");
    let Some(instance) =
        platform::InstanceGuard::acquire("Local\\LumaRGB.ShowWindow", !start_minimized)
    else {
        log::info!("LumaRGB is already running");
        return Ok(());
    };

    // The engine, sensors and tray live for the whole process. The window does not: closing it
    // to the tray really ends it, because eframe never updates a hidden window on Windows.
    let cfg = AppConfig::load();
    let sensors = sensors::SensorHub::start();
    let engine = engine::RgbEngine::start(cfg.clone(), Arc::clone(&sensors.state));
    let shared = Arc::new(shared::Shared::new(cfg, engine.cmd_tx.clone()));
    let tray = {
        let shared = Arc::clone(&shared);
        tray::TrayController::try_new(move |action| shared.apply_tray_action(action))
    };
    {
        let shared = Arc::clone(&shared);
        instance.listen(move || shared.request_show());
    }
    let _power_watcher = {
        let shared = Arc::clone(&shared);
        platform::PowerWatcher::start(move |ev| match ev {
            platform::PowerEvent::Suspend => {
                let (ack_tx, ack_rx) = std::sync::mpsc::channel();
                shared.send(engine::EngineCommand::Suspend(ack_tx));
                let _ = ack_rx.recv_timeout(std::time::Duration::from_millis(1500));
            }
            platform::PowerEvent::Resume => {
                shared.send(engine::EngineCommand::Resume);
            }
            platform::PowerEvent::Shutdown => {
                let (ack_tx, ack_rx) = std::sync::mpsc::channel();
                shared.send(engine::EngineCommand::Suspend(ack_tx));
                let _ = ack_rx.recv_timeout(std::time::Duration::from_millis(1500));
                shared.request_quit();
            }
        })
    };

    let mut result = Ok(());
    let mut open_window = !start_minimized || tray.is_none();
    loop {
        if open_window {
            shared.take_show_request();
            result = run_window(&shared, &engine, &sensors);
            shared.set_window(None);
            if result.is_err() || tray.is_none() || !shared.config().minimize_to_tray {
                break;
            }
        }
        platform::pump_until(|| shared.show_requested() || shared.quit_requested());
        if shared.quit_requested() {
            break;
        }
        open_window = true;
    }
    result
}

fn run_window(
    shared: &Arc<shared::Shared>,
    engine: &engine::RgbEngine,
    sensors: &sensors::SensorHub,
) -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LumaRGB")
            .with_inner_size([1020.0, 720.0])
            .with_min_inner_size([840.0, 580.0]),
        ..Default::default()
    };
    let shared = Arc::clone(shared);
    let snapshot = Arc::clone(&engine.snapshot);
    let telemetry = Arc::clone(&sensors.state);
    eframe::run_native(
        "LumaRGB",
        options,
        Box::new(move |cc| Ok(Box::new(ui::LumaApp::new(cc, shared, snapshot, telemetry)))),
    )
}
