use crate::config::{
    AppConfig, EffectConfig, EffectKind, GradientStop, Rgb, SignalBrightnessRule, SignalColorRule,
};
use crate::sensors::TelemetryState;
use std::f32::consts::TAU;

/// Evaluates a sorted multi-stop color gradient for a given signal value.
pub fn sample_gradient(stops: &[GradientStop], value: f32) -> Rgb {
    if stops.is_empty() {
        return Rgb::WHITE;
    }
    let mut sorted: Vec<&GradientStop> = stops.iter().collect();
    sorted.sort_by(|a, b| a.value.total_cmp(&b.value));

    if value <= sorted[0].value {
        return sorted[0].color;
    }
    let last = sorted[sorted.len() - 1];
    if value >= last.value {
        return last.color;
    }

    for pair in sorted.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if value >= a.value && value <= b.value {
            let span = (b.value - a.value).max(1e-4);
            let t = (value - a.value) / span;
            return a.color.lerp(b.color, t);
        }
    }
    last.color
}

/// Neutral white shown while the configured sensor has no reading, so it cannot be mistaken
/// for a "cool" or "hot" gradient color.
const SIGNAL_MISSING_COLOR: Rgb = Rgb::new(110, 110, 110);

pub fn evaluate_signal_color(
    rule: &SignalColorRule,
    telemetry: &TelemetryState,
    time_s: f32,
) -> (Rgb, bool, Option<f32>) {
    let Some((_, val, _)) = telemetry.resolve_signal_value(&rule.signal_id) else {
        return (
            SIGNAL_MISSING_COLOR,
            false,
            None,
        );
    };

    let base = sample_gradient(&rule.stops, val);
    if rule.alert_enabled && val >= rule.alert_threshold {
        let pulse = 0.5 + 0.5 * (time_s * 6.0).sin();
        return (base.lerp(rule.alert_color, 0.35 + 0.65 * pulse), true, Some(val));
    }
    (base, false, Some(val))
}

pub fn evaluate_signal_brightness(
    rule: &SignalBrightnessRule,
    telemetry: &TelemetryState,
) -> f32 {
    if !rule.enabled {
        return 1.0;
    }
    let Some((_, val, _)) = telemetry.resolve_signal_value(&rule.signal_id) else {
        return 1.0;
    };
    let span = (rule.max_value - rule.min_value).max(1e-4);
    let t = ((val - rule.min_value) / span).clamp(0.0, 1.0);
    (rule.min_brightness + (rule.max_brightness - rule.min_brightness) * t).clamp(0.0, 1.0)
}

fn hash_u32(mut x: u32) -> f32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^= x >> 16;
    (x as f32) / (u32::MAX as f32)
}

