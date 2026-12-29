//! ringdesign-core — procedural, sand-castable ring generation.
//!
//! # Model
//!
//! A ring is a closed cross-section profile swept 360° about the finger axis
//! (Z), with every decorative element expressed as a scalar height field
//! `h(u, v)` displacing that surface along its outward normal.
//!
//! - `u` — arc distance around the ring at the crest radius (mm), wraps at the
//!   circumference.
//! - `v` — arc distance across the cross-section (mm), measured along the
//!   non-bore boundary: up one side face, over the outer surface, down the
//!   other side face.
//!
//! Tiled alphas, borders, milgrain, and raised gem-seat pads are all layers in
//! that field, so tiling, the unrolled layout editor, draft analysis, and
//! cross-sections all reduce to evaluating the same function.
//!
//! # Castability
//!
//! The mold parts along a plane perpendicular to Z and pulls in ±Z. The base
//! profile drops monotonically from a single crest, so the base surface is
//! undercut-free by construction; only the height field can introduce
//! undercuts, and [`castability::analyze`] reports where.

pub mod adaptive;
pub mod imported_base;
pub mod alpha;
pub mod castability;
pub mod contour;
pub mod csg;
pub mod curve;
pub mod dfm;
pub mod drawn;
pub mod engine;
pub mod field;
pub mod gem;
pub mod gems;
pub mod girdle;
pub mod history;
pub mod gltf;
pub mod library;
pub mod manufacturing;
pub mod sketch;
pub mod cad;
pub mod resize;
pub mod mesh;
pub mod metal;
pub mod paint;
pub mod pave;
pub mod profile;
pub mod refine;
pub mod render;
pub mod reptile;
pub mod setstone;
pub mod sculpt;
pub mod setting;
pub mod skin;
pub mod parts;
pub mod pins;
pub mod sizing;
pub mod spec;
pub mod stl;
pub mod stonemap;
pub mod stones;
pub mod svg;
pub mod templates;
pub mod construction;
pub mod text;
pub mod threemf;
pub mod tiling;
pub mod interaction;
pub mod outline;

pub use alpha::{Alpha, AlphaLibrary};
pub use castability::{CastReport, DraftSettings, FaceClass, Section};
pub use drawn::{DrawnAlpha, Stroke};
pub use engine::{DesignEngine, SharedEngine};
pub use field::{Blend, CustomOutline, FieldContext, Layer, LayerEntry, LayerStack, SideFaces, Uv, Window};
pub use mesh::{BuildParams, BuildResult, Mesh, Report, Vec3, build};
pub use profile::{BandProfile, ProfileLoop, ProfileSample, ProfileStyle, ShankKind, ShankStyle};
pub use sizing::{RingSize, SizeFamily};

use serde::{Deserialize, Serialize};

/// A complete ring design: base geometry plus the decorative layer stack.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RingDesign {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_base: Option<imported_base::ImportedBase>,
    pub size: RingSize,
    pub profile: BandProfile,
    pub shank: ShankStyle,
    pub layers: LayerStack,
    pub build: BuildParams,
    pub draft: DraftSettings,
    /// Optional workshop setup; absent in designs created before the casting workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturing: Option<manufacturing::Setup>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cad: Option<cad::Document>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub casting_trials: Vec<manufacturing::trials::Trial>,
    /// Alphas drawn by hand, carried as strokes so the design stays self-contained. Rasterized
    /// into the library on load; layers reference them by name like any other alpha.
    #[serde(default)]
    pub drawn: Vec<DrawnAlpha>,
    /// Imported alphas the layer stack references, carried as PNG data so the
    /// design survives moving to a machine without them.
    #[serde(default)]
    pub embedded: Vec<EmbeddedAlpha>,
    /// Inscriptions carried as text and rasterized into the library on load,
    /// the same way drawn alphas travel as strokes.
    #[serde(default)]
    pub texts: Vec<text::TextAlpha>,
    /// Imported vector art carried as SVG text, rasterized on load.
    #[serde(default)]
    pub svgs: Vec<svg::SvgAlpha>,
    /// Parameterized builtin generators, rasterized on load.
    #[serde(default)]
    pub recipes: Vec<alpha::ProcRecipe>,
    /// The graph this design was evaluated from, carried as provenance the
    /// way a generated group carries its recipe: live until baked, opaque
    /// here (`ringdesign-graph` reads it), absent on a hand-made design.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<serde_json::Value>,
    /// Outlines extruded off the built surface and joined to it, or cut from it, by boolean: relief
    /// with true walls and a crisp silhouette, which the height field cannot hold at any resolution.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stamps: Vec<setting::Stamp>,
    /// Named points on the ring the snaps and Measure read from; the file carries them and the geometry never reads them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<pins::Pin>,
    /// Relief averaged over each build cell, so walls running across the sweep grid stay straight.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub crisp_relief: bool,
}

/// One imported alpha embedded in the design file.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmbeddedAlpha {
    pub name: String,
    /// Base64 of a 16-bit grayscale PNG.
    pub png: String,
}

impl Default for RingDesign {
    fn default() -> Self {
        Self {
            name: "Untitled".into(),
            imported_base: None,
            size: RingSize(7.0),
            profile: BandProfile::default(),
            shank: ShankStyle::default(),
            layers: LayerStack::default(),
            build: BuildParams::default(),
            draft: DraftSettings::default(),
            manufacturing: None,
            cad: None,
            casting_trials: Vec::new(),
            drawn: Vec::new(),
            embedded: Vec::new(),
            texts: Vec::new(),
            svgs: Vec::new(),
            recipes: Vec::new(),
            graph: None,
            stamps: Vec::new(),
            pins: Vec::new(),
            crisp_relief: false,
        }
    }
}

