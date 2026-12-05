use anyhow::{ensure, Context, Result};
use clap::{Parser, ValueEnum};
use gpu::{Camera, ContextGpu, Scene, Targets, Treatment, OFFSCREEN};
use serde_json::json;
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use strata_native_renderer::{assets, gpu};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, EventLoop},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Viewpoint {
    Overview,
    Waterfront,
    Mountains,
    Ocean,
}

impl Viewpoint {
    fn camera(self) -> Camera {
        match self {
            Self::Overview => Camera::overview(),
            Self::Waterfront => Camera::waterfront(),
            Self::Ocean => Camera::overview().tour(0.5),
            Self::Mountains => Camera {
                eye: strata_native_renderer::Vec3::new(488.0, 142.0, -255.0),
                target: strata_native_renderer::Vec3::new(674.0, 140.0, -512.0),
                fov: 49.0,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Grade {
    Baseline,
    Clear,
    Amber,
    Blue,
    Neutral,
}

impl From<Grade> for Treatment {
    fn from(grade: Grade) -> Self {
        match grade {
            Grade::Baseline => Self::Baseline,
            Grade::Clear => Self::Clear,
            Grade::Amber => Self::Amber,
            Grade::Blue => Self::Blue,
            Grade::Neutral => Self::Neutral,
        }
    }
}

#[derive(Parser)]
#[command(about = "Standalone Strata native renderer for a local BlueMap settlement export")]
struct Cli {
    #[arg(long, default_value = "../../public/world/forever")]
    assets: PathBuf,
    #[arg(long, value_enum, default_value = "overview")]
    camera: Viewpoint,
    #[arg(long, value_enum, default_value = "baseline")]
    grade: Grade,
    #[arg(long, default_value_t = 1240)]
    width: u32,
    #[arg(long, default_value_t = 710)]
    height: u32,
    #[arg(long)]
    benchmark: bool,
    #[arg(long, default_value_t = 150)]
    frames: u32,
    #[arg(long, default_value_t = 30)]
    hz: u32,
    #[arg(long)]
    snapshot: Option<PathBuf>,
    #[arg(long)]
    no_cull: bool,
    #[arg(long)]
    survey_greedy: bool,
    #[arg(long)]
    prefetch_probe: bool,
    #[arg(long)]
    tour: bool,
    #[arg(long, default_value_t = 0)]
    settle: u32,
}

fn instance() -> wgpu::Instance {
    wgpu::Instance::new(&wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..Default::default()
    })
}

fn millis(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

#[cfg(target_os = "macos")]
fn process_resources() -> serde_json::Value {
    // macOS rusage fills this C layout. Sampling self requires no additional entitlement.
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        libc::proc_pid_rusage(
            std::process::id() as i32,
            libc::RUSAGE_INFO_V4,
            (&mut info as *mut libc::rusage_info_v4).cast(),
        )
    } == 0;
    let mut timebase = libc::mach_timebase_info { numer: 0, denom: 0 };
    if !ok || unsafe { libc::mach_timebase_info(&mut timebase) } != 0 || timebase.denom == 0 {
        return serde_json::Value::Null;
    }
    let tick_ms = f64::from(timebase.numer) / f64::from(timebase.denom) / 1e6;
    json!({
        "physical_bytes": info.ri_phys_footprint, "resident_bytes": info.ri_resident_size,
        "cpu_ms": (info.ri_user_time + info.ri_system_time) as f64 * tick_ms,
    })
}

#[cfg(not(target_os = "macos"))]
fn process_resources() -> serde_json::Value {
    serde_json::Value::Null
}

fn summarize(values: &[f64]) -> serde_json::Value {
    if values.is_empty() {
        return serde_json::Value::Null;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let percentile = |p: f64| sorted[((sorted.len() - 1) as f64 * p).round() as usize];
    json!({ "p50": percentile(0.50), "p95": percentile(0.95), "mean": values.iter().sum::<f64>() / values.len() as f64 })
}

fn resources_percent(
    before: &serde_json::Value,
    after: &serde_json::Value,
    elapsed: f64,
) -> Option<f64> {
    Some((after["cpu_ms"].as_f64()? - before["cpu_ms"].as_f64()?) * 100.0 / elapsed)
}

fn offscreen(cli: Cli, began: Instant) -> Result<()> {
    ensure!(
        cli.frames > 0 && cli.frames <= 500 && cli.hz > 0 && cli.hz <= 144,
        "choose 1–500 frames and a cadence of 1–144 Hz"
    );
    let before = process_resources();
    let assets = assets::load(&cli.assets, cli.survey_greedy)?;
    let texture_layers = assets.textures.len() as u32;
    let instance = instance();
    let gpu = pollster::block_on(ContextGpu::new(&instance, None, texture_layers))?;
    let mut scene = Scene::new(&gpu, assets, OFFSCREEN)?;
    scene.set_treatment(cli.grade.into());
    let size = [cli.width, cli.height];
    let targets = Targets::new(&gpu.device, size, OFFSCREEN);
    let output = gpu::target(
        &gpu.device,
        size,
        OFFSCREEN,
        1,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        "resolved comparison color",
    );
    let output_view = output.create_view(&Default::default());
    let camera = cli.camera.camera();
    let mut frame_stats;
    let prepare = |gpu: &ContextGpu| {
        gpu.device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Native world frame"),
            })
    };
    let mut commands = prepare(&gpu);
    frame_stats = scene.encode(
        &gpu,
        &mut commands,
        &output_view,
        &targets,
        camera,
        None,
        !cli.no_cull,
    );
    gpu.queue.submit([commands.finish()]);
    gpu.wait();
    let startup_ms = millis(began);

    for _ in 0..cli.settle.min(120) {
        if !scene.has_pending_tiles() {
            break;
        }
        let mut commands = prepare(&gpu);
        frame_stats = scene.encode(
            &gpu,
            &mut commands,
            &output_view,
            &targets,
            camera,
            None,
            !cli.no_cull,
        );
        gpu.queue.submit([commands.finish()]);
        gpu.wait();
    }

    if let Some(path) = cli.snapshot.as_ref() {
        gpu::snapshot(&gpu, &output, size)?.save(path)?;
    }
    let mut gpu_ms = Vec::new();
    let mut submission_ms = Vec::new();
    let mut intervals_ms = Vec::new();
    let ready_resources = process_resources();
    let mut end_resources = ready_resources.clone();
    let mut wall_ms = 0.0;
    let mut cpu_percent = None;
    if cli.benchmark {
        for _ in 0..6 {
            let mut commands = prepare(&gpu);
            scene.encode(
                &gpu,
                &mut commands,
                &output_view,
                &targets,
                camera,
                None,
                !cli.no_cull,
            );
            gpu.queue.submit([commands.finish()]);
        }
        gpu.wait();
        let query_bytes = cli.frames as u64 * 16;
        let timing = gpu.timestamps.then(|| {
            let query = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("one GPU timestamp pair per measured frame"),
                ty: wgpu::QueryType::Timestamp,
                count: cli.frames * 2,
            });
            let resolve = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp resolve"),
                size: query_bytes,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            });
            let read = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("timestamp readback"),
                size: query_bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            (query, resolve, read)
        });
        let start_resources = process_resources();
        let start = Instant::now();
        let interval = Duration::from_secs_f64(1.0 / f64::from(cli.hz));
        let mut last_frame = None;
        for frame in 0..cli.frames {
            let frame_start = Instant::now();
            if let Some(previous) = last_frame.replace(frame_start) {
                intervals_ms.push(frame_start.duration_since(previous).as_secs_f64() * 1000.);
            }
            let camera = if cli.tour {
                camera.tour(frame as f32 / cli.frames as f32)
            } else {
                camera
            };
            let mut commands = prepare(&gpu);
            let stamps = timing
                .as_ref()
                .map(|(query, _, _)| wgpu::RenderPassTimestampWrites {
                    query_set: query,
                    beginning_of_pass_write_index: Some(2 * frame),
                    end_of_pass_write_index: Some(2 * frame + 1),
                });
            frame_stats = scene.encode(
                &gpu,
                &mut commands,
                &output_view,
                &targets,
                camera,
                stamps,
                !cli.no_cull,
            );
            gpu.queue.submit([commands.finish()]);
            submission_ms.push(millis(frame_start));
            let deadline = start + interval * (frame + 1);
            if let Some(left) = deadline.checked_duration_since(Instant::now()) {
                std::thread::sleep(left);
            }
        }
        gpu.wait();
        wall_ms = millis(start);
        end_resources = process_resources();
        cpu_percent = resources_percent(&start_resources, &end_resources, wall_ms);
        if let Some((query, resolve, read)) = timing {
            let mut commands = prepare(&gpu);
            commands.resolve_query_set(&query, 0..cli.frames * 2, &resolve, 0);
            commands.copy_buffer_to_buffer(&resolve, 0, &read, 0, query_bytes);
            gpu.queue.submit([commands.finish()]);
            let bytes = gpu::read_buffer(&gpu, &read)?;
            let period_ms = f64::from(gpu.queue.get_timestamp_period()) / 1e6;
            for pair in bytes.chunks_exact(16) {
                let begin = u64::from_ne_bytes(pair[..8].try_into().unwrap());
                let end = u64::from_ne_bytes(pair[8..].try_into().unwrap());
                if begin > 0 && end > begin {
                    gpu_ms.push((end - begin) as f64 * period_ms);
                }
            }
        }
    }
    let streaming = serde_json::to_value(&scene.streaming)?;
    let voxel_lod_bytes = scene.voxel_lod_bytes;
    let geometry = serde_json::to_value(&scene.stats)?;
    scene.release();
    drop(output_view);
    output.destroy();
    drop(targets);
    gpu.wait();
    std::thread::sleep(Duration::from_secs_f64(1.5));
    let released = process_resources();
    let adapter = gpu.adapter.get_info();
    let timestamp_available = gpu.timestamps;
    drop(gpu);
    drop(instance);
    std::thread::sleep(Duration::from_secs_f64(1.5));
    let after_device = process_resources();
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "adapter": adapter.name, "backend": format!("{:?}", adapter.backend),
            "camera": format!("{:?}", cli.camera),
            "grade": format!("{:?}", cli.grade), "size": size, "msaa": gpu::SAMPLES,
            "startup_ms": startup_ms, "geometry": geometry, "frame": frame_stats,
            "rss_and_footprint": { "before_device": before, "ready": ready_resources, "steady": end_resources, "after_release_1500ms": released, "after_device_drop_1500ms": after_device },
            "gpu_timestamp_available": timestamp_available, "gpu_timestamp_samples": gpu_ms.len(), "gpu_ms": summarize(&gpu_ms),
            "submit_cpu_wall_ms": summarize(&submission_ms), "benchmark_wall_ms": wall_ms,
            "cpu_percent_of_one_core": cpu_percent,
            "frame_intervals_ms": summarize(&intervals_ms), "streaming": streaming, "voxel_lod_bytes": voxel_lod_bytes,
        }))?
    );
    Ok(())
}

