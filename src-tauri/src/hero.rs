use anyhow::{Context, Result};
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAutoresizingMaskOptions, NSView, NSWindowOrderingMode};
use objc2_core_graphics::{kCGColorSpaceSRGB, CGColorSpace};
use objc2_quartz_core::CAMetalLayer;
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    time::Instant,
};
use strata_native_renderer::{
    assets,
    gpu::{Camera, ContextGpu, Scene, Targets, Treatment},
    wgpu, Vec3,
};
use tauri::{path::BaseDirectory, App, Manager};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    ready_ms: f64,
    fps: f64,
    submit_ms: f64,
    triangles: u32,
}

#[derive(Default, Clone, Serialize)]
pub struct Feedback {
    sample: Option<Sample>,
    fault: Option<String>,
    pending_tiles: bool,
}

fn camera_tile(camera: Camera) -> [i32; 2] {
    [camera.target.x, camera.target.z].map(|v| ((v - 2.0) / 32.0).floor() as i32)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Quality {
    Hybrid,
    Cinematic,
    Standard,
    Voxel,
    Surface,
}

impl Quality {
    fn new(value: &str) -> Self {
        if std::env::var("STRATA_TERRAIN").as_deref() == Ok("extended") {
            return Self::Cinematic;
        }
        match std::env::var("STRATA_LOD").as_deref().unwrap_or(value) {
            "cinematic" => Self::Cinematic,
            "off" | "standard" => Self::Standard,
            "voxel" => Self::Voxel,
            "surface" => Self::Surface,
            _ => Self::Hybrid,
        }
    }

    fn lod(self) -> &'static str {
        match self {
            Self::Hybrid => "hybrid",
            Self::Voxel => "voxel",
            Self::Surface => "surface",
            _ => "off",
        }
    }
}

struct Frame {
    quality: Quality,
    camera: Camera,
    size: [u32; 2],
    treatment: Treatment,
    animate: bool,
}

#[derive(Default)]
struct Mailbox {
    next: Option<Frame>,
    feedback: Feedback,
    closed: bool,
    suspended: bool,
    quality: Option<Quality>,
    requested_tile: Option<[i32; 2]>,
}

#[derive(Default)]
pub struct HeroHost {
    work: Arc<(Mutex<Mailbox>, Condvar)>,
}

impl HeroHost {
    pub fn install(app: &App) -> Result<()> {
        let window = app
            .get_webview_window("main")
            .context("main window unavailable")?;
        let bundled = app
            .path()
            .resolve("world/forever", BaseDirectory::Resource)?;
        let assets = if bundled.join("settings.json").is_file() {
            bundled
        } else if cfg!(debug_assertions) {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../public/world/forever")
        } else {
            bundled
        };
        let host = Self::default();
        let work = host.work.clone();
        app.manage(host);
        window.with_webview(move |webview| {
            if let Err(error) = Self::attach(webview.inner().cast(), assets, work.clone()) {
                Self::fail(&work, error);
            }
        })?;
        Ok(())
    }

