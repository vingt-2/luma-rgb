use crate::config::{DayNightConfig, DayNightOverride, NightModeType};
use chrono::{DateTime, Datelike, Local, Offset, TimeZone, Timelike};

pub struct CityPreset {
    pub name: &'static str,
    pub lat: f64,
    pub lon: f64,
}

pub const CITY_PRESETS: &[CityPreset] = &[
    CityPreset { name: "Seattle, WA", lat: 47.6062, lon: -122.3321 },
    CityPreset { name: "San Francisco, CA", lat: 37.7749, lon: -122.4194 },
    CityPreset { name: "Los Angeles, CA", lat: 34.0522, lon: -118.2437 },
    CityPreset { name: "Denver, CO", lat: 39.7392, lon: -104.9903 },
    CityPreset { name: "Chicago, IL", lat: 41.8781, lon: -87.6298 },
    CityPreset { name: "New York, NY", lat: 40.7128, lon: -74.0060 },
    CityPreset { name: "Austin, TX", lat: 30.2672, lon: -97.7431 },
    CityPreset { name: "Toronto, ON", lat: 43.6532, lon: -79.3832 },
    CityPreset { name: "London, UK", lat: 51.5072, lon: -0.1276 },
    CityPreset { name: "Berlin, DE", lat: 52.5200, lon: 13.4050 },
    CityPreset { name: "Paris, FR", lat: 48.8566, lon: 2.3522 },
    CityPreset { name: "Tokyo, JP", lat: 35.6762, lon: 139.6503 },
    CityPreset { name: "Sydney, AU", lat: -33.8688, lon: 151.2093 },
];

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct SolarStatus {
    pub local_hour: f32,
    pub sunrise_hour: Option<f32>,
    pub sunset_hour: Option<f32>,
    pub solar_elevation_deg: f32,
    /// 0.0 = full night, 1.0 = full day
    pub daylight_factor: f32,
    /// Resulting brightness multiplier (0.0..=1.0)
    pub brightness_multiplier: f32,
    pub phase_label: &'static str,
}

/// Computes sunrise and sunset local hours (0..24) using the NOAA solar equations.
/// Returns `(Option<sunrise_hour>, Option<sunset_hour>, current_elevation_deg)`.
pub fn compute_solar_times<Tz: TimeZone>(
    now: DateTime<Tz>,
    lat_deg: f64,
    lon_deg: f64,
) -> (Option<f32>, Option<f32>, f32) {
    let tz_offset_hours = now.offset().fix().local_minus_utc() as f64 / 3600.0;
    let day_of_year = now.ordinal() as f64;
    let local_hour = now.hour() as f64
        + now.minute() as f64 / 60.0
        + now.second() as f64 / 3600.0;

    let lat = lat_deg.to_radians();

    // Fractional year (radians) at solar noon for sunrise/sunset calculation
    let gamma_noon = 2.0 * std::f64::consts::PI / 365.0 * (day_of_year - 1.0);
    let eqtime_noon = 229.18
        * (0.000075
            + 0.001868 * gamma_noon.cos()
            - 0.032077 * gamma_noon.sin()
            - 0.014615 * (2.0 * gamma_noon).cos()
            - 0.040849 * (2.0 * gamma_noon).sin());
    let decl_noon = 0.006918
        - 0.399912 * gamma_noon.cos()
        + 0.070257 * gamma_noon.sin()
        - 0.006758 * (2.0 * gamma_noon).cos()
        + 0.000907 * (2.0 * gamma_noon).sin()
        - 0.002697 * (3.0 * gamma_noon).cos()
        + 0.00148 * (3.0 * gamma_noon).sin();

    // Zenith 90.833° accounts for atmospheric refraction & solar disc radius
    let zenith = 90.833_f64.to_radians();
    let cos_ha = (zenith.cos() / (lat.cos() * decl_noon.cos())) - (lat.tan() * decl_noon.tan());

    let (sunrise, sunset) = if cos_ha.abs() <= 1.0 {
        let ha_deg = cos_ha.acos().to_degrees();
        let solar_noon_min = 720.0 - 4.0 * lon_deg - eqtime_noon + tz_offset_hours * 60.0;
        let sunrise_min = solar_noon_min - ha_deg * 4.0;
        let sunset_min = solar_noon_min + ha_deg * 4.0;
        (
            Some((sunrise_min / 60.0).rem_euclid(24.0) as f32),
            Some((sunset_min / 60.0).rem_euclid(24.0) as f32),
        )
    } else {
        (None, None)
    };

    // Exact elevation angle at `now`
    let gamma_now = 2.0 * std::f64::consts::PI / 365.0
        * (day_of_year - 1.0 + (local_hour - 12.0) / 24.0);
    let eqtime_now = 229.18
        * (0.000075
            + 0.001868 * gamma_now.cos()
            - 0.032077 * gamma_now.sin()
            - 0.014615 * (2.0 * gamma_now).cos()
            - 0.040849 * (2.0 * gamma_now).sin());
    let decl_now = 0.006918
        - 0.399912 * gamma_now.cos()
        + 0.070257 * gamma_now.sin()
        - 0.006758 * (2.0 * gamma_now).cos()
        + 0.000907 * (2.0 * gamma_now).sin()
        - 0.002697 * (3.0 * gamma_now).cos()
        + 0.00148 * (3.0 * gamma_now).sin();

    let time_offset = eqtime_now + 4.0 * lon_deg - 60.0 * tz_offset_hours;
    let tst = local_hour * 60.0 + time_offset;
    let ha_now = ((tst / 4.0) - 180.0).to_radians();
    let sin_elev = lat.sin() * decl_now.sin() + lat.cos() * decl_now.cos() * ha_now.cos();
    let elev_deg = sin_elev.clamp(-1.0, 1.0).asin().to_degrees() as f32;

    (sunrise, sunset, elev_deg)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-5 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    // Cosine easing for ultra-smooth perceptual transition
    0.5 - 0.5 * (t * std::f32::consts::PI).cos()
}

