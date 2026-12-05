use crate::{
    assets::Detail,
    mesh::{TileMesh, Vertex},
};
use anyhow::{ensure, Result};
use glam::Vec3;
use serde::Deserialize;
use std::{collections::BTreeMap, ops::Range};

#[derive(Deserialize)]
pub struct Spans {
    origin: [i32; 2],
    size: [usize; 2],
    step: i32,
    palette: Vec<(usize, usize, [u8; 3])>,
    columns: Vec<Vec<(i16, i16, usize)>>,
}

pub struct SpanBatch {
    pub coord: [i32; 2],
    pub min: Vec3,
    pub max: Vec3,
    pub opaque: Range<u32>,
    pub alpha: Range<u32>,
}

#[derive(Default)]
struct BatchIndices {
    opaque: Vec<u32>,
    alpha: Vec<u32>,
    bounds: Option<(Vec3, Vec3)>,
}

pub struct Lod {
    pub batches: Vec<SpanBatch>,
    pub detail: Detail,
    pub coverage: Vec<u32>,
    pub bounds: [f32; 4],
    pub step: f32,
    pub surfaces: Option<Surface>,
    pub palette: Vec<u32>,
    pub relief: std::collections::HashMap<[i32; 2], f32>,
    pub shoreline: std::collections::HashSet<[i32; 2]>,
}