    fn attach(
        web: *mut NSView,
        assets: PathBuf,
        work: Arc<(Mutex<Mailbox>, Condvar)>,
    ) -> Result<()> {
        let main = MainThreadMarker::new().context("AppKit setup requires the main thread")?;
        // Tauri provides the live WKWebView on the main thread for the duration of the callback.
        let web = unsafe { web.as_ref() }.context("WKWebView unavailable")?;
        let parent = unsafe { web.superview() }.context("WKWebView has no content view")?;
        let layer = CAMetalLayer::new();
        let srgb = unsafe { CGColorSpace::with_name(Some(kCGColorSpaceSRGB)) };
        layer.setColorspace(srgb.as_deref());
        let backing = NSView::initWithFrame(NSView::alloc(main), web.frame());
        backing.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewHeightSizable
                | NSAutoresizingMaskOptions::ViewWidthSizable,
        );
        backing.setLayer(Some(&layer));
        backing.setWantsLayer(true);
        parent.addSubview_positioned_relativeTo(&backing, NSWindowOrderingMode::Below, Some(web));

        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..Default::default()
        });
        let layer_address = std::ptr::from_ref(&*layer) as usize;
        // The unconfigured surface retains the layer across render sessions.
        // Each session gets its own surface so a configured swapchain is released
        // along with the scene and device when Minecraft starts.
        let layer_owner = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(
                layer_address as *mut std::ffi::c_void,
            ))
        }?;
        std::thread::Builder::new()
            .name("strata-metal".into())
            .spawn(move || {
                let _layer_owner = layer_owner;
                let worker = || -> Result<()> {
                    while let Some(first) = Self::next(&work, None) {
                        let quality = first.quality;
                        // _layer_owner keeps this same CAMetalLayer valid.
                        let surface = unsafe {
                            instance.create_surface_unsafe(
                                wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(
                                    layer_address as *mut std::ffi::c_void,
                                ),
                            )
                        }?;
                        let started = Instant::now();
                        let stream = std::env::var("STRATA_STREAM").as_deref() != Ok("off")
                            && quality != Quality::Cinematic
                            && assets.join("terrain-materials.json").is_file();
                        let data = assets::load_profile(
                            &assets,
                            false,
                            stream,
                            quality == Quality::Cinematic,
                            quality.lod(),
                        )?;
                        let gpu = pollster::block_on(ContextGpu::new(
                            &instance,
                            Some(&surface),
                            data.textures.len() as u32,
                        ))?;
                        let mut config = surface
                            .get_default_config(&gpu.adapter, first.size[0], first.size[1])
                            .context("unsupported native surface")?;
                        config.format = surface
                            .get_capabilities(&gpu.adapter)
                            .formats
                            .into_iter()
                            .find(|format| !format.is_srgb())
                            .context("no display-RGB swapchain format")?;
                        surface.configure(&gpu.device, &config);
                        let mut targets = Targets::new(&gpu.device, first.size, config.format);
                        let mut scene = Scene::new(&gpu, data, config.format)?;
                        let mut next = Self::take_latest(&work, quality).unwrap_or(first);
                        let mut first_frame = None;
                        let mut last_sample = Instant::now();
                        let mut frame_count = 0;
                        let mut submit_total = 0.0;
                        loop {
                            if next.size != targets.size {
                                config.width = next.size[0];
                                config.height = next.size[1];
                                surface.configure(&gpu.device, &config);
                                targets = Targets::new(&gpu.device, next.size, config.format);
                            }
                            match surface.get_current_texture() {
                                Ok(frame) => {
                                    let begin = Instant::now();
                                    scene.set_treatment(next.treatment);
                                    scene.set_animate(next.animate);
                                    let view = frame.texture.create_view(&Default::default());
                                    let mut encoder =
                                        gpu.device.create_command_encoder(&Default::default());
                                    let stats = scene.encode(
                                        &gpu,
                                        &mut encoder,
                                        &view,
                                        &targets,
                                        next.camera,
                                        None,
                                        true,
                                    );
                                    gpu.queue.submit([encoder.finish()]);
                                    submit_total += begin.elapsed().as_secs_f64() * 1000.0;
                                    frame.present();
                                    {
                                        let mut mailbox = work.0.lock().unwrap();
                                        if !mailbox.suspended && mailbox.quality == Some(quality) {
                                            mailbox.feedback.pending_tiles = scene
                                                .has_pending_tiles()
                                                || mailbox.requested_tile
                                                    != Some(camera_tile(next.camera));
                                        }
                                    }
                                    frame_count += 1;
                                    let elapsed = last_sample.elapsed().as_secs_f64();
                                    if first_frame.is_none() || elapsed >= 1.6 {
                                        let ready_ms = *first_frame.get_or_insert_with(|| {
                                            started.elapsed().as_secs_f64() * 1000.0
                                        });
                                        let fps = if elapsed >= 1.6 && frame_count > 1 {
                                            f64::from(frame_count) / elapsed
                                        } else {
                                            0.0
                                        };
                                        let mut mailbox = work.0.lock().unwrap();
                                        if !mailbox.suspended && mailbox.quality == Some(quality) {
                                            mailbox.feedback.sample = Some(Sample {
                                                ready_ms,
                                                fps,
                                                submit_ms: submit_total / f64::from(frame_count),
                                                triangles: stats.triangles_submitted,
                                            });
                                        }
                                        last_sample = Instant::now();
                                        frame_count = 0;
                                        submit_total = 0.0;
                                    }
                                }
                                Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                                    surface.configure(&gpu.device, &config);
                                }
                                Err(wgpu::SurfaceError::Timeout) => {}
                                Err(error) => return Err(error.into()),
                            }
                            let Some(frame) = Self::next(&work, Some(quality)) else {
                                break;
                            };
                            next = frame;
                        }
                        gpu.wait();
                        scene.release();
                        gpu.wait();
                        drop(targets);
                        drop(surface);
                        drop(gpu);
                    }
                    Ok(())
                };
                if let Err(error) = worker() {
                    Self::fail(&work, error);
                }
            })?;
        Ok(())
    }

    fn next(work: &(Mutex<Mailbox>, Condvar), current: Option<Quality>) -> Option<Frame> {
        let mut slot = work
            .1
            .wait_while(work.0.lock().unwrap(), |slot| {
                !slot.closed
                    && match current {
                        Some(quality) => {
                            !slot.suspended && slot.quality == Some(quality) && slot.next.is_none()
                        }
                        None => slot.suspended || slot.next.is_none(),
                    }
            })
            .unwrap();
        if slot.closed || slot.suspended || current.is_some_and(|q| slot.quality != Some(q)) {
            return None;
        }
        slot.next.take()
    }

    fn take_latest(work: &(Mutex<Mailbox>, Condvar), quality: Quality) -> Option<Frame> {
        let mut slot = work.0.lock().unwrap();
        if slot.suspended || slot.quality != Some(quality) {
            return None;
        }
        slot.next.take()
    }

    pub fn suspend(&self, suspended: bool) {
        let mut slot = self.work.0.lock().unwrap();
        slot.suspended = suspended;
        slot.next = None;
        slot.feedback = Feedback::default();
        self.work.1.notify_all();
    }

    fn fail(work: &(Mutex<Mailbox>, Condvar), error: anyhow::Error) {
        eprintln!("Project Lattice native terrain: {error:#}");
        let mut slot = work.0.lock().unwrap();
        slot.feedback.fault =
            Some("Live terrain is unavailable. Showing Minecraft screenshot artwork.".into());
    }
}

