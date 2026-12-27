#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
use flate2::read::GzDecoder;
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const APP_NAME: &str = "LumaRGB";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
const PAYLOAD_GZ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/luma-rgb.exe.gz"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WizardMode {
    Install,
    Uninstall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Options,
    Done,
    Error,
}

struct SetupApp {
    mode: WizardMode,
    stage: Stage,
    install_dir: String,
    create_start_menu: bool,
    create_desktop: bool,
    add_to_path: bool,
    auto_start: bool,
    launch_after: bool,
    remove_config: bool,
    status_log: Vec<String>,
    error_message: Option<String>,
}

fn default_install_dir() -> String {
    if let Ok(local) = env::var("LOCALAPPDATA") {
        return PathBuf::from(local)
            .join("Programs")
            .join(APP_NAME)
            .to_string_lossy()
            .to_string();
    }
    r"C:\Program Files\LumaRGB".to_string()
}

fn run_hidden_powershell(script: &str) -> Result<String, String> {
    let mut cmd = Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = cmd
        .output()
        .map_err(|e| format!("Failed to run PowerShell helper: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            format!("PowerShell exited with {}", out.status)
        } else {
            stderr
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn ps_escape(s: &str) -> String {
    s.replace('\'', "''")
}

fn generate_ico_bytes() -> Result<Vec<u8>, String> {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let cx = 15.5f32;
    let cy = 15.5f32;

    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = ((y * size + x) * 4) as usize;
            if dist <= 14.5 {
                let angle = dy.atan2(dx).to_degrees().rem_euclid(360.0);
                let ring = ((dist - 5.0) / 9.5).clamp(0.0, 1.0);
                let (r, g, b) = hsv_to_rgb(angle, 0.9, 1.0);
                let core = (1.0 - ring).powf(2.2);
                let alpha = if dist > 13.0 {
                    ((14.5 - dist) / 1.5 * 255.0).clamp(0.0, 255.0) as u8
                } else {
                    255
                };
                rgba[idx] = (r as f32 + (255.0 - r as f32) * core).min(255.0) as u8;
                rgba[idx + 1] = (g as f32 + (255.0 - g as f32) * core).min(255.0) as u8;
                rgba[idx + 2] = (b as f32 + (255.0 - b as f32) * core).min(255.0) as u8;
                rgba[idx + 3] = alpha;
            }
        }
    }

    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, size, size);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("PNG header error: {e}"))?;
        writer
            .write_image_data(&rgba)
            .map_err(|e| format!("PNG write error: {e}"))?;
    }

    // Wrap PNG in standard single-entry Windows ICO container
    let mut ico = Vec::with_capacity(22 + png_bytes.len());
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    ico.extend_from_slice(&1u16.to_le_bytes()); // count = 1
    ico.push(32); // width
    ico.push(32); // height
    ico.push(0); // palette
    ico.push(0); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // planes
    ico.extend_from_slice(&32u16.to_le_bytes()); // bpp
    ico.extend_from_slice(&(png_bytes.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes()); // offset
    ico.extend_from_slice(&png_bytes);
    Ok(ico)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h {
        h if h < 60.0 => (c, x, 0.0),
        h if h < 120.0 => (x, c, 0.0),
        h if h < 180.0 => (0.0, c, x),
        h if h < 240.0 => (0.0, x, c),
        h if h < 300.0 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (
        ((r + m) * 255.0) as u8,
        ((g + m) * 255.0) as u8,
        ((b + m) * 255.0) as u8,
    )
}

fn perform_install(
    install_dir: &Path,
    create_start_menu: bool,
    create_desktop: bool,
    add_to_path: bool,
    auto_start: bool,
) -> Result<Vec<String>, String> {
    let mut log = Vec::new();

    // Stop any running LumaRGB instance so we can overwrite cleanly
    let _ = run_hidden_powershell(
        "Get-Process -Name 'luma-rgb' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 250",
    );

    fs::create_dir_all(install_dir)
        .map_err(|e| format!("Could not create '{}': {e}", install_dir.display()))?;

    // Decompress embedded luma-rgb.exe
    let mut decoder = GzDecoder::new(PAYLOAD_GZ);
    let mut exe_bytes = Vec::new();
    decoder
        .read_to_end(&mut exe_bytes)
        .map_err(|e| format!("Failed to decompress payload: {e}"))?;

    let target_exe = install_dir.join("luma-rgb.exe");
    fs::write(&target_exe, &exe_bytes)
        .map_err(|e| format!("Failed to write '{}': {e}", target_exe.display()))?;
    log.push(format!(
        "Installed {} ({} KB)",
        target_exe.display(),
        exe_bytes.len() / 1024
    ));

    // Write application icon
    let icon_path = install_dir.join("luma-rgb.ico");
    let ico = generate_ico_bytes()?;
    fs::write(&icon_path, ico)
        .map_err(|e| format!("Failed to write icon: {e}"))?;

    // Copy this installer binary into install_dir as LumaRGB-Uninstall.exe
    let uninstall_exe = install_dir.join("LumaRGB-Uninstall.exe");
    if let Ok(self_exe) = env::current_exe() {
        if self_exe != uninstall_exe {
            let _ = fs::copy(&self_exe, &uninstall_exe);
        }
    }

    let size_kb = (exe_bytes.len() / 1024).max(1);
    let dir_s = ps_escape(&install_dir.to_string_lossy());
    let exe_s = ps_escape(&target_exe.to_string_lossy());
    let ico_s = ps_escape(&icon_path.to_string_lossy());
    let uninst_s = ps_escape(&uninstall_exe.to_string_lossy());

    let mut ps = format!(
        "$Wsh = New-Object -ComObject WScript.Shell\n\
         $Dir = '{dir_s}'\n\
         $Exe = '{exe_s}'\n\
         $Ico = '{ico_s}'\n\
         $Uninst = '{uninst_s}'\n"
    );

    if create_start_menu {
        ps.push_str(
            "$Sm = Join-Path $env:APPDATA 'Microsoft\\Windows\\Start Menu\\Programs\\LumaRGB.lnk'\n\
             $s = $Wsh.CreateShortcut($Sm)\n\
             $s.TargetPath = $Exe; $s.WorkingDirectory = $Dir; $s.IconLocation = $Ico\n\
             $s.Description = 'LumaRGB — Hardware RGB Lighting Controller'; $s.Save()\n",
        );
        log.push("Created Start Menu shortcut".to_string());
    }

    if create_desktop {
        ps.push_str(
            "$Desk = Join-Path ([Environment]::GetFolderPath('Desktop')) 'LumaRGB.lnk'\n\
             $s = $Wsh.CreateShortcut($Desk)\n\
             $s.TargetPath = $Exe; $s.WorkingDirectory = $Dir; $s.IconLocation = $Ico\n\
             $s.Description = 'LumaRGB — Hardware RGB Lighting Controller'; $s.Save()\n",
        );
        log.push("Created Desktop shortcut".to_string());
    }

    if auto_start {
        ps.push_str(
            "$Su = Join-Path $env:APPDATA 'Microsoft\\Windows\\Start Menu\\Programs\\Startup\\LumaRGB.lnk'\n\
             $s = $Wsh.CreateShortcut($Su)\n\
             $s.TargetPath = $Exe; $s.Arguments = '--minimized'; $s.WorkingDirectory = $Dir; $s.IconLocation = $Ico\n\
             $s.Description = 'LumaRGB (Start Minimized)'; $s.Save()\n",
        );
        log.push("Enabled Start with Windows (minimized to tray)".to_string());
    }

    if add_to_path {
        ps.push_str(
            "$p = [Environment]::GetEnvironmentVariable('Path', 'User')\n\
             if (-not ($p -split ';' | Where-Object { $_ -ieq $Dir })) {\n\
               $np = if ([string]::IsNullOrWhiteSpace($p)) { $Dir } else { \"$p;$Dir\" }\n\
               [Environment]::SetEnvironmentVariable('Path', $np, 'User')\n\
             }\n",
        );
        log.push("Added install folder to user PATH".to_string());
    }

    // Register in Windows Add/Remove Programs (HKCU — no admin required)
    ps.push_str(&format!(
        "$Reg = 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\LumaRGB'\n\
         New-Item -Path $Reg -Force | Out-Null\n\
         Set-ItemProperty -Path $Reg -Name 'DisplayName' -Value '{APP_NAME}'\n\
         Set-ItemProperty -Path $Reg -Name 'DisplayVersion' -Value '{APP_VERSION}'\n\
         Set-ItemProperty -Path $Reg -Name 'Publisher' -Value '{APP_NAME}'\n\
         Set-ItemProperty -Path $Reg -Name 'InstallLocation' -Value $Dir\n\
         Set-ItemProperty -Path $Reg -Name 'DisplayIcon' -Value $Ico\n\
         Set-ItemProperty -Path $Reg -Name 'EstimatedSize' -Value {size_kb} -Type DWord\n\
         Set-ItemProperty -Path $Reg -Name 'UninstallString' -Value \"`\"$Uninst`\" --uninstall\"\n\
         Set-ItemProperty -Path $Reg -Name 'NoModify' -Value 1 -Type DWord\n\
         Set-ItemProperty -Path $Reg -Name 'NoRepair' -Value 1 -Type DWord\n"
    ));
    log.push("Registered in Windows Installed Apps".to_string());

    run_hidden_powershell(&ps)?;
    Ok(log)
}

fn perform_uninstall(install_dir: &Path, remove_config: bool) -> Result<Vec<String>, String> {
    let mut log = Vec::new();
    let dir_s = ps_escape(&install_dir.to_string_lossy());

    let mut ps = format!(
        "Get-Process -Name 'luma-rgb' -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue\n\
         Start-Sleep -Milliseconds 250\n\
         $Dir = '{dir_s}'\n\
         $Sm = Join-Path $env:APPDATA 'Microsoft\\Windows\\Start Menu\\Programs\\LumaRGB.lnk'\n\
         $Su = Join-Path $env:APPDATA 'Microsoft\\Windows\\Start Menu\\Programs\\Startup\\LumaRGB.lnk'\n\
         $Desk = Join-Path ([Environment]::GetFolderPath('Desktop')) 'LumaRGB.lnk'\n\
         Remove-Item -Force -ErrorAction SilentlyContinue $Sm, $Su, $Desk\n\
         Remove-Item -Recurse -Force -ErrorAction SilentlyContinue 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\LumaRGB'\n\
         $p = [Environment]::GetEnvironmentVariable('Path', 'User')\n\
         if ($p) {{\n\
           $f = ($p -split ';' | Where-Object {{ $_ -and ($_ -ine $Dir) }}) -join ';'\n\
           [Environment]::SetEnvironmentVariable('Path', $f, 'User')\n\
         }}\n\
         Remove-Item -Force -ErrorAction SilentlyContinue (Join-Path $Dir 'luma-rgb.exe'), (Join-Path $Dir 'luma-rgb.ico')\n"
    );

    if remove_config {
        if let Some(proj) = directories::ProjectDirs::from("io", "LumaRGB", "LumaRGB") {
            let cfg_dir = ps_escape(&proj.config_dir().to_string_lossy());
            ps.push_str(&format!(
                "Remove-Item -Recurse -Force -ErrorAction SilentlyContinue '{cfg_dir}'\n"
            ));
            log.push("Removed saved configuration & profiles".to_string());
        }
    }

    run_hidden_powershell(&ps)?;
    log.push("Removed LumaRGB binaries, shortcuts, PATH entry, and registry keys".to_string());

    // Schedule clean removal of install folder after this uninstaller process exits
    let cleanup = format!(
        "Start-Sleep -Seconds 2; Remove-Item -Recurse -Force -ErrorAction SilentlyContinue '{dir_s}'"
    );
    let mut bg = Command::new("powershell.exe");
    bg.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &cleanup]);
    #[cfg(windows)]
    bg.creation_flags(CREATE_NO_WINDOW);
    let _ = bg.spawn();

    Ok(log)
}