/// Evaluates daylight factor (0.0 = night, 1.0 = day) at a given local hour `h` in 0..24.
pub fn daylight_at_hour(
    h: f32,
    sunrise_h: f32,
    sunset_h: f32,
    transition_hours: f32,
) -> f32 {
    let half = (transition_hours * 0.5).max(0.001);
    let half_day = (sunset_h - sunrise_h).rem_euclid(24.0) * 0.5;
    // Distance from the middle of the day, measured around the clock so that days and fades
    // crossing midnight work like any other.
    let from_midday = (h - sunrise_h - half_day + 12.0).rem_euclid(24.0) - 12.0;
    1.0 - smoothstep(half_day - half, half_day + half, from_midday.abs())
}

pub fn evaluate(cfg: &DayNightConfig, now: DateTime<Local>) -> SolarStatus {
    let local_hour = now.hour() as f32
        + now.minute() as f32 / 60.0
        + now.second() as f32 / 3600.0;

    let (raw_rise, raw_set, elev) = compute_solar_times(now, cfg.latitude, cfg.longitude);
    let rise = raw_rise.map(|r| (r + cfg.sunrise_offset_minutes / 60.0).rem_euclid(24.0));
    let set = raw_set.map(|s| (s + cfg.sunset_offset_minutes / 60.0).rem_euclid(24.0));

    if !cfg.enabled {
        return SolarStatus {
            local_hour,
            sunrise_hour: rise,
            sunset_hour: set,
            solar_elevation_deg: elev,
            daylight_factor: 1.0,
            brightness_multiplier: 1.0,
            phase_label: "Schedule Disabled",
        };
    }

    let daylight = match cfg.override_mode {
        DayNightOverride::ForceDay => 1.0,
        DayNightOverride::ForceNight => 0.0,
        DayNightOverride::Auto => {
            let trans_h = (cfg.transition_minutes / 60.0).max(0.02);
            match cfg.mode {
                NightModeType::Astronomical => {
                    if let (Some(sr), Some(ss)) = (rise, set) {
                        daylight_at_hour(local_hour, sr, ss, trans_h)
                    } else {
                        // Polar day/night fallback via solar elevation
                        if elev >= 0.0 { 1.0 } else { 0.0 }
                    }
                }
                NightModeType::FixedSchedule => {
                    // Night starts at fixed_night_start_hour, day resumes at fixed_night_end_hour
                    daylight_at_hour(
                        local_hour,
                        cfg.fixed_night_end_hour,
                        cfg.fixed_night_start_hour,
                        trans_h,
                    )
                }
            }
        }
    };

    let brightness_multiplier =
        cfg.night_brightness + (cfg.day_brightness - cfg.night_brightness) * daylight;

    let phase_label = match cfg.override_mode {
        DayNightOverride::ForceDay => "Override: Day",
        DayNightOverride::ForceNight => "Override: Night",
        DayNightOverride::Auto => {
            if daylight >= 0.98 {
                "Daytime"
            } else if daylight <= 0.02 {
                "Nighttime"
            } else if local_hour < 12.0 {
                "Dawn Transition"
            } else {
                "Dusk Transition"
            }
        }
    };

    SolarStatus {
        local_hour,
        sunrise_hour: rise,
        sunset_hour: set,
        solar_elevation_deg: elev,
        daylight_factor: daylight,
        brightness_multiplier: brightness_multiplier.clamp(0.0, 1.0),
        phase_label,
    }
}

