//! The ring engine behind the shop's designer page: choices in as JSON, triangles and figures out.

use ringdesign_core::alpha::{AlphaLibrary, Procedural, BUILTIN_SIZE};
use ringdesign_core::mesh::{BuildParams, Mesh, Vec3};
use ringdesign_core::{gem::GemCut, metal, render, stones};
use ringdesign_order::{
    compose_preview, crests, Base, Config, StoneColor, ENGRAVING_MAX, MONOGRAM_MAX, PATTERNS, SIZE_RANGE, SOLITAIRE_CUTS,
};
use serde::Serialize;
use std::collections::HashMap;
use ringdesign_core::refine::RefineParams;
use wasm_bindgen::prelude::*;

/// Floats per metal vertex: position, normal, recess depth 0 to 1.
pub const METAL_STRIDE: usize = 7;
/// Floats per stone vertex: position, facet normal, stone index.
pub const STONE_STRIDE: usize = 7;

/// How finely a ring is built: thumbnail, while a control moves, and at rest.
const DETAIL: [(usize, usize); 3] = [(160, 72), (288, 112), (720, 240)];
/// The finished look of a ring with lettering or a pattern.
const ORNATE: (usize, usize) = (1000, 336);
/// The last pass on a face with lettering or a crest.
const LETTERS: RefineParams = RefineParams { tolerance_mm: 0.006, normal_tolerance_deg: 14.0, base_cell_mm: 0.8, max_level: 5 };

#[derive(Serialize)]
pub struct Info {
    /// The choices as built, after anything the band cannot carry is dropped.
    pub config: Config,
    /// The rows on the casting sheet, in the same order.
    pub ordered: Vec<(&'static str, String)>,
    /// True for the −Z face, false for +Z, absent when the ring has no edge inscription.
    pub engraving_low: Option<bool>,
    /// The side motif ends before the grooves on this split band.
    pub pattern_below_split: bool,
    /// The bench found lines or gaps below the casting detail floor.
    pub fine_pattern: bool,
    pub fine_crest: bool,
    pub fine_lettering: bool,
    pub fine_artwork: bool,
    /// Diameter of the usable circle after allowing for the fillet and finishing.
    pub artwork_diameter_mm: Option<f64>,
    pub face_span_mm: f64,
    pub artwork_proof: Option<String>,
    /// The span of the actual engraving artwork at this face and scale.
    pub crest_mm: Option<f64>,
    /// Measured metal between adjacent row seats after rounding to whole stones.
    pub bridge_mm: Option<f64>,
    pub label: &'static str,
    pub silver_g: f64,
    pub bronze_g: f64,
    pub inside_mm: f64,
    pub stones: usize,
    pub carats: f64,
    /// Widest single stone and widest row stone this band takes.
    pub stone_max_mm: f64,
    pub row_max_mm: f64,
    /// Bore radius and the band's half width, for the light bouncing inside the ring.
    pub bore_mm: f64,
    pub half_width_mm: f64,
    /// Centre and radius of a ball around everything.
    pub ball: [f32; 4],
}

/// One built ring, ready for the graphics card.
#[wasm_bindgen]
pub struct RingModel {
    metal: Vec<f32>,
    faces: Vec<u32>,
    stones: Vec<f32>,
    planes: Vec<f32>,
    planes_per_stone: usize,
    stone_centres: Vec<f32>,
    info: Info,
}

#[wasm_bindgen]
impl RingModel {
    pub fn metal(&self) -> Vec<f32> {
        self.metal.clone()
    }
    pub fn faces(&self) -> Vec<u32> {
        self.faces.clone()
    }
    pub fn stones(&self) -> Vec<f32> {
        self.stones.clone()
    }
    /// Facet planes, `planes_per_stone` rows of normal and offset for each stone.
    pub fn planes(&self) -> Vec<f32> {
        self.planes.clone()
    }
    pub fn planes_per_stone(&self) -> usize {
        self.planes_per_stone
    }
    pub fn stone_centres(&self) -> Vec<f32> {
        self.stone_centres.clone()
    }
    pub fn info(&self) -> String {
        serde_json::to_string(&self.info).unwrap_or_default()
    }
}

/// The engine with its pattern library loaded once.
#[wasm_bindgen]
pub struct Studio {
    lib: AlphaLibrary,
}

impl Default for Studio {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl Studio {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        let mut lib = AlphaLibrary::default();
        for p in Procedural::ALL.iter().filter(|p| PATTERNS.iter().any(|(name, _)| *name == p.label())) {
            lib.insert(p.generate(BUILTIN_SIZE));
        }
        Self { lib }
    }