impl SetupApp {
    fn new(cc: &eframe::CreationContext<'_>, mode: WizardMode) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = Color32::from_rgb(16, 18, 24);
        visuals.panel_fill = Color32::from_rgb(16, 18, 24);
        visuals.widgets.active.bg_fill = Color32::from_rgb(37, 99, 235);
        visuals.selection.bg_fill = Color32::from_rgb(37, 99, 235);
        cc.egui_ctx.set_visuals(visuals);

        // If launched as LumaRGB-Uninstall.exe inside the install dir, prefill that dir
        let install_dir = if mode == WizardMode::Uninstall {
            env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string()))
                .unwrap_or_else(default_install_dir)
        } else {
            default_install_dir()
        };

        Self {
            mode,
            stage: Stage::Options,
            install_dir,
            create_start_menu: true,
            create_desktop: false,
            add_to_path: true,
            auto_start: false,
            launch_after: true,
            remove_config: false,
            status_log: Vec::new(),
            error_message: None,
        }
    }
}

impl eframe::App for SetupApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        egui::TopBottomPanel::top("header")
            .frame(
                egui::Frame::NONE
                    .fill(Color32::from_rgb(22, 26, 36))
                    .inner_margin(egui::Margin::symmetric(18, 14)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("LUMA")
                            .strong()
                            .size(22.0)
                            .color(Color32::from_rgb(96, 165, 250)),
                    );
                    ui.label(
                        RichText::new("RGB")
                            .strong()
                            .size(22.0)
                            .color(Color32::from_rgb(244, 114, 182)),
                    );
                    ui.add_space(8.0);
                    let subtitle = match self.mode {
                        WizardMode::Install => format!("Setup Wizard  •  v{APP_VERSION}"),
                        WizardMode::Uninstall => format!("Uninstaller  •  v{APP_VERSION}"),
                    };
                    ui.label(
                        RichText::new(subtitle)
                            .size(14.0)
                            .color(Color32::from_rgb(148, 163, 184)),
                    );
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(Color32::from_rgb(16, 18, 24))
                    .inner_margin(egui::Margin::same(18)),
            )
            .show(ctx, |ui| match self.stage {
                Stage::Options => match self.mode {
                    WizardMode::Install => {
                        ui.label(
                            RichText::new(
                                "Install LumaRGB — lightweight hardware RGB controller with Aquacomputer / GPU telemetry and astronomical day/night dimming.",
                            )
                            .color(Color32::from_rgb(203, 213, 225)),
                        );
                        ui.add_space(12.0);

                        egui::Frame::NONE
                            .fill(Color32::from_rgb(23, 27, 37))
                            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(42, 49, 66)))
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                ui.label(RichText::new("Install Location").strong());
                                ui.add_space(4.0);
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.install_dir)
                                        .desired_width(ui.available_width()),
                                );
                                ui.add_space(10.0);
                                ui.checkbox(
                                    &mut self.create_start_menu,
                                    "Create Start Menu shortcut",
                                );
                                ui.checkbox(&mut self.create_desktop, "Create Desktop shortcut");
                                ui.checkbox(
                                    &mut self.add_to_path,
                                    "Add LumaRGB to user PATH (enables `luma-rgb --probe`)",
                                );
                                ui.checkbox(
                                    &mut self.auto_start,
                                    "Start minimized to system tray on Windows login",
                                );
                            });

                        ui.add_space(16.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let install_btn = egui::Button::new(
                                RichText::new("Install LumaRGB").strong().color(Color32::WHITE),
                            )
                            .min_size(Vec2::new(140.0, 34.0))
                            .fill(Color32::from_rgb(37, 99, 235));
                            if ui.add(install_btn).clicked() {
                                let dir = PathBuf::from(self.install_dir.trim());
                                match perform_install(
                                    &dir,
                                    self.create_start_menu,
                                    self.create_desktop,
                                    self.add_to_path,
                                    self.auto_start,
                                ) {
                                    Ok(log) => {
                                        self.status_log = log;
                                        self.stage = Stage::Done;
                                    }
                                    Err(e) => {
                                        self.error_message = Some(e);
                                        self.stage = Stage::Error;
                                    }
                                }
                            }
                            if ui
                                .add(egui::Button::new("Cancel").min_size(Vec2::new(90.0, 34.0)))
                                .clicked()
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    }
                    WizardMode::Uninstall => {
                        ui.label(
                            RichText::new("Remove LumaRGB from this computer?")
                                .size(15.0)
                                .strong(),
                        );
                        ui.add_space(8.0);
                        ui.label(format!("Folder: {}", self.install_dir));
                        ui.add_space(8.0);
                        ui.checkbox(
                            &mut self.remove_config,
                            "Also delete saved lighting profiles & settings",
                        );
                        ui.add_space(18.0);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let btn = egui::Button::new(
                                RichText::new("Uninstall").strong().color(Color32::WHITE),
                            )
                            .min_size(Vec2::new(120.0, 34.0))
                            .fill(Color32::from_rgb(220, 38, 38));
                            if ui.add(btn).clicked() {
                                let dir = PathBuf::from(self.install_dir.trim());
                                match perform_uninstall(&dir, self.remove_config) {
                                    Ok(log) => {
                                        self.status_log = log;
                                        self.stage = Stage::Done;
                                    }
                                    Err(e) => {
                                        self.error_message = Some(e);
                                        self.stage = Stage::Error;
                                    }
                                }
                            }
                            if ui
                                .add(egui::Button::new("Cancel").min_size(Vec2::new(90.0, 34.0)))
                                .clicked()
                            {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        });
                    }
                },
                Stage::Done => {
                    let heading = match self.mode {
                        WizardMode::Install => "LumaRGB Installed Successfully!",
                        WizardMode::Uninstall => "LumaRGB Uninstalled",
                    };
                    ui.label(
                        RichText::new(heading)
                            .size(16.0)
                            .strong()
                            .color(Color32::from_rgb(52, 211, 153)),
                    );
                    ui.add_space(8.0);
                    egui::Frame::NONE
                        .fill(Color32::from_rgb(20, 24, 33))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(egui::Margin::same(10))
                        .show(ui, |ui| {
                            for line in &self.status_log {
                                ui.label(RichText::new(format!("• {line}")).small());
                            }
                        });

                    if self.mode == WizardMode::Install {
                        ui.add_space(10.0);
                        ui.checkbox(&mut self.launch_after, "Launch LumaRGB when setup closes");
                    }

                    ui.add_space(14.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let finish = egui::Button::new(
                            RichText::new("Finish").strong().color(Color32::WHITE),
                        )
                        .min_size(Vec2::new(110.0, 34.0))
                        .fill(Color32::from_rgb(37, 99, 235));
                        if ui.add(finish).clicked() {
                            if self.mode == WizardMode::Install && self.launch_after {
                                let exe = PathBuf::from(self.install_dir.trim()).join("luma-rgb.exe");
                                let _ = Command::new(exe).spawn();
                            }
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                }
                Stage::Error => {
                    ui.label(
                        RichText::new("Setup Encountered an Error")
                            .size(16.0)
                            .strong()
                            .color(Color32::from_rgb(248, 113, 113)),
                    );
                    ui.add_space(8.0);
                    if let Some(ref e) = self.error_message {
                        ui.label(e);
                    }
                    ui.add_space(14.0);
                    if ui.button("Close").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                }
            });
    }
}

fn main() -> eframe::Result<()> {
    let args: Vec<String> = env::args().collect();
    let is_uninstall = args.iter().any(|a| a == "--uninstall");
    let is_silent = args.iter().any(|a| a == "--silent");

    if is_silent {
        let dir = PathBuf::from(default_install_dir());
        let res = if is_uninstall {
            perform_uninstall(&dir, false)
        } else {
            perform_install(&dir, true, false, true, false)
        };
        if let Err(e) = res {
            eprintln!("LumaRGB setup error: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let mode = if is_uninstall {
        WizardMode::Uninstall
    } else {
        WizardMode::Install
    };

    let title = match mode {
        WizardMode::Install => "LumaRGB Setup",
        WizardMode::Uninstall => "Uninstall LumaRGB",
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([520.0, 360.0])
            .with_resizable(false),
        ..Default::default()
    };

    eframe::run_native(
        title,
        options,
        Box::new(move |cc| Ok(Box::new(SetupApp::new(cc, mode)))),
    )
}