/// Samples 96 points across 0..24h for rendering the day/night brightness chart.
pub fn sample_day_curve(cfg: &DayNightConfig, now: DateTime<Local>) -> Vec<(f32, f32)> {
    let (raw_rise, raw_set, _) = compute_solar_times(now, cfg.latitude, cfg.longitude);
    let sr = match cfg.mode {
        NightModeType::Astronomical => raw_rise
            .map(|r| (r + cfg.sunrise_offset_minutes / 60.0).rem_euclid(24.0))
            .unwrap_or(7.0),
        NightModeType::FixedSchedule => cfg.fixed_night_end_hour,
    };
    let ss = match cfg.mode {
        NightModeType::Astronomical => raw_set
            .map(|s| (s + cfg.sunset_offset_minutes / 60.0).rem_euclid(24.0))
            .unwrap_or(19.0),
        NightModeType::FixedSchedule => cfg.fixed_night_start_hour,
    };
    let trans_h = (cfg.transition_minutes / 60.0).max(0.02);

    (0..=96)
        .map(|i| {
            let h = i as f32 * 0.25;
            let d = if !cfg.enabled {
                1.0
            } else {
                daylight_at_hour(h, sr, ss, trans_h)
            };
            let b = if !cfg.enabled {
                1.0
            } else {
                cfg.night_brightness + (cfg.day_brightness - cfg.night_brightness) * d
            };
            (h, b.clamp(0.0, 1.0))
        })
        .collect()
}

pub fn format_hour(h: f32) -> String {
    let total_min = (h.rem_euclid(24.0) * 60.0).round() as u32;
    let hh = (total_min / 60) % 24;
    let mm = total_min % 60;
    format!("{hh:02}:{mm:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    #[test]
    fn seattle_winter_solar_times_sane() {
        // Fixed to Pacific time so the result does not depend on the machine running the test
        let pst = FixedOffset::west_opt(8 * 3600).unwrap();
        let dt = pst.with_ymd_and_hms(2026, 12, 27, 15, 0, 0).unwrap();
        let (sr, ss, _elev) = compute_solar_times(dt, 47.6062, -122.3321);
        let sr = sr.expect("sunrise exists");
        let ss = ss.expect("sunset exists");
        // Seattle late December: sunrise ~07:55, sunset ~16:25 (in local PST)
        assert!(sr > 6.5 && sr < 9.0, "sunrise={sr}");
        assert!(ss > 15.0 && ss < 18.0, "sunset={ss}");
    }

    #[test]
    fn daylight_curve_smooth_and_bounded() {
        let d_midday = daylight_at_hour(12.0, 7.0, 17.0, 1.0);
        let d_midnight = daylight_at_hour(1.0, 7.0, 17.0, 1.0);
        let d_sunset = daylight_at_hour(17.0, 7.0, 17.0, 1.0);
        assert!(d_midday > 0.99);
        assert!(d_midnight < 0.01);
        assert!((d_sunset - 0.5).abs() < 0.05);
    }

    #[test]
    fn schedules_never_jump() {
        // (day starts, night starts, fade): ordinary, night from midnight, night from 01:30,
        // and a fade that crosses midnight
        for (rise, set, fade) in [(7.0, 22.0, 0.75), (7.0, 0.0, 1.0), (8.0, 1.5, 1.0), (7.0, 23.5, 3.0)] {
            let at = |minute: i32| daylight_at_hour(minute as f32 / 60.0, rise, set, fade);
            for minute in 0..1440 {
                let step = (at((minute + 1) % 1440) - at(minute)).abs();
                assert!(step < 0.05, "jump of {step} at minute {minute} for {rise}-{set}");
            }
            assert!((daylight_at_hour(rise, rise, set, fade) - 0.5).abs() < 0.01);
            assert!((daylight_at_hour(set, rise, set, fade) - 0.5).abs() < 0.01);
            assert!(daylight_at_hour(12.0, rise, set, fade) > 0.99);
            assert!(daylight_at_hour(4.5, rise, set, fade) < 0.01);
        }
    }
}