impl Spans {
    pub fn mesh(self, materials: &[Option<(u16, bool)>]) -> Result<Lod> {
        let [width, depth] = self.size;
        ensure!(
            (1..=512).contains(&width)
                && (1..=512).contains(&depth)
                && self.columns.len() == width * depth
                && matches!(self.step, 2 | 4),
            "invalid saved span grid"
        );
        let mut vertices = Vec::new();
        let mut batches = BTreeMap::<[i32; 2], BatchIndices>::new();
        let step = self.step as f32;
        let max_y = self
            .columns
            .iter()
            .flatten()
            .map(|c| c.1)
            .max()
            .unwrap_or(32);
        let mut face = |batch: &mut BatchIndices,
                        corners: [[f32; 3]; 4],
                        material: (u16, bool),
                        tint: [u8; 3],
                        normal: [i8; 4]| {
            let offset = Vec3::new(self.origin[0] as f32, 0., self.origin[1] as f32);
            for position in corners {
                let point = offset + Vec3::from_array(position);
                batch.bounds = Some(batch.bounds.map_or((point, point), |(min, max)| {
                    (min.min(point), max.max(point))
                }));
            }
            let start = vertices.len() as u32;
            for (corner, uv) in
                corners
                    .into_iter()
                    .zip([[0, 65535], [0, 0], [65535, 0], [65535, 65535]])
            {
                vertices.push(Vertex {
                    position: corner.map(f32::to_bits),
                    uv,
                    normal,
                    color_ao: [tint[0], tint[1], tint[2], 255],
                    layer_lights: [material.0, 15 << 8],
                });
            }
            let indices = if material.1 {
                &mut batch.alpha
            } else {
                &mut batch.opaque
            };
            indices.extend([start, start + 1, start + 2, start, start + 2, start + 3]);
        };
        for z in 0..depth {
            for x in 0..width {
                let column = &self.columns[z * width + x];
                if column.is_empty() {
                    continue;
                }
                let coord = if self.step == 2 {
                    [
                        (self.origin[0] + x as i32 * self.step - 2).div_euclid(32),
                        (self.origin[1] + z as i32 * self.step - 2).div_euclid(32),
                    ]
                } else {
                    [0, 0]
                };
                let batch = batches.entry(coord).or_default();
                let x0 = x as f32 * step;
                let z0 = z as f32 * step;
                let x1 = x0 + step;
                let z1 = z0 + step;
                for &(lo, hi, kind) in column {
                    ensure!(
                        lo < hi && lo >= -64 && hi <= 320 && kind < self.palette.len(),
                        "invalid saved span"
                    );
                    let (top, side, tint) = self.palette[kind];
                    let Some(material) = materials.get(top).copied().flatten() else {
                        continue;
                    };
                    let side_material = materials.get(side).copied().flatten().unwrap_or(material);
                    let material_at_top = column
                        .iter()
                        .find(|&&(low, high, _)| low <= hi && high > hi)
                        .map(|s| s.2);
                    if material_at_top.is_none()
                        || material_at_top.is_some_and(|k| k != kind && k == 4)
                    {
                        let y = f32::from(hi);
                        face(
                            batch,
                            [[x0, y, z1], [x1, y, z1], [x1, y, z0], [x0, y, z0]],
                            material,
                            tint,
                            [0, 127, 0, 0],
                        );
                    }
                    for (dx, dz, normal) in [
                        (-1, 0, [-127, 0, 0, 0]),
                        (1, 0, [127, 0, 0, 0]),
                        (0, -1, [0, 0, -127, 0]),
                        (0, 1, [0, 0, 127, 0]),
                    ] {
                        let Some(nx) = x.checked_add_signed(dx) else {
                            continue;
                        };
                        let Some(nz) = z.checked_add_signed(dz) else {
                            continue;
                        };
                        if nx >= width || nz >= depth {
                            continue;
                        }
                        let neighbour = &self.columns[nz * width + nx];
                        if neighbour.is_empty() {
                            continue;
                        }
                        let blocked = |y| {
                            neighbour
                                .iter()
                                .any(|&(a, b, n)| a <= y && y < b && (n != 4 || kind == 4))
                        };
                        let mut y = lo;
                        while y < hi {
                            if blocked(y) {
                                y += 1;
                                continue;
                            }
                            let bottom = f32::from(y);
                            while y < hi && !blocked(y) {
                                y += 1;
                            }
                            let top = f32::from(y);
                            let corners = match (dx, dz) {
                                (-1, _) => [
                                    [x0, bottom, z0],
                                    [x0, bottom, z1],
                                    [x0, top, z1],
                                    [x0, top, z0],
                                ],
                                (1, _) => [
                                    [x1, bottom, z1],
                                    [x1, bottom, z0],
                                    [x1, top, z0],
                                    [x1, top, z1],
                                ],
                                (_, -1) => [
                                    [x1, bottom, z0],
                                    [x0, bottom, z0],
                                    [x0, top, z0],
                                    [x1, top, z0],
                                ],
                                _ => [
                                    [x0, bottom, z1],
                                    [x1, bottom, z1],
                                    [x1, top, z1],
                                    [x0, top, z1],
                                ],
                            };
                            face(batch, corners, side_material, tint, normal);
                        }
                    }
                }
            }
        }
        let opaque_count = batches.values().map(|b| b.opaque.len()).sum::<usize>() as u32;
        let mut indices = Vec::new();
        let mut transparent = Vec::new();
        let batches = batches
            .into_iter()
            .filter_map(|(coord, batch)| {
                let (min, max) = batch.bounds?;
                let opaque_start = indices.len() as u32;
                let alpha_start = opaque_count + transparent.len() as u32;
                indices.extend(batch.opaque);
                transparent.extend(batch.alpha);
                Some(SpanBatch {
                    coord,
                    min,
                    max,
                    opaque: opaque_start..indices.len() as u32,
                    alpha: alpha_start..opaque_count + transparent.len() as u32,
                })
            })
            .collect();
        indices.extend(transparent);
        let mut extrema = std::collections::HashMap::<[i32; 2], (i16, i16)>::new();
        let mut surface_kinds = std::collections::HashMap::new();
        for (i, column) in self.columns.iter().enumerate() {
            let Some(&(_, top, kind)) = column.last() else {
                continue;
            };
            let x = self.origin[0] + (i % width) as i32 * self.step;
            let z = self.origin[1] + (i / width) as i32 * self.step;
            let key = [(x - 2).div_euclid(32), (z - 2).div_euclid(32)];
            *surface_kinds.entry(key).or_insert(0u8) |= if kind == 4 { 1 } else { 2 };
            extrema
                .entry(key)
                .and_modify(|v| {
                    v.0 = v.0.min(top);
                    v.1 = v.1.max(top);
                })
                .or_insert((top, top));
        }
        let relief = extrema
            .into_iter()
            .map(|(coord, (lo, hi))| (coord, (i32::from(hi) - i32::from(lo)) as f32))
            .collect();
        let palette = self
            .palette
            .iter()
            .flat_map(|(top, side, color)| {
                let layer = |index: usize| {
                    materials
                        .get(index)
                        .copied()
                        .flatten()
                        .map_or(u32::MAX, |v| u32::from(v.0))
                };
                [
                    layer(*top),
                    layer(*side),
                    u32::from_le_bytes([color[0], color[1], color[2], 0]),
                ]
            })
            .collect();
        Ok(Lod {
            batches,
            palette,
            relief,
            shoreline: surface_kinds
                .into_iter()
                .filter_map(|(coord, flags)| (flags == 3).then_some(coord))
                .collect(),
            surfaces: None,
            detail: Detail {
                origin: self.origin,
                coord: [0, 0],
                mesh: TileMesh {
                    vertices,
                    indices,
                    opaque_count,
                    min: Vec3::new(0., 32., 0.),
                    max: Vec3::new(step * width as f32, max_y as f32, step * depth as f32),
                },
            },
            coverage: self
                .columns
                .iter()
                .map(|c| u32::from(!c.is_empty()))
                .collect(),
            bounds: [
                self.origin[0] as f32,
                self.origin[1] as f32,
                width as f32,
                depth as f32,
            ],
            step,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_incomplete_block_surface_array() {
        assert!(Surface::decode(vec![2, 0, 1, 0, 22, 0]).is_err());
        let mut bytes = vec![2, 0, 1, 0, 22];
        bytes.resize(5 + 44, 0);
        assert_eq!(Surface::decode(bytes).unwrap().size, [2, 1, 22]);
    }

    #[test]
    fn saved_span_generates_its_top_without_covering_missing_cells() {
        let lod = Spans {
            origin: [16, -16],
            size: [2, 1],
            step: 4,
            palette: vec![(0, 0, [255; 3])],
            columns: vec![vec![(60, 64, 0)], vec![]],
        }
        .mesh(&[Some((0, false))])
        .unwrap();
        assert_eq!(lod.coverage, [1, 0]);
        assert_eq!(lod.detail.mesh.indices.len(), 6);
        assert!(lod
            .detail
            .mesh
            .vertices
            .iter()
            .all(|v| f32::from_bits(v.position[1]) == 64.));
    }
}

pub struct Surface {
    pub size: [u32; 3],
    pub bytes: Vec<u8>,
}

impl Surface {
    pub fn decode(mut data: Vec<u8>) -> Result<Self> {
        ensure!(data.len() >= 5, "surface volume header missing");
        let width = u16::from_le_bytes([data[0], data[1]]) as u32;
        let depth = u16::from_le_bytes([data[2], data[3]]) as u32;
        let planes = u32::from(data[4]);
        ensure!(
            width > 0
                && width <= 2048
                && depth > 0
                && depth <= 2048
                && planes == 22
                && data.len() == 5 + (width * depth * planes) as usize,
            "surface volume dimensions"
        );
        data.drain(..5);
        Ok(Self {
            size: [width, depth, planes],
            bytes: data,
        })
    }
}
