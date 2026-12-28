use crate::config::{
    AppConfig, DayNightOverride, EffectConfig, EffectKind, GradientStop, LightingProfile,
    NightModeType, Rgb,
};
use crate::effects;
use crate::engine::{EngineCommand, EngineSnapshot};
use crate::hid_db::DriverSupport;
use crate::platform;
use crate::sensors::{SignalReading, TelemetryState};
use crate::shared::Shared;
use crate::solar::{self, CITY_PRESETS};
use chrono::Local;
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Lighting,
    Signals,
    DayNight,
    Hardware,
}

pub struct LumaApp {
    cfg: AppConfig,
    dirty_config: bool,
    last_save: Instant,
    tab: Tab,
    /// Selected zone key `<device_id>::<zone_name>` or None for Global Effect
    selected_zone_key: Option<String>,
    new_profile_name: String,
    auto_start: bool,
    auto_start_error: Option<String>,
    shared: Arc<Shared>,
    snapshot: Arc<RwLock<EngineSnapshot>>,
    telemetry: Arc<RwLock<TelemetryState>>,
}

impl LumaApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        shared: Arc<Shared>,
        snapshot: Arc<RwLock<EngineSnapshot>>,
        telemetry: Arc<RwLock<TelemetryState>>,
    ) -> Self {
        configure_style(&cc.egui_ctx);
        shared.set_window(Some(cc.egui_ctx.clone()));

        Self {
            cfg: shared.config(),
            dirty_config: false,
            last_save: Instant::now(),
            tab: Tab::Lighting,
            selected_zone_key: None,
            new_profile_name: String::new(),
            auto_start: platform::is_auto_start_enabled(),
            auto_start_error: None,
            shared,
            snapshot,
            telemetry,
        }
    }

    fn mark_changed(&mut self) {
        self.dirty_config = true;
        self.shared.set_config(&self.cfg);
    }

    fn handle_tray_requests(&mut self, ctx: &egui::Context) {
        if let Some(cfg) = self.shared.take_tray_config() {
            self.cfg = cfg;
        }
        if self.shared.quit_requested() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.shared.take_show_request() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }
}

impl Drop for LumaApp {
    fn drop(&mut self) {
        // The window is closing: don't lose edits still waiting for the debounced save.
        if self.dirty_config {
            self.cfg.save();
        }
    }
}

fn configure_style(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::from_rgb(16, 18, 24);
    visuals.panel_fill = Color32::from_rgb(16, 18, 24);
    visuals.faint_bg_color = Color32::from_rgb(24, 27, 36);
    visuals.extreme_bg_color = Color32::from_rgb(11, 13, 18);
    visuals.widgets.noninteractive.bg_fill = Color32::from_rgb(26, 29, 39);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(33, 38, 52);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(46, 54, 74);
    visuals.widgets.active.bg_fill = Color32::from_rgb(56, 130, 246);
    visuals.selection.bg_fill = Color32::from_rgb(37, 99, 235);
    ctx.set_visuals(visuals);
}

fn to_color32(c: Rgb) -> Color32 {
    Color32::from_rgb(c.r, c.g, c.b)
}

fn rgb_picker(ui: &mut egui::Ui, label: &str, color: &mut Rgb) -> bool {
    let mut arr = color.to_f32_array();
    let mut changed = false;
    ui.horizontal(|ui| {
        if ui.color_edit_button_rgb(&mut arr).changed() {
            *color = Rgb::from_f32_array(arr);
            changed = true;
        }
        ui.label(label);
        ui.label(
            RichText::new(color.to_hex())
                .monospace()
                .small()
                .color(Color32::GRAY),
        );
    });
    changed
}

fn card_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(Color32::from_rgb(23, 26, 35))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(42, 48, 64)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::same(12))
}

impl eframe::App for LumaApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_tray_requests(ctx);

        // Debounced auto-save every 1.2s when config changes
        if self.dirty_config && self.last_save.elapsed() > Duration::from_millis(1200) {
            self.cfg.save();
            self.dirty_config = false;
            self.last_save = Instant::now();
        }

        let snap = self
            .snapshot
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let telem = self
            .telemetry
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();

        // Top Navigation & Status Header
        egui::TopBottomPanel::top("top_bar")
            .frame(
                egui::Frame::NONE
                    .fill(Color32::from_rgb(20, 23, 31))
                    .inner_margin(egui::Margin::symmetric(14, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("LUMA")
                            .strong()
                            .size(18.0)
                            .color(Color32::from_rgb(96, 165, 250)),
                    );
                    ui.label(
                        RichText::new("RGB")
                            .strong()
                            .size(18.0)
                            .color(Color32::from_rgb(244, 114, 182)),
                    );
                    ui.add_space(16.0);

                    for (tab, title) in [
                        (Tab::Lighting, "Lighting"),
                        (Tab::Signals, "Signals & Reactive"),
                        (Tab::DayNight, "Day & Night"),
                        (Tab::Hardware, "Hardware & HID DB"),
                    ] {
                        let selected = self.tab == tab;
                        let btn = egui::Button::new(
                            RichText::new(title).color(if selected {
                                Color32::WHITE
                            } else {
                                Color32::from_rgb(175, 185, 205)
                            }),
                        )
                        .fill(if selected {
                            Color32::from_rgb(37, 99, 235)
                        } else {
                            Color32::TRANSPARENT
                        })
                        .corner_radius(CornerRadius::same(6));
                        if ui.add(btn).clicked() {
                            self.tab = tab;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Quick Pause / Resume
                        let pause_lbl = if snap.paused { "Resume" } else { "Pause" };
                        if ui.button(pause_lbl).clicked() {
                            self.shared
                                .send(EngineCommand::SetPaused(!snap.paused));
                        }

                        // Effective output brightness badge
                        let eff_pct = (snap.effective_brightness * 100.0).round() as u32;
                        ui.label(
                            RichText::new(format!(
                                "Output: {eff_pct}%  •  {}",
                                snap.solar.phase_label
                            ))
                            .small()
                            .color(Color32::from_rgb(148, 163, 184)),
                        );

                        // Live coolant/primary signal readout in header
                        if let Some((_id, val, unit)) =
                            telem.resolve_signal_value(&self.cfg.signal_color.signal_id)
                        {
                            ui.label(
                                RichText::new(format!("Signal: {val:.1} {unit}"))
                                    .small()
                                    .strong()
                                    .color(Color32::from_rgb(52, 211, 153)),
                            );
                        } else {
                            ui.label(
                                RichText::new("Signal: unavailable")
                                    .small()
                                    .color(Color32::from_rgb(250, 204, 21)),
                            );
                        }
                    });
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                Tab::Lighting => self.render_lighting_tab(ui, &snap, &telem),
                Tab::Signals => self.render_signals_tab(ui, &telem),
                Tab::DayNight => self.render_day_night_tab(ui, &snap),
                Tab::Hardware => self.render_hardware_tab(ui, &snap, &telem),
            });
        });

        // Smooth UI animation repaint (~20 FPS when visible)
        ctx.request_repaint_after(Duration::from_millis(50));
    }
}

