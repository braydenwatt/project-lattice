use std::time::Instant;
use strata_native_renderer::gpu::{self, ContextGpu};

const FRAMES: u32 = 180;

pub struct Measure {
    pub hz: u32,
    pub query: wgpu::QuerySet,
    started: Option<Instant>,
    marks: Vec<f64>,
    submissions: Vec<f64>,
}

impl Measure {
    pub fn new(gpu: &ContextGpu) -> Option<Self> {
        let hz = std::env::var("STRATA_BENCH_HZ").ok()?.parse().ok()?;
        if !gpu.timestamps || ![30, 60].contains(&hz) {
            return None;
        }
        Some(Self {
            hz,
            started: None,
            marks: Vec::new(),
            submissions: Vec::new(),
            query: gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("Slint lab world render timestamps"),
                ty: wgpu::QueryType::Timestamp,
                count: FRAMES * 2,
            }),
        })
    }

    pub fn stamps(&self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let i = self.marks.len() as u32;
        (i < FRAMES).then(|| wgpu::RenderPassTimestampWrites {
            query_set: &self.query,
            beginning_of_pass_write_index: Some(i * 2),
            end_of_pass_write_index: Some(i * 2 + 1),
        })
    }

    pub fn submitted(&mut self, begin: Instant) {
        let first = *self.started.get_or_insert(begin);
        self.marks
            .push(begin.duration_since(first).as_secs_f64() * 1000.);
        self.submissions.push(begin.elapsed().as_secs_f64() * 1000.);
    }

    pub fn report(&self, gpu: &ContextGpu) -> anyhow::Result<bool> {
        if self.marks.len() != FRAMES as usize {
            return Ok(false);
        }
        let resolve = |usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Timestamp data only"),
                size: FRAMES as u64 * 16,
                usage,
                mapped_at_creation: false,
            })
        };
        let buffer = resolve(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
        let read = resolve(wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let mut commands = gpu.device.create_command_encoder(&Default::default());
        commands.resolve_query_set(&self.query, 0..FRAMES * 2, &buffer, 0);
        commands.copy_buffer_to_buffer(&buffer, 0, &read, 0, FRAMES as u64 * 16);
        gpu.queue.submit([commands.finish()]);
        let period = gpu.queue.get_timestamp_period() as f64 / 1e6;
        let bytes = gpu::read_buffer(gpu, &read)?;
        let mut world_gpu: Vec<_> = bytes
            .chunks_exact(16)
            .filter_map(|pair| {
                let start = u64::from_ne_bytes(pair[..8].try_into().unwrap());
                let end = u64::from_ne_bytes(pair[8..].try_into().unwrap());
                (end > start).then(|| (end - start) as f64 * period)
            })
            .collect();
        let mut pacing: Vec<_> = self.marks.windows(2).map(|w| w[1] - w[0]).collect();
        let mut submissions = self.submissions.clone();
        println!(
            "{}",
            serde_json::json!({
                "backend": "Slint FemtoVG/wgpu", "target_hz": self.hz, "frames": FRAMES,
                "world_gpu_ms": stats(&mut world_gpu), "cpu_submission_ms": stats(&mut submissions),
                "render_callback_spacing_ms": stats(&mut pacing),
            })
        );
        Ok(true)
    }
}

fn stats(values: &mut [f64]) -> serde_json::Value {
    if values.is_empty() {
        return serde_json::Value::Null;
    }
    values.sort_by(f64::total_cmp);
    let q = |p| values[((values.len() - 1) as f64 * p) as usize];
    serde_json::json!({"p50": q(0.50), "p95": q(0.95)})
}
