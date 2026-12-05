use crate::mesh::{Prbm, TileMesh};
use anyhow::{ensure, Context, Result};
use base64::Engine;
use flate2::read::GzDecoder;
use image::{imageops, RgbaImage};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const FOCUS: [f32; 2] = [526.0, -283.0];
const DETAIL_RADIUS: i32 = 176;
const LOW_RADIUS: i32 = 510;
const MAX_FILE: u64 = 32 * 1024 * 1024;

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Grid {
    tile_size: [i32; 2],
    #[serde(default)]
    translate: [i32; 2],
}

#[derive(Deserialize)]
struct Settings {
    hires: Grid,
    lowres: Grid,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TextureRecord {
    texture: String,
    resource_path: String,
    #[serde(default)]
    half_transparent: bool,
    animation: Option<serde_json::Value>,
    color: [f32; 4],
}

pub struct TextureFrame {
    pub image: RgbaImage,
    pub animation: Vec<(RgbaImage, u32)>,
    pub water: bool,
}

pub struct Detail {
    pub origin: [i32; 2],
    pub coord: [i32; 2],
    pub mesh: TileMesh,
}

pub struct Low {
    pub origin: [i32; 2],
    pub texture: RgbaImage,
}

#[derive(Default, Serialize)]
pub struct AssetStats {
    pub detail_tiles: usize,
    pub low_tiles: usize,
    pub source_vertices: usize,
    pub source_groups: usize,
    pub packed_vertices: usize,
    pub triangle_count: usize,
    pub materials: usize,
    pub source_attribute_bytes: usize,
    pub flat_cube_triangles: Option<usize>,
    pub merge_eligible_quads: Option<usize>,
    pub merge_strip_seams: Option<usize>,
    pub decode_ms: f64,
    pub pack_ms: f64,
}

pub struct Assets {
    pub stream: Option<TileSource>,
    pub lod: Option<crate::lod::Lod>,
    pub detail: Vec<Detail>,
    pub textures: Vec<TextureFrame>,
    pub low: Vec<Low>,
    pub detail_grid_origin: [f32; 4],
    pub mask: [[u32; 4]; 8],
    pub low_size: [i32; 2],
    pub stats: AssetStats,
}

fn tile_path(root: &Path, lod: u8, coord: [i32; 2], extension: &str) -> PathBuf {
    fn split(n: i32) -> String {
        let digits = n.to_string();
        let (sign, digits) = digits
            .strip_prefix('-')
            .map_or(("", digits.as_str()), |rest| ("-", rest));
        format!(
            "{sign}{}",
            digits
                .chars()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join("/")
        )
    }
    root.join(format!(
        "tiles/{lod}/x{}/z{}{extension}",
        split(coord[0]),
        split(coord[1])
    ))
}

fn tile_window(
    root: &Path,
    grid: &Grid,
    radius: i32,
    focus: [f32; 2],
    lod: u8,
    ext: &str,
) -> Vec<([i32; 2], PathBuf)> {
    let center: [i32; 2] = std::array::from_fn(|i| {
        ((focus[i] - grid.translate[i] as f32) / grid.tile_size[i] as f32).floor() as i32
    });
    let [dx, dz] = grid.tile_size.map(|size| radius / size);
    (center[1] - dz..=center[1] + dz)
        .flat_map(|z| (center[0] - dx..=center[0] + dx).map(move |x| [x, z]))
        .map(|coord| (coord, tile_path(root, lod, coord, ext)))
        .filter(|(_, file)| file.is_file())
        .collect()
}

fn gunzip(file: &Path) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    GzDecoder::new(File::open(file)?)
        .take(MAX_FILE + 1)
        .read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 <= MAX_FILE,
        "local asset is larger than the import budget"
    );
    Ok(data)
}