impl LumaApp {
    fn render_lighting_tab(
        &mut self,
        ui: &mut egui::Ui,
        snap: &EngineSnapshot,
        _telem: &TelemetryState,
    ) {
        let mut changed = false;

        // Top master control + profile bar
        card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Master Brightness").strong());
                let mut pct = self.cfg.master_brightness * 100.0;
                if ui
                    .add(egui::Slider::new(&mut pct, 0.0..=100.0).suffix("%").fixed_decimals(0))
                    .changed()
                {
                    self.cfg.master_brightness = pct / 100.0;
                    changed = true;
                }
                if ui.small_button("100%").clicked() {
                    self.cfg.master_brightness = 1.0;
                    changed = true;
                }
                if ui.small_button("25%").clicked() {
                    self.cfg.master_brightness = 0.25;
                    changed = true;
                }
                if ui.small_button("Off").clicked() {
                    self.cfg.master_brightness = 0.0;
                    changed = true;
                }

                ui.separator();

                ui.label(RichText::new("Profile:").strong());
                let active_label = self
                    .cfg
                    .active_profile
                    .clone()
                    .unwrap_or_else(|| "Custom".to_string());
                egui::ComboBox::from_id_salt("profile_select")
                    .selected_text(active_label)
                    .show_ui(ui, |ui| {
                        let profiles = self.cfg.profiles.clone();
                        for p in profiles {
                            if ui
                                .selectable_label(
                                    self.cfg.active_profile.as_deref() == Some(p.name.as_str()),
                                    &p.name,
                                )
                                .clicked()
                            {
                                self.cfg.global_effect = p.global_effect;
                                self.cfg.zone_overrides = p.zone_overrides;
                                self.cfg.signal_color = p.signal_color;
                                self.cfg.signal_brightness = p.signal_brightness;
                                self.cfg.active_profile = Some(p.name);
                                changed = true;
                            }
                        }
                    });

                ui.add(
                    egui::TextEdit::singleline(&mut self.new_profile_name)
                        .desired_width(120.0)
                        .hint_text("Save profile as..."),
                );
                if ui.button("Save").clicked() {
                    let name = self.new_profile_name.trim().to_string();
                    if !name.is_empty() {
                        let prof = LightingProfile {
                            name: name.clone(),
                            global_effect: self.cfg.global_effect.clone(),
                            zone_overrides: self.cfg.zone_overrides.clone(),
                            signal_color: self.cfg.signal_color.clone(),
                            signal_brightness: self.cfg.signal_brightness.clone(),
                        };
                        self.cfg.profiles.retain(|p| p.name != name);
                        self.cfg.profiles.push(prof);
                        self.cfg.active_profile = Some(name);
                        self.new_profile_name.clear();
                        changed = true;
                    }
                }
            });
        });

        ui.add_space(10.0);

        ui.columns(2, |cols| {
            // LEFT COLUMN: Effect Editor (Global or Per-Zone Override)
            cols[0].vertical(|ui| {
                card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let target_title = match &self.selected_zone_key {
                            None => "Global Lighting Effect".to_string(),
                            Some(k) => format!("Zone Override: {}", k.split("::").nth(1).unwrap_or(k)),
                        };
                        ui.label(RichText::new(target_title).strong().size(15.0));

                        if let Some(ref key) = self.selected_zone_key.clone() {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.small_button("Back to Global").clicked() {
                                    self.selected_zone_key = None;
                                }
                                if self.cfg.zone_overrides.contains_key(key)
                                    && ui.small_button("Clear Override").clicked()
                                {
                                    self.cfg.zone_overrides.remove(key);
                                    changed = true;
                                }
                            });
                        }
                    });

                    ui.add_space(6.0);

                    let mut working_effect: EffectConfig = match &self.selected_zone_key {
                        None => self.cfg.global_effect.clone(),
                        Some(k) => self
                            .cfg
                            .zone_overrides
                            .get(k)
                            .cloned()
                            .unwrap_or_else(|| self.cfg.global_effect.clone()),
                    };

                    let mut eff_changed = false;

                    // Effect grid buttons
                    egui::Grid::new("effect_grid")
                        .num_columns(3)
                        .spacing([6.0, 6.0])
                        .show(ui, |ui| {
                            for (idx, kind) in EffectKind::ALL.iter().enumerate() {
                                let selected = working_effect.kind == *kind;
                                let btn = egui::Button::new(kind.label())
                                    .min_size(Vec2::new(125.0, 28.0))
                                    .fill(if selected {
                                        Color32::from_rgb(37, 99, 235)
                                    } else {
                                        Color32::from_rgb(31, 36, 48)
                                    });
                                if ui.add(btn).clicked() {
                                    working_effect.kind = *kind;
                                    eff_changed = true;
                                }
                                if (idx + 1) % 3 == 0 {
                                    ui.end_row();
                                }
                            }
                        });

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Colors
                    if matches!(
                        working_effect.kind,
                        EffectKind::Solid
                            | EffectKind::Breathing
                            | EffectKind::DualGradient
                            | EffectKind::Comet
                            | EffectKind::Sparkle
                    ) {
                        if rgb_picker(ui, "Primary Color", &mut working_effect.primary_color) {
                            eff_changed = true;
                        }
                    }

                    if matches!(
                        working_effect.kind,
                        EffectKind::DualGradient | EffectKind::Comet | EffectKind::Sparkle
                    ) {
                        if rgb_picker(ui, "Secondary Color", &mut working_effect.secondary_color) {
                            eff_changed = true;
                        }
                    }

                    // Quick color swatches for Solid/Breathing/etc.
                    if matches!(
                        working_effect.kind,
                        EffectKind::Solid | EffectKind::Breathing | EffectKind::Comet
                    ) {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Presets:").small().color(Color32::GRAY));
                            for (name, c) in [
                                ("Amber", Rgb::new(255, 85, 10)),
                                ("Ice", Rgb::new(0, 175, 255)),
                                ("Emerald", Rgb::new(16, 220, 130)),
                                ("Violet", Rgb::new(150, 50, 255)),
                                ("Crimson", Rgb::new(255, 25, 45)),
                                ("Warm White", Rgb::new(255, 210, 155)),
                            ] {
                                let swatch = egui::Button::new(RichText::new(name).small())
                                    .fill(Color32::from_rgb(
                                        (c.r as u16 / 3) as u8,
                                        (c.g as u16 / 3) as u8,
                                        (c.b as u16 / 3) as u8,
                                    ))
                                    .stroke(Stroke::new(1.0_f32, to_color32(c)));
                                if ui.add(swatch).clicked() {
                                    working_effect.primary_color = c;
                                    eff_changed = true;
                                }
                            }
                        });
                    }

                    if matches!(
                        working_effect.kind,
                        EffectKind::SignalGradient | EffectKind::SignalMeter
                    ) {
                        ui.label(
                            RichText::new(format!(
                                "Driven by hardware signal '{}'. Configure gradient stops in the 'Signals & Reactive' tab.",
                                self.cfg.signal_color.signal_id
                            ))
                            .small()
                            .color(Color32::from_rgb(148, 163, 184)),
                        );
                    }

                    ui.add_space(6.0);

                    if working_effect.kind.is_animated() {
                        if ui
                            .add(
                                egui::Slider::new(&mut working_effect.speed, 0.1..=4.0)
                                    .text("Animation Speed"),
                            )
                            .changed()
                        {
                            eff_changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut working_effect.spread, 0.2..=3.0)
                                    .text("Spatial Spread"),
                            )
                            .changed()
                        {
                            eff_changed = true;
                        }
                        if ui
                            .checkbox(&mut working_effect.reverse, "Reverse Direction")
                            .changed()
                        {
                            eff_changed = true;
                        }
                    }

                    let mut z_bright = working_effect.brightness * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut z_bright, 0.0..=100.0)
                                .suffix("%")
                                .fixed_decimals(0)
                                .text("Zone / Effect Brightness"),
                        )
                        .changed()
                    {
                        working_effect.brightness = z_bright / 100.0;
                        eff_changed = true;
                    }

                    if eff_changed {
                        match &self.selected_zone_key {
                            None => self.cfg.global_effect = working_effect,
                            Some(k) => {
                                self.cfg.zone_overrides.insert(k.clone(), working_effect);
                            }
                        }
                        self.cfg.active_profile = None;
                        changed = true;
                    }
                });
            });

            // RIGHT COLUMN: Devices & Live LED Zone Strips
            cols[1].vertical(|ui| {
                card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "Active RGB Controllers ({})",
                                snap.devices.len()
                            ))
                            .strong()
                            .size(15.0),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Rescan").clicked() {
                                self.shared.send(EngineCommand::Rescan);
                            }
                        });
                    });

                    ui.add_space(6.0);

                    if snap.devices.is_empty() {
                        ui.label(
                            RichText::new("No active RGB hardware detected yet. Check the 'Hardware & HID DB' tab to inspect HID devices, enable Virtual Preview, or connect to OpenRGB SDK.")
                                .color(Color32::from_rgb(180, 190, 210)),
                        );
                    }

                    for dev in &snap.devices {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&dev.name).strong());
                                ui.label(
                                    RichText::new(format!("[{}]", dev.backend))
                                        .small()
                                        .color(Color32::from_rgb(148, 163, 184)),
                                );
                            });

                            if let Some(Some(err)) = snap.device_errors.get(&dev.id) {
                                ui.label(
                                    RichText::new(format!("Warning: {err}"))
                                        .small()
                                        .color(Color32::from_rgb(248, 113, 113)),
                                );
                            }

                            let preview_all = snap
                                .previews
                                .get(&dev.id)
                                .map(|v| v.as_slice())
                                .unwrap_or(&[]);
                            let mut cursor = 0usize;

                            for z in &dev.zones {
                                let z_key = format!("{}::{}", dev.id, z.name);
                                let z_slice = preview_all
                                    .get(cursor..cursor + z.led_count)
                                    .unwrap_or(&[]);
                                cursor += z.led_count;

                                let is_selected =
                                    self.selected_zone_key.as_deref() == Some(z_key.as_str());
                                let has_override = self.cfg.zone_overrides.contains_key(&z_key);
                                let mut enabled = !self
                                    .cfg
                                    .disabled_zones
                                    .get(&z_key)
                                    .copied()
                                    .unwrap_or(false);

                                ui.horizontal(|ui| {
                                    if ui.checkbox(&mut enabled, "").changed() {
                                        self.cfg.disabled_zones.insert(z_key.clone(), !enabled);
                                        changed = true;
                                    }

                                    let z_label = if has_override {
                                        format!("{} ({} LEDs) ★", z.name, z.led_count)
                                    } else {
                                        format!("{} ({} LEDs)", z.name, z.led_count)
                                    };
                                    if ui.selectable_label(is_selected, z_label).clicked() {
                                        if is_selected {
                                            self.selected_zone_key = None;
                                        } else {
                                            self.selected_zone_key = Some(z_key.clone());
                                        }
                                    }

                                    if z.resizable {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let mut count = z.led_count;
                                                let resp = ui.add(
                                                    egui::DragValue::new(&mut count)
                                                        .range(z.leds_min..=z.leds_max)
                                                        .suffix(" LEDs"),
                                                );
                                                if resp.changed() {
                                                    self.shared.send(
                                                        EngineCommand::ResizeZone {
                                                            device_id: dev.id.clone(),
                                                            zone_idx: z.index,
                                                            new_count: count,
                                                        },
                                                    );
                                                }
                                            },
                                        );
                                    }
                                });

                                let mut swapped = self.cfg.swapped_rg_zones.contains(&z_key);
                                if ui
                                    .checkbox(&mut swapped, RichText::new("Swap red/green").small())
                                    .on_hover_text(
                                        "Turn on if this zone shows red where the preview shows green",
                                    )
                                    .changed()
                                {
                                    if swapped {
                                        self.cfg.swapped_rg_zones.insert(z_key.clone());
                                    } else {
                                        self.cfg.swapped_rg_zones.remove(&z_key);
                                    }
                                    changed = true;
                                }

                                draw_led_strip(ui, z_slice);
                                ui.add_space(4.0);
                            }
                        });
                        ui.add_space(6.0);
                    }
                });
            });
        });

        if changed {
            self.mark_changed();
        }
    }

    fn render_signals_tab(&mut self, ui: &mut egui::Ui, telem: &TelemetryState) {
        let mut changed = false;

        // Live Sensor Telemetry Cards
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Live Hardware Telemetry").strong().size(15.0));
                for aqc in &telem.aquacomputer_devices {
                    ui.label(
                        RichText::new(format!(
                            "  •  {} (SN {}, FW {})",
                            aqc.display_name, aqc.serial, aqc.firmware
                        ))
                        .small()
                        .color(Color32::from_rgb(52, 211, 153)),
                    );
                }
                if let Some(ref gpu) = telem.gpu_name {
                    ui.label(
                        RichText::new(format!("  •  {gpu}"))
                            .small()
                            .color(Color32::from_rgb(96, 165, 250)),
                    );
                }
            });
            ui.add_space(8.0);

            if telem.signals.is_empty() {
                ui.label("Waiting for sensor telemetry...");
            } else {
                egui::Grid::new("sensor_cards")
                    .num_columns(3)
                    .spacing([10.0, 10.0])
                    .show(ui, |ui| {
                        let all: Vec<&SignalReading> = telem.signals.values().collect();
                        for (i, sig) in all.iter().enumerate() {
                            let is_active_color = self.cfg.signal_color.signal_id == sig.id;
                            let stroke_color = if is_active_color {
                                Color32::from_rgb(56, 130, 246)
                            } else {
                                Color32::from_rgb(45, 52, 70)
                            };
                            egui::Frame::NONE
                                .fill(Color32::from_rgb(18, 21, 29))
                                .stroke(Stroke::new(1.0_f32, stroke_color))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(egui::Margin::same(8))
                                .show(ui, |ui| {
                                    ui.set_min_width(240.0);
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&sig.source)
                                                .small()
                                                .color(Color32::from_rgb(148, 163, 184)),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .small_button(if is_active_color {
                                                        "Using"
                                                    } else {
                                                        "Use"
                                                    })
                                                    .clicked()
                                                {
                                                    self.cfg.signal_color.signal_id =
                                                        sig.id.clone();
                                                    changed = true;
                                                }
                                            },
                                        );
                                    });
                                    ui.horizontal(|ui| {
                                        ui.label(RichText::new(&sig.label).strong());
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{:.1} {}",
                                                        sig.value, sig.unit
                                                    ))
                                                    .size(16.0)
                                                    .strong()
                                                    .color(Color32::from_rgb(248, 250, 252)),
                                                );
                                            },
                                        );
                                    });
                                    draw_sparkline(ui, &sig.history);
                                    ui.label(
                                        RichText::new(format!(
                                            "Min {:.1} / Max {:.1} {}",
                                            sig.min_seen, sig.max_seen, sig.unit
                                        ))
                                        .small()
                                        .color(Color32::GRAY),
                                    );
                                });
                            if (i + 1) % 3 == 0 {
                                ui.end_row();
                            }
                        }
                    });
            }
        });

        ui.add_space(10.0);

        ui.columns(2, |cols| {
            // LEFT: Signal -> Color Gradient Mapping
            cols[0].vertical(|ui| {
                card_frame().show(ui, |ui| {
                    ui.label(
                        RichText::new("Signal → Color Gradient & Alert")
                            .strong()
                            .size(15.0),
                    );
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        ui.label("Input Signal:");
                        let current_label = telem
                            .signals
                            .get(&self.cfg.signal_color.signal_id)
                            .map(|s| format!("{} — {} ({:.1} {})", s.source, s.label, s.value, s.unit))
                            .unwrap_or_else(|| format!("{} (unavailable)", self.cfg.signal_color.signal_id));

                        egui::ComboBox::from_id_salt("sig_color_src")
                            .selected_text(current_label)
                            .width(260.0)
                            .show_ui(ui, |ui| {
                                for s in telem.signals.values() {
                                    let lbl = format!(
                                        "{} — {} ({:.1} {})",
                                        s.source, s.label, s.value, s.unit
                                    );
                                    if ui
                                        .selectable_label(
                                            self.cfg.signal_color.signal_id == s.id,
                                            lbl,
                                        )
                                        .clicked()
                                    {
                                        self.cfg.signal_color.signal_id = s.id.clone();
                                        changed = true;
                                    }
                                }
                            });
                    });

                    ui.add_space(6.0);

                    // Preview gradient bar with current value indicator
                    let cur_val = telem
                        .resolve_signal_value(&self.cfg.signal_color.signal_id)
                        .map(|(_, v, _)| v);
                    draw_gradient_preview(ui, &self.cfg.signal_color.stops, cur_val);

                    ui.add_space(6.0);

                    let mut remove_idx = None;
                    let can_remove = self.cfg.signal_color.stops.len() > 2;
                    for (idx, stop) in self.cfg.signal_color.stops.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::DragValue::new(&mut stop.value)
                                        .speed(0.5)
                                        .range(-20.0..=5000.0)
                                        .prefix("Value: "),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            let mut arr = stop.color.to_f32_array();
                            if ui.color_edit_button_rgb(&mut arr).changed() {
                                stop.color = Rgb::from_f32_array(arr);
                                changed = true;
                            }
                            if can_remove && ui.small_button("✕").clicked() {
                                remove_idx = Some(idx);
                            }
                        });
                    }
                    if let Some(i) = remove_idx {
                        self.cfg.signal_color.stops.remove(i);
                        changed = true;
                    }

                    ui.horizontal(|ui| {
                        if ui.small_button("+ Add Stop").clicked() {
                            let next_val = self
                                .cfg
                                .signal_color
                                .stops
                                .last()
                                .map(|s| s.value + 5.0)
                                .unwrap_or(40.0);
                            self.cfg.signal_color.stops.push(GradientStop {
                                value: next_val,
                                color: Rgb::new(255, 60, 0),
                            });
                            changed = true;
                        }
                        if ui.small_button("Apply as Active Effect").clicked() {
                            self.cfg.global_effect.kind = EffectKind::SignalGradient;
                            changed = true;
                        }
                    });

                    ui.separator();

                    let mut blend_pct = self.cfg.signal_color.overlay_blend * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut blend_pct, 0.0..=100.0)
                                .suffix("%")
                                .fixed_decimals(0)
                                .text("Tint Blend on Other Effects"),
                        )
                        .changed()
                    {
                        self.cfg.signal_color.overlay_blend = blend_pct / 100.0;
                        changed = true;
                    }

                    if ui
                        .checkbox(
                            &mut self.cfg.signal_color.alert_enabled,
                            "Enable High-Threshold Alert Pulse",
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    if self.cfg.signal_color.alert_enabled {
                        ui.horizontal(|ui| {
                            if ui
                                .add(
                                    egui::DragValue::new(&mut self.cfg.signal_color.alert_threshold)
                                        .speed(0.5)
                                        .prefix("Alert ≥ "),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            if rgb_picker(ui, "Alert Color", &mut self.cfg.signal_color.alert_color)
                            {
                                changed = true;
                            }
                        });
                    }
                });
            });

            // RIGHT: Signal -> Brightness Mapping
            cols[1].vertical(|ui| {
                card_frame().show(ui, |ui| {
                    ui.label(
                        RichText::new("Signal → Brightness Modulation")
                            .strong()
                            .size(15.0),
                    );
                    ui.add_space(6.0);

                    if ui
                        .checkbox(
                            &mut self.cfg.signal_brightness.enabled,
                            "Scale RGB brightness dynamically from hardware signal",
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    ui.horizontal(|ui| {
                        ui.label("Input Signal:");
                        let current_label = telem
                            .signals
                            .get(&self.cfg.signal_brightness.signal_id)
                            .map(|s| format!("{} — {} ({:.1} {})", s.source, s.label, s.value, s.unit))
                            .unwrap_or_else(|| {
                                format!("{} (unavailable)", self.cfg.signal_brightness.signal_id)
                            });
                        egui::ComboBox::from_id_salt("sig_bright_src")
                            .selected_text(current_label)
                            .width(260.0)
                            .show_ui(ui, |ui| {
                                for s in telem.signals.values() {
                                    let lbl = format!(
                                        "{} — {} ({:.1} {})",
                                        s.source, s.label, s.value, s.unit
                                    );
                                    if ui
                                        .selectable_label(
                                            self.cfg.signal_brightness.signal_id == s.id,
                                            lbl,
                                        )
                                        .clicked()
                                    {
                                        self.cfg.signal_brightness.signal_id = s.id.clone();
                                        changed = true;
                                    }
                                }
                            });
                    });

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.cfg.signal_brightness.min_value)
                                    .speed(0.5)
                                    .prefix("Min Signal: "),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::DragValue::new(&mut self.cfg.signal_brightness.max_value)
                                    .speed(0.5)
                                    .prefix("Max Signal: "),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    });

                    let mut b_min = self.cfg.signal_brightness.min_brightness * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut b_min, 0.0..=100.0)
                                .suffix("%")
                                .fixed_decimals(0)
                                .text("Brightness at Min Signal"),
                        )
                        .changed()
                    {
                        self.cfg.signal_brightness.min_brightness = b_min / 100.0;
                        changed = true;
                    }

                    let mut b_max = self.cfg.signal_brightness.max_brightness * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut b_max, 0.0..=100.0)
                                .suffix("%")
                                .fixed_decimals(0)
                                .text("Brightness at Max Signal"),
                        )
                        .changed()
                    {
                        self.cfg.signal_brightness.max_brightness = b_max / 100.0;
                        changed = true;
                    }

                    let live_mult =
                        effects::evaluate_signal_brightness(&self.cfg.signal_brightness, telem);
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!(
                            "Current Signal Brightness Multiplier: {:.0}%",
                            live_mult * 100.0
                        ))
                        .strong()
                        .color(Color32::from_rgb(96, 165, 250)),
                    );
                });
            });
        });

        if changed {
            self.mark_changed();
        }
    }

    fn render_day_night_tab(&mut self, ui: &mut egui::Ui, snap: &EngineSnapshot) {
        let mut changed = false;

        // Live Solar Summary + 24-Hour Brightness Curve
        card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Astronomical & Scheduled Night Dimming")
                        .strong()
                        .size(15.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .checkbox(&mut self.cfg.day_night.enabled, "Enabled")
                        .changed()
                    {
                        changed = true;
                    }
                });
            });

            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                let rise_str = snap
                    .solar
                    .sunrise_hour
                    .map(solar::format_hour)
                    .unwrap_or_else(|| "N/A".to_string());
                let set_str = snap
                    .solar
                    .sunset_hour
                    .map(solar::format_hour)
                    .unwrap_or_else(|| "N/A".to_string());

                ui.label(format!("Phase: {}", snap.solar.phase_label));
                ui.separator();
                ui.label(format!("Sunrise: {rise_str}"));
                ui.separator();
                ui.label(format!("Sunset: {set_str}"));
                ui.separator();
                ui.label(format!(
                    "Sun Elevation: {:+.1}°",
                    snap.solar.solar_elevation_deg
                ));
                ui.separator();
                ui.label(
                    RichText::new(format!(
                        "Active Multiplier: {:.0}%",
                        snap.solar.brightness_multiplier * 100.0
                    ))
                    .strong()
                    .color(Color32::from_rgb(250, 204, 21)),
                );
            });

            ui.add_space(8.0);
            let curve = solar::sample_day_curve(&self.cfg.day_night, Local::now());
            draw_day_night_chart(ui, &curve, snap.solar.local_hour);
        });

        ui.add_space(10.0);

        ui.columns(2, |cols| {
            cols[0].vertical(|ui| {
                card_frame().show(ui, |ui| {
                    ui.label(RichText::new("Schedule Source & Location").strong().size(14.0));
                    ui.add_space(6.0);

                    ui.horizontal(|ui| {
                        if ui
                            .radio_value(
                                &mut self.cfg.day_night.mode,
                                NightModeType::Astronomical,
                                "Sunrise / Sunset (Location)",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .radio_value(
                                &mut self.cfg.day_night.mode,
                                NightModeType::FixedSchedule,
                                "Fixed Clock Schedule",
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    });

                    ui.add_space(6.0);

                    if self.cfg.day_night.mode == NightModeType::Astronomical {
                        ui.horizontal(|ui| {
                            ui.label("City Preset:");
                            egui::ComboBox::from_id_salt("city_preset")
                                .selected_text(&self.cfg.day_night.location_name)
                                .show_ui(ui, |ui| {
                                    for city in CITY_PRESETS {
                                        if ui
                                            .selectable_label(
                                                self.cfg.day_night.location_name == city.name,
                                                city.name,
                                            )
                                            .clicked()
                                        {
                                            self.cfg.day_night.location_name =
                                                city.name.to_string();
                                            self.cfg.day_night.latitude = city.lat;
                                            self.cfg.day_night.longitude = city.lon;
                                            changed = true;
                                        }
                                    }
                                });
                        });

                        ui.horizontal(|ui| {
                            ui.label("Latitude:");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut self.cfg.day_night.latitude)
                                        .speed(0.05)
                                        .range(-89.0..=89.0)
                                        .suffix("°"),
                                )
                                .changed()
                            {
                                self.cfg.day_night.location_name = "Custom".to_string();
                                changed = true;
                            }
                            ui.label("Longitude:");
                            if ui
                                .add(
                                    egui::DragValue::new(&mut self.cfg.day_night.longitude)
                                        .speed(0.05)
                                        .range(-180.0..=180.0)
                                        .suffix("°"),
                                )
                                .changed()
                            {
                                self.cfg.day_night.location_name = "Custom".to_string();
                                changed = true;
                            }
                        });

                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut self.cfg.day_night.sunset_offset_minutes,
                                    -120.0..=120.0,
                                )
                                .suffix(" min")
                                .fixed_decimals(0)
                                .text("Sunset Offset"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut self.cfg.day_night.sunrise_offset_minutes,
                                    -120.0..=120.0,
                                )
                                .suffix(" min")
                                .fixed_decimals(0)
                                .text("Sunrise Offset"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    } else {
                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut self.cfg.day_night.fixed_night_start_hour,
                                    0.0..=23.75,
                                )
                                .step_by(0.25)
                                .custom_formatter(|v, _| solar::format_hour(v as f32))
                                .text("Night Starts"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(
                                    &mut self.cfg.day_night.fixed_night_end_hour,
                                    0.0..=23.75,
                                )
                                .step_by(0.25)
                                .custom_formatter(|v, _| solar::format_hour(v as f32))
                                .text("Night Ends"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
            });

            cols[1].vertical(|ui| {
                card_frame().show(ui, |ui| {
                    ui.label(RichText::new("Brightness & Transition").strong().size(14.0));
                    ui.add_space(6.0);

                    let mut day_pct = self.cfg.day_night.day_brightness * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut day_pct, 0.0..=100.0)
                                .suffix("%")
                                .fixed_decimals(0)
                                .text("Daytime Brightness"),
                        )
                        .changed()
                    {
                        self.cfg.day_night.day_brightness = day_pct / 100.0;
                        changed = true;
                    }

                    let mut night_pct = self.cfg.day_night.night_brightness * 100.0;
                    if ui
                        .add(
                            egui::Slider::new(&mut night_pct, 0.0..=100.0)
                                .suffix("%")
                                .fixed_decimals(0)
                                .text("Nighttime Brightness"),
                        )
                        .changed()
                    {
                        self.cfg.day_night.night_brightness = night_pct / 100.0;
                        changed = true;
                    }

                    if ui
                        .add(
                            egui::Slider::new(
                                &mut self.cfg.day_night.transition_minutes,
                                5.0..=180.0,
                            )
                            .suffix(" min")
                            .fixed_decimals(0)
                            .text("Dusk / Dawn Fade Duration"),
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    if ui
                        .checkbox(
                            &mut self.cfg.day_night.gamma_dimming,
                            "Perceptual Gamma Dimming (smoother low-brightness LEDs)",
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Manual Override:");
                        for (ov, lbl) in [
                            (DayNightOverride::Auto, "Auto"),
                            (DayNightOverride::ForceDay, "Force Day"),
                            (DayNightOverride::ForceNight, "Force Night"),
                        ] {
                            if ui
                                .selectable_label(self.cfg.day_night.override_mode == ov, lbl)
                                .clicked()
                            {
                                self.cfg.day_night.override_mode = ov;
                                changed = true;
                            }
                        }
                    });
                });
            });
        });

        if changed {
            self.mark_changed();
        }
    }

    fn render_hardware_tab(
        &mut self,
        ui: &mut egui::Ui,
        snap: &EngineSnapshot,
        _telem: &TelemetryState,
    ) {
        let mut changed = false;

        card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Hardware Backends & Settings").strong().size(15.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Rescan Hardware").clicked() {
                        self.shared.send(EngineCommand::Rescan);
                    }
                });
            });

            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                if ui
                    .checkbox(
                        &mut self.cfg.minimize_to_tray,
                        "Minimize to System Tray on Close",
                    )
                    .changed()
                {
                    changed = true;
                }
                if ui
                    .checkbox(
                        &mut self.cfg.turn_off_on_sleep_or_shutdown,
                        "Turn off LEDs on Sleep / Shutdown",
                    )
                    .changed()
                {
                    changed = true;
                }
                let mut start_on_login = self.auto_start;
                if ui
                    .checkbox(
                        &mut start_on_login,
                        "Start on Windows Login (minimized to tray)",
                    )
                    .on_hover_text(
                        "Launches LumaRGB minimized in the system tray when you sign into Windows",
                    )
                    .changed()
                {
                    match platform::set_auto_start(start_on_login) {
                        Ok(()) => {
                            self.auto_start = start_on_login;
                            self.auto_start_error = None;
                        }
                        Err(e) => {
                            self.auto_start_error = Some(e);
                        }
                    }
                }
                if let Some(ref err) = self.auto_start_error {
                    ui.label(
                        RichText::new(err)
                            .small()
                            .color(Color32::from_rgb(248, 113, 113)),
                    );
                }
                if ui
                    .checkbox(
                        &mut self.cfg.enable_virtual_preview,
                        "Enable Virtual 24-LED Preview Strip",
                    )
                    .changed()
                {
                    changed = true;
                }
                if ui
                    .add(egui::Slider::new(&mut self.cfg.fps, 10..=60).text("Engine FPS"))
                    .changed()
                {
                    changed = true;
                }
            });

            ui.separator();

            // OpenRGB SDK Bridge
            ui.horizontal_wrapped(|ui| {
                if ui
                    .checkbox(
                        &mut self.cfg.openrgb_bridge.enabled,
                        "OpenRGB SDK Bridge (controls RAM / GPU / extra devices via OpenRGB --server)",
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.label("Host:");
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.cfg.openrgb_bridge.host)
                            .desired_width(110.0),
                    )
                    .changed()
                {
                    changed = true;
                }
                ui.label("Port:");
                if ui
                    .add(egui::DragValue::new(&mut self.cfg.openrgb_bridge.port))
                    .changed()
                {
                    changed = true;
                }
                ui.label(
                    RichText::new(format!("Status: {}", snap.openrgb_status))
                        .small()
                        .color(Color32::from_rgb(148, 163, 184)),
                );
            });
        });

        ui.add_space(10.0);

        // HID Database Scan Results
        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(format!(
                    "Detected USB HID Devices Matched Against RGB/Cooling Database ({})",
                    snap.scanned_hids.len()
                ))
                .strong()
                .size(15.0),
            );
            ui.label(
                RichText::new(
                    "Embedded database sampled from OpenRGB USB controllers, Linux Aquacomputer hwmon, and USB-IF HID LampArray (Usage Page 0x59).",
                )
                .small()
                .color(Color32::GRAY),
            );
            ui.add_space(6.0);

            egui::Grid::new("hid_table")
                .striped(true)
                .spacing([12.0, 4.0])
                .show(ui, |ui| {
                    for h in ["VID:PID", "Vendor", "Product / DB Match", "Category", "Usage", "Support"]
                    {
                        ui.label(RichText::new(h).strong());
                    }
                    ui.end_row();

                    for d in &snap.scanned_hids {
                        ui.label(RichText::new(format!("{:04X}:{:04X}", d.vid, d.pid)).monospace());
                        ui.label(&d.manufacturer);
                        ui.label(d.db_match.as_deref().unwrap_or(&d.product));
                        ui.label(d.category.map(|c| c.label()).unwrap_or("-"));
                        ui.label(
                            RichText::new(format!("0x{:04X}:0x{:02X}", d.usage_page, d.usage))
                                .monospace()
                                .small(),
                        );
                        let (sup_txt, sup_col) = match d.support {
                            Some(DriverSupport::NativeRgb) => (
                                "Native HID RGB",
                                Color32::from_rgb(52, 211, 153),
                            ),
                            Some(DriverSupport::StandardLampArray) => (
                                "HID LampArray",
                                Color32::from_rgb(52, 211, 153),
                            ),
                            Some(DriverSupport::NativeTelemetry) => (
                                "Native HID Sensor",
                                Color32::from_rgb(96, 165, 250),
                            ),
                            Some(DriverSupport::OpenRgbSdkBridge) => (
                                "OpenRGB SDK",
                                Color32::from_rgb(250, 204, 21),
                            ),
                            None => ("Detected", Color32::GRAY),
                        };
                        ui.label(RichText::new(sup_txt).color(sup_col));
                        ui.end_row();
                    }
                });
        });

        ui.add_space(10.0);

        // Diagnostic Logs
        card_frame().show(ui, |ui| {
            ui.label(RichText::new("Engine Log").strong().size(14.0));
            egui::ScrollArea::vertical()
                .max_height(140.0)
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &snap.logs {
                        ui.label(RichText::new(line).monospace().small().color(Color32::GRAY));
                    }
                });
        });

        if changed {
            self.mark_changed();
        }
    }
}

