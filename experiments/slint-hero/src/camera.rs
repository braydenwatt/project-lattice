use serde::Deserialize;
use std::{fs, path::Path};
use strata_native_renderer::{gpu::Camera, Vec3};

#[derive(Deserialize)]
pub struct Snapshot {
    pub minecraft: String,
    #[serde(rename = "lastPlayed")]
    pub last_played: String,
    pub player: Option<Player>,
    pub clearance: Layout,
}

#[derive(Deserialize)]
pub struct Player {
    position: [f32; 3],
    rotation: [f32; 2],
    dimension: String,
}

#[derive(Deserialize)]
pub struct Layout {
    origin: [i32; 2],
    size: [usize; 2],
}

pub struct Ground {
    heights: Vec<u8>,
    layout: Layout,
}

impl Ground {
    pub fn load(path: &Path, layout: Layout) -> std::io::Result<Self> {
        Ok(Self {
            heights: fs::read(path)?,
            layout,
        })
    }

    fn sample(&self, x: f32, z: f32, floor: bool) -> Option<f32> {
        let x = usize::try_from(x.floor() as i32 - self.layout.origin[0]).ok()?;
        let z = usize::try_from(z.floor() as i32 - self.layout.origin[1]).ok()?;
        let [w, h] = self.layout.size;
        if x >= w || z >= h {
            return None;
        }
        let i = 2 * (x + z * w + usize::from(floor) * w * h);
        let value = i16::from_le_bytes(self.heights.get(i..i + 2)?.try_into().ok()?);
        (value != i16::MIN).then_some(f32::from(value))
    }

    fn highest(&self, point: Vec3) -> Option<f32> {
        let mut top = f32::NEG_INFINITY;
        for dx in [-0.55, 0., 0.55] {
            for dz in [-0.55, 0., 0.55] {
                top = top.max(self.sample(point.x + dx, point.z + dz, false)?);
            }
        }
        Some(top)
    }

    pub fn fit(&self, mut point: Vec3, margin: f32) -> Vec3 {
        point.y = point.y.max(self.highest(point).unwrap_or(103.) + margin);
        point
    }
}

fn look(yaw: f32, pitch: f32) -> Vec3 {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    Vec3::new(-y.sin() * p.cos(), -p.sin(), y.cos() * p.cos())
}

pub fn destination(player: Option<Player>, ground: &Ground) -> (Camera, &'static str) {
    let scenic = ground.fit(Vec3::new(518.5, 71., -286.5), 1.35);
    if let Some(player) = player.filter(|p| p.dimension == "minecraft:overworld") {
        let pos = Vec3::from(player.position);
        let [yaw, pitch] = player.rotation;
        let direction = look(yaw, pitch.clamp(-8., 8.));
        let eye = pos + Vec3::Y * 1.62;
        if ground
            .highest(pos)
            .is_some_and(|height| eye.y >= height + 1.2)
        {
            return (
                Camera {
                    eye,
                    target: eye + direction * 48.,
                    fov: 65.,
                },
                "Reached the saved position above ground.",
            );
        }
        let forward = look(yaw, 0.);
        let side = Vec3::new(forward.z, 0., -forward.x);
        for distance in [8., 10., 12., 14., 17., 21., 25.] {
            for lateral in [0., 2., -2., 4., -4., 6., -6.] {
                let mut point = pos - forward * distance + side * lateral;
                if let (Some(surface), Some(floor), Some(nearby)) = (
                    ground.sample(point.x, point.z, false),
                    ground.sample(point.x, point.z, true),
                    ground.highest(point),
                ) {
                    if surface == floor && nearby <= surface + 0.5 && surface <= pos.y + 4. {
                        point.y = nearby + 1.62;
                        return (
                            Camera {
                                eye: point,
                                target: point + direction * 48.,
                                fov: 65.,
                            },
                            "Ended outdoors beside the covered saved position.",
                        );
                    }
                }
            }
        }
    }
    (
        Camera {
            eye: scenic,
            target: scenic + look(0., 1.) * 48.,
            fov: 65.,
        },
        "Ended at the settlement overlook.",
    )
}

fn curve(points: &[Vec3], t: f32) -> Vec3 {
    let segment = t * (points.len() - 1) as f32;
    let i = (segment as usize).min(points.len() - 2);
    let u = segment - i as f32;
    let b = points[i];
    let c = points[i + 1];
    let a = if i == 0 { 2. * b - c } else { points[i - 1] };
    let d = points.get(i + 2).copied().unwrap_or(2. * c - b);
    (2. * b
        + (c - a) * u
        + (2. * a - 5. * b + 4. * c - d) * u * u
        + (-a + 3. * b - 3. * c + d) * u * u * u)
        * 0.5
}

pub fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

pub fn approach(start: Camera, end: Camera, ground: &Ground, progress: f32) -> Camera {
    let t = smooth(progress);
    let north = (-311_f32).min(end.eye.z - 21.);
    let eye = curve(
        &[
            start.eye,
            ground.fit(Vec3::new(467., 107., -270.), 5.),
            ground.fit(Vec3::new(494., 93., north - 22.), 5.),
            ground.fit(
                Vec3::new(end.eye.x - 5., (end.eye.y + 14.).max(80.), north),
                4.,
            ),
            ground.fit(end.eye + Vec3::new(-1., 4.8, -8.), 2.),
            end.eye,
        ],
        t,
    );
    let target = curve(
        &[
            start.target,
            Vec3::new(531., 79., -303.),
            Vec3::new(544., 74., -304.),
            Vec3::new(537., 70., -258.),
            end.target,
        ],
        t,
    );
    Camera {
        eye: ground.fit(eye, 1.35),
        target,
        fov: start.fov + (end.fov - start.fov) * t,
    }
}
