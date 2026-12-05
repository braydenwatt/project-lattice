mod art;
mod camera;
mod measure;

use anyhow::{Context, Result};
use camera::{Ground, Snapshot};
use slint::wgpu_24::WGPUConfiguration;
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, Image, ModelRc, RenderingState, Timer, TimerMode, VecModel};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use strata_native_renderer::{
    assets,
    gpu::{self, Camera, ContextGpu, Scene, Targets, Treatment, OFFSCREEN},
    Vec3,
};

slint::slint! { import { Hero } from "src/hero.slint"; export { Hero } }

struct View {
    camera: Camera,
    flight: Option<(Instant, Camera, i32)>,
    ground: Ground,
    destination: Camera,
    idle: Instant,
}
struct Render {
    scene: Scene,
    surface: Option<(Targets, wgpu::Texture)>,
    last_camera: Option<Camera>,
}

impl Render {
    fn draw(
        &mut self,
        gpu: &ContextGpu,
        size: [u32; 2],
        camera: Camera,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) -> Result<Option<Image>> {
        let resized = self.surface.as_ref().is_none_or(|(t, _)| t.size != size);
        if resized {
            let t = Targets::new(&gpu.device, size, OFFSCREEN);
            let shared = gpu::target(
                &gpu.device,
                size,
                OFFSCREEN,
                1,
                wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                "Shared Living Hero",
            );
            self.surface = Some((t, shared));
        }
        let (targets, shared) = self.surface.as_ref().context("missing shared texture")?;
        let mut cmd = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        self.scene.encode(
            gpu,
            &mut cmd,
            &shared.create_view(&Default::default()),
            targets,
            camera,
            timestamps,
            true,
        );
        gpu.queue.submit([cmd.finish()]);
        self.last_camera = Some(camera);
        Ok(if resized {
            Some(Image::try_from(shared.clone())?)
        } else {
            None
        })
    }
}