fn draw_led_strip(ui: &mut egui::Ui, colors: &[Rgb]) {
    let desired = Vec2::new(ui.available_width().max(120.0), 16.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter();

    painter.rect_filled(rect, CornerRadius::same(4), Color32::from_rgb(12, 14, 19));

    if colors.is_empty() {
        return;
    }

    let n = colors.len();
    let step = rect.width() / n as f32;
    let gap = if step > 6.0 { 1.5 } else { 0.0 };

    for (i, c) in colors.iter().enumerate() {
        let x0 = rect.left() + i as f32 * step + gap * 0.5;
        let x1 = (rect.left() + (i + 1) as f32 * step - gap * 0.5).max(x0 + 1.0);
        let seg = Rect::from_min_max(Pos2::new(x0, rect.top() + 2.0), Pos2::new(x1, rect.bottom() - 2.0));
        painter.rect_filled(seg, CornerRadius::same(2), to_color32(*c));
    }
}

fn draw_sparkline(ui: &mut egui::Ui, values: &std::collections::VecDeque<f32>) {
    let desired = Vec2::new(ui.available_width().max(120.0), 28.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(3), Color32::from_rgb(12, 15, 22));

    if values.len() < 2 {
        return;
    }

    let mut min_v = f32::INFINITY;
    let mut max_v = f32::NEG_INFINITY;
    for &v in values {
        min_v = min_v.min(v);
        max_v = max_v.max(v);
    }
    let span = (max_v - min_v).max(1.0);

    let pts: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let x = rect.left() + (i as f32 / (values.len() - 1) as f32) * rect.width();
            let norm = ((v - min_v) / span).clamp(0.0, 1.0);
            let y = rect.bottom() - 3.0 - norm * (rect.height() - 6.0);
            Pos2::new(x, y)
        })
        .collect();

    painter.add(egui::Shape::line(
        pts,
        Stroke::new(1.5_f32, Color32::from_rgb(56, 189, 248)),
    ));
}