    /// Everything the page offers, as JSON.
    pub fn catalog(&self) -> String {
        serde_json::to_string(&catalog()).unwrap_or_default()
    }

    /// Builds the ring `config` describes; `detail` 0 is a thumbnail, 1 a preview, 2 the finished look.
    pub fn build(&mut self, config: &str, detail: usize) -> Result<RingModel, JsError> {
        let cfg: Config = serde_json::from_str(config).map_err(|e| JsError::new(&e.to_string()))?;
        self.model(cfg, detail).map_err(|e| JsError::new(&e.to_string()))
    }
}

#[derive(Serialize)]
struct BaseCard {
    id: Base,
    label: &'static str,
    blurb: &'static str,
    width: (f64, f64, f64),
    strength: Option<[f64; 3]>,
    signet: bool,
    sides: bool,
    stones: bool,
    row: bool,
    beads: bool,
}

#[derive(Serialize)]
struct Named<T> {
    id: T,
    label: &'static str,
}

#[derive(Serialize)]
struct Catalog {
    bases: Vec<BaseCard>,
    cuts: Vec<Named<GemCut>>,
    colors: Vec<(StoneColor, &'static str, [f32; 3])>,
    patterns: Vec<&'static str>,
    crests: &'static [crests::Crest],
    crest_scale: [u8; 3],
    crest_revision: u8,
    size: (f64, f64),
    /// US quarter size, inside diameter and circumference in millimeters.
    measurements: Vec<(f64, f64, f64)>,
    engraving_max: usize,
    monogram_max: usize,
    default: Config,
}

fn catalog() -> Catalog {
    Catalog {
        bases: Base::ALL
            .iter()
            .map(|&b| BaseCard {
                id: b,
                label: b.label(),
                blurb: b.blurb(),
                width: b.width_mm(),
                strength: b.strength().map(|(_, presets)| presets),
                signet: b.signet().is_some(),
                sides: b.has_sides(),
                stones: b.takes_stones(),
                row: b.takes_row(),
                beads: b.crest_is_stationary(),
            })
            .collect(),
        cuts: SOLITAIRE_CUTS.iter().map(|&c| Named { id: c, label: c.label() }).collect(),
        colors: StoneColor::ALL.iter().map(|&c| (c, c.label(), c.tint())).collect(),
        patterns: PATTERNS.iter().map(|p| p.0).collect(),
        crests: crests::ALL,
        crest_scale: crests::SCALE,
        crest_revision: crests::REVISION,
        size: SIZE_RANGE,
        measurements: ((SIZE_RANGE.0 * 4.0) as u32..=(SIZE_RANGE.1 * 4.0) as u32)
            .map(|quarter| {
                let s = ringdesign_core::RingSize::new(f64::from(quarter) / 4.0);
                (s.0, s.inner_diameter_mm(), s.inner_circumference_mm())
            })
            .collect(),
        engraving_max: ENGRAVING_MAX,
        monogram_max: MONOGRAM_MAX,
        default: Config::default(),
    }
}

impl Studio {
    pub fn model(&mut self, cfg: Config, detail: usize) -> anyhow::Result<RingModel> {
        cfg.validate_artwork()?;
        let cfg = cfg.sanitized();
        let ornate = cfg.pattern.is_some() || cfg.has_face_artwork() || !cfg.engraving.is_empty();
        let (theta_steps, profile_steps) = if ornate && detail >= 2 {
            ORNATE
        } else if detail == 1 && cfg.artwork.is_some() {
            // A top-view close-up during drag needs more samples than a bare band.
            (512, 192)
        } else {
            DETAIL[detail.min(DETAIL.len() - 1)]
        };
        let mut d = compose_preview(&cfg, &mut self.lib);
        d.bake_all(&mut self.lib);
        let ring = render::finished(&d, &self.lib, BuildParams { theta_steps, profile_steps, refine: (detail > 2 && cfg.has_face_artwork()).then_some(LETTERS), ..Default::default() })?;
        let report = stones::report(&d, 0.0);
        let count = report.as_ref().map_or(0, |r| r.stone_count as usize);

        let recess = recesses(&ring.metal);
        let (metal, faces) = metal_buffers(&ring.metal, &recess);
        let gems = GemBuffers::of(&ring.stones, count);

        let weights = metal::metal_table(ring.metal.volume_mm3());
        let grams = |name: &str| weights.iter().find(|w| w.metal == name).map_or(0.0, |w| w.grams);
        // Match the quote desk's wax report, including on plain patterned bands.
        // Leave thumbnails and slider previews free of texture measurements.
        let mut fine_pattern = false;
        let mut fine_crest = false;
        let mut fine_lettering = false;
        let mut fine_artwork = false;
        if detail >= 2 && ornate {
            ringdesign_core::castability::CastProcess::LostWax.apply(&mut d.draft);
            for finding in ringdesign_core::dfm::findings_in(&d, &self.lib) {
                match d.layers.layers.get(finding.layer).map(|e| &e.layer) {
                    Some(ringdesign_core::field::Layer::Tiling(_)) => fine_pattern = true,
                    Some(ringdesign_core::field::Layer::Decals(layer)) if layer.on_face && cfg.artwork.is_some() => fine_artwork = true,
                    Some(ringdesign_core::field::Layer::Decals(layer)) if layer.on_face && cfg.crest.is_some() => fine_crest = true,
                    Some(ringdesign_core::field::Layer::Decals(_)) => fine_lettering = true,
                    _ => {}
                }
            }
        }
        let info = Info {
            fine_pattern,
            fine_crest,
            fine_lettering,
            fine_artwork,
            artwork_diameter_mm: cfg.artwork_diameter_mm(),
            face_span_mm: d.shank.head.length_mm.max(d.profile.width_mm),
            artwork_proof: if detail >= 2 { cfg.artwork_proof() } else { None },
            crest_mm: d.layers.layers.iter().find_map(|entry| match &entry.layer {
                ringdesign_core::field::Layer::Decals(layer) if layer.on_face && cfg.crest.is_some() => {
                    layer.decals.first().map(|decal| decal.size_mm)
                }
                _ => None,
            }),
            bridge_mm: report.as_ref().and_then(|r| r.seats.iter().find_map(|s| s.bridge_mm)),
            ordered: cfg.ordered(),
            pattern_below_split: cfg.pattern_below_split(),
            engraving_low: d.layers.layers.iter().find_map(|entry| match &entry.layer {
                ringdesign_core::field::Layer::Decals(layer) if layer.alpha == "Engraving" => {
                    layer.decals.first().map(|decal| !decal.flip)
                }
                _ => None,
            }),
            label: cfg.base.label(),
            silver_g: grams("Silver 925"),
            bronze_g: grams("Bronze"),
            inside_mm: d.size.inner_diameter_mm(),
            stones: count,
            carats: report.as_ref().map_or(0.0, |r| r.total_carats),
            stone_max_mm: cfg.stone_max_mm(),
            row_max_mm: cfg.row_max_mm(),
            bore_mm: d.inner_radius_mm(),
            half_width_mm: d.profile.width_mm * 0.5,
            ball: ball(&metal, &gems.vertices),
            config: cfg,
        };
        Ok(RingModel {
            metal,
            faces,
            stones: gems.vertices,
            planes: gems.planes,
            planes_per_stone: gems.per_stone,
            stone_centres: gems.centres,
            info,
        })
    }
}

/// How deep each vertex sits below its surroundings, 0 flush to 1 at 0.16 mm.
fn recesses(m: &Mesh) -> Vec<f32> {
    let n = m.vertices.len();
    let mut start = vec![0u32; n + 1];
    for f in &m.faces {
        for &i in f {
            start[i as usize + 1] += 2;
        }
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut near = vec![0u32; start[n] as usize];
    let mut span = 0.0f64;
    for f in &m.faces {
        for k in 0..3 {
            let (a, b, c) = (f[k] as usize, f[(k + 1) % 3], f[(k + 2) % 3]);
            near[fill[a] as usize] = b;
            near[fill[a] as usize + 1] = c;
            fill[a] += 2;
            let (p, q) = (m.vertices[a], m.vertices[b as usize]);
            span += ((p.0 - q.0).powi(2) + (p.1 - q.1).powi(2) + (p.2 - q.2).powi(2)).sqrt() as f64;
        }
    }
    let edge = (span / (3 * m.faces.len()).max(1) as f64).max(0.02);
    // Passes that spread the average over about 0.4 mm.
    let passes = ((0.4 / edge).powi(2)).round().clamp(2.0, 24.0) as usize;
    let mut now: Vec<[f32; 3]> = m.vertices.iter().map(|v| [v.0, v.1, v.2]).collect();
    let mut next = now.clone();
    for _ in 0..passes {
        for i in 0..n {
            let ring = &near[start[i] as usize..start[i + 1] as usize];
            if ring.is_empty() {
                continue;
            }
            let mut sum = [0.0f32; 3];
            for &j in ring {
                let p = now[j as usize];
                sum = [sum[0] + p[0], sum[1] + p[1], sum[2] + p[2]];
            }
            let k = 1.0 / ring.len() as f32;
            next[i] = [sum[0] * k, sum[1] * k, sum[2] * k];
        }
        std::mem::swap(&mut now, &mut next);
    }
    (0..n)
        .map(|i| {
            let (p, q, v) = (m.vertices[i], now[i], m.normals.get(i).copied().unwrap_or(Vec3(0.0, 0.0, 1.0)));
            let up = (q[0] - p.0) * v.0 + (q[1] - p.1) * v.1 + (q[2] - p.2) * v.2;
            (up / 0.16).clamp(0.0, 1.0)
        })
        .collect()
}

/// Interleaved vertices and indices; a vertex on a hard edge is split per normal.
fn metal_buffers(m: &Mesh, recess: &[f32]) -> (Vec<f32>, Vec<u32>) {
    let mut out = Vec::with_capacity(m.vertices.len() * METAL_STRIDE);
    let push = |out: &mut Vec<f32>, i: usize, n: Vec3| -> u32 {
        let p = m.vertices[i];
        let at = (out.len() / METAL_STRIDE) as u32;
        out.extend_from_slice(&[p.0, p.1, p.2, n.0, n.1, n.2, recess[i]]);
        at
    };
    for i in 0..m.vertices.len() {
        let n = m.normals.get(i).copied().filter(Vec3::is_finite).unwrap_or(Vec3(0.0, 0.0, 1.0));
        push(&mut out, i, n);
    }
    let mut split: HashMap<(u32, [i16; 3]), u32> = HashMap::new();
    let mut faces = Vec::with_capacity(m.faces.len() * 3);
    let mut hard = m.corner_normals.iter().peekable();
    for (f, face) in m.faces.iter().enumerate() {
        while hard.peek().is_some_and(|c| (c.0 as usize) < f) {
            hard.next();
        }
        match hard.peek() {
            Some((at, normals)) if *at as usize == f => {
                for k in 0..3 {
                    let n = normals[k];
                    let key = [n.0, n.1, n.2].map(|c| (c * 2000.0).round() as i16);
                    let v = *split.entry((face[k], key)).or_insert_with(|| push(&mut out, face[k] as usize, n));
                    faces.push(v);
                }
            }
            _ => faces.extend_from_slice(face),
        }
    }
    (out, faces)
}

#[derive(Default)]
struct GemBuffers {
    vertices: Vec<f32>,
    planes: Vec<f32>,
    per_stone: usize,
    centres: Vec<f32>,
}

impl GemBuffers {
    /// Every stone's triangles with its index, and the planes of its facets.
    fn of(stones: &[(Mesh, [f32; 3])], count: usize) -> Self {
        let mut out = Self::default();
        let faces: usize = stones.iter().map(|(m, _)| m.faces.len()).sum();
        if count == 0 || faces == 0 || faces % count != 0 {
            return out;
        }
        let each = faces / count;
        let tris: Vec<([Vec3; 3], Vec3)> = stones
            .iter()
            .flat_map(|(m, _)| m.faces.iter().map(|f| (f.map(|i| m.vertices[i as usize]), m.normals[f[0] as usize])))
            .collect();
        let mut tables: Vec<Vec<[f32; 4]>> = Vec::with_capacity(count);
        for (s, stone) in tris.chunks_exact(each).enumerate() {
            let mut planes: Vec<[f32; 4]> = Vec::new();
            let mut centre = [0.0f32; 3];
            for (p, n) in stone {
                for v in p {
                    out.vertices.extend_from_slice(&[v.0, v.1, v.2, n.0, n.1, n.2, s as f32]);
                    centre = [centre[0] + v.0, centre[1] + v.1, centre[2] + v.2];
                }
                let w = p.iter().map(|v| v.0 * n.0 + v.1 * n.1 + v.2 * n.2).fold(f32::MIN, f32::max);
                let known = planes.iter().any(|q| q[0] * n.0 + q[1] * n.1 + q[2] * n.2 > 0.9998 && (q[3] - w).abs() < 6e-3);
                if !known {
                    planes.push([n.0, n.1, n.2, w]);
                }
            }
            let k = 1.0 / (3 * each) as f32;
            let centre = centre.map(|c| c * k);
            out.centres.extend_from_slice(&centre);
            let mut planes = thin_girdle(planes, centre);
            for q in &mut planes {
                q[3] = stone.iter().flat_map(|(p, _)| p).map(|v| q[0] * v.0 + q[1] * v.1 + q[2] * v.2).fold(f32::MIN, f32::max);
            }
            tables.push(planes);
        }
        out.per_stone = tables.iter().map(Vec::len).max().unwrap_or(0);
        for t in &tables {
            for k in 0..out.per_stone {
                out.planes.extend_from_slice(t.get(k).unwrap_or(&[0.0; 4]));
            }
        }
        out
    }
}

/// Keeps every third plane of a finely faceted girdle; the page walks each plane per pixel.
fn thin_girdle(planes: Vec<[f32; 4]>, centre: [f32; 3]) -> Vec<[f32; 4]> {
    let r = centre[0].hypot(centre[1]).max(1e-6);
    let (ux, uy) = (centre[0] / r, centre[1] / r);
    let level = |p: &[f32; 4]| (p[0] * ux + p[1] * uy).abs() < 0.03;
    if planes.iter().filter(|p| level(p)).count() <= 36 {
        return planes;
    }
    let mut seen = 0;
    planes
        .into_iter()
        .filter(|p| {
            seen += level(p) as usize;
            !level(p) || seen % 3 == 1
        })
        .collect()
}

/// Centre and radius of a ball around both vertex lists.
fn ball(metal: &[f32], stones: &[f32]) -> [f32; 4] {
    let points = || metal.chunks_exact(METAL_STRIDE).chain(stones.chunks_exact(STONE_STRIDE));
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in points() {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let c: [f32; 3] = std::array::from_fn(|k| 0.5 * (lo[k] + hi[k]));
    let r = points().map(|p| (0..3).map(|k| (p[k] - c[k]).powi(2)).sum::<f32>()).fold(0.0, f32::max).sqrt();
    [c[0], c[1], c[2], r]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ringdesign_order::Stone;

    fn stone(base: Base, stone: Stone) -> Config {
        Config { base, stone, ..Config::default() }
    }

    #[test]
    fn every_cut_reaches_the_page_as_a_closed_convex_stone() {
        let mut studio = Studio::new();
        for &cut in SOLITAIRE_CUTS {
            let m = studio.model(stone(Base::Court, Stone::Solitaire { cut, mm: 5.0 }), 0).unwrap();
            assert_eq!(m.info.stones, 1, "{cut:?}");
            println!("{cut:?}: {} planes", m.planes_per_stone);
            assert!(m.planes_per_stone >= 8 && m.planes_per_stone <= 128, "{cut:?}: {} planes", m.planes_per_stone);
            for v in m.stones.chunks_exact(STONE_STRIDE) {
                for p in m.planes.chunks_exact(4).filter(|p| p[0] != 0.0 || p[1] != 0.0 || p[2] != 0.0) {
                    let out = v[0] * p[0] + v[1] * p[1] + v[2] * p[2] - p[3];
                    assert!(out < 0.02, "{cut:?} stands {out} mm outside its own facet");
                }
            }
        }
    }

    #[test]
    fn the_page_carries_every_pattern_it_offers() {
        let studio = Studio::new();
        for (name, _) in PATTERNS {
            assert!(studio.lib.get(name).is_some(), "{name}");
        }
    }

    #[test]
    fn a_row_hands_over_every_stone_on_its_own() {
        let m = Studio::new().model(stone(Base::Court, Stone::Eternity { mm: 2.0 }), 0).unwrap();
        assert!(m.info.stones > 8);
        assert_eq!(m.planes.len(), m.info.stones * m.planes_per_stone * 4);
        assert_eq!(m.stone_centres.len(), m.info.stones * 3);
        for c in m.stone_centres.chunks_exact(3) {
            let r = c[0].hypot(c[1]) as f64;
            assert!(r > m.info.bore_mm && r < m.info.bore_mm + 4.0, "a stone's centre stands at {r} mm");
        }
    }

    #[test]
    fn letters_and_beads_read_as_recesses_and_a_bare_face_does_not() {
        let mut studio = Studio::new();
        let deep = |m: &RingModel| m.metal.chunks_exact(METAL_STRIDE).filter(|v| v[6] > 0.5).count();
        let bare = Config { base: Base::SignetRound, ..Config::default() };
        let cut = Config { monogram: "KA".into(), ..bare.clone() };
        let (bare, cut) = (studio.model(bare, 2).unwrap(), studio.model(cut, 2).unwrap());
        assert!(deep(&cut) > deep(&bare) + 200, "{} against {}", deep(&cut), deep(&bare));
        assert!(cut.info.silver_g < bare.info.silver_g);
    }

    #[test]
    fn every_index_points_at_a_vertex_and_figures_are_sane() {
        let mut studio = Studio::new();
        for &base in Base::ALL {
            let m = studio.model(stone(base, Stone::Solitaire { cut: GemCut::Oval, mm: 6.0 }), 1).unwrap();
            let n = (m.metal.len() / METAL_STRIDE) as u32;
            assert!(m.faces.iter().all(|&i| i < n), "{base:?}");
            assert!(m.metal.iter().chain(&m.stones).chain(&m.planes).all(|v| v.is_finite()), "{base:?}");
            assert!(m.info.silver_g > 1.0 && m.info.silver_g < 40.0, "{base:?}: {} g", m.info.silver_g);
            assert!(m.info.silver_g > m.info.bronze_g);
        }
    }
}