fn decode_texture(texture: &TextureRecord) -> Result<TextureFrame> {
    let payload = texture
        .texture
        .split_once(',')
        .context("texture is not a data URL")?
        .1;
    let decoded = base64::engine::general_purpose::STANDARD.decode(payload)?;
    let atlas = image::load_from_memory(&decoded)?.into_rgba8();
    let mut animation = Vec::new();
    if let Some(meta) = &texture.animation {
        let size = atlas.width().min(atlas.height());
        let frame_time = meta["frametime"].as_u64().unwrap_or(1).clamp(1, 1200) as u32;
        let (columns, rows) = (atlas.width() / size, atlas.height() / size);
        let sequence = match meta["frames"].as_array() {
            Some(entries) => entries
                .iter()
                .filter_map(|v| {
                    let index = v.as_u64().or_else(|| v["index"].as_u64())?;
                    let ticks = v["time"]
                        .as_u64()
                        .unwrap_or(u64::from(frame_time))
                        .clamp(1, 1200);
                    (index < u64::from(columns * rows)).then_some((index as u32, ticks as u32))
                })
                .collect(),
            None => (0..columns * rows)
                .map(|i| (i, frame_time))
                .collect::<Vec<_>>(),
        };
        for (index, ticks) in sequence {
            animation.push((
                imageops::crop_imm(
                    &atlas,
                    (index % columns) * size,
                    (index / columns) * size,
                    size,
                    size,
                )
                .to_image(),
                ticks,
            ));
        }
    }
    let image = animation.first().map_or(atlas, |(first, _)| first.clone());
    Ok(TextureFrame {
        image,
        animation,
        water: matches!(
            texture.resource_path.as_str(),
            "minecraft:block/water_flow" | "minecraft:block/water_still"
        ),
    })
}

pub fn load(root: &Path, analyze: bool) -> Result<Assets> {
    let stream = std::env::var("STRATA_STREAM").as_deref() == Ok("on");
    load_mode(root, analyze, stream)
}

pub fn load_mode(root: &Path, analyze: bool, stream: bool) -> Result<Assets> {
    load_profile(
        root,
        analyze,
        stream,
        std::env::var("STRATA_TERRAIN").as_deref() == Ok("extended"),
        &std::env::var("STRATA_LOD").unwrap_or_default(),
    )
}