fn draw_gradient_preview(ui: &mut egui::Ui, stops: &[GradientStop], current_value: Option<f32>) {
    let desired = Vec2::new(ui.available_width().max(180.0), 22.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter();

    let min_v = stops
        .iter()
        .map(|s| s.value)
        .fold(f32::INFINITY, f32::min);
    let max_v = stops
        .iter()
        .map(|s| s.value)
        .fold(f32::NEG_INFINITY, f32::max);

    let samples = 64usize;
    let step = rect.width() / samples as f32;
    for i in 0..samples {
        let t = i as f32 / (samples - 1) as f32;
        let val = min_v + (max_v - min_v) * t;
        let c = effects::sample_gradient(stops, val);
        let seg = Rect::from_min_max(
            Pos2::new(rect.left() + i as f32 * step, rect.top()),
            Pos2::new(rect.left() + (i + 1) as f32 * step + 0.5, rect.bottom()),
        );
        painter.rect_filled(seg, CornerRadius::ZERO, to_color32(c));
    }

    painter.rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(1.0_f32, Color32::from_rgb(70, 80, 105)),
        egui::StrokeKind::Inside,
    );

    if let Some(v) = current_value {
        if max_v > min_v {
            let t = ((v - min_v) / (max_v - min_v)).clamp(0.0, 1.0);
            let x = rect.left() + t * rect.width();
            painter.line_segment(
                [Pos2::new(x, rect.top() - 2.0), Pos2::new(x, rect.bottom() + 2.0)],
                Stroke::new(2.5_f32, Color32::WHITE),
            );
        }
    }
}

