use glam::{Mat4, Vec3};

use crate::gpu::Treatment;

pub struct Lighting {
    pub hour: Option<f32>,
    pub shadow_size: u32,
    pub water: bool,
    pub animate: bool,
    pub clouds: bool,
    pub redraw_shadows: bool,
}

impl Lighting {
    pub fn from_env() -> Self {
        let setting = |name| std::env::var(name).ok();
        Self {
            hour: setting("STRATA_HOUR")
                .and_then(|s| s.parse::<f32>().ok())
                .filter(|h| (0.0..24.0).contains(h)),
            shadow_size: match setting("STRATA_SHADOWS").as_deref() {
                Some("off") => 1,
                Some("low") => 1024,
                Some("high") => 3072,
                _ => 2048,
            },
            water: setting("STRATA_WATER").as_deref() != Some("off"),
            clouds: setting("STRATA_CLOUDS").as_deref() != Some("off"),
            animate: setting("STRATA_ANIMATION").as_deref() != Some("off"),
            redraw_shadows: setting("STRATA_SHADOW_BENCH").as_deref() == Some("1"),
        }
    }

    pub fn sun(&self, treatment: Treatment) -> (f32, Vec3, f32) {
        let hour = self.hour.unwrap_or(match treatment {
            Treatment::Clear | Treatment::Baseline | Treatment::Neutral => 13.25,
            Treatment::Amber => 17.15,
            Treatment::Blue => 18.6,
        });
        let phase = (hour - 12.0) * std::f32::consts::PI / 12.0;
        let altitude = (phase.cos() * 0.92).asin();
        let azimuth = 1.8 + (hour - 12.0) * 0.17;
        let direction = Vec3::new(
            azimuth.cos() * altitude.cos(),
            altitude.sin(),
            azimuth.sin() * altitude.cos(),
        );
        let energy = smooth(0.0, 0.30, direction.y);
        (hour, direction, energy)
    }

    pub fn shadow_matrix(direction: Vec3) -> Mat4 {
        let center = Vec3::new(521.0, 76.0, -275.0);
        let light = Mat4::look_at_rh(center + direction * 300.0, center, Vec3::Y);
        Mat4::orthographic_rh(-142.0, 142.0, -142.0, 142.0, 3.0, 570.0) * light
    }
}

fn smooth(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