/// One source of artwork a design carries, rasterized into the library on load.
enum Artwork<'a> {
    Embedded(&'a EmbeddedAlpha),
    Drawn(&'a DrawnAlpha),
    Text(&'a text::TextAlpha),
    Svg(&'a svg::SvgAlpha),
    Recipe(&'a alpha::ProcRecipe),
}

impl Artwork<'_> {
    /// The library name its raster lands under.
    fn name(&self) -> &str {
        match self {
            Artwork::Embedded(e) => &e.name,
            Artwork::Drawn(d) => &d.name,
            Artwork::Text(t) => &t.name,
            Artwork::Svg(s) => &s.name,
            Artwork::Recipe(r) => &r.name,
        }
    }

    /// Its raster, shared with every earlier bake of the same content.
    fn bake(&self) -> Option<std::sync::Arc<Alpha>> {
        use base64::Engine as _;
        match self {
            Artwork::Embedded(e) => alpha::shared_bake(alpha::source_key("embedded", e), || {
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(&e.png)
                    .map_err(anyhow::Error::from)
                    .and_then(|bytes| Alpha::from_png16(&e.name, &bytes));
                decoded.map_err(|err| log::warn!("could not unpack embedded alpha {}: {err}", e.name)).ok()
            }),
            Artwork::Drawn(d) => alpha::shared_bake(alpha::source_key("drawn", d), || Some(d.rasterize())),
            Artwork::Text(t) => alpha::shared_bake(alpha::source_key("text", t), || Some(t.rasterize())),
            Artwork::Svg(s) => alpha::shared_bake(alpha::source_key("svg", s), || Some(s.rasterize())),
            Artwork::Recipe(r) => alpha::shared_bake(alpha::source_key("recipe-256", r), || Some(r.rasterize(256))),
        }
    }
}

/// `each` over `items` on every core when the `parallel` feature is on and there are two or more, in order either way.
fn map_items<T: Sync, U: Send>(items: &[T], each: impl Fn(&T) -> U + Sync + Send) -> Vec<U> {
    #[cfg(feature = "parallel")]
    if items.len() > 1 {
        use rayon::prelude::*;
        return items.par_iter().map(each).collect();
    }
    items.iter().map(each).collect()
}

/// Every enabled clamped group in `stack` with its name, innermost first.
pub(crate) fn clamped_groups(stack: &LayerStack) -> Vec<(&str, &field::LayerEntry)> {
    fn walk<'a>(stack: &'a LayerStack, depth: usize, out: &mut Vec<(&'a str, &'a field::LayerEntry)>) {
        if depth > field::MAX_GROUP_DEPTH {
            return;
        }
        for e in stack.layers.iter().filter(|e| e.enabled) {
            if let field::Layer::Group(g) = &e.layer {
                walk(&g.stack, depth + 1, out);
                if g.clamp.is_some() && !out.iter().any(|(n, _)| *n == e.name) {
                    out.push((e.name.as_str(), e));
                }
            }
        }
    }
    let mut out = Vec::new();
    walk(stack, 0, &mut out);
    out
}

/// Clamp bakes by content key; `made` stores one, unless a bake of the same content raced it there, which is returned instead. A handful are kept, the oldest going first.
fn clamp_cache(key: u64, made: Option<(std::sync::Arc<Alpha>, skin::ClampReport)>) -> Option<(std::sync::Arc<Alpha>, skin::ClampReport)> {
    const KEPT: usize = 16;
    static CACHE: std::sync::Mutex<Vec<(u64, std::sync::Arc<Alpha>, skin::ClampReport)>> = std::sync::Mutex::new(Vec::new());
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((ceiling, report)) = made {
        if let Some((_, raced, report)) = cache.iter().find(|(k, ..)| *k == key) {
            return Some((raced.clone(), *report));
        }
        if cache.len() >= KEPT {
            cache.remove(0);
        }
        cache.push((key, ceiling.clone(), report));
        return Some((ceiling, report));
    }
    cache.iter().find(|(k, ..)| *k == key).map(|(_, a, r)| (a.clone(), *r))
}

/// Share of the composite's height a texel must lose for the ceiling to hold it: under this it is rounding, not the rule.
const CLAMP_BITES: f32 = 1e-5;

/// One group's ceiling and report: its composite at every atlas sample, normalized to its tallest, clamped, and kept where it was cut.
fn paint_clamp(name: &str, layer: &field::Layer, clamp: field::SandClamp, atlas: &skin::Atlas, ctx: &field::FieldContext, lib: &AlphaLibrary) -> (std::sync::Arc<Alpha>, skin::ClampReport) {
    let composite: Vec<f64> = map_items(&atlas.samples, |s| {
        let h = layer.height(field::Uv { u: s.theta / 360.0 * ctx.circumference_mm, v: s.v }, ctx, lib);
        if h.is_finite() { h } else { 0.0 }
    });
    let top = composite.iter().copied().fold(0.0, f64::max);
    let unbounded = |w: usize, h: usize| Alpha::new(alpha::clamp_name(name), w, h, vec![f32::INFINITY; w * h]);
    if !(top > 1e-9) {
        return (std::sync::Arc::new(unbounded(1, 1)), skin::ClampReport::default());
    }
    let before: Vec<f32> = composite.iter().map(|h| (h / top).clamp(0.0, 1.0) as f32).collect();
    let mut painted = Alpha::new(alpha::clamp_name(name), atlas.width, atlas.height, before.clone());
    let slack = if clamp.slack.is_finite() && clamp.slack > 1e-6 { clamp.slack } else { 1.0 };
    if skin::draft_clamp(atlas, &mut painted, top / slack).is_err() {
        return (std::sync::Arc::new(unbounded(1, 1)), skin::ClampReport::default());
    }
    let mut report = skin::ClampReport::default();
    let mut ceiling = unbounded(atlas.width, atlas.height);
    for (i, (b, c)) in before.iter().zip(&painted.data).enumerate() {
        let cut = b - c;
        if cut > CLAMP_BITES {
            ceiling.data[i] = (*c as f64 * top) as f32;
        }
        if cut > skin::CLAMP_NOTICE {
            report.texels_cut += 1;
        }
        report.worst_mm = report.worst_mm.max(cut.max(0.0) as f64 * top);
    }
    (std::sync::Arc::new(ceiling), report)
}

impl RingDesign {
    /// The design's artwork in the order it lands: embedded images, then drawings, inscriptions, SVG art and recipes.
    fn artwork(&self, embedded: bool, derived: bool) -> Vec<Artwork<'_>> {
        let mut out = Vec::new();
        if embedded {
            out.extend(self.embedded.iter().map(Artwork::Embedded));
        }
        if derived {
            out.extend(self.drawn.iter().filter(|d| !d.is_empty()).map(Artwork::Drawn));
            out.extend(self.texts.iter().filter(|t| !t.is_empty()).map(Artwork::Text));
            out.extend(self.svgs.iter().filter(|s| !s.is_empty()).map(Artwork::Svg));
            out.extend(self.recipes.iter().map(Artwork::Recipe));
        }
        out
    }

    /// Every alpha a tiling or openwork reads with `edge_mm` set, once each, in stack order.
    fn sdf_sources(&self) -> Vec<&str> {
        fn walk<'a>(stack: &'a LayerStack, out: &mut Vec<&'a str>) {
            for e in &stack.layers {
                let read = match &e.layer {
                    field::Layer::Tiling(t) if t.edge_mm > 1e-9 => Some(t.alpha.as_str()),
                    field::Layer::Openwork(o) if o.tiling.edge_mm > 1e-9 => Some(o.tiling.alpha.as_str()),
                    field::Layer::Group(g) => {
                        walk(&g.stack, out);
                        None
                    }
                    _ => None,
                };
                if let Some(name) = read.filter(|n| !out.contains(n)) {
                    out.push(name);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.layers, &mut out);
        out
    }

    /// Rasterizes `sources` on every core, then with `fields` derives the stack's distance fields on this thread, inserting rasters then fields; the rasters, or `None` once `cancel` is set.
    fn bake_pipeline(
        &self,
        sources: &[Artwork<'_>],
        fields: bool,
        lib: &mut AlphaLibrary,
        progress: &(dyn Fn(usize, usize) + Sync),
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Option<Vec<std::sync::Arc<Alpha>>> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let read = if fields { self.sdf_sources() } else { Vec::new() };
        // A field reads the last source of its name, else the library's own alpha.
        let last_of = |name: &str| sources.iter().rposition(|a| a.name() == name);
        let chained: Vec<bool> = (0..sources.len()).map(|i| read.iter().any(|n| last_of(n) == Some(i))).collect();
        let held: Vec<std::sync::Arc<Alpha>> = read.iter().filter(|n| last_of(n).is_none()).filter_map(|n| lib.get_shared(n).cloned()).collect();
        let total = sources.len() + chained.iter().filter(|&&c| c).count() + held.len();
        progress(0, total);
        let counted = AtomicUsize::new(0);
        let tick = || progress(counted.fetch_add(1, Ordering::Relaxed) + 1, total);
        let stopped = || cancel.load(Ordering::Relaxed);
        let rasters = map_items(sources, |a| {
            if stopped() {
                return None;
            }
            let raster = a.bake();
            tick();
            raster
        });
        // Each distance field on this thread, its transform on every core.
        for (raster, _) in rasters.iter().zip(&chained).filter(|(_, c)| **c) {
            if stopped() {
                return None;
            }
            if let Some(r) = raster {
                alpha::shared_sdf(r);
            }
            tick();
        }
        for source in &held {
            if stopped() {
                return None;
            }
            alpha::shared_sdf(source);
            tick();
        }
        if stopped() {
            return None;
        }
        let rasters: Vec<std::sync::Arc<Alpha>> = rasters.into_iter().flatten().collect();
        for r in &rasters {
            lib.insert_shared(r.clone());
        }
        // Each field is the shared one of the alpha the library now holds, derived above.
        for name in read {
            if let Some(source) = lib.get_shared(name).cloned() {
                lib.insert_shared(alpha::shared_sdf(&source));
            }
        }
        // Region masks follow the band and gate layers a clamp reads, so they come first.
        if fields {
            self.bake_regions(lib);
        }
        // Clamps read the composite, fields and all, so they come last.
        if fields && self.has_clamps() {
            if stopped() {
                return None;
            }
            self.bake_clamps(lib);
            tick();
        }
        Some(rasters)
    }

    /// Whether any group carries a [`SandClamp`](field::SandClamp).
    pub fn has_clamps(&self) -> bool {
        !clamped_groups(&self.layers).is_empty()
    }

    /// Hold every clamped group to the sand's draft rule: its composite
    /// painted over the bare-surface atlas at the clamp's resolution, run
    /// through [`skin::draft_clamp`], and the ceiling stored under
    /// [`alpha::clamp_name`] with values only where the rule bit and
    /// unbounded everywhere else. Inner groups bake first, so an outer clamp
    /// reads them clamped. Derived, never saved, and shared by content: the
    /// key is the serialized group, profile, shank and base, with the
    /// content of every alpha the group reads. The report for each group, in
    /// stack order of completion; a group whose atlas cannot be painted
    /// stands unclamped and is not reported.
    pub fn bake_clamps(&self, lib: &mut AlphaLibrary) -> Vec<(String, skin::ClampReport)> {
        let groups = clamped_groups(&self.layers);
        if groups.is_empty() {
            return Vec::new();
        }
        let ctx = self.field_context();
        let mut atlases: Vec<((usize, usize), Option<skin::Atlas>)> = Vec::new();
        let mut out = Vec::new();
        for (name, entry) in groups {
            let field::Layer::Group(g) = &entry.layer else { continue };
            let Some(clamp) = g.clamp else { continue };
            let key = self.clamp_key(name, g, lib);
            let (ceiling, report) = match clamp_cache(key, None) {
                Some(hit) => hit,
                None => {
                    let size = clamp.size();
                    if !atlases.iter().any(|(s, _)| *s == size) {
                        atlases.push((size, skin::Atlas::of(self, size.0, size.1).map_err(|e| log::warn!("clamp \"{name}\": {e}")).ok()));
                    }
                    let Some(atlas) = atlases.iter().find(|(s, _)| *s == size).and_then(|(_, a)| a.as_ref()) else { continue };
                    let made = paint_clamp(name, &entry.layer, clamp, atlas, &ctx, lib);
                    clamp_cache(key, Some(made.clone())).unwrap_or(made)
                }
            };
            lib.insert_shared(ceiling);
            out.push((name.to_string(), report));
        }
        out
    }

    /// Whether a clamped group's ceiling is missing, or was baked for other content.
    pub fn clamps_stale(&self, lib: &AlphaLibrary) -> bool {
        clamped_groups(&self.layers).into_iter().any(|(name, entry)| {
            let field::Layer::Group(g) = &entry.layer else { return false };
            let held = lib.get_shared(&alpha::clamp_name(name));
            match (held, clamp_cache(self.clamp_key(name, g, lib), None)) {
                (Some(held), Some((baked, _))) => !std::sync::Arc::ptr_eq(held, &baked) && held.content_key() != baked.content_key(),
                _ => true,
            }
        })
    }

    /// What a clamp's ceiling depends on.
    fn clamp_key(&self, name: &str, g: &field::GroupLayer, lib: &AlphaLibrary) -> u64 {
        let alphas: Vec<(String, Option<u64>, Option<u64>)> = g
            .stack
            .referenced_alphas()
            .into_iter()
            .map(|a| (a.to_string(), lib.get(a).map(Alpha::content_key), lib.sdf_of(a).map(Alpha::content_key)))
            .collect();
        let inner: Vec<(&str, Option<u64>)> = clamped_groups(&g.stack)
            .into_iter()
            .map(|(n, _)| (n, lib.clamp_of(n).map(Alpha::content_key)))
            .collect();
        alpha::source_key("clamp", &(name, g, &self.profile, &self.shank, &self.imported_base, alphas, inner))
    }

    /// Units of work [`unpack_and_bake_observed`](Self::unpack_and_bake_observed) reports at most: artwork sources, distance fields and the clamping.
    pub fn bake_units(&self) -> usize {
        self.artwork(true, true).len() + self.sdf_sources().len() + usize::from(self.has_clamps())
    }

    /// [`unpack_embedded`](Self::unpack_embedded) then [`bake_all`](Self::bake_all) on every core, telling `progress` each unit done; the rasters inserted, or `None` once `cancel` is set.
    pub fn unpack_and_bake_observed(
        &self,
        lib: &mut AlphaLibrary,
        progress: &(dyn Fn(usize, usize) + Sync),
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Option<Vec<std::sync::Arc<Alpha>>> {
        self.bake_pipeline(&self.artwork(true, true), true, lib, progress, cancel)
    }

    /// Rasterize every drawn alpha into `lib`, replacing any entry of the same name.
    ///
    /// Call after loading a design and whenever a drawing changes: the strokes are the source of
    /// truth and the raster is derived, so nothing else needs to keep them in step.
    pub fn bake_drawn(&self, lib: &mut AlphaLibrary) {
        let sources: Vec<Artwork<'_>> = self.drawn.iter().filter(|d| !d.is_empty()).map(Artwork::Drawn).collect();
        self.bake_pipeline(&sources, false, lib, &|_, _| {}, &Default::default());
    }

    /// Rasterize every inscription into `lib`, replacing same-named entries.
    /// Call wherever [`bake_drawn`](Self::bake_drawn) is called.
    pub fn bake_texts(&self, lib: &mut AlphaLibrary) {
        let sources: Vec<Artwork<'_>> = self.texts.iter().filter(|t| !t.is_empty()).map(Artwork::Text).collect();
        self.bake_pipeline(&sources, false, lib, &|_, _| {}, &Default::default());
    }

    /// Rasterize every imported SVG into `lib`, replacing same-named entries.
    /// Call wherever [`bake_drawn`](Self::bake_drawn) is called.
    pub fn bake_svgs(&self, lib: &mut AlphaLibrary) {
        let sources: Vec<Artwork<'_>> = self.svgs.iter().filter(|s| !s.is_empty()).map(Artwork::Svg).collect();
        self.bake_pipeline(&sources, false, lib, &|_, _| {}, &Default::default());
    }

    /// Derive the signed-distance field of every alpha a tiling reads with
    /// `edge_mm` set. Derived data: regenerable from the source, never saved.
    /// Each is derived once per shared source alpha and reused after.
    pub fn bake_sdfs(&self, lib: &mut AlphaLibrary) {
        self.bake_pipeline(&[], true, lib, &|_, _| {}, &Default::default());
    }

    /// Every built-in region mask (`"##region:…"`) an entry reads, groups included, once each.
    pub fn region_masks(&self) -> Vec<&str> {
        fn walk<'a>(stack: &'a LayerStack, out: &mut Vec<&'a str>) {
            for e in &stack.layers {
                if let Some(name) = e.mask.as_deref().filter(|n| n.starts_with(skin::REGION_PREFIX) && !out.contains(n)) {
                    out.push(name);
                }
                if let field::Layer::Group(g) = &e.layer {
                    walk(&g.stack, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.layers, &mut out);
        out
    }

    /// Paint every built-in region mask the stack reads onto the design's
    /// atlas and insert it under its `"##region:…"` name. Derived like a
    /// distance field: never saved, and shared across bakes of the same band,
    /// so an editor may call it on every edit and pay only when the band moved.
    pub fn bake_regions(&self, lib: &mut AlphaLibrary) {
        let names = self.region_masks();
        if names.is_empty() {
            return;
        }
        let band = (&self.profile, &self.shank, self.imported_base.as_ref().map(|b| (b.source.fingerprint(), &b.chart)), self.inner_radius_mm().to_bits());
        let chart = std::cell::OnceCell::new();
        for name in names {
            let region = &name[skin::REGION_PREFIX.len()..];
            let made = alpha::shared_bake(alpha::source_key(name, &band), || {
                let (atlas, hide) = chart
                    .get_or_init(|| {
                        let (w, h) = skin::REGION_GRID;
                        skin::Atlas::of(self, w, h).map_err(|e| log::warn!("no region masks on this band: {e}")).ok().map(|a| {
                            let hide = skin::Hide::of(&a);
                            (a, hide)
                        })
                    })
                    .as_ref()?;
                skin::region(atlas, hide, region)
            });
            match made {
                Some(r) => lib.insert_shared(r),
                None => log::warn!("{name:?} is not a region this band has; the mask passes everything"),
            }
        }
    }

    /// Whether any layer reading a distance field is missing one.
    ///
    /// `TilingLayer::height` falls back to brightness-as-height when the
    /// `##sdf` entry is absent, silently — so turning "Crisp edge" on in the
    /// editor produced a layer that looked like the old one and nobody could
    /// say why. Cheap: a walk of the stack and a map lookup per edge-enabled
    /// layer, so an editor can ask on every edit and only pay for the bake
    /// when the answer is yes.
    pub fn sdfs_missing(&self, lib: &AlphaLibrary) -> bool {
        // A clamped group's ceiling is derived the same way and goes stale the same way.
        if self.has_clamps() && self.clamps_stale(lib) {
            return true;
        }
        fn walk(stack: &LayerStack, lib: &AlphaLibrary) -> bool {
            stack.layers.iter().any(|e| match &e.layer {
                field::Layer::Tiling(t) if t.edge_mm > 1e-9 => {
                    lib.get(&crate::alpha::sdf_name(&t.alpha)).is_none()
                }
                field::Layer::Openwork(o) if o.tiling.edge_mm > 1e-9 => {
                    lib.get(&crate::alpha::sdf_name(&o.tiling.alpha)).is_none()
                }
                field::Layer::Group(g) => walk(&g.stack, lib),
                _ => false,
            })
        }
        walk(&self.layers, lib)
    }

    /// Rasterize every parameterized generator recipe into `lib`.
    pub fn bake_recipes(&self, lib: &mut AlphaLibrary) {
        let sources: Vec<Artwork<'_>> = self.recipes.iter().map(Artwork::Recipe).collect();
        self.bake_pipeline(&sources, false, lib, &|_, _| {}, &Default::default());
    }

    /// Every derived bake in order — strokes, inscriptions, SVG art,
    /// generator recipes, then the distance fields that read the results.
    /// The one call every load site makes; adding a bake means adding it
    /// here, not at six sites. A source baked before is shared, not redrawn.
    pub fn bake_all(&self, lib: &mut AlphaLibrary) {
        self.bake_pipeline(&self.artwork(false, true), true, lib, &|_, _| {}, &Default::default());
    }

    /// Capture every referenced alpha that cannot be regenerated — not a
    /// builtin, not drawn — as embedded PNG data. Call on a save-time clone.
    pub fn embed_alphas(&mut self, lib: &AlphaLibrary) {
        let names: Vec<_> = self.layers.referenced_alphas().into_iter().map(str::to_owned).collect();
        self.embed_named_alphas(lib, names.iter().map(String::as_str));
    }

    /// Capture named artwork too, such as references in a reusable graph's inactive branches.
    pub fn embed_named_alphas<'a>(&mut self, lib: &AlphaLibrary, names: impl IntoIterator<Item = &'a str>) {
        use base64::Engine as _;
        self.embedded.clear();
        for name in names {
            // A region mask is derived from the band, like a distance field.
            if name.starts_with(skin::REGION_PREFIX) {
                continue;
            }
            // A builtin's name is regenerable only while the library holds that builtin or this design's recipe bakes it.
            let builtin = alpha::Procedural::ALL.iter().copied().find(|p| p.label() == name);
            let regenerable = builtin.is_some_and(|p| {
                self.recipes.iter().any(|r| r.name == name)
                    || lib.get(name).is_none_or(|a| a.content_key() == p.generate(alpha::BUILTIN_SIZE).content_key())
            }) || self.drawn.iter().any(|d| d.name == name)
                || self.texts.iter().any(|t| t.name == name);
            if regenerable {
                continue;
            }
            let Some(a) = lib.get(name) else { continue };
            match a.to_png16() {
                Ok(png) => self.embedded.push(EmbeddedAlpha {
                    name: name.to_string(),
                    png: base64::engine::general_purpose::STANDARD.encode(png),
                }),
                Err(e) => log::warn!("could not embed alpha {name}: {e}"),
            }
        }
    }

    /// Insert embedded alphas into `lib`. The local library wins on a name
    /// collision, so a machine that has the original keeps using it.
    pub fn unpack_embedded(&self, lib: &mut AlphaLibrary) {
        // A design's own embedded copy is authoritative *for that
        // design*, and the library accumulates for the whole session.
        // Skipping a name already present meant that opening a second
        // design carrying its own "band" or "sketch" silently rendered
        // the first one's art. `embed_alphas` never embeds anything
        // regenerable — no procedural builtin, no stroke, no inscription —
        // so a builtin's name is replaced only by a design that carried
        // its own art under that name.
        self.bake_pipeline(&self.artwork(true, false), false, lib, &|_, _| {}, &Default::default());
    }

    /// Whether the ring is the swept band: no CAD document, or one whose parts stand on a
    /// `Band` feature. A document without one is the whole ring and builds through the kernel.
    pub fn band_is_procedural(&self) -> bool {
        self.cad.as_ref().is_none_or(|doc| !doc.replaces_band())
    }

    /// Inner (finger-hole) radius in mm.
    pub fn inner_radius_mm(&self) -> f64 {
        self.size.inner_diameter_mm() * 0.5
    }

    /// Shank modulation plus the profile morph at a ring angle. Every
    /// consumer of a modulated section goes through this, so the mesh, the
    /// section view and refinement always agree.
    pub fn modulation_at(&self, theta_deg: f64, inner_r: f64, crest_r: f64) -> profile::ShankMod {
        let mut m = self.shank.modulation(theta_deg, inner_r, crest_r, &self.profile);
        m.drop_blend = self.profile.morph_weight(theta_deg);
        m
    }

    /// The common base-surface path for sections, stones, picking and analysis.
    pub fn section_at(&self, theta: f64, steps: usize, density: Option<&adaptive::Density>, reference: Option<&ProfileLoop>) -> ProfileLoop {
        if let Some(base) = &self.imported_base {
            return base.section(self, theta, steps).unwrap_or_default();
        }
        let crest = reference.map(|r|r.crest_radius_mm).unwrap_or_else(||self.reference_loop().crest_radius_mm);
        let arc = self.shank.fair_arc_deg(theta, crest);
        let mid = self.section_cut(theta, steps, density, reference, crest);
        if arc < 1e-3 {
            return mid;
        }
        const SIDE: i32 = 12;
        let cuts: Vec<(f64, ProfileLoop)> = (-SIDE..=SIDE)
            .map(|k| {
                let x = k as f64 / (SIDE + 1) as f64;
                (profile::fair_weight(x), self.section_cut(theta + arc * x, steps, density, reference, crest))
            })
            .collect();
        ProfileLoop::averaged(&cuts.iter().map(|(w, l)| (*w, l)).collect::<Vec<_>>(), &mid)
    }

    /// Averaged sections at one sampling for the angles in `span`, or `None` where nothing is averaged.
    pub(crate) fn faired_sections(&self, steps: usize, span: impl Fn(f64) -> bool) -> Option<FairedSections<'_>> {
        (self.imported_base.is_none() && self.shank.all_heads().any(|h| h.fair_deg > 0.0)).then(|| FairedSections::new(self, steps, span))
    }

    /// One procedural section as cut, before its neighbours are averaged in.
    pub(crate) fn section_cut(&self, theta: f64, steps: usize, density: Option<&adaptive::Density>, reference: Option<&ProfileLoop>, crest: f64) -> ProfileLoop {
        let inner = self.inner_radius_mm();
        self.profile.sample_spaced(inner, steps, &self.modulation_at(theta, inner, crest), density, reference)
    }

    /// The reference cross-section used to parameterize the height field: the
    /// unmodulated profile, so `v` stays put as the shank tapers.
    ///
    /// Sampled at a fixed count rather than the build's, so `band_v_len_mm` —
    /// and with it the scale of every layer — is the same at preview and at
    /// export resolution. Adaptive spacing also derives from this, and a `v`
    /// span that moved with the sampling would make that circular.
    pub fn reference_loop(&self) -> ProfileLoop {
        if let Some(chart) = self.imported_base.as_ref().and_then(|b|b.chart.as_ref()) {
            return chart.profile.sample(self.inner_radius_mm(), profile::REFERENCE_PROFILE_STEPS);
        }
        self.profile
            .sample(self.inner_radius_mm(), profile::REFERENCE_PROFILE_STEPS)
    }

    /// Unrolled-space context for evaluating the layer stack.
    pub fn field_context(&self) -> FieldContext {
        let loop_ = self.reference_loop();
        let imported_surface=self.imported_base.as_ref().and_then(|b|b.field_surface(self).ok());
        let mut imported_seats=std::collections::HashMap::new();
        if let Some(surface)=&imported_surface {
            fn collect(stack:&field::LayerStack,surface:&imported_base::FieldSurface,span:f64,out:&mut std::collections::HashMap<(u64,u64),imported_base::TangentFrame>,depth:usize) {
                if depth>field::MAX_GROUP_DEPTH {return;}
                for e in &stack.layers {
                    match &e.layer {
                        field::Layer::SeatPad(s) if s.metal_true=>{out.insert((s.theta_deg.to_bits(),s.v_mm.to_bits()),surface.frame(s.theta_deg,s.v_mm/span));},
                        field::Layer::Group(g)=>collect(&g.stack,surface,span,out,depth+1),
                        _=>{},
                    }
                }
            }
            collect(&self.layers,surface,loop_.surface_len_mm.max(1e-9),&mut imported_seats,0);
        }
        let tables = self.station_tables();
        FieldContext {
            circumference_mm: std::f64::consts::TAU * loop_.crest_radius_mm,
            band_v_len_mm: loop_.surface_len_mm,
            crest_v_mm: loop_.crest_v_mm,
            crest_radius_mm: loop_.crest_radius_mm,
            surface: field::SurfaceProfile::from_loop(&loop_, 257),
            bore_radius_mm: self.inner_radius_mm(),
            side_faces_cache: Default::default(),
            stretch: tables.as_ref().map(|t| t.stretch.clone()),
            crest_scale: tables.as_ref().map(|t| t.crest.clone()),
            middle: tables.as_ref().map(|t| t.middle.clone()),
            station_gates: tables.and_then(|t| t.gates),
            imported_surface,
            imported_seats,
            hide_cache: Default::default(),
        }
    }

    /// [`FieldContext::station_stretch`]'s table: metal mm per chart mm
    /// across the band, one entry per degree — each station's surface arc
    /// over the reference's, both sampled at the same count so an identity
    /// station reads exactly 1. `None` when nothing modulates the band.
    ///
    /// One computation for a ratio the decal measurement, the seat report
    /// and the serpentarium probes each derived on their own — the
    /// divergence this file warns about elsewhere. Cached like the signet
    /// tents; the key is the serialized profile and shank, so a field added
    /// to either can never serve a stale table.
    fn station_tables(&self) -> Option<StationTables> {
        if self.imported_base.is_none() && self.shank.kind == ShankKind::Uniform && self.profile.morph.is_none() {
            return None;
        }
        const SECTION_STEPS: usize = 192;
        // Quarter degrees under stamps laid out on a face, whole degrees elsewhere.
        const REACH_DEG: f64 = 30.0;
        let faces = self.layers.face_stamp_angles();
        let fine: usize = if faces.is_empty() || self.imported_base.is_some() { 1 } else { 4 };
        let stations = 360 * fine;
        let under = |theta: f64| fine > 1 && faces.iter().any(|a| field::wrap_delta(theta - a, 360.0).abs() <= REACH_DEG);
        let inner = self.inner_radius_mm();
        let crest = inner + self.profile.thickness_mm;
        // Two tables in one: the section's stretch, then its crest radius over the reference's.
        let build = || {
            let reference = if self.imported_base.is_some() { self.reference_loop() } else { self.profile.sample(inner, SECTION_STEPS) };
            let (ref_len, ref_crest) = (reference.surface_len_mm.max(1e-9), reference.crest_radius_mm.max(1e-9));
            let shared = if fine > 1 { self.faired_sections(SECTION_STEPS, under) } else { None };
            let mut rows: Vec<(f32, f32, f32)> = (0..stations)
                .map(|i| {
                    let theta = i as f64 * 360.0 / stations as f64;
                    if i % fine != 0 && !under(theta) {
                        return (0.0, 0.0, 0.0);
                    }
                    let m = self.modulation_at(theta, inner, crest);
                    if let Some(b) = &self.imported_base {
                        return ((b.section(self, theta, SECTION_STEPS).map(|s| s.surface_len_mm).unwrap_or(ref_len) / ref_len) as f32, 1.0, (reference.crest_v_mm / ref_len) as f32);
                    }
                    let section = match &shared {
                        Some(s) if under(theta) => s.at(theta),
                        _ => self.profile.sample_mod(inner, SECTION_STEPS, &m),
                    };
                    let middle = section.middle_v_mm().unwrap_or(section.crest_v_mm) / section.surface_len_mm.max(1e-9);
                    ((section.surface_len_mm / ref_len) as f32, (section.crest_radius_mm / ref_crest) as f32, middle as f32)
                })
                .collect();
            for i in (0..stations).filter(|i| i % fine != 0 && !under(*i as f64 * 360.0 / stations as f64)) {
                let (a, b) = (rows[i - i % fine], rows[(i - i % fine + fine) % stations]);
                let t = (i % fine) as f32 / fine as f32;
                rows[i] = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t);
            }
            let gates = if self.gate_sections_are_reference() {
                None
            } else {
                let reference = self.reference_loop();
                let mut keys: Vec<_> = self.shank.keys.iter().take(16).map(|k| k.theta_deg.rem_euclid(360.0)).filter(|a| a.is_finite()).collect();
                keys.sort_by(f64::total_cmp);
                let mut angles = Vec::new();
                if self.shank.kind == ShankKind::Keyframes && !keys.is_empty() {
                    for i in 0..keys.len() {
                        let a = keys[i];
                        let mut b = keys[(i + 1) % keys.len()];
                        if b <= a { b += 360.0; }
                        angles.extend((0..16).map(|j| a + (b - a) * j as f64 / 16.0));
                    }
                }
                Some(std::sync::Arc::new(field::StationGates::build(reference.surface_len_mm, angles, |theta| {
                    if self.imported_base.is_some() {
                        return self.section_at(theta, profile::REFERENCE_PROFILE_STEPS, None, Some(&reference));
                    }
                    self.section_cut(theta, profile::REFERENCE_PROFILE_STEPS, None, Some(&reference), reference.crest_radius_mm)
                })))
            };
            StationTables {
                stretch: std::sync::Arc::new(rows.iter().map(|r| r.0).collect()),
                crest: std::sync::Arc::new(rows.iter().map(|r| r.1).collect()),
                middle: std::sync::Arc::new(rows.iter().map(|r| r.2).collect()),
                gates,
            }
        };
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        match serde_json::to_vec(&(&self.profile, &self.shank, &faces)) {
            Ok(bytes) => bytes.hash(&mut h),
            // A profile that cannot serialize cannot key the cache; build
            // uncached rather than serve someone else's table.
            Err(_) => {
                return Some(build());
            }
        }
        if let Some(b)=&self.imported_base { b.source.fingerprint().hash(&mut h);
            serde_json::to_vec(&b.chart).unwrap_or_default().hash(&mut h); }
        inner.to_bits().hash(&mut h);
        Some(stretch_cached(h.finish(), build))
    }

    /// Whether gate evaluation follows the unmodified reference section exactly.
    pub fn gate_sections_are_reference(&self) -> bool {
        if self.imported_base.is_some() || self.profile.morph.is_some() { return false; }
        match self.shank.kind {
            ShankKind::Uniform => true,
            ShankKind::Keyframes => self.shank.keys.iter().take(16).all(|k| {
                self.shank.amount.is_finite() && k.theta_deg.is_finite() && [k.width_scale, k.thickness_scale, k.crown_scale].into_iter().all(|v| v.is_finite() && (v == 1.0 || self.shank.amount <= 0.0))
            }),
            ShankKind::Pinched | ShankKind::Bombe | ShankKind::Saddle | ShankKind::Wave | ShankKind::Twist | ShankKind::Tapered | ShankKind::ReverseTaper | ShankKind::Cathedral | ShankKind::Split => self.shank.amount.is_finite() && self.shank.amount <= 0.0,
            _ => false,
        }
    }
}

/// `RingDesign::section_at` for many angles: neighbours share their cuts.
pub(crate) struct FairedSections<'a> {
    design: &'a RingDesign,
    reference: ProfileLoop,
    steps: usize,
    /// One cut per station that some average reaches.
    cuts: Vec<Option<ProfileLoop>>,
}

impl<'a> FairedSections<'a> {
    const STATIONS: usize = 1440;
    const PITCH_DEG: f64 = 360.0 / Self::STATIONS as f64;

    fn new(design: &'a RingDesign, steps: usize, span: impl Fn(f64) -> bool) -> Self {
        let reference = design.reference_loop();
        let n = Self::STATIONS;
        let mut wanted = vec![false; n];
        for i in 0..n {
            let theta = i as f64 * Self::PITCH_DEG;
            let arc = design.shank.fair_arc_deg(theta, reference.crest_radius_mm);
            if arc >= 1e-3 && span(theta) {
                let reach = (arc / Self::PITCH_DEG).ceil() as usize + 1;
                (n + i - reach..=n + i + reach).for_each(|k| wanted[k % n] = true);
            }
        }
        let cut = |i: usize| wanted[i].then(|| design.section_cut(i as f64 * Self::PITCH_DEG, steps, None, Some(&reference), reference.crest_radius_mm));
        #[cfg(feature = "parallel")]
        let cuts = {
            use rayon::prelude::*;
            (0..n).into_par_iter().map(cut).collect()
        };
        #[cfg(not(feature = "parallel"))]
        let cuts = (0..n).map(cut).collect();
        Self { design, reference, steps, cuts }
    }

    pub(crate) fn at(&self, theta_deg: f64) -> ProfileLoop {
        let arc = self.design.shank.fair_arc_deg(theta_deg, self.reference.crest_radius_mm);
        // A short average reaches too few stations to be even on both sides.
        if (1e-3..6.0 * Self::PITCH_DEG).contains(&arc) {
            return self.design.section_at(theta_deg, self.steps, None, Some(&self.reference));
        }
        let at = theta_deg.rem_euclid(360.0) / Self::PITCH_DEG;
        let here = self.cuts[at.round() as usize % Self::STATIONS].as_ref().filter(|_| (at - at.round()).abs() < 1e-9);
        let mid = here.cloned().unwrap_or_else(|| self.design.section_cut(theta_deg, self.steps, None, Some(&self.reference), self.reference.crest_radius_mm));
        if arc < 1e-3 {
            return mid;
        }
        let stride = ((arc / Self::PITCH_DEG / 12.0) as i64).max(1);
        let side = (arc / Self::PITCH_DEG) as i64 / stride + 1;
        let near: Vec<(f64, &ProfileLoop)> = (-side..=side)
            .filter_map(|k| {
                let station = at.round() as i64 + k * stride;
                let off = (station as f64 - at).abs() * Self::PITCH_DEG;
                let cut = self.cuts[station.rem_euclid(Self::STATIONS as i64) as usize].as_ref()?;
                (off < arc).then(|| (profile::fair_weight(off / arc), cut))
            })
            .collect();
        ProfileLoop::averaged(&near, &mid)
    }
}

/// Cached section metrics and conservative relief gates in the reference chart.
#[derive(Clone)]
struct StationTables {
    stretch: std::sync::Arc<Vec<f32>>,
    crest: std::sync::Arc<Vec<f32>>,
    middle: std::sync::Arc<Vec<f32>>,
    gates: Option<std::sync::Arc<field::StationGates>>,
}

/// Stretch tables are rebuilt only when something about the band changes:
/// the last few are kept by a hash of everything that shapes them.
fn stretch_cached(key: u64, build: impl FnOnce() -> StationTables) -> StationTables {
    static CACHE: std::sync::Mutex<Vec<(u64, StationTables)>> = std::sync::Mutex::new(Vec::new());
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    station_cache_get(&mut c, key, build)
}

/// An isolated cache operation keeps retention checks independent of concurrent design builds.
fn station_cache_get(c: &mut Vec<(u64, StationTables)>, key: u64, build: impl FnOnce() -> StationTables) -> StationTables {
    if let Some((_, t)) = c.iter().find(|(k, _)| *k == key) {
        return t.clone();
    }
    let t = build();
    if c.len() >= 8 {
        c.remove(0);
    }
    c.push((key, t.clone()));
    t
}

#[cfg(test)]
mod station_cache_tests {
    use super::*;

    #[test]
    fn identical_station_keys_reuse_the_tables_and_eviction_stays_bounded() {
        let mut design = RingDesign::default();
        design.shank.kind = profile::ShankKind::Keyframes;
        design.shank.keys = vec![profile::ShankKey { width_scale: 1.45, ..Default::default() }];
        let tables = design.station_tables().unwrap();
        let mut cache = Vec::new();
        let first = station_cache_get(&mut cache, 1, || tables.clone());
        let again = station_cache_get(&mut cache, 1, || panic!("an unchanged key rebuilt its tables"));
        assert!(std::sync::Arc::ptr_eq(first.gates.as_ref().unwrap(), again.gates.as_ref().unwrap()));
        for key in 2..=9 { station_cache_get(&mut cache, key, || tables.clone()); }
        assert_eq!(cache.len(), 8);
        assert!(!cache.iter().any(|(key, _)| *key == 1));
        let mut rebuilt = false;
        station_cache_get(&mut cache, 1, || { rebuilt = true; tables });
        assert!(rebuilt);
        assert_eq!(cache.len(), 8);
    }
}

#[cfg(test)]
mod shared_bake_tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    /// A drawing, an inscription, SVG art and a recipe, with the drawing read through a bevelled tiling.
    fn artful(tag: &str) -> RingDesign {
        let mut d = RingDesign::default();
        let mut drawn = DrawnAlpha::new(format!("Drawn {tag}"), 64, 32);
        let mut stroke = drawn::Stroke::new(0.1, 0.3, false);
        stroke.push(0.2, 0.5, 1.0);
        stroke.push(0.8, 0.5, 1.0);
        drawn.strokes.push(stroke);
        d.drawn.push(drawn);
        d.texts.push(text::TextAlpha { name: format!("Text {tag}"), text: "Ab".into(), ..Default::default() });
        d.svgs.push(svg::SvgAlpha { name: format!("Svg {tag}"), svg: r#"<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><circle cx="16" cy="16" r="9"/></svg>"#.into(), invert: false });
        d.recipes.push(alpha::ProcRecipe { name: format!("Recipe {tag}"), ..Default::default() });
        let ctx = d.field_context();
        let mut tiling = tiling::TilingLayer::default_for(format!("Drawn {tag}"), &ctx);
        tiling.edge_mm = 0.2;
        d.layers.layers.push(LayerEntry::new("Bevelled", Layer::Tiling(tiling)));
        d
    }

    /// Threads this process runs.
    #[cfg(all(target_os = "linux", feature = "parallel"))]
    fn threads() -> usize {
        std::fs::read_dir("/proc/self/task").map(|d| d.count()).unwrap_or(0)
    }

    /// Run alone in a fresh process by the test after it, where no pool exists yet.
    #[cfg(all(target_os = "linux", feature = "parallel"))]
    #[test]
    #[ignore = "run in a process of its own by a_bake_with_nothing_to_bake_starts_no_threads"]
    fn a_fresh_process_bakes_an_artless_design_on_its_own_thread() {
        let before = threads();
        RingDesign::default().bake_all(&mut AlphaLibrary::default());
        assert_eq!(threads(), before, "the bake started the pool");
    }

    #[cfg(all(target_os = "linux", feature = "parallel"))]
    #[test]
    fn a_bake_with_nothing_to_bake_starts_no_threads() {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "shared_bake_tests::a_fresh_process_bakes_an_artless_design_on_its_own_thread", "--ignored", "--test-threads=1"])
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
    }

    /// Four bevelled drawings whose rasters fall under the counted grid size and whose fields' two 3x-wide grids each reach it.
    #[cfg(feature = "parallel")]
    #[test]
    fn a_bakes_distance_fields_are_derived_on_the_calling_thread() {
        let mut design = RingDesign::default();
        let ctx = design.field_context();
        for k in 0..4 {
            let name = format!("Field grid {k}");
            let mut drawn = DrawnAlpha::new(name.clone(), 256, 128);
            let mut stroke = drawn::Stroke::new(0.05, 0.4, false);
            stroke.push(0.1 + 0.1 * k as f32, 0.3, 1.0);
            stroke.push(0.9, 0.7, 1.0);
            drawn.strokes.push(stroke);
            design.drawn.push(drawn);
            let mut tiling = tiling::TilingLayer::default_for(name, &ctx);
            tiling.edge_mm = 0.2;
            design.layers.layers.push(LayerEntry::new(format!("Bevelled {k}"), Layer::Tiling(tiling)));
        }
        let mut lib = AlphaLibrary::builtin();
        let ((), grids) = alpha::grid_allocation_tests::grids_on_this_thread(|| design.bake_all(&mut lib));
        assert!((0..4).all(|k| lib.sdf_of(&format!("Field grid {k}")).is_some()));
        assert_eq!(grids, 8, "both grids of each of the four fields");
    }

    #[test]
    fn a_source_baked_once_is_shared_after_and_a_library_holding_it_is_left_as_it_was() {
        let design = artful("shared");
        let (mut first, mut second) = (AlphaLibrary::builtin(), AlphaLibrary::builtin());
        let before = first.revision();
        design.unpack_embedded(&mut first);
        design.bake_all(&mut first);
        assert_ne!(first.revision(), before);
        design.bake_all(&mut second);
        for name in ["Drawn shared", "Text shared", "Svg shared", "Recipe shared", "Drawn shared##sdf"] {
            let (a, b) = (first.get_shared(name).expect(name), second.get_shared(name).expect(name));
            assert!(Arc::ptr_eq(a, b), "{name} is one raster in both libraries");
        }
        let held = first.revision();
        design.bake_all(&mut first);
        assert_eq!(first.revision(), held, "baking what a library already holds changes nothing");
        // A drawing redrawn is a new raster, and its field follows it.
        let mut redrawn = design.clone();
        redrawn.drawn[0].strokes[0].push(0.5, 0.9, 1.0);
        redrawn.bake_all(&mut first);
        assert_ne!(first.revision(), held);
        assert!(!Arc::ptr_eq(first.get_shared("Drawn shared").unwrap(), second.get_shared("Drawn shared").unwrap()));
        assert!(!Arc::ptr_eq(first.get_shared("Drawn shared##sdf").unwrap(), second.get_shared("Drawn shared##sdf").unwrap()));
        assert!(Arc::ptr_eq(first.get_shared("Svg shared").unwrap(), second.get_shared("Svg shared").unwrap()));
    }

    #[test]
    fn an_observed_bake_counts_every_source_and_field_and_stops_when_cancelled() {
        let design = artful("observed");
        assert_eq!(design.bake_units(), 5);
        let (seen, top) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let mut lib = AlphaLibrary::builtin();
        let baked = design
            .unpack_and_bake_observed(&mut lib, &|done, of| {
                seen.fetch_add(1, Ordering::Relaxed);
                top.fetch_max(done, Ordering::Relaxed);
                assert_eq!(of, 5);
            }, &AtomicBool::new(false))
            .expect("not cancelled");
        assert_eq!((seen.into_inner(), top.into_inner()), (6, 5), "the size, then one per unit");
        assert_eq!(baked.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Drawn observed", "Text observed", "Svg observed", "Recipe observed"]);
        assert!(lib.sdf_of("Drawn observed").is_some());
        let mut untouched = AlphaLibrary::builtin();
        let revision = untouched.revision();
        assert!(artful("stopped").unpack_and_bake_observed(&mut untouched, &|_, _| {}, &AtomicBool::new(true)).is_none());
        assert_eq!(untouched.revision(), revision, "a bake cancelled before it starts inserts nothing");
    }

    #[test]
    fn the_revision_moves_only_when_the_content_does() {
        let mut lib = AlphaLibrary::default();
        assert_eq!(lib.revision(), 0);
        let a = Arc::new(Alpha::new("a", 2, 2, vec![0.5; 4]));
        lib.insert_shared(a.clone());
        let one = lib.revision();
        assert_ne!(one, 0);
        lib.insert_shared(a.clone());
        assert_eq!(lib.revision(), one, "the alpha it holds, inserted again");
        let copy = lib.clone();
        assert_eq!(copy.revision(), one);
        lib.insert(Alpha::new("a", 2, 2, vec![0.5; 4]));
        assert_ne!(lib.revision(), one, "equal texels in a new alpha are a change");
        let two = lib.revision();
        assert!(lib.remove("a") && lib.revision() != two);
        assert_eq!(copy.revision(), one, "a clone keeps its own");
    }

    #[test]
    fn a_mask_measured_on_several_threads_at_once_reads_one_measure() {
        let mask = Alpha::new("stripes", 48, 48, (0..48 * 48).map(|i| if (i % 48) / 6 % 2 == 0 { 1.0 } else { 0.0 }).collect());
        let got: Vec<Option<(f64, f64)>> = std::thread::scope(|s| (0..6).map(|_| s.spawn(|| mask.min_feature_px())).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).collect());
        assert!(got[0].is_some() && got.iter().all(|g| *g == got[0]), "{got:?}");
        assert_eq!(mask.min_feature_px(), got[0]);
    }
}

#[cfg(test)]
mod losing_work_tests {
    use super::*;

    /// `fs::write` truncates before it writes, so an interrupted save of a
    /// design carrying embedded PNGs left nothing at all where a stale file
    /// would have been fine. The write is atomic now, and it keeps one
    /// generation back.
    #[test]
    fn a_save_is_atomic_and_leaves_a_backup() {
        let dir = std::env::temp_dir().join("ringdesign-atomic-test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("ring.ring.json");

        let mut first = RingDesign::default();
        first.name = "first".into();
        library::save_design(&path, &first).unwrap();
        assert!(path.exists());
        assert!(!path.with_extension("json.bak").exists(), "nothing to back up yet");

        let mut second = RingDesign::default();
        second.name = "second".into();
        library::save_design(&path, &second).unwrap();

        let now = std::fs::read_to_string(&path).unwrap();
        assert!(now.contains("second"));
        let bak = std::fs::read_to_string(path.with_extension("json.bak")).unwrap();
        assert!(bak.contains("first"), "the previous save is recoverable");
        // No temp left behind.
        assert!(!path.with_extension("json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The library accumulates for a whole session, and `unpack_embedded`
    /// skipped any name already present — so opening a second design that
    /// carries its own alpha under a name the first one used rendered the
    /// first one's art, silently.
    #[test]
    fn a_second_design_brings_its_own_art() {
        let mut lib = AlphaLibrary::builtin();
        let art = |name: &str, v: f32| {
            crate::alpha::Alpha::new(name.to_string(), 4, 4, vec![v; 16])
        };

        let mut a = RingDesign::default();
        lib.insert(art("shared", 0.25));
        a.layers.layers.push(LayerEntry::new(
            "t",
            Layer::Tiling(crate::tiling::TilingLayer::default_for("shared", &a.field_context())),
        ));
        a.embed_alphas(&lib);
        assert_eq!(a.embedded.len(), 1, "the design carries its own copy");

        // A different design, same name, different art.
        let mut b = a.clone();
        lib.insert(art("shared", 0.75));
        b.embed_alphas(&lib);

        // Open A again into the session's library, which still holds B's.
        a.unpack_embedded(&mut lib);
        let got = lib.get("shared").expect("present");
        assert!(
            (got.data[0] - 0.25).abs() < 1e-3,
            "A's own art, not the one already in the library: {}",
            got.data[0]
        );
    }
}

#[cfg(test)]
mod design_tests {
    use super::*;

    /// Turning `edge_mm` on made a layer read a distance field that nothing
    /// had baked, and `TilingLayer::height` falls back to brightness-as-height
    /// without saying so — the crisp edge simply did not appear. The editor
    /// needs a cheap way to ask, so the bake can run only when one is absent.
    #[test]
    fn a_layer_that_wants_a_distance_field_says_when_it_has_none() {
        let mut lib = crate::AlphaLibrary::builtin();
        let mut d = RingDesign::default();
        let ctx = d.field_context();
        let mut t = crate::tiling::TilingLayer::default_for("Beads", &ctx);
        t.edge_mm = 0.0;
        d.layers
            .layers
            .push(crate::LayerEntry::new("beads", crate::Layer::Tiling(t)));
        assert!(!d.sdfs_missing(&lib), "a layer with no crisp edge wants nothing");

        // The edit a user makes in the panel.
        if let crate::Layer::Tiling(t) = &mut d.layers.layers[0].layer {
            t.edge_mm = 0.35;
        }
        assert!(d.sdfs_missing(&lib), "now it wants one and has none");
        d.bake_sdfs(&mut lib);
        assert!(!d.sdfs_missing(&lib), "and the bake satisfies it");
    }
}
pub mod blend;

#[cfg(test)]
mod clamp_tests {
    use super::*;
    use crate::field::{Blend, BorderLayer, BorderProfile, GroupLayer, MilgrainLayer, SandClamp, Uv};

    const SIZE: [u32; 2] = [256, 96];

    /// Relief that breaks the rule: a stepped rail on each flank rises away
    /// from the parting line as a wall, and beads Added over it stack higher.
    fn beadwork(name: &str, v: f64) -> LayerEntry {
        let mut rail = LayerEntry::new("Rail", Layer::Border(BorderLayer { v_mm: v, width_mm: 1.4, height_mm: 0.7, profile: BorderProfile::Step, mirror: true, rope_twists: 0 }));
        rail.blend = Blend::Max;
        let mut beads = LayerEntry::new("Beads", Layer::Milgrain(MilgrainLayer { v_mm: v, bead_diameter_mm: 0.9, beads_around: 40, height_mm: 0.4, mirror: true }));
        beads.blend = Blend::Add;
        let mut e = LayerEntry::new(name, Layer::Group(GroupLayer { stack: LayerStack { layers: vec![rail, beads] }, recipe: None, clamp: Some(SandClamp { resolution: SIZE, slack: 1.0 }) }));
        e.blend = Blend::Max;
        e
    }

    fn design(entries: Vec<LayerEntry>) -> RingDesign {
        let mut d = RingDesign::default();
        d.profile.apply_style(ProfileStyle::HalfRound);
        d.layers.layers = entries;
        d
    }

    fn unclamped(mut e: LayerEntry) -> LayerEntry {
        if let Layer::Group(g) = &mut e.layer {
            g.clamp = None;
        }
        e
    }

    /// The group's height at every atlas sample, as the stack composes it.
    fn painted(d: &RingDesign, lib: &AlphaLibrary, atlas: &skin::Atlas) -> Vec<f64> {
        let ctx = d.field_context();
        atlas.samples.iter().map(|s| d.layers.height(Uv { u: s.theta / 360.0 * ctx.circumference_mm, v: s.v }, &ctx, lib)).collect()
    }

    /// The live clamp is the painted clamp: at every atlas sample the
    /// clamped group stands exactly where `skin::draft_clamp` over the same
    /// composite put it, to the f32 the painted alpha holds, and what it
    /// leaves the rule no longer bites on.
    #[test]
    fn a_live_clamp_is_the_painted_clamp_at_every_sample() {
        let v = RingDesign::default().field_context().band_v_len_mm * 0.22;
        let d = design(vec![beadwork("Beadwork", v)]);
        let loose = design(vec![unclamped(beadwork("Beadwork", v))]);
        let mut lib = AlphaLibrary::builtin();
        let reports = d.bake_clamps(&mut lib);
        assert_eq!(reports.len(), 1);
        let (name, report) = &reports[0];
        assert_eq!(name, "Beadwork");
        assert!(report.texels_cut > 20 && report.worst_mm > 0.1, "the rule bites on a stepped rail: {report:?}");
        let atlas = skin::Atlas::of(&d, SIZE[0] as usize, SIZE[1] as usize).unwrap();
        let composite = painted(&loose, &lib, &atlas);
        let top = composite.iter().copied().fold(0.0, f64::max);
        let mut clamped = Alpha::new("painted", atlas.width, atlas.height, composite.iter().map(|h| (h / top).clamp(0.0, 1.0) as f32).collect());
        skin::draft_clamp(&atlas, &mut clamped, top).unwrap();
        let live = painted(&d, &lib, &atlas);
        for (i, (&l, &c)) in live.iter().zip(&clamped.data).enumerate() {
            assert!((l - c as f64 * top).abs() <= 2e-6 * top, "sample {i}: live {l} against painted {}", c as f64 * top);
        }
        let mut again = Alpha::new("again", atlas.width, atlas.height, live.iter().map(|h| (h / top).clamp(0.0, 1.0) as f32).collect());
        let second = skin::draft_clamp(&atlas, &mut again, top).unwrap();
        assert!(second.worst_mm < 1e-4, "the live field keeps the rule: {second:?}");
        // Unbaked, a clamped group stands as composed.
        assert_eq!(painted(&d, &AlphaLibrary::builtin(), &atlas), composite);
    }

    /// Max keeps the rule: a clamped Max of two clamped groups has nothing
    /// left to cut and builds bit-identical to the same Max unclamped. And
    /// taking a clamp off leaves the design exactly as an unclamped one,
    /// ceiling in the library or not.
    #[test]
    fn a_clamped_max_of_clamped_layers_cuts_nothing_and_the_clamp_comes_off_clean() {
        let band = RingDesign::default().field_context().band_v_len_mm;
        let mut outer = LayerEntry::new("Outer", Layer::Group(GroupLayer {
            stack: LayerStack { layers: vec![beadwork("Low", band * 0.2), beadwork("High", band * 0.3)] },
            recipe: None,
            clamp: Some(SandClamp { resolution: SIZE, slack: 1.0 }),
        }));
        outer.blend = Blend::Max;
        let d = design(vec![outer.clone()]);
        let mut lib = AlphaLibrary::builtin();
        let reports = d.bake_clamps(&mut lib);
        assert_eq!(reports.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["Low", "High", "Outer"], "inner groups bake first");
        assert!(reports[0].1.texels_cut > 0 && reports[1].1.texels_cut > 0);
        assert_eq!(reports[2].1.texels_cut, 0, "Max of clamped layers keeps the rule: {:?}", reports[2].1);
        let plain = design(vec![unclamped(outer)]);
        let ctx = d.field_context();
        for i in 0..720 {
            for j in 0..=40 {
                let uv = Uv { u: (i as f64 + 0.37) / 720.0 * ctx.circumference_mm, v: j as f64 / 40.0 * ctx.band_v_len_mm };
                assert_eq!(d.layers.height(uv, &ctx, &lib).to_bits(), plain.layers.height(uv, &ctx, &lib).to_bits(), "at {uv:?}");
            }
        }
        // Off, with the ceiling still in the library: the plain group, and the plain file.
        let v = band * 0.22;
        let (on, off) = (design(vec![beadwork("Beadwork", v)]), design(vec![unclamped(beadwork("Beadwork", v))]));
        on.bake_clamps(&mut lib);
        let mut never = AlphaLibrary::builtin();
        for i in 0..360 {
            let uv = Uv { u: i as f64 / 360.0 * ctx.circumference_mm, v: band * 0.25 };
            assert_eq!(off.layers.height(uv, &ctx, &lib).to_bits(), off.layers.height(uv, &ctx, &never).to_bits());
        }
        assert!(off.bake_clamps(&mut never).is_empty());
        assert!(serde_json::to_value(&off.layers).unwrap().to_string().find("clamp").is_none(), "skipped when off");
        assert_eq!(library::format_version_for(&off), library::PLAIN_FORMAT_VERSION);
        assert_eq!(library::format_version_for(&on), library::FORMAT_VERSION);
        let text = library::design_json(&on).unwrap();
        assert!(library::read_design(&text, library::PLAIN_FORMAT_VERSION).is_err());
    }

    /// The ceiling is derived like a distance field: it rides the bake, goes stale when the group changes, and is never saved.
    #[test]
    fn a_clamp_bakes_with_the_design_and_goes_stale_with_its_group() {
        let v = RingDesign::default().field_context().band_v_len_mm * 0.22;
        let mut d = design(vec![beadwork("Beadwork", v)]);
        let mut lib = AlphaLibrary::builtin();
        assert!(d.sdfs_missing(&lib), "an unbaked clamp asks for a bake");
        d.bake_all(&mut lib);
        assert!(lib.clamp_of("Beadwork").is_some());
        assert!(!d.sdfs_missing(&lib));
        if let Layer::Group(g) = &mut d.layers.layers[0].layer {
            g.stack.layers[0].layer = Layer::Border(BorderLayer { v_mm: v, width_mm: 1.4, height_mm: 0.9, profile: BorderProfile::Step, mirror: true, rope_twists: 0 });
        }
        assert!(d.sdfs_missing(&lib), "an edited group's ceiling is stale");
        d.bake_sdfs(&mut lib);
        assert!(!d.sdfs_missing(&lib));
        let mut saved = d.clone();
        saved.embed_alphas(&lib);
        assert!(saved.embedded.iter().all(|e| !crate::alpha::is_derived(&e.name)));
    }
}