fn draw_day_night_chart(ui: &mut egui::Ui, points: &[(f32, f32)], now_hour: f32) {
    let desired = Vec2::new(ui.available_width().max(260.0), 120.0);
    let (rect, _) = ui.allocate_exact_size(desired, Sense::hover());
    let painter = ui.painter();

    painter.rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(13, 16, 23));

    // Horizontal grid lines (0%, 50%, 100%)
    for pct in [0.0f32, 0.5, 1.0] {
        let y = rect.bottom() - 18.0 - pct * (rect.height() - 28.0);
        painter.line_segment(
            [Pos2::new(rect.left() + 8.0, y), Pos2::new(rect.right() - 8.0, y)],
            Stroke::new(0.8_f32, Color32::from_rgb(35, 42, 58)),
        );
    }

    // Hour ticks (0, 6, 12, 18, 24)
    for h in [0, 6, 12, 18, 24] {
        let x = rect.left() + 8.0 + (h as f32 / 24.0) * (rect.width() - 16.0);
        painter.text(
            Pos2::new(x, rect.bottom() - 4.0),
            egui::Align2::CENTER_BOTTOM,
            format!("{h:02}:00"),
            egui::FontId::monospace(10.0),
            Color32::GRAY,
        );
    }

    // Curve polyline
    let pts: Vec<Pos2> = points
        .iter()
        .map(|&(h, b)| {
            let x = rect.left() + 8.0 + (h / 24.0) * (rect.width() - 16.0);
            let y = rect.bottom() - 18.0 - b * (rect.height() - 28.0);
            Pos2::new(x, y)
        })
        .collect();

    if pts.len() >= 2 {
        painter.add(egui::Shape::line(
            pts,
            Stroke::new(2.2_f32, Color32::from_rgb(250, 204, 21)),
        ));
    }

    // NOW marker
    let now_x = rect.left() + 8.0 + (now_hour / 24.0) * (rect.width() - 16.0);
    painter.line_segment(
        [Pos2::new(now_x, rect.top() + 6.0), Pos2::new(now_x, rect.bottom() - 16.0)],
        Stroke::new(1.8_f32, Color32::from_rgb(96, 165, 250)),
    );
    painter.text(
        Pos2::new(now_x + 4.0, rect.top() + 8.0),
        egui::Align2::LEFT_TOP,
        format!("NOW ({})", solar::format_hour(now_hour)),
        egui::FontId::proportional(11.0),
        Color32::from_rgb(96, 165, 250),
    );
}