impl Drop for HeroHost {
    fn drop(&mut self) {
        self.work.0.lock().unwrap().closed = true;
        self.work.1.notify_all();
    }
}

#[tauri::command]
pub fn hero_frame(
    host: tauri::State<'_, HeroHost>,
    eye: [f32; 3],
    target: [f32; 3],
    fov: f32,
    width: u32,
    height: u32,
    grade: String,
    animate: bool,
    quality: Option<String>,
) -> Feedback {
    let mut work = host.work.0.lock().unwrap();
    let eye = Vec3::from(eye);
    let target = Vec3::from(target);
    if !work.suspended
        && work.feedback.fault.is_none()
        && eye.is_finite()
        && target.is_finite()
        && eye.distance_squared(target) > 0.001
        && (10.0..=100.0).contains(&fov)
        && (1..=4096).contains(&width)
        && (1..=4096).contains(&height)
    {
        let camera = if std::env::var("STRATA_CAPTURE_POSE").as_deref() == Ok("waterfront") {
            Camera::waterfront()
        } else {
            Camera { eye, target, fov }
        };
        let quality = Quality::new(quality.as_deref().unwrap_or("hybrid"));
        if work.quality.replace(quality) != Some(quality) {
            work.feedback = Feedback::default();
        }
        let tile = camera_tile(camera);
        if work.requested_tile.replace(tile) != Some(tile) {
            work.feedback.pending_tiles = true;
        }
        work.next = Some(Frame {
            quality,
            camera,
            size: [width, height],
            animate,
            treatment: match grade.as_str() {
                "baseline" => Treatment::Baseline,
                "clear" => Treatment::Clear,
                "blue" => Treatment::Blue,
                "neutral" => Treatment::Neutral,
                _ => Treatment::Amber,
            },
        });
        host.work.1.notify_one();
    }
    work.feedback.clone()
}

#[tauri::command]
pub fn hero_review() -> Option<[String; 2]> {
    let raw = std::env::args()
        .find_map(|arg| arg.strip_prefix("--cinematic-review=").map(str::to_owned))?;
    let (render, mask) = raw.split_once(',')?;
    let supported = ["baseline", "clear", "amber", "blue", "neutral"];
    (supported.contains(&render) && supported.contains(&mask)).then(|| [render.into(), mask.into()])
}