pub fn load_profile(
    root: &Path,
    analyze: bool,
    stream: bool,
    extended: bool,
    lod_mode: &str,
) -> Result<Assets> {
    let begin = std::time::Instant::now();
    let settings: Settings = serde_json::from_reader(
        File::open(root.join("settings.json"))
            .context("point --assets at an existing Forever World BlueMap export")?,
    )?;
    ensure!(
        settings.hires.tile_size == [32, 32] && settings.lowres.tile_size == [500, 500],
        "unsupported grid in this experiment"
    );
    let detail_radius = if extended { 352 } else { DETAIL_RADIUS };
    let high_paths = tile_window(root, &settings.hires, detail_radius, FOCUS, 0, ".prbm.gz");
    let low_paths = tile_window(root, &settings.lowres, LOW_RADIUS, FOCUS, 1, ".png");
    ensure!(
        !high_paths.is_empty() && !low_paths.is_empty(),
        "missing the settlement detail or backdrop tiles"
    );

    let blobs: Vec<_> = high_paths
        .par_iter()
        .map(|(coord, path)| {
            gunzip(path)
                .with_context(|| format!("decode {}", path.display()))
                .map(|data| (*coord, data))
        })
        .collect::<Result<_>>()?;

    let mut material_ids = BTreeSet::new();
    let mut stats = AssetStats {
        detail_tiles: blobs.len(),
        low_tiles: low_paths.len(),
        ..Default::default()
    };
    for (_, blob) in &blobs {
        let source = Prbm::decode(blob)?;
        stats.source_vertices += source.source_vertices();
        stats.source_groups += source.groups.len();
        material_ids.extend(source.groups.iter().map(|group| group.material));
    }
    let voxel_lod = matches!(lod_mode, "voxel" | "surface" | "hybrid");
    if stream || voxel_lod {
        let stable: Vec<usize> = serde_json::from_reader(
            File::open(root.join("terrain-materials.json"))
                .context("run catalog.py to index the export for streaming")?,
        )?;
        material_ids.extend(stable);
    }
    stats.source_attribute_bytes = stats.source_vertices * 29;
    stats.materials = material_ids.len();

    let records: Vec<TextureRecord> =
        serde_json::from_slice(&gunzip(&root.join("textures.json.gz"))?)?;
    let mut material_map = vec![None; records.len()];
    let material_ids: Vec<_> = material_ids.into_iter().collect();
    for (layer, &id) in material_ids.iter().enumerate() {
        let field = material_map
            .get_mut(id)
            .context("material ID outside texture table")?;
        let texture = &records[id];
        let layer = u16::try_from(layer)?;
        let nearest_only = texture.color[3] != 1.0 && !texture.half_transparent;
        *field = Some((
            layer | if nearest_only { 0x8000 } else { 0 },
            texture.half_transparent,
        ));
    }

    let textures = material_ids
        .par_iter()
        .map(|&id| decode_texture(&records[id]))
        .collect::<Result<Vec<_>>>()?;
    let low = low_paths
        .par_iter()
        .map(|(coord, path)| {
            let texture = image::open(path)?.into_rgba8();
            ensure!(
                texture.dimensions() == (501, 1002),
                "unexpected low-detail texture dimensions"
            );
            Ok(Low {
                origin: [
                    coord[0] * settings.lowres.tile_size[0],
                    coord[1] * settings.lowres.tile_size[1],
                ],
                texture,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    stats.decode_ms = begin.elapsed().as_secs_f64() * 1000.0;
    let pack_start = std::time::Instant::now();

    let packed = blobs
        .into_par_iter()
        .map(|(coord, blob)| {
            let source = Prbm::decode(&blob)?;
            let candidate = analyze.then(|| source.flat_cube_triangles(&material_map).0);
            let mesh = source.pack(&material_map)?;
            let strips = analyze.then(|| mesh.exact_merge_survey());
            let origin = std::array::from_fn(|i| {
                coord[i] * settings.hires.tile_size[i] + settings.hires.translate[i]
            });
            Ok((
                Detail {
                    coord,
                    origin,
                    mesh,
                },
                candidate,
                strips,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let mut detail = Vec::with_capacity(packed.len());
    for (tile, eligible, strips) in packed {
        stats.packed_vertices += tile.mesh.vertices.len();
        stats.triangle_count += tile.mesh.indices.len() / 3;
        if let Some(n) = eligible {
            *stats.flat_cube_triangles.get_or_insert(0) += n;
        }
        if let Some((quads, seams)) = strips {
            *stats.merge_eligible_quads.get_or_insert(0) += quads;
            *stats.merge_strip_seams.get_or_insert(0) += seams;
        }
        detail.push(tile);
    }
    stats.pack_ms = pack_start.elapsed().as_secs_f64() * 1000.0;

    let first_x = detail.iter().map(|tile| tile.coord[0]).min().unwrap();
    let first_z = detail.iter().map(|tile| tile.coord[1]).min().unwrap();
    let mut mask = [[0u32; 4]; 8];
    for tile in &detail {
        if tile.mesh.indices.is_empty() {
            continue;
        }
        let row = (tile.coord[1] - first_z) as usize;
        let col = tile.coord[0] - first_x;
        ensure!(
            row < 32 && col < 32,
            "detail occupancy exceeds renderer window"
        );
        mask[row / 4][row % 4] |= 1 << col;
    }
    let [sx, sz] = settings.hires.tile_size;
    let [tx, tz] = settings.hires.translate;
    let lod = if voxel_lod {
        let span_file = if lod_mode == "hybrid" {
            if std::env::var("STRATA_LOD_VERTICAL").as_deref() == Ok("2") {
                "terrain-spans-fine-y2.json.gz"
            } else {
                "terrain-spans-fine.json.gz"
            }
        } else {
            "terrain-spans.json.gz"
        };
        let mut lod = serde_json::from_slice::<crate::lod::Spans>(&gunzip(&root.join(span_file))?)?
            .mesh(&material_map)?;
        if lod_mode != "voxel" {
            let surfaces =
                crate::lod::Surface::decode(gunzip(&root.join("terrain-surfaces.bin.gz"))?)?;
            ensure!(
                surfaces.size[0] as f32 == lod.bounds[2] * lod.step
                    && surfaces.size[1] as f32 == lod.bounds[3] * lod.step,
                "material and span coverage disagree"
            );
            ensure!(lod.palette.len() == 30, "unexpected saved surface palette");
            lod.surfaces = Some(surfaces);
        }
        Some(lod)
    } else {
        None
    };
    Ok(Assets {
        lod,
        stream: stream.then(|| TileSource {
            root: root.to_path_buf(),
            grid: settings.hires,
            materials: material_map,
        }),
        detail,
        textures,
        low,
        low_size: settings.lowres.tile_size,
        mask,
        stats,
        detail_grid_origin: [
            (first_x * sx + tx) as f32,
            (first_z * sz + tz) as f32,
            sx as f32,
            sz as f32,
        ],
    })
}

/// Exercise the CPU side of a camera-driven tile cache independently of GPU arenas.
pub fn prefetch_probe(root: &Path) -> Result<serde_json::Value> {
    use std::collections::{HashMap, VecDeque};
    const BUDGET: usize = 64 * 1024 * 1024;
    let settings: Settings = serde_json::from_reader(File::open(root.join("settings.json"))?)?;
    let mut cache = HashMap::<[i32; 2], Vec<u8>>::new();
    let mut lru = VecDeque::new();
    let mut bytes = 0;
    let mut steps = Vec::new();
    for dx in [0., 32., 64., 96., 64., 32., 0.] {
        let start = std::time::Instant::now();
        let focus = [FOCUS[0] + dx, FOCUS[1]];
        let mut requested = tile_window(root, &settings.hires, 96, focus, 0, ".prbm.gz");
        requested.sort_by_key(|(coord, _)| {
            let center = [
                focus[0] as i32 / 32,
                (focus[1].floor() as i32).div_euclid(32),
            ];
            (coord[0] - center[0]).pow(2) + (coord[1] - center[1]).pow(2)
        });
        let wanted = requested.len();
        let mut hits = 0;
        requested.retain(|(key, _)| {
            if cache.contains_key(key) {
                hits += 1;
                lru.retain(|v| v != key);
                lru.push_back(*key);
                false
            } else {
                true
            }
        });
        let mut evictions = 0;
        let misses = requested.len();
        // Bounded decode batches avoid a transient allocation for the whole requested window.
        for batch in requested.chunks(8) {
            let decoded: Vec<_> = batch
                .par_iter()
                .map(|(key, path)| -> Result<_> {
                    let blob = gunzip(path)?;
                    Prbm::decode(&blob)?;
                    Ok((*key, blob))
                })
                .collect::<Result<_>>()?;
            // Insert nearest tiles last to keep them newest when revisiting the cache.
            for (key, blob) in decoded.into_iter().rev() {
                while bytes + blob.len() > BUDGET {
                    let old = lru
                        .pop_front()
                        .context("decoded tile exceeds cache budget")?;
                    bytes -= cache.remove(&old).unwrap().len();
                    evictions += 1;
                }
                bytes += blob.len();
                cache.insert(key, blob);
                lru.push_back(key);
            }
        }
        steps.push(serde_json::json!({"center": focus, "requested": wanted, "hits": hits, "misses": misses,
            "evictions": evictions, "resident_bytes": bytes, "wall_ms": start.elapsed().as_secs_f64()*1000.}));
    }
    Ok(serde_json::json!({"budget_bytes": BUDGET, "steps": steps}))
}

pub struct TileSource {
    root: PathBuf,
    grid: Grid,
    materials: Vec<Option<(u16, bool)>>,
}

impl TileSource {
    pub fn fetch(&self, coord: [i32; 2]) -> Result<Option<Detail>> {
        let file = tile_path(&self.root, 0, coord, ".prbm.gz");
        if !file.is_file() {
            return Ok(None);
        }
        let raw = gunzip(&file)?;
        let mesh = Prbm::decode(&raw)?.pack(&self.materials)?;
        let origin =
            std::array::from_fn(|i| coord[i] * self.grid.tile_size[i] + self.grid.translate[i]);
        Ok((!mesh.indices.is_empty()).then_some(Detail {
            coord,
            origin,
            mesh,
        }))
    }
}
