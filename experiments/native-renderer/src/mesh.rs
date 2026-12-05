// PRBM v1 format interpreted from BlueMap 5.29's PRBMWriter and PRBMLoader.
// The underlying PRWM format is by Kevin Chapelier. See licenses/.
use anyhow::{bail, ensure, Context, Result};
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use rustc_hash::FxHashMap;
use std::ops::Range;

#[repr(C)]
#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub position: [u32; 3], // exact Float32 bits, also used as the weld key
    pub uv: [u16; 2],
    pub normal: [i8; 4],
    pub color_ao: [u8; 4],
    pub layer_lights: [u16; 2],
}
pub const ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Unorm16x2, 2 => Snorm8x4, 3 => Unorm8x4, 4 => Uint16x2
];

pub struct MaterialGroup {
    pub material: usize,
    pub source: Range<usize>,
}

pub struct Prbm<'a> {
    source_vertices: usize,
    attrs: [&'a [u8]; 7],
    indices: &'a [u8],
    index_width: usize,
    pub groups: Vec<MaterialGroup>,
}

const LAYOUT: [(&str, u8, usize); 7] = [
    ("position", 0x21, 12),
    ("normal", 0x63, 3),
    ("color", 0x67, 3),
    ("uv", 0x11, 8),
    ("ao", 0x47, 1),
    ("blocklight", 0x03, 1),
    ("sunlight", 0x03, 1),
];

