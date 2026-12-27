use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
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
    id_show: String,
    id_b100: String,
    id_b50: String,
    id_bnight: String,
    id_boff: String,
    id_auto: String,
    id_day: String,
    id_night: String,
    id_quit: String,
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
    pub fn try_new() -> Option<Self> {
        let menu = Menu::new();
        let show = MenuItem::new("Show LumaRGB", true, None);
        let b100 = MenuItem::new("Brightness: 100%", true, None);
        let b50 = MenuItem::new("Brightness: 50%", true, None);
        let bnight = MenuItem::new("Brightness: 15% (Dim)", true, None);
        let boff = MenuItem::new("Lights Off (0%)", true, None);
        let auto = MenuItem::new("Day/Night: Auto", true, None);
        let day = MenuItem::new("Day/Night: Force Day", true, None);
        let night = MenuItem::new("Day/Night: Force Night", true, None);
        let quit = MenuItem::new("Quit LumaRGB", true, None);

        let _ = menu.append(&show);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&b100);
        let _ = menu.append(&b50);
        let _ = menu.append(&bnight);
        let _ = menu.append(&boff);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&auto);
        let _ = menu.append(&day);
        let _ = menu.append(&night);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit);

        let (rgba, w, h) = generate_rgba_icon();
        let icon = Icon::from_rgba(rgba, w, h).ok()?;

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("LumaRGB — Hardware RGB Controller")
            .with_icon(icon)
            .build()
            .ok()?;

        Some(Self {
            _tray: tray,
            id_show: show.id().0.clone(),
            id_b100: b100.id().0.clone(),
            id_b50: b50.id().0.clone(),
            id_bnight: bnight.id().0.clone(),
            id_boff: boff.id().0.clone(),
            id_auto: auto.id().0.clone(),
            id_day: day.id().0.clone(),
            id_night: night.id().0.clone(),
            id_quit: quit.id().0.clone(),
        })
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        let mut actions = Vec::new();
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if matches!(ev, TrayIconEvent::DoubleClick { .. }) {
                actions.push(TrayAction::ShowWindow);
            }
        }
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            let id = ev.id.0.as_str();
            if id == self.id_show {
                actions.push(TrayAction::ShowWindow);
            } else if id == self.id_b100 {
                actions.push(TrayAction::Brightness100);
            } else if id == self.id_b50 {
                actions.push(TrayAction::Brightness50);
            } else if id == self.id_bnight {
                actions.push(TrayAction::BrightnessNight);
            } else if id == self.id_boff {
                actions.push(TrayAction::BrightnessOff);
            } else if id == self.id_auto {
                actions.push(TrayAction::ModeAuto);
            } else if id == self.id_day {
                actions.push(TrayAction::ModeForceDay);
            } else if id == self.id_night {
                actions.push(TrayAction::ModeForceNight);
            } else if id == self.id_quit {
                actions.push(TrayAction::Quit);
            }
        }
        actions
    }
}