fn main() -> Result<()> {
    let launch = Instant::now();
    let public = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../public");
    let world = public.join("world/forever");
    let snap: Snapshot = serde_json::from_slice(&std::fs::read(world.join("snapshot.json"))?)?;
    let ground = Ground::load(&world.join("clearance.bin"), snap.clearance)?;
    let (destination, notice) = camera::destination(snap.player, &ground);
    let data = assets::load(&world, false);
    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..Default::default()
    });
    let layers = data.as_ref().map_or(1, |a| a.textures.len() as u32);
    let gpu = Rc::new(pollster::block_on(ContextGpu::new(
        &instance, None, layers,
    ))?);
    slint::BackendSelector::new()
        .require_wgpu_24(WGPUConfiguration::Manual {
            instance,
            adapter: gpu.adapter.clone(),
            device: gpu.device.clone(),
            queue: gpu.queue.clone(),
        })
        .select()?;
    let app = Hero::new()?;
    app.set_metadata(
        format!(
            "Minecraft {}  |  Last played {}",
            snap.minecraft,
            snap.last_played.split('T').next().unwrap_or("")
        )
        .into(),
    );
    app.set_arrival(notice.into());
    let files = [
        "gate",
        "workshop",
        "portal",
        "stronghold",
        "portrait",
        "rooftop",
    ];
    let titles = [
        "Red gate",
        "Across the workshop",
        "Portal room",
        "In the stronghold",
        "At the entrance",
        "Copper rooftops",
    ];
    let images: Rc<Vec<_>> = Rc::new(
        files
            .iter()
            .map(|file| art::load(&public.join("art").join(format!("{file}.png"))))
            .collect::<Result<_, _>>()?,
    );
    app.set_artwork(images[0].clone());
    app.set_photos(ModelRc::from(Rc::new(VecModel::from(images[..3].to_vec()))));
    let index = Rc::new(RefCell::new(0_i32));
    let show_photo = {
        let weak = app.as_weak();
        let index = index.clone();
        move |i: i32| {
            if let Some(a) = weak.upgrade() {
                let i = i.rem_euclid(images.len() as i32);
                *index.borrow_mut() = i;
                a.set_gallery_image(images[i as usize].clone());
                a.set_gallery_title(titles[i as usize].into());
                a.set_sheet(2);
            }
        }
    };
    app.on_gallery(show_photo.clone());
    app.on_step_photo(move |offset| {
        let next = *index.borrow() + offset;
        show_photo(next);
    });

    let view = Rc::new(RefCell::new(View {
        camera: Camera::overview(),
        flight: None,
        ground,
        destination,
        idle: Instant::now(),
    }));
    let mut data = Some(data);
    let view_render = view.clone();
    let weak = app.as_weak();
    let mut renderer = None;
    let mut measure = measure::Measure::new(&gpu);
    let hz = measure.as_ref().map_or(30, |bench| bench.hz);
    let fixed = measure.is_some();
    let demo = std::env::args().any(|arg| arg == "--demo");
    let mut redraw = Instant::now();
    app.window()
        .set_rendering_notifier(move |state, _| {
            let Some(a) = weak.upgrade() else { return };
            match state {
                RenderingState::RenderingSetup => {
                    if let Some(data) = data.take() {
                        match data.and_then(|data| Scene::new(&gpu, data, OFFSCREEN)) {
                            Ok(mut scene) => {
                                scene.set_treatment(Treatment::Amber);
                                eprintln!(
                                    "geometry {}",
                                    serde_json::to_string(&scene.stats).unwrap()
                                );
                                renderer = Some(Render {
                                    scene,
                                    surface: None,
                                    last_camera: None,
                                });
                            }
                            Err(e) => {
                                eprintln!("Forever World export: {e:#}");
                                a.set_notice(
                                    "Live terrain unavailable. Showing screenshot artwork.".into(),
                                );
                            }
                        }
                    }
                }
                RenderingState::BeforeRendering if !a.get_static_art() && a.get_sheet() == 0 => {
                    let Some(r) = &mut renderer else { return };
                    let scale = a.window().scale_factor().min(1.16);
                    let size = if fixed {
                        [1240, 710]
                    } else {
                        [
                            (a.get_scene_width() * scale).round().max(1.) as u32,
                            (a.get_scene_height() * scale).round().max(1.) as u32,
                        ]
                    };
                    let camera = view_render.borrow().camera;
                    if !fixed
                        && r.last_camera.is_some_and(|last| {
                            last.eye == camera.eye && last.target == camera.target
                        })
                        && r.surface.as_ref().is_some_and(|(t, _)| t.size == size)
                    {
                        return;
                    }
                    if fixed && redraw.elapsed() < Duration::from_millis(800) && a.get_ready() {
                        return;
                    }
                    let begin = Instant::now();
                    let timestamps = if a.get_ready() {
                        measure.as_ref().and_then(|bench| bench.stamps())
                    } else {
                        None
                    };
                    let timing = timestamps.is_some();
                    let frame = r.draw(&gpu, size, camera, timestamps);
                    if timing && frame.is_ok() {
                        if let Some(bench) = &mut measure {
                            bench.submitted(begin);
                        }
                    }
                    match frame {
                        Ok(Some(image)) => {
                            a.set_terrain(image);
                            if !a.get_ready() {
                                redraw = Instant::now();
                                println!(
                                    "first world submitted {:0.1} ms",
                                    launch.elapsed().as_secs_f64() * 1000.
                                );
                            }
                            a.set_ready(true);
                        }
                        Ok(None) => {}
                        Err(e) => {
                            eprintln!("Terrain presentation: {e:#}");
                            a.set_ready(false);
                        }
                    }
                }
                RenderingState::AfterRendering => {
                    if let Some(bench) = &measure {
                        match bench.report(&gpu) {
                            Ok(true) => {
                                measure = None;
                                let _ = slint::quit_event_loop();
                            }
                            Ok(false) => {}
                            Err(e) => {
                                eprintln!("{e:#}");
                                measure = None;
                                let _ = slint::quit_event_loop();
                            }
                        }
                    }
                }
                RenderingState::RenderingTeardown => {
                    if let Some(r) = renderer.take() {
                        r.scene.release();
                    }
                }
                _ => {}
            }
        })
        .map_err(|e| anyhow::anyhow!("Slint rendering notifier: {e:?}"))?;

    let weak = app.as_weak();
    app.on_explore(move || {
        if let Some(a) = weak.upgrade() {
            a.set_mode(1);
            a.window().request_redraw();
        }
    });
    for (mode, event) in [(2, "play"), (4, "back"), (1, "reset")] {
        let weak = app.as_weak();
        let view = view.clone();
        let callback = move || {
            let Some(a) = weak.upgrade() else { return };
            if mode == 4 && a.get_mode() == 0 {
                return;
            }
            let mut v = view.borrow_mut();
            if a.get_reduced() {
                v.camera = if mode == 2 {
                    v.destination
                } else {
                    Camera::overview()
                };
                v.flight = None;
                a.set_mode(if mode == 2 {
                    3
                } else if mode == 1 {
                    1
                } else {
                    0
                });
            } else {
                v.flight = Some((Instant::now(), v.camera, mode));
                a.set_mode(mode);
            }
            a.window().request_redraw();
        };
        match event {
            "play" => app.on_play(callback),
            "back" => app.on_back(callback),
            _ => app.on_reset(callback),
        }
    }
    let weak = app.as_weak();
    let orbit = view.clone();
    app.on_drag(move |x, y, pan| {
        let mut v = orbit.borrow_mut();
        v.flight = None;
        if pan {
            let offset = v.camera.eye - v.camera.target;
            let right = Vec3::Y.cross(offset).normalize_or_zero();
            let forward = right.cross(Vec3::Y);
            let step = (-right * x + forward * y) * offset.length() * 0.0013;
            v.camera.eye += step;
            v.camera.target += step;
        } else {
            v.camera.orbit(-x * 0.005, -y * 0.005);
        }
        v.camera.eye = v.ground.fit(v.camera.eye, 1.4);
        if let Some(a) = weak.upgrade() {
            a.window().request_redraw();
        }
    });
    let weak = app.as_weak();
    let zoom = view.clone();
    app.on_zoom(move |delta| {
        let mut v = zoom.borrow_mut();
        v.camera.zoom((-delta * 0.0014).exp());
        v.camera.eye = v.ground.fit(v.camera.eye, 1.4);
        if let Some(a) = weak.upgrade() {
            a.window().request_redraw();
        }
    });
    let weak = app.as_weak();
    let timer = Timer::default();
    let mut unfocused_since = None;
    timer.start(
        TimerMode::Repeated,
        Duration::from_secs_f64(1. / f64::from(hz)),
        move || {
            let Some(a) = weak.upgrade() else { return };
            if a.get_static_art() || a.get_sheet() != 0 {
                return;
            }
            if fixed {
                a.window().request_redraw();
                return;
            }
            let mut v = view.borrow_mut();
            let active = a
                .window()
                .with_winit_window(|w| w.has_focus() && w.is_minimized() != Some(true))
                .unwrap_or(true);
            if !active && !demo {
                unfocused_since.get_or_insert_with(Instant::now);
                return;
            }
            if let Some(since) = unfocused_since.take() {
                let paused = since.elapsed();
                v.idle += paused;
                if let Some((began, _, _)) = &mut v.flight {
                    *began += paused;
                }
            }
            if let Some((began, start, mode)) = v.flight {
                let duration = match mode {
                    2 => 8.4,
                    1 => 0.65,
                    _ => 1.05,
                };
                let p = (began.elapsed().as_secs_f32() / duration).min(1.);
                if mode == 2 {
                    v.camera = camera::approach(start, v.destination, &v.ground, p);
                } else {
                    let end = Camera::overview();
                    let t = camera::smooth(p);
                    v.camera = Camera {
                        eye: v.ground.fit(start.eye.lerp(end.eye, t), 1.25),
                        target: start.target.lerp(end.target, t),
                        fov: start.fov + (end.fov - start.fov) * t,
                    };
                }
                if p >= 1. {
                    v.flight = None;
                    v.idle = Instant::now();
                    a.set_mode(if mode == 2 {
                        3
                    } else if mode == 1 {
                        1
                    } else {
                        0
                    });
                }
                a.window().request_redraw();
            } else if a.get_mode() == 0 {
                if a.get_reduced() {
                    let start = Camera::overview();
                    if v.camera.eye != start.eye {
                        v.camera = start;
                        a.window().request_redraw();
                    }
                } else {
                    let t = v.idle.elapsed().as_secs_f32();
                    v.camera = Camera::overview();
                    let drift = (t / 19.).sin();
                    v.camera.eye += Vec3::new(drift * 5.2, (t / 24.).sin() * 1.1, -drift * 3.2);
                    v.camera.target.x += (t / 23.).sin() * 2.3;
                    a.window().request_redraw();
                }
            }
        },
    );
    app.show()?;
    println!(
        "window shown {:0.1} ms",
        launch.elapsed().as_secs_f64() * 1000.
    );
    if demo {
        for (seconds, event) in [(4, 1), (5, 2), (7, 3), (9, 4)] {
            let weak = app.as_weak();
            Timer::single_shot(Duration::from_secs(seconds), move || {
                let Some(a) = weak.upgrade() else { return };
                match event {
                    1 => a.invoke_explore(),
                    2 => a.invoke_drag(-115., 38., false),
                    3 => a.invoke_back(),
                    _ => a.invoke_play(),
                }
            });
        }
    }
    slint::run_event_loop()?;
    Ok(())
}