fn u24(bytes: &[u8]) -> usize {
    (bytes[0] as usize) | (bytes[1] as usize) << 8 | (bytes[2] as usize) << 16
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn alignment(value: usize) -> usize {
    (value + 3) & !3
}

impl<'a> Prbm<'a> {
    pub fn decode(data: &'a [u8]) -> Result<Self> {
        let header = data.get(..8).context("truncated PRBM header")?;
        ensure!(
            header[0] == 1 && header[1] & 0x20 == 0,
            "only little-endian PRBM v1 is supported"
        );
        let source_vertices = u24(&header[2..5]);
        let index_count = u24(&header[5..8]);
        let indexed = header[1] & 0x80 != 0;
        let index_width = if indexed {
            if header[1] & 0x40 != 0 {
                4
            } else {
                2
            }
        } else {
            0
        };
        ensure!(
            indexed || (index_count == 0 && header[1] & 0x40 == 0),
            "invalid unindexed header"
        );
        let mut attrs = [&[][..]; 7];
        let mut seen = [false; 7];
        let mut offset = 8;
        for _ in 0..(header[1] & 0x1f) {
            let rest = data.get(offset..).context("truncated PRBM attribute")?;
            let end = rest
                .iter()
                .position(|&v| v == 0)
                .context("unterminated attribute name")?;
            let name = std::str::from_utf8(&rest[..end])?;
            let layout_id = LAYOUT
                .iter()
                .position(|(key, _, _)| key == &name)
                .with_context(|| format!("unexpected attribute {name}"))?;
            let (_, format, width) = LAYOUT[layout_id];
            ensure!(
                !seen[layout_id] && rest.get(end + 1) == Some(&format),
                "wrong or duplicate format for {name}"
            );
            offset = alignment(offset + end + 2);
            let end = offset + width * source_vertices;
            attrs[layout_id] = data.get(offset..end).context("truncated attribute data")?;
            seen[layout_id] = true;
            offset = end;
        }
        ensure!(
            seen.into_iter().all(|present| present),
            "missing PRBM attributes"
        );
        offset = alignment(offset);
        let end = offset + index_count * index_width;
        let indices = data
            .get(offset..end)
            .context("truncated PRBM index buffer")?;
        let draw_count = if indexed {
            index_count
        } else {
            source_vertices
        };
        if indexed {
            for i in 0..index_count {
                let value = if index_width == 2 {
                    u16::from_le_bytes(indices[i * 2..i * 2 + 2].try_into().unwrap()) as usize
                } else {
                    u32_at(indices, i * 4) as usize
                };
                ensure!(
                    value < source_vertices,
                    "PRBM vertex index outside attribute arrays"
                );
            }
        }
        offset = alignment(end);
        let mut groups = Vec::new();
        let mut cursor = 0;
        loop {
            let record = data
                .get(offset..offset + 4)
                .context("missing material sentinel")?;
            let material = u32_at(record, 0);
            if material == u32::MAX {
                break;
            }
            let fields = data
                .get(offset + 4..offset + 12)
                .context("truncated material group")?;
            let start = u32_at(fields, 0) as usize;
            let count = u32_at(fields, 4) as usize;
            let end = start + count;
            ensure!(
                start == cursor && count % 3 == 0 && end <= draw_count,
                "invalid material group partition"
            );
            groups.push(MaterialGroup {
                material: material as usize,
                source: start..end,
            });
            cursor = end;
            offset += 12;
        }
        ensure!(
            cursor == draw_count,
            "material groups do not cover the mesh"
        );
        Ok(Self {
            source_vertices,
            attrs,
            indices,
            index_width,
            groups,
        })
    }

    pub fn source_vertices(&self) -> usize {
        self.source_vertices
    }

    fn source_index(&self, i: usize) -> usize {
        match self.index_width {
            2 => u16::from_le_bytes(self.indices[i * 2..i * 2 + 2].try_into().unwrap()) as usize,
            4 => u32_at(self.indices, i * 4) as usize,
            _ => i,
        }
    }

    pub fn pack(&self, material_map: &[Option<(u16, bool)>]) -> Result<TileMesh> {
        let mut lookup = FxHashMap::<Vertex, u32>::default();
        lookup.reserve(self.source_vertices / 2);
        let mut vertices = Vec::with_capacity(self.source_vertices / 2);
        let mut solid = Vec::with_capacity(self.source_vertices);
        let mut alpha = Vec::new();
        let mut min = Vec3::splat(f32::INFINITY);
        let mut max = Vec3::splat(f32::NEG_INFINITY);
        for group in &self.groups {
            let Some((layer, blended)) = material_map.get(group.material).copied().flatten() else {
                bail!("mesh uses an unregistered material {}", group.material);
            };
            let draw = if blended { &mut alpha } else { &mut solid };
            for draw_index in group.source.clone() {
                let i = self.source_index(draw_index);
                let position = std::array::from_fn(|axis| u32_at(self.attrs[0], 12 * i + 4 * axis));
                let point = Vec3::from_array(position.map(f32::from_bits));
                ensure!(point.is_finite(), "non-finite mesh vertex");
                let uv = std::array::from_fn(|axis| {
                    let component = f32::from_bits(u32_at(self.attrs[3], i * 8 + 4 * axis));
                    (component.clamp(0.0, 1.0) * 65535.0).round() as u16
                });
                let normal = self.attrs[1];
                let color = self.attrs[2];
                let vertex = Vertex {
                    position,
                    uv,
                    normal: [
                        normal[i * 3] as i8,
                        normal[i * 3 + 1] as i8,
                        normal[i * 3 + 2] as i8,
                        0,
                    ],
                    color_ao: [
                        color[i * 3],
                        color[i * 3 + 1],
                        color[i * 3 + 2],
                        self.attrs[4][i],
                    ],
                    layer_lights: [
                        layer,
                        self.attrs[5][i] as u16 | (self.attrs[6][i] as u16) << 8,
                    ],
                };
                let index = *lookup.entry(vertex).or_insert_with(|| {
                    let index = vertices.len() as u32;
                    vertices.push(vertex);
                    min = min.min(point);
                    max = max.max(point);
                    index
                });
                draw.push(index);
            }
        }
        let opaque_count = solid.len() as u32;
        solid.extend(alpha);
        if vertices.is_empty() {
            min = Vec3::ZERO;
            max = Vec3::ZERO;
        }
        Ok(TileMesh {
            vertices,
            indices: solid,
            opaque_count,
            min,
            max,
        })
    }

    pub fn flat_cube_triangles(&self, material_map: &[Option<(u16, bool)>]) -> (usize, usize) {
        let mut eligible = 0;
        let mut count = 0;
        for group in &self.groups {
            let Some((_, blend)) = material_map[group.material] else {
                continue;
            };
            for j in (group.source.start..group.source.end).step_by(3) {
                count += 1;
                if blend {
                    continue;
                }
                let points = [j, j + 1, j + 2].map(|index| self.source_index(index));
                let positions = points.map(|i| {
                    Vec3::from_array(std::array::from_fn(|k| {
                        f32::from_bits(u32_at(self.attrs[0], i * 12 + k * 4))
                    }))
                });
                let min = positions[0].min(positions[1]).min(positions[2]);
                let max = positions[0].max(positions[1]).max(positions[2]);
                let extent = (max - min).to_array();
                let axis_aligned =
                    extent.iter().filter(|n| **n == 1.0).count() == 2 && extent.contains(&0.0);
                let shade = |i: usize| &self.attrs[2][i * 3..i * 3 + 3];
                let same_light = points.windows(2).all(|w| {
                    shade(w[0]) == shade(w[1])
                        && self.attrs[4..7].iter().all(|attr| attr[w[0]] == attr[w[1]])
                });
                if axis_aligned && positions.iter().all(|v| *v == v.round()) && same_light {
                    eligible += 1;
                }
            }
        }
        (eligible, count)
    }
}

pub struct TileMesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub opaque_count: u32,
    pub min: Vec3,
    pub max: Vec3,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct MergeFace {
    anchor: [i32; 3],
    axis: usize,
    normal: [i8; 4],
    color_ao: [u8; 4],
    layer_lights: [u16; 2],
    uv: [u8; 4],
}

impl MergeFace {
    fn from_triangles(vertices: &[Vertex], pair: &[u32]) -> Option<Self> {
        let first = vertices[pair[0] as usize];
        if first.layer_lights[0] & 0x8000 != 0 {
            return None;
        }
        let axis = first.normal[..3]
            .iter()
            .position(|n| n.unsigned_abs() == 127)?;
        if first.normal[..3]
            .iter()
            .enumerate()
            .any(|(i, n)| i != axis && *n != 0)
        {
            return None;
        }
        let tangent = [(axis + 1) % 3, (axis + 2) % 3];
        let mut anchor = [i32::MAX; 3];
        let mut samples = [([0; 3], [0; 2]); 6];
        for (sample, &index) in samples.iter_mut().zip(pair) {
            let v = vertices[index as usize];
            if (v.normal, v.color_ao, v.layer_lights)
                != (first.normal, first.color_ao, first.layer_lights)
                || v.uv.iter().any(|&uv| uv != 0 && uv != 65535)
            {
                return None;
            }
            let position = v.position.map(f32::from_bits);
            if position.iter().any(|&x| x != x.round()) {
                return None;
            }
            let xyz = position.map(|x| x as i32);
            for i in 0..3 {
                anchor[i] = anchor[i].min(xyz[i]);
            }
            *sample = (xyz, v.uv);
        }
        let mut uv = [u8::MAX; 4];
        let mut coverage = [0u8; 2];
        for (i, (xyz, texel)) in samples.into_iter().enumerate() {
            let [u, v] = tangent.map(|a| xyz[a] - anchor[a]);
            if xyz[axis] != anchor[axis] || !(0..=1).contains(&u) || !(0..=1).contains(&v) {
                return None;
            }
            let corner = (u + v * 2) as usize;
            let mapped = u8::from(texel[0] != 0) | (u8::from(texel[1] != 0) << 1);
            if uv[corner] != u8::MAX && uv[corner] != mapped {
                return None;
            }
            uv[corner] = mapped;
            coverage[i / 3] |= 1 << corner;
        }
        if coverage[0] | coverage[1] != 15
            || coverage.iter().any(|mask| mask.count_ones() != 3)
            || !matches!(coverage[0] & coverage[1], 0b1001 | 0b0110)
            || (uv[0] ^ uv[1]).count_ones() != 1
            || (uv[0] ^ uv[2]).count_ones() != 1
            || uv[1] == uv[2]
            || uv[3] != (uv[0] ^ 3)
        {
            return None;
        }
        Some(Self {
            anchor,
            axis,
            normal: first.normal,
            color_ao: first.color_ao,
            layer_lights: first.layer_lights,
            uv,
        })
    }
}

impl TileMesh {
    pub fn exact_merge_survey(&self) -> (usize, usize) {
        // Count contiguous strips across one tangent. Eligibility requires identical
        // material, tint, AO, lighting, normals, and full-block UV orientation.
        let mut faces = FxHashMap::<MergeFace, u32>::default();
        for pair in self.indices[..self.opaque_count as usize].chunks_exact(6) {
            if let Some(face) = MergeFace::from_triangles(&self.vertices, pair) {
                *faces.entry(face).or_default() += 1;
            }
        }
        let mut pairs = 0;
        let mut seams = 0;
        for (face, &count) in &faces {
            if count == 1 {
                pairs += 1;
                let mut next = *face;
                next.anchor[(face.axis + 1) % 3] += 1;
                seams += usize::from(faces.get(&next) == Some(&1));
            }
        }
        (pairs, seams)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quad_file() -> Vec<u8> {
        let mut file = vec![1, 7, 6, 0, 0, 0, 0, 0];
        let points: [[f32; 3]; 6] = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
        ];
        let uv: [[f32; 2]; 6] = [
            [0.0, 0.0],
            [1.0, 1.0],
            [1.0, 0.0],
            [0.0, 0.0],
            [0.0, 1.0],
            [1.0, 1.0],
        ];
        let mut add = |name: &str, flags: u8, bytes: &[u8]| {
            file.extend_from_slice(name.as_bytes());
            file.extend_from_slice(&[0, flags]);
            file.resize(alignment(file.len()), 0);
            file.extend_from_slice(bytes);
        };
        add("position", 0x21, bytemuck::cast_slice(&points));
        add("normal", 0x63, &[0, 127, 0].repeat(6));
        add("color", 0x67, &[255; 18]);
        add("uv", 0x11, bytemuck::cast_slice(&uv));
        add("ao", 0x47, &[255; 6]);
        add("blocklight", 0x03, &[0; 6]);
        add("sunlight", 0x03, &[15; 6]);
        file.resize(alignment(file.len()), 0);
        for n in [0u32, 0, 6, u32::MAX] {
            file.extend_from_slice(&n.to_le_bytes());
        }
        file
    }

    #[test]
    fn welds_quad_without_changing_triangle_topology() {
        let file = quad_file();
        let tile = Prbm::decode(&file)
            .unwrap()
            .pack(&[Some((21, false))])
            .unwrap();
        assert_eq!(std::mem::size_of::<Vertex>(), 28);
        assert_eq!(tile.vertices.len(), 4);
        assert_eq!(tile.indices, [0, 1, 2, 0, 3, 1]);
        assert_eq!(tile.opaque_count, 6);
        assert_eq!(tile.vertices[0].layer_lights[0], 21);
    }

    #[test]
    fn rejects_truncation_and_out_of_range_group() {
        let mut file = quad_file();
        assert!(Prbm::decode(&file[..file.len() - 5]).is_err());
        let count = file.len() - 8;
        file[count..count + 4].copy_from_slice(&9u32.to_le_bytes());
        assert!(Prbm::decode(&file).is_err());
    }

    #[test]
    fn preserves_blend_bucket() {
        let file = quad_file();
        let tile = Prbm::decode(&file)
            .unwrap()
            .pack(&[Some((0, true))])
            .unwrap();
        assert_eq!(tile.opaque_count, 0);
        assert_eq!(tile.indices.len(), 6);
    }
}