/// Renders one zone of `led_count` LEDs for the given effect, time, telemetry, and brightness multiplier.
pub fn render_zone(
    effect: &EffectConfig,
    led_count: usize,
    time_s: f32,
    cfg: &AppConfig,
    telemetry: &TelemetryState,
    day_night_mult: f32,
    signal_bright_mult: f32,
    zone_disabled: bool,
) -> Vec<Rgb> {
    if led_count == 0 {
        return Vec::new();
    }
    if zone_disabled || effect.kind == EffectKind::Off {
        return vec![Rgb::BLACK; led_count];
    }

    let (sig_color, alert_active, sig_val) =
        evaluate_signal_color(&cfg.signal_color, telemetry, time_s);

    let total_brightness = (cfg.master_brightness
        * effect.brightness
        * day_night_mult
        * signal_bright_mult)
        .clamp(0.0, 1.0);

    let speed = effect.speed.max(0.05);
    let spread = effect.spread.max(0.1);
    let dir = if effect.reverse { -1.0 } else { 1.0 };

    let mut out = Vec::with_capacity(led_count);

    for i in 0..led_count {
        let pos = if led_count > 1 {
            i as f32 / (led_count - 1) as f32
        } else {
            0.0
        };

        let mut c = match effect.kind {
            EffectKind::Off => Rgb::BLACK,
            EffectKind::Solid => effect.primary_color,
            EffectKind::Breathing => {
                let wave = 0.5 - 0.5 * (time_s * speed * 1.4).cos();
                let eased = 0.08 + 0.92 * wave * wave;
                effect.primary_color.scale(eased, false)
            }
            EffectKind::RainbowWave => {
                let hue = (pos * 360.0 * spread - dir * time_s * speed * 90.0).rem_euclid(360.0);
                Rgb::from_hsv(hue, 1.0, 1.0)
            }
            EffectKind::SpectrumCycle => {
                let hue = (time_s * speed * 36.0).rem_euclid(360.0);
                Rgb::from_hsv(hue, 1.0, 1.0)
            }
            EffectKind::DualGradient => {
                let wave = 0.5 + 0.5 * ((pos * TAU * spread - dir * time_s * speed * 1.8).sin());
                effect.primary_color.lerp(effect.secondary_color, wave)
            }
            EffectKind::Comet => {
                let head = (time_s * speed * 0.45 * dir).rem_euclid(1.0);
                let mut dist = (head - pos) * dir;
                if dist < 0.0 {
                    dist += 1.0;
                }
                let tail_len = (0.35 / spread).clamp(0.08, 0.85);
                if dist < tail_len {
                    let intensity = (1.0 - dist / tail_len).powf(2.2);
                    effect.secondary_color.lerp(effect.primary_color, intensity).scale(intensity, false)
                } else {
                    effect.secondary_color.scale(0.06, false)
                }
            }
            EffectKind::Fire => {
                let t = time_s * speed * 5.0;
                let n1 = (pos * 11.0 * spread + t * 0.9).sin() * 0.5 + 0.5;
                let n2 = (pos * 23.0 * spread - t * 1.7 + i as f32 * 0.7).cos() * 0.5 + 0.5;
                let flicker = (n1 * 0.6 + n2 * 0.4).clamp(0.0, 1.0);
                let ember = Rgb::new(140, 12, 0);
                let flame = Rgb::new(255, 85, 0);
                let tip = Rgb::new(255, 200, 45);
                if flicker < 0.65 {
                    ember.lerp(flame, flicker / 0.65)
                } else {
                    flame.lerp(tip, (flicker - 0.65) / 0.35)
                }
            }
            EffectKind::Aurora => {
                let t = time_s * speed * 0.55;
                let w1 = (pos * 4.5 * spread + t).sin() * 0.5 + 0.5;
                let w2 = (pos * 7.2 * spread - t * 1.3).cos() * 0.5 + 0.5;
                let teal = Rgb::new(0, 230, 165);
                let blue = Rgb::new(10, 110, 255);
                let violet = Rgb::new(145, 45, 255);
                teal.lerp(blue, w1).lerp(violet, w2 * 0.55)
            }
            EffectKind::Sparkle => {
                let bucket = (time_s * speed * 6.0) as u32;
                let phase = (time_s * speed * 6.0).fract();
                let seed = bucket.wrapping_mul(374761393).wrapping_add((i as u32).wrapping_mul(668265263));
                let r = hash_u32(seed);
                let spark = if r > 0.86 {
                    (phase * std::f32::consts::PI).sin()
                } else {
                    0.0
                };
                effect
                    .primary_color
                    .scale(0.32, false)
                    .lerp(effect.secondary_color, spark)
            }
            EffectKind::SignalGradient => {
                // Subtle spatial shimmer around the hardware signal color
                let shimmer = 0.92 + 0.08 * (pos * TAU * spread + time_s * speed).sin();
                sig_color.scale(shimmer, false)
            }
            EffectKind::SignalMeter => {
                let min_v = cfg
                    .signal_color
                    .stops
                    .iter()
                    .map(|s| s.value)
                    .fold(f32::INFINITY, f32::min);
                let max_v = cfg
                    .signal_color
                    .stops
                    .iter()
                    .map(|s| s.value)
                    .fold(f32::NEG_INFINITY, f32::max);
                let frac = if let Some(v) = sig_val {
                    if max_v > min_v {
                        ((v - min_v) / (max_v - min_v)).clamp(0.0, 1.0)
                    } else {
                        0.5
                    }
                } else {
                    0.0
                };
                let bar_pos = if effect.reverse { 1.0 - pos } else { pos };
                if sig_val.is_some() && bar_pos <= frac {
                    let stop_val = min_v + bar_pos * (max_v - min_v);
                    sample_gradient(&cfg.signal_color.stops, stop_val)
                } else {
                    sig_color.scale(0.06, false)
                }
            }
        };

        // Optional signal tint / alert overlay on top of non-signal effects
        if !matches!(
            effect.kind,
            EffectKind::SignalGradient | EffectKind::SignalMeter
        ) {
            if alert_active {
                c = c.lerp(sig_color, 0.85);
            } else if sig_val.is_some() && cfg.signal_color.overlay_blend > 0.01 {
                c = c.lerp(sig_color, cfg.signal_color.overlay_blend);
            }
        }

        // Apply final brightness (with optional perceptual gamma curve)
        // If alert is active, keep at least 35% visibility even at night!
        let final_bright = if alert_active {
            total_brightness.max(0.35)
        } else {
            total_brightness
        };
        out.push(c.scale(final_bright, cfg.day_night.gamma_dimming));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_interpolates_midpoints() {
        let stops = vec![
            GradientStop { value: 20.0, color: Rgb::new(0, 0, 255) },
            GradientStop { value: 40.0, color: Rgb::new(255, 0, 0) },
        ];
        let mid = sample_gradient(&stops, 30.0);
        assert!((mid.r as i32 - 128).abs() <= 1);
        assert_eq!(mid.g, 0);
        assert!((mid.b as i32 - 128).abs() <= 1);
    }

    #[test]
    fn every_effect_renders_a_long_strip() {
        let mut cfg = AppConfig::default();
        for kind in EffectKind::ALL {
            cfg.global_effect.kind = *kind;
            for t in [0.0, 1.0, 100_000.0] {
                let telemetry = TelemetryState::default();
                let out =
                    render_zone(&cfg.global_effect, 300, t, &cfg, &telemetry, 1.0, 1.0, false);
                assert_eq!(out.len(), 300);
            }
        }
    }
}
