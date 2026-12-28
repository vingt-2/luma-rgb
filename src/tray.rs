use std::sync::Arc;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    Brightness100,
    Brightness50,
    BrightnessNight,
    BrightnessOff,
    ModeAuto,
    ModeForceDay,
    ModeForceNight,
    Quit,
}

pub struct TrayController {
    _tray: TrayIcon,
}

fn generate_rgba_icon() -> (Vec<u8>, u32, u32) {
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
                let alpha = if dist > 13.0 {
                    ((14.5 - dist) / 1.5 * 255.0).clamp(0.0, 255.0) as u8
                } else {
                    255
                };
                // Bright glowing core
                let core = (1.0 - ring).powf(2.2);
                rgba[idx] = (r as f32 + (255.0 - r as f32) * core).min(255.0) as u8;
                rgba[idx + 1] = (g as f32 + (255.0 - g as f32) * core).min(255.0) as u8;
                rgba[idx + 2] = (b as f32 + (255.0 - b as f32) * core).min(255.0) as u8;
                rgba[idx + 3] = alpha;
            }
        }
    }
    (rgba, size, size)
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

impl TrayController {
    /// Builds the tray icon and calls `on_action` for every click. Must run on the main thread;
    /// `on_action` is called from its message loop.
    pub fn try_new(on_action: impl Fn(TrayAction) + Send + Sync + 'static) -> Option<Self> {
        let menu = Menu::new();
        let mut ids: Vec<(MenuId, TrayAction)> = Vec::new();
        let groups: [&[(&str, TrayAction)]; 4] = [
            &[("Show LumaRGB", TrayAction::ShowWindow)],
            &[
                ("Brightness: 100%", TrayAction::Brightness100),
                ("Brightness: 50%", TrayAction::Brightness50),
                ("Brightness: 15% (Dim)", TrayAction::BrightnessNight),
                ("Lights Off (0%)", TrayAction::BrightnessOff),
            ],
            &[
                ("Day/Night: Auto", TrayAction::ModeAuto),
                ("Day/Night: Force Day", TrayAction::ModeForceDay),
                ("Day/Night: Force Night", TrayAction::ModeForceNight),
            ],
            &[("Quit LumaRGB", TrayAction::Quit)],
        ];
        for (i, group) in groups.iter().enumerate() {
            if i > 0 {
                let _ = menu.append(&PredefinedMenuItem::separator());
            }
            for (label, action) in *group {
                let item = MenuItem::new(label, true, None);
                let _ = menu.append(&item);
                ids.push((item.id().clone(), *action));
            }
        }

        let (rgba, w, h) = generate_rgba_icon();
        let icon = Icon::from_rgba(rgba, w, h).ok()?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("LumaRGB — Hardware RGB Controller")
            .with_icon(icon)
            .build()
            .ok()?;

        let on_action = Arc::new(on_action);
        let on_click = Arc::clone(&on_action);
        TrayIconEvent::set_event_handler(Some(move |ev| {
            if matches!(ev, TrayIconEvent::DoubleClick { .. }) {
                on_click(TrayAction::ShowWindow);
            }
        }));
        MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
            if let Some((_, action)) = ids.iter().find(|(id, _)| *id == ev.id) {
                on_action(*action);
            }
        }));

        Some(Self { _tray: tray })
    }
}