struct WindowRun {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: ContextGpu,
    scene: Scene,
    targets: Targets,
    camera: Camera,
    dragging: bool,
    tour_start: Option<Instant>,
    cursor: Option<PhysicalPosition<f64>>,
    cull: bool,
}

impl WindowRun {
    fn new(event_loop: &ActiveEventLoop, cli: &Cli) -> Result<Self> {
        let window = Arc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_title("Strata Native · Forever World")
                    .with_inner_size(LogicalSize::new(cli.width, cli.height))
                    .with_min_inner_size(LogicalSize::new(640, 420)),
            )?,
        );
        let physical = window.inner_size();
        let instance = instance();
        let surface = instance.create_surface(window.clone())?;
        let assets = assets::load(&cli.assets, false)?;
        let gpu = pollster::block_on(ContextGpu::new(
            &instance,
            Some(&surface),
            assets.textures.len() as u32,
        ))?;
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|format| !format.is_srgb())
            .context("no linear swapchain format for the comparison color pipeline")?;
        let mut config = surface
            .get_default_config(&gpu.adapter, physical.width.max(1), physical.height.max(1))
            .context("no supported swapchain")?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::Fifo;
        surface.configure(&gpu.device, &config);
        let mut scene = Scene::new(&gpu, assets, format)?;
        scene.set_treatment(cli.grade.into());
        let targets = Targets::new(&gpu.device, [config.width, config.height], format);
        Ok(Self {
            window,
            surface,
            config,
            gpu,
            scene,
            targets,
            camera: cli.camera.camera(),
            dragging: false,
            tour_start: cli.tour.then(Instant::now),
            cursor: None,
            cull: !cli.no_cull,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.gpu.device, &self.config);
        self.targets = Targets::new(&self.gpu.device, [width, height], self.config.format);
        self.window.request_redraw();
    }

    fn present(&mut self, event_loop: &ActiveEventLoop) {
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Lost | wgpu::SurfaceError::Outdated) => {
                self.resize(self.config.width, self.config.height);
                return;
            }
            Err(wgpu::SurfaceError::OutOfMemory) => {
                event_loop.exit();
                return;
            }
            Err(_) => return,
        };
        let view = frame.texture.create_view(&Default::default());
        let mut commands = self.gpu.device.create_command_encoder(&Default::default());
        let camera = self.tour_start.map_or(self.camera, |start| {
            self.camera
                .tour((start.elapsed().as_secs_f32() / 12.).min(1.))
        });
        self.scene.encode(
            &self.gpu,
            &mut commands,
            &view,
            &self.targets,
            camera,
            None,
            self.cull,
        );
        self.gpu.queue.submit([commands.finish()]);
        self.window.pre_present_notify();
        frame.present();
        if self
            .tour_start
            .is_some_and(|start| start.elapsed().as_secs_f32() < 12.)
        {
            self.window.request_redraw();
        }
    }
}

