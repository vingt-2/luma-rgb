use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

/// RGB color in 0..=255 per channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const BLACK: Rgb = Rgb { r: 0, g: 0, b: 0 };
    pub const WHITE: Rgb = Rgb {
        r: 255,
        g: 255,
        b: 255,
    };

    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    pub fn from_f32(r: f32, g: f32, b: f32) -> Self {
        Self {
            r: (r.clamp(0.0, 1.0) * 255.0).round() as u8,
            g: (g.clamp(0.0, 1.0) * 255.0).round() as u8,
            b: (b.clamp(0.0, 1.0) * 255.0).round() as u8,
        }
    }

    pub fn to_f32_array(self) -> [f32; 3] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
        ]
    }

    pub fn from_f32_array(c: [f32; 3]) -> Self {
        Self::from_f32(c[0], c[1], c[2])
    }

    /// HSV (h in 0..360, s in 0..1, v in 0..1) -> RGB
    pub fn from_hsv(h: f32, s: f32, v: f32) -> Self {
        let h = h.rem_euclid(360.0);
        let s = s.clamp(0.0, 1.0);
        let v = v.clamp(0.0, 1.0);
        let c = v * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = v - c;
        let (r1, g1, b1) = match h {
            h if h < 60.0 => (c, x, 0.0),
            h if h < 120.0 => (x, c, 0.0),
            h if h < 180.0 => (0.0, c, x),
            h if h < 240.0 => (0.0, x, c),
            h if h < 300.0 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        Self::from_f32(r1 + m, g1 + m, b1 + m)
    }

    pub fn lerp(self, other: Rgb, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: (self.r as f32 + (other.r as f32 - self.r as f32) * t).round() as u8,
            g: (self.g as f32 + (other.g as f32 - self.g as f32) * t).round() as u8,
            b: (self.b as f32 + (other.b as f32 - self.b as f32) * t).round() as u8,
        }
    }

    /// Perceptually smooth brightness scaling (optional subtle gamma curve for low night values).
    pub fn scale(self, factor: f32, gamma_dimming: bool) -> Self {
        let f = factor.clamp(0.0, 1.0);
        if f <= 0.001 {
            return Self::BLACK;
        }
        let eff = if gamma_dimming { f.powf(1.45) } else { f };
        Self {
            r: (self.r as f32 * eff).round().clamp(0.0, 255.0) as u8,
            g: (self.g as f32 * eff).round().clamp(0.0, 255.0) as u8,
            b: (self.b as f32 * eff).round().clamp(0.0, 255.0) as u8,
        }
    }

    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffectKind {
    Solid,
    Breathing,
    RainbowWave,
    SpectrumCycle,
    DualGradient,
    Comet,
    Fire,
    Aurora,
    Sparkle,
    SignalGradient,
    SignalMeter,
    Off,
}

