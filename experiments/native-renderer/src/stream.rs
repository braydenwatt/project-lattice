use crate::assets::{Detail, TileSource};
use glam::Vec3;
use std::{collections::HashSet, sync::mpsc, thread, time::Instant};

pub struct Prepared {
    pub detail: Detail,
    pub compact: Option<Vec<u16>>,
    pub index_count: u32,
}

impl Prepared {
    pub fn new(mut detail: Detail) -> Self {
        let compact = (detail.mesh.vertices.len() <= u16::MAX as usize + 1).then(|| {
            detail
                .mesh
                .indices
                .iter()
                .map(|&index| index as u16)
                .collect()
        });
        let index_count = detail.mesh.indices.len() as u32;
        if compact.is_some() {
            detail.mesh.indices = Vec::new();
        }
        Self {
            detail,
            compact,
            index_count,
        }
    }

    pub fn bytes(&self) -> u64 {
        let size = if self.compact.is_some() { 2 } else { 4 };
        let bytes = u64::from(self.index_count) * size;
        self.detail.mesh.vertices.len() as u64 * std::mem::size_of::<crate::mesh::Vertex>() as u64
            + bytes.next_multiple_of(4)
    }
}

pub struct Ready {
    pub coord: [i32; 2],
    pub detail: Option<Prepared>,
    pub queued: Instant,
    pub decoded: Instant,
}

pub struct Stream {
    pub pending: HashSet<[i32; 2]>,
    pub missing: HashSet<[i32; 2]>,
    pub deferred: HashSet<[i32; 2]>,
    pub center: Option<[i32; 2]>,
    requests: mpsc::SyncSender<([i32; 2], Instant)>,
    pub completed: mpsc::Receiver<Ready>,
    pub ready: Option<Ready>,
    pub camera_target: Option<Vec3>,
    pub camera_step: Vec3,
}

impl Stream {
    pub fn new(source: TileSource) -> Self {
        let (requests, incoming) = mpsc::sync_channel::<([i32; 2], Instant)>(8);
        let (finished, completed) = mpsc::sync_channel(4);
        thread::spawn(move || {
            while let Ok((coord, queued)) = incoming.recv() {
                let detail = match source.fetch(coord) {
                    Ok(detail) => detail.map(Prepared::new),
                    Err(error) => {
                        eprintln!("terrain tile {coord:?}: {error:#}");
                        None
                    }
                };
                if finished
                    .send(Ready {
                        coord,
                        detail,
                        queued,
                        decoded: Instant::now(),
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            pending: HashSet::new(),
            missing: HashSet::new(),
            deferred: HashSet::new(),
            center: None,
            requests,
            completed,
            ready: None,
            camera_target: None,
            camera_step: Vec3::ZERO,
        }
    }

    pub fn request(&mut self, coord: [i32; 2]) -> bool {
        if self.requests.try_send((coord, Instant::now())).is_err() {
            return false;
        }
        self.pending.insert(coord);
        true
    }
}