struct NativeApp {
    cli: Cli,
    run: Option<WindowRun>,
    fault: Option<anyhow::Error>,
}

impl ApplicationHandler for NativeApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.run.is_some() {
            return;
        }
        match WindowRun::new(event_loop, &self.cli) {
            Ok(run) => {
                self.run = Some(run);
                self.run.as_ref().unwrap().window.request_redraw();
            }
            Err(error) => {
                self.fault = Some(error);
                event_loop.exit();
            }
        }
    }
    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(run) = self.run.as_mut().filter(|run| run.window.id() == id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => run.resize(size.width, size.height),
            WindowEvent::RedrawRequested => run.present(event_loop),
            WindowEvent::Focused(false) => run.dragging = false,
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => run.dragging = state == ElementState::Pressed,
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(before) = run.cursor.filter(|_| run.dragging) {
                    run.camera.orbit(
                        (before.x - position.x) as f32 * 0.005,
                        (position.y - before.y) as f32 * 0.004,
                    );
                    run.window.request_redraw();
                }
                run.cursor = Some(position);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let y = match delta {
                    MouseScrollDelta::LineDelta(_, dy) => dy,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 * 0.02,
                };
                run.camera.zoom((-0.085 * y).exp());
                run.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                match event.logical_key.as_ref() {
                    Key::Named(NamedKey::Escape) => event_loop.exit(),
                    Key::Character("r" | "R" | "1") => {
                        run.camera = Camera::overview();
                        run.window.request_redraw();
                    }
                    Key::Character("2") => {
                        run.camera = Camera::waterfront();
                        run.window.request_redraw();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(run) = self.run.take() {
            run.gpu.wait();
            run.scene.release();
            run.gpu.wait();
        }
    }
}

fn main() -> Result<()> {
    let began = Instant::now();
    let cli = Cli::parse();
    if cli.prefetch_probe {
        println!(
            "{}",
            serde_json::to_string_pretty(&assets::prefetch_probe(&cli.assets)?)?
        );
        return Ok(());
    }
    ensure!(
        (64..=4096).contains(&cli.width) && (64..=4096).contains(&cli.height),
        "width and height must be 64–4096"
    );
    if cli.benchmark || cli.snapshot.is_some() {
        return offscreen(cli, began);
    }

    let event_loop = EventLoop::new()?;
    let mut app = NativeApp {
        cli,
        run: None,
        fault: None,
    };
    event_loop.run_app(&mut app)?;
    if let Some(error) = app.fault {
        return Err(error);
    }
    Ok(())
}