impl EffectKind {
    pub const ALL: &'static [EffectKind] = &[
        EffectKind::Solid,
        EffectKind::Breathing,
        EffectKind::RainbowWave,
        EffectKind::SpectrumCycle,
        EffectKind::DualGradient,
        EffectKind::Comet,
        EffectKind::Fire,
        EffectKind::Aurora,
        EffectKind::Sparkle,
        EffectKind::SignalGradient,
        EffectKind::SignalMeter,
        EffectKind::Off,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EffectKind::Solid => "Solid Color",
            EffectKind::Breathing => "Breathing",
            EffectKind::RainbowWave => "Rainbow Wave",
            EffectKind::SpectrumCycle => "Spectrum Cycle",
            EffectKind::DualGradient => "Dual Color Wave",
            EffectKind::Comet => "Comet Scanner",
            EffectKind::Fire => "Ember / Fire",
            EffectKind::Aurora => "Aurora Borealis",
            EffectKind::Sparkle => "Starlight Sparkle",
            EffectKind::SignalGradient => "Hardware Signal Gradient",
            EffectKind::SignalMeter => "Hardware Signal Meter",
            EffectKind::Off => "Off",
        }
    }

    pub fn is_animated(self) -> bool {
        !matches!(self, EffectKind::Solid | EffectKind::Off)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GradientStop {
    /// Signal value in native units (e.g. °C for temp, % for load, RPM for fan)
    pub value: f32,
    pub color: Rgb,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignalColorRule {
    pub signal_id: String,
    pub stops: Vec<GradientStop>,
    /// Optional alert pulse when signal exceeds threshold
    pub alert_enabled: bool,
    pub alert_threshold: f32,
    pub alert_color: Rgb,
    /// When used as an overlay on top of non-signal effects (0.0 = off, 1.0 = full override)
    pub overlay_blend: f32,
}

impl Default for SignalColorRule {
    fn default() -> Self {
        Self {
            signal_id: "aquacomputer:octo:temp1".to_string(),
            stops: vec![
                GradientStop {
                    value: 24.0,
                    color: Rgb::new(0, 140, 255), // Cool coolant blue
                },
                GradientStop {
                    value: 32.0,
                    color: Rgb::new(0, 220, 160), // Optimal teal
                },
                GradientStop {
                    value: 38.0,
                    color: Rgb::new(255, 165, 0), // Warm amber
                },
                GradientStop {
                    value: 44.0,
                    color: Rgb::new(255, 25, 25), // Hot crimson
                },
            ],
            alert_enabled: true,
            alert_threshold: 45.0,
            alert_color: Rgb::new(255, 0, 0),
            overlay_blend: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignalBrightnessRule {
    pub enabled: bool,
    pub signal_id: String,
    pub min_value: f32,
    pub max_value: f32,
    /// Brightness multiplier at min_value (0.0..=1.0)
    pub min_brightness: f32,
    /// Brightness multiplier at max_value (0.0..=1.0)
    pub max_brightness: f32,
}

impl Default for SignalBrightnessRule {
    fn default() -> Self {
        Self {
            enabled: false,
            signal_id: "aquacomputer:octo:temp1".to_string(),
            min_value: 25.0,
            max_value: 45.0,
            min_brightness: 0.35,
            max_brightness: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectConfig {
    pub kind: EffectKind,
    pub primary_color: Rgb,
    pub secondary_color: Rgb,
    /// Speed multiplier (0.1..=5.0)
    pub speed: f32,
    /// Spatial spread/density for multi-LED effects (0.2..=4.0)
    pub spread: f32,
    /// Effect-level brightness (0.0..=1.0)
    pub brightness: f32,
    pub reverse: bool,
}

impl Default for EffectConfig {
    fn default() -> Self {
        Self {
            kind: EffectKind::Aurora,
            primary_color: Rgb::new(255, 95, 20), // Warm dark-orange default
            secondary_color: Rgb::new(0, 180, 255),
            speed: 1.0,
            spread: 1.0,
            brightness: 1.0,
            reverse: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NightModeType {
    Astronomical,
    FixedSchedule,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DayNightOverride {
    Auto,
    ForceDay,
    ForceNight,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DayNightConfig {
    pub enabled: bool,
    pub mode: NightModeType,
    pub override_mode: DayNightOverride,
    pub location_name: String,
    pub latitude: f64,
    pub longitude: f64,
    /// Transition duration in minutes around sunrise/sunset (smooth ramp)
    pub transition_minutes: f32,
    /// Solar offset in minutes (+ shifts dimmer later, - shifts dimmer earlier)
    pub sunset_offset_minutes: f32,
    pub sunrise_offset_minutes: f32,
    /// Fixed schedule hours (0.0..24.0)
    pub fixed_night_start_hour: f32,
    pub fixed_night_end_hour: f32,
    /// Brightness multipliers (0.0..=1.0)
    pub day_brightness: f32,
    pub night_brightness: f32,
    pub gamma_dimming: bool,
}

impl Default for DayNightConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: NightModeType::Astronomical,
            override_mode: DayNightOverride::Auto,
            location_name: "Seattle, WA".to_string(),
            latitude: 47.6062,
            longitude: -122.3321,
            transition_minutes: 45.0,
            sunset_offset_minutes: 0.0,
            sunrise_offset_minutes: 0.0,
            fixed_night_start_hour: 22.0,
            fixed_night_end_hour: 7.0,
            day_brightness: 1.0,
            night_brightness: 0.15,
            gamma_dimming: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRgbBridgeConfig {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
}

impl Default for OpenRgbBridgeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".to_string(),
            port: 6742,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LightingProfile {
    pub name: String,
    pub global_effect: EffectConfig,
    pub zone_overrides: BTreeMap<String, EffectConfig>,
    pub signal_color: SignalColorRule,
    pub signal_brightness: SignalBrightnessRule,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub master_brightness: f32,
    pub fps: u32,
    pub minimize_to_tray: bool,
    pub turn_off_on_sleep_or_shutdown: bool,
    pub enable_virtual_preview: bool,
    pub global_effect: EffectConfig,
    /// Key format: "<device_id>::<zone_name>"
    pub zone_overrides: BTreeMap<String, EffectConfig>,
    pub disabled_zones: BTreeMap<String, bool>,
    /// Zones whose red and green the user flipped, on top of what the driver detected
    pub swapped_rg_zones: BTreeSet<String>,
    pub day_night: DayNightConfig,
    pub signal_color: SignalColorRule,
    pub signal_brightness: SignalBrightnessRule,
    pub openrgb_bridge: OpenRgbBridgeConfig,
    pub profiles: Vec<LightingProfile>,
    pub active_profile: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut profiles = Vec::new();
        profiles.push(LightingProfile {
            name: "Coolant Thermal".to_string(),
            global_effect: EffectConfig {
                kind: EffectKind::SignalGradient,
                ..Default::default()
            },
            zone_overrides: BTreeMap::new(),
            signal_color: SignalColorRule::default(),
            signal_brightness: SignalBrightnessRule::default(),
        });
        profiles.push(LightingProfile {
            name: "Warm Amber".to_string(),
            global_effect: EffectConfig {
                kind: EffectKind::Solid,
                primary_color: Rgb::new(255, 85, 10),
                ..Default::default()
            },
            zone_overrides: BTreeMap::new(),
            signal_color: SignalColorRule::default(),
            signal_brightness: SignalBrightnessRule::default(),
        });
        profiles.push(LightingProfile {
            name: "Aurora Chill".to_string(),
            global_effect: EffectConfig {
                kind: EffectKind::Aurora,
                speed: 0.7,
                ..Default::default()
            },
            zone_overrides: BTreeMap::new(),
            signal_color: SignalColorRule::default(),
            signal_brightness: SignalBrightnessRule::default(),
        });

        Self {
            master_brightness: 1.0,
            fps: 25,
            minimize_to_tray: true,
            turn_off_on_sleep_or_shutdown: true,
            enable_virtual_preview: false,
            global_effect: EffectConfig::default(),
            zone_overrides: BTreeMap::new(),
            disabled_zones: BTreeMap::new(),
            swapped_rg_zones: BTreeSet::new(),
            day_night: DayNightConfig::default(),
            signal_color: SignalColorRule::default(),
            signal_brightness: SignalBrightnessRule::default(),
            openrgb_bridge: OpenRgbBridgeConfig::default(),
            profiles,
            active_profile: None,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        if let Some(proj) = directories::ProjectDirs::from("io", "LumaRGB", "LumaRGB") {
            let dir = proj.config_dir();
            let _ = fs::create_dir_all(dir);
            return dir.join("config.json");
        }
        PathBuf::from("luma_rgb_config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(text) = fs::read_to_string(&path) {
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(&text) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_from_older_version_keeps_settings() {
        let mut v = serde_json::to_value(AppConfig::default()).unwrap();
        let obj = v.as_object_mut().unwrap();
        obj.remove("swapped_rg_zones");
        obj.insert("master_brightness".to_string(), 0.5.into());
        let cfg: AppConfig = serde_json::from_value(v).unwrap();
        assert_eq!(cfg.master_brightness, 0.5);
    }
}
