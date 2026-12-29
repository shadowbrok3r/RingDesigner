//! Analytic feature recipes evaluated by the Rust CAD kernel. Graph nodes own
//! editable recipes; a RingDesign carries their evaluated, serializable result.
//! Unsupported operations return located errors, never substitute geometry.
use crate::{
    AlphaLibrary, BuildParams, Mesh, RingDesign, Vec3,
    field::SideFacePick,
    manufacturing::Setup,
    sketch::{Id, Sketch},
};
use anyhow::{Context, Result, ensure};
use cadkernel::brep::{self, Body, make, mesh::TessellationTolerance};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
pub mod assembly;
pub mod builders;
pub mod draft;
pub mod edit;
pub mod examples;
pub mod measure;
pub mod pattern;
pub mod step;
pub mod stored;
pub mod turn;
pub mod twist;
pub use pattern::{Along, AlongPath, MirrorPlane, PatternKind, PlaneBase, WorkPlane};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Boolean {
    Union,
    Subtract,
    Intersect,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Operation {
    Band,
    Box {
        size: [f64; 3],
    },
    Cylinder {
        radius_mm: f64,
        height_mm: f64,
    },
    Sphere {
        radius_mm: f64,
    },
    Torus {
        major_mm: f64,
        minor_mm: f64,
    },
    TwistedRing {
        major_mm: f64,
        radial_mm: f64,
        axial_mm: f64,
        turns: f64,
    },
    /// A closed profile with no body of its own, for other features to sweep.
    Sketch {
        sketch: Sketch,
    },
    Extrude {
        sketch: Profile,
        /// Out of the sketch's plane along its normal when positive, into the side behind it when negative.
        height_mm: f64,
        /// Wall taper; positive narrows the far end, whichever way the extrusion runs.
        draft_deg: f64,
    },
    Revolve {
        sketch: Profile,
        /// A point on the line the profile turns about: in the world, or in the sketch's plane with `in_plane`.
        pivot: [f64; 3],
        /// The line's direction, read the way `pivot` is.
        axis: [f64; 3],
        degrees: f64,
        /// Pivot and axis read in the sketch's plane, x and y along its axes and z along its normal, so the line moves with the plane.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        in_plane: bool,
    },
    Sweep {
        sketch: Profile,
        path: SweepPath,
        /// The path closes on itself: its last station joins its first and the sweep has no caps.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        closed: bool,
        /// Section turn over the path, degrees, whole turns when closed; a twisted sweep is built as a [`twist`] mesh.
        #[serde(default, skip_serializing_if = "is_zero")]
        twist_deg: f64,
        /// The section's scale at the path's end, straight from one at its start; one round a closed path.
        #[serde(default = "one", skip_serializing_if = "is_one")]
        end_scale: f64,
    },
    Twist {
        sketch: Profile,
        path: TwistPath,
        degrees: f64,
        end_scale: f64,
        /// (share, scale) knots joined by a monotone cubic ([`twist::law_at`]); when given, it replaces the run to `end_scale`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        scale: Vec<[f64; 2]>,
        /// The path closes on itself and the sweep joins round it: whole turns, a scale that ends where it starts, no caps.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        closed: bool,
    },
    Loft {
        sections: Vec<Profile>,
    },
    Boolean {
        a: Id,
        b: Id,
        kind: Boolean,
    },
    Fillet {
        source: Id,
        edges: Vec<EdgeRef>,
        radius_mm: f64,
    },
    Chamfer {
        source: Id,
        edges: Vec<EdgeRef>,
        base_face: FaceRef,
        distance_mm: f64,
    },
    Shell {
        source: Id,
        open_faces: Vec<FaceRef>,
        thickness_mm: f64,
    },
    Transform {
        source: Id,
        translation: [f64; 3],
        rotation_deg: [f64; 3],
    },
    /// A part a [`builders`] builder makes: `key` names it, `on` what it stands on (read, not consumed), `params` its settings.
    Builder {
        key: String,
        #[serde(default)]
        on: Option<Id>,
        #[serde(default)]
        params: serde_json::Value,
    },
    /// Copies of every one of `sources` placed again by the motions the first one's seat gives, as one part of
    /// their own; the sources stay parts beside them. One source reads and writes as `source`.
    Pattern {
        #[serde(flatten)]
        sources: pattern::Sources,
        kind: PatternKind,
    },
    /// A plane with no body, for sketches to lie on and mirrors to reflect across.
    Plane {
        base: PlaneBase,
        #[serde(default)]
        offset_mm: f64,
    },
    /// A planar face of a kernel part moved along its outward normal: out for a positive distance, in for a negative one.
    PressPull {
        source: Id,
        face: FaceRef,
        distance_mm: f64,
    },
    /// A closed mesh another kernel made, kept in the file: it replaces `sources` and stands in the frame the first was seated by.
    Stored {
        recipe: stored::Recipe,
        #[serde(default)]
        sources: Vec<Id>,
        mesh: stored::Packed,
    },
}
/// The closed profile a feature sweeps: drawn in the feature, a `Sketch` feature named by id, or
/// one region of it. Untagged, so a region (`feature` and `region` keys) is tried before a whole
/// sketch (`feature` alone), and every file written before regions reads as it always did.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Profile {
    /// One region of a `Sketch` feature, swept alone; a twisted sweep or a loft takes its rim and refuses its holes.
    Region { feature: Id, region: crate::sketch::RegionRef },
    /// Several regions of one `Sketch` feature swept together, where one branched sketch carries
    /// several depths. Before `Feature`, which an older reader takes it for, sweeping every region;
    /// so a design carrying it is written at format 6 ([`picks_regions`]).
    Regions { feature: Id, regions: Vec<crate::sketch::RegionRef> },
    Feature { feature: Id },
    Inline(Sketch),
}
impl From<Sketch> for Profile {
    fn from(sketch: Sketch) -> Self {
        Self::Inline(sketch)
    }
}
fn is_zero(v: &f64) -> bool {
    *v == 0.0
}
fn is_one(v: &f64) -> bool {
    *v == 1.0
}
fn one() -> f64 {
    1.0
}
/// A twisted sweep's path: points in space or curves on one plane; untagged, points first, so older files read as sketches.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum TwistPath {
    /// Up to [`twist::MAX_PATH_POINTS`] points, mitred or a centripetal Catmull-Rom when `smooth`; the section's plane rides from the first.
    Points { points: Vec<[f64; 3]>, smooth: bool },
    /// Curves on one plane; the section stands square to the path at its start, a closed path's start being its first curve's.
    Sketch(Sketch),
}
impl From<Sketch> for TwistPath {
    fn from(sketch: Sketch) -> Self {
        Self::Sketch(sketch)
    }
}
/// A sweep's path: stations in space, or a sketch entity sampled as it lies now; untagged, so older files read as stations.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum SweepPath {
    Points(Vec<[f64; 3]>),
    /// Entity `entity` of `Sketch` feature `feature`, sampled by [`sweep_path_points`]; a closed entity closes the sweep.
    Sketch {
        feature: Id,
        entity: Id,
        #[serde(default)]
        lift_mm: f64,
    },
}
impl From<Vec<[f64; 3]>> for SweepPath {
    fn from(points: Vec<[f64; 3]>) -> Self {
        Self::Points(points)
    }
}
impl SweepPath {
    /// The `Sketch` feature the path is read from, when it is read from one.
    pub fn feature(&self) -> Option<Id> {
        match self {
            Self::Sketch { feature, .. } => Some(*feature),
            Self::Points(_) => None,
        }
    }
}
/// Spacing of a sweep's stations along a curve of the sketch entity it follows, mm.
pub const SWEEP_STEP_MM: f64 = 0.3;
/// Most stations a sweep takes.
pub const MAX_SWEEP_STATIONS: usize = 128;
/// World stations along `entity` of the laid `sketch`, every [`SWEEP_STEP_MM`] on a curve and a line's ends, lifted `lift_mm`; and whether it closes.
pub fn sweep_path_points(sketch: &Sketch, entity: Id, lift_mm: f64) -> Result<(Vec<[f64; 3]>, bool)> {
    use cadkernel::geom2d::Curve;
    ensure!(lift_mm.is_finite() && lift_mm.abs() < 10000.0, "the lift must be finite and below 10000 mm");
    let solved = sketch.solve()?.sketch;
    let e = solved.entities.iter().find(|e| e.id == entity).ok_or_else(|| anyhow::anyhow!("the sketch has no entity #{entity} to run along"))?;
    let curves = solved.curves_of(e)?;
    let plane = solved.plane.plane()?;
    let normal = plane.normal().context("the sketch's plane has no normal")?;
    let lengths: Vec<f64> = curves.iter().map(Curve::length).collect();
    let total: f64 = lengths.iter().sum();
    ensure!(total.is_finite() && total > 1e-6, "entity #{entity} has no length");
    let runs = MAX_SWEEP_STATIONS - 1;
    ensure!(curves.len() <= runs, "entity #{entity} runs in {} pieces; a sweep takes at most {runs}", curves.len());
    let counts = |step: f64| -> Vec<usize> {
        curves.iter().zip(&lengths).map(|(c, len)| if matches!(c, Curve::Line(_)) { 1 } else { ((len / step).ceil() as usize).max(1) }).collect()
    };
    let fits = |step: f64| counts(step).iter().sum::<usize>() <= runs;
    let mut step = SWEEP_STEP_MM;
    if !fits(step) {
        // Bisects for the finest step that fits; one run per piece always fits.
        let (mut lo, mut hi) = (step, total.max(step));
        for _ in 0..64 {
            let mid = 0.5 * (lo + hi);
            if fits(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        step = hi;
    }
    let count = counts(step);
    let lift = |uv: [f64; 2]| -> [f64; 3] {
        let p = plane.point_at(uv);
        std::array::from_fn(|k| p[k] + normal[k] * lift_mm)
    };
    let mut points = Vec::with_capacity(runs + 1);
    for ((c, len), k) in curves.iter().zip(&lengths).zip(&count) {
        points.extend((0..*k).map(|i| lift(c.point_at(c.parameter_at_distance(len * i as f64 / *k as f64)))));
    }
    let (start, end) = (curves[0].point_at(0.0), curves[curves.len() - 1].point_at(1.0));
    let size = start.iter().chain(&end).fold(1.0_f64, |m, v| m.max(v.abs()));
    let round = (start[0] - end[0]).hypot(start[1] - end[1]) <= 1e-9 * size;
    if !round {
        points.push(lift(end));
    }
    Ok((points, round))
}
impl Profile {
    pub fn feature(&self) -> Option<Id> {
        match self {
            Self::Feature { feature } | Self::Region { feature, .. } | Self::Regions { feature, .. } => Some(*feature),
            Self::Inline(_) => None,
        }
    }
    /// The one region this profile names, when it names one.
    pub fn region(&self) -> Option<&crate::sketch::RegionRef> {
        match self {
            Self::Region { region, .. } => Some(region),
            _ => None,
        }
    }
    pub fn sketch_mut(&mut self) -> Option<&mut Sketch> {
        match self {
            Self::Inline(sketch) => Some(sketch),
            Self::Feature { .. } | Self::Region { .. } | Self::Regions { .. } => None,
        }
    }
    /// The features this profile reads: the sketch it names, or the face its own plane sits on.
    pub fn dependencies(&self) -> Vec<Id> {
        match self {
            Self::Feature { feature } | Self::Region { feature, .. } | Self::Regions { feature, .. } => vec![*feature],
            Self::Inline(sketch) => sketch.plane.on_face.iter().map(|a| a.feature).collect(),
        }
    }
}
impl Operation {
    /// A sweep of `sketch` along `path`: open, untwisted and unscaled unless set after.
    pub fn sweep(sketch: impl Into<Profile>, path: impl Into<SweepPath>) -> Self {
        Self::Sweep { sketch: sketch.into(), path: path.into(), closed: false, twist_deg: 0.0, end_scale: 1.0 }
    }
    /// A twisted sweep of `sketch` along `path`, open, turned `degrees` and scaled straight to `end_scale`.
    pub fn twist(sketch: impl Into<Profile>, path: impl Into<TwistPath>, degrees: f64, end_scale: f64) -> Self {
        Self::Twist { sketch: sketch.into(), path: path.into(), degrees, end_scale, scale: Vec::new(), closed: false }
    }
    /// Whether this sweep needs a format-6 reader: a twist through points, closed or under a law, or a sweep that closes, twists, scales or follows a sketch.
    pub fn sweeps_extended(&self) -> bool {
        match self {
            Self::Twist { path, scale, closed, .. } => *closed || !scale.is_empty() || matches!(path, TwistPath::Points { .. }),
            Self::Sweep { path, closed, twist_deg, end_scale, .. } => *closed || *twist_deg != 0.0 || *end_scale != 1.0 || path.feature().is_some(),
            _ => false,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Band => "Procedural shank",
            Self::Sketch { .. } => "Sketch",
            Self::Box { .. } => "Box",
            Self::Cylinder { .. } => "Cylinder",
            Self::Sphere { .. } => "Sphere",
            Self::Torus { .. } => "Torus",
            Self::TwistedRing { .. } => "Twisted ring",
            Self::Extrude { .. } => "Extrude",
            Self::Revolve { .. } => "Revolve",
            Self::Sweep { .. } => "Sweep",
            Self::Twist { .. } => "Twisted sweep",
            Self::Loft { .. } => "Loft",
            Self::Boolean { kind, .. } => match kind {
                Boolean::Union => "Union",
                Boolean::Subtract => "Subtract",
                Boolean::Intersect => "Intersect",
            },
            Self::Fillet { .. } => "Fillet",
            Self::Chamfer { .. } => "Chamfer",
            Self::Shell { .. } => "Shell",
            Self::Transform { .. } => "Place component",
            Self::Builder { key, .. } => builders::label(key),
            Self::Pattern { kind, .. } => kind.label(),
            Self::Plane { .. } => "Work plane",
            Self::PressPull { .. } => "Press-pull",
            Self::Stored { recipe, .. } => recipe.label(),
        }
    }
    /// Whether the feature builds a body of its own: a sketch and a work plane do not.
    pub fn has_body(&self) -> bool {
        !matches!(self, Self::Sketch { .. } | Self::Plane { .. })
    }
    pub fn sources(&self) -> Vec<Id> {
        match self {
            Self::Builder { on, params, .. } => on.iter().copied().chain(builders::head_param(params)).collect(),
            Self::Boolean { a, b, .. } => vec![*a, *b],
            Self::Pattern { sources, kind } => sources.iter().copied().chain(kind.reads()).collect(),
            Self::Plane { base, .. } => base.reads(),
            Self::Fillet { source, .. }
            | Self::Chamfer { source, .. }
            | Self::Shell { source, .. }
            | Self::PressPull { source, .. }
            | Self::Transform { source, .. } => vec![*source],
            Self::Extrude { sketch, .. } | Self::Revolve { sketch, .. } => sketch.dependencies(),
            Self::Sweep { sketch, path, .. } => {
                let mut ids = sketch.dependencies();
                ids.extend(path.feature());
                ids
            }
            Self::Twist { sketch, path, .. } => {
                let mut ids = sketch.dependencies();
                if let TwistPath::Sketch(path) = path {
                    ids.extend(path.plane.on_face.iter().map(|a| a.feature));
                }
                ids
            }
            Self::Loft { sections } => sections.iter().flat_map(Profile::dependencies).collect(),
            Self::Sketch { sketch } => sketch.plane.on_face.iter().map(|a| a.feature).collect(),
            Self::Stored { sources, .. } => sources.clone(),
            _ => vec![],
        }
    }
    /// The sources this feature replaces among the outputs: never a sketch's face, a pattern's part or a plane's face.
    pub fn consumes(&self) -> Vec<Id> {
        match self {
            Self::Boolean { a, b, .. } => vec![*a, *b],
            Self::Fillet { source, .. }
            | Self::Chamfer { source, .. }
            | Self::Shell { source, .. }
            | Self::PressPull { source, .. }
            | Self::Transform { source, .. } => vec![*source],
            Self::Extrude { sketch, .. }
            | Self::Revolve { sketch, .. }
            | Self::Sweep { sketch, .. }
            | Self::Twist { sketch, .. } => sketch.feature().into_iter().collect(),
            Self::Loft { sections } => sections.iter().filter_map(Profile::feature).collect(),
            Self::Stored { sources, .. } => sources.clone(),
            _ => vec![],
        }
    }
    pub fn sketch_mut(&mut self) -> Option<&mut Sketch> {
        match self {
            Self::Sketch { sketch } => Some(sketch),
            Self::Extrude { sketch, .. }
            | Self::Revolve { sketch, .. }
            | Self::Sweep { sketch, .. }
            | Self::Twist { sketch, .. } => sketch.sketch_mut(),
            Self::Loft { sections } => sections.first_mut().and_then(Profile::sketch_mut),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, from = "ComponentWire")]
pub struct Component {
    pub role: ComponentRole,
    pub material: String,
    pub manufacturing: Option<Setup>,
    pub visible: bool,
    pub reference: bool,
    pub stone_id: Option<String>,
    pub bench_notes: String,
    /// Where the built part stands; `Ring` follows resizing without stretching the part.
    pub placement: Placement,
    /// How the part meets the band: beside it, united into it, or subtracted from it.
    pub attach: Attach,
    /// Whether the part is poured with the pattern or added at the bench afterwards.
    pub stage: Stage,
    /// Radius of the seam bead laid along a `Join`/`Cut` junction; 0 lays none.
    pub blend_mm: f64,
    /// Radius of the fillet a joined stored part grows out of the band with, the two united as fields
    /// ([`crate::sculpt::fillet_into`]); 0 grows none and is not written.
    #[serde(skip_serializing_if = "is_zero_mm")]
    pub fillet_into_band: f64,
    /// Whether a sand pattern stands a raised locating or drill mark where this part, left to the
    /// bench, meets the band. An engraving cut from the drawing needs none. Written only when off,
    /// and then at format 6, since an older build would stand the mark.
    #[serde(skip_serializing_if = "marked")]
    pub mark: bool,
}
fn is_zero_mm(v: &f64) -> bool {
    *v == 0.0
}
/// Whether a component keeps its bench mark: the default, which a file leaves unwritten.
fn marked(mark: &bool) -> bool {
    *mark
}
/// How a component's solid meets the band once both are built.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Attach {
    /// Kept as its own solid beside the band; what a reference stone always is.
    #[default]
    Separate,
    /// United into the band, so the pattern and the verdict see one solid.
    Join,
    /// Subtracted from the band.
    Cut,
}
/// Which manufacturing stage a component belongs to.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Part of the pattern: poured with the ring.
    #[default]
    Cast,
    /// Added after the pour, soldered on or cut in: shown finished, never in a sand pattern.
    Bench,
}
impl Component {
    /// Joined into or cut from the band; a reference stone never is.
    pub fn attaches(&self) -> bool {
        !self.reference && matches!(self.attach, Attach::Join | Attach::Cut)
    }
}
/// The component as files before format 5 wrote it, with the anchor as two loose numbers.
#[derive(Deserialize)]
#[serde(default)]
struct ComponentWire {
    role: ComponentRole,
    material: String,
    manufacturing: Option<Setup>,
    visible: bool,
    reference: bool,
    stone_id: Option<String>,
    bench_notes: String,
    placement: Placement,
    attach: Attach,
    stage: Stage,
    blend_mm: f64,
    fillet_into_band: f64,
    mark: bool,
    ring_anchor_deg: Option<f64>,
    anchor_height_mm: f64,
}
impl Default for ComponentWire {
    fn default() -> Self {
        let c = Component::default();
        Self {
            role: c.role,
            material: c.material,
            manufacturing: c.manufacturing,
            visible: c.visible,
            reference: c.reference,
            stone_id: c.stone_id,
            bench_notes: c.bench_notes,
            placement: c.placement,
            attach: c.attach,
            stage: c.stage,
            blend_mm: c.blend_mm,
            fillet_into_band: c.fillet_into_band,
            mark: c.mark,
            ring_anchor_deg: None,
            anchor_height_mm: 0.0,
        }
    }
}
impl From<ComponentWire> for Component {
    fn from(w: ComponentWire) -> Self {
        let placement = match (w.placement, w.ring_anchor_deg) {
            (Placement::Free, Some(theta)) => Placement::ring(theta, w.anchor_height_mm),
            (placement, _) => placement,
        };
        Self {
            role: w.role,
            material: w.material,
            manufacturing: w.manufacturing,
            visible: w.visible,
            reference: w.reference,
            stone_id: w.stone_id,
            bench_notes: w.bench_notes,
            placement,
            attach: w.attach,
            stage: w.stage,
            blend_mm: w.blend_mm,
            fillet_into_band: w.fillet_into_band,
            mark: w.mark,
        }
    }
}
/// Where a component stands once its feature has built it.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Placement {
    /// As built, in world millimetres.
    #[default]
    Free,
    /// Seated on the ring's outer surface: `theta_deg` round the ring, `across_mm` along the
    /// finger from the band's mid-plane, `height_mm` out along the surface normal; then the part
    /// is turned about that normal (`spin`), leaned along the ring (`tilt`) and across it (`cant`).
    Ring {
        theta_deg: f64,
        #[serde(default)]
        across_mm: f64,
        #[serde(default)]
        height_mm: f64,
        #[serde(default)]
        spin_deg: f64,
        #[serde(default)]
        tilt_deg: f64,
        #[serde(default)]
        cant_deg: f64,
        /// Drops the surface normal's part along the finger, so x runs along it and y and z lie in the plane `z = across_mm`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        level: bool,
    },
    /// In the frame part `part` was seated by: moved by `at` along its axes, then turned by `rotation_deg` about its x, y and z as tilt, cant and spin turn.
    Relative {
        part: Id,
        #[serde(default)]
        at: [f64; 3],
        #[serde(default)]
        rotation_deg: [f64; 3],
    },
    /// On a side face at `theta_deg`, `radius_mm` from the finger's axis: z along the finger out of the face, x out along the radius, then spun about z and tilted round the ring.
    Side {
        theta_deg: f64,
        radius_mm: f64,
        #[serde(default)]
        face: SideFacePick,
        #[serde(default)]
        height_mm: f64,
        #[serde(default)]
        spin_deg: f64,
        #[serde(default)]
        tilt_deg: f64,
    },
}
/// Samples in a section read for a side-face placement.
const SIDE_SECTION_STEPS: usize = 192;
/// Turn from the finger's axis within which a section's surface counts as side face, degrees.
const SIDE_FACE_TURN_DEG: f64 = 90.0 - crate::field::SIDE_FACE_MIN_DRAFT_DEG;
impl Placement {
    pub fn ring(theta_deg: f64, height_mm: f64) -> Self {
        Self::Ring {
            theta_deg,
            across_mm: 0.0,
            height_mm,
            spin_deg: 0.0,
            tilt_deg: 0.0,
            cant_deg: 0.0,
            level: false,
        }
    }
    pub fn theta_deg(&self) -> Option<f64> {
        match self {
            Self::Ring { theta_deg, .. } | Self::Side { theta_deg, .. } => Some(*theta_deg),
            Self::Free | Self::Relative { .. } => None,
        }
    }
    /// The features the placement reads: the part a relative placement stands in.
    pub fn sources(&self) -> Vec<Id> {
        match self {
            Self::Relative { part, .. } => vec![*part],
            _ => Vec::new(),
        }
    }
    /// A level ring seat, a relative placement or a side-face one, which a format-5 build places otherwise or not at all.
    pub fn is_extended(&self) -> bool {
        matches!(self, Self::Ring { level: true, .. } | Self::Relative { .. } | Self::Side { .. })
    }
    /// Refuses numbers that are not finite, a side placement off the axis, and one standing on both faces.
    pub fn validate(&self) -> Result<()> {
        match *self {
            Self::Free => {}
            Self::Ring { theta_deg, across_mm, height_mm, spin_deg, tilt_deg, cant_deg, .. } => ensure!(
                [theta_deg, across_mm, height_mm, spin_deg, tilt_deg, cant_deg].iter().all(|v| v.is_finite()),
                "Invalid ring placement"
            ),
            Self::Relative { at, rotation_deg, .. } => {
                ensure!(at.iter().chain(&rotation_deg).all(|v| v.is_finite()), "A placement relative to a part needs finite numbers")
            }
            Self::Side { theta_deg, radius_mm, face, height_mm, spin_deg, tilt_deg } => {
                ensure!([theta_deg, radius_mm, height_mm, spin_deg, tilt_deg].iter().all(|v| v.is_finite()), "Invalid side-face placement");
                ensure!(radius_mm > 0.0, "A part on a side face stands a radius out from the finger's axis, not {radius_mm} mm");
                ensure!(face != SideFacePick::Both, "A part stands on one side face: Low, High or the Wider");
            }
        }
        Ok(())
    }
    /// The rigid motion that takes the built part to where it stands.
    pub fn frame(&self, design: &RingDesign) -> Result<brep::Placement> {
        match *self {
            Self::Free => Ok(brep::Placement::IDENTITY),
            Self::Ring { theta_deg, across_mm, height_mm, spin_deg, tilt_deg, cant_deg, .. } => {
                self.validate()?;
                let a = theta_deg.to_radians();
                let r = design.inner_radius_mm() + design.profile.thickness_mm + height_mm;
                // The part's z goes radial and its x runs along the finger; the leans turn it in place first.
                let seat = nalgebra::Rotation3::from_euler_angles(0.0, std::f64::consts::FRAC_PI_2, a);
                let lean = nalgebra::Rotation3::from_euler_angles(
                    tilt_deg.to_radians(),
                    cant_deg.to_radians(),
                    spin_deg.to_radians(),
                );
                let m = seat * lean;
                let col = |i| std::array::from_fn(|j| m.matrix()[(j, i)]);
                Ok(brep::Placement {
                    x_axis: col(0),
                    y_axis: col(1),
                    z_axis: col(2),
                    origin: [r * a.cos(), r * a.sin(), across_mm],
                })
            }
            Self::Side { theta_deg, radius_mm, face, height_mm, spin_deg, tilt_deg } => {
                self.validate()?;
                let section = design.section_at(theta_deg, SIDE_SECTION_STEPS, None, None);
                let high = side_is_high(face, &section)?;
                let foot = side_on_section(&section, theta_deg, radius_mm, high).unwrap_or_else(|| {
                    let (s, c) = theta_deg.to_radians().sin_cos();
                    let z = 0.5 * design.profile.width_mm;
                    [radius_mm * c, radius_mm * s, if high { z } else { -z }]
                });
                Ok(side_seat(foot, high, theta_deg, height_mm, spin_deg, tilt_deg))
            }
            Self::Relative { part, .. } => {
                anyhow::bail!("A part placed relative to #{part} stands in the frame that part was seated by; evaluate the document to place it")
            }
        }
    }
    /// [`Placement::frame`] seated on the built surface: a ring placement's radial ray in the finger's plane at
    /// `theta_deg`, `across_mm` along the finger, meets `surface`, and the part stands `height_mm`
    /// out along the surface normal there with z along it and x along the finger; a side placement's ray
    /// runs along the finger onto its face. Without a surface, or where the ray misses, it is `frame()` bit for bit.
    pub fn frame_on(&self, design: &RingDesign, surface: Option<&Mesh>) -> Result<brep::Placement> {
        match *self {
            Self::Ring { theta_deg, across_mm, height_mm, spin_deg, tilt_deg, cant_deg, level } => {
                let Some(mesh) = surface else {
                    return self.frame(design);
                };
                self.validate()?;
                let Some((hit, normal)) = surface_hit(mesh, theta_deg, across_mm) else {
                    return self.frame(design);
                };
                match ring_seat(hit, normal, RingLean { theta_deg, across_mm, height_mm, spin_deg, tilt_deg, cant_deg, level }) {
                    Some(seat) => Ok(seat),
                    None => self.frame(design),
                }
            }
            Self::Side { theta_deg, radius_mm, face, height_mm, spin_deg, tilt_deg } => {
                let Some(mesh) = surface else {
                    return self.frame(design);
                };
                self.validate()?;
                let high = side_is_high(face, &design.section_at(theta_deg, SIDE_SECTION_STEPS, None, None))?;
                match side_hit(mesh, theta_deg, radius_mm, high) {
                    Some(foot) => Ok(side_seat(foot, high, theta_deg, height_mm, spin_deg, tilt_deg)),
                    None => self.frame(design),
                }
            }
            Self::Free | Self::Relative { .. } => self.frame(design),
        }
    }
    /// [`Placement::frame_on`], a relative placement composed on the frame `host` gives the part it stands in.
    pub fn seat_with(&self, design: &RingDesign, surface: Option<&Mesh>, host: &dyn Fn(Id) -> Option<brep::Placement>) -> Result<brep::Placement> {
        match *self {
            Self::Relative { part, at, rotation_deg } => {
                self.validate()?;
                let frame = host(part).ok_or_else(|| anyhow::anyhow!("Part #{part}, which this part stands relative to, has not built before it"))?;
                Ok(compose(&frame, &rotate_place(at, rotation_deg)?))
            }
            _ => self.frame_on(design, surface),
        }
    }
    /// A part-local point in world millimetres.
    pub fn world(&self, design: &RingDesign, p: [f64; 3]) -> Result<[f64; 3]> {
        let f = self.frame(design)?;
        Ok(std::array::from_fn(|k| f.origin[k] + f.x_axis[k] * p[0] + f.y_axis[k] * p[1] + f.z_axis[k] * p[2]))
    }
}
/// A ring placement's numbers, as [`ring_seat`] reads them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RingLean {
    pub theta_deg: f64,
    pub across_mm: f64,
    pub height_mm: f64,
    pub spin_deg: f64,
    pub tilt_deg: f64,
    pub cant_deg: f64,
    pub level: bool,
}
/// A ring seat at `hit` on a surface facing `normal`: z along it, levelled when asked, x along the finger squared to it; `None` where the normal runs along the finger.
pub(crate) fn ring_seat(hit: [f64; 3], normal: [f64; 3], p: RingLean) -> Option<brep::Placement> {
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (mut hit, mut z) = (hit, normal);
    if p.level {
        let l = normal[0].hypot(normal[1]);
        let (s, c) = p.theta_deg.to_radians().sin_cos();
        z = if l > 1e-9 { [normal[0] / l, normal[1] / l, 0.0] } else { [c, s, 0.0] };
        hit[2] = p.across_mm;
    }
    // x runs along the finger as `frame()` has it, squared up to the normal.
    let along = [0.0, 0.0, -1.0];
    let d = dot(along, z);
    let x: [f64; 3] = std::array::from_fn(|k| along[k] - z[k] * d);
    let len = crate::mesh::norm(x);
    if len < 1e-6 {
        return None;
    }
    let x = x.map(|v| v / len);
    let y = crate::mesh::cross(z, x);
    let lean = nalgebra::Rotation3::from_euler_angles(
        p.tilt_deg.to_radians(),
        p.cant_deg.to_radians(),
        p.spin_deg.to_radians(),
    );
    let l = lean.matrix();
    let col = |i: usize| -> [f64; 3] { std::array::from_fn(|k| x[k] * l[(0, i)] + y[k] * l[(1, i)] + z[k] * l[(2, i)]) };
    Some(brep::Placement {
        x_axis: col(0),
        y_axis: col(1),
        z_axis: col(2),
        origin: std::array::from_fn(|k| hit[k] + z[k] * p.height_mm),
    })
}
/// A side seat at `foot`: z along the finger out of the high or low face, x out along the radius at `theta_deg`, spun and tilted, `height_mm` off the face.
pub(crate) fn side_seat(foot: [f64; 3], high: bool, theta_deg: f64, height_mm: f64, spin_deg: f64, tilt_deg: f64) -> brep::Placement {
    let z = [0.0, 0.0, if high { 1.0 } else { -1.0 }];
    let (s, c) = theta_deg.to_radians().sin_cos();
    let x = [c, s, 0.0];
    let y = crate::mesh::cross(z, x);
    let lean = nalgebra::Rotation3::from_euler_angles(tilt_deg.to_radians(), 0.0, spin_deg.to_radians());
    let l = lean.matrix();
    let col = |i: usize| -> [f64; 3] { std::array::from_fn(|k| x[k] * l[(0, i)] + y[k] * l[(1, i)] + z[k] * l[(2, i)]) };
    brep::Placement { x_axis: col(0), y_axis: col(1), z_axis: col(2), origin: std::array::from_fn(|k| foot[k] + z[k] * height_mm) }
}
/// Whether `face` names the high (+Z) side of `section`: the wider of the two faces square to the finger, the high one on a tie.
pub(crate) fn side_is_high(face: SideFacePick, section: &crate::profile::ProfileLoop) -> Result<bool> {
    match face {
        SideFacePick::Low => Ok(false),
        SideFacePick::High => Ok(true),
        SideFacePick::Both => anyhow::bail!("A part stands on one side face: Low, High or the Wider"),
        SideFacePick::Wider => {
            let square = SIDE_FACE_TURN_DEG.to_radians().cos();
            let (mut low, mut high) = (0.0, 0.0);
            let n = section.pts.len();
            for i in 0..n {
                let (a, b) = (&section.pts[i], &section.pts[(i + 1) % n]);
                let (nr, nz) = (0.5 * (a.nr + b.nr), 0.5 * (a.nz + b.nz));
                if !(a.surface && b.surface) || nz.abs() < square * nr.hypot(nz) {
                    continue;
                }
                let length = (b.r - a.r).hypot(b.z - a.z);
                if nz > 0.0 { high += length } else { low += length }
            }
            Ok(high >= low - 1e-9)
        }
    }
}
/// Where the high or low face of `section`, the band's own at `theta_deg`, crosses `radius_mm`: its highest or lowest crossing.
pub(crate) fn side_on_section(section: &crate::profile::ProfileLoop, theta_deg: f64, radius_mm: f64, high: bool) -> Option<[f64; 3]> {
    let n = section.pts.len();
    let mut best: Option<f64> = None;
    for i in 0..n {
        let (a, b) = (&section.pts[i], &section.pts[(i + 1) % n]);
        if (a.r - radius_mm) * (b.r - radius_mm) > 0.0 || (b.r - a.r).abs() < 1e-12 {
            continue;
        }
        let t = ((radius_mm - a.r) / (b.r - a.r)).clamp(0.0, 1.0);
        let z = a.z + (b.z - a.z) * t;
        if best.is_none_or(|w| if high { z > w } else { z < w }) {
            best = Some(z);
        }
    }
    let (s, c) = theta_deg.to_radians().sin_cos();
    best.map(|z| [radius_mm * c, radius_mm * s, z])
}
/// Where a ray along the finger at `theta_deg`, `radius_mm` out, first meets the surface from above the high face or below the low one.
pub fn side_hit(mesh: &Mesh, theta_deg: f64, radius_mm: f64, high: bool) -> Option<[f64; 3]> {
    let (lo, hi) = mesh.bounds()?;
    let up = if high { 1.0 } else { -1.0 };
    let far = f64::from(if high { hi.2 } else { lo.2 }) + up;
    let (sin, cos) = theta_deg.to_radians().sin_cos();
    let direction = [0.0, 0.0, -up as f32];
    // A ray along a swept vertex line can slip between its faces, so the later tries step off it.
    for (dr, side) in [(0.0, 0.0), (1e-4, 0.0), (-1e-4, 0.0), (0.0, 1e-4), (1e-3, -1e-3)] {
        let r = radius_mm + dr;
        let origin = [(r * cos - side * sin) as f32, (r * sin + side * cos) as f32, far as f32];
        let Some((face, p)) = crate::interaction::picking::raycast(mesh, origin, direction) else {
            continue;
        };
        let (a, b, c) = mesh.triangle(&mesh.faces[face])?;
        let facet = crate::mesh::cross(crate::mesh::sub(b, a), crate::mesh::sub(c, a));
        if facet[2] * up <= 0.0 {
            continue;
        }
        let p = p.map(f64::from);
        return Some([radius_mm * cos, radius_mm * sin, p[2]]);
    }
    None
}
/// A stone's seat on a planar face of the part its builder's `on` names: offsets along [`FaceSeat::axes`], girdle height off it, spin about its normal.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FaceSeat {
    pub face: FaceRef,
    #[serde(default)]
    pub u_mm: f64,
    #[serde(default)]
    pub v_mm: f64,
    #[serde(default)]
    pub height_mm: f64,
    #[serde(default)]
    pub spin_deg: f64,
}
impl FaceSeat {
    /// The key a stone builder's parameters carry its seat under.
    pub const KEY: &'static str = "seat";
    /// The seat a stone builder's parameters carry, if any; refused when it does not read or its numbers are not finite.
    pub fn of(params: &serde_json::Value) -> Result<Option<Self>> {
        let Some(v) = params.get(Self::KEY).filter(|v| !v.is_null()) else { return Ok(None) };
        let seat: Self = serde_json::from_value(v.clone()).context("Stone seat: expected a face and four numbers")?;
        ensure!(
            [seat.u_mm, seat.v_mm, seat.height_mm, seat.spin_deg].iter().all(|v| v.is_finite() && v.abs() < 1000.0),
            "Stone seat: a seat on a face needs finite numbers"
        );
        Ok(Some(seat))
    }
    /// `params` with this seat written in.
    pub fn write(&self, params: &mut serde_json::Value) {
        if !params.is_object() {
            *params = serde_json::json!({});
        }
        if let (Some(map), Ok(v)) = (params.as_object_mut(), serde_json::to_value(self)) {
            map.insert(Self::KEY.into(), v);
        }
    }
    /// Along and across `face` of a part seated by `part`: the part's axis lying most nearly on the face, flattened, and the normal crossed with it.
    pub fn axes(face: &crate::sketch::FaceFrame, part: &brep::Placement) -> [[f64; 3]; 2] {
        let n = face.normal;
        let mut best: Option<(f64, [f64; 3])> = None;
        for axis in [part.x_axis, part.y_axis, part.z_axis] {
            let d = (0..3).map(|k| axis[k] * n[k]).sum::<f64>();
            let flat: [f64; 3] = std::array::from_fn(|k| axis[k] - n[k] * d);
            let len = crate::mesh::norm(flat);
            if best.is_none_or(|(b, _)| len > b + 1e-6) {
                best = Some((len, flat));
            }
        }
        let x = best.filter(|(len, _)| *len > 1e-6).map_or(face.x, |(len, v)| v.map(|c| c / len));
        [x, crate::mesh::cross(n, x)]
    }
    /// The frame a part stands by on `face` of a part seated by `part`: z along the normal from its centroid, x turned `spin_deg` from the first axis.
    pub fn frame(&self, face: &crate::sketch::FaceFrame, part: &brep::Placement) -> brep::Placement {
        let [along, across] = Self::axes(face, part);
        let (s, c) = self.spin_deg.to_radians().sin_cos();
        let x: [f64; 3] = std::array::from_fn(|k| along[k] * c + across[k] * s);
        let y: [f64; 3] = std::array::from_fn(|k| across[k] * c - along[k] * s);
        let foot = self.foot(face, part);
        let origin = std::array::from_fn(|k| foot[k] + face.normal[k] * self.height_mm);
        brep::Placement { x_axis: x, y_axis: y, z_axis: face.normal, origin }
    }
    /// Where the seat meets `face` of a part seated by `part`, under the girdle's centre, in the world.
    pub fn foot(&self, face: &crate::sketch::FaceFrame, part: &brep::Placement) -> [f64; 3] {
        let [along, across] = Self::axes(face, part);
        std::array::from_fn(|k| face.origin[k] + along[k] * self.u_mm + across[k] * self.v_mm)
    }
    /// The seat's face on part `c` as built, found again by signature: its own frame, centroid and outward normal.
    pub fn face_of(&self, c: &EvaluatedComponent) -> Result<crate::sketch::FaceFrame> {
        let who = format!("#{} {}", c.id, c.name);
        if let Some(m) = &c.made {
            anyhow::bail!("A stone sits on a kernel part's planar face; {who} is {}", Value::mesh_words(m));
        }
        seat_face(&c.body, &c.frame, &self.face, &who, &mut Vec::new())
    }
    /// A seat on planar face `face` of part `c` where `at` projects onto it (its centroid without one), `height_mm` off it, signed in the part's frame.
    pub fn on(c: &EvaluatedComponent, face: u32, at: Option<[f64; 3]>, height_mm: f64) -> Result<Self> {
        let body = match &c.made {
            Some(m) => anyhow::bail!("A stone sits on a kernel part's planar face; #{} {} is {}", c.id, c.name, Value::mesh_words(m)),
            None => &c.body,
        };
        let who = format!("#{} {}", c.id, c.name);
        let key = body.faces.iter().nth(face as usize).map(|(k, _)| k).ok_or_else(|| anyhow::anyhow!("{who} has no face {face}"))?;
        let frame = planar_face_frame(body, key, face as usize, &who)?;
        let [along, across] = Self::axes(&frame, &c.frame);
        let (u_mm, v_mm) = at.map_or((0.0, 0.0), |p| {
            let d: [f64; 3] = std::array::from_fn(|k| p[k] - frame.origin[k]);
            let on = |axis: [f64; 3]| (0..3).map(|k| d[k] * axis[k]).sum::<f64>();
            (on(along), on(across))
        });
        Ok(Self { face: FaceRef::signed(body, face as usize, &c.frame), u_mm, v_mm, height_mm, spin_deg: 0.0 })
    }
}
/// The own frame of face `key` of `body`, face `ordinal` of part `who`, refused by name when it is not planar.
fn planar_face_frame(body: &Body, key: brep::FaceKey, ordinal: usize, who: &str) -> Result<crate::sketch::FaceFrame> {
    let kind = SurfaceKind::of(body.faces.get(key).and_then(|f| body.surfaces.get(f.surface)));
    ensure!(
        kind == SurfaceKind::Plane,
        "Face {ordinal} of {who} is a {} face; a stone sits on a planar one",
        format!("{kind:?}").to_lowercase()
    );
    let profile = brep::planar_face_profile(body, key).ok_or_else(|| anyhow::anyhow!("Face {ordinal} of {who} has no boundary the kernel can read"))?;
    crate::sketch::FaceFrame::of(&profile).with_context(|| format!("Face {ordinal} of {who}"))
}
/// Face `face` of part `who`, its `body` seated by `frame`, found again by signature and read as a plane: its own frame.
fn seat_face(body: &Body, frame: &brep::Placement, face: &FaceRef, who: &str, notes: &mut Vec<String>) -> Result<crate::sketch::FaceFrame> {
    let key = resolve_face(body, face, frame, notes).with_context(|| format!("The face the stone stands on, of {who}"))?;
    let ordinal = body.faces.iter().position(|(k, _)| k == key).unwrap_or(face.ordinal);
    planar_face_frame(body, key, ordinal, who)
}
/// The face a stone on `seat` of part `on` stands on, as built, and the frame that part was seated by.
fn stood_face(
    seat: &FaceSeat,
    on: Id,
    values: &BTreeMap<Id, Value>,
    frames: &BTreeMap<Id, brep::Placement>,
    who: &dyn Fn(Id) -> String,
    notes: &mut Vec<String>,
) -> Result<(crate::sketch::FaceFrame, brep::Placement)> {
    let body = match values.get(&on) {
        Some(Value::Brep(body)) => body,
        Some(Value::Mesh(m)) => anyhow::bail!("A stone sits on a kernel part's planar face; {} is {}", who(on), Value::mesh_words(m)),
        None => anyhow::bail!("Source feature #{on} is unavailable or suppressed"),
    };
    let frame = frames.get(&on).copied().unwrap_or(brep::Placement::IDENTITY);
    Ok((seat_face(body, &frame, &seat.face, &who(on), notes)?, frame))
}
/// The frame a stone standing on `seat` of part `on` takes from that part as built, its face found again by signature.
fn face_seat_frame(
    seat: &FaceSeat,
    on: Id,
    values: &BTreeMap<Id, Value>,
    frames: &BTreeMap<Id, brep::Placement>,
    who: &dyn Fn(Id) -> String,
    notes: &mut Vec<String>,
) -> Result<brep::Placement> {
    let (face, frame) = stood_face(seat, on, values, frames, who, notes)?;
    Ok(seat.frame(&face, &frame))
}
/// The stone standing on a part's face that `id` is, or is built round through its `on`: the stone, the part and its seat.
pub fn face_stone(doc: &Document, id: Id) -> Option<(Id, Id, FaceSeat)> {
    let mut at = id;
    for _ in 0..32 {
        let f = doc.feature(at)?;
        at = match &f.operation {
            Operation::Builder { key, on: Some(part), params } if key == builders::STONE => {
                return FaceSeat::of(params).ok().flatten().map(|seat| (f.id, *part, seat));
            }
            Operation::Builder { on: Some(stone), .. } => *stone,
            Operation::Fillet { source, .. } | Operation::Chamfer { source, .. } | Operation::Shell { source, .. } | Operation::PressPull { source, .. } => *source,
            _ => return None,
        };
    }
    None
}
/// A reference stone feature for `gem` standing on `seat`, a planar face of part `on`.
pub fn stone_on_face(id: Id, gem: crate::gem::Gem, on: Id, seat: &FaceSeat) -> Feature {
    let mut f = builders::stone_feature(id, gem, Placement::Free);
    if let Operation::Builder { on: stands, params, .. } = &mut f.operation {
        *stands = Some(on);
        seat.write(params);
    }
    f
}
#[cfg(test)]
mod placement_tests {
    use super::*;
    use crate::gem::{Gem, GemCut};

    const PLATE: Id = 2;
    const STONE: Id = 3;

    fn params() -> BuildParams {
        BuildParams { theta_steps: 256, profile_steps: 128, refine: None, ..BuildParams::default() }
    }
    fn gem() -> Gem {
        Gem::calibrated(GemCut::Round, 3.0)
    }
    /// The Court band with a plate of `size` joined at `theta`, and whatever else `more` adds.
    fn plated(size: [f64; 3], theta: f64, more: Vec<Feature>) -> RingDesign {
        let mut d = crate::templates::all().iter().find(|t| t.name == "Court band").unwrap().design();
        let mut doc = Document::default();
        doc.append(Feature { id: 1, name: "Procedural shank".into(), enabled: true, operation: Operation::Band, component: Component::default() }).unwrap();
        let component = Component { attach: Attach::Join, placement: Placement::ring(theta, 0.0), ..Component::default() };
        doc.append(Feature { id: PLATE, name: "Plate".into(), enabled: true, operation: Operation::Box { size }, component }).unwrap();
        for f in more {
            doc.append(f).unwrap();
        }
        d.cad = Some(doc);
        d
    }
    fn built(d: &RingDesign) -> crate::mesh::BuildResult {
        crate::mesh::try_build(d, &AlphaLibrary::builtin(), params()).unwrap()
    }
    fn part(b: &crate::mesh::BuildResult, id: Id) -> EvaluatedComponent {
        b.parts.evaluated.as_ref().unwrap().components.iter().find(|c| c.id == id).unwrap_or_else(|| panic!("#{id}: {:?}", b.parts.notes)).clone()
    }
    /// The plate's face whose outward normal points furthest from the finger's axis.
    fn top(plate: &EvaluatedComponent) -> u32 {
        let out = |f: u32| {
            let key = plate.body.faces.iter().nth(f as usize).unwrap().0;
            planar_face_frame(&plate.body, key, f as usize, "plate").map_or(f64::MIN, |fr| {
                let r = fr.origin[0].hypot(fr.origin[1]);
                (fr.normal[0] * fr.origin[0] + fr.normal[1] * fr.origin[1]) / r
            })
        };
        (0..plate.body.faces.len() as u32).max_by(|a, b| out(*a).total_cmp(&out(*b))).unwrap()
    }
    fn gap(a: [f64; 3], b: [f64; 3]) -> f64 {
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt()
    }

    #[test]
    fn a_stone_on_a_plates_top_rides_the_plate_when_it_moves_or_grows() {
        let size = [4.0, 6.0, 2.0];
        let bare = built(&plated(size, 90.0, vec![]));
        let plate = part(&bare, PLATE);
        let face = top(&plate);
        let h = builders::stand_off_mm("claw4", gem());
        // Seated 0.4 mm round the ring from the face's centre, its girdle the claws' stand-off over it.
        let key = plate.body.faces.iter().nth(face as usize).unwrap().0;
        let own = planar_face_frame(&plate.body, key, face as usize, "plate").unwrap();
        let [_, round] = FaceSeat::axes(&own, &plate.frame);
        let at: [f64; 3] = std::array::from_fn(|k| own.origin[k] + round[k] * 0.4);
        let seat = FaceSeat::on(&plate, face, Some(at), h).unwrap();
        assert!(seat.face.signature.is_some() && seat.u_mm.abs() < 1e-9 && (seat.v_mm - 0.4).abs() < 1e-9, "{seat:?}");
        let stone = stone_on_face(STONE, gem(), PLATE, &seat);
        assert_eq!(stone.operation.sources(), vec![PLATE], "the plate is the stone's source, so the funnel and the cache see it");
        let on = |size, theta| {
            let b = built(&plated(size, theta, vec![stone.clone()]));
            assert!(b.report.validation.watertight && b.parts.notes.is_empty(), "{:?} {:?}", b.report.validation, b.parts.notes);
            assert_eq!((b.parts.joined, b.parts.references), (1, 1));
            (part(&b, STONE), part(&b, PLATE))
        };
        let (s0, p0) = on(size, 90.0);
        let face0 = planar_face_frame(&p0.body, key, face as usize, "plate").unwrap();
        let [_, round0] = FaceSeat::axes(&face0, &p0.frame);
        let expect: [f64; 3] = std::array::from_fn(|k| face0.origin[k] + round0[k] * 0.4 + face0.normal[k] * h);
        assert!(gap(s0.frame.origin, expect) < 1e-9, "{:?} against {expect:?}", s0.frame.origin);
        assert!(gap(s0.frame.z_axis, face0.normal) < 1e-12, "the stone's table faces along the face's normal");
        assert_eq!(s0.made.as_ref().and_then(|m| m.seat).map(|s| s.surface_z), Some(-h), "the metal under the girdle is the face");
        // The plate moved 25° round the ring carries the stone with it.
        let (s1, _) = on(size, 65.0);
        let turn = |p: [f64; 3], deg: f64| {
            let (s, c) = deg.to_radians().sin_cos();
            [p[0] * c - p[1] * s, p[0] * s + p[1] * c, p[2]]
        };
        // Measured 0.00055 mm: the swept band's facets at the two angles.
        let rode = gap(s1.frame.origin, turn(s0.frame.origin, -25.0));
        assert!(rode < 2e-3, "{rode:.5} mm off the plate's own turn");
        // The plate grown a millimetre about its centre lifts its top, and the stone, half of it.
        let (s2, _) = on([4.0, 6.0, 3.0], 90.0);
        let lift: [f64; 3] = std::array::from_fn(|k| s2.frame.origin[k] - s0.frame.origin[k]);
        assert!(gap(lift, face0.normal.map(|v| v * 0.5)) < 1e-9, "{lift:?}");
        // Grown across the band past its length, the face's longest edge turns a quarter; the stone keeps its bearing and its place.
        let (s3, p3) = on([6.5, 6.0, 2.0], 90.0);
        let face3 = planar_face_frame(&p3.body, key, face as usize, "plate").unwrap();
        let swing = (0..3).map(|k| face3.x[k] * face0.x[k]).sum::<f64>();
        assert!(swing.abs() < 1e-9, "the longest edge ran round the ring and now runs across it: {swing}");
        assert!(gap(s3.frame.x_axis, s0.frame.x_axis) < 1e-9 && gap(s3.frame.origin, s0.frame.origin) < 1e-9, "{:?} against {:?}", s3.frame, s0.frame);
    }

    #[test]
    fn claws_round_a_stone_on_a_plate_stand_on_the_plate_not_the_band_under_it() {
        let size = [4.0, 6.0, 2.0];
        let plate = part(&built(&plated(size, 90.0, vec![])), PLATE);
        let h = builders::stand_off_mm("claw4", gem());
        let seat = FaceSeat::on(&plate, top(&plate), None, h).unwrap();
        let mut next = 4;
        let settings = builders::setting_features("claw4", STONE, gem(), false, &mut || {
            next += 1;
            next - 1
        })
        .unwrap();
        let mut more = vec![stone_on_face(STONE, gem(), PLATE, &seat)];
        more.extend(settings);
        let b = built(&plated(size, 90.0, more));
        assert!(b.report.validation.watertight, "{:?} {:?}", b.report.validation, b.parts.notes);
        assert_eq!((b.parts.joined, b.parts.cut, b.parts.references), (2, 1, 1), "{:?}", b.parts.notes);
        let (stone, head) = (part(&b, STONE), part(&b, 4));
        assert_eq!(head.frame, stone.frame, "the head stands in its stone's frame");
        let f = stone.frame;
        let low = head.trace.positions.iter().map(|p| (0..3).map(|k| (p[k] - f.origin[k]) * f.z_axis[k]).sum::<f64>()).fold(f64::MAX, f64::min);
        // The feet end 0.90 mm into the plate; read off the band alone they ran through it to 1.70.
        assert!((low + h + 0.90).abs() < 0.02, "the claws end {low:.3} mm under the girdle, over a plate top at {:.3}", -h);
    }

    #[test]
    fn a_ray_down_a_swept_meridian_lands_on_the_near_surface_not_across_the_finger_hole() {
        // Size 9 on a 256-step sweep: the ray at 90° slipped through the crest seam onto the far side's bore.
        let mut d = examples::design("claw-solitaire").unwrap();
        d.size = crate::sizing::RingSize(9.0);
        let params = BuildParams { theta_steps: 256, profile_steps: 128, refine: None, ..d.build };
        let lib = AlphaLibrary::builtin();
        let band = crate::mesh::try_build(&crate::castability::casting_pattern(&d, &lib).0, &lib, params).unwrap().band.unwrap();
        // The pattern's own band carries the bench bur's drill mark at 90°, so the crest there stands proud.
        let (crest, mark) = (d.inner_radius_mm() + d.profile.thickness_mm, 0.3);
        for theta in [0.0, 90.0, 180.0, 270.0] {
            let (hit, n) = surface_hit(&band, theta, 0.0).unwrap();
            let (s, c) = f64::to_radians(theta).sin_cos();
            let along = hit[0] * c + hit[1] * s;
            assert!(along > crest - 0.01 && along < crest + mark && n[0] * c + n[1] * s > 0.98, "{theta}°: {hit:?} {n:?} against a crest at {crest:.4}");
        }
    }

    #[test]
    fn a_stone_asks_for_a_planar_face_and_a_free_placement_by_name() {
        let plate = part(&built(&plated([4.0, 6.0, 2.0], 90.0, vec![])), PLATE);
        let mut d = plated([4.0, 6.0, 2.0], 90.0, vec![]);
        let post = Feature { id: 4, name: "Post".into(), enabled: true, operation: Operation::Cylinder { radius_mm: 1.0, height_mm: 2.0 }, component: Component { placement: Placement::ring(200.0, 0.5), attach: Attach::Join, ..Component::default() } };
        d.cad.as_mut().unwrap().append(post).unwrap();
        let cylinder = part(&built(&d), 4);
        let side = (0..cylinder.body.faces.len() as u32).find(|f| cylinder.trace.face_kind[*f as usize] == SurfaceKind::Cylinder).unwrap();
        let refused = FaceSeat::on(&cylinder, side, None, 1.0).unwrap_err().to_string();
        assert_eq!(refused, format!("Face {side} of #4 Post is a cylinder face; a stone sits on a planar one"));
        let seat = FaceSeat::on(&plate, top(&plate), None, 1.0).unwrap();
        let mut stone = stone_on_face(STONE, gem(), PLATE, &seat);
        stone.component.placement = Placement::ring(90.0, 1.0);
        let e = evaluate(&plated([4.0, 6.0, 2.0], 90.0, vec![stone]), &AlphaLibrary::builtin(), params()).unwrap();
        assert_eq!(e.first_error().unwrap(), "Feature #3 — Round 3 mm: A stone on a face of #2 Plate stands where that face is; its placement stays free");
        // A seat reads back from the parameters it was written into, and a malformed one is refused.
        let mut params = builders::stone_params(gem());
        seat.write(&mut params);
        assert_eq!(FaceSeat::of(&params).unwrap(), Some(seat));
        params[FaceSeat::KEY]["u_mm"] = serde_json::json!(f64::NAN.to_string());
        assert!(FaceSeat::of(&params).is_err());
    }

    #[test]
    fn a_bare_seat_is_signed_at_commit_in_the_frame_its_part_was_seated_by() {
        let b = built(&plated([4.0, 6.0, 2.0], 90.0, vec![]));
        let plate = part(&b, PLATE);
        let signed = FaceSeat::on(&plate, top(&plate), None, 1.0).unwrap();
        let bare = FaceSeat { face: FaceRef::bare(signed.face.ordinal), ..signed.clone() };
        let mut op = stone_on_face(STONE, gem(), PLATE, &bare).operation;
        let e = b.parts.evaluated.as_ref().unwrap();
        assert_eq!(sign_refs(&mut op, e), 1);
        let Operation::Builder { params, .. } = &op else { unreachable!() };
        assert_eq!(FaceSeat::of(params).unwrap(), Some(signed));
        assert_eq!(sign_refs(&mut op, e), 0, "a signed seat is left as it is");
    }
}
/// Where a radial ray in the finger's plane at `theta_deg`, `z = across_mm`, first meets the
/// surface from outside, with the smooth outward normal there (the face's own when the mesh
/// carries no vertex normals). A ray exactly on the crest loop slips between the faces that
/// share it and lands on the bore beyond, so it runs a tenth of a micron off the plane first
/// and a hit on a face turned away from it is a miss.
pub fn surface_hit(mesh: &Mesh, theta_deg: f64, across_mm: f64) -> Option<([f64; 3], [f64; 3])> {
    let (lo, hi) = mesh.bounds()?;
    // Past every vertex's radius: at 45° a ring reaches further than either axis extent.
    let far = (lo.0.abs().max(hi.0.abs()) as f64).hypot(lo.1.abs().max(hi.1.abs()) as f64) + 1.0;
    let (sin, cos) = theta_deg.to_radians().sin_cos();
    let direction = [(-cos) as f32, (-sin) as f32, 0.0];
    // Rays along a swept meridian can slip between its faces, so the last tries step off it sideways.
    for (dz, side) in [(1e-4, 0.0), (-1e-4, 0.0), (0.0, 0.0), (1e-3, 0.0), (-1e-3, 0.0), (1e-4, 1e-4), (-1e-4, -1e-4), (1e-3, -1e-3)] {
        let origin = [(far * cos - side * sin) as f32, (far * sin + side * cos) as f32, (across_mm + dz) as f32];
        let Some((face, p)) = crate::interaction::picking::raycast(mesh, origin, direction) else {
            continue;
        };
        let f = mesh.faces[face];
        let (a, b, c) = mesh.triangle(&f)?;
        let facet = crate::mesh::cross(crate::mesh::sub(b, a), crate::mesh::sub(c, a));
        if facet[0] * cos + facet[1] * sin <= 0.0 {
            continue;
        }
        let p = p.map(f64::from);
        // A hit past the finger's axis came through the surface at theta, not onto it.
        if p[0] * cos + p[1] * sin <= 0.0 {
            continue;
        }
        let mut n = facet;
        if mesh.normals.len() == mesh.vertices.len() {
            // Barycentric weights of the hit in its triangle.
            let (v0, v1, v2) = (crate::mesh::sub(b, a), crate::mesh::sub(c, a), crate::mesh::sub(p, a));
            let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
            let (d00, d01, d11, d20, d21) = (dot(v0, v0), dot(v0, v1), dot(v1, v1), dot(v2, v0), dot(v2, v1));
            let denom = d00 * d11 - d01 * d01;
            if denom.abs() > 1e-18 {
                let wb = ((d11 * d20 - d01 * d21) / denom).clamp(0.0, 1.0);
                let wc = ((d00 * d21 - d01 * d20) / denom).clamp(0.0, 1.0);
                let wa = (1.0 - wb - wc).clamp(0.0, 1.0);
                let at = |i: u32| { let v = mesh.normals[i as usize]; [v.0 as f64, v.1 as f64, v.2 as f64] };
                let (na, nb, nc) = (at(f[0]), at(f[1]), at(f[2]));
                let smooth: [f64; 3] = std::array::from_fn(|k| wa * na[k] + wb * nb[k] + wc * nc[k]);
                if crate::mesh::norm(smooth) > 1e-6 {
                    n = smooth;
                }
            }
        }
        let len = crate::mesh::norm(n);
        if len < 1e-12 {
            continue;
        }
        let mut n = n.map(|v| v / len);
        // Outward is toward the ray's origin.
        if n[0] * cos + n[1] * sin < 0.0 {
            n = n.map(|v| -v);
        }
        return Some((p, n));
    }
    None
}
/// A world point or direction taken back into a placed part's own frame.
fn unplace(f: &brep::Placement, p: [f64; 3], point: bool) -> [f64; 3] {
    let d: [f64; 3] = if point { std::array::from_fn(|k| p[k] - f.origin[k]) } else { p };
    let dot = |axis: [f64; 3]| axis.iter().zip(d).map(|(a, b)| a * b).sum::<f64>();
    [dot(f.x_axis), dot(f.y_axis), dot(f.z_axis)]
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceKind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    Freeform,
}
impl SurfaceKind {
    fn of(surface: Option<&brep::Surface>) -> Self {
        match surface {
            Some(brep::Surface::Plane(_)) => Self::Plane,
            Some(brep::Surface::Cylinder(_)) => Self::Cylinder,
            Some(brep::Surface::Cone(_)) => Self::Cone,
            Some(brep::Surface::Sphere(_)) => Self::Sphere,
            Some(brep::Surface::Torus(_)) => Self::Torus,
            _ => Self::Freeform,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CurveKind {
    Line,
    Circle,
    Ellipse,
    Spline,
    Freeform,
}
/// What an edge was when it was picked, in its part's own frame: enough to notice the source
/// changing underneath a fillet, and to find the edge again when only its ordinal moved.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct EdgeSignature {
    pub faces: [SurfaceKind; 2],
    pub curve: CurveKind,
    pub direction: [f64; 3],
    pub midpoint: [f64; 3],
}
impl EdgeSignature {
    /// The same edge, allowing a resize or a draft to turn it a little.
    pub fn matches(&self, other: &Self) -> bool {
        self.faces == other.faces && self.curve == other.curve && self.alignment(other) >= 0.9
    }
    fn alignment(&self, other: &Self) -> f64 {
        self.direction.iter().zip(other.direction).map(|(a, b)| a * b).sum::<f64>().abs()
    }
    fn drift(&self, other: &Self) -> f64 {
        self.midpoint.iter().zip(other.midpoint).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt()
    }
    pub fn describe(&self) -> String {
        format!("{:?} between {:?} and {:?}", self.curve, self.faces[0], self.faces[1]).to_lowercase()
    }
}
/// What a face was when it was picked, in its part's own frame.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FaceSignature {
    pub kind: SurfaceKind,
    pub normal: [f64; 3],
    pub centre: [f64; 3],
}
impl FaceSignature {
    pub fn matches(&self, other: &Self) -> bool {
        self.kind == other.kind && self.alignment(other) >= 0.9
    }
    fn alignment(&self, other: &Self) -> f64 {
        self.normal.iter().zip(other.normal).map(|(a, b)| a * b).sum::<f64>().abs()
    }
    fn drift(&self, other: &Self) -> f64 {
        self.centre.iter().zip(other.centre).map(|(a, b)| (a - b).powi(2)).sum::<f64>().sqrt()
    }
}
/// One edge of a source body: its ordinal in the body's iteration order, and what stood there
/// when it was picked. A bare number in a file is an unsigned ordinal, as format 4 wrote them.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(from = "EdgeRefWire")]
pub struct EdgeRef {
    pub ordinal: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<EdgeSignature>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum EdgeRefWire {
    Ordinal(usize),
    Full {
        ordinal: usize,
        #[serde(default)]
        signature: Option<EdgeSignature>,
    },
}
impl From<EdgeRefWire> for EdgeRef {
    fn from(w: EdgeRefWire) -> Self {
        match w {
            EdgeRefWire::Ordinal(ordinal) => Self { ordinal, signature: None },
            EdgeRefWire::Full { ordinal, signature } => Self { ordinal, signature },
        }
    }
}
impl EdgeRef {
    pub fn bare(ordinal: usize) -> Self {
        Self { ordinal, signature: None }
    }
    /// A reference that remembers the edge it points at, taken in the part's own frame.
    pub fn signed(body: &Body, ordinal: usize, frame: &brep::Placement) -> Self {
        Self { ordinal, signature: edge_signature(body, ordinal, frame) }
    }
}
/// One face of a source body, referenced like an edge.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(from = "FaceRefWire")]
pub struct FaceRef {
    pub ordinal: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<FaceSignature>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum FaceRefWire {
    Ordinal(usize),
    Full {
        ordinal: usize,
        #[serde(default)]
        signature: Option<FaceSignature>,
    },
}
impl From<FaceRefWire> for FaceRef {
    fn from(w: FaceRefWire) -> Self {
        match w {
            FaceRefWire::Ordinal(ordinal) => Self { ordinal, signature: None },
            FaceRefWire::Full { ordinal, signature } => Self { ordinal, signature },
        }
    }
}
impl FaceRef {
    pub fn bare(ordinal: usize) -> Self {
        Self { ordinal, signature: None }
    }
    pub fn signed(body: &Body, ordinal: usize, frame: &brep::Placement) -> Self {
        Self { ordinal, signature: face_signature(body, ordinal, frame) }
    }
}
/// Which of the body's edges, in order, are seams: every coedge of one bounds the same face, where a periodic surface closes on itself.
pub fn seams(body: &Body) -> Vec<bool> {
    body.edges
        .iter()
        .map(|(_, edge)| {
            let mut faces = edge.coedges.iter().filter_map(|c| body.coedges.get(*c)).filter_map(|c| body.loops.get(c.owner)).map(|l| l.owner);
            let Some(first) = faces.next() else { return false };
            let rest: Vec<_> = faces.collect();
            !rest.is_empty() && rest.iter().all(|f| *f == first)
        })
        .collect()
}
/// The signature of the edge at `ordinal`, with its geometry taken back through `frame`.
pub fn edge_signature(body: &Body, ordinal: usize, frame: &brep::Placement) -> Option<EdgeSignature> {
    let (key, edge) = body.edges.iter().nth(ordinal)?;
    let mut faces: Vec<SurfaceKind> = edge
        .coedges
        .iter()
        .filter_map(|c| body.coedges.get(*c))
        .filter_map(|c| body.loops.get(c.owner))
        .filter_map(|l| body.faces.get(l.owner))
        .map(|f| SurfaceKind::of(body.surfaces.get(f.surface)))
        .collect();
    faces.sort();
    faces.resize(2, SurfaceKind::Freeform);
    let curve = match body.curves.get(edge.curve)? {
        brep::Curve3::Line(_) => CurveKind::Line,
        brep::Curve3::Circle(_) => CurveKind::Circle,
        brep::Curve3::Ellipse(_) => CurveKind::Ellipse,
        brep::Curve3::PlanarSpline { .. } => CurveKind::Spline,
        brep::Curve3::Nurbs(_) => CurveKind::Freeform,
    };
    let (a, b) = body.edge_endpoints(key)?;
    let (a, b) = (unplace(frame, a, true), unplace(frame, b, true));
    let d: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
    let len = crate::mesh::norm(d);
    // A closed edge has no chord; its direction is the plane it lies in.
    let direction = if len > 1e-9 {
        d.map(|v| v / len)
    } else {
        let n = body.curves.get(edge.curve).and_then(|c| match c {
            brep::Curve3::Circle(c) => c.plane.normal(),
            brep::Curve3::Ellipse(e) => e.plane.normal(),
            _ => None,
        })?;
        unplace(frame, n, false)
    };
    Some(EdgeSignature {
        faces: [faces[0], faces[1]],
        curve,
        direction,
        midpoint: std::array::from_fn(|k| (a[k] + b[k]) * 0.5),
    })
}
/// The signature of the face at `ordinal`: its surface kind, and its normal and centre at the
/// mean of its boundary vertices, taken back through `frame`.
pub fn face_signature(body: &Body, ordinal: usize, frame: &brep::Placement) -> Option<FaceSignature> {
    let (key, face) = body.faces.iter().nth(ordinal)?;
    let surface = body.surfaces.get(face.surface)?;
    let points: Vec<[f64; 3]> = body
        .face_coedges(key)
        .into_iter()
        .filter_map(|c| body.coedge_vertices(c))
        .filter_map(|(v, _)| body.vertices.get(v))
        .map(|v| v.point)
        .collect();
    if points.is_empty() {
        return None;
    }
    let n = points.len() as f64;
    let centre: [f64; 3] = std::array::from_fn(|k| points.iter().map(|p| p[k]).sum::<f64>() / n);
    let (u, v) = surface.parameters_at(centre).unwrap_or((0.0, 0.0));
    let mut normal = surface.normal_at(u, v)?;
    if !face.forward {
        normal = normal.map(|v| -v);
    }
    Some(FaceSignature {
        kind: SurfaceKind::of(Some(surface)),
        normal: unplace(frame, normal, false),
        centre: unplace(frame, centre, true),
    })
}
/// The edge a reference names now: its ordinal when the signature still holds, else the edge
/// whose signature matches best, else an error that says what was expected.
fn resolve_edge(body: &Body, r: &EdgeRef, frame: &brep::Placement, notes: &mut Vec<String>) -> Result<brep::EdgeKey> {
    let keys: Vec<_> = body.edges.iter().map(|(k, _)| k).collect();
    let at = |i: usize| {
        keys.get(i).copied().ok_or_else(|| {
            anyhow::anyhow!("Edge {i} is unavailable; reselect after changing the source")
        })
    };
    let Some(expected) = &r.signature else {
        return at(r.ordinal);
    };
    if edge_signature(body, r.ordinal, frame).is_some_and(|now| expected.matches(&now)) {
        return at(r.ordinal);
    }
    let best = (0..keys.len())
        .filter_map(|i| edge_signature(body, i, frame).map(|s| (i, s)))
        .filter(|(_, s)| expected.matches(s))
        .min_by(|a, b| expected.drift(&a.1).total_cmp(&expected.drift(&b.1)));
    match best {
        Some((i, _)) => {
            notes.push(format!("Edge {} is now edge {i}; the source changed underneath and the same edge was found again", r.ordinal));
            at(i)
        }
        None => anyhow::bail!(
            "Edge {} is no longer a {}; the source changed underneath, pick it again",
            r.ordinal,
            expected.describe()
        ),
    }
}
fn resolve_face(body: &Body, r: &FaceRef, frame: &brep::Placement, notes: &mut Vec<String>) -> Result<brep::FaceKey> {
    let keys: Vec<_> = body.faces.iter().map(|(k, _)| k).collect();
    let at = |i: usize| {
        keys.get(i).copied().ok_or_else(|| {
            anyhow::anyhow!("Face {i} is unavailable; reselect after changing the source")
        })
    };
    let Some(expected) = &r.signature else {
        return at(r.ordinal);
    };
    if face_signature(body, r.ordinal, frame).is_some_and(|now| expected.matches(&now)) {
        return at(r.ordinal);
    }
    let best = (0..keys.len())
        .filter_map(|i| face_signature(body, i, frame).map(|s| (i, s)))
        .filter(|(_, s)| expected.matches(s))
        .min_by(|a, b| expected.drift(&a.1).total_cmp(&expected.drift(&b.1)));
    match best {
        Some((i, _)) => {
            notes.push(format!("Face {} is now face {i}; the source changed underneath and the same face was found again", r.ordinal));
            at(i)
        }
        None => anyhow::bail!(
            "Face {} is no longer a {:?} face; the source changed underneath, pick it again",
            r.ordinal,
            expected.kind
        ),
    }
}
/// Signs every bare face and edge reference in `op` in the seated frame of the part `e` built; the number signed.
pub fn sign_refs(op: &mut Operation, e: &Evaluated) -> usize {
    let part = |id: Id| e.components.iter().find(|c| c.id == id).and_then(|c| Some((c.brep()?, c.frame)));
    let edge = |r: &mut EdgeRef, id: Id| -> usize {
        let Some((body, frame)) = part(id).filter(|_| r.signature.is_none()) else { return 0 };
        r.signature = edge_signature(body, r.ordinal, &frame);
        usize::from(r.signature.is_some())
    };
    let face = |r: &mut FaceRef, id: Id| -> usize {
        let Some((body, frame)) = part(id).filter(|_| r.signature.is_none()) else { return 0 };
        r.signature = face_signature(body, r.ordinal, &frame);
        usize::from(r.signature.is_some())
    };
    let mut signed = 0;
    let mut anchors: Vec<&mut crate::sketch::FaceAnchor> = Vec::new();
    match op {
        Operation::Fillet { source, edges, .. } => signed += edges.iter_mut().map(|r| edge(r, *source)).sum::<usize>(),
        Operation::Chamfer { source, edges, base_face, .. } => signed += edges.iter_mut().map(|r| edge(r, *source)).sum::<usize>() + face(base_face, *source),
        Operation::Shell { source, open_faces, .. } => signed += open_faces.iter_mut().map(|r| face(r, *source)).sum::<usize>(),
        Operation::PressPull { source, face: r, .. } => signed += face(r, *source),
        Operation::Plane { base: PlaneBase::Face { feature, face: r }, .. } => signed += face(r, *feature),
        Operation::Sketch { sketch } => anchors.extend(sketch.plane.on_face.as_mut()),
        Operation::Extrude { sketch, .. } | Operation::Revolve { sketch, .. } | Operation::Sweep { sketch, .. } => {
            anchors.extend(sketch.sketch_mut().and_then(|s| s.plane.on_face.as_mut()));
        }
        Operation::Twist { sketch, path, .. } => {
            anchors.extend(sketch.sketch_mut().and_then(|s| s.plane.on_face.as_mut()));
            if let TwistPath::Sketch(path) = path {
                anchors.extend(path.plane.on_face.as_mut());
            }
        }
        Operation::Loft { sections } => anchors.extend(sections.iter_mut().filter_map(|p| p.sketch_mut()?.plane.on_face.as_mut())),
        _ => {}
    }
    for anchor in anchors {
        signed += face(&mut anchor.face, anchor.feature);
    }
    // A stone's seat names a face of the part its builder stands on.
    if let Operation::Builder { on: Some(part), params, .. } = op {
        if let Ok(Some(mut seat)) = FaceSeat::of(params) {
            let n = face(&mut seat.face, *part);
            if n > 0 {
                seat.write(params);
            }
            signed += n;
        }
    }
    signed
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ComponentRole {
    Shank,
    Head,
    Setting,
    Inlay,
    Stone,
    #[default]
    Other,
}
impl Default for Component {
    fn default() -> Self {
        Self {
            role: ComponentRole::Other,
            material: "Silver 925".into(),
            manufacturing: None,
            visible: true,
            reference: false,
            stone_id: None,
            bench_notes: String::new(),
            placement: Placement::Free,
            attach: Attach::Separate,
            stage: Stage::Cast,
            blend_mm: 0.0,
            fillet_into_band: 0.0,
            mark: true,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Feature {
    pub id: Id,
    pub name: String,
    pub enabled: bool,
    pub operation: Operation,
    #[serde(default)]
    pub component: Component,
}
impl Feature {
    /// Every feature this one reads: its operation's sources, then the part its placement stands in.
    pub fn sources(&self) -> Vec<Id> {
        let mut out = self.operation.sources();
        out.extend(self.component.placement.sources());
        out
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Joint {
    pub a: Id,
    pub b: Id,
    pub clearance_mm: f64,
    pub method: String,
    pub notes: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Document {
    pub features: Vec<Feature>,
    pub outputs: Vec<Id>,
    pub joints: Vec<Joint>,
    pub through: Option<Id>,
}
impl Document {
    pub fn append(&mut self, f: Feature) -> Result<()> {
        ensure!(self.features.len() < 256, "At most 256 CAD features");
        ensure!(
            !self.features.iter().any(|v| v.id == f.id),
            "Duplicate feature identity #{}",
            f.id
        );
        for id in f.operation.consumes() {
            self.outputs.retain(|v| *v != id);
        }
        // A sketch or a work plane has no body to output.
        if f.operation.has_body() {
            self.outputs.push(f.id);
        }
        self.features.push(f);
        Ok(())
    }
    /// The enabled `Band` feature, if the document anchors its parts on the procedural ring.
    pub fn band(&self) -> Option<Id> {
        self.features.iter().find(|f| f.enabled && matches!(f.operation, Operation::Band)).map(|f| f.id)
    }
    /// Whether the document is the whole ring: no enabled `Band` feature, and a feature that builds a body.
    pub fn replaces_band(&self) -> bool {
        self.band().is_none() && self.features.iter().any(|f| f.enabled && f.operation.has_body())
    }
    /// How each output part meets the band, read off the document: a boolean against the band is the
    /// attachment it stands for, anything else its component's own. Reference parts are left out.
    pub fn attachments(&self) -> Vec<(Id, Attach, Stage)> {
        let band = self.band();
        self.outputs
            .iter()
            .filter_map(|id| self.features.iter().find(|f| f.id == *id && f.enabled))
            .filter(|f| !f.component.reference && f.operation.has_body() && !matches!(f.operation, Operation::Band))
            .map(|f| {
                let attach = match &f.operation {
                    Operation::Boolean { a, b, kind } if band.is_some_and(|band| band == *a || band == *b) => match kind {
                        Boolean::Union => Attach::Join,
                        Boolean::Subtract => Attach::Cut,
                        Boolean::Intersect => f.component.attach,
                    },
                    _ => f.component.attach,
                };
                (f.id, attach, f.component.stage)
            })
            .collect()
    }
    /// The parts a sand pattern leaves to the bench dropped from the outputs, named; nothing under lost wax.
    pub fn leave_bench_parts_out(&mut self, sand: bool) -> Vec<String> {
        if !sand {
            return Vec::new();
        }
        let mut names = Vec::new();
        self.outputs.retain(|id| {
            let bench = self.features.iter().any(|f| f.id == *id && f.enabled && !f.component.reference && f.component.stage == Stage::Bench);
            if bench {
                names.push(self.features.iter().find(|f| f.id == *id).map(|f| f.name.clone()).unwrap_or_default());
            }
            !bench
        });
        names
    }
}
/// What a feature evaluates to: a kernel body, or the mesh a builder made.
#[derive(Clone, Debug)]
pub enum Value {
    Brep(Body),
    Mesh(Arc<builders::Made>),
}
impl Value {
    /// The kernel body, when there is one.
    pub fn brep(&self) -> Option<&Body> {
        match self {
            Self::Brep(b) => Some(b),
            Self::Mesh(_) => None,
        }
    }
    /// What a builder made, when a builder made it.
    pub fn made(&self) -> Option<&Arc<builders::Made>> {
        match self {
            Self::Mesh(m) => Some(m),
            Self::Brep(_) => None,
        }
    }
    /// What a mesh value is, in a refusal's words: copies a pattern placed, or a builder's part.
    fn mesh_words(m: &builders::Made) -> &'static str {
        match m.key.as_str() {
            pattern::PATTERN => "a mesh of placed copies",
            stored::STORED => "a mesh another kernel made",
            twist::TWIST => "a twisted sweep's mesh",
            draft::DRAFT => "a drafted extrusion's mesh",
            draft::LOOPS => "a mesh of loops extruded and joined",
            turn::TURN => "a revolution's mesh",
            _ => "a mesh a builder made",
        }
    }
    /// Faces as the part names them: the body's faces, or the mesh's patches.
    pub fn faces(&self) -> usize {
        match self {
            Self::Brep(b) => b.faces.len(),
            Self::Mesh(m) => m.named.names.len(),
        }
    }
    /// Edges as the part names them: the body's edges, or the mesh's creases.
    pub fn edges(&self) -> usize {
        match self {
            Self::Brep(b) => b.edges.len(),
            Self::Mesh(m) => m.creases.len(),
        }
    }
    fn bytes(&self) -> usize {
        match self {
            Self::Brep(b) => body_bytes(b),
            Self::Mesh(m) => m.named.solid.v.len() * 24 + m.named.solid.f.len() * 16 + m.creases.iter().map(|l| l.len() * 24).sum::<usize>(),
        }
    }
}
/// One output part as evaluated; a part a builder made has an empty `body` and its value in `made`.
#[derive(Clone, Debug)]
pub struct EvaluatedComponent {
    pub id: Id,
    pub name: String,
    pub settings: Component,
    /// The kernel body; empty for a part a builder made.
    pub body: Body,
    pub mesh: Mesh,
    pub edges: Vec<Vec<[f64; 3]>>,
    pub trace: PartTrace,
    /// How the part meets the band: its component's own, or what a boolean against the band said.
    pub attach: Attach,
    pub stage: Stage,
    /// What a builder made, placed where the part stands; `None` for a kernel body.
    pub made: Option<Arc<builders::Made>>,
    /// The frame the build seated the body by, which references to its faces and edges are signed in.
    pub frame: brep::Placement,
}
impl EvaluatedComponent {
    /// The kernel body, unless a builder made the part as a mesh.
    pub fn brep(&self) -> Option<&Body> {
        self.made.is_none().then_some(&self.body)
    }
}
/// What the tessellation knows about the body it came from, so a triangle answers to a face and
/// a hover can name an edge or a vertex. Ordinals index the body's own iteration order.
#[derive(Clone, Debug, Default)]
pub struct PartTrace {
    /// The face ordinal behind each triangle; `u32::MAX` for a stitched gap.
    pub tri_face: Vec<u32>,
    /// Vertex positions in f64, welded like the mesh.
    pub positions: Vec<[f64; 3]>,
    /// The kind of surface under each face ordinal, for tinting and for what an edit may do.
    pub face_kind: Vec<SurfaceKind>,
    /// The body's vertices, for snapping.
    pub vertices: Vec<[f64; 3]>,
    /// What each face ordinal is called, for a part a builder made ("Claw 3", "Bearing"); empty for a kernel body.
    pub patches: Vec<String>,
}
impl PartTrace {
    /// The face ordinal a triangle came from, if it has one.
    pub fn face_of(&self, triangle: usize) -> Option<u32> {
        self.tri_face.get(triangle).copied().filter(|f| *f != u32::MAX)
    }
    /// The name of face ordinal `face`, when a builder named it.
    pub fn patch(&self, face: u32) -> Option<&str> {
        self.patches.get(face as usize).map(String::as_str)
    }
}
#[derive(Clone, Debug)]
pub struct Evaluated {
    pub components: Vec<EvaluatedComponent>,
    pub features: Vec<FeatureReport>,
    /// The `Band` feature the parts are anchored on; `None` when the document is the whole ring.
    pub band: Option<Id>,
    /// Every work plane built, in document order.
    pub planes: Vec<WorkPlane>,
    /// The frame each feature was seated by, work planes' included; a part built free has none.
    pub frames: BTreeMap<Id, brep::Placement>,
}
impl Evaluated {
    /// The work plane feature `id` built.
    pub fn plane(&self, id: Id) -> Option<&WorkPlane> {
        self.planes.iter().find(|p| p.id == id)
    }
    /// The frame feature `id` stands in: the one it was seated by, the world's for a feature that built free.
    pub fn frame_of(&self, id: Id) -> Option<brep::Placement> {
        self.frames.get(&id).copied().or_else(|| self.status_of(id).is_some_and(FeatureStatus::is_ok).then_some(brep::Placement::IDENTITY))
    }
    /// The status the evaluation gave feature `id`.
    pub fn status_of(&self, id: Id) -> Option<&FeatureStatus> {
        self.features.iter().find(|r| r.id == id).map(|r| &r.status)
    }
    /// Every failed feature with its message, in document order; a skipped feature is not a failure.
    pub fn failures(&self) -> Vec<(Id, &str)> {
        self.features
            .iter()
            .filter_map(|r| match &r.status {
                FeatureStatus::Failed(message) => Some((r.id, message.as_str())),
                _ => None,
            })
            .collect()
    }
    /// The first failure as one line, `Feature #3 — Fillet: <message>`.
    pub fn first_error(&self) -> Option<String> {
        self.features.iter().find_map(|r| match &r.status {
            FeatureStatus::Failed(message) => Some(format!("Feature #{} — {}: {message}", r.id, r.name)),
            _ => None,
        })
    }
}
/// What became of a feature in an evaluation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum FeatureStatus {
    Ok,
    Suppressed,
    /// Refused or broken, with the message; it built nothing.
    Failed(String),
    /// Not attempted because a source failed, was skipped, or was suppressed and passed nothing through; names it.
    Skipped(String),
}
impl FeatureStatus {
    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok)
    }
}
#[derive(Clone, Debug, Serialize)]
pub struct FeatureReport {
    pub id: Id,
    pub name: String,
    pub faces: usize,
    pub edges: usize,
    pub suppressed: bool,
    /// What the evaluation had to say about the feature, such as a reference found again.
    #[serde(default)]
    pub notes: Vec<String>,
    /// Built, suppressed, failed with a message, or skipped behind a failure.
    pub status: FeatureStatus,
}

fn positive(value: f64, name: &str) -> Result<f64> {
    ensure!(
        value.is_finite() && value > 1e-5 && value < 10000.0,
        "{name} must be positive and below 10000 mm"
    );
    Ok(value)
}
/// An extrusion's height: out along its plane's normal when positive, against it, below the plane, when negative.
fn either_way(value: f64, name: &str) -> Result<f64> {
    ensure!(
        value.is_finite() && value.abs() > 1e-5 && value.abs() < 10000.0,
        "{name} must be off its plane by more than 0.00001 mm and less than 10000 mm, either way"
    );
    Ok(value)
}
fn coords(values: &[[f64; 3]]) -> Result<()> {
    ensure!(
        values
            .iter()
            .flatten()
            .all(|v| v.is_finite() && v.abs() < 10000.0),
        "Invalid CAD coordinates"
    );
    Ok(())
}
fn maybe(body: Option<Body>, label: &str) -> Result<Body> {
    body.ok_or_else(|| anyhow::anyhow!("{label}: unsupported or degenerate geometry"))
}
pub(crate) fn rotate_place(translation: [f64; 3], degrees: [f64; 3]) -> Result<brep::Placement> {
    coords(&[translation, degrees])?;
    let r = nalgebra::Rotation3::from_euler_angles(
        degrees[0].to_radians(),
        degrees[1].to_radians(),
        degrees[2].to_radians(),
    );
    let col = |i| std::array::from_fn(|j| r.matrix()[(j, i)]);
    Ok(brep::Placement {
        x_axis: col(0),
        y_axis: col(1),
        z_axis: col(2),
        origin: translation,
    })
}
/// The sketch a profile names, drawn in place or held by an earlier `Sketch` feature.
fn profile<'a>(p: &'a Profile, sketches: &'a BTreeMap<Id, Sketch>) -> Result<&'a Sketch> {
    match p {
        Profile::Inline(sketch) => Ok(sketch),
        Profile::Feature { feature } | Profile::Region { feature, .. } | Profile::Regions { feature, .. } => sketches
            .get(feature)
            .ok_or_else(|| anyhow::anyhow!("Sketch feature #{feature} is unavailable or suppressed")),
    }
}
/// The plane a sketch lies on: its own, or its workplane read in the frame of the planar face of
/// an earlier feature it is anchored to, found again by signature when the source has changed.
fn plane_of(
    sketch: &Sketch,
    values: &BTreeMap<Id, Value>,
    frames: &BTreeMap<Id, brep::Placement>,
    notes: &mut Vec<String>,
) -> Result<cadkernel::space::Plane> {
    let Some(anchor) = &sketch.plane.on_face else {
        return sketch.plane.plane();
    };
    let body = match values.get(&anchor.feature) {
        Some(Value::Brep(body)) => body,
        Some(Value::Mesh(m)) if builders::spec(&m.key).is_none() => anyhow::bail!(
            "Sketch face: feature #{} is {}; sketch on a kernel part's planar face",
            anchor.feature,
            Value::mesh_words(m)
        ),
        Some(Value::Mesh(m)) => anyhow::bail!(
            "Sketch face: feature #{} is a {} a builder made, a mesh; sketch on a kernel part's planar face",
            anchor.feature,
            builders::label(&m.key).to_lowercase()
        ),
        // A work plane holds a frame and no body.
        None => match frames.get(&anchor.feature) {
            Some(plane) => return pattern::on_plane(sketch, plane),
            None => anyhow::bail!("Sketch face: feature #{} is unavailable or suppressed", anchor.feature),
        },
    };
    let frame = frames.get(&anchor.feature).copied().unwrap_or(brep::Placement::IDENTITY);
    sketch_plane(sketch, body, &frame, notes)
}
/// The world plane `sketch` lies on: its own, or, when it is anchored to a face, that face of
/// `body` (the anchored feature's body as built, seated by `frame`) found again by signature, with
/// any finding written to `notes`. What a canvas draws a face sketch in, and what the evaluation sweeps.
pub fn sketch_plane(
    sketch: &Sketch,
    body: &Body,
    frame: &brep::Placement,
    notes: &mut Vec<String>,
) -> Result<cadkernel::space::Plane> {
    let Some(anchor) = &sketch.plane.on_face else {
        return sketch.plane.plane();
    };
    let key = resolve_face(body, &anchor.face, frame, notes).context("Sketch face")?;
    let kind = SurfaceKind::of(body.faces.get(key).and_then(|f| body.surfaces.get(f.surface)));
    ensure!(
        kind == SurfaceKind::Plane,
        "Sketch face {} of feature #{}: sketch planes need a planar face: {}",
        anchor.face.ordinal,
        anchor.feature,
        format!("{kind:?}").to_lowercase()
    );
    let face = brep::planar_face_profile(body, key)
        .ok_or_else(|| anyhow::anyhow!("Sketch face {} of feature #{} has no boundary the kernel can read", anchor.face.ordinal, anchor.feature))?;
    sketch.plane.on_frame(&crate::sketch::FaceFrame::of(&face).context("Sketch face")?)
}
/// A sketch validated and, when it lies on a face, laid onto that face's plane in world millimetres.
fn laid(
    sketch: &Sketch,
    values: &BTreeMap<Id, Value>,
    frames: &BTreeMap<Id, brep::Placement>,
    notes: &mut Vec<String>,
) -> Result<Sketch> {
    sketch.validate()?;
    if sketch.plane.on_face.is_none() {
        return Ok(sketch.clone());
    }
    let plane = plane_of(sketch, values, frames, notes)?;
    let mut out = sketch.clone();
    out.plane = crate::sketch::Workplane { origin: plane.origin, x: plane.x_axis, y: plane.y_axis, on_face: None };
    Ok(out)
}
/// The regions a profile sweeps: every one a `Sketch` feature holds, the one it names, or the
/// single one of an inline sketch; a region found again only by its point says so in `notes`.
fn regions_of(p: &Profile, sketch: &Sketch, notes: &mut Vec<String>) -> Result<Vec<crate::sketch::Region>> {
    match p {
        Profile::Feature { .. } => sketch.sweep_regions(),
        Profile::Region { feature, region } => {
            let (found, note) = sketch.region_of(region).with_context(|| format!("Sketch #{feature}"))?;
            notes.extend(note.map(|n| format!("Sketch #{feature}: {n}")));
            Ok(vec![found])
        }
        Profile::Regions { feature, regions } => {
            ensure!(!regions.is_empty(), "Sketch #{feature}: the profile names no region; pick one or more");
            let all = sketch.profile_regions().with_context(|| format!("Sketch #{feature}"))?;
            let mut picked: Vec<usize> = Vec::with_capacity(regions.len());
            for (k, pick) in regions.iter().enumerate() {
                let [x, y] = pick.at;
                let Some((i, by_point)) = pick.position(&all) else {
                    anyhow::bail!("Sketch #{feature}: no region runs round #{} or holds ({x:.3}, {y:.3}); pick region {} again", pick.entity, k + 1);
                };
                if by_point {
                    notes.push(format!("Sketch #{feature}: region {} found again by its point ({x:.3}, {y:.3}): #{} no longer runs round one", k + 1, pick.entity));
                }
                if !picked.contains(&i) {
                    picked.push(i);
                }
            }
            Ok(picked.into_iter().map(|i| all[i].clone()).collect())
        }
        Profile::Inline(_) => Ok(vec![sketch.profile_region()?]),
    }
}
/// The regions an extrusion's profile sweeps, as the document names them, on the plane they lie in
/// as `e` built it, before the part's own frame: what [`crate::dfm::cut_lands`] measures a cut's lands
/// on. `None` for any other operation, or a profile that no longer reads.
pub fn extruded_regions(doc: &Document, op: &Operation, e: &Evaluated) -> Option<(cadkernel::space::Plane, Vec<crate::sketch::Region>)> {
    let Operation::Extrude { sketch: from, .. } = op else { return None };
    let sketches: BTreeMap<Id, Sketch> = doc
        .features
        .iter()
        .filter(|f| f.enabled)
        .filter_map(|f| match &f.operation {
            Operation::Sketch { sketch } => Some((f.id, sketch.clone())),
            _ => None,
        })
        .collect();
    let sketch = profile(from, &sketches).ok()?;
    let mut notes = Vec::new();
    let plane = match &sketch.plane.on_face {
        None => sketch.plane.plane().ok()?,
        Some(anchor) => match e.components.iter().find(|c| c.id == anchor.feature) {
            Some(c) => sketch_plane(sketch, c.brep()?, &c.frame, &mut notes).ok()?,
            None => pattern::on_plane(sketch, &e.plane(anchor.feature)?.placement()).ok()?,
        },
    };
    Some((plane, regions_of(from, sketch, &mut notes).ok()?))
}
/// The one closed loop a twisted sweep or a loft section takes: the named region's rim, refused with holes in it, else the profile's own loop.
fn region_loop(p: &Profile, sketch: &Sketch, what: &str, notes: &mut Vec<String>) -> Result<Vec<cadkernel::geom2d::Curve>> {
    let (Profile::Region { feature, .. } | Profile::Regions { feature, .. }) = p else { return sketch.profile_curves() };
    let mut regions = regions_of(p, sketch, notes)?;
    ensure!(regions.len() == 1, "{what}: the profile names {} regions of sketch #{feature}; it takes one closed loop", regions.len());
    let region = regions.pop().context("A region profile names no region")?;
    let holes = region.holes.len();
    ensure!(holes == 0, "{what}: the region of sketch #{feature} has {holes} hole{}; it takes one closed loop", if holes == 1 { "" } else { "s" });
    Ok(region.outer)
}
/// A value as a named csg solid: a builder's own, or a kernel body tessellated at the export chord, a patch per face.
fn named_of(value: &Value) -> Result<crate::setting::Named> {
    match value {
        Value::Mesh(m) => Ok(m.named.clone()),
        Value::Brep(body) => {
            let (mesh, trace) = tessellate_traced(body, 0.015)?;
            let faces = trace.face_kind.len() as u32;
            let patch = trace.tri_face.iter().map(|f| if *f == u32::MAX { faces } else { *f }).collect();
            let mut names: Vec<String> = (0..faces).map(|k| format!("Face {k}")).collect();
            names.push("Seam".into());
            Ok(crate::setting::Named { solid: crate::csg::Solid { v: trace.positions, f: mesh.faces }, patch, names })
        }
    }
}
/// The placement `outer` after `inner`: `inner` first, then `outer`.
fn compose(outer: &brep::Placement, inner: &brep::Placement) -> brep::Placement {
    let turn = |v: [f64; 3]| -> [f64; 3] { std::array::from_fn(|k| outer.x_axis[k] * v[0] + outer.y_axis[k] * v[1] + outer.z_axis[k] * v[2]) };
    let o = turn(inner.origin);
    brep::Placement { x_axis: turn(inner.x_axis), y_axis: turn(inner.y_axis), z_axis: turn(inner.z_axis), origin: std::array::from_fn(|k| outer.origin[k] + o[k]) }
}
/// The body `op` builds; `cut` when its part is cut from the band, which starts an extrusion running below its plane [`CUT_CLEAR_MM`] above it.
#[allow(clippy::too_many_arguments)]
fn body_for(
    op: &Operation,
    values: &BTreeMap<Id, Value>,
    sketches: &BTreeMap<Id, Sketch>,
    frames: &BTreeMap<Id, brep::Placement>,
    params: BuildParams,
    who: &dyn Fn(Id) -> String,
    cut: bool,
    notes: &mut Vec<String>,
) -> Result<Value> {
    let value = |id: &Id| values.get(id).ok_or_else(|| anyhow::anyhow!("Source feature #{id} is unavailable or suppressed"));
    // A kernel operation reads kernel bodies; a part a builder made is a mesh, refused by name.
    let source = |id: &Id| match value(id)? {
        Value::Brep(body) => Ok(body),
        Value::Mesh(m) => Err(anyhow::anyhow!("{} works on kernel bodies, and {} is {}", op.label(), who(*id), Value::mesh_words(m))),
    };
    // References are signed in the source part's own frame, so the placement its body was seated by is taken back off.
    let frame_of = |id: &Id| -> brep::Placement { frames.get(id).cloned().unwrap_or(brep::Placement::IDENTITY) };
    fn edges(body: &Body, frame: &brep::Placement, refs: &[EdgeRef], notes: &mut Vec<String>) -> Result<Vec<brep::EdgeKey>> {
        ensure!(!refs.is_empty(), "Select at least one edge");
        refs.iter().map(|r| resolve_edge(body, r, frame, notes)).collect()
    }
    let body: Result<Body> = match op {
        // The band is the anchor the parts stand on, never a kernel body: it is joined in the mesh stage.
        Operation::Band => anyhow::bail!("The procedural shank is not a body; parts are joined to it after the build"),
        Operation::Builder { key, .. } => anyhow::bail!("{} is built round its stone, not by the kernel", builders::label(key)),
        Operation::Box { size } => {
            for x in size {
                positive(*x, "Box dimension")?;
            }
            maybe(make::cuboid(size.map(|v| -v / 2.0), *size), "Box")
        }
        Operation::Cylinder {
            radius_mm,
            height_mm,
        } => maybe(
            make::cylinder(
                [0.0, 0.0, -positive(*height_mm, "Height")? / 2.0],
                positive(*radius_mm, "Radius")?,
                *height_mm,
            ),
            "Cylinder",
        ),
        Operation::Sphere { radius_mm } => maybe(
            make::sphere([0.0; 3], positive(*radius_mm, "Radius")?),
            "Sphere",
        ),
        Operation::Torus { major_mm, minor_mm } => {
            ensure!(
                *major_mm > *minor_mm,
                "Torus major radius must exceed tube radius"
            );
            maybe(
                make::torus(
                    [0.0; 3],
                    positive(*major_mm, "Major radius")?,
                    positive(*minor_mm, "Tube radius")?,
                ),
                "Torus",
            )
        }
        Operation::TwistedRing {
            major_mm,
            radial_mm,
            axial_mm,
            turns,
        } => {
            for (v, name) in [
                (*major_mm, "Major radius"),
                (*radial_mm, "Radial diameter"),
                (*axial_mm, "Axial diameter"),
            ] {
                positive(v, name)?;
            }
            ensure!(
                *major_mm > radial_mm.max(*axial_mm) / 2.0,
                "Twisted section crosses the ring axis"
            );
            ensure!(
                turns.is_finite()
                    && turns.abs() <= 8.0
                    && (turns * 2.0 - (turns * 2.0).round()).abs() < 1e-8,
                "A closed elliptical section needs whole or half turns, at most eight"
            );
            let nt = params.theta_steps.clamp(128, 1024);
            let np = params.profile_steps.clamp(32, 128);
            let np = np + np % 2;
            let mut vertices = Vec::new();
            let mut faces = Vec::new();
            for i in 0..nt {
                let a = std::f64::consts::TAU * i as f64 / nt as f64;
                let twist = a * turns;
                for j in 0..np {
                    let p = std::f64::consts::TAU * j as f64 / np as f64;
                    let x = radial_mm * 0.5 * p.cos();
                    let y = axial_mm * 0.5 * p.sin();
                    let r = major_mm + x * twist.cos() - y * twist.sin();
                    vertices.push([r * a.cos(), r * a.sin(), x * twist.sin() + y * twist.cos()]);
                }
            }
            let seam = if (turns.round() - turns).abs() > 1e-8 {
                np / 2
            } else {
                0
            };
            for i in 0..nt {
                for j in 0..np {
                    let next = (i + 1) % nt;
                    let nj = if next == 0 { (j + seam) % np } else { j };
                    faces.push(vec![i * np + j, next * np + nj, next * np + (nj + 1) % np]);
                    faces.push(vec![
                        i * np + j,
                        next * np + (nj + 1) % np,
                        i * np + (j + 1) % np,
                    ]);
                }
            }
            maybe(make::faceted_solid(&vertices, &faces), "Twisted ring")
        }
        Operation::Sketch { .. } => anyhow::bail!("A sketch has no body of its own"),
        Operation::Extrude {
            sketch: from,
            height_mm,
            draft_deg,
        } => {
            let sketch = profile(from, sketches)?;
            let p = plane_of(sketch, values, frames, notes)?;
            let h = either_way(*height_mm, "Height")?;
            ensure!(
                draft_deg.is_finite() && draft_deg.abs() < 80.0,
                "Draft must be below 80 degrees"
            );
            let n = p.normal().context("Sketch plane has no normal")?;
            let lift = if cut && h < 0.0 { CUT_CLEAR_MM } else { 0.0 };
            let base = cadkernel::space::Plane::from_axes(std::array::from_fn(|k| p.origin[k] + n[k] * lift), p.x_axis, p.y_axis);
            let (direction, draft) = (n.map(|v| v * (h - lift)), draft_deg.to_radians());
            let regions = match regions_of(from, sketch, notes) {
                Ok(regions) => regions,
                // Loops that meet, an outline and its mirror drawn past the line between them, are each extruded alone and joined.
                Err(refused) => match (from, sketch.loop_regions()) {
                    (Profile::Feature { .. }, Ok(loops)) if loops.len() > 1 => {
                        let one = |r: &crate::sketch::Region| -> Result<crate::setting::Named> {
                            match crate::sketch::solid::extrude(base, std::slice::from_ref(r), direction, draft) {
                                Ok(body) => named_of(&Value::Brep(body)),
                                Err(_) if draft != 0.0 => Ok(draft::extrude(base, &r.outer, direction, draft, part_chord(params))?.named),
                                Err(e) => Err(e),
                            }
                        };
                        let joined = loops.iter().map(one).collect::<Result<Vec<_>>>().and_then(draft::joined).with_context(|| format!("{refused:#}"))?;
                        return Ok(Value::Mesh(Arc::new(joined)));
                    }
                    _ => return Err(refused),
                },
            };
            match crate::sketch::solid::extrude(base, &regions, direction, draft) {
                // A draft the kernel refuses, Béziers or an inset that drops a piece, is our own mesh.
                Err(refused) if draft != 0.0 && regions.iter().all(|r| r.holes.is_empty()) => {
                    let made = regions
                        .iter()
                        .map(|r| draft::extrude(base, &r.outer, direction, draft, part_chord(params)))
                        .collect::<Result<Vec<_>>>()
                        .with_context(|| format!("{refused:#}"))?;
                    return Ok(Value::Mesh(Arc::new(draft::gathered(made)?)));
                }
                built => built,
            }
        }
        Operation::Revolve {
            sketch: from,
            pivot,
            axis,
            degrees,
            in_plane,
        } => {
            coords(&[*pivot, *axis])?;
            ensure!(
                degrees.is_finite() && *degrees > 0.0 && *degrees <= 360.0,
                "Revolution must be between 0 and 360 degrees"
            );
            ensure!(crate::mesh::norm(*axis) > 1e-8, "Revolution axis is zero");
            let sketch = profile(from, sketches)?;
            let plane = plane_of(sketch, values, frames, notes)?;
            let (pivot, axis) = if *in_plane { in_plane_line(&plane, *pivot, *axis)? } else { (*pivot, *axis) };
            let regions = regions_of(from, sketch, notes)?;
            let (plane, angle) = if cut && *degrees < 360.0 { cleared_turn(plane, &regions, pivot, axis, *degrees) } else { (plane, degrees.to_radians()) };
            let body = crate::sketch::solid::revolve(plane, &regions, pivot, axis, angle)?;
            // The kernel leaves some revolved arcs' tori untessellated, at one chord and not the next; such a revolve is our own mesh.
            let arcs = regions.iter().flat_map(|r| r.loops()).flatten().any(|c| !matches!(c, cadkernel::geom2d::Curve::Line(_)));
            if arcs && let Err(refused) = tessellate_traced(&body, part_chord(params)) {
                let made = turn::revolve(plane, &regions, pivot, axis, angle, part_chord(params)).with_context(|| format!("{refused:#}"))?;
                return Ok(Value::Mesh(Arc::new(made)));
            }
            Ok(body)
        }
        Operation::Sweep { sketch: from, path, closed, twist_deg, end_scale } => {
            let (stations, round) = match path {
                SweepPath::Points(points) => {
                    ensure!(
                        points.len() >= 2 && points.len() <= MAX_SWEEP_STATIONS,
                        "Sweep needs 2–128 path stations"
                    );
                    coords(points)?;
                    (std::borrow::Cow::Borrowed(points.as_slice()), false)
                }
                SweepPath::Sketch { feature, entity, lift_mm } => {
                    let along = sketches.get(feature).ok_or_else(|| anyhow::anyhow!("Sweep: the path's sketch feature #{feature} is unavailable or suppressed"))?;
                    let (points, round) = sweep_path_points(along, *entity, *lift_mm).with_context(|| format!("Sweep along entity #{entity} of sketch #{feature}"))?;
                    (std::borrow::Cow::Owned(points), round)
                }
            };
            let closed = *closed || round;
            ensure!(twist_deg.is_finite() && twist_deg.abs() <= 3600.0, "Sweep: the twist exceeds ten turns");
            positive(*end_scale, "Sweep end scale")?;
            // The kernel joins a path round whose last station is its first, closed or not.
            let length: f64 = stations.windows(2).map(|w| crate::mesh::norm(std::array::from_fn(|k| w[1][k] - w[0][k]))).sum();
            let (first, last) = (stations[0], stations[stations.len() - 1]);
            let loops = closed || crate::mesh::norm(std::array::from_fn(|k| last[k] - first[k])) <= length.max(1.0) * 1e-9;
            if loops {
                ensure!(stations.len() >= 3, "Sweep: a closed path runs through three stations at least");
                let turns = twist_deg / 360.0;
                ensure!((turns - turns.round()).abs() < 1e-9, "Sweep: a closed sweep turns its section whole turns round the loop, so its ends meet; {twist_deg}° is not");
                ensure!(*end_scale == 1.0, "Sweep: a closed sweep keeps its section's size round the loop, so its ends meet; its end scale is {end_scale}");
            }
            let path = &*stations;
            let sketch = profile(from, sketches)?;
            let plane = plane_of(sketch, values, frames, notes)?;
            // One region of several sweeps its own loops, holes and all; any other profile is its one closed loop.
            let wires = match from {
                Profile::Region { .. } => regions_of(from, sketch, notes)?.into_iter().flat_map(|r| r.loops()).collect(),
                Profile::Regions { feature, .. } => {
                    let regions = regions_of(from, sketch, notes)?;
                    ensure!(regions.len() == 1, "Sweep: the profile names {} regions of sketch #{feature}; a sweep takes one", regions.len());
                    regions.into_iter().flat_map(|r| r.loops()).collect()
                }
                _ => vec![sketch.profile_curves()?],
            };
            if *twist_deg != 0.0 {
                // A twisted sweep is built as a [`twist`] mesh, its section on the kernel's base point.
                ensure!(wires.len() == 1, "Sweep: a twisted sweep takes one closed loop, and the profile has {}; sweep its outline", wires.len());
                let base = brep::sweep_profile_base(plane, &wires).context("Sweep: the section has no point to stand on the path")?;
                let uv = plane.project(base).context("Sweep: the section's plane has no axes")?;
                let shift = cadkernel::geom2d::Transform::translation([-uv[0], -uv[1]]);
                let outline: Vec<cadkernel::geom2d::Curve> = wires[0].iter().map(|c| c.transformed(&shift)).collect::<Option<_>>().context("Sweep: the section will not move onto the path")?;
                let laid = cadkernel::space::Plane::from_axes(base, plane.x_axis, plane.y_axis);
                let options = twist::Options { twist: twist_deg.to_radians(), scale: twist::Scale::Linear(*end_scale), closed: loops, chord: part_chord(params) };
                let made = twist::sweep(laid, &outline, twist::Path::Points { points: path, smooth: false }, options)?;
                return Ok(Value::Mesh(Arc::new(made)));
            }
            maybe(
                brep::sweep_path(
                    plane,
                    &wires,
                    brep::SweepPath::Polyline3d { points: path, closed },
                    brep::SweepOptions { scale: *end_scale, ..brep::SweepOptions::default() },
                ),
                "Sweep",
            )
        }
        Operation::Twist {
            sketch: from,
            path,
            degrees,
            end_scale,
            scale,
            closed,
        } => {
            ensure!(
                degrees.is_finite() && degrees.abs() <= 3600.0,
                "Twist exceeds ten turns"
            );
            positive(*end_scale, "End scale")?;
            let sketch = profile(from, sketches)?;
            let plane = plane_of(sketch, values, frames, notes)?;
            let outline = region_loop(from, sketch, "Twisted sweep", notes)?;
            let options = twist::Options {
                twist: degrees.to_radians(),
                scale: if scale.is_empty() { twist::Scale::Linear(*end_scale) } else { twist::Scale::Law(scale) },
                closed: *closed,
                chord: part_chord(params),
            };
            let made = match path {
                TwistPath::Sketch(path) => {
                    let along = plane_of(path, values, frames, notes)?;
                    twist::sweep(plane, &outline, twist::Path::Planar { plane: along, curves: &path.solved_curves()? }, options)?
                }
                TwistPath::Points { points, smooth } => twist::sweep(plane, &outline, twist::Path::Points { points, smooth: *smooth }, options)?,
            };
            return Ok(Value::Mesh(Arc::new(made)));
        }
        Operation::Loft { sections } => {
            ensure!(
                sections.len() >= 2 && sections.len() <= 32,
                "Loft needs 2–32 compatible sections"
            );
            let profiles = sections
                .iter()
                .map(|p| {
                    let s = profile(p, sketches)?;
                    let plane = plane_of(s, values, frames, notes)?;
                    Ok((plane, region_loop(p, s, "Loft", notes)?))
                })
                .collect::<Result<Vec<_>>>()?;
            ensure!(
                profiles.iter().all(|(_, p)| p.len() == profiles[0].1.len()),
                "Loft sections need matching curve counts and winding"
            );
            maybe(brep::loft(&profiles).or_else(|| brep::loft(&wound_sections(&profiles)?)), "Loft")
        }
        Operation::Boolean { a, b, kind } => {
            ensure!(a != b, "Boolean sources must be different");
            let (va, vb) = (value(a)?, value(b)?);
            if va.made().is_some() || vb.made().is_some() {
                // A mesh operand goes through csg, every face keeping the patch it came from.
                let op = match kind {
                    Boolean::Union => crate::csg::Op::Union,
                    Boolean::Subtract => crate::csg::Op::Subtract,
                    Boolean::Intersect => crate::csg::Op::Intersect,
                };
                let named = builders::combined(&named_of(va)?, &named_of(vb)?, op).with_context(|| format!("{} of {} and {}", op_label(*kind), who(*a), who(*b)))?;
                let gem = va.made().and_then(|m| m.gem).or_else(|| vb.made().and_then(|m| m.gem));
                return Ok(Value::Mesh(Arc::new(builders::Made::of(op_label(*kind), named, gem)?)));
            }
            for id in [a, b] {
                let faces = source(id)?.faces.len();
                ensure!(
                    faces <= MAX_ANALYTIC_BOOLEAN_FACES,
                    "Feature #{id} is a faceted solid of {faces} faces; the analytic kernel cannot combine it in usable time. Keep it as a separate component"
                );
            }
            let analytic = match kind {
                Boolean::Union => brep::Operation::Union,
                Boolean::Subtract => brep::Operation::Difference,
                Boolean::Intersect => brep::Operation::Intersection,
            };
            let solved = if spline_faces(source(a)?) + spline_faces(source(b)?) > MAX_SPLINE_BOOLEAN_FACES {
                Err("too many spline faces".to_string())
            } else {
                brep::combine(source(a)?.clone(), source(b)?.clone(), analytic, 1e-6).map_err(|e| format!("{e:?}"))
            };
            match solved {
                Ok(body) => Ok(body),
                // What the kernel cannot close, csg resolves on the tessellated operands, as the parts resolve does.
                Err(refused) => {
                    let op = match kind {
                        Boolean::Union => crate::csg::Op::Union,
                        Boolean::Subtract => crate::csg::Op::Subtract,
                        Boolean::Intersect => crate::csg::Op::Intersect,
                    };
                    let named = builders::combined(&named_of(va)?, &named_of(vb)?, op)
                        .with_context(|| format!("Boolean cannot resolve this intersection: {refused}"))?;
                    return Ok(Value::Mesh(Arc::new(builders::Made::of(op_label(*kind), named, None)?)));
                }
            }
        }
        Operation::Fillet {
            source: id,
            edges: refs,
            radius_mm,
        } => {
            let b = source(id)?;
            brep::fillet_edges(
                b,
                &edges(b, &frame_of(id), refs, notes)?,
                positive(*radius_mm, "Fillet radius")?,
            )
            .map_err(|e| anyhow::anyhow!("Fillet is unsupported for these edges/radius: {e:?}"))
        }
        Operation::Chamfer {
            source: id,
            edges: refs,
            base_face,
            distance_mm,
        } => {
            let b = source(id)?;
            let frame = frame_of(id);
            let face = resolve_face(b, base_face, &frame, notes).context("Chamfer base face")?;
            let mm = positive(*distance_mm, "Chamfer")?;
            brep::chamfer_edges(b, &edges(b, &frame, refs, notes)?, face, mm, mm)
                .map_err(|e| anyhow::anyhow!("Chamfer is unsupported: {e:?}"))
        }
        Operation::Shell {
            source: id,
            open_faces,
            thickness_mm,
        } => {
            let b = source(id)?;
            let frame = frame_of(id);
            let faces = open_faces
                .iter()
                .map(|r| resolve_face(b, r, &frame, notes).context("Shell opening face"))
                .collect::<Result<Vec<_>>>()?;
            brep::shell(b, &faces, positive(*thickness_mm, "Shell thickness")?).map_err(|e| {
                anyhow::anyhow!("Shell supports analytic boxes, cylinders, and spheres: {e:?}")
            })
        }
        Operation::Transform {
            source: id,
            translation,
            rotation_deg,
        } => match value(id)? {
            Value::Mesh(m) => return Ok(Value::Mesh(Arc::new(m.placed(&rotate_place(*translation, *rotation_deg)?)))),
            Value::Brep(body) => maybe(brep::transform(body, &rotate_place(*translation, *rotation_deg)?), "Placement"),
        },
        Operation::PressPull { source: id, face, distance_mm } => {
            let b = source(id)?;
            pattern::press_pull(b, face, *distance_mm, &frame_of(id), notes)
        }
        Operation::Pattern { .. } => anyhow::bail!("A pattern is built from its source's copies"),
        Operation::Plane { .. } => anyhow::bail!("A work plane has no body of its own"),
        Operation::Stored { .. } => anyhow::bail!("A stored mesh is read from the file, not built by the kernel"),
    };
    body.map(Value::Brep)
}
/// Polygon loft sections as the kernel can loft them, for a loft it refused as drawn: each wound
/// the way the loft runs (its corners' turn about the line from the first section's centre to the
/// last's), lined up with the one before it, and all started together where the first and the last
/// turn convex at their second corner, since the kernel reads an end's winding off its first
/// triangle. So a section may start on a concave corner, and fanned planes may come in either order.
/// `None` when a section is not a polygon or has fewer than three corners.
fn wound_sections(profiles: &[(cadkernel::space::Plane, Vec<cadkernel::geom2d::Curve>)]) -> Option<Vec<(cadkernel::space::Plane, Vec<cadkernel::geom2d::Curve>)>> {
    use cadkernel::geom2d::{Curve, Line};
    use crate::mesh::{cross, sub};
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let mut rings: Vec<Vec<[f64; 2]>> = Vec::with_capacity(profiles.len());
    for (_, profile) in profiles {
        if profile.len() < 3 || profile.iter().any(|c| !matches!(c, Curve::Line(_))) {
            return None;
        }
        let senses = crate::sketch::region::senses(profile)?;
        rings.push(profile.iter().zip(senses).map(|(c, forward)| c.point_at(if forward { 0.0 } else { 1.0 })).collect());
    }
    let world = |k: usize, ring: &[[f64; 2]]| -> Vec<[f64; 3]> { ring.iter().map(|p| profiles[k].0.point_at(*p)).collect() };
    let centre = |ring: &[[f64; 3]]| -> [f64; 3] { std::array::from_fn(|i| ring.iter().map(|p| p[i]).sum::<f64>() / ring.len() as f64) };
    let winding = |ring: &[[f64; 3]]| -> [f64; 3] {
        (0..ring.len()).fold([0.0; 3], |n, i| {
            let c = cross(ring[i], ring[(i + 1) % ring.len()]);
            std::array::from_fn(|k| n[k] + c[k])
        })
    };
    let run = sub(centre(&world(rings.len() - 1, rings.last()?)), centre(&world(0, &rings[0])));
    for k in 0..rings.len() {
        if dot(winding(&world(k, &rings[k])), run) < 0.0 {
            rings[k].reverse();
        }
    }
    // Each section turned to start where it lies nearest the one before it, corner by corner.
    for k in 1..rings.len() {
        let (before, here) = (world(k - 1, &rings[k - 1]), world(k, &rings[k]));
        let n = here.len();
        let cost = |shift: usize| -> f64 { (0..n).map(|i| sub(before[i], here[(shift + i) % n])).map(|d| dot(d, d)).sum() };
        let best = (0..n).min_by(|a, b| cost(*a).total_cmp(&cost(*b)))?;
        rings[k].rotate_left(best);
    }
    let convex = |k: usize, i: usize| -> bool {
        let ring = world(k, &rings[k]);
        let n = ring.len();
        let (a, b, c) = (ring[(i + n - 1) % n], ring[i % n], ring[(i + 1) % n]);
        dot(cross(sub(b, a), sub(c, b)), winding(&ring)) > 1e-12
    };
    let last = rings.len() - 1;
    let n = rings[0].len();
    if let Some(shift) = (0..n).find(|s| convex(0, s + 1) && convex(last, s + 1)).or_else(|| (0..n).find(|s| convex(0, s + 1))) {
        for ring in &mut rings {
            ring.rotate_left(shift);
        }
    }
    Some(
        profiles
            .iter()
            .zip(rings)
            .map(|((plane, _), ring)| (*plane, (0..ring.len()).map(|i| Curve::Line(Line { start: ring[i], end: ring[(i + 1) % ring.len()] })).collect()))
            .collect(),
    )
}
fn op_label(kind: Boolean) -> &'static str {
    match kind {
        Boolean::Union => "Union",
        Boolean::Subtract => "Subtract",
        Boolean::Intersect => "Intersect",
    }
}

/// Chord a part is tessellated at in a preview build, mm.
pub const PREVIEW_CHORD_MM: f64 = 0.04;
/// Chord a part is tessellated at in an export build, mm.
pub const EXPORT_CHORD_MM: f64 = 0.015;
/// The chord `params` tessellates parts at: the export one from 512 steps round the ring.
pub fn part_chord(params: BuildParams) -> f64 {
    if params.theta_steps >= 512 { EXPORT_CHORD_MM } else { PREVIEW_CHORD_MM }
}

/// Largest operand the analytic boolean accepts. Measured by `examples/kernel_probe.rs` on a
/// faceted torus with a cylinder through its tube: 256 faces 0.3 s, 576 faces 3.8 s, 1024 faces
/// 14 s, every one refused as `CutRefused`; 2304 faces and up never return. A faceted band is 24k.
pub const MAX_ANALYTIC_BOOLEAN_FACES: usize = 500;
/// Most spline faces two operands may carry between them before a boolean goes to csg.
pub const MAX_SPLINE_BOOLEAN_FACES: usize = 2;
/// The spline faces of `body`.
fn spline_faces(body: &Body) -> usize {
    body.faces.iter().filter(|(_, f)| matches!(body.surfaces.get(f.surface), Some(brep::Surface::Nurbs(_) | brep::Surface::Offset(_)))).count()
}
/// The error text of an evaluation stopped through its `BuildCtx`.
pub const CANCELLED: &str = "CAD evaluation cancelled";
/// How far above its plane a cut extrusion running below it starts, mm: a tool face lying in the
/// metal's own face leaves a skin of it over the cut, and this much air never touches the face.
pub const CUT_CLEAR_MM: f64 = 0.05;
/// Whether `f`'s part is cut from the band, which clears an extrusion running below its plane off it.
fn cuts(f: &Feature) -> bool {
    f.component.attach == Attach::Cut && !f.component.reference
}
/// The world line through `pivot` along `axis` read in `plane`: x and y along its axes, z along its normal.
fn in_plane_line(plane: &cadkernel::space::Plane, pivot: [f64; 3], axis: [f64; 3]) -> Result<([f64; 3], [f64; 3])> {
    let n = plane.normal().context("Sketch plane has no normal")?;
    let (x, y) = (plane.x_axis, plane.y_axis);
    let along = |v: [f64; 3]| -> [f64; 3] { std::array::from_fn(|k| x[k] * v[0] + y[k] * v[1] + n[k] * v[2]) };
    let at = along(pivot);
    Ok((std::array::from_fn(|k| plane.origin[k] + at[k]), along(axis)))
}
/// Whether `design`'s document places a part level, relative to another part or on a side face; its graph is read by [`crate::library::template_features_in_json`].
pub fn placements_extended(design: &RingDesign) -> bool {
    design.cad.as_ref().is_some_and(|doc| doc.features.iter().any(|f| f.component.placement.is_extended()))
}
/// Whether `v` itself is a placement a format-5 build reads otherwise: a level ring seat, or one relative to a part or on a side face.
pub fn extended_placement_json(v: &serde_json::Value) -> bool {
    let has = |key: &str| v.get(key).is_some();
    match v.get("kind").and_then(serde_json::Value::as_str) {
        Some("ring") => has("theta_deg") && v.get("level").and_then(serde_json::Value::as_bool) == Some(true),
        Some("relative") => has("part"),
        Some("side") => has("theta_deg") && has("radius_mm"),
        _ => false,
    }
}
/// Whether `design` carries a revolution whose line is read in its sketch's plane, in its document or anywhere in its graph.
pub fn turns_in_plane(design: &RingDesign) -> bool {
    let in_document = design.cad.as_ref().is_some_and(|doc| doc.features.iter().any(|f| matches!(f.operation, Operation::Revolve { in_plane: true, .. })));
    in_document || design.graph.as_ref().is_some_and(turns_in_plane_json)
}
/// Whether `design` sweeps several picked regions of one sketch together, which a format-5 reader takes for the whole sketch.
pub fn picks_regions(design: &RingDesign) -> bool {
    let in_document = design.cad.as_ref().is_some_and(|doc| doc.features.iter().any(|f| operation_picks_regions(&f.operation)));
    in_document || design.graph.as_ref().is_some_and(picks_regions_json)
}
fn operation_picks_regions(op: &Operation) -> bool {
    serde_json::to_value(op).is_ok_and(|v| picks_regions_json(&v))
}
/// Whether `v` holds a profile of several regions anywhere: an object with a `feature` and a `regions` list.
pub fn picks_regions_json(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Object(map) => (map.contains_key("feature") && map.get("regions").is_some_and(serde_json::Value::is_array)) || map.values().any(picks_regions_json),
        serde_json::Value::Array(items) => items.iter().any(picks_regions_json),
        _ => false,
    }
}
/// Whether `v` holds a revolution read in its plane anywhere: an object keyed `Revolve` whose `in_plane` is true.
pub fn turns_in_plane_json(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Object(map) => {
            map.get("Revolve").and_then(|r| r.get("in_plane")).and_then(serde_json::Value::as_bool) == Some(true) || map.values().any(turns_in_plane_json)
        }
        serde_json::Value::Array(items) => items.iter().any(turns_in_plane_json),
        _ => false,
    }
}
/// Whether `design` carries a sweep only a format-6 reader builds, in its document or anywhere in its graph.
pub fn sweeps_extended(design: &RingDesign) -> bool {
    let in_document = design.cad.as_ref().is_some_and(|doc| doc.features.iter().any(|f| f.operation.sweeps_extended()));
    in_document || design.graph.as_ref().is_some_and(sweeps_extended_json)
}
/// Whether `v` holds such a sweep anywhere, read off the keys of its `Twist` and `Sweep` objects.
pub fn sweeps_extended_json(v: &serde_json::Value) -> bool {
    use serde_json::Value;
    match v {
        Value::Object(map) => {
            let closes = |op: &Value| op.get("closed").and_then(Value::as_bool) == Some(true);
            let twist = map.get("Twist").is_some_and(|t| {
                closes(t) || t.get("scale").and_then(Value::as_array).is_some_and(|law| !law.is_empty()) || t.get("path").is_some_and(|p| p.get("smooth").is_some())
            });
            let sweep = map.get("Sweep").is_some_and(|s| {
                closes(s)
                    || s.get("twist_deg").and_then(Value::as_f64).is_some_and(|d| d != 0.0)
                    || s.get("end_scale").and_then(Value::as_f64).is_some_and(|k| k != 1.0)
                    || s.get("path").is_some_and(Value::is_object)
            });
            twist || sweep || map.values().any(sweeps_extended_json)
        }
        Value::Array(items) => items.iter().any(sweeps_extended_json),
        _ => false,
    }
}
/// A cut revolution of `regions` on `plane` about the axis through `pivot` along `axis` by `degrees`,
/// started a turn before its plane so its first cap stands [`CUT_CLEAR_MM`] clear of it at the region's
/// far reach, and carried as far past its end where a half turn brings the regions back into the plane.
fn cleared_turn(plane: cadkernel::space::Plane, regions: &[crate::sketch::Region], pivot: [f64; 3], axis: [f64; 3], degrees: f64) -> (cadkernel::space::Plane, f64) {
    let len = crate::mesh::norm(axis);
    let a: [f64; 3] = std::array::from_fn(|k| axis[k] / len);
    let dot = |u: [f64; 3], v: [f64; 3]| u[0] * v[0] + u[1] * v[1] + u[2] * v[2];
    let reach = regions
        .iter()
        .flat_map(|r| r.outer.iter())
        .flat_map(|c| (0..=8).map(move |k| c.point_at(f64::from(k) / 8.0)))
        .map(|uv| {
            let d: [f64; 3] = std::array::from_fn(|k| plane.point_at(uv)[k] - pivot[k]);
            let along = dot(d, a);
            dot(d, d) - along * along
        })
        .fold(0.0_f64, f64::max)
        .sqrt();
    let turn = if reach > 1e-9 { (CUT_CLEAR_MM / reach).min(5f64.to_radians()) } else { 0.0 };
    let (s, c) = (-turn).sin_cos();
    let rotate = |v: [f64; 3]| -> [f64; 3] {
        let x = [a[1] * v[2] - a[2] * v[1], a[2] * v[0] - a[0] * v[2], a[0] * v[1] - a[1] * v[0]];
        let along = dot(a, v) * (1.0 - c);
        std::array::from_fn(|k| v[k] * c + x[k] * s + a[k] * along)
    };
    let o = rotate(std::array::from_fn(|k| plane.origin[k] - pivot[k]));
    let back = cadkernel::space::Plane::from_axes(std::array::from_fn(|k| pivot[k] + o[k]), rotate(plane.x_axis), rotate(plane.y_axis));
    let returns = (degrees - 180.0).abs() < 1e-9;
    (back, degrees.to_radians() + turn * if returns { 2.0 } else { 1.0 })
}
/// Bodies and tessellations a default [`Cache`] holds before the least recently used is dropped.
pub const CACHE_ENTRIES: usize = 512;
/// Estimated bytes a default [`Cache`] holds before the least recently used entry is dropped.
pub const CACHE_BYTES: usize = 256 << 20;

/// Cooperative stop for a running evaluation, polled between features and tessellations, and the
/// built surface a ring placement drops onto.
pub struct BuildCtx<'a> {
    pub cancel: &'a std::sync::atomic::AtomicBool,
    /// The band as built, for `Placement::Ring` to seat parts on; `None` falls back to the reference crest.
    pub surface: Option<&'a Mesh>,
}
impl<'a> BuildCtx<'a> {
    pub fn new(cancel: &'a std::sync::atomic::AtomicBool) -> Self {
        Self { cancel, surface: None }
    }
    pub fn with_surface(self, surface: &'a Mesh) -> Self {
        Self { surface: Some(surface), ..self }
    }
    fn check(&self) -> Result<()> {
        ensure!(!self.cancel.load(std::sync::atomic::Ordering::Relaxed), CANCELLED);
        Ok(())
    }
}

/// The cache an evaluation reads and fills, and the epoch of the surface it seats ring placements on.
#[derive(Clone, Copy, Debug, Default)]
pub struct Memo<'a> {
    /// Bodies and tessellations remembered by recipe signature; `None` builds everything.
    pub cache: Option<&'a Mutex<Cache>>,
    /// Identity of the surface ring placements drop onto, hashed into their signatures.
    pub surface_epoch: u64,
}
impl<'a> Memo<'a> {
    pub fn new(cache: &'a Mutex<Cache>) -> Self {
        Self { cache: Some(cache), surface_epoch: 0 }
    }
    pub fn with_epoch(self, surface_epoch: u64) -> Self {
        Self { surface_epoch, ..self }
    }
}

/// One feature as built: its placed value, seat frame, band attachment and reference notes.
#[derive(Clone, Debug)]
struct Built {
    value: Value,
    frame: Option<brep::Placement>,
    attach: Option<Attach>,
    notes: Vec<String>,
}
/// One body tessellated at one chord.
#[derive(Debug)]
struct Tessellated {
    mesh: Mesh,
    trace: PartTrace,
    edges: Vec<Vec<[f64; 3]>>,
}
/// The tessellation bucket a builder's mesh is kept under: it is its own at every chord.
const MESH_BUCKET: u8 = 2;
impl Tessellated {
    /// A builder's part as a component's mesh: its own faces, each naming its patch, and its creases for edges.
    fn of_made(made: &builders::Made) -> Self {
        let s = made.solid();
        let mut mesh = Mesh { vertices: s.v.iter().map(|p| Vec3(p[0] as f32, p[1] as f32, p[2] as f32)).collect(), faces: s.f.clone(), ..Mesh::default() };
        mesh.normals = normals(&mesh);
        let trace = PartTrace {
            tri_face: made.named.patch.clone(),
            positions: s.v.clone(),
            face_kind: made.kinds.clone(),
            vertices: made.corners(),
            patches: made.named.names.clone(),
        };
        Self { mesh, trace, edges: made.creases.clone() }
    }
    /// Heap the arrays reserve.
    fn bytes(&self) -> usize {
        fn heap<T>(v: &Vec<T>) -> usize {
            v.capacity() * std::mem::size_of::<T>()
        }
        let (m, t) = (&self.mesh, &self.trace);
        heap(&m.vertices)
            + heap(&m.normals)
            + heap(&m.faces)
            + heap(&m.corner_normals)
            + heap(&m.origin)
            + heap(&t.tri_face)
            + heap(&t.positions)
            + heap(&t.face_kind)
            + heap(&t.vertices)
            + heap(&t.patches)
            + t.patches.iter().map(String::capacity).sum::<usize>()
            + heap(&self.edges)
            + self.edges.iter().map(heap).sum::<usize>()
    }
}
/// A body's kernel arenas, estimated high per face, edge and vertex.
fn body_bytes(body: &Body) -> usize {
    body.faces.len() * 1024 + body.edges.len() * 256 + body.vertices.len() * 64
}
/// A value tessellated at `chord`, remembered under its recipe signature.
fn tessellated(value: &Value, sig: u64, bucket: u8, chord: f64, memo: Memo) -> Result<Arc<Tessellated>> {
    let key = (sig, if value.made().is_some() { MESH_BUCKET } else { bucket });
    if let Some(t) = memo.cache.and_then(|c| c.lock().ok()?.mesh(key)) {
        return Ok(t);
    }
    let t = Arc::new(match value {
        Value::Mesh(made) => Tessellated::of_made(made),
        Value::Brep(body) => {
            let (mesh, trace) = tessellate_traced(body, chord)?;
            let edges = if body.edges.len() <= 512 {
                body.edges.iter().map(|(key, _)| brep::edge_points(body, key, 0.02).unwrap_or_default()).collect()
            } else {
                Vec::new()
            };
            Tessellated { mesh, trace, edges }
        }
    });
    if let Some(Ok(mut c)) = memo.cache.map(Mutex::lock) {
        c.keep_mesh(key, t.clone());
    }
    Ok(t)
}
/// The document, cache, recipe signatures and chord one feature's build reads beyond its sources.
struct Scope<'a> {
    doc: &'a Document,
    memo: Memo<'a>,
    sigs: &'a BTreeMap<Id, u64>,
    chord: f64,
    bucket: u8,
}
/// A remembered body or tessellation.
#[derive(Clone, Debug)]
enum Slot {
    Body(Arc<Result<Built, String>>),
    Mesh(Arc<Tessellated>),
}
/// A body by recipe signature, or a tessellation by body signature and chord bucket.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key {
    Body(u64),
    Mesh(u64, u8),
}
/// Bodies (failures included) and tessellations by recipe signature, LRU-bounded by entries and estimated bytes.
#[derive(Debug)]
pub struct Cache {
    slots: HashMap<Key, (Slot, usize)>,
    /// Least recently used first.
    order: VecDeque<Key>,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    hits: u64,
    misses: u64,
}
impl Default for Cache {
    fn default() -> Self {
        Self::with_limits(CACHE_ENTRIES, CACHE_BYTES)
    }
}
impl Cache {
    /// A cache of at most `entries` bodies and tessellations and about `bytes` of them.
    pub fn with_limits(entries: usize, bytes: usize) -> Self {
        Self { slots: HashMap::new(), order: VecDeque::new(), bytes: 0, max_entries: entries, max_bytes: bytes, hits: 0, misses: 0 }
    }
    /// Lookups answered from the cache, bodies and tessellations together.
    pub fn hits(&self) -> u64 {
        self.hits
    }
    /// Lookups that had to build.
    pub fn misses(&self) -> u64 {
        self.misses
    }
    /// Bodies and tessellations held.
    pub fn len(&self) -> usize {
        self.slots.len()
    }
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
    /// Estimated bytes held.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    /// Drop every entry and zero the counters; the limits stay.
    pub fn clear(&mut self) {
        *self = Self::with_limits(self.max_entries, self.max_bytes);
    }
    fn get(&mut self, key: Key) -> Option<Slot> {
        let Some((slot, _)) = self.slots.get(&key) else {
            self.misses += 1;
            return None;
        };
        let slot = slot.clone();
        self.hits += 1;
        if let Some(i) = self.order.iter().position(|k| *k == key) {
            self.order.remove(i);
            self.order.push_back(key);
        }
        Some(slot)
    }
    fn keep(&mut self, key: Key, slot: Slot, bytes: usize) {
        if let Some((_, old)) = self.slots.remove(&key) {
            self.bytes -= old;
            self.order.retain(|k| *k != key);
        }
        // An entry over the whole byte bound is not kept, and evicts nothing.
        if bytes > self.max_bytes || self.max_entries == 0 {
            return;
        }
        self.slots.insert(key, (slot, bytes));
        self.bytes += bytes;
        self.order.push_back(key);
        while self.order.len() > self.max_entries || self.bytes > self.max_bytes {
            let Some(old) = self.order.pop_front() else { break };
            if let Some((_, b)) = self.slots.remove(&old) {
                self.bytes -= b;
            }
        }
    }
    fn body(&mut self, sig: u64) -> Option<Arc<Result<Built, String>>> {
        match self.get(Key::Body(sig))? {
            Slot::Body(built) => Some(built),
            Slot::Mesh(_) => None,
        }
    }
    fn keep_body(&mut self, sig: u64, built: Arc<Result<Built, String>>) {
        let bytes = 64 + match &*built {
            Ok(b) => b.value.bytes() + b.notes.iter().map(String::len).sum::<usize>(),
            Err(message) => message.len(),
        };
        self.keep(Key::Body(sig), Slot::Body(built), bytes);
    }
    fn mesh(&mut self, key: (u64, u8)) -> Option<Arc<Tessellated>> {
        match self.get(Key::Mesh(key.0, key.1))? {
            Slot::Mesh(t) => Some(t),
            Slot::Body(_) => None,
        }
    }
    fn keep_mesh(&mut self, key: (u64, u8), tessellated: Arc<Tessellated>) {
        let bytes = 64 + tessellated.bytes();
        self.keep(Key::Mesh(key.0, key.1), Slot::Mesh(tessellated), bytes);
    }
}

/// A hash of every vertex, normal and face a ring placement's ray drop reads.
pub fn surface_epoch(mesh: &Mesh) -> u64 {
    let mut x: u64 = 0xcbf2_9ce4_8422_2325;
    let mut fold = |word: u64| x = (x ^ word).wrapping_mul(0x0000_0100_0000_01b3);
    fold(mesh.vertices.len() as u64);
    fold(mesh.normals.len() as u64);
    fold(mesh.faces.len() as u64);
    for v in mesh.vertices.iter().chain(&mesh.normals) {
        fold(u64::from(v.0.to_bits()) | u64::from(v.1.to_bits()) << 32);
        fold(u64::from(v.2.to_bits()));
    }
    for f in &mesh.faces {
        fold(u64::from(f[0]) | u64::from(f[1]) << 32);
        fold(u64::from(f[2]));
    }
    x
}

/// Per feature, a hash of what builds its body: operation, enabled, placement, sources' hashes, and the surface, radii or steps it reads.
fn signatures(doc: &Document, design: &RingDesign, params: BuildParams, surface_epoch: u64) -> BTreeMap<Id, u64> {
    let mut sigs = BTreeMap::new();
    for f in &doc.features {
        let mut h = std::hash::DefaultHasher::new();
        serde_json::to_vec(&(f.enabled, &f.operation, &f.component.placement)).unwrap_or_default().hash(&mut h);
        for s in f.sources() {
            match sigs.get(&s) {
                Some(v) => (1u8, *v).hash(&mut h),
                None => (0u8, s).hash(&mut h),
            }
        }
        // A side placement hashes the band's size, section and shank.
        if matches!(f.component.placement, Placement::Side { .. }) {
            serde_json::to_vec(&(design.size, &design.profile, &design.shank)).unwrap_or_default().hash(&mut h);
        }
        // Builders, patterns and tangent planes read the surface and the bore below it.
        let reads_surface = matches!(
            f.operation,
            Operation::Builder { .. } | Operation::Pattern { .. } | Operation::Plane { base: PlaneBase::Tangent { .. }, .. }
        );
        // A stored part grown into the band reads the band, and its radius.
        let grows = f.component.fillet_into_band != 0.0 && matches!(f.operation, Operation::Stored { .. });
        if grows {
            f.component.fillet_into_band.to_bits().hash(&mut h);
        }
        if f.component.placement != Placement::Free || reads_surface || grows {
            surface_epoch.hash(&mut h);
            design.inner_radius_mm().to_bits().hash(&mut h);
            design.profile.thickness_mm.to_bits().hash(&mut h);
        }
        if matches!(f.operation, Operation::TwistedRing { .. }) {
            (params.theta_steps, params.profile_steps).hash(&mut h);
        }
        // A pattern's copies are its source's tessellation at this build's chord, and a twisted sweep is cut to it.
        if matches!(f.operation, Operation::Pattern { .. } | Operation::Twist { .. }) {
            (params.theta_steps >= 512).hash(&mut h);
        }
        // An extrusion running below its plane, and a revolution short of a whole turn, clear the plane when they cut.
        if matches!(f.operation, Operation::Extrude { height_mm, .. } if height_mm < 0.0) || matches!(f.operation, Operation::Revolve { degrees, .. } if degrees < 360.0) {
            cuts(f).hash(&mut h);
        }
        sigs.insert(f.id, h.finish());
    }
    sigs
}

/// The first source that failed, was skipped, or was suppressed without passing a body through, named.
fn skipped_by(f: &Feature, status: &BTreeMap<Id, FeatureStatus>, doc: &Document, passed: impl Fn(Id) -> bool) -> Option<String> {
    for s in f.sources() {
        let why = match status.get(&s) {
            Some(FeatureStatus::Failed(_)) => "failed",
            Some(FeatureStatus::Skipped(_)) => "was skipped",
            Some(FeatureStatus::Suppressed) if !passed(s) => "was suppressed",
            _ => continue,
        };
        let name = doc.features.iter().find(|f| f.id == s).map(|f| f.name.as_str()).unwrap_or_default();
        return Some(format!("source #{s} {name} {why}"));
    }
    None
}

/// One enabled feature's body, validated and seated; a boolean against the band is its other operand with an attachment.
fn build_feature(
    f: &Feature,
    design: &RingDesign,
    ctx: &BuildCtx,
    params: BuildParams,
    band: Option<Id>,
    values: &BTreeMap<Id, Value>,
    sketches: &BTreeMap<Id, Sketch>,
    frames: &BTreeMap<Id, brep::Placement>,
    who: &dyn Fn(Id) -> String,
    scope: &Scope,
) -> Result<Built> {
    if let Operation::Builder { key, on, params: settings } = &f.operation {
        return build_made(f, key, *on, settings, design, ctx, values, frames, who, scope.doc);
    }
    if let Operation::Pattern { sources, kind } = &f.operation {
        return pattern::build_sources(f, sources, kind, design, ctx, values, frames, who, scope);
    }
    if let Operation::Stored { recipe, sources, mesh } = &f.operation {
        return stored::build(f, recipe, sources, mesh, design, ctx, values, frames, who, scope.doc);
    }
    let mut notes = Vec::new();
    let mut frame = None;
    let mut attach = None;
    let against_band = match &f.operation {
        Operation::Boolean { a, b, kind } if band.is_some_and(|id| id == *a || id == *b) => Some((*a, *b, *kind)),
        _ => None,
    };
    // A moved part's frame moves with it.
    if let Operation::Transform { source, translation, rotation_deg } = &f.operation {
        if let Some(inner) = frames.get(source) {
            frame = Some(compose(&rotate_place(*translation, *rotation_deg)?, inner));
        }
    }
    // A part reshaped where it stands keeps the frame its source was seated by.
    if let Operation::Fillet { source, .. } | Operation::Chamfer { source, .. } | Operation::Shell { source, .. } | Operation::PressPull { source, .. } =
        &f.operation
    {
        frame = frames.get(source).copied();
    }
    let mut value = if let Some((a, b, kind)) = against_band {
        let band_id = band.unwrap_or_default();
        ensure!(a != b, "Boolean sources must be different");
        let other = if a == band_id { b } else { a };
        attach = Some(match kind {
            Boolean::Union => Attach::Join,
            Boolean::Subtract => {
                ensure!(
                    a == band_id,
                    "subtracting the procedural shank from a part is not supported; subtract the part from the shank to cut it"
                );
                Attach::Cut
            }
            Boolean::Intersect => anyhow::bail!(
                "intersecting with the procedural shank is not supported; Union joins a part to it and Subtract cuts one from it"
            ),
        });
        frame = frames.get(&other).cloned();
        values
            .get(&other)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("source feature #{other} is unavailable or suppressed"))?
    } else {
        body_for(&f.operation, values, sketches, frames, params, who, cuts(f), &mut notes)?
    };
    if let Value::Brep(body) = &value {
        let faults = body.validate();
        ensure!(faults.is_empty(), "generated invalid topology: {faults:?}");
    }
    if f.component.placement != Placement::Free {
        let seat = f.component.placement.seat_with(design, ctx.surface, &|id| host_frame(id, values, frames))?;
        (value, frame) = match value {
            Value::Brep(body) => (Value::Brep(maybe(brep::transform(&body, &seat), "Ring placement")?), Some(seat)),
            // A mesh's own frame, a stone's, moves with it.
            Value::Mesh(m) => (Value::Mesh(Arc::new(m.placed(&seat))), Some(frame.map_or(seat, |inner| compose(&seat, &inner)))),
        };
    }
    Ok(Built { value, frame, attach, notes })
}

/// The seat frame turned a quarter about its normal, so a stone's length runs round the ring at `spin` zero.
fn stone_frame(seat: &brep::Placement) -> brep::Placement {
    brep::Placement { x_axis: seat.y_axis, y_axis: seat.x_axis.map(|v| -v), z_axis: seat.z_axis, origin: seat.origin }
}

/// The frame feature `id` stands in so far in an evaluation: the one it was seated by, the world's for a part built free.
pub(crate) fn host_frame(id: Id, values: &BTreeMap<Id, Value>, frames: &BTreeMap<Id, brep::Placement>) -> Option<brep::Placement> {
    frames.get(&id).copied().or_else(|| values.contains_key(&id).then_some(brep::Placement::IDENTITY))
}

/// How far over a stone's girdle plane a floor probe starts down, mm.
const PROBE_ABOVE_MM: f64 = 8.0;
/// How far below the metal under a stone's centre a floor probe still reads metal, mm.
const PROBE_BELOW_MM: f64 = 6.0;

/// The surface round a stone in its own frame, bucketed over its girdle plane for straight-down probes above `below`.
struct Ground {
    faces: Vec<[[f64; 3]; 3]>,
    lo: [f64; 2],
    cell: f64,
    cols: usize,
    rows: usize,
    buckets: Vec<Vec<u32>>,
    below: f64,
}
impl Ground {
    fn new(mesh: &Mesh, frame: &brep::Placement, radius: f64, below: f64) -> Self {
        let local = |p: [f64; 3]| -> [f64; 3] {
            let d: [f64; 3] = std::array::from_fn(|k| p[k] - frame.origin[k]);
            let along = |axis: [f64; 3]| (0..3).map(|k| d[k] * axis[k]).sum::<f64>();
            [along(frame.x_axis), along(frame.y_axis), along(frame.z_axis)]
        };
        let faces: Vec<[[f64; 3]; 3]> = mesh
            .faces
            .iter()
            .filter_map(|f| {
                let (a, b, c) = mesh.triangle(f)?;
                let t = [local(a), local(b), local(c)];
                let near = t.iter().any(|p| p[0].hypot(p[1]) < radius) && t.iter().any(|p| p[2] > below);
                near.then_some(t)
            })
            .collect();
        let cell = 0.25;
        let lo = [-radius - cell, -radius - cell];
        let cols = ((2.0 * radius) / cell).ceil() as usize + 3;
        let mut buckets = vec![Vec::new(); cols * cols];
        for (i, t) in faces.iter().enumerate() {
            let (x0, x1) = (t.iter().map(|p| p[0]).fold(f64::MAX, f64::min), t.iter().map(|p| p[0]).fold(f64::MIN, f64::max));
            let (y0, y1) = (t.iter().map(|p| p[1]).fold(f64::MAX, f64::min), t.iter().map(|p| p[1]).fold(f64::MIN, f64::max));
            let span = |v0: f64, v1: f64, o: f64| (((v0 - o) / cell).floor().max(0.0) as usize, (((v1 - o) / cell).floor().max(0.0) as usize).min(cols - 1));
            let ((c0, c1), (r0, r1)) = (span(x0, x1, lo[0]), span(y0, y1, lo[1]));
            for r in r0..=r1.max(r0) {
                for c in c0..=c1.max(c0) {
                    if let Some(b) = buckets.get_mut(r * cols + c) {
                        b.push(i as u32);
                    }
                }
            }
        }
        Self { faces, lo, cell, cols, rows: cols, buckets, below }
    }

    /// The highest metal straight under point `p` of the girdle plane, in the stone's frame.
    fn floor(&self, p: [f64; 2]) -> Option<f64> {
        let (c, r) = (((p[0] - self.lo[0]) / self.cell).floor(), ((p[1] - self.lo[1]) / self.cell).floor());
        if c < 0.0 || r < 0.0 || c as usize >= self.cols || r as usize >= self.rows {
            return None;
        }
        let mut best: Option<f64> = None;
        for &i in &self.buckets[r as usize * self.cols + c as usize] {
            let [a, b, t] = self.faces[i as usize];
            let det = (b[0] - a[0]) * (t[1] - a[1]) - (t[0] - a[0]) * (b[1] - a[1]);
            if det.abs() < 1e-18 {
                continue;
            }
            let u = ((p[0] - a[0]) * (t[1] - a[1]) - (t[0] - a[0]) * (p[1] - a[1])) / det;
            let v = ((b[0] - a[0]) * (p[1] - a[1]) - (p[0] - a[0]) * (b[1] - a[1])) / det;
            const SLACK: f64 = 1e-9;
            if u < -SLACK || v < -SLACK || u + v > 1.0 + SLACK {
                continue;
            }
            let z = a[2] + (b[2] - a[2]) * u + (t[2] - a[2]) * v;
            if z <= PROBE_ABOVE_MM && z > self.below && best.is_none_or(|h| z > h) {
                best = Some(z);
            }
        }
        best
    }
}

/// Where the metal is under a stone in `frame`, and how far a pilot runs from its girdle past the bore.
fn seat_at(frame: &brep::Placement, placement: &Placement, design: &RingDesign, surface: Option<&Mesh>) -> builders::Seat {
    let dropped = surface.and_then(|mesh| Ground::new(mesh, frame, 1.0, -PROBE_ABOVE_MM).floor([0.0, 0.0]));
    let surface_z = dropped.unwrap_or(match placement {
        Placement::Ring { height_mm, .. } | Placement::Side { height_mm, .. } => -height_mm,
        Placement::Free | Placement::Relative { .. } => 0.0,
    });
    seat_over(frame, surface_z, design)
}

/// A stone in `frame` over metal `surface_z` down its axis, and how far a pilot runs from its girdle past the bore.
fn seat_over(frame: &brep::Placement, surface_z: f64, design: &RingDesign) -> builders::Seat {
    let (o, z) = (frame.origin, frame.z_axis);
    let s: [f64; 3] = std::array::from_fn(|k| o[k] + z[k] * surface_z);
    let r = s[0].hypot(s[1]);
    let outward = if r > 1e-9 { (z[0] * s[0] + z[1] * s[1]) / r } else { 0.0 };
    let through_mm = (outward > 0.75).then(|| -surface_z + (r - design.inner_radius_mm()).max(0.0) / outward + 0.6);
    builders::Seat { surface_z, through_mm }
}

/// The part stone `stone` sits on a face of, tessellated where it stands.
fn stood_on(doc: &Document, stone: Id, values: &BTreeMap<Id, Value>) -> Option<Mesh> {
    let Operation::Builder { on: Some(part), .. } = &doc.feature(stone)?.operation else { return None };
    tessellate(values.get(part)?.brep()?, 0.04).ok()
}

/// A builder's part: a stone seated by its own placement or on a part's face, or a setting made in the frame of the stone it stands on.
#[allow(clippy::too_many_arguments)]
fn build_made(
    f: &Feature,
    key: &str,
    on: Option<Id>,
    settings: &serde_json::Value,
    design: &RingDesign,
    ctx: &BuildCtx,
    values: &BTreeMap<Id, Value>,
    frames: &BTreeMap<Id, brep::Placement>,
    who: &dyn Fn(Id) -> String,
    doc: &Document,
) -> Result<Built> {
    let spec = builders::spec(key).ok_or_else(|| {
        anyhow::anyhow!("No builder called {key}; choose {}", builders::SPECS.iter().map(|s| s.key).collect::<Vec<_>>().join(", "))
    })?;
    if matches!(key, builders::SPLIT | builders::WINDOW) {
        ensure!(on.is_none() && f.component.placement == Placement::Free, "{} follows the band's ring angles; change its angle parameters to move it", spec.label);
        ensure!(key != builders::SPLIT || f.component.stage != Stage::Cast || !builders::sand(design), "a true split is two crests; judge it for lost wax");
    }
    let mut notes = Vec::new();
    let (gem, frame, seat) = if spec.on_stone {
        let stone = on.ok_or_else(|| anyhow::anyhow!("{} is built round a stone; choose the stone it stands on", spec.label))?;
        ensure!(f.component.placement == Placement::Free, "{} stands in its stone's frame; move the stone to move it", spec.label);
        let made = match values.get(&stone) {
            Some(Value::Mesh(m)) if m.key == builders::STONE => m,
            Some(_) => anyhow::bail!("{} is not a stone; a {} is built round a stone part", who(stone), spec.label.to_lowercase()),
            None => anyhow::bail!("source feature #{stone} is unavailable or suppressed"),
        };
        let gem = made.gem.ok_or_else(|| anyhow::anyhow!("{} carries no gem", who(stone)))?;
        (gem, frames.get(&stone).copied().unwrap_or(brep::Placement::IDENTITY), made.seat.unwrap_or_default())
    } else if let Some(part) = on {
        let gem = builders::gem_of(settings)?;
        ensure!(f.component.placement == Placement::Free, "A stone on a face of {} stands where that face is; its placement stays free", who(part));
        let seat = FaceSeat::of(settings)?.ok_or_else(|| anyhow::anyhow!("A stone standing on {} names no face of it to sit on", who(part)))?;
        let frame = face_seat_frame(&seat, part, values, frames, who, &mut notes)?;
        (gem, frame, seat_over(&frame, -seat.height_mm, design))
    } else {
        let gem = builders::gem_of(settings)?;
        let frame = match &f.component.placement {
            Placement::Free => brep::Placement::IDENTITY,
            p => stone_frame(&p.seat_with(design, ctx.surface, &|id| host_frame(id, values, frames))?),
        };
        (gem, frame, seat_at(&frame, &f.component.placement, design, ctx.surface))
    };
    // Claws and a bezel's wall reach the metal wherever they stand: the band, and the part their stone sits on.
    let (reach, below) = (gem.l_mm.max(gem.w_mm) * 0.5 + 3.0, seat.surface_z - PROBE_BELOW_MM);
    let mut grounds = Vec::new();
    if spec.on_stone {
        grounds.extend(ctx.surface.map(|mesh| Ground::new(mesh, &frame, reach, below)));
        grounds.extend(on.and_then(|stone| stood_on(doc, stone, values)).map(|mesh| Ground::new(&mesh, &frame, reach, below)));
    }
    let probe = |p: [f64; 2]| grounds.iter().filter_map(|g| g.floor(p)).reduce(f64::max);
    let floor: Option<crate::setting::Floor> = grounds.iter().any(|g| !g.faces.is_empty()).then_some(&probe as crate::setting::Floor);
    let bore = builders::Bore::of(design, &frame);
    let made = builders::build_in(key, gem, settings, seat, floor, Some(&bore))?;
    Ok(Built { value: Value::Mesh(Arc::new(made.placed(&frame))), frame: Some(frame), attach: None, notes })
}

pub fn evaluate(design: &RingDesign, lib: &AlphaLibrary, params: BuildParams) -> Result<Evaluated> {
    let never = std::sync::atomic::AtomicBool::new(false);
    evaluate_with(design, lib, params, &BuildCtx::new(&never))
}

/// [`evaluate_memo`] with nothing remembered.
pub fn evaluate_with(
    design: &RingDesign,
    lib: &AlphaLibrary,
    params: BuildParams,
    ctx: &BuildCtx,
) -> Result<Evaluated> {
    evaluate_memo(design, lib, params, ctx, Memo::default())
}

/// Evaluate the document feature by feature: a failure stays on its feature and skips what it feeds; `Err` for an unreadable document, a raised flag, or nothing at all.
pub fn evaluate_memo(
    design: &RingDesign,
    lib: &AlphaLibrary,
    params: BuildParams,
    ctx: &BuildCtx,
    memo: Memo,
) -> Result<Evaluated> {
    let doc = design.cad.as_ref().context("No CAD features")?;
    ensure!(doc.features.len() <= 256, "Too many CAD features");
    let mut ids = BTreeSet::new();
    for f in &doc.features {
        ensure!(ids.insert(f.id), "Duplicate feature #{}", f.id);
    }
    ensure!(
        doc.through
            .is_none_or(|id| doc.features.iter().any(|f| f.id == id)),
        "Rollback feature does not exist"
    );
    ensure!(
        doc.outputs
            .iter()
            .all(|id| doc.features.iter().any(|f| f.id == *id)),
        "An output references a missing feature"
    );
    for j in &doc.joints {
        ensure!(
            j.a != j.b
                && j.clearance_mm.is_finite()
                && j.clearance_mm >= 0.0
                && doc.features.iter().any(|f| f.id == j.a)
                && doc.features.iter().any(|f| f.id == j.b),
            "Joint references missing/identical parts or an invalid clearance"
        );
    }
    let _ = lib;
    let chord = part_chord(params);
    let bucket = u8::from(params.theta_steps >= 512);
    let sigs = signatures(doc, design, params, memo.surface_epoch);
    let scope = Scope { doc, memo, sigs: &sigs, chord, bucket };
    let who = |id: Id| doc.feature(id).map_or_else(|| format!("#{id}"), |f| format!("#{id} {}", f.name));
    let mut values: BTreeMap<Id, Value> = BTreeMap::new();
    let mut sketches: BTreeMap<Id, Sketch> = BTreeMap::new();
    let mut planes: Vec<WorkPlane> = Vec::new();
    let mut metadata = BTreeMap::new();
    // The frame each body was seated by, and each work plane's own.
    let mut frames: BTreeMap<Id, brep::Placement> = BTreeMap::new();
    // The attachment a boolean against the band stands for, by the boolean's id.
    let mut attached: BTreeMap<Id, Attach> = BTreeMap::new();
    let mut band: Option<Id> = None;
    let mut reports: Vec<FeatureReport> = Vec::new();
    let mut status: BTreeMap<Id, FeatureStatus> = BTreeMap::new();
    let mut available_outputs = Vec::new();
    for f in &doc.features {
        ctx.check()?;
        let mut report = FeatureReport {
            id: f.id,
            name: f.name.clone(),
            faces: 0,
            edges: 0,
            suppressed: !f.enabled,
            notes: Vec::new(),
            status: FeatureStatus::Ok,
        };
        if !f.enabled {
            // A suppressed feature passes the first body it consumes, and that body's frame, through.
            if let Some(id) = f.operation.consumes().first() {
                if let Some(value) = values.get(id).cloned() {
                    values.insert(f.id, value);
                    metadata.insert(f.id, f);
                    if let Some(frame) = frames.get(id).cloned() {
                        frames.insert(f.id, frame);
                    }
                }
            }
            report.status = FeatureStatus::Suppressed;
        } else if let Some(why) = skipped_by(f, &status, doc, |s| values.contains_key(&s) || sketches.contains_key(&s) || frames.contains_key(&s)) {
            report.status = FeatureStatus::Skipped(why);
        } else if let Operation::Plane { base, offset_mm } = &f.operation {
            // A work plane builds a frame and no body.
            match pattern::work_plane(f.id, base, *offset_mm, design, ctx.surface, &values, &frames, &mut report.notes) {
                Ok(plane) => {
                    frames.insert(f.id, plane.placement());
                    planes.push(plane);
                    metadata.insert(f.id, f);
                }
                Err(e) => report.status = FeatureStatus::Failed(format!("{e:#}")),
            }
        } else if let Operation::Sketch { sketch } = &f.operation {
            // A sketch on a face takes its plane from the face as built now, so what sweeps it follows the face.
            match laid(sketch, &values, &frames, &mut report.notes) {
                Ok(sketch) => {
                    sketches.insert(f.id, sketch);
                    metadata.insert(f.id, f);
                }
                Err(e) => report.status = FeatureStatus::Failed(format!("{e:#}")),
            }
        } else if matches!(f.operation, Operation::Band) {
            // The band is an anchor: it builds no body, and a boolean against it is an attachment.
            if band.is_some() {
                report.status = FeatureStatus::Failed("a document carries one procedural shank".into());
            } else {
                band = Some(f.id);
                metadata.insert(f.id, f);
            }
        } else {
            let sig = sigs[&f.id];
            let remembered = memo.cache.and_then(|c| c.lock().ok()?.body(sig));
            let outcome = match remembered {
                Some(outcome) => outcome,
                None => {
                    let outcome = Arc::new(
                        build_feature(f, design, ctx, params, band, &values, &sketches, &frames, &who, &scope).map_err(|e| format!("{e:#}")),
                    );
                    if let Some(Ok(mut c)) = memo.cache.map(Mutex::lock) {
                        c.keep_body(sig, outcome.clone());
                    }
                    outcome
                }
            };
            match &*outcome {
                Ok(built) => {
                    report.faces = built.value.faces();
                    report.edges = built.value.edges();
                    report.notes = built.notes.clone();
                    if let Some(frame) = built.frame {
                        frames.insert(f.id, frame);
                    }
                    if let Some(attach) = built.attach {
                        attached.insert(f.id, attach);
                    }
                    values.insert(f.id, built.value.clone());
                    metadata.insert(f.id, f);
                }
                Err(message) => report.status = FeatureStatus::Failed(message.clone()),
            }
        }
        status.insert(f.id, report.status.clone());
        reports.push(report);
        for id in f.operation.consumes() {
            available_outputs.retain(|v| *v != id);
        }
        if values.contains_key(&f.id) {
            available_outputs.push(f.id);
        }
        if doc.through == Some(f.id) {
            break;
        }
    }
    let output = if doc.through.is_some() {
        &available_outputs
    } else {
        &doc.outputs
    };
    let mut components = Vec::new();
    for id in output {
        ctx.check()?;
        let Some(value) = values.get(id) else {
            continue;
        };
        let f = metadata[id];
        let tessellated = match tessellated(value, sigs[id], bucket, chord, memo) {
            Ok(t) => t,
            Err(e) => {
                if let Some(r) = reports.iter_mut().find(|r| r.id == *id) {
                    r.status = FeatureStatus::Failed(format!("{e:#}"));
                }
                continue;
            }
        };
        components.push(EvaluatedComponent {
            id: *id,
            name: f.name.clone(),
            settings: f.component.clone(),
            body: value.brep().cloned().unwrap_or_else(Body::new),
            mesh: tessellated.mesh.clone(),
            edges: tessellated.edges.clone(),
            trace: tessellated.trace.clone(),
            attach: attached.get(id).copied().unwrap_or(f.component.attach),
            stage: f.component.stage,
            made: value.made().cloned(),
            frame: frames.get(id).copied().unwrap_or(brep::Placement::IDENTITY),
        });
    }
    // Nothing built, nothing failed and no band is not a ring.
    let failed = reports.iter().any(|r| matches!(r.status, FeatureStatus::Failed(_) | FeatureStatus::Skipped(_)));
    ensure!(!components.is_empty() || band.is_some() || failed, "No active CAD components");
    Ok(Evaluated {
        components,
        features: reports,
        band,
        planes,
        frames,
    })
}

pub fn tessellate(body: &Body, chord_mm: f64) -> Result<Mesh> {
    tessellate_traced(body, chord_mm).map(|(mesh, _)| mesh)
}
/// Tessellate and keep the kernel's triangle-to-face map through the weld and the stitch.
pub fn tessellate_traced(body: &Body, chord_mm: f64) -> Result<(Mesh, PartTrace)> {
    // Spline caps use angular sampling too; tighten it with export tolerance.
    let angle = (0.15 * (chord_mm / 0.04).sqrt()).clamp(0.01, 0.15);
    let display = brep::mesh::tessellate(
        body,
        TessellationTolerance::new(angle, 1e-7).with_chordal_deflection(chord_mm),
    );
    ensure!(
        display.missing_faces.is_empty(),
        "Kernel could not tessellate {} faces",
        display.missing_faces.len()
    );
    let face_ordinal: BTreeMap<u32, u32> = body
        .faces
        .iter()
        .enumerate()
        .map(|(i, (key, _))| (key.slot(), i as u32))
        .collect();
    let face_kind = body
        .faces
        .iter()
        .map(|(_, face)| SurfaceKind::of(body.surfaces.get(face.surface)))
        .collect();
    let mut tri_face = Vec::with_capacity(display.mesh.triangles.len());
    let mut mesh = Mesh::default();
    let mut index: BTreeMap<[i64; 3], Vec<u32>> = BTreeMap::new();
    let mut remap = Vec::new();
    let mut precise: Vec<[f64; 3]> = Vec::new();
    // Adjacent analytic faces carry independent normal vertices. Weld their
    // coincident coordinates before manifold checks and manufacturing export.
    for p in &display.mesh.positions {
        ensure!(
            p.iter().all(|v| v.is_finite()),
            "Non-finite solid tessellation"
        );
        let key = p.map(|v| (v * 1e6).floor() as i64);
        let mut found = None;
        // Adjacent cells matter: two coincident samples can straddle a grid
        // boundary. Welding by a rounded key alone leaves false open seams.
        'neighbors: for x in -1..=1 {
            for y in -1..=1 {
                for z in -1..=1 {
                    if let Some(ids) = index.get(&[key[0] + x, key[1] + y, key[2] + z]) {
                        for id in ids {
                            if precise[*id as usize]
                                .iter()
                                .zip(p)
                                .map(|(a, b)| (a - b).powi(2))
                                .sum::<f64>()
                                <= 1e-12
                            {
                                found = Some(*id);
                                break 'neighbors;
                            }
                        }
                    }
                }
            }
        }
        let id = found.unwrap_or_else(|| {
            let id = mesh.vertices.len() as u32;
            mesh.vertices
                .push(Vec3(p[0] as f32, p[1] as f32, p[2] as f32));
            precise.push(*p);
            index.entry(key).or_default().push(id);
            id
        });
        remap.push(id);
    }
    for (t, f) in display.mesh.triangles.iter().enumerate() {
        let f = f.map(|i| remap[i]);
        if f[0] != f[1] && f[1] != f[2] && f[2] != f[0] {
            mesh.faces.push(f);
            tri_face.push(display.triangle_faces.get(t).and_then(|k| face_ordinal.get(&k.slot()).copied()).unwrap_or(u32::MAX));
        }
    }
    ensure!(!mesh.faces.is_empty(), "Solid is empty");
    if !mesh.validate().watertight {
        stitch_chord_gaps(&mut mesh, body, chord_mm);
        tri_face.resize(mesh.faces.len(), u32::MAX);
    }
    if !mesh.validate().watertight {
        zip_chord_seams(&mut mesh, &mut tri_face, &precise, body, chord_mm);
    }
    // Cracks the earlier passes left open; after them, so every mesh they close is unchanged.
    if !mesh.validate().watertight {
        split_t_junctions(&mut mesh, &mut tri_face, &precise, chord_mm);
    }
    // Only what the three above leave open, so whatever they closed stays as they closed it.
    if !mesh.validate().watertight {
        cancel_twins(&mut mesh, &mut tri_face);
        fan_loft_t_junctions(&mut mesh, &precise, &mut tri_face);
        if !mesh.validate().watertight {
            stitch_chord_gaps(&mut mesh, body, chord_mm);
            tri_face.resize(mesh.faces.len(), u32::MAX);
        }
    }
    let validation = mesh.validate();
    ensure!(
        validation.watertight,
        "Solid tessellation has {} open and {} nonmanifold edges",
        validation.boundary_edges,
        validation.non_manifold_edges
    );
    mesh.normals = normals(&mesh);
    let vertices = body
        .vertices
        .iter()
        .map(|(_, v)| v.point)
        .collect();
    Ok((mesh, PartTrace { tri_face, positions: precise, face_kind, vertices, patches: Vec::new() }))
}
/// The kernel closes a revolved arc's periodic face with a strip of no width along its seam,
/// every triangle of it laid twice, once each way, which leaves the seam's edges four faces
/// apiece. Where some edge has more than two faces, every pair of triangles on the same three
/// vertices facing opposite ways is taken out: a pair encloses nothing, so the solid keeps its
/// volume, and each of its edges loses one face each way.
fn cancel_twins(mesh: &mut Mesh, tri_face: &mut Vec<u32>) {
    let mut uses: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for f in &mesh.faces {
        for k in 0..3 {
            let (a, b) = (f[k], f[(k + 1) % 3]);
            *uses.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    if uses.values().all(|n| *n <= 2) {
        return;
    }
    // A triangle by its corners in canonical order, and which way round it runs.
    let key = |f: &[u32; 3]| {
        let mut s = *f;
        s.sort_unstable();
        let r = f.iter().position(|v| *v == s[0]).unwrap_or(0);
        (s, f[(r + 1) % 3] == s[1])
    };
    let mut open: BTreeMap<([u32; 3], bool), Vec<usize>> = BTreeMap::new();
    let mut gone = vec![false; mesh.faces.len()];
    for (t, f) in mesh.faces.iter().enumerate() {
        let (corners, way) = key(f);
        if let Some(twin) = open.get_mut(&(corners, !way)).and_then(Vec::pop) {
            gone[twin] = true;
            gone[t] = true;
        } else {
            open.entry((corners, way)).or_default().push(t);
        }
    }
    if !gone.iter().any(|g| *g) {
        return;
    }
    let mut k = 0;
    mesh.faces.retain(|_| {
        k += 1;
        !gone[k - 1]
    });
    let mut k = 0;
    tri_face.retain(|_| {
        k += 1;
        !gone[k - 1]
    });
}
/// A loft through sections in planes that are not parallel meets a planar face along a straight
/// edge the face leaves whole and its ruled neighbour halves, or two ruled faces halve it
/// differently: an open seam whose corners lie on the other side's edges. Each open edge with
/// open corners lying on it, within [`T_JUNCTION_MM`], has its triangle fanned through them; no
/// vertex moves, so where the seam closes it closes on the corners both sides already had.
fn fan_loft_t_junctions(mesh: &mut Mesh, precise: &[[f64; 3]], tri_face: &mut Vec<u32>) {
    for _ in 0..8 {
        let mut uses: BTreeMap<(u32, u32), Vec<(usize, usize)>> = BTreeMap::new();
        for (t, f) in mesh.faces.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (f[k], f[(k + 1) % 3]);
                uses.entry((a.min(b), a.max(b))).or_default().push((t, k));
            }
        }
        if uses.values().any(|u| u.len() > 2) {
            return;
        }
        let open: Vec<(usize, usize)> = uses.values().filter(|u| u.len() == 1).map(|u| u[0]).collect();
        if open.is_empty() || open.len() > 12_000 {
            return;
        }
        let corners: BTreeSet<u32> = open.iter().flat_map(|(t, k)| [mesh.faces[*t][*k], mesh.faces[*t][(*k + 1) % 3]]).collect();
        let cell = |p: [f64; 3]| p.map(|v| (v / 0.05).floor() as i64);
        let mut grid: BTreeMap<[i64; 3], Vec<u32>> = BTreeMap::new();
        for c in &corners {
            grid.entry(cell(precise[*c as usize])).or_default().push(*c);
        }
        let mut split: BTreeMap<usize, (usize, Vec<u32>)> = BTreeMap::new();
        for (t, k) in open {
            if split.contains_key(&t) {
                continue;
            }
            let (a, b) = (mesh.faces[t][k], mesh.faces[t][(k + 1) % 3]);
            let (pa, pb) = (precise[a as usize], precise[b as usize]);
            let d = crate::mesh::sub(pb, pa);
            let length2: f64 = d.iter().map(|v| v * v).sum();
            if length2 <= 1e-18 {
                continue;
            }
            let (lo, hi) = (cell(std::array::from_fn(|i| pa[i].min(pb[i]))), cell(std::array::from_fn(|i| pa[i].max(pb[i]))));
            if (0..3).map(|i| (hi[i] - lo[i] + 1) as u64).product::<u64>() > 4096 {
                continue;
            }
            let mut on: Vec<(f64, u32)> = Vec::new();
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        for &c in grid.get(&[x, y, z]).into_iter().flatten() {
                            if c == a || c == b {
                                continue;
                            }
                            let e = crate::mesh::sub(precise[c as usize], pa);
                            let s = e.iter().zip(&d).map(|(e, d)| e * d).sum::<f64>() / length2;
                            let off: f64 = (0..3).map(|i| (e[i] - d[i] * s).powi(2)).sum::<f64>().sqrt();
                            if s > 1e-9 && s < 1.0 - 1e-9 && off <= T_JUNCTION_MM {
                                on.push((s, c));
                            }
                        }
                    }
                }
            }
            if !on.is_empty() {
                on.sort_by(|p, q| p.0.total_cmp(&q.0));
                split.insert(t, (k, on.into_iter().map(|(_, c)| c).collect()));
            }
        }
        if split.is_empty() {
            return;
        }
        for (t, (k, on)) in split {
            let f = mesh.faces[t];
            let (a, b, x) = (f[k], f[(k + 1) % 3], f[(k + 2) % 3]);
            let chain: Vec<u32> = std::iter::once(a).chain(on).chain(std::iter::once(b)).collect();
            mesh.faces[t] = [chain[0], chain[1], x];
            for w in chain[1..].windows(2) {
                mesh.faces.push([w[0], w[1], x]);
                tri_face.push(tri_face[t]);
            }
        }
    }
}
/// How far off an open edge an open corner may lie and still be taken for a corner on it, mm.
const T_JUNCTION_MM: f64 = 1e-6;
/// Where one face samples a shared spline edge more finely than its neighbour, the neighbour's open
/// edges have the finer side's open vertices lying along them: each open vertex joins the one open edge
/// it lies nearest (within twice the chord tolerance and a quarter of that edge's length, strictly
/// between its ends), and a triangle with vertices on its open edges is drawn again as the polygon
/// through all of them, ear by ear in its own plane, so no point moves and none is added. A triangle
/// whose polygon will not clip without folding, or whose ears would put an edge on a third triangle,
/// is left as it is; a three-edge gap still open is closed by its own triangle under [`SEAM_SLIVER_MM`]
/// tall, and the mesh is kept only if it closes. It runs after [`zip_chord_seams`] and reaches further.
fn split_t_junctions(mesh: &mut Mesh, tri_face: &mut Vec<u32>, at: &[[f64; 3]], chord_mm: f64) {
    use crate::mesh::{cross, norm, sub};
    if at.len() != mesh.vertices.len() {
        return;
    }
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let (faces, owners) = (mesh.faces.clone(), tri_face.clone());
    for _ in 0..8 {
        let mut count: HashMap<(u32, u32), usize> = HashMap::new();
        for f in &mesh.faces {
            for k in 0..3 {
                let (a, b) = (f[k], f[(k + 1) % 3]);
                *count.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        if count.values().any(|n| *n > 2) {
            break;
        }
        let open: Vec<(usize, usize)> = mesh
            .faces
            .iter()
            .enumerate()
            .flat_map(|(i, f)| (0..3).map(move |k| (i, k, f)))
            .filter(|(_, k, f)| count[&(f[*k].min(f[(*k + 1) % 3]), f[*k].max(f[(*k + 1) % 3]))] == 1)
            .map(|(i, k, _)| (i, k))
            .collect();
        if open.is_empty() || open.len() > 12_000 {
            break;
        }
        let ends: BTreeSet<u32> = open.iter().flat_map(|&(i, k)| [mesh.faces[i][k], mesh.faces[i][(k + 1) % 3]]).collect();
        // Each open vertex on the open edge it lies nearest: the face, which of its edges, and where along it.
        let mut along: BTreeMap<usize, [Vec<(f64, u32)>; 3]> = BTreeMap::new();
        for &m in &ends {
            let pm = at[m as usize];
            let mut best: Option<(f64, usize, usize, f64)> = None;
            for &(i, k) in &open {
                let f = mesh.faces[i];
                let (a, b) = (f[k], f[(k + 1) % 3]);
                if m == a || m == b {
                    continue;
                }
                let (pa, d) = (at[a as usize], sub(at[b as usize], at[a as usize]));
                let l2 = dot(d, d);
                if !(l2 > 1e-24) {
                    continue;
                }
                let t = dot(sub(pm, pa), d) / l2;
                let off = norm(sub(pm, std::array::from_fn(|j| pa[j] + d[j] * t)));
                if t > 1e-6 && t < 1.0 - 1e-6 && off <= (2.0 * chord_mm).min(0.25 * l2.sqrt()) && best.is_none_or(|x| off < x.0) {
                    best = Some((off, i, k, t));
                }
            }
            if let Some((_, i, k, t)) = best {
                along.entry(i).or_insert_with(|| [Vec::new(), Vec::new(), Vec::new()])[k].push((t, m));
            }
        }
        let mut made = false;
        for (i, mut sides) in along {
            let f = mesh.faces[i];
            let mut ring: Vec<u32> = Vec::new();
            for (k, side) in sides.iter_mut().enumerate() {
                ring.push(f[k]);
                side.sort_by(|x, y| x.0.total_cmp(&y.0));
                ring.extend(side.iter().map(|s| s.1));
            }
            // The triangle's own facing, which every ear must keep.
            let n0 = cross(sub(at[f[1] as usize], at[f[0] as usize]), sub(at[f[2] as usize], at[f[0] as usize]));
            if !(norm(n0) > 0.0) {
                continue;
            }
            let p = |v: u32| at[v as usize];
            let inside = |q: [f64; 3], t: [u32; 3]| {
                (0..3).all(|j| dot(cross(sub(p(t[(j + 1) % 3]), p(t[j])), sub(q, p(t[j]))), n0) > 0.0)
            };
            let mut left = ring.clone();
            let mut ears: Vec<[u32; 3]> = Vec::new();
            while left.len() > 3 {
                let n = left.len();
                let ear = (0..n).find(|&j| {
                    let t = [left[(j + n - 1) % n], left[j], left[(j + 1) % n]];
                    dot(cross(sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0]))), n0) > 0.0
                        && left.iter().all(|&v| t.contains(&v) || !inside(p(v), t))
                });
                let Some(j) = ear else { break };
                ears.push([left[(j + n - 1) % n], left[j], left[(j + 1) % n]]);
                left.remove(j);
            }
            if left.len() != 3 || dot(cross(sub(p(left[1]), p(left[0])), sub(p(left[2]), p(left[0]))), n0) <= 0.0 {
                continue;
            }
            ears.push([left[0], left[1], left[2]]);
            // No edge may end up on three triangles: an ear across the crack can rebuild one already there.
            let key = |a: u32, b: u32| (a.min(b), a.max(b));
            let mut delta: HashMap<(u32, u32), i64> = HashMap::new();
            for k in 0..3 {
                *delta.entry(key(f[k], f[(k + 1) % 3])).or_default() -= 1;
            }
            for t in &ears {
                for k in 0..3 {
                    *delta.entry(key(t[k], t[(k + 1) % 3])).or_default() += 1;
                }
            }
            if delta.iter().any(|(e, d)| count.get(e).copied().unwrap_or(0) as i64 + d > 2) {
                continue;
            }
            for (e, d) in delta {
                let n = count.entry(e).or_default();
                *n = (*n as i64 + d).max(0) as usize;
            }
            let face = tri_face[i];
            mesh.faces[i] = ears[0];
            for t in &ears[1..] {
                mesh.faces.push(*t);
                tri_face.push(face);
            }
            made = true;
        }
        if !made || mesh.validate().watertight {
            break;
        }
    }
    // What is left is a three-edge gap no split closes without folding, where a needle of the cap runs
    // along a concave arc or a sample zigzags across its chord: closed by its own triangle when it is
    // under a micron tall, a fold of a few square microns at most where the part would otherwise fail.
    if !mesh.validate().watertight {
        let mut half: BTreeMap<(u32, u32), usize> = BTreeMap::new();
        for f in &mesh.faces {
            for k in 0..3 {
                *half.entry((f[k], f[(k + 1) % 3])).or_default() += 1;
            }
        }
        let open: BTreeSet<(u32, u32)> = half.keys().filter(|(a, b)| !half.contains_key(&(*b, *a))).copied().collect();
        let mut taken: BTreeSet<(u32, u32)> = BTreeSet::new();
        for &(a, b) in &open {
            if taken.contains(&(a, b)) {
                continue;
            }
            let Some(&(_, c)) = open.range((b, 0)..=(b, u32::MAX)).find(|&&(_, c)| c != a && open.contains(&(c, a)) && !taken.contains(&(b, c)) && !taken.contains(&(c, a))) else { continue };
            let (pa, pb, pc) = (at[a as usize], at[b as usize], at[c as usize]);
            let longest = norm(sub(pa, pb)).max(norm(sub(pb, pc))).max(norm(sub(pc, pa)));
            if !(longest > 0.0) || norm(cross(sub(pb, pa), sub(pc, pa))) / longest > SEAM_SLIVER_MM {
                continue;
            }
            mesh.faces.push([a, c, b]);
            tri_face.push(u32::MAX);
            taken.extend([(a, b), (b, c), (c, a)]);
        }
    }
    if !mesh.validate().watertight {
        mesh.faces = faces;
        *tri_face = owners;
    }
}
/// Height under which a three-edge gap every other seam pass left is closed by its own triangle, mm.
const SEAM_SLIVER_MM: f64 = 1e-3;
/// Splits each open edge at the other side's samples within the chord tolerance of it; no vertex moves, and the mesh is kept only if it closes.
fn zip_chord_seams(mesh: &mut Mesh, tri_face: &mut Vec<u32>, precise: &[[f64; 3]], body: &Body, chord_mm: f64) {
    if !body.validate().is_empty() || precise.len() != mesh.vertices.len() {
        return;
    }
    let (faces, owners) = (mesh.faces.clone(), tri_face.clone());
    let at = |v: u32| precise[v as usize];
    let sub = |a: [f64; 3], b: [f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let cross = |a: [f64; 3], b: [f64; 3]| [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    for _ in 0..8 {
        let mut uses: BTreeMap<(u32, u32), Vec<(usize, u32, u32)>> = BTreeMap::new();
        for (i, f) in mesh.faces.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (f[k], f[(k + 1) % 3]);
                uses.entry((a.min(b), a.max(b))).or_default().push((i, a, b));
            }
        }
        if uses.values().any(|u| u.len() > 2) {
            break;
        }
        let open: Vec<(usize, u32, u32)> = uses.values().filter(|u| u.len() == 1).map(|u| u[0]).collect();
        if open.is_empty() || open.len() > 4_000 {
            break;
        }
        let rim: BTreeSet<u32> = open.iter().flat_map(|&(_, a, b)| [a, b]).collect();
        // Each sample joins the nearest open edge it lies along, by its place along that edge.
        let mut along: BTreeMap<usize, Vec<(f64, u32)>> = BTreeMap::new();
        for &v in &rim {
            let mut best: Option<(f64, usize, f64)> = None;
            for (k, &(_, a, b)) in open.iter().enumerate() {
                if v == a || v == b {
                    continue;
                }
                let (pa, d) = (at(a), sub(at(b), at(a)));
                let l2 = dot(d, d);
                if l2 <= 1e-24 {
                    continue;
                }
                let q = sub(at(v), pa);
                let t = dot(q, d) / l2;
                let off = sub(q, [d[0] * t, d[1] * t, d[2] * t]);
                let gap = dot(off, off).sqrt();
                if t > 1e-6 && t < 1.0 - 1e-6 && gap <= chord_mm && best.is_none_or(|b| gap < b.0) {
                    best = Some((gap, k, t));
                }
            }
            if let Some((_, k, t)) = best {
                along.entry(k).or_default().push((t, v));
            }
        }
        // One open edge per face per pass.
        let mut splits: BTreeMap<usize, (u32, u32, Vec<(f64, u32)>)> = BTreeMap::new();
        for (k, mut on) in along {
            let (i, a, b) = open[k];
            if splits.contains_key(&i) {
                continue;
            }
            let (pa, d) = (at(a), sub(at(b), at(a)));
            on.sort_by(|x, y| x.0.total_cmp(&y.0));
            let f = mesh.faces[i];
            let c = f.into_iter().find(|&v| v != a && v != b).unwrap_or(a);
            let n0 = cross(d, sub(at(c), pa));
            let chain: Vec<u32> = std::iter::once(a).chain(on.iter().map(|o| o.1)).chain(std::iter::once(b)).collect();
            if chain.windows(2).all(|w| dot(cross(sub(at(w[1]), at(w[0])), sub(at(c), at(w[0]))), n0) > 0.0) {
                splits.insert(i, (a, b, on));
            }
        }
        if splits.is_empty() {
            break;
        }
        let (mut faces_next, mut owners_next) = (Vec::with_capacity(mesh.faces.len() + 4 * splits.len()), Vec::with_capacity(mesh.faces.len()));
        for (i, f) in mesh.faces.iter().enumerate() {
            let owner = tri_face.get(i).copied().unwrap_or(u32::MAX);
            match splits.get(&i) {
                None => {
                    faces_next.push(*f);
                    owners_next.push(owner);
                }
                Some(&(a, b, ref on)) => {
                    let c = f.iter().copied().find(|&v| v != a && v != b).unwrap_or(a);
                    let chain: Vec<u32> = std::iter::once(a).chain(on.iter().map(|o| o.1)).chain(std::iter::once(b)).collect();
                    for w in chain.windows(2) {
                        faces_next.push([w[0], w[1], c]);
                        owners_next.push(owner);
                    }
                }
            }
        }
        mesh.faces = faces_next;
        *tri_face = owners_next;
        if mesh.validate().watertight {
            return;
        }
    }
    if !mesh.validate().watertight {
        mesh.faces = faces;
        *tri_face = owners;
    }
}
/// The kernel can refine one side of a shared spline boundary more than the
/// planar cap, leaving triangular slivers between two chord approximations.
/// Close only three-edge gaps whose entire width is within the requested chord
/// tolerance. No vertices move; larger/general holes remain export errors.
fn stitch_chord_gaps(mesh: &mut Mesh, body: &Body, chord_mm: f64) {
    if !body.validate().is_empty() {
        return;
    }
    let planes: Vec<_> = body
        .surfaces
        .iter()
        .filter_map(|(_, surface)| {
            if let brep::Surface::Plane(p) = surface {
                Some(*p)
            } else {
                None
            }
        })
        .collect();
    let mut edges: BTreeMap<(u32, u32), Vec<(u32, u32)>> = BTreeMap::new();
    let mut apex: BTreeMap<(u32, u32), u32> = BTreeMap::new();
    for f in &mesh.faces {
        for k in 0..3 {
            let (a, b) = (f[k], f[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_default().push((a, b));
            apex.insert((a, b), f[(k + 2) % 3]);
        }
    }
    if edges.values().any(|e| e.len() > 2) {
        return;
    }
    let mut boundary: BTreeSet<_> = edges
        .values()
        .filter(|e| e.len() == 1)
        .map(|e| e[0])
        .collect();
    if boundary.len() > 12_000 {
        return;
    }
    let mut adjacent: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (a, b) in &boundary {
        adjacent.entry(*a).or_default().push(*b);
    }
    let candidates: Vec<_> = boundary.iter().copied().collect();
    for (a, b) in candidates {
        if !boundary.contains(&(a, b)) {
            continue;
        }
        let Some(next) = adjacent.get(&b) else {
            continue;
        };
        for &c in next {
            if !boundary.contains(&(b, c)) || !boundary.contains(&(c, a)) || a == c {
                continue;
            }
            let Some((pa, pb, pc)) = mesh.triangle(&[a, b, c]) else {
                continue;
            };
            if !planes.iter().any(|p| {
                p.normal().is_some_and(|n| {
                    [pa, pb, pc].iter().all(|v| {
                        crate::mesh::sub(*v, p.origin)
                            .iter()
                            .zip(n)
                            .map(|(a, b)| a * b)
                            .sum::<f64>()
                            .abs()
                            < 1e-5
                    })
                })
            }) {
                continue;
            }
            let longest = [
                crate::mesh::norm(crate::mesh::sub(pa, pb)),
                crate::mesh::norm(crate::mesh::sub(pb, pc)),
                crate::mesh::norm(crate::mesh::sub(pc, pa)),
            ]
            .into_iter()
            .fold(0.0, f64::max);
            let twice_area = crate::mesh::norm(crate::mesh::cross(
                crate::mesh::sub(pb, pa),
                crate::mesh::sub(pc, pa),
            ));
            // A gap lying inside a face beside it is left to the zip.
            let gap = crate::mesh::cross(crate::mesh::sub(pc, pa), crate::mesh::sub(pb, pa));
            let folds = [(a, b), (b, c), (c, a)].iter().any(|edge| {
                let Some((p, q, w)) = apex.get(edge).and_then(|w| mesh.triangle(&[edge.0, edge.1, *w])) else { return false };
                let side = crate::mesh::cross(crate::mesh::sub(q, p), crate::mesh::sub(w, p));
                gap.iter().zip(side).map(|(x, y)| x * y).sum::<f64>() <= 0.0
            });
            if twice_area > 1e-12 && twice_area / longest.max(1e-12) <= chord_mm && !folds {
                mesh.faces.push([a, c, b]);
                boundary.remove(&(a, b));
                boundary.remove(&(b, c));
                boundary.remove(&(c, a));
                break;
            }
        }
    }
}
pub fn normals(mesh: &Mesh) -> Vec<Vec3> {
    let mut n = vec![[0.0_f64; 3]; mesh.vertices.len()];
    for f in &mesh.faces {
        if let Some((a, b, c)) = mesh.triangle(f) {
            let v = crate::mesh::cross(crate::mesh::sub(b, a), crate::mesh::sub(c, a));
            for &id in f {
                for k in 0..3 {
                    n[id as usize][k] += v[k];
                }
            }
        }
    }
    n.into_iter()
        .map(|v| {
            let len = crate::mesh::norm(v).max(1e-12);
            Vec3(
                (v[0] / len) as f32,
                (v[1] / len) as f32,
                (v[2] / len) as f32,
            )
        })
        .collect()
}
pub fn combined(e: &Evaluated, include_reference: bool) -> Mesh {
    let mut mesh = Mesh::default();
    for c in &e.components {
        if c.settings.reference && !include_reference {
            continue;
        }
        let offset = mesh.vertices.len() as u32;
        mesh.vertices.extend_from_slice(&c.mesh.vertices);
        mesh.normals.extend_from_slice(&c.mesh.normals);
        mesh.faces
            .extend(c.mesh.faces.iter().map(|f| f.map(|i| i + offset)));
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;
    fn design(ops: Vec<Operation>) -> RingDesign {
        let mut d = RingDesign::default();
        let mut doc = Document::default();
        for (i, op) in ops.into_iter().enumerate() {
            doc.append(Feature {
                id: i as u64 + 1,
                name: op.label().into(),
                enabled: true,
                operation: op,
                component: Component::default(),
            })
            .unwrap();
        }
        d.cad = Some(doc);
        d
    }
    #[test]
    fn analytic_primitives_and_hollow_box_are_closed_and_measured() {
        let lib = AlphaLibrary::builtin();
        let d = design(vec![
            Operation::Box { size: [10.0; 3] },
            Operation::Shell {
                source: 1,
                open_faces: vec![],
                thickness_mm: 1.0,
            },
        ]);
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        let mesh = &e.components[0].mesh;
        assert!(mesh.validate().watertight);
        assert!((mesh.volume_mm3() - 488.0).abs() < 0.01);
    }
    #[test]
    fn extrusion_uses_analytic_sketch_dimensions() {
        let d = design(vec![Operation::Extrude {
            sketch: Sketch::rectangle(6.0, 4.0).into(),
            height_mm: 3.0,
            draft_deg: 0.0,
        }]);
        let e = evaluate(&d, &AlphaLibrary::builtin(), BuildParams::default()).unwrap();
        assert!((e.components[0].mesh.volume_mm3() - 72.0).abs() < 0.01);
    }
    #[test]
    fn missing_sources_are_located_and_source_document_is_unchanged() {
        let d = design(vec![Operation::Fillet {
            source: 99,
            edges: vec![EdgeRef::bare(0)],
            radius_mm: 1.0,
        }]);
        let before = serde_json::to_string(&d).unwrap();
        let e = evaluate(&d, &AlphaLibrary::builtin(), BuildParams::default()).unwrap();
        assert!(e.components.is_empty());
        assert_eq!(e.failures().len(), 1);
        assert!(e.first_error().unwrap().contains("#99"), "{:?}", e.first_error());
        assert_eq!(before, serde_json::to_string(&d).unwrap());
    }
    #[test]
    fn primitives_revolve_loft_and_blends_produce_closed_meshes() {
        let mut section = Sketch::rectangle(2.0, 4.0);
        section.plane = crate::sketch::Workplane::section();
        for p in &mut section.points {
            p.xy[0] += 10.0;
        }
        let mut top = Sketch::rectangle(6.0, 4.0);
        top.plane.origin[2] = 5.0;
        let cases = vec![
            vec![Operation::Cylinder {
                radius_mm: 3.0,
                height_mm: 4.0,
            }],
            vec![Operation::Sphere { radius_mm: 3.0 }],
            vec![Operation::Torus {
                major_mm: 10.0,
                minor_mm: 1.0,
            }],
            vec![Operation::Revolve {
                sketch: section.into(),
                pivot: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                degrees: 360.0,
                in_plane: false,
            }],
            vec![Operation::Loft {
                sections: vec![Sketch::rectangle(8.0, 6.0).into(), top.into()],
            }],
            vec![
                Operation::Box { size: [8.0; 3] },
                Operation::Fillet {
                    source: 1,
                    edges: vec![EdgeRef::bare(0)],
                    radius_mm: 0.5,
                },
            ],
            vec![
                Operation::Box { size: [8.0; 3] },
                Operation::Chamfer {
                    source: 1,
                    edges: vec![EdgeRef::bare(0)],
                    base_face: FaceRef::bare(4),
                    distance_mm: 0.5,
                },
            ],
            vec![Operation::sweep(Sketch::circle(1.0), vec![[0.0; 3], [0.0, 0.0, 5.0]])],
        ];
        for ops in cases {
            let label = ops.last().unwrap().label();
            let d = design(ops);
            let e = evaluate(
                &d,
                &AlphaLibrary::builtin(),
                BuildParams {
                    theta_steps: 128,
                    profile_steps: 64,
                    refine: None,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| panic!("{label}: {e:#}"));
            assert!(
                e.components.iter().all(|c| c.mesh.validate().watertight),
                "{label}"
            );
        }
    }
    #[test]
    fn a_sweep_a_twist_and_a_loft_take_one_region_of_several() {
        use crate::sketch::{Geometry, RegionRef, Workplane};
        let lib = AlphaLibrary::builtin();
        // Three regions on the plane z = 0: a 2 mm square, a 3 mm square, and a 6 mm square round a 2 mm hole.
        let mut s = Sketch::default();
        s.add_rectangle([1.0, 1.0], [3.0, 3.0], false).unwrap();
        let three = s.add_rectangle([5.0, -1.5], [8.0, 1.5], false).unwrap()[0];
        let framed = s.add_rectangle([10.0, 10.0], [16.0, 16.0], false).unwrap()[0];
        s.add_rectangle([12.0, 12.0], [14.0, 14.0], false).unwrap();
        let regions = s.profile_regions().unwrap();
        assert_eq!(regions.len(), 3);
        let pick = |e: Id| Profile::Region { feature: 1, region: RegionRef::of(regions.iter().find(|r| r.entities[..r.rim].contains(&e)).unwrap()).unwrap() };
        // The sketch as feature #1 and `op` as #2: #2's volume and whether it closed, or why it failed.
        let run = |op: Operation| -> std::result::Result<(f64, bool), String> {
            let e = evaluate(&design(vec![Operation::Sketch { sketch: s.clone() }, op]), &lib, BuildParams::default()).unwrap();
            match e.status_of(2) {
                Some(FeatureStatus::Ok) => e.components.iter().find(|c| c.id == 2).map(|c| (c.mesh.volume_mm3(), c.mesh.validate().watertight)).ok_or_else(|| "no part".into()),
                other => Err(format!("{other:?}")),
            }
        };
        let near = |got: std::result::Result<(f64, bool), String>, want: f64| {
            let (v, closed) = got.unwrap_or_else(|e| panic!("{e}"));
            assert!(closed && (v - want).abs() < 1e-3 * want, "{v} against {want}");
        };
        // Swept 4 mm up the finger: the 3 mm square alone, and the framed square with its hole kept.
        let up = vec![[0.0; 3], [0.0, 0.0, 4.0]];
        near(run(Operation::sweep(pick(three), up.clone())), 9.0 * 4.0);
        near(run(Operation::sweep(pick(framed), up.clone())), (36.0 - 4.0) * 4.0);
        // The whole sketch is four loops, which a sweep never took.
        assert!(run(Operation::sweep(Profile::Feature { feature: 1 }, up)).unwrap_err().contains("4 separate loops"));
        // Twisted along a 5 mm line up the finger without a turn: the 3 mm square's prism.
        let mut line = Sketch { plane: Workplane::section(), ..Sketch::default() };
        let (a, b) = (line.point([0.0, 0.0]), line.point([0.0, 5.0]));
        line.entity(Geometry::Line { a, b });
        let twist = |from: Profile| Operation::twist(from, line.clone(), 0.0, 1.0);
        near(run(twist(pick(three))), 9.0 * 5.0);
        let holed = run(twist(pick(framed))).unwrap_err();
        assert!(holed.contains("Twisted sweep: the region of sketch #1 has 1 hole; it takes one closed loop"), "{holed}");
        // Lofted from the 3 mm square to the same square 5 mm over it: a prism again.
        let mut top = Sketch::rectangle(3.0, 3.0);
        top.plane.origin = [6.5, 0.0, 5.0];
        near(run(Operation::Loft { sections: vec![pick(three), top.clone().into()] }), 9.0 * 5.0);
        let holed = run(Operation::Loft { sections: vec![pick(framed), top.into()] }).unwrap_err();
        assert!(holed.contains("Loft: the region of sketch #1 has 1 hole; it takes one closed loop"), "{holed}");
    }

    /// A half round of radius `r` on the plane z = 0, and the id of its arc.
    fn arch(r: f64) -> (Sketch, Id) {
        let mut s = Sketch::default();
        let (c, a, b) = (s.point([0.0, 0.0]), s.point([r, 0.0]), s.point([-r, 0.0]));
        let id = s.entity(crate::sketch::Geometry::Arc { center: c, start: a, end: b });
        (s, id)
    }
    /// The low and high corners of a mesh's box.
    fn bounds(m: &Mesh) -> ([f64; 3], [f64; 3]) {
        m.vertices.iter().fold(([f64::MAX; 3], [f64::MIN; 3]), |(lo, hi), v| {
            let p = [f64::from(v.0), f64::from(v.1), f64::from(v.2)];
            (std::array::from_fn(|k| lo[k].min(p[k])), std::array::from_fn(|k| hi[k].max(p[k])))
        })
    }

    #[test]
    fn a_sweep_along_a_sketch_entity_follows_every_edit_to_it() {
        let lib = AlphaLibrary::builtin();
        // A 0.2 mm roll along an arch drawn as feature #1, lifted 0.3 mm off the arch's plane.
        let roll = |entity: Id, lift_mm: f64| Operation::Sweep { sketch: Sketch::circle(0.2).into(), path: SweepPath::Sketch { feature: 1, entity, lift_mm }, closed: false, twist_deg: 0.0, end_scale: 1.0 };
        let (four, entity) = arch(4.0);
        assert_eq!(roll(entity, 0.3).sources(), vec![1], "the sweep reads the sketch it runs along");
        // Every 0.3 mm round the arch: a half round of 4 mm is 42 runs and 43 stations, lifted onto z = 0.3.
        let (points, round) = sweep_path_points(&four, entity, 0.3).unwrap();
        assert!(!round && points.len() == 43 && points.iter().all(|p| (p[2] - 0.3).abs() < 1e-12 && (p[0].hypot(p[1]) - 4.0).abs() < 1e-9), "{points:?}");
        let cache = Mutex::new(Cache::default());
        let never = std::sync::atomic::AtomicBool::new(false);
        let run = |arch: &Sketch, op: Operation| -> std::result::Result<Mesh, String> {
            let e = evaluate_memo(&design(vec![Operation::Sketch { sketch: arch.clone() }, op]), &lib, BuildParams::default(), &BuildCtx::new(&never), Memo::new(&cache)).unwrap();
            match e.status_of(2) {
                Some(FeatureStatus::Ok) => Ok(e.components.iter().find(|c| c.id == 2).unwrap().mesh.clone()),
                other => Err(format!("{other:?}")),
            }
        };
        // The roll stands on the arch: round its top, over its plane by the lift, and Pappus's volume for its length.
        for (r, sketch) in [(4.0, four.clone()), (5.0, arch(5.0).0)] {
            let mesh = run(&sketch, roll(entity, 0.3)).unwrap();
            assert!(mesh.validate().watertight, "{r}");
            let (lo, hi) = bounds(&mesh);
            assert!((hi[1] - (r + 0.2)).abs() < 0.01 && (lo[2] - 0.1).abs() < 0.01 && (hi[2] - 0.5).abs() < 0.01, "{r}: {lo:?} {hi:?}");
            let want = std::f64::consts::PI * 0.04 * std::f64::consts::PI * r;
            assert!((mesh.volume_mm3() / want - 1.0).abs() < 0.01, "{r}: {} against {want}", mesh.volume_mm3());
        }
        // A whole circle closes the sweep round it: a torus.
        let mut hoop = Sketch::default();
        let (c, rim) = (hoop.point([0.0, 0.0]), hoop.point([4.0, 0.0]));
        let circle = hoop.entity(crate::sketch::Geometry::Circle { center: c, rim });
        let (points, round) = sweep_path_points(&hoop, circle, 0.0).unwrap();
        assert!(round && points.len() == 84, "{}", points.len());
        let torus = run(&hoop, roll(circle, 0.0)).unwrap();
        assert!(torus.validate().watertight);
        let want = std::f64::consts::PI * 0.04 * std::f64::consts::TAU * 4.0;
        assert!((torus.volume_mm3() / want - 1.0).abs() < 0.01, "{} against {want}", torus.volume_mm3());
        // A long curve widens its step to keep within the most stations; a polyline is its corners.
        let mut wide = Sketch::default();
        let (c, rim) = (wide.point([0.0, 0.0]), wide.point([12.0, 0.0]));
        let big = wide.entity(crate::sketch::Geometry::Circle { center: c, rim });
        let ids = [[0.0, 0.0], [3.0, 0.0], [3.0, 2.0]].map(|p| wide.point(p));
        let bent = wide.entity(crate::sketch::Geometry::Polyline { points: ids.to_vec(), closed: false });
        assert_eq!(sweep_path_points(&wide, big, 0.0).unwrap().0.len(), MAX_SWEEP_STATIONS - 1);
        assert_eq!(sweep_path_points(&wide, bent, 0.0).unwrap(), (vec![[0.0; 3], [3.0, 0.0, 0.0], [3.0, 2.0, 0.0]], false));
        // Refused by name: an entity the sketch does not hold, a sketch feature that is not there.
        assert!(run(&four, roll(99, 0.0)).unwrap_err().contains("the sketch has no entity #99"));
        let lost = Operation::Sweep { sketch: Sketch::circle(0.2).into(), path: SweepPath::Sketch { feature: 7, entity, lift_mm: 0.0 }, closed: false, twist_deg: 0.0, end_scale: 1.0 };
        assert!(run(&four, lost).unwrap_err().contains("sketch feature #7 is unavailable"));
        // Written as before when it follows stations, and as the sketch it reads when it follows one.
        let old = serde_json::json!({ "Sweep": { "sketch": Sketch::circle(1.0), "path": [[0.0, 0.0, 0.0], [0.0, 0.0, 5.0]] } });
        let op: Operation = serde_json::from_value(old.clone()).unwrap();
        assert!(matches!(&op, Operation::Sweep { path: SweepPath::Points(p), closed: false, .. } if p.len() == 2));
        assert_eq!(serde_json::to_value(&op).unwrap(), old);
        let text = serde_json::to_string(&roll(entity, 0.3)).unwrap();
        assert!(text.contains(&format!(r#""path":{{"feature":1,"entity":{entity},"lift_mm":0.3}}"#)), "{text}");
        assert_eq!(serde_json::to_string(&serde_json::from_str::<Operation>(&text).unwrap()).unwrap(), text);
    }

    #[test]
    fn a_sweep_closes_and_scales_through_the_kernel_and_twists_as_our_own() {
        let lib = AlphaLibrary::builtin();
        let run = |op: Operation| -> std::result::Result<f64, String> {
            let e = evaluate(&design(vec![op]), &lib, BuildParams::default()).unwrap();
            match e.status_of(1) {
                Some(FeatureStatus::Ok) => {
                    let mesh = &e.components[0].mesh;
                    assert!(mesh.validate().watertight);
                    Ok(mesh.volume_mm3())
                }
                other => Err(format!("{other:?}")),
            }
        };
        let sweep = |path: Vec<[f64; 3]>, closed: bool, twist_deg: f64, end_scale: f64| Operation::Sweep { sketch: Sketch::rectangle(1.0, 1.0).into(), path: path.into(), closed, twist_deg, end_scale };
        // Four stations round a square, closed: a mitred frame near the section's area times the length round.
        let square = vec![[10.0, -10.0, 0.0], [10.0, 10.0, 0.0], [-10.0, 10.0, 0.0], [-10.0, -10.0, 0.0]];
        let v = run(sweep(square.clone(), true, 0.0, 1.0)).unwrap();
        assert!((v / 80.0 - 1.0).abs() < 5e-3, "{v}");
        let v = run(sweep(square.clone(), true, 360.0, 1.0)).unwrap();
        assert!((v / 80.0 - 1.0).abs() < 0.01, "turned once round: {v}");
        // Open, turned a quarter and narrowed to half: the mean square of the scale times the prism.
        let v = run(sweep(vec![[0.0; 3], [0.0, 0.0, 6.0]], false, 90.0, 0.5)).unwrap();
        let want = 6.0 * (1.0 + 0.5 + 0.25) / 3.0;
        assert!((v / want - 1.0).abs() < 5e-3, "{v} against {want}");
        // Twisted, it is our own sweep, a mesh standing where the kernel stands the untwisted one.
        let part = |twist_deg: f64| {
            let op = Operation::Sweep { sketch: Sketch::rectangle(2.0, 1.5).into(), path: vec![[1.0, 2.0, 0.0], [1.0, 2.0, 6.0], [4.0, 2.0, 9.0]].into(), closed: false, twist_deg, end_scale: 1.0 };
            evaluate(&design(vec![op]), &lib, BuildParams::default()).unwrap().components.remove(0)
        };
        let (kernel, ours) = (part(0.0), part(1e-4));
        assert!(kernel.made.is_none() && ours.made.as_ref().is_some_and(|m| m.key == twist::TWIST));
        let ((a, b), (c, d)) = (bounds(&kernel.mesh), bounds(&ours.mesh));
        let apart = (0..3).map(|k| (a[k] - c[k]).abs().max((b[k] - d[k]).abs())).fold(0.0, f64::max);
        assert!(apart < 1e-3, "{a:?} {b:?} against {c:?} {d:?}");
        assert!((kernel.mesh.volume_mm3() / ours.mesh.volume_mm3() - 1.0).abs() < 1e-3);
        // Round a loop it keeps whole turns and its size; a path that ends where it starts is a loop too.
        let mut back = square.clone();
        back.push(square[0]);
        for (op, why) in [
            (sweep(square.clone(), true, 90.0, 1.0), "whole turns"),
            (sweep(back, false, 0.0, 0.5), "keeps its section's size"),
            (sweep(vec![[0.0; 3], [0.0, 0.0, 6.0]], true, 0.0, 1.0), "three stations at least"),
            (sweep(vec![[0.0; 3], [0.0, 0.0, 6.0]], false, 9000.0, 1.0), "ten turns"),
        ] {
            let why_not = run(op).unwrap_err();
            assert!(why_not.contains(why), "{why_not}");
        }
    }

    #[test]
    fn several_regions_of_one_branched_sketch_extrude_together_and_read_back_as_regions() {
        use crate::sketch::{Geometry, RegionRef};
        let lib = AlphaLibrary::builtin();
        // A 10 × 4 box split at x = 3 and x = 6: cells 3, 3 and 4 mm wide, which only a pick sweeps.
        let mut s = Sketch::default();
        s.add_rectangle([0.0, 0.0], [10.0, 4.0], false).unwrap();
        for x in [3.0, 6.0] {
            let (a, b) = (s.point([x, 0.0]), s.point([x, 4.0]));
            s.entity(Geometry::Line { a, b });
        }
        let regions = s.profile_regions().unwrap();
        assert_eq!(regions.len(), 3);
        let at = |x: f64| RegionRef::among(&regions, regions.iter().position(|r| r.contains([x, 2.0])).unwrap(), [x, 2.0]).unwrap();
        let run = |from: Profile| -> std::result::Result<f64, String> {
            let e = evaluate(&design(vec![Operation::Sketch { sketch: s.clone() }, Operation::Extrude { sketch: from, height_mm: 2.0, draft_deg: 0.0 }]), &lib, BuildParams::default()).unwrap();
            match e.status_of(2) {
                Some(FeatureStatus::Ok) => Ok(e.components.iter().find(|c| c.id == 2).unwrap().mesh.volume_mm3()),
                other => Err(format!("{other:?}")),
            }
        };
        let near = |v: f64, want: f64| assert!((v - want).abs() < 1e-6 * want, "{v} against {want}");
        // The outer two cells together, the middle left standing; one cell alone as before; a pick named twice counts once.
        let two = Profile::Regions { feature: 1, regions: vec![at(1.5), at(8.0)] };
        near(run(two.clone()).unwrap(), (12.0 + 16.0) * 2.0);
        near(run(Profile::Region { feature: 1, region: at(4.5) }).unwrap(), 24.0);
        near(run(Profile::Regions { feature: 1, regions: vec![at(8.0), at(8.0)] }).unwrap(), 32.0);
        assert!(run(Profile::Feature { feature: 1 }).unwrap_err().contains("joins 3 curves"));
        assert!(run(Profile::Regions { feature: 1, regions: vec![] }).unwrap_err().contains("names no region"));
        // Untagged serde reads each shape back as itself, and a whole sketch is still a whole sketch.
        for p in [two, Profile::Region { feature: 1, region: at(4.5) }, Profile::Feature { feature: 1 }] {
            let text = serde_json::to_string(&p).unwrap();
            assert_eq!(serde_json::from_str::<Profile>(&text).unwrap(), p, "{text}");
        }
    }

    #[test]
    fn subtract_overlapping_boxes_and_half_twist_are_closed() {
        let d = design(vec![
            Operation::Box { size: [8.0; 3] },
            Operation::Box {
                size: [4.0, 4.0, 12.0],
            },
            Operation::Boolean {
                a: 1,
                b: 2,
                kind: Boolean::Subtract,
            },
        ]);
        let e = evaluate(&d, &AlphaLibrary::builtin(), BuildParams::default()).unwrap();
        assert!((e.components[0].mesh.volume_mm3() - 384.0).abs() < 0.01);
        let d = design(vec![Operation::TwistedRing {
            major_mm: 10.0,
            radial_mm: 2.0,
            axial_mm: 4.0,
            turns: 0.5,
        }]);
        let e = evaluate(
            &d,
            &AlphaLibrary::builtin(),
            BuildParams {
                theta_steps: 128,
                profile_steps: 64,
                refine: None,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(e.components[0].mesh.validate().watertight);
    }
    #[test]
    fn cubic_extrusion_has_shared_closed_chords_and_correct_volume() {
        let mut s = Sketch::default();
        let p = [
            [-3.0, -2.0],
            [3.0, -2.0],
            [3.0, 2.0],
            [1.0, 4.0],
            [-1.0, 4.0],
            [-3.0, 2.0],
        ]
        .map(|p| s.point(p));
        s.entity(crate::sketch::Geometry::Line { a: p[0], b: p[1] });
        s.entity(crate::sketch::Geometry::Line { a: p[1], b: p[2] });
        s.entity(crate::sketch::Geometry::Bezier {
            points: [p[2], p[3], p[4], p[5]],
        });
        s.entity(crate::sketch::Geometry::Line { a: p[5], b: p[0] });
        let d = design(vec![Operation::Extrude {
            sketch: s.into(),
            height_mm: 3.0,
            draft_deg: 0.0,
        }]);
        let e = evaluate(&d, &AlphaLibrary::builtin(), BuildParams::default()).unwrap();
        let mesh = &e.components[0].mesh;
        assert!(mesh.validate().watertight);
        assert!((mesh.volume_mm3() - 90.0).abs() < 0.25);
        assert!(
            step::export(&e, "Cubic extrusion")
                .unwrap()
                .contains("B_SPLINE_SURFACE")
        );
    }
    #[test]
    fn a_profile_drawn_out_of_order_extrudes_and_two_loops_say_so() {
        let mut s = Sketch::default();
        let p = [[0.0, 0.0], [6.0, 0.0], [0.0, 4.0]].map(|p| s.point(p));
        s.entity(crate::sketch::Geometry::Line { a: p[0], b: p[1] });
        s.entity(crate::sketch::Geometry::Line { a: p[0], b: p[2] });
        s.entity(crate::sketch::Geometry::Line { a: p[2], b: p[1] });
        let extrude = |sketch: Sketch| Operation::Extrude {
            sketch: sketch.into(),
            height_mm: 2.0,
            draft_deg: 0.0,
        };
        let lib = AlphaLibrary::builtin();
        let e = evaluate(&design(vec![extrude(s.clone())]), &lib, BuildParams::default()).unwrap();
        assert!((e.components[0].mesh.volume_mm3() - 24.0).abs() < 1e-3);
        let round = evaluate(&design(vec![extrude(Sketch::circle(3.0))]), &lib, BuildParams::default()).unwrap();
        let volume = round.components[0].mesh.volume_mm3();
        assert!((volume - std::f64::consts::PI * 9.0 * 2.0).abs() < 0.3, "{volume}");
        let q = [[10.0, 0.0], [12.0, 0.0], [11.0, 2.0]].map(|p| s.point(p));
        s.entity(crate::sketch::Geometry::Polyline {
            points: q.to_vec(),
            closed: true,
        });
        let error = evaluate(&design(vec![extrude(s)]), &lib, BuildParams::default())
            .unwrap()
            .first_error()
            .unwrap();
        assert!(error.contains("2 separate loops"), "{error}");
    }
    #[test]
    fn a_traced_tessellation_names_the_face_and_kind_behind_every_triangle() {
        let d = design(vec![
            Operation::Box { size: [4.0, 6.0, 2.0] },
            Operation::Cylinder {
                radius_mm: 2.0,
                height_mm: 3.0,
            },
        ]);
        let e = evaluate(&d, &AlphaLibrary::builtin(), BuildParams::default()).unwrap();
        let cube = &e.components[0];
        assert_eq!(cube.trace.tri_face.len(), cube.mesh.faces.len());
        let faces: BTreeSet<_> = cube.trace.tri_face.iter().copied().collect();
        assert_eq!(faces.len(), 6, "{faces:?}");
        assert!(cube.trace.face_kind.iter().all(|k| *k == SurfaceKind::Plane));
        assert_eq!(cube.trace.vertices.len(), 8);
        // Every triangle of one face shares that face's plane normal.
        for (t, f) in cube.mesh.faces.iter().enumerate() {
            let (a, b, c) = cube.mesh.triangle(f).unwrap();
            let n = crate::mesh::cross(crate::mesh::sub(b, a), crate::mesh::sub(c, a));
            let face = cube.trace.face_of(t).unwrap() as usize;
            let same: Vec<_> = cube.trace.tri_face.iter().enumerate().filter(|(_, o)| **o as usize == face).map(|(i, _)| i).collect();
            for i in same {
                let (p, q, r) = cube.mesh.triangle(&cube.mesh.faces[i]).unwrap();
                let m = crate::mesh::cross(crate::mesh::sub(q, p), crate::mesh::sub(r, p));
                let dot: f64 = n.iter().zip(m).map(|(x, y)| x * y).sum();
                assert!(dot > 0.0, "face {face} mixes orientations");
            }
        }
        let kinds: BTreeSet<_> = e.components[1].trace.face_kind.iter().map(|k| format!("{k:?}")).collect();
        assert_eq!(kinds, BTreeSet::from(["Cylinder".to_string(), "Plane".to_string()]));
        assert_eq!(e.components[1].trace.positions.len(), e.components[1].mesh.vertices.len());
    }
    #[test]
    fn a_signed_reference_is_found_again_when_its_ordinal_moves_and_refused_when_its_edge_is_gone() {
        let cube = make::cuboid([-2.0; 3], [4.0; 3]).unwrap();
        let identity = brep::Placement::IDENTITY;
        let keys: Vec<_> = cube.edges.iter().map(|(k, _)| k).collect();
        let picked = EdgeRef::signed(&cube, 5, &identity);
        let expected = picked.signature.clone().unwrap();
        assert_eq!(expected.faces, [SurfaceKind::Plane, SurfaceKind::Plane]);
        assert_eq!(expected.curve, CurveKind::Line);
        let mut notes = Vec::new();
        assert_eq!(resolve_edge(&cube, &picked, &identity, &mut notes).unwrap(), keys[5]);
        assert!(notes.is_empty());
        // The same signature stored under the wrong ordinal finds its edge and says so.
        let moved = EdgeRef { ordinal: 0, signature: Some(expected.clone()) };
        let found = resolve_edge(&cube, &moved, &identity, &mut notes).unwrap();
        assert_eq!(found, keys[5], "{notes:?}");
        assert_eq!(notes.len(), 1, "{notes:?}");
        // A rim of a cylinder is no edge of a cube.
        let cylinder = make::cylinder([0.0; 3], 2.0, 3.0).unwrap();
        let rim = EdgeRef::signed(&cylinder, 0, &identity);
        assert_eq!(rim.signature.as_ref().unwrap().curve, CurveKind::Circle);
        let error = resolve_edge(&cube, &rim, &identity, &mut notes).err().unwrap().to_string();
        assert!(error.contains("no longer a circle"), "{error}");
        // A signature is taken in the part's own frame, so seating the part does not change it.
        let d = RingDesign::default();
        let seat = Placement::ring(37.0, 0.4);
        let placed = brep::transform(&cube, &seat.frame(&d).unwrap()).unwrap();
        let there = EdgeRef::signed(&placed, 5, &seat.frame(&d).unwrap()).signature.unwrap();
        assert!(expected.matches(&there), "{expected:?} vs {there:?}");
        assert!(expected.drift(&there) < 1e-6);
        // Faces answer the same way, with their outward normal.
        let top = FaceRef::signed(&cube, 5, &identity);
        let sig = top.signature.clone().unwrap();
        assert_eq!(sig.kind, SurfaceKind::Plane);
        assert!((crate::mesh::norm(sig.normal) - 1.0).abs() < 1e-9);
        let wrong = FaceRef { ordinal: 0, signature: Some(sig) };
        let face_keys: Vec<_> = cube.faces.iter().map(|(k, _)| k).collect();
        assert_eq!(resolve_face(&cube, &wrong, &identity, &mut notes).unwrap(), face_keys[5]);
    }
    #[test]
    fn a_ring_placement_frame_is_the_anchor_frame_it_replaced() {
        let d = RingDesign::default();
        let theta: f64 = 130.0;
        let height = 0.7;
        let a = theta.to_radians();
        let r = d.inner_radius_mm() + d.profile.thickness_mm + height;
        let old = rotate_place([r * a.cos(), r * a.sin(), 0.0], [0.0, 90.0, theta]).unwrap();
        let new = Placement::ring(theta, height).frame(&d).unwrap();
        for (p, q) in [(old.x_axis, new.x_axis), (old.y_axis, new.y_axis), (old.z_axis, new.z_axis), (old.origin, new.origin)] {
            assert!(p.iter().zip(q).all(|(x, y)| (x - y).abs() < 1e-12), "{p:?} vs {q:?}");
        }
        // The part's z stands out of the ring, its x runs along the finger, and the leans turn it in place.
        let out = Placement::ring(theta, 0.0).world(&d, [0.0, 0.0, 1.0]).unwrap();
        let origin = Placement::ring(theta, 0.0).world(&d, [0.0; 3]).unwrap();
        let radial = [a.cos(), a.sin(), 0.0];
        assert!((0..3).all(|k| (out[k] - origin[k] - radial[k]).abs() < 1e-12));
        let along = Placement::ring(theta, 0.0).world(&d, [1.0, 0.0, 0.0]).unwrap();
        assert!((along[2] - origin[2] + 1.0).abs() < 1e-12);
        let spun = Placement::Ring { theta_deg: theta, across_mm: 0.5, height_mm: 0.0, spin_deg: 90.0, tilt_deg: 0.0, cant_deg: 0.0, level: false };
        let x = spun.world(&d, [1.0, 0.0, 0.0]).unwrap();
        let o = spun.world(&d, [0.0; 3]).unwrap();
        assert!((o[2] - 0.5).abs() < 1e-12);
        // A quarter spin about the normal takes the part's x onto its y: the ring's tangent.
        let tangent = [-a.sin(), a.cos(), 0.0];
        assert!((0..3).all(|k| (x[k] - o[k] - tangent[k]).abs() < 1e-9), "{x:?} {o:?}");
        // The evaluated anchor of a shipped example is unchanged by the migration.
        let e = evaluate(&crate::cad::examples::design("solitaire").unwrap(), &AlphaLibrary::builtin(), BuildParams::default()).unwrap();
        let bezel = e.components.iter().find(|c| c.name == "Open bezel stock").unwrap();
        let (lo, hi) = bezel.mesh.bounds().unwrap();
        assert!(hi.1 > 9.0 && lo.1 > 8.0, "the bezel stands over the top of the ring: {lo:?} {hi:?}");
    }
    #[test]
    fn a_sketch_feature_is_extruded_by_id_and_a_sketch_on_a_face_stands_on_it() {
        let lib = AlphaLibrary::builtin();
        // A plain sketch, extruded twice by id: the sketch has no body, the extrusions do.
        let mut doc = Document::default();
        let add = |doc: &mut Document, id: Id, operation: Operation| {
            doc.append(Feature { id, name: operation.label().into(), enabled: true, operation, component: Component::default() }).unwrap();
        };
        add(&mut doc, 1, Operation::Sketch { sketch: Sketch::rectangle(4.0, 3.0) });
        add(&mut doc, 2, Operation::Extrude { sketch: Profile::Feature { feature: 1 }, height_mm: 2.0, draft_deg: 0.0 });
        add(&mut doc, 3, Operation::Revolve { sketch: Profile::Feature { feature: 1 }, pivot: [6.0, 0.0, 0.0], axis: [0.0, 1.0, 0.0], degrees: 360.0, in_plane: false });
        assert_eq!(doc.outputs, vec![2, 3], "a sketch is never an output");
        let mut d = RingDesign::default();
        d.cad = Some(doc.clone());
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        assert_eq!(e.features[0].faces, 0);
        let volumes: Vec<f64> = e.components.iter().map(|c| c.mesh.volume_mm3()).collect();
        assert!((volumes[0] - 24.0).abs() < 1e-3, "{volumes:?}");
        assert!(volumes[1] > 24.0, "{volumes:?}");
        // Text says which sketch a profile came from, and reads back the same.
        let text = serde_json::to_string(&doc.features[1].operation).unwrap();
        assert!(text.contains(r#""sketch":{"feature":1}"#), "{text}");
        assert_eq!(serde_json::to_string(&serde_json::from_str::<Operation>(&text).unwrap()).unwrap(), text);
        let inline: Operation = serde_json::from_str(r#"{"Extrude":{"sketch":{"name":"x","points":[],"entities":[]},"height_mm":1.0,"draft_deg":0.0}}"#).unwrap();
        let Operation::Extrude { sketch: Profile::Inline(s), .. } = inline else { panic!("an inline sketch stays inline") };
        assert_eq!(s.name, "x");
        // A disabled sketch takes its extrusions down with it, by name: skipped, since nothing failed.
        let mut off = doc.clone();
        off.features[0].enabled = false;
        d.cad = Some(off);
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        assert_eq!(e.status_of(1), Some(&FeatureStatus::Suppressed));
        for id in [2, 3] {
            assert_eq!(e.status_of(id), Some(&FeatureStatus::Skipped("source #1 Sketch was suppressed".into())));
        }
        assert!(e.failures().is_empty() && e.first_error().is_none());
        assert!(e.components.is_empty());
        // A sketch on the top face of a box extrudes outward from that face, wherever the box stands.
        let mut doc = Document::default();
        add(&mut doc, 1, Operation::Box { size: [6.0, 6.0, 4.0] });
        let seat = Placement::ring(90.0, 0.0);
        doc.features[0].component.placement = seat.clone();
        let mut d = RingDesign::default();
        d.cad = Some(doc.clone());
        let boxed = evaluate(&d, &lib, BuildParams::default()).unwrap();
        let body = &boxed.components[0].body;
        let frame = seat.frame(&d).unwrap();
        // The face whose outward normal is the part's own +z, found by signature in the part's frame.
        let top = (0..body.faces.len())
            .find(|i| face_signature(body, *i, &frame).is_some_and(|s| s.normal[2] > 0.9))
            .expect("a top face");
        let mut sketch = Sketch::rectangle(2.0, 2.0);
        sketch.plane.on_face = Some(crate::sketch::FaceAnchor { feature: 1, face: FaceRef::signed(body, top, &frame) });
        add(&mut doc, 2, Operation::Extrude { sketch: sketch.into(), height_mm: 1.5, draft_deg: 0.0 });
        assert_eq!(doc.features[1].operation.sources(), vec![1], "the face is a dependency");
        d.cad = Some(doc);
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        let boss = e.components.iter().find(|c| c.id == 2).unwrap();
        assert!((boss.mesh.volume_mm3() - 6.0).abs() < 1e-3);
        // The box's top face stands 2 mm out along the ring's radial at 90°: the boss starts there.
        let (lo, hi) = boss.mesh.bounds().unwrap();
        let top_r = d.inner_radius_mm() + d.profile.thickness_mm + 2.0;
        assert!((lo.1 as f64 - top_r).abs() < 1e-3 && (hi.1 as f64 - top_r - 1.5).abs() < 1e-3, "{lo:?} {hi:?} {top_r}");
    }
    #[test]
    fn a_faceted_operand_is_refused_before_the_kernel_is_asked() {
        let d = design(vec![
            Operation::TwistedRing { major_mm: 10.0, radial_mm: 2.0, axial_mm: 4.0, turns: 0.5 },
            Operation::Cylinder {
                radius_mm: 3.0,
                height_mm: 3.0,
            },
            Operation::Boolean {
                a: 1,
                b: 2,
                kind: Boolean::Union,
            },
        ]);
        let started = std::time::Instant::now();
        let params = BuildParams {
            theta_steps: 128,
            profile_steps: 96,
            ..BuildParams::default()
        };
        let e = evaluate(&d, &AlphaLibrary::builtin(), params).unwrap();
        let error = e.first_error().unwrap();
        assert!(error.contains("faceted solid"), "{error}");
        assert!(matches!(e.status_of(3), Some(FeatureStatus::Failed(_))));
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    }
    #[test]
    fn the_band_is_an_anchor_and_a_boolean_against_it_is_an_attachment() {
        let lib = AlphaLibrary::builtin();
        let cylinder = || Operation::Cylinder { radius_mm: 3.0, height_mm: 2.5 };
        let boolean = |a, b, kind| Operation::Boolean { a, b, kind };
        // Union(band, part): the part's body comes out as the boolean's, attached Join; the band builds nothing.
        let d = design(vec![Operation::Band, cylinder(), boolean(1, 2, Boolean::Union)]);
        let started = std::time::Instant::now();
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        assert!(started.elapsed().as_millis() < 2000, "no faceted band went into the kernel: {:?}", started.elapsed());
        assert_eq!(e.band, Some(1));
        assert_eq!(e.features[0].faces, 0);
        assert_eq!(e.components.len(), 1);
        assert_eq!((e.components[0].id, e.components[0].attach, e.components[0].stage), (3, Attach::Join, Stage::Cast));
        assert!((e.components[0].mesh.volume_mm3() - std::f64::consts::PI * 9.0 * 2.5).abs() < 0.3);
        assert!(!d.cad.as_ref().unwrap().replaces_band() && d.band_is_procedural());
        assert_eq!(d.cad.as_ref().unwrap().attachments(), vec![(3, Attach::Join, Stage::Cast)]);
        // Subtract(band, part) cuts; the other way round, and Intersect, are refused by name.
        let d = design(vec![Operation::Band, cylinder(), boolean(1, 2, Boolean::Subtract)]);
        assert_eq!(evaluate(&d, &lib, BuildParams::default()).unwrap().components[0].attach, Attach::Cut);
        let d = design(vec![Operation::Band, cylinder(), boolean(2, 1, Boolean::Subtract)]);
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        let error = e.first_error().unwrap();
        assert!(error.starts_with("Feature #3 — Subtract: subtracting the procedural shank"), "{error}");
        assert!(e.components.is_empty() && e.band == Some(1));
        let d = design(vec![Operation::Band, cylinder(), boolean(1, 2, Boolean::Intersect)]);
        let error = evaluate(&d, &lib, BuildParams::default()).unwrap().first_error().unwrap();
        assert!(error.contains("intersecting with the procedural shank"), "{error}");
        // A plain part beside the band keeps its component's own attach; a band alone is a ring with nothing on it.
        let mut d = design(vec![Operation::Band, cylinder()]);
        d.cad.as_mut().unwrap().features[1].component.attach = Attach::Cut;
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        assert_eq!((e.components.len(), e.components[0].attach), (1, Attach::Cut));
        let d = design(vec![Operation::Band]);
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        assert!(e.components.is_empty() && e.band == Some(1));
        assert!(d.band_is_procedural());
        // Without a Band feature the document is the whole ring, as the shipped examples are.
        let d = design(vec![cylinder()]);
        assert!(d.cad.as_ref().unwrap().replaces_band() && !d.band_is_procedural());
        assert!(RingDesign::default().band_is_procedural());
        let mut only_sketch = Document::default();
        only_sketch.append(Feature { id: 1, name: "s".into(), enabled: true, operation: Operation::Sketch { sketch: Sketch::rectangle(2.0, 2.0) }, component: Component::default() }).unwrap();
        assert!(!only_sketch.replaces_band(), "a sketch alone builds nothing and replaces nothing");
    }
    #[test]
    fn a_ring_placement_drops_onto_the_built_surface() {
        let lib = AlphaLibrary::builtin();
        let params = BuildParams { theta_steps: 256, profile_steps: 128, ..BuildParams::default() };
        // The reference-crest anchor buries a part's foot on a signet's shoulder; the surface drop does not.
        let heart = crate::templates::fixture("Heart signet").unwrap();
        let built = crate::mesh::try_build(&heart, &lib, params).unwrap();
        let seat = Placement::ring(45.0, 0.0);
        let reference = seat.frame(&heart).unwrap();
        let dropped = seat.frame_on(&heart, Some(&built.mesh)).unwrap();
        let radius = |p: [f64; 3]| p[0].hypot(p[1]);
        let (hit, normal) = surface_hit(&built.mesh, 45.0, 0.0).unwrap();
        let foot_gap = radius(dropped.origin) - radius(hit);
        assert!(foot_gap.abs() < 0.02, "the foot stands on the surface: {foot_gap:.4}");
        assert!((radius(hit) - radius(reference.origin)).abs() > 1.0, "the reference formula was millimetres off here: {:.2}", radius(hit) - radius(reference.origin));
        assert!(dropped.z_axis.iter().zip(normal).all(|(a, b)| (a - b).abs() < 1e-9), "z along the hit normal");
        assert!(dropped.x_axis[2] < -0.9, "x runs along the finger: {:?}", dropped.x_axis);
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        assert!(dot(dropped.x_axis, dropped.z_axis).abs() < 1e-9 && dot(dropped.y_axis, dropped.z_axis).abs() < 1e-9);
        // On a plain band the drop is the reference frame to a hundredth, and the stand-off rides the normal.
        let court = crate::templates::all().iter().find(|t| t.name == "Court band").unwrap().design();
        let built = crate::mesh::try_build(&court, &lib, params).unwrap();
        let seat = Placement::ring(90.0, 0.4);
        let a = seat.frame(&court).unwrap();
        let b = seat.frame_on(&court, Some(&built.mesh)).unwrap();
        assert!((0..3).all(|k| (a.origin[k] - b.origin[k]).abs() < 0.02), "{:?} vs {:?}", a.origin, b.origin);
        // The grid normal at the snapped crest row tilts by its neighbours' uneven spacing: 0.94° at 256x128.
        assert!((0..3).all(|k| (a.z_axis[k] - b.z_axis[k]).abs() < 0.02), "{:?} vs {:?}", a.z_axis, b.z_axis);
        // No surface, or a ray that misses, is the reference frame exactly.
        let c = seat.frame_on(&court, None).unwrap();
        assert!(a.origin == c.origin && a.x_axis == c.x_axis && a.y_axis == c.y_axis && a.z_axis == c.z_axis);
        let off = Placement::Ring { theta_deg: 90.0, across_mm: 40.0, height_mm: 0.4, spin_deg: 0.0, tilt_deg: 0.0, cant_deg: 0.0, level: false };
        assert_eq!(off.frame_on(&court, Some(&built.mesh)).unwrap().origin, off.frame(&court).unwrap().origin);
        // Evaluating with the surface in the context seats the body there.
        let mut d = court.clone();
        let mut doc = Document::default();
        doc.append(Feature { id: 1, name: "boss".into(), enabled: true, operation: Operation::Cylinder { radius_mm: 1.0, height_mm: 1.0 }, component: Component { placement: Placement::ring(90.0, 0.5), ..Default::default() } }).unwrap();
        d.cad = Some(doc);
        let never = std::sync::atomic::AtomicBool::new(false);
        let e = evaluate_with(&d, &lib, params, &BuildCtx { cancel: &never, surface: Some(&built.mesh) }).unwrap();
        let (lo, hi) = e.components[0].mesh.bounds().unwrap();
        let (hit, _) = surface_hit(&built.mesh, 90.0, 0.0).unwrap();
        assert!((lo.1 as f64 - hit[1]).abs() < 0.02 && (hi.1 as f64 - hit[1] - 1.0).abs() < 0.02, "{lo:?} {hi:?} on {hit:?}");
    }
    #[test]
    fn a_raised_flag_stops_the_evaluation_between_features() {
        let d = design(vec![Operation::Box { size: [4.0; 3] }]);
        let stop = std::sync::atomic::AtomicBool::new(true);
        let error = evaluate_with(
            &d,
            &AlphaLibrary::builtin(),
            BuildParams::default(),
            &BuildCtx { cancel: &stop, surface: None },
        )
        .err()
        .unwrap();
        assert_eq!(error.to_string(), CANCELLED);
    }
    #[test]
    fn a_component_reads_separate_and_cast_unless_the_file_says_otherwise() {
        let bare: Component = serde_json::from_str("{}").unwrap();
        assert_eq!(bare.attach, Attach::Separate);
        assert_eq!(bare.stage, Stage::Cast);
        assert_eq!(bare.blend_mm, 0.0);
        assert!(!bare.attaches());
        let joined = Component { attach: Attach::Join, stage: Stage::Bench, blend_mm: 0.3, ..Default::default() };
        let json = serde_json::to_value(&joined).unwrap();
        assert_eq!(json["attach"], "join");
        assert_eq!(json["stage"], "bench");
        assert_eq!(json["blend_mm"], 0.3);
        let back: Component = serde_json::from_value(json).unwrap();
        assert_eq!((back.attach, back.stage, back.blend_mm), (Attach::Join, Stage::Bench, 0.3));
        assert!(back.attaches());
        let cut: Component = serde_json::from_str(r#"{"attach": "cut"}"#).unwrap();
        assert!(cut.attaches());
        // A reference stone is never metal, whatever its attach says.
        let stone = Component { attach: Attach::Join, reference: true, ..Default::default() };
        assert!(!stone.attaches());
        // A v4 file folds its anchor into a placement and takes the new defaults beside it.
        let legacy: Component = serde_json::from_str(r#"{"ring_anchor_deg": 30.0, "anchor_height_mm": 0.5, "role": "Head"}"#).unwrap();
        assert_eq!(legacy.placement, Placement::ring(30.0, 0.5));
        assert_eq!(legacy.role, ComponentRole::Head);
        assert_eq!((legacy.attach, legacy.stage, legacy.blend_mm), (Attach::Separate, Stage::Cast, 0.0));
        // The shipped examples stay beside the band and build the same parts they did.
        for name in crate::cad::examples::NAMES.iter().filter(|n| !crate::cad::examples::design(n).unwrap().band_is_procedural()) {
            let d = crate::cad::examples::design(name).unwrap();
            let doc = d.cad.as_ref().unwrap();
            assert!(doc.features.iter().all(|f| f.component.attach == Attach::Separate && f.component.stage == Stage::Cast), "{name}");
            let json = serde_json::to_value(doc).unwrap();
            let back: Document = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(&back).unwrap(), json, "{name}");
            let e = evaluate(&d, &AlphaLibrary::builtin(), BuildParams::default()).unwrap();
            assert!(!e.components.is_empty(), "{name}");
            assert!(e.components.iter().all(|c| c.mesh.volume_mm3() > 0.001), "{name}");
            assert!(e.failures().is_empty() && e.features.iter().all(|r| r.status.is_ok()), "{name}: {:?}", e.failures());
        }
    }
    #[test]
    fn a_failed_feature_keeps_its_failure_and_takes_only_what_stands_on_it() {
        let lib = AlphaLibrary::builtin();
        let d = design(vec![
            Operation::Band,
            Operation::Cylinder { radius_mm: 3.0, height_mm: 2.5 },
            Operation::Fillet { source: 2, edges: vec![EdgeRef::bare(999)], radius_mm: 0.3 },
            Operation::Box { size: [4.0; 3] },
            Operation::Chamfer { source: 3, edges: vec![EdgeRef::bare(0)], base_face: FaceRef::bare(0), distance_mm: 0.2 },
        ]);
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        assert_eq!(e.band, Some(1));
        assert_eq!(e.status_of(1), Some(&FeatureStatus::Ok));
        assert_eq!(e.status_of(2), Some(&FeatureStatus::Ok));
        assert_eq!(e.status_of(4), Some(&FeatureStatus::Ok));
        let Some(FeatureStatus::Failed(message)) = e.status_of(3) else { panic!("{:?}", e.status_of(3)) };
        assert_eq!(message, "Edge 999 is unavailable; reselect after changing the source");
        let Some(FeatureStatus::Skipped(why)) = e.status_of(5) else { panic!("{:?}", e.status_of(5)) };
        assert_eq!(why, "source #3 Fillet failed");
        assert!(e.features.iter().all(|r| !r.suppressed && r.notes.is_empty()));
        assert_eq!(e.features.iter().filter(|r| r.status.is_ok()).count(), 3);
        // The box is the one output left standing; the skipped chamfer holds no body.
        assert_eq!(e.components.iter().map(|c| c.id).collect::<Vec<_>>(), vec![4]);
        assert!((e.components[0].mesh.volume_mm3() - 64.0).abs() < 1e-6);
        assert_eq!(e.failures(), vec![(3, "Edge 999 is unavailable; reselect after changing the source")]);
        assert_eq!(e.first_error().unwrap(), "Feature #3 — Fillet: Edge 999 is unavailable; reselect after changing the source");
        assert_eq!(e.status_of(9), None);
        // A sketch on a failed feature's face is skipped, and so is what sweeps it.
        let mut sketch = Sketch::rectangle(2.0, 2.0);
        sketch.plane.on_face = Some(crate::sketch::FaceAnchor { feature: 2, face: FaceRef::bare(0) });
        let d = design(vec![
            Operation::Box { size: [6.0; 3] },
            Operation::Fillet { source: 1, edges: vec![EdgeRef::bare(999)], radius_mm: 0.3 },
            Operation::Sketch { sketch },
            Operation::Extrude { sketch: Profile::Feature { feature: 3 }, height_mm: 1.0, draft_deg: 0.0 },
            Operation::Sphere { radius_mm: 1.0 },
        ]);
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        assert_eq!(e.status_of(3), Some(&FeatureStatus::Skipped("source #2 Fillet failed".into())));
        assert_eq!(e.status_of(4), Some(&FeatureStatus::Skipped("source #3 Sketch was skipped".into())));
        assert_eq!((e.failures().len(), e.components.iter().map(|c| c.id).collect::<Vec<_>>()), (1, vec![5]));
        // A document whose only body failed is still an evaluation, with the failure on the feature.
        let d = design(vec![Operation::Fillet { source: 99, edges: vec![EdgeRef::bare(0)], radius_mm: 1.0 }]);
        let e = evaluate(&d, &lib, BuildParams::default()).unwrap();
        assert!(e.components.is_empty() && e.band.is_none() && e.failures().len() == 1);
        // Document-level faults are still refused outright: a duplicate id, a missing output.
        let mut dup = design(vec![Operation::Box { size: [4.0; 3] }, Operation::Sphere { radius_mm: 1.0 }]);
        dup.cad.as_mut().unwrap().features[1].id = 1;
        assert!(evaluate(&dup, &lib, BuildParams::default()).unwrap_err().to_string().contains("Duplicate feature #1"));
        let mut gone = design(vec![Operation::Box { size: [4.0; 3] }]);
        gone.cad.as_mut().unwrap().outputs.push(7);
        assert!(evaluate(&gone, &lib, BuildParams::default()).unwrap_err().to_string().contains("missing feature"));
        // A second procedural shank is a failed feature, not a failed document.
        let e = evaluate(&design(vec![Operation::Band, Operation::Band]), &lib, BuildParams::default()).unwrap();
        assert_eq!((e.band, e.failures().len()), (Some(1), 1));
        // An empty document is not a ring.
        let e = evaluate(&design(vec![]), &lib, BuildParams::default()).unwrap_err().to_string();
        assert_eq!(e, "No active CAD components");
        // The status travels in the serialized report.
        let report: serde_json::Value = serde_json::to_value(&evaluate(&d, &lib, BuildParams::default()).unwrap().features).unwrap();
        assert_eq!(report[0]["status"]["Failed"].as_str().unwrap(), "Source feature #99 is unavailable or suppressed");
    }
    #[test]
    fn the_cache_reuses_unchanged_features_and_rebuilds_downstream_of_an_edit() {
        let lib = AlphaLibrary::builtin();
        let params = BuildParams { theta_steps: 256, profile_steps: 128, ..BuildParams::default() };
        let never = std::sync::atomic::AtomicBool::new(false);
        let ctx = BuildCtx::new(&never);
        let cache = Mutex::new(Cache::default());
        let memo = Memo::new(&cache);
        let tally = |cache: &Mutex<Cache>| {
            let c = cache.lock().unwrap();
            (c.hits(), c.misses())
        };
        let counts = || tally(&cache);
        let mut d = design(vec![
            Operation::Box { size: [8.0; 3] },
            Operation::Fillet { source: 1, edges: vec![EdgeRef::bare(0)], radius_mm: 0.5 },
            Operation::Cylinder { radius_mm: 2.0, height_mm: 3.0 },
        ]);
        // Cold: three bodies and two tessellations built.
        let a = evaluate_memo(&d, &lib, params, &ctx, memo).unwrap();
        assert_eq!(counts(), (0, 5));
        assert_eq!(cache.lock().unwrap().len(), 5);
        // Warm, unchanged: every lookup answers, and the result is the same bytes.
        let b = evaluate_memo(&d, &lib, params, &ctx, memo).unwrap();
        assert_eq!(counts(), (5, 5));
        assert!(a.components.iter().zip(&b.components).all(|(p, q)| p.mesh.vertices == q.mesh.vertices && p.mesh.faces == q.mesh.faces));
        assert_eq!(a.features.len(), b.features.len());
        // Editing the fillet rebuilds and re-tessellates it alone: the box and the cylinder answer.
        d.cad.as_mut().unwrap().features[1].operation = Operation::Fillet { source: 1, edges: vec![EdgeRef::bare(0)], radius_mm: 0.8 };
        let c = evaluate_memo(&d, &lib, params, &ctx, memo).unwrap();
        assert_eq!(counts(), (8, 7));
        assert!(c.components[0].mesh.volume_mm3() < b.components[0].mesh.volume_mm3());
        // Editing the box invalidates the fillet standing on it; the cylinder still answers.
        d.cad.as_mut().unwrap().features[0].operation = Operation::Box { size: [9.0; 3] };
        evaluate_memo(&d, &lib, params, &ctx, memo).unwrap();
        assert_eq!(counts(), (10, 10));
        // A rename, a material and an attachment build nothing, and the component carries the new ones.
        let post = &mut d.cad.as_mut().unwrap().features[2];
        post.name = "post".into();
        post.component.material = "Gold 18k".into();
        post.component.attach = Attach::Cut;
        let renamed = evaluate_memo(&d, &lib, params, &ctx, memo).unwrap();
        assert_eq!(counts(), (15, 10));
        let c = renamed.components.iter().find(|c| c.id == 3).unwrap();
        assert_eq!((c.name.as_str(), c.settings.material.as_str(), c.attach), ("post", "Gold 18k", Attach::Cut));
        // An export chord re-tessellates every output and rebuilds no body.
        let export = BuildParams { theta_steps: 1024, profile_steps: 384, ..params };
        evaluate_memo(&d, &lib, export, &ctx, memo).unwrap();
        assert_eq!(counts(), (18, 12));
        // Without a cache the same document evaluates to the same components.
        let plain = evaluate_with(&d, &lib, export, &ctx).unwrap();
        let cached = evaluate_memo(&d, &lib, export, &ctx, memo).unwrap();
        assert!(plain.components.iter().zip(&cached.components).all(|(p, q)| p.mesh.vertices == q.mesh.vertices && p.trace.tri_face == q.trace.tri_face));
        // A failure is remembered too, and a feature skipped behind it is never looked up.
        let mut broken = design(vec![
            Operation::Box { size: [8.0; 3] },
            Operation::Fillet { source: 1, edges: vec![EdgeRef::bare(999)], radius_mm: 0.5 },
            Operation::Chamfer { source: 2, edges: vec![EdgeRef::bare(0)], base_face: FaceRef::bare(0), distance_mm: 0.2 },
        ]);
        let fresh = Mutex::new(Cache::default());
        let memo = Memo::new(&fresh);
        let e = evaluate_memo(&broken, &lib, params, &ctx, memo).unwrap();
        assert!(matches!(e.status_of(2), Some(FeatureStatus::Failed(_))) && matches!(e.status_of(3), Some(FeatureStatus::Skipped(_))));
        assert_eq!(tally(&fresh), (0, 2));
        evaluate_memo(&broken, &lib, params, &ctx, memo).unwrap();
        assert_eq!(tally(&fresh), (2, 2));
        // A ring placement is re-seated on a new surface epoch and not otherwise.
        broken.cad.as_mut().unwrap().features.truncate(1);
        broken.cad.as_mut().unwrap().outputs = vec![1];
        broken.cad.as_mut().unwrap().features[0].component.placement = Placement::ring(90.0, 0.5);
        let seated = Mutex::new(Cache::default());
        let on = Memo::new(&seated).with_epoch(1);
        evaluate_memo(&broken, &lib, params, &ctx, on).unwrap();
        evaluate_memo(&broken, &lib, params, &ctx, on).unwrap();
        assert_eq!(tally(&seated), (2, 2));
        evaluate_memo(&broken, &lib, params, &ctx, on.with_epoch(2)).unwrap();
        assert_eq!(tally(&seated), (2, 4));
        // The epoch is the surface's own: bit-identical meshes agree, a moved vertex does not.
        let court = crate::templates::all().iter().find(|t| t.name == "Court band").unwrap().design();
        let built = crate::mesh::try_build(&court, &lib, params).unwrap();
        let again = crate::mesh::try_build(&court, &lib, params).unwrap();
        assert_eq!(surface_epoch(&built.mesh), surface_epoch(&again.mesh));
        let mut moved = built.mesh.clone();
        moved.vertices[7].1 += 1e-3;
        assert_ne!(surface_epoch(&built.mesh), surface_epoch(&moved));
        assert_ne!(surface_epoch(&built.mesh), surface_epoch(&Mesh::default()));
        // The entries are bounded, least recently used out first: a hit keeps an entry in.
        let mut c = Cache::default();
        for i in 0..(CACHE_ENTRIES as u64 + 3) {
            c.keep_body(i, Arc::new(Err(String::new())));
        }
        assert_eq!(c.len(), CACHE_ENTRIES);
        assert!(c.body(0).is_none() && c.body(3).is_some());
        c.keep_body(9_000, Arc::new(Err(String::new())));
        assert!(c.body(3).is_some() && c.body(4).is_none() && c.len() == CACHE_ENTRIES);
        c.clear();
        assert!(c.is_empty() && c.bytes() == 0 && c.hits() == 0);
        // The bytes are bounded too, and an entry over the whole bound is not kept and evicts nothing.
        let mut c = Cache::with_limits(8, 1000);
        let failure = |n: usize| Arc::new(Err("x".repeat(n)));
        c.keep_body(1, failure(400));
        c.keep_body(2, failure(400));
        assert_eq!((c.len(), c.bytes()), (2, 928));
        c.keep_body(3, failure(400));
        assert!(c.body(1).is_none() && c.body(2).is_some() && c.body(3).is_some() && c.bytes() == 928);
        c.keep_body(4, failure(2000));
        assert!(c.body(4).is_none() && c.len() == 2 && c.bytes() == 928);
        // A real tessellation is sized from its arrays.
        let mut c = Cache::default();
        let e = evaluate(&design(vec![Operation::Box { size: [4.0; 3] }]), &lib, params).unwrap();
        let box_ = &e.components[0];
        let t = Arc::new(Tessellated { mesh: box_.mesh.clone(), trace: box_.trace.clone(), edges: box_.edges.clone() });
        let arrays = t.bytes();
        assert!(arrays >= box_.mesh.faces.len() * 12 + box_.mesh.vertices.len() * 12, "{arrays}");
        c.keep_mesh((7, 0), t);
        assert_eq!(c.bytes(), 64 + arrays);
        // The GUI worker holds one across threads.
        fn shared<T: Send + Sync>() {}
        shared::<Mutex<Cache>>();
    }
}

#[cfg(test)]
mod sketch_tests {
    use super::*;
    use crate::sketch::{FaceAnchor, FaceFrame, Geometry, Workplane};
    use std::f64::consts::PI;
    use std::sync::atomic::AtomicBool;

    fn feature(id: Id, operation: Operation) -> Feature {
        Feature { id, name: operation.label().into(), enabled: true, operation, component: Component::default() }
    }
    fn design_of(features: Vec<Feature>, outputs: Vec<Id>) -> RingDesign {
        let mut doc = Document::default();
        for f in features {
            doc.append(f).unwrap();
        }
        assert_eq!(doc.outputs, outputs, "a face a sketch lies on stays an output");
        RingDesign { cad: Some(doc), ..RingDesign::default() }
    }
    fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
        a.iter().zip(b).map(|(x, y)| x * y).sum()
    }
    fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|k| a[k] - b[k])
    }
    /// The planar face whose outward normal, in the part's own frame, lies along `dir`.
    fn face_along(body: &Body, frame: &brep::Placement, dir: [f64; 3]) -> usize {
        (0..body.faces.len())
            .find(|i| face_signature(body, *i, frame).is_some_and(|s| s.kind == SurfaceKind::Plane && dot(s.normal, dir) > 0.99))
            .unwrap()
    }
    /// The frame of the planar face whose outward normal lies along `dir` in the world.
    fn frame_along(body: &Body, dir: [f64; 3]) -> FaceFrame {
        let face = body
            .faces
            .iter()
            .filter_map(|(k, _)| brep::planar_face_profile(body, k))
            .find(|p| dot(p.outward, dir) > 0.99)
            .unwrap();
        FaceFrame::of(&face).unwrap()
    }
    fn extrude(from: Profile, height_mm: f64) -> Operation {
        Operation::Extrude { sketch: from, height_mm, draft_deg: 0.0 }
    }

    #[test]
    fn an_extrusion_runs_either_way_off_its_plane_and_a_cut_below_it_clears_the_face_it_was_drawn_on() {
        let lib = AlphaLibrary::builtin();
        let params = BuildParams::default();
        let solid = |op: Operation| {
            let e = evaluate(&design_of(vec![feature(1, op.clone())], vec![1]), &lib, params).unwrap();
            assert!(e.failures().is_empty(), "{:?} {op:?}", e.failures());
            let m = e.components[0].mesh.clone();
            let z: Vec<f64> = e.components[0].trace.positions.iter().map(|p| p[2]).collect();
            (m.validate().watertight, m.volume_mm3(), z.iter().copied().fold(f64::INFINITY, f64::min), z.iter().copied().fold(f64::NEG_INFINITY, f64::max))
        };
        // A 2 × 1.5 rectangle, a washer and a drafted disc run the same volume down as up, mirrored in the plane.
        let mut washer = Sketch::circle(3.0);
        let (c, rim) = (washer.point([0.0, 0.0]), washer.point([2.0, 0.0]));
        washer.entity(Geometry::Circle { center: c, rim });
        let shapes = [(Sketch::rectangle(2.0, 1.5), 0.0), (Sketch::rectangle(2.0, 1.5), 5.0), (washer, 0.0), (Sketch::circle(1.0), 8.0)];
        for (s, draft) in shapes {
            let up = solid(Operation::Extrude { sketch: s.clone().into(), height_mm: 1.2, draft_deg: draft });
            let down = solid(Operation::Extrude { sketch: s.into(), height_mm: -1.2, draft_deg: draft });
            assert!(up.0 && down.0, "{up:?} {down:?}");
            assert!((up.1 - down.1).abs() < 1e-9 * up.1.max(1.0), "the same solid either way: {} against {}", up.1, down.1);
            assert!(up.2.abs() < 1e-9 && (up.3 - 1.2).abs() < 1e-9 && (down.2 + 1.2).abs() < 1e-9 && down.3.abs() < 1e-9, "{up:?} {down:?}");
        }
        assert!((solid(extrude(Sketch::rectangle(2.0, 1.5).into(), -1.0)).1 - 3.0).abs() < 1e-9);
        let flat = evaluate(&design_of(vec![feature(1, extrude(Sketch::rectangle(2.0, 1.5).into(), 0.0))], vec![1]), &lib, params).unwrap();
        assert!(flat.failures().iter().any(|(_, why)| why.contains("Height must be off its plane")), "{:?}", flat.failures());
        // A saved extrusion reads and writes as it always did, and one below its plane keeps its sign.
        let saved = r#"{"Extrude":{"sketch":{"feature":2},"height_mm":0.8,"draft_deg":0.0}}"#;
        let op: Operation = serde_json::from_str(saved).unwrap();
        assert!(matches!(op, Operation::Extrude { height_mm, .. } if height_mm == 0.8));
        assert_eq!(serde_json::to_string(&op).unwrap(), saved, "bit for bit");
        let below = serde_json::to_string(&extrude(Profile::Feature { feature: 2 }, -0.8)).unwrap();
        assert_eq!(below, saved.replace("0.8", "-0.8"));
        // A block joined to the Court band, and a 2 × 1.5 rectangle on its top face cut 1 mm into it.
        let params = BuildParams { theta_steps: 192, profile_steps: 96, refine: None, ..BuildParams::default() };
        let mut d = crate::templates::all().iter().find(|t| t.name == "Court band").unwrap().design();
        let mut block = feature(2, Operation::Box { size: [6.0, 4.0, 2.0] });
        block.component = Component { attach: Attach::Join, placement: Placement::ring(90.0, 0.0), ..Component::default() };
        d.cad = Some(design_of(vec![feature(1, Operation::Band), block], vec![1, 2]).cad.unwrap());
        let built = crate::mesh::build(&d, &lib, params);
        let c = built.parts.evaluated.as_ref().unwrap().components.iter().find(|c| c.id == 2).unwrap().clone();
        let top = face_along(&c.body, &c.frame, [0.0, 0.0, 1.0]);
        let mut rect = Sketch::rectangle(2.0, 1.5);
        rect.plane.on_face = Some(FaceAnchor { feature: 2, face: FaceRef::signed(&c.body, top, &c.frame) });
        let plane = sketch_plane(&rect, &c.body, &c.frame, &mut Vec::new()).unwrap();
        let n = plane.normal().unwrap();
        let cut = |attach: Attach| {
            let mut d = d.clone();
            let doc = d.cad.as_mut().unwrap();
            doc.append(feature(3, Operation::Sketch { sketch: rect.clone() })).unwrap();
            let mut f = feature(4, extrude(Profile::Feature { feature: 3 }, -1.0));
            f.component.attach = attach;
            doc.append(f).unwrap();
            crate::mesh::build(&d, &lib, params)
        };
        let after = cut(Attach::Cut);
        assert_eq!(after.parts.cut, 1, "{:?}", after.parts.notes);
        let taken = built.mesh.volume_mm3() - after.mesh.volume_mm3();
        assert!((taken - 3.0).abs() < 1e-6, "2 × 1.5 × 1 = 3 mm³ out of the block: {taken}");
        assert!(after.mesh.validate().watertight);
        // Nothing of the metal is left lying in the face over the cut's mouth.
        let skin = after.mesh.faces.iter().filter(|f| {
            let q: Vec<[f64; 3]> = f.iter().map(|i| after.mesh.vertices[*i as usize]).map(|v| [f64::from(v.0), f64::from(v.1), f64::from(v.2)]).collect();
            let centre: [f64; 3] = std::array::from_fn(|k| (q[0][k] + q[1][k] + q[2][k]) / 3.0 - plane.origin[k]);
            q.iter().all(|p| dot(sub(*p, plane.origin), n).abs() < 1e-4) && dot(centre, plane.x_axis).abs() < 0.95 && dot(centre, plane.y_axis).abs() < 0.7
        });
        assert_eq!(skin.count(), 0, "the cut opens through the face it was drawn on");
        // The cut's tool starts its clearance above the face; the same extrusion joined starts on it.
        let reach = |built: &crate::mesh::BuildResult| {
            let tool = built.parts.evaluated.as_ref().unwrap().components.iter().find(|c| c.id == 4).unwrap();
            let h: Vec<f64> = tool.trace.positions.iter().map(|p| dot(sub(*p, plane.origin), n)).collect();
            (h.iter().copied().fold(f64::INFINITY, f64::min), h.iter().copied().fold(f64::NEG_INFINITY, f64::max))
        };
        let (low, high) = reach(&after);
        assert!((low + 1.0).abs() < 1e-9 && (high - CUT_CLEAR_MM).abs() < 1e-9, "{low} .. {high}");
        let (low, high) = reach(&cut(Attach::Join));
        assert!((low + 1.0).abs() < 1e-9 && high.abs() < 1e-9, "{low} .. {high}");
        // A 1 mm square turned half round the face's own y axis into the block starts and ends clear of the face too.
        let mut square = Sketch::rectangle(1.0, 1.0);
        for p in &mut square.points {
            p.xy[0] += 1.0;
        }
        square.plane.on_face = rect.plane.on_face.clone();
        let mut d = d.clone();
        let doc = d.cad.as_mut().unwrap();
        doc.append(feature(3, Operation::Sketch { sketch: square })).unwrap();
        let mut turn = feature(4, Operation::Revolve { sketch: Profile::Feature { feature: 3 }, pivot: plane.origin, axis: plane.y_axis, degrees: 180.0, in_plane: false });
        turn.component.attach = Attach::Cut;
        doc.append(turn).unwrap();
        let turned = crate::mesh::build(&d, &lib, params);
        let taken = built.mesh.volume_mm3() - turned.mesh.volume_mm3();
        assert!((taken / PI - 1.0).abs() < 0.005, "π/2 × (1.5² − 0.5²) × 1 = π mm³ out of the block: {taken}");
        let lids = turned.mesh.faces.iter().filter(|f| {
            let q: Vec<[f64; 3]> = f.iter().map(|i| turned.mesh.vertices[*i as usize]).map(|v| [f64::from(v.0), f64::from(v.1), f64::from(v.2)]).collect();
            let centre: [f64; 3] = std::array::from_fn(|k| (q[0][k] + q[1][k] + q[2][k]) / 3.0 - plane.origin[k]);
            q.iter().all(|p| dot(sub(*p, plane.origin), n).abs() < 1e-4) && (dot(centre, plane.x_axis).abs() - 1.0).abs() < 0.45 && dot(centre, plane.y_axis).abs() < 0.45
        });
        assert_eq!(lids.count(), 0, "both mouths of the half ring open through the face");
    }

    #[test]
    fn a_sketch_on_a_face_stands_its_extrusion_there_and_follows_the_face() {
        let lib = AlphaLibrary::builtin();
        let params = BuildParams::default();
        let seat = Placement::ring(90.0, 0.0);
        let boxed = |h: f64| {
            let mut f = feature(1, Operation::Box { size: [8.0, 6.0, h] });
            f.component.placement = seat.clone();
            f
        };
        let d = design_of(vec![boxed(2.0)], vec![1]);
        let frame = seat.frame(&d).unwrap();
        let block = evaluate(&d, &lib, params).unwrap().components.remove(0).body;
        let top = face_along(&block, &frame, [0.0, 0.0, 1.0]);
        let anchor = FaceAnchor { feature: 1, face: FaceRef::signed(&block, top, &frame) };
        // A 2 mm circle on the top face, extruded 1 by a feature that names the sketch.
        let mut circle = Sketch::circle(1.0);
        circle.plane.on_face = Some(anchor.clone());
        let build = |h: f64| {
            let d = design_of(
                vec![boxed(h), feature(2, Operation::Sketch { sketch: circle.clone() }), feature(3, extrude(Profile::Feature { feature: 2 }, 1.0))],
                vec![1, 3],
            );
            let e = evaluate(&d, &lib, params).unwrap();
            assert!(e.failures().is_empty(), "{:?}", e.failures());
            e
        };
        let out = frame.z_axis;
        let down = out.map(|v| -v);
        let e = build(2.0);
        let face = frame_along(&e.components[0].body, out);
        let base = frame_along(&e.components[1].body, down).origin;
        let centre: [f64; 3] = std::array::from_fn(|k| frame.origin[k] + out[k]);
        assert!(sub(face.origin, centre).iter().all(|v| v.abs() < 1e-9), "{:?} vs {centre:?}", face.origin);
        assert!(sub(base, face.origin).iter().all(|v| v.abs() < 1e-6), "the base centre is the face centroid: {base:?} vs {:?}", face.origin);
        assert!(dot(face.x, frame.x_axis).abs() > 1.0 - 1e-12, "x runs along the 8 mm edge");
        // The plane a canvas would draw the sketch in, read straight off the box.
        let mut notes = Vec::new();
        let drawn = sketch_plane(&circle, &e.components[0].body, &frame, &mut notes).unwrap();
        assert!(sub(drawn.origin, face.origin).iter().all(|v| v.abs() < 1e-12) && notes.is_empty());
        assert!(dot(drawn.normal().unwrap(), out) > 1.0 - 1e-12 && dot(drawn.x_axis, face.x) > 1.0 - 1e-12);
        let post = &e.components[1].mesh;
        assert!(post.validate().watertight);
        assert!((post.volume_mm3() / PI - 1.0).abs() < 0.005, "{}", post.volume_mm3());
        // The box grows about its centre: its top rises half the growth and the post rises with it.
        for (h, rise) in [(3.0, 0.5), (4.0, 1.0)] {
            let moved = frame_along(&build(h).components[1].body, down).origin;
            let step = sub(moved, base);
            assert!((dot(step, out) - rise).abs() < 1e-9, "{h}: {step:?}");
            assert!(dot(step, frame.x_axis).abs() < 1e-9 && dot(step, frame.y_axis).abs() < 1e-9, "{h}: {step:?}");
        }
        // An inline sketch 2 mm off centre lands 2 mm along the longest edge, in the face.
        let mut square = Sketch::rectangle(2.0, 2.0);
        for p in &mut square.points {
            p.xy[0] += 2.0;
        }
        square.plane.on_face = Some(anchor.clone());
        let d = design_of(vec![boxed(2.0), feature(2, extrude(square.into(), 1.0))], vec![1, 2]);
        let e = evaluate(&d, &lib, params).unwrap();
        let foot = sub(frame_along(&e.components[1].body, down).origin, face.origin);
        assert!((dot(foot, frame.x_axis).abs() - 2.0).abs() < 1e-9, "{foot:?}");
        assert!(dot(foot, frame.y_axis).abs() < 1e-9 && dot(foot, out).abs() < 1e-9, "{foot:?}");
        // A workplane origin is an offset read in the face's frame.
        let mut lifted = Sketch::circle(1.0);
        lifted.plane = Workplane { origin: [0.0, 0.0, 0.5], on_face: Some(anchor), ..Workplane::default() };
        let d = design_of(vec![boxed(2.0), feature(2, extrude(lifted.into(), 1.0))], vec![1, 2]);
        let e = evaluate(&d, &lib, params).unwrap();
        let foot = sub(frame_along(&e.components[1].body, down).origin, face.origin);
        assert!((dot(foot, out) - 0.5).abs() < 1e-9, "{foot:?}");
    }

    #[test]
    fn a_revolution_read_in_its_sketch_plane_turns_about_a_line_that_follows_the_face() {
        let lib = AlphaLibrary::builtin();
        let params = BuildParams::default();
        let seat = Placement::ring(90.0, 0.0);
        let boxed = |h: f64| {
            let mut f = feature(1, Operation::Box { size: [8.0, 6.0, h] });
            f.component.placement = seat.clone();
            f
        };
        let d = design_of(vec![boxed(2.0)], vec![1]);
        let frame = seat.frame(&d).unwrap();
        let block = evaluate(&d, &lib, params).unwrap().components.remove(0).body;
        let top = face_along(&block, &frame, [0.0, 0.0, 1.0]);
        // A 1 mm square 1 to 2 mm out along the top face's x, turned half round the face's own y axis.
        let mut square = Sketch::rectangle(1.0, 1.0);
        for p in &mut square.points {
            p.xy[0] += 1.5;
        }
        square.plane.on_face = Some(FaceAnchor { feature: 1, face: FaceRef::signed(&block, top, &frame) });
        let plane = sketch_plane(&square, &block, &frame, &mut Vec::new()).unwrap();
        let turned = |h: f64, turn: &Operation| -> Result<(f64, [f64; 3]), String> {
            let d = design_of(vec![boxed(h), feature(2, Operation::Sketch { sketch: square.clone() }), feature(3, turn.clone())], vec![1, 3]);
            let e = evaluate(&d, &lib, params).unwrap();
            if let Some((_, why)) = e.failures().first() {
                return Err(why.to_string());
            }
            let c = e.components.into_iter().find(|c| c.id == 3).unwrap();
            let n = c.trace.positions.len() as f64;
            let mean: [f64; 3] = std::array::from_fn(|k| c.trace.positions.iter().map(|p| p[k]).sum::<f64>() / n);
            Ok((c.mesh.volume_mm3(), mean))
        };
        let local = Operation::Revolve { sketch: Profile::Feature { feature: 2 }, pivot: [0.0; 3], axis: [0.0, 1.0, 0.0], degrees: 180.0, in_plane: true };
        let world = Operation::Revolve { sketch: Profile::Feature { feature: 2 }, pivot: plane.origin, axis: plane.y_axis, degrees: 180.0, in_plane: false };
        // Where the face stands as drawn, the line read in its plane is the world line through the same place.
        let (v, at) = turned(2.0, &local).unwrap();
        let (w, world_at) = turned(2.0, &world).unwrap();
        assert!((v / (1.5 * PI) - 1.0).abs() < 0.005, "π/2 × (2² − 1²) × 1 = 1.5π mm³: {v}");
        assert!((v - w).abs() < 1e-9 * v && sub(at, world_at).iter().all(|d| d.abs() < 1e-9), "{at:?} vs {world_at:?}");
        // The box grows 2 mm about its centre: its top rises 1 mm, the line read in the face's plane rises with it and the ring it turns is the same.
        let out = frame.z_axis;
        let (v4, at4) = turned(4.0, &local).unwrap();
        let step = sub(at4, at);
        assert!((v4 - v).abs() < 1e-6 * v, "{v4} vs {v}");
        assert!((dot(step, out) - 1.0).abs() < 1e-6 && dot(step, frame.x_axis).abs() < 1e-6 && dot(step, frame.y_axis).abs() < 1e-6, "{step:?}");
        // The world line stays where it was drawn, a millimetre under the face, and a profile turns only about a line in its own plane.
        assert_eq!(turned(4.0, &world), Err("Revolution: unsupported or degenerate geometry".into()));
        // A build blind to the flag reads the plane's numbers as the world's: a line through the ring's centre, off the face, refused by name.
        let blind = Operation::Revolve { sketch: Profile::Feature { feature: 2 }, pivot: [0.0; 3], axis: [0.0, 1.0, 0.0], degrees: 180.0, in_plane: false };
        assert_eq!(turned(2.0, &blind), Err("Revolution: unsupported or degenerate geometry".into()));
        // Saved, a world revolution writes no flag and reads back as it was; one read in its plane says so.
        let text = serde_json::to_string(&Operation::Revolve { sketch: Profile::Feature { feature: 2 }, pivot: [0.0; 3], axis: [0.0, 0.0, 1.0], degrees: 90.0, in_plane: false }).unwrap();
        assert_eq!(text, r#"{"Revolve":{"sketch":{"feature":2},"pivot":[0.0,0.0,0.0],"axis":[0.0,0.0,1.0],"degrees":90.0}}"#);
        assert_eq!(serde_json::to_string(&serde_json::from_str::<Operation>(&text).unwrap()).unwrap(), text);
        let text = serde_json::to_string(&local).unwrap();
        assert!(text.ends_with(r#""degrees":180.0,"in_plane":true}}"#), "{text}");
        assert!(matches!(serde_json::from_str::<Operation>(&text).unwrap(), Operation::Revolve { in_plane: true, .. }));
    }

    #[test]
    fn a_face_gone_or_curved_fails_the_sketch_and_skips_what_sweeps_it() {
        let lib = AlphaLibrary::builtin();
        let params = BuildParams::default();
        let identity = brep::Placement::IDENTITY;
        let block = make::cuboid([-4.0, -3.0, -1.0], [8.0, 6.0, 2.0]).unwrap();
        let side = face_along(&block, &identity, [1.0, 0.0, 0.0]);
        let mut sketch = Sketch::rectangle(1.0, 1.0);
        sketch.plane.on_face = Some(FaceAnchor { feature: 1, face: FaceRef::signed(&block, side, &identity) });
        let doc = |first: Operation, sketch: Sketch| {
            design_of(
                vec![feature(1, first), feature(2, Operation::Sketch { sketch }), feature(3, extrude(Profile::Feature { feature: 2 }, 1.0))],
                vec![1, 3],
            )
        };
        let cube = || Operation::Box { size: [8.0, 6.0, 2.0] };
        let drum = || Operation::Cylinder { radius_mm: 3.0, height_mm: 2.0 };
        let e = evaluate(&doc(cube(), sketch.clone()), &lib, params).unwrap();
        assert!(e.failures().is_empty() && e.features[1].notes.is_empty(), "{:?}", e.failures());
        // The box turned into a drum has no face looking along x: the sketch fails and its extrusion is skipped.
        let e = evaluate(&doc(drum(), sketch.clone()), &lib, params).unwrap();
        let Some(FeatureStatus::Failed(why)) = e.status_of(2) else { panic!("{:?}", e.status_of(2)) };
        assert_eq!(why, &format!("Sketch face: Face {side} is no longer a Plane face; the source changed underneath, pick it again"));
        assert_eq!(e.status_of(3), Some(&FeatureStatus::Skipped("source #2 Sketch failed".into())));
        assert_eq!(e.components.iter().map(|c| c.id).collect::<Vec<_>>(), vec![1]);
        // A curved face is refused by its kind.
        let round = make::cylinder([0.0, 0.0, -1.0], 3.0, 2.0).unwrap();
        let wall = (0..round.faces.len())
            .find(|i| face_signature(&round, *i, &identity).is_some_and(|s| s.kind == SurfaceKind::Cylinder))
            .unwrap();
        sketch.plane.on_face = Some(FaceAnchor { feature: 1, face: FaceRef::signed(&round, wall, &identity) });
        let e = evaluate(&doc(drum(), sketch.clone()), &lib, params).unwrap();
        let Some(FeatureStatus::Failed(why)) = e.status_of(2) else { panic!("{:?}", e.status_of(2)) };
        assert_eq!(why, &format!("Sketch face {wall} of feature #1: sketch planes need a planar face: cylinder"));
        // A signature kept under the wrong ordinal is found again, and the sketch says so.
        let wrong = (side + 1) % block.faces.len();
        sketch.plane.on_face = Some(FaceAnchor { feature: 1, face: FaceRef { ordinal: wrong, ..FaceRef::signed(&block, side, &identity) } });
        let e = evaluate(&doc(cube(), sketch), &lib, params).unwrap();
        assert!(e.failures().is_empty(), "{:?}", e.failures());
        assert_eq!(
            e.features[1].notes,
            vec![format!("Face {wrong} is now face {side}; the source changed underneath and the same face was found again")]
        );
    }

    #[test]
    fn growing_the_box_rebuilds_what_stands_on_its_face_and_an_edit_elsewhere_does_not() {
        let lib = AlphaLibrary::builtin();
        let params = BuildParams::default();
        let never = AtomicBool::new(false);
        let ctx = BuildCtx::new(&never);
        let cache = Mutex::new(Cache::default());
        let memo = Memo::new(&cache);
        let counts = || {
            let c = cache.lock().unwrap();
            (c.hits(), c.misses())
        };
        let identity = brep::Placement::IDENTITY;
        let block = make::cuboid([-4.0, -3.0, -1.0], [8.0, 6.0, 2.0]).unwrap();
        let mut circle = Sketch::circle(1.0);
        let top = face_along(&block, &identity, [0.0, 0.0, 1.0]);
        circle.plane.on_face = Some(FaceAnchor { feature: 1, face: FaceRef::signed(&block, top, &identity) });
        let mut d = design_of(
            vec![
                feature(1, Operation::Box { size: [8.0, 6.0, 2.0] }),
                feature(2, Operation::Sketch { sketch: circle }),
                feature(3, extrude(Profile::Feature { feature: 2 }, 1.0)),
                feature(4, Operation::Cylinder { radius_mm: 1.0, height_mm: 2.0 }),
            ],
            vec![1, 3, 4],
        );
        let floor = |e: &Evaluated| e.components.iter().find(|c| c.id == 3).unwrap().mesh.bounds().unwrap().0 .2 as f64;
        // Cold: three bodies and three tessellations; a sketch holds no body.
        let e = evaluate_memo(&d, &lib, params, &ctx, memo).unwrap();
        assert_eq!(counts(), (0, 6));
        assert!((floor(&e) - 1.0).abs() < 1e-6);
        evaluate_memo(&d, &lib, params, &ctx, memo).unwrap();
        assert_eq!(counts(), (6, 6));
        // Growing the box rebuilds it and the extrusion on its face; the cylinder answers.
        d.cad.as_mut().unwrap().features[0].operation = Operation::Box { size: [8.0, 6.0, 3.0] };
        let e = evaluate_memo(&d, &lib, params, &ctx, memo).unwrap();
        assert_eq!(counts(), (8, 10));
        assert!((floor(&e) - 1.5).abs() < 1e-6, "the post rose with the face: {}", floor(&e));
        // An edit elsewhere rebuilds only itself.
        d.cad.as_mut().unwrap().features[3].operation = Operation::Cylinder { radius_mm: 1.5, height_mm: 2.0 };
        let e = evaluate_memo(&d, &lib, params, &ctx, memo).unwrap();
        assert_eq!(counts(), (12, 12));
        assert!((floor(&e) - 1.5).abs() < 1e-6);
        // The recipe of everything that reads the face carries the box's.
        let sigs = signatures(d.cad.as_ref().unwrap(), &d, params, 0);
        let mut grown = d.clone();
        grown.cad.as_mut().unwrap().features[0].operation = Operation::Box { size: [8.0, 6.0, 3.5] };
        let after = signatures(grown.cad.as_ref().unwrap(), &grown, params, 0);
        assert_eq!([1, 2, 3, 4].map(|id| sigs[&id] != after[&id]), [true, true, true, false]);
    }

    #[test]
    fn a_washer_extrudes_with_its_hole_and_separate_regions_as_separate_lumps() {
        let lib = AlphaLibrary::builtin();
        let export = BuildParams { theta_steps: 1024, profile_steps: 384, ..BuildParams::default() };
        let mut washer = Sketch::default();
        for r in [3.0, 2.0] {
            let centre = washer.point([0.0; 2]);
            let rim = washer.point([r, 0.0]);
            washer.entity(Geometry::Circle { center: centre, rim });
        }
        let expected = PI * (9.0 - 4.0) * 2.0;
        for inline in [true, false] {
            let d = if inline {
                design_of(vec![feature(2, extrude(washer.clone().into(), 2.0))], vec![2])
            } else {
                design_of(vec![feature(1, Operation::Sketch { sketch: washer.clone() }), feature(2, extrude(Profile::Feature { feature: 1 }, 2.0))], vec![2])
            };
            let e = evaluate(&d, &lib, export).unwrap();
            assert!(e.failures().is_empty(), "{:?}", e.failures());
            let c = &e.components[0];
            assert!(c.mesh.validate().watertight);
            assert_eq!(c.body.roots.len(), 1);
            let v = c.mesh.volume_mm3();
            assert!((v / expected - 1.0).abs() < 0.005, "{v} against {expected}");
        }
        // Drafted, the outer wall leans in and the hole's leans out: less metal, still closed.
        let d = design_of(vec![feature(1, Operation::Extrude { sketch: washer.into(), height_mm: 2.0, draft_deg: 5.0 })], vec![1]);
        let e = evaluate(&d, &lib, export).unwrap();
        assert!(e.failures().is_empty(), "{:?}", e.failures());
        let c = &e.components[0];
        assert!(c.mesh.validate().watertight && c.mesh.volume_mm3() < expected * 0.97, "{}", c.mesh.volume_mm3());
        // Two squares drawn as one sketch feature are two lumps of one body; drawn inline they are refused as before.
        let mut two = Sketch::default();
        for x in [0.0, 5.0] {
            let p = [[x, 0.0], [x + 2.0, 0.0], [x + 2.0, 2.0], [x, 2.0]].map(|p| two.point(p));
            two.entity(Geometry::Polyline { points: p.to_vec(), closed: true });
        }
        let d = design_of(vec![feature(1, Operation::Sketch { sketch: two.clone() }), feature(2, extrude(Profile::Feature { feature: 1 }, 1.5))], vec![2]);
        let e = evaluate(&d, &lib, export).unwrap();
        let c = &e.components[0];
        assert_eq!(c.body.roots.len(), 2);
        assert!(c.body.validate().is_empty() && c.mesh.validate().watertight);
        assert!((c.mesh.volume_mm3() - 12.0).abs() < 1e-6, "{}", c.mesh.volume_mm3());
        let d = design_of(vec![feature(1, extrude(two.into(), 1.5))], vec![1]);
        let error = evaluate(&d, &lib, export).unwrap().first_error().unwrap();
        assert!(error.contains("2 separate loops"), "{error}");
        // Revolved, a square with a square hole keeps a void on a full turn and opens through both caps on a half.
        let mut frame = Sketch { plane: Workplane::section(), ..Sketch::default() };
        for (lo, hi) in [([2.0, 0.0], [5.0, 4.0]), ([3.0, 1.0], [4.0, 3.0])] {
            let p = [lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]].map(|p| frame.point(p));
            frame.entity(Geometry::Polyline { points: p.to_vec(), closed: true });
        }
        for (degrees, share) in [(360.0, 1.0), (180.0, 0.5)] {
            let op = Operation::Revolve { sketch: frame.clone().into(), pivot: [0.0; 3], axis: [0.0, 0.0, 1.0], degrees, in_plane: false };
            let e = evaluate(&design_of(vec![feature(1, op)], vec![1]), &lib, export).unwrap();
            assert!(e.failures().is_empty(), "{degrees}: {:?}", e.failures());
            let c = &e.components[0];
            let expected = 70.0 * PI * share;
            assert!(c.mesh.validate().watertight, "{degrees}");
            assert!((c.mesh.volume_mm3() / expected - 1.0).abs() < 0.005, "{degrees}: {} against {expected}", c.mesh.volume_mm3());
        }
    }

    #[test]
    fn a_face_a_sketch_lies_on_is_read_and_never_consumed() {
        let mut anchored = Sketch::rectangle(1.0, 1.0);
        anchored.plane.on_face = Some(FaceAnchor { feature: 1, face: FaceRef::bare(4) });
        let on_face = extrude(anchored.clone().into(), 1.0);
        assert_eq!((on_face.sources(), on_face.consumes()), (vec![1], vec![]));
        let sketch = Operation::Sketch { sketch: anchored.clone() };
        assert_eq!((sketch.sources(), sketch.consumes()), (vec![1], vec![]));
        let by_id = extrude(Profile::Feature { feature: 2 }, 1.0);
        assert_eq!((by_id.sources(), by_id.consumes()), (vec![2], vec![2]));
        let twist = Operation::twist(Sketch::circle(0.5), anchored, 90.0, 1.0);
        assert_eq!((twist.sources(), twist.consumes()), (vec![1], vec![]));
        let fillet = Operation::Fillet { source: 3, edges: vec![EdgeRef::bare(0)], radius_mm: 0.2 };
        assert_eq!(fillet.sources(), fillet.consumes());
        // The edit funnel reads the anchor: the box cannot go while a sketch stands on it.
        let mut doc = Document::default();
        let mut sketch = Sketch::circle(1.0);
        sketch.plane.on_face = Some(FaceAnchor { feature: 1, face: FaceRef::bare(4) });
        doc.append(feature(1, Operation::Box { size: [4.0; 3] })).unwrap();
        doc.append(feature(2, Operation::Sketch { sketch })).unwrap();
        doc.append(feature(3, extrude(Profile::Feature { feature: 2 }, 1.0))).unwrap();
        assert_eq!(doc.dependents(1), vec![2, 3]);
        let error = doc.apply(&edit::CadEdit::Remove { id: 1 }).unwrap_err().to_string();
        assert!(error.contains("2 depend on it"), "{error}");
        assert_eq!(doc.outputs, vec![1, 3], "the box stays a part beside what stands on it");
    }

    #[test]
    fn every_edit_keeps_the_box_a_sketch_stands_on_among_the_outputs() {
        use edit::CadEdit;
        let lib = AlphaLibrary::builtin();
        let params = BuildParams::default();
        let seat = Placement::ring(90.0, 0.0);
        let mut block = feature(1, Operation::Box { size: [8.0, 6.0, 2.0] });
        block.component.placement = seat.clone();
        let d = design_of(vec![block.clone()], vec![1]);
        let body = evaluate(&d, &lib, params).unwrap().components.remove(0).body;
        let top = face_along(&body, &seat.frame(&d).unwrap(), [0.0, 0.0, 1.0]);
        let mut circle = Sketch::circle(1.0);
        circle.plane.on_face = Some(FaceAnchor { feature: 1, face: FaceRef::signed(&body, top, &seat.frame(&d).unwrap()) });
        let post = feature(2, extrude(circle.clone().into(), 1.0));
        let mut doc = Document::default();
        doc.apply(&CadEdit::Add { feature: block, after: None }).unwrap();
        doc.apply(&CadEdit::Add { feature: post, after: None }).unwrap();
        assert_eq!(doc.outputs, vec![1, 2], "added through the funnel");
        let parts = |doc: &Document| {
            let d = RingDesign { cad: Some(doc.clone()), ..RingDesign::default() };
            let e = evaluate(&d, &lib, params).unwrap();
            assert!(e.failures().is_empty(), "{:?}", e.failures());
            e.components.iter().map(|c| c.id).collect::<Vec<_>>()
        };
        assert_eq!(parts(&doc), vec![1, 2]);
        doc.apply(&CadEdit::Enable { id: 2, enabled: false }).unwrap();
        assert_eq!(parts(&doc), vec![1], "a suppressed post passes nothing through, and the box is still there");
        doc.apply(&CadEdit::Enable { id: 2, enabled: true }).unwrap();
        doc.apply(&CadEdit::Through { through: Some(2) }).unwrap();
        assert_eq!(parts(&doc), vec![1, 2], "rolled back to the post");
        doc.apply(&CadEdit::Through { through: None }).unwrap();
        // A post that consumed the box by a boolean gives it back when it only stands on it again.
        doc.apply(&CadEdit::Add { feature: feature(3, Operation::Cylinder { radius_mm: 0.5, height_mm: 4.0 }), after: Some(1) }).unwrap();
        doc.apply(&CadEdit::Operation { id: 2, operation: Operation::Boolean { a: 1, b: 3, kind: Boolean::Subtract } }).unwrap();
        assert_eq!(doc.outputs, vec![2]);
        doc.apply(&CadEdit::Operation { id: 2, operation: extrude(circle.into(), 1.0) }).unwrap();
        assert_eq!(doc.outputs, vec![2, 1, 3]);
        doc.apply(&CadEdit::Remove { id: 2 }).unwrap();
        assert_eq!(doc.outputs, vec![1, 3], "removing what stands on the box leaves the box");
    }
}

#[cfg(test)]
mod placement_kind_tests {
    use super::*;
    use crate::cad::edit::CadEdit;
    use crate::cad::pattern::{inverse, then};
    use crate::field::SideFacePick;
    use crate::library::{self, FORMAT_VERSION, PLAIN_FORMAT_VERSION};
    use crate::profile::{ProfileStyle, ShankKey, ShankKind};

    fn params() -> BuildParams {
        BuildParams { theta_steps: 256, profile_steps: 128, ..BuildParams::default() }
    }
    fn court() -> RingDesign {
        crate::templates::all().iter().find(|t| t.name == "Court band").unwrap().design()
    }
    fn ring(theta_deg: f64, across_mm: f64, height_mm: f64, tilt_deg: f64, level: bool) -> Placement {
        Placement::Ring { theta_deg, across_mm, height_mm, spin_deg: 0.0, tilt_deg, cant_deg: 0.0, level }
    }
    fn part(id: Id, name: &str, operation: Operation, placement: Placement) -> Feature {
        Feature { id, name: name.into(), enabled: true, operation, component: Component { placement, attach: Attach::Join, ..Component::default() } }
    }
    /// The design's parts on its band, the `Band` anchor first.
    fn with_parts(mut d: RingDesign, features: Vec<Feature>) -> RingDesign {
        let mut doc = Document::default();
        doc.append(Feature { id: 1, name: "Procedural shank".into(), enabled: true, operation: Operation::Band, component: Component::default() }).unwrap();
        for f in features {
            doc.append(f).unwrap();
        }
        d.cad = Some(doc);
        d
    }
    fn near(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() <= tol)
    }
    fn same_frame(a: &brep::Placement, b: &brep::Placement, tol: f64) -> bool {
        near(a.origin, b.origin, tol) && near(a.x_axis, b.x_axis, tol) && near(a.y_axis, b.y_axis, tol) && near(a.z_axis, b.z_axis, tol)
    }

    #[test]
    fn a_level_seat_lies_square_to_the_finger_and_changes_nothing_where_the_normal_is_level() {
        let lib = AlphaLibrary::builtin();
        let d = court();
        let built = crate::mesh::try_build(&d, &lib, params()).unwrap();
        let mesh = &built.mesh;
        // On the symmetric crest the swept normal is already level, so the levelled seat is the raw one to a few microns.
        let raw = ring(90.0, 0.0, -0.3, 0.0, false).frame_on(&d, Some(mesh)).unwrap();
        let level = ring(90.0, 0.0, -0.3, 0.0, true).frame_on(&d, Some(mesh)).unwrap();
        assert!(raw.z_axis[2].abs() < 1e-4, "the crest's normal lies across the finger: {:?}", raw.z_axis);
        assert_eq!(level.x_axis, [0.0, 0.0, -1.0]);
        assert_eq!((level.y_axis[2], level.z_axis[2], level.origin[2]), (0.0, 0.0, 0.0));
        assert!(same_frame(&raw, &level, 2e-4), "{raw:?} against {level:?}");
        // Off the crest the dome leans along the finger; a levelled seat leans round the ring in the plane z = across.
        let raw = ring(90.0, 1.2, 0.0, 0.0, false).frame_on(&d, Some(mesh)).unwrap();
        let leaned = ring(90.0, 1.2, 0.0, 38.0, true).frame_on(&d, Some(mesh)).unwrap();
        assert!(raw.z_axis[2] > 0.05, "the dome's normal leans along the finger: {:?}", raw.z_axis);
        assert_eq!(leaned.x_axis, [0.0, 0.0, -1.0]);
        assert_eq!((leaned.y_axis[2], leaned.z_axis[2], leaned.origin[2]), (0.0, 0.0, 1.2));
        let upright = ring(90.0, 1.2, 0.0, 0.0, true).frame_on(&d, Some(mesh)).unwrap();
        let turn = (0..3).map(|k| upright.z_axis[k] * leaned.z_axis[k]).sum::<f64>().acos().to_degrees();
        assert!((turn - 38.0).abs() < 1e-9, "the tilt turns z round the ring by 38°: {turn}");
        // With no surface the reference seat is already level, so `level` changes nothing bit for bit.
        for tilt in [0.0, 25.0] {
            let (a, b) = (ring(37.0, 0.4, 0.2, tilt, false).frame(&d).unwrap(), ring(37.0, 0.4, 0.2, tilt, true).frame(&d).unwrap());
            assert!(a.origin == b.origin && a.x_axis == b.x_axis && a.y_axis == b.y_axis && a.z_axis == b.z_axis);
        }
        // A spur seated level joins watertight and stands where its seat does.
        let spur = Operation::Extrude { sketch: crate::sketch::Sketch::circle(0.5).into(), height_mm: 2.6, draft_deg: 7.0 };
        let d = with_parts(court(), vec![part(2, "spur", spur, ring(60.0, 0.0, -0.4, 38.0, true))]);
        let built = crate::mesh::try_build(&d, &lib, params()).unwrap();
        assert!(built.report.validation.watertight && built.parts.notes.is_empty(), "{:?} {:?}", built.report.validation, built.parts.notes);
        let frame = built.parts.evaluated.as_ref().unwrap().components[0].frame;
        assert!(frame.x_axis == [0.0, 0.0, -1.0] && frame.z_axis[2] == 0.0 && frame.origin[2] == 0.0, "{frame:?}");
    }

    #[test]
    fn a_level_seat_is_the_raw_seat_on_the_mirrored_012_master() {
        let preset = crate::imported_base::PRESETS.iter().find(|p| p.id == "012").unwrap();
        let mut d = RingDesign::default();
        crate::imported_base::ImportedBase::attach(&mut d, crate::imported_base::sand_master(preset.load().unwrap()).unwrap()).unwrap();
        d.imported_base.as_mut().unwrap().sand_envelope = true;
        let built = crate::mesh::try_build(&d, &AlphaLibrary::default(), params()).unwrap();
        // Prunus's spur stations on the parting line: the shoulders, the table and the shank.
        for (theta, tilt) in [(45.0, 38.0), (135.0, -30.0), (90.0, 0.0), (0.0, 38.0)] {
            let raw = ring(theta, 0.0, -0.4, tilt, false).frame_on(&d, Some(&built.mesh)).unwrap();
            let level = ring(theta, 0.0, -0.4, tilt, true).frame_on(&d, Some(&built.mesh)).unwrap();
            assert_eq!((level.x_axis, level.z_axis[2], level.origin[2]), ([0.0, 0.0, -1.0], 0.0, 0.0), "{theta}°");
            let turn = (0..3).map(|k| raw.z_axis[k] * level.z_axis[k]).sum::<f64>().min(1.0).acos().to_degrees();
            let moved = (0..3).map(|k| (raw.origin[k] - level.origin[k]).powi(2)).sum::<f64>().sqrt();
            eprintln!("012 master at {theta}°: the raw normal tips {turn:.4}° off level, the seat moves {moved:.5} mm");
            assert!(turn < 0.1 && moved < 2e-3, "{theta}°: the mirrored master's normal is level already, to {turn:.4}° and {moved:.5} mm");
        }
    }

    #[test]
    fn a_ring_placement_writes_level_only_when_it_is_set() {
        let plain = serde_json::to_string(&ring(90.0, 0.0, 0.4, 0.0, false)).unwrap();
        assert!(!plain.contains("level"), "{plain}");
        let set = ring(90.0, 0.0, 0.4, 0.0, true);
        let text = serde_json::to_string(&set).unwrap();
        assert!(text.ends_with(r#""level":true}"#), "{text}");
        assert_eq!(serde_json::from_str::<Placement>(&text).unwrap(), set);
        assert_eq!(serde_json::from_str::<Placement>(r#"{"kind":"ring","theta_deg":90.0}"#).unwrap(), Placement::ring(90.0, 0.0));
        let relative: Placement = serde_json::from_str(r#"{"kind":"relative","part":4}"#).unwrap();
        assert_eq!(relative, Placement::Relative { part: 4, at: [0.0; 3], rotation_deg: [0.0; 3] });
        let side: Placement = serde_json::from_str(r#"{"kind":"side","theta_deg":30.0,"radius_mm":10.5}"#).unwrap();
        assert_eq!(side, Placement::Side { theta_deg: 30.0, radius_mm: 10.5, face: SideFacePick::Wider, height_mm: 0.0, spin_deg: 0.0, tilt_deg: 0.0 });
        assert_eq!((Placement::Free.sources(), relative.sources(), side.sources()), (vec![], vec![4], vec![]));
    }

    /// A capsule seated on the top of the Court band at `bore` and a spine standing in its frame.
    fn capsule_and_spine(bore: f64) -> RingDesign {
        let mut d = court();
        d.size = crate::resize::size_from_bore(bore).unwrap();
        with_parts(d, vec![
            part(2, "capsule", Operation::Cylinder { radius_mm: 1.5, height_mm: 2.0 }, Placement::ring(90.0, 0.8)),
            part(3, "spine", Operation::Cylinder { radius_mm: 0.3, height_mm: 1.2 }, Placement::Relative { part: 2, at: [0.6, -0.2, 1.4], rotation_deg: [10.0, 35.0, -20.0] }),
        ])
    }

    #[test]
    fn a_relative_part_follows_its_part_when_the_ring_is_resized() {
        let lib = AlphaLibrary::builtin();
        let local = rotate_place([0.6, -0.2, 1.4], [10.0, 35.0, -20.0]).unwrap();
        let mut seen = Vec::new();
        for bore in [16.5, 19.5] {
            let d = capsule_and_spine(bore);
            let built = crate::mesh::try_build(&d, &lib, params()).unwrap();
            assert!(built.report.validation.watertight && built.parts.notes.is_empty(), "{:?} {:?}", built.report.validation, built.parts.notes);
            let e = built.parts.evaluated.as_ref().unwrap();
            let host = e.frame_of(2).unwrap();
            let spine = e.components.iter().find(|c| c.id == 3).unwrap();
            assert!(same_frame(&spine.frame, &compose(&host, &local), 1e-12), "the spine stands where the capsule's frame carries it");
            assert!(same_frame(&e.frame_of(3).unwrap(), &spine.frame, 0.0));
            seen.push((host, spine.frame));
        }
        let ((h0, s0), (h1, s1)) = (seen[0], seen[1]);
        let moved = (0..3).map(|k| (h1.origin[k] - h0.origin[k]).powi(2)).sum::<f64>().sqrt();
        assert!(moved > 1.0, "the capsule moved with the bore: {moved:.3} mm");
        assert!(same_frame(&then(&inverse(&h0), &s0), &then(&inverse(&h1), &s1), 1e-9), "and the spine with it, the same in the capsule's frame");
        // With no evaluation to read the capsule from, a relative placement says so.
        let relative = Placement::Relative { part: 2, at: [0.0; 3], rotation_deg: [0.0; 3] };
        assert!(relative.frame(&court()).unwrap_err().to_string().contains("#2"));
        assert!(Placement::Relative { part: 2, at: [f64::NAN, 0.0, 0.0], rotation_deg: [0.0; 3] }.validate().is_err());
    }

    #[test]
    fn a_relative_part_reads_its_part_as_a_source_for_order_removal_skips_and_the_cache() {
        let lib = AlphaLibrary::builtin();
        let d = capsule_and_spine(18.0);
        let doc = d.cad.clone().unwrap();
        assert_eq!((doc.sources_of(3), doc.dependents(2)), (vec![2], vec![3]));
        assert_eq!(doc.feature(3).unwrap().sources(), vec![2]);
        let refused = |edit: CadEdit| doc.clone().apply(&edit).unwrap_err().to_string();
        assert!(refused(CadEdit::Remove { id: 2 }).contains("#3 spine"));
        assert!(refused(CadEdit::Move { id: 3, after: Some(1) }).contains("#2 capsule"));
        let on = |part: Id| Placement::Relative { part, at: [0.0; 3], rotation_deg: [0.0; 3] };
        assert!(refused(CadEdit::Placement { id: 3, placement: on(3) }).contains("itself"));
        assert!(refused(CadEdit::Placement { id: 2, placement: on(3) }).contains("cycle"));
        assert!(refused(CadEdit::Placement { id: 2, placement: on(9) }).contains("#9"));
        let early = part(4, "early", Operation::Sphere { radius_mm: 0.3 }, on(2));
        assert!(refused(CadEdit::Add { feature: early.clone(), after: Some(1) }).contains("would come after it"));
        let mut grown = doc.clone();
        grown.apply(&CadEdit::Add { feature: early, after: None }).unwrap();
        grown.apply(&CadEdit::Move { id: 2, after: Some(1) }).unwrap();
        // A capsule that fails skips the spine standing in it, by name.
        let mut broken = d.clone();
        broken.cad.as_mut().unwrap().feature_mut(2).unwrap().operation = Operation::Cylinder { radius_mm: -1.0, height_mm: 2.0 };
        let e = evaluate(&broken, &lib, params()).unwrap();
        assert!(matches!(e.status_of(3), Some(FeatureStatus::Skipped(why)) if why.contains("#2 capsule")), "{:?}", e.status_of(3));
        // A cached build after the capsule moves rebuilds the spine where the capsule now stands.
        let never = std::sync::atomic::AtomicBool::new(false);
        let cache = Mutex::new(Cache::default());
        crate::mesh::try_build_memo(&d, &lib, params(), &never, Memo::new(&cache)).unwrap();
        let mut moved = d.clone();
        moved.cad.as_mut().unwrap().feature_mut(2).unwrap().component.placement = Placement::ring(120.0, 0.8);
        let cached = crate::mesh::try_build_memo(&moved, &lib, params(), &never, Memo::new(&cache)).unwrap();
        let plain = crate::mesh::try_build(&moved, &lib, params()).unwrap();
        assert!(cached.mesh.vertices == plain.mesh.vertices && cached.mesh.faces == plain.mesh.faces);
    }

    #[test]
    fn a_stone_standing_relative_to_a_part_is_recorded_where_the_build_sets_it() {
        let lib = AlphaLibrary::builtin();
        let gem = crate::gem::Gem::calibrated(crate::gem::GemCut::Round, 1.5);
        let mut d = capsule_and_spine(18.0);
        let seed = builders::stone_feature(4, gem, Placement::Relative { part: 2, at: [0.0, 0.0, 1.0], rotation_deg: [0.0, 0.0, 0.0] });
        d.cad.as_mut().unwrap().append(seed).unwrap();
        let built = crate::mesh::try_build(&d, &lib, params()).unwrap();
        let e = built.parts.evaluated.as_ref().unwrap();
        let set = e.components.iter().find(|c| c.id == 4).unwrap().frame;
        assert!(near(set.origin, e.frame_of(2).unwrap().point([0.0, 0.0, 1.0]), 1e-12), "the girdle sits a millimetre up the capsule's axis");
        let on_paper = crate::setstone::set_stones(&d);
        let built_record = crate::setstone::set_stones_built(&d, &built);
        for record in [&on_paper, &built_record] {
            let stone = record.iter().find(|s| matches!(s.source, crate::setstone::StoneSource::Cad { feature: 4, .. })).expect("the stone is recorded");
            assert!(near(stone.frame.unwrap().origin, set.origin, 0.03), "{:?} against {:?}", stone.frame.unwrap().origin, set.origin);
        }
    }

    /// A flat-sided band 6 mm wide whose width swells toward the top, so its side faces stand at a height that varies round the ring.
    fn swelling() -> RingDesign {
        let mut d = RingDesign::default();
        d.profile.width_mm = 6.0;
        d.profile.thickness_mm = 2.4;
        d.profile.apply_style(ProfileStyle::Flat);
        d.profile.flatten_sides();
        d.shank.kind = ShankKind::Keyframes;
        d.shank.amount = 1.0;
        d.shank.keys = vec![
            ShankKey { theta_deg: 90.0, width_scale: 1.3, thickness_scale: 1.0, crown_scale: 1.0 },
            ShankKey { theta_deg: 270.0, width_scale: 0.85, thickness_scale: 1.0, crown_scale: 1.0 },
        ];
        d
    }

    #[test]
    fn a_side_placement_stands_square_on_its_face_and_a_ring_array_reseats_every_copy() {
        let lib = AlphaLibrary::builtin();
        let d = swelling();
        let built = crate::mesh::try_build(&d, &lib, params()).unwrap();
        let r = d.inner_radius_mm() + 1.0;
        let side = |theta_deg: f64, face: SideFacePick, height_mm: f64| Placement::Side { theta_deg, radius_mm: r, face, height_mm, spin_deg: 0.0, tilt_deg: 0.0 };
        let face_z = |theta_deg: f64, high: bool| side_on_section(&d.section_at(theta_deg, 192, None, None), theta_deg, r, high).unwrap()[2];
        let (s, c) = 30f64.to_radians().sin_cos();
        let high = side(30.0, SideFacePick::High, 0.25).frame_on(&d, Some(&built.mesh)).unwrap();
        assert_eq!(high.z_axis, [0.0, 0.0, 1.0]);
        assert!(near(high.x_axis, [c, s, 0.0], 1e-12) && near(high.y_axis, [-s, c, 0.0], 1e-12), "{high:?}");
        assert!((high.origin[0].hypot(high.origin[1]) - r).abs() < 1e-9);
        assert!((high.origin[2] - 0.25 - face_z(30.0, true)).abs() < 0.02, "{:?} on a face at {}", high.origin, face_z(30.0, true));
        let low = side(30.0, SideFacePick::Low, 0.25).frame_on(&d, Some(&built.mesh)).unwrap();
        assert_eq!(low.z_axis, [0.0, 0.0, -1.0]);
        assert!((low.origin[2] + 0.25 - face_z(30.0, false)).abs() < 0.02, "{:?}", low.origin);
        assert!(face_z(30.0, true) > 3.0 && face_z(30.0, false) < -3.0, "the faces stand either side of the mid-plane");
        // The wider of two even faces is the high one, and the reference seat off the band's own section agrees with the surface's.
        let wider = side(30.0, SideFacePick::Wider, 0.25).frame_on(&d, Some(&built.mesh)).unwrap();
        assert!(same_frame(&wider, &high, 0.0));
        assert!(same_frame(&side(30.0, SideFacePick::High, 0.25).frame(&d).unwrap(), &high, 0.02));
        assert!(side(30.0, SideFacePick::Both, 0.25).validate().is_err() && side(30.0, SideFacePick::Both, 0.25).frame(&d).is_err());
        // A post standing on the face joins watertight, and a ring array drops every copy onto the face at its own angle.
        let post = Operation::Cylinder { radius_mm: 0.5, height_mm: 0.5 };
        let source = side(30.0, SideFacePick::High, 0.25 - 0.1);
        let kind = PatternKind::Ring { count: 4, span_deg: 360.0 };
        let array = part(3, "posts", Operation::Pattern { sources: 2.into(), kind: kind.clone() }, Placement::Free);
        let with = with_parts(d.clone(), vec![part(2, "post", post, source.clone()), array]);
        let built = crate::mesh::try_build(&with, &lib, params()).unwrap();
        assert!(built.report.validation.watertight && built.parts.notes.is_empty(), "{:?} {:?}", built.report.validation, built.parts.notes);
        let e = built.parts.evaluated.as_ref().unwrap();
        let seat = e.frame_of(2).unwrap();
        let copies = pattern::copy_motions(&with, built.band.as_deref(), e, 2, &kind).unwrap();
        assert_eq!(copies.len(), 3);
        let mut spread = Vec::new();
        for (k, m) in copies.iter().enumerate() {
            let theta = 30.0 + 90.0 * (k + 1) as f64;
            let foot = m.point(seat.point([0.0, 0.0, -0.15]));
            assert!((foot[2] - face_z(theta, true)).abs() < 0.03, "copy {k} at {theta}°: foot {:.3} on a face at {:.3}", foot[2], face_z(theta, true));
            assert!(near(m.vector(seat.z_axis), [0.0, 0.0, 1.0], 1e-9));
            spread.push(face_z(theta, true));
        }
        assert!(spread.iter().fold(0.0_f64, |m, z| m.max((z - face_z(30.0, true)).abs())) > 0.2, "the faces stand at different heights, so a rigid turn would miss them: {spread:?}");
    }

    #[test]
    fn extended_placements_fence_the_design_and_any_graph_carrying_them() {
        let post = || Operation::Cylinder { radius_mm: 0.5, height_mm: 1.0 };
        let r = court().inner_radius_mm() + 1.0;
        let cases = [
            (Placement::Free, false),
            (ring(90.0, 0.0, 0.5, 0.0, false), false),
            (ring(90.0, 0.0, 0.5, 0.0, true), true),
            (Placement::Relative { part: 2, at: [0.0, 0.0, 1.0], rotation_deg: [0.0; 3] }, true),
            (Placement::Side { theta_deg: 0.0, radius_mm: r, face: SideFacePick::High, height_mm: 0.5, spin_deg: 0.0, tilt_deg: 0.0 }, true),
        ];
        for (placement, extended) in cases {
            let d = with_parts(court(), vec![part(2, "host", post(), Placement::ring(90.0, 0.5)), part(3, "post", post(), placement.clone())]);
            assert_eq!(library::format_version_for(&d), if extended { FORMAT_VERSION } else { PLAIN_FORMAT_VERSION }, "{placement:?}");
            let text = library::design_json(&d).unwrap();
            assert_eq!(library::read_design(&text, PLAIN_FORMAT_VERSION).is_err(), extended, "{placement:?}");
            assert_eq!(library::load_design_str(&text).unwrap().cad.unwrap().features[2].component.placement, placement);
            assert_eq!(text.contains("\"level\""), matches!(placement, Placement::Ring { level: true, .. }));
            let feature = serde_json::to_value(&d.cad.as_ref().unwrap().features[2]).unwrap();
            let graph = serde_json::json!({"nodes":[{"id":5,"kind":"cad.feature","params":feature,"inputs":{}}]});
            assert_eq!(library::template_features_in_json(&graph), extended, "{placement:?}");
            assert_eq!(library::format_version_for(&RingDesign { graph: Some(graph), ..RingDesign::default() }) == FORMAT_VERSION, extended);
        }
        for (pin, value) in [("level", serde_json::json!(true)), ("part", serde_json::json!(2)), ("at", serde_json::json!([0.0, 0.0, 1.0])), ("rotation_deg", serde_json::json!([0.0, 30.0, 0.0])), ("radius_mm", serde_json::json!(10.0)), ("face", serde_json::json!("Low"))] {
            let graph = serde_json::json!({"nodes":[{"id":5,"kind":"cad.feature","inputs":{pin: value}}]});
            assert!(library::template_features_in_json(&graph), "{pin}");
        }
        let unset = serde_json::json!({"nodes":[{"id":5,"kind":"cad.feature","inputs":{"level": false}}]});
        assert!(!library::template_features_in_json(&unset), "a level pin left off stays plain");
    }
}

/// The CAD failures the Tenebrae rings measured, each built from the report's own kind of geometry.
#[cfg(test)]
mod robust_tests {
    use super::*;
    use crate::sketch::{Geometry, Workplane};
    const PREVIEW: BuildParams = BuildParams { theta_steps: 128, profile_steps: 64, min_wall_mm: crate::mesh::MIN_WALL_MM, adaptive: false, refine: None, soften_mm: 0.0 };
    const EXPORT: BuildParams = BuildParams { theta_steps: 512, ..PREVIEW };
    fn design(ops: Vec<Operation>) -> RingDesign {
        let mut d = RingDesign::default();
        let mut doc = Document::default();
        for (i, op) in ops.into_iter().enumerate() {
            doc.append(Feature { id: i as u64 + 1, name: op.label().into(), enabled: true, operation: op, component: Component::default() }).unwrap();
        }
        d.cad = Some(doc);
        d
    }
    /// The last part `ops` builds, closed, as its mesh and whether the kernel's body survived.
    fn last(ops: Vec<Operation>, params: BuildParams) -> (Mesh, bool) {
        let e = evaluate(&design(ops), &AlphaLibrary::builtin(), params).unwrap();
        assert!(e.first_error().is_none(), "{:?}", e.first_error());
        let c = e.components.last().unwrap();
        let v = c.mesh.validate();
        assert!(v.watertight && v.boundary_edges == 0 && v.non_manifold_edges == 0, "{v:?}");
        (c.mesh.clone(), c.brep().is_some())
    }
    fn poly(pts: &[[f64; 2]], plane: Workplane) -> Sketch {
        let mut s = Sketch { plane, ..Sketch::default() };
        let ids = pts.iter().map(|p| s.point(*p)).collect();
        s.entity(Geometry::Polyline { points: ids, closed: true });
        s
    }
    fn revolve(s: Sketch) -> Operation {
        Operation::Revolve { sketch: s.into(), pivot: [0.0; 3], axis: [0.0, 0.0, 1.0], degrees: 360.0, in_plane: false }
    }

    /// Ogiva's section is arcs revolved round the finger: the kernel laid each arc's torus seam twice,
    /// "Solid tessellation has 0 open and 16 nonmanifold edges", so every arc was walked in chords.
    #[test]
    fn a_revolved_sketch_arc_closes_and_holds_its_volume() {
        // A band section from r 9.3 to 11, 4 wide, domed by an arc about (8, 0) through its outer corners.
        let mut s = Sketch { plane: Workplane::section(), ..Sketch::default() };
        let [a, b, c, d, centre] = [[9.3, -2.0], [11.0, -2.0], [11.0, 2.0], [9.3, 2.0], [8.0, 0.0]].map(|p| s.point(p));
        s.entity(Geometry::Line { a, b });
        s.entity(Geometry::Arc { center: centre, start: b, end: c });
        s.entity(Geometry::Line { a: c, b: d });
        s.entity(Geometry::Line { a: d, b: a });
        // Pappus: the rectangle and the circular segment, each by its centroid's circle.
        let (r, half) = (13.0_f64.sqrt(), (2.0_f64 / 3.0).atan());
        let segment = r * r / 2.0 * (2.0 * half - (2.0 * half).sin());
        let segment_at = 8.0 + 4.0 * r * half.sin().powi(3) / (3.0 * (2.0 * half - (2.0 * half).sin()));
        let exact = std::f64::consts::TAU * (6.8 * 10.15 + segment * segment_at);
        for (params, within) in [(PREVIEW, 0.004), (EXPORT, 0.0015)] {
            let (mesh, brep) = last(vec![revolve(s.clone())], params);
            assert!(brep, "the revolve stays the kernel's body");
            let v = mesh.volume_mm3();
            assert!((v - exact).abs() / exact < within, "{v} against {exact}");
        }
    }

    /// Ogiva's pointed arch: a comfort arc across the bore, straight jambs, two head arcs meeting at the
    /// keel.
    #[test]
    fn a_pointed_arch_revolves_whole_and_in_part() {
        let (h, rj, radius, sag) = (2.1_f64, 9.8_f64, 6.3_f64, 0.12_f64);
        let mut s = Sketch { plane: Workplane::section(), ..Sketch::default() };
        let keel = [rj + (radius * radius - (radius - h).powi(2)).sqrt(), 0.0];
        let bore = (sag * sag + h * h) / (2.0 * sag);
        let [upper, lower, k, top, bottom, a, b, comfort] =
            [[rj, h - radius], [rj, radius - h], keel, [rj, h], [rj, -h], [9.3 + sag, h], [9.3 + sag, -h], [9.3 + bore, 0.0]].map(|p| s.point(p));
        s.entity(Geometry::Arc { center: upper, start: k, end: top });
        s.entity(Geometry::Line { a: top, b: a });
        s.entity(Geometry::Arc { center: comfort, start: a, end: b });
        s.entity(Geometry::Line { a: b, b: bottom });
        s.entity(Geometry::Arc { center: lower, start: bottom, end: k });
        let raw = crate::sketch::solid::revolve(s.plane.plane().unwrap(), &[s.profile_region().unwrap()], [0.0; 3], [0.0, 0.0, 1.0], std::f64::consts::TAU).unwrap();
        assert!(tessellate(&raw, PREVIEW_CHORD_MM).is_ok(), "the kernel tessellates this arch itself");
        // Pappus on the section walked fine: 2π times its first moment about the axis.
        let walked: Vec<[f64; 2]> = s.profile_curves().unwrap().iter().flat_map(|c| (0..4000).map(move |k| c.point_at(k as f64 / 4000.0))).collect();
        let moment: f64 = (0..walked.len())
            .map(|i| {
                let (p, q) = (walked[i], walked[(i + 1) % walked.len()]);
                (p[0] + q[0]) * (p[0] * q[1] - q[0] * p[1]) / 6.0
            })
            .sum();
        let exact = std::f64::consts::TAU * moment.abs();
        for (params, within) in [(PREVIEW, 0.008), (EXPORT, 0.002)] {
            let (mesh, _) = last(vec![revolve(s.clone())], params);
            let v = mesh.volume_mm3();
            assert!((v - exact).abs() / exact < within, "{v} against {exact}");
        }
        let region = || s.profile_region().unwrap();
        let half = Operation::Revolve { sketch: s.clone().into(), pivot: [0.0; 3], axis: [0.0, 0.0, 1.0], degrees: 180.0, in_plane: false };
        let (mesh, _) = last(vec![half], PREVIEW);
        assert!((mesh.volume_mm3() - exact / 2.0).abs() / exact < 0.005, "{}", mesh.volume_mm3());
        let back = turn::revolve(Workplane::section().plane().unwrap(), &[region()], [0.0; 3], [0.0, 0.0, 1.0], -std::f64::consts::PI, PREVIEW_CHORD_MM).unwrap();
        assert!((back.named.solid.volume() - exact / 2.0).abs() / exact < 0.005, "turned the other way: {}", back.named.solid.volume());
    }

    /// A niche cut into a revolved ring stays the kernel's body.
    #[test]
    fn a_niche_cut_into_a_revolved_ring_stays_the_kernels_body() {
        let ring = poly(&[[9.3, -2.0], [11.0, -2.0], [11.0, 2.0], [9.3, 2.0]], Workplane::section());
        let mut niche = poly(&[[-0.7, 10.5], [0.7, 10.5], [0.7, 12.0], [0.0, 12.6], [-0.7, 12.0]], Workplane::default());
        niche.plane.origin[2] = 2.5;
        let niche = Operation::Extrude { sketch: niche.into(), height_mm: -1.0, draft_deg: 0.0 };
        // The ring less the niche's foot inside it: 0.5 deep, between y 10.5 and the r 11 circle across 1.4.
        let foot = 0.7 * (121.0_f64 - 0.49).sqrt() + 121.0 * (0.7_f64 / 11.0).asin() - 1.4 * 10.5;
        let exact = std::f64::consts::TAU * 10.15 * 6.8 - 0.5 * foot;
        let (mesh, brep) = last(vec![revolve(ring), niche, Operation::Boolean { a: 1, b: 2, kind: Boolean::Subtract }], EXPORT);
        assert!(brep, "the kernel cuts the niche itself");
        let v = mesh.volume_mm3();
        assert!((v - exact).abs() < 0.6, "{v} against {exact}");
    }

    /// A letter's many spline walls go straight to csg, and the cut takes the letter's area through the wall.
    #[test]
    fn a_letter_cut_through_a_ring_goes_to_csg() {
        let ring = poly(&[[9.3, -2.0], [11.0, -2.0], [11.0, 2.0], [9.3, 2.0]], Workplane::section());
        let mut letter = crate::sketch::text::TextLayout::new(crate::text::TextFont::Serif, "S", 2.0).sketch().unwrap();
        letter.plane = Workplane { origin: [-0.6, -9.0, -1.0], x: [1.0, 0.0, 0.0], y: [0.0, 0.0, 1.0], on_face: None };
        let bare = last(vec![revolve(ring.clone())], EXPORT).0.volume_mm3();
        let through = Operation::Extrude { sketch: letter.into(), height_mm: 3.0, draft_deg: 0.0 };
        let slab = last(vec![through.clone()], EXPORT).0.volume_mm3();
        let (mesh, brep) = last(vec![revolve(ring), through, Operation::Boolean { a: 1, b: 2, kind: Boolean::Subtract }], EXPORT);
        assert!(!brep, "csg answers with a mesh");
        // The 3 mm letter meets the 1.7 mm wall over 1.7 / 3 of its volume.
        let (taken, want) = (bare - mesh.volume_mm3(), slab * 1.7 / 3.0);
        assert!((taken / want - 1.0).abs() < 0.03, "{taken} against {want}");
    }

    /// Oculus and Ogiva lofted through sections on planes fanned round the finger: the ruled faces
    /// halved edges their planar neighbours kept whole (open seams), and the sections had to be
    /// listed one way round, from 150° down to 30°.
    #[test]
    fn a_loft_through_fanned_sections_closes_listed_either_way() {
        let section = |deg: f64, k: f64| {
            let (st, ct) = deg.to_radians().sin_cos();
            poly(&[[10.0, -1.0], [11.0 + k, -0.6], [11.5 + k, 0.0], [11.0 + k, 0.6], [10.0, 1.0]], Workplane { origin: [0.0; 3], x: [ct, st, 0.0], y: [0.0, 0.0, 1.0], on_face: None })
        };
        let down: Vec<Profile> = (0..5).map(|i| section(110.0 - 10.0 * i as f64, (i as f64 - 2.0).abs() * -0.3).into()).collect();
        let up: Vec<Profile> = down.iter().rev().cloned().collect();
        let mut volumes = Vec::new();
        for (sections, params) in [(down.clone(), PREVIEW), (down, EXPORT), (up.clone(), PREVIEW), (up, EXPORT)] {
            let (mesh, brep) = last(vec![Operation::Loft { sections }], params);
            assert!(brep, "the loft stays the kernel's body");
            volumes.push(mesh.volume_mm3());
        }
        // Ruled between straight-edged sections, the loft is the same solid at every chord and either way round.
        assert!(volumes.iter().all(|v| (v - volumes[0]).abs() < 1e-6 && *v > 9.0), "{volumes:?}");
    }

    /// The kernel reads a polygon loft's end winding off its first fan triangle, so a section whose
    /// second corner is concave lofted inside out; the Oculus example started every section on a convex corner.
    #[test]
    fn a_loft_section_may_start_on_a_concave_corner() {
        let l = [[3.0, 1.0], [1.0, 1.0], [1.0, 3.0], [0.0, 3.0], [0.0, 0.0], [3.0, 0.0]];
        let mut top = poly(&l, Workplane::default());
        top.plane.origin[2] = 2.0;
        let bottom = poly(&l, Workplane::default());
        let raw = [&bottom, &top].map(|s| (s.plane.plane().unwrap(), s.profile_curves().unwrap()));
        assert!(brep::loft(&raw).is_none(), "the kernel now lofts this itself; pick a start it refuses");
        let (mesh, _) = last(vec![Operation::Loft { sections: vec![bottom.into(), top.into()] }], PREVIEW);
        assert!((mesh.volume_mm3() - 10.0).abs() < 1e-9, "{}", mesh.volume_mm3());
    }

    /// Ogiva drew the crockets' right halves and mirrored them; drawn in one sketch, the halves
    /// meet on the centre line and the sketch refused the extrusion. Each loop is now extruded alone and joined.
    #[test]
    fn mirrored_loops_that_meet_extrude_together() {
        let mut s = Sketch::default();
        for side in [1.0, -1.0] {
            let ids: Vec<Id> = [[0.0, 0.0], [2.0, 0.0], [2.5, 1.5], [1.0, 2.0], [0.0, 2.5]].iter().map(|p| s.point([p[0] * side, p[1]])).collect();
            s.entity(Geometry::Polyline { points: ids, closed: true });
        }
        assert!(s.sweep_regions().is_err(), "the sketch now sweeps meeting loops itself");
        let extrude = |draft_deg: f64| vec![Operation::Sketch { sketch: s.clone() }, Operation::Extrude { sketch: Profile::Feature { feature: 1 }, height_mm: 1.0, draft_deg }];
        let (straight, _) = last(extrude(0.0), PREVIEW);
        assert!((straight.volume_mm3() - 9.0).abs() < 1e-5, "{}", straight.volume_mm3());
        let (drafted, _) = last(extrude(3.0), PREVIEW);
        assert!(drafted.volume_mm3() < 9.0 && drafted.volume_mm3() > 8.0, "{}", drafted.volume_mm3());
        // Loops apart, or one round another, sweep as they always did.
        let apart = poly(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], Workplane::default());
        assert!(last(vec![Operation::Extrude { sketch: apart.into(), height_mm: 1.0, draft_deg: 3.0 }], PREVIEW).1);
    }
}
