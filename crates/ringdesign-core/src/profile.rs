//! Band cross-section profiles and shank modulation.
//!
//! The cross-section is a closed loop in the (r, z) plane, traversed
//! counter-clockwise so the 2D outward normal of a tangent `(dr, dz)` is
//! `(dz, -dr)`. Sweeping it about Z yields the ring.
//!
//! The outer surface is a superellipse drop from a single crest,
//! `d(x) = 1 - (1 - x^a)^(1/b)` with `x` the normalized distance from the
//! crest toward the nearer edge. `d` is monotonically non-decreasing for any
//! `a, b > 0`, so the outer surface can never undercut a ±Z mold pull.

use serde::{Deserialize, Serialize};

use crate::adaptive::{self, Density};
use crate::field::SignetOutline;

/// Thinnest castable outer edge; feather edges will not fill in sand.
pub const MIN_EDGE_MM: f64 = 0.2;

/// Distance over which displacement fades to zero at the bore corners.
pub const EDGE_FADE_MM: f64 = 0.35;

/// Ring angle of the top of the ring (where a head or focal motif sits).
pub const TOP_DEG: f64 = 90.0;

/// Bounds on the cross-section vertex count. `sample_mod` builds polylines at
/// `DENSE` times the requested count, so an unclamped value read from a design
/// file would allocate without limit. `mesh::build` clamps to the same range,
/// which keeps the swept grid's indexing aligned with what it gets back.
pub const MIN_PROFILE_STEPS: usize = 24;
pub const MAX_PROFILE_STEPS: usize = 1024;

/// Vertices in the reference cross-section that parameterizes the height
/// field. Fixed so the `v` span does not move with the build resolution.
pub const REFERENCE_PROFILE_STEPS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileStyle {
    Flat,
    LowDome,
    HalfRound,
    HighDome,
    CushionDome,
    DShape,
    Beveled,
    KnifeEdge,
    Custom,
}

impl ProfileStyle {
    pub const ALL: &'static [ProfileStyle] = &[
        ProfileStyle::Flat,
        ProfileStyle::LowDome,
        ProfileStyle::HalfRound,
        ProfileStyle::HighDome,
        ProfileStyle::CushionDome,
        ProfileStyle::DShape,
        ProfileStyle::Beveled,
        ProfileStyle::KnifeEdge,
        ProfileStyle::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ProfileStyle::Flat => "Flat",
            ProfileStyle::LowDome => "Low Dome",
            ProfileStyle::HalfRound => "Half Round",
            ProfileStyle::HighDome => "High Dome",
            ProfileStyle::CushionDome => "Cushion Dome",
            ProfileStyle::DShape => "D-Shape",
            ProfileStyle::Beveled => "Beveled",
            ProfileStyle::KnifeEdge => "Knife Edge",
            ProfileStyle::Custom => "Custom",
        }
    }

    /// One-line note on how this profile behaves in a ±Z sand mold.
    pub fn casting_note(self) -> &'static str {
        match self {
            ProfileStyle::Flat => "Near-vertical outer wall; relief must sit on the side faces.",
            ProfileStyle::LowDome => "Gentle crown; shallow relief pulls, deep relief drags.",
            ProfileStyle::HalfRound => "Semicircular crown; good draft away from the crest line.",
            ProfileStyle::HighDome => "Tall crown; the best surface for carved relief.",
            ProfileStyle::CushionDome => "Flat centre with fast edge falloff; wide crest, tight edges.",
            ProfileStyle::DShape => "Flat sides, rounded crown; classic castable band.",
            ProfileStyle::Beveled => "Straight-sloped faces; uniform draft over the whole crown.",
            ProfileStyle::KnifeEdge => "Sharp crest; edges clamp to the minimum castable thickness.",
            ProfileStyle::Custom => "Hand-tuned exponents, or a drawn crown.",
        }
    }

    /// `(shape_a, shape_b, crown_fraction_of_thickness, edge_round_fraction)`.
    pub fn preset(self) -> (f64, f64, f64, f64) {
        match self {
            ProfileStyle::Flat => (8.0, 1.0, 0.15, 0.35),
            ProfileStyle::LowDome => (2.0, 1.0, 0.40, 0.25),
            ProfileStyle::HalfRound => (2.0, 2.0, 0.90, 0.05),
            ProfileStyle::HighDome => (2.0, 2.0, 1.00, 0.02),
            ProfileStyle::CushionDome => (4.0, 2.0, 0.70, 0.10),
            ProfileStyle::DShape => (2.5, 1.6, 0.65, 0.08),
            ProfileStyle::Beveled => (1.0, 1.0, 0.55, 0.10),
            ProfileStyle::KnifeEdge => (1.0, 1.0, 1.00, 0.0),
            ProfileStyle::Custom => (2.0, 2.0, 0.75, 0.10),
        }
    }
}


/// A flat annular face standing proud of the dome.
///
/// One control covers two shapes: at a band edge (`v_pos` 0 or 1) it widens the
/// side face into a broad flat rim; in the middle it becomes a flange, a thin
/// disc around the circumference. Both give a face perpendicular to the mould
/// pull, which is the best surface on the ring for ornament.
///
/// Castability: the mould parts at the widest silhouette, which is the flange
/// rim. Everything must fall away from there monotonically, so a flange sitting
/// *above* the dome crest leaves the stretch between them leaning back under the
/// rim — an undercut. At a band edge there is no dome beyond it, so an edge
/// flange is always safe. [`Flange::is_castable_at`] answers this, and a flange
/// at any position it calls safe takes the crest with it.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Flange {
    pub enabled: bool,
    /// Position across the band width, 0 = bottom edge, 0.5 = middle, 1 = top.
    pub v_pos: f64,
    /// Radial projection beyond the dome at that height, mm.
    pub extent_mm: f64,
    /// Axial thickness of the flat disc, mm.
    pub thickness_mm: f64,
    /// Fillet where the flange meets the dome, mm.
    pub edge_round_mm: f64,
}

impl Default for Flange {
    fn default() -> Self {
        Self {
            enabled: false,
            v_pos: 0.0,
            extent_mm: 1.2,
            thickness_mm: 0.8,
            edge_round_mm: 0.15,
        }
    }
}

impl Flange {
    /// Whether this position releases from a two-part pull, given the crest.
    ///
    /// Safe at a band edge, or level with the crest. In between, the dome
    /// between crest and rim undercuts.
    pub fn is_castable_at(&self, crest_t: f64) -> bool {
        if !self.enabled {
            return true;
        }
        let v = self.v_pos.clamp(0.0, 1.0);
        v <= EDGE_FLANGE_T || v >= 1.0 - EDGE_FLANGE_T || (v - crest_t).abs() <= CREST_FLANGE_T
    }

    /// Nearest position that does release, for a snap-to-safe affordance.
    pub fn nearest_castable(&self, crest_t: f64) -> f64 {
        let v = self.v_pos.clamp(0.0, 1.0);
        [0.0, crest_t, 1.0]
            .into_iter()
            .min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()))
            .unwrap_or(crest_t)
    }
}

/// Control points a hand-drawn drop may carry. Fixed, so [`BandProfile`] stays
/// `Copy` and a design file cannot ask for an unbounded curve.
pub const MAX_DROP_POINTS: usize = 16;

/// A hand-drawn drop from the crest, replacing the superellipse.
///
/// Control points are `(x, d)`: `x` the normalized distance from the crest
/// toward the nearer edge, `d` the normalized drop, both 0..1. That is the same
/// parameterization the superellipse uses, so the bore, side faces, fillets and
/// flange machinery are untouched — only the shape of the crown changes.
///
/// # Why any drawable shape is still castable
///
/// The castability guarantee is that `d` never falls, so the outer surface
/// never turns back under itself. That is a property of the *curve*, not of the
/// superellipse, so it survives being drawn by hand as long as the curve stays
/// monotone non-decreasing — which [`DropCurve::monotone`] enforces on every
/// edit. Interpolation is monotone cubic, so the smoothing between control
/// points cannot overshoot into a dip either.
///
/// Clearing `monotone` is the deliberate way to model an undercut; the profile
/// is then no better guaranteed than any other and `castability::analyze` is
/// the only word on it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DropCurve {
    points: [[f64; 2]; MAX_DROP_POINTS],
    len: u8,
    /// Keep the drop from ever falling back, which is the no-undercut
    /// guarantee. Clear it deliberately to draw an undercut.
    pub monotone: bool,
}

impl Default for DropCurve {
    fn default() -> Self {
        Self { points: [[0.0; 2]; MAX_DROP_POINTS], len: 0, monotone: true }
    }
}

impl DropCurve {
    /// Whether this curve, rather than the superellipse, shapes the crown.
    pub fn is_active(&self) -> bool {
        self.len >= 2
    }

    pub fn points(&self) -> &[[f64; 2]] {
        &self.points[..self.len as usize]
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Sample a superellipse into control points, so switching to a hand-drawn
    /// curve starts from the shape that was already there instead of a ramp.
    pub fn from_superellipse(a: f64, b: f64, n: usize) -> Self {
        let n = n.clamp(2, MAX_DROP_POINTS);
        let (a, b) = (a.max(0.05), b.max(0.05));
        let mut c = Self::default();
        for i in 0..n {
            let x = i as f64 / (n - 1) as f64;
            let d = (1.0 - (1.0 - x.powf(a)).max(0.0).powf(1.0 / b)).clamp(0.0, 1.0);
            c.points[i] = [x, d];
        }
        c.len = n as u8;
        c.sanitize();
        c
    }

    /// Sort, clamp, drop coincident points, and pin the ends. Monotone curves
    /// additionally get each `d` floored by the one before it.
    pub fn sanitize(&mut self) {
        let n = self.len as usize;
        if n == 0 {
            return;
        }
        let mut p: Vec<[f64; 2]> = self.points[..n]
            .iter()
            .map(|q| [q[0].clamp(0.0, 1.0), q[1].clamp(0.0, 1.0)])
            .filter(|q| q[0].is_finite() && q[1].is_finite())
            .collect();
        p.sort_by(|a, b| a[0].total_cmp(&b[0]));
        p.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-4);

        // The crown is measured from crest to edge, so the span is the whole
        // 0..1 either way; without pinned ends a drag could shorten it.
        if p.first().is_some_and(|q| q[0] > 1e-9) {
            p.insert(0, [0.0, p[0][1]]);
        }
        if p.last().is_some_and(|q| q[0] < 1.0 - 1e-9) {
            p.push([1.0, p[p.len() - 1][1]]);
        }
        p.truncate(MAX_DROP_POINTS);

        if self.monotone {
            for i in 1..p.len() {
                p[i][1] = p[i][1].max(p[i - 1][1]);
            }
        }

        self.len = p.len() as u8;
        for (slot, q) in self.points.iter_mut().zip(p) {
            *slot = q;
        }
    }

    /// Move one control point, keeping the curve legal.
    pub fn set(&mut self, i: usize, x: f64, d: f64) {
        if i >= self.len as usize {
            return;
        }
        // The ends stay at 0 and 1 so the crown always spans the full drop.
        let x = if i == 0 {
            0.0
        } else if i + 1 == self.len as usize {
            1.0
        } else {
            x.clamp(0.0, 1.0)
        };
        self.points[i] = [x, d.clamp(0.0, 1.0)];
        self.sanitize();
    }

    /// A curve through the given control points, sanitized once at the end.
    /// Inserting one at a time pins a provisional end after every point, and
    /// that pin later wins the dedup against a real point at the same `x`.
    pub fn from_points(pts: &[[f64; 2]]) -> Self {
        let mut c = Self::default();
        for &[x, d] in pts.iter().take(MAX_DROP_POINTS) {
            let n = c.len as usize;
            c.points[n] = [x.clamp(0.0, 1.0), d.clamp(0.0, 1.0)];
            c.len = (n + 1) as u8;
        }
        c.sanitize();
        c
    }

    /// Add a control point, ignored once the curve is full.
    pub fn insert(&mut self, x: f64, d: f64) {
        let n = self.len as usize;
        if n >= MAX_DROP_POINTS {
            return;
        }
        self.points[n] = [x.clamp(0.0, 1.0), d.clamp(0.0, 1.0)];
        self.len = (n + 1) as u8;
        self.sanitize();
    }

    /// Remove a control point. The two ends are never removable.
    pub fn remove(&mut self, i: usize) {
        let n = self.len as usize;
        if n <= 2 || i == 0 || i + 1 >= n {
            return;
        }
        for k in i..n - 1 {
            self.points[k] = self.points[k + 1];
        }
        self.len = (n - 1) as u8;
        self.sanitize();
    }

    /// Drop at a normalized distance from the crest.
    ///
    /// Monotone cubic Hermite (Fritsch–Carlson): a plain cubic spline would
    /// overshoot between control points and dip back, which on this curve means
    /// an undercut the control points never asked for.
    pub fn eval(&self, x: f64) -> f64 {
        let p = self.points();
        let n = p.len();
        if n == 0 {
            return 0.0;
        }
        if n == 1 {
            return p[0][1].clamp(0.0, 1.0);
        }
        let x = x.clamp(0.0, 1.0);
        if x <= p[0][0] {
            return p[0][1].clamp(0.0, 1.0);
        }
        if x >= p[n - 1][0] {
            return p[n - 1][1].clamp(0.0, 1.0);
        }

        let secant = |i: usize| (p[i + 1][1] - p[i][1]) / (p[i + 1][0] - p[i][0]).max(1e-12);

        // Tangents: the average of the neighbouring secants, zeroed wherever
        // they disagree in sign so a local extreme stays put.
        let tangent = |i: usize| -> f64 {
            if i == 0 {
                return secant(0);
            }
            if i + 1 == n {
                return secant(n - 2);
            }
            let (a, b) = (secant(i - 1), secant(i));
            if a * b <= 0.0 { 0.0 } else { 0.5 * (a + b) }
        };

        let k = p.partition_point(|q| q[0] <= x).saturating_sub(1).min(n - 2);
        let h = (p[k + 1][0] - p[k][0]).max(1e-12);
        let d = secant(k);
        let (mut m0, mut m1) = (tangent(k), tangent(k + 1));

        // Fritsch–Carlson: pull the tangents inside the circle of radius 3|d|,
        // which is what keeps the segment from overshooting.
        if d.abs() <= 1e-12 {
            m0 = 0.0;
            m1 = 0.0;
        } else {
            let (a, b) = (m0 / d, m1 / d);
            let s = a.hypot(b);
            if s > 3.0 {
                m0 = 3.0 * a / s * d;
                m1 = 3.0 * b / s * d;
            }
        }

        let t = (x - p[k][0]) / h;
        let (t2, t3) = (t * t, t * t * t);
        let y = (2.0 * t3 - 3.0 * t2 + 1.0) * p[k][1]
            + (t3 - 2.0 * t2 + t) * h * m0
            + (-2.0 * t3 + 3.0 * t2) * p[k + 1][1]
            + (t3 - t2) * h * m1;
        y.clamp(0.0, 1.0)
    }

    /// How far the curve ever falls back below its own running peak, in
    /// normalized drop. Zero on a curve that cannot undercut.
    ///
    /// Measured against the peak rather than the previous sample: an undercut
    /// is the total depth the surface comes back in by, and per-step slope
    /// would report a long shallow reversal as harmless.
    pub fn worst_reversal(&self) -> f64 {
        const STEPS: usize = 256;
        let mut peak = self.eval(0.0);
        let mut worst = 0.0f64;
        for i in 1..=STEPS {
            let y = self.eval(i as f64 / STEPS as f64);
            peak = peak.max(y);
            worst = worst.max(peak - y);
        }
        worst
    }
}

/// Fillet left on a side face squared up by [`BandProfile::flatten_sides`], mm.
pub const SQUARED_SIDE_FILLET_MM: f64 = 0.05;

/// How close to a band edge counts as an edge flange.
pub const EDGE_FLANGE_T: f64 = 0.04;
/// How close to the crest a mid-band flange must sit.
pub const CREST_FLANGE_T: f64 = 0.04;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct BandProfile {
    pub style: ProfileStyle,
    /// Axial extent at the bore, mm.
    pub width_mm: f64,
    /// Maximum radial thickness, at the crest, mm.
    pub thickness_mm: f64,
    /// Radial drop from the crest to the outer edge, mm. Clamped so the edge
    /// keeps at least [`MIN_EDGE_MM`] of thickness.
    pub crown_mm: f64,
    /// Superellipse edge exponent: higher flattens the crown and sharpens the
    /// falloff at the edges.
    pub shape_a: f64,
    /// Superellipse crest exponent: higher fills the crest out.
    pub shape_b: f64,
    /// Crest position across the width, -1 (bottom edge) to 1 (top edge).
    pub crest_bias: f64,
    /// Fillet radius where the side faces meet the outer surface, mm.
    pub edge_round_mm: f64,
    /// Inward dome of the bore, mm. The stated size is measured at the crown
    /// of the dome, so the ring rides on a narrow contact band.
    pub comfort_fit_mm: f64,
    /// Taper of the side faces, degrees. Positive narrows the band outward,
    /// which adds draft to the side faces.
    pub side_draft_deg: f64,
    /// Optional flat annular face standing proud of the dome.
    #[serde(default)]
    pub flange: Flange,
    /// Hand-drawn crown, used in place of the superellipse when it carries
    /// points and the style is [`ProfileStyle::Custom`].
    #[serde(default)]
    pub drop_curve: DropCurve,
    /// Second crown the profile morphs toward around the top of the ring.
    #[serde(default)]
    pub morph: Option<ProfileMorph>,
}

impl BandProfile {
    /// Take another profile's *shape* — crown, exponents, bias, fillets,
    /// comfort, draft, flange, drawn curve, morph — while keeping this
    /// band's own width and thickness. A saved profile is a cross-section,
    /// not a size: applying "Knife" to a 6 mm band gives a 6 mm knife.
    pub fn apply_shape(&mut self, shape: &BandProfile) {
        let (w, t) = (self.width_mm, self.thickness_mm);
        *self = shape.clone();
        self.width_mm = w;
        self.thickness_mm = t;
    }
}

/// A target crown for per-angle profile morphing: D-shape at the palm easing
/// to a flat top, dome to knife, whatever the two styles are. The blend of two
/// monotone drops is monotone, so the base surface stays undercut-free at
/// every angle in between.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProfileMorph {
    pub shape_a: f64,
    pub shape_b: f64,
    pub crown_mm: f64,
    pub edge_round_mm: f64,
    /// How tightly the morph hugs the top of the ring: 1 spreads over the
    /// whole upper half, 6 holds it to the crown.
    pub focus: f64,
}

impl ProfileMorph {
    /// A morph target taken from a style's preset shape, sized to a profile.
    pub fn from_style(style: ProfileStyle, profile: &BandProfile) -> Self {
        let (a, b, crown_frac, edge_frac) = style.preset();
        Self {
            shape_a: a,
            shape_b: b,
            crown_mm: profile.thickness_mm * crown_frac,
            edge_round_mm: profile.thickness_mm * edge_frac * 0.5,
            focus: 2.0,
        }
    }
}

impl Default for BandProfile {
    fn default() -> Self {
        let mut p = Self {
            style: ProfileStyle::HalfRound,
            width_mm: 6.0,
            thickness_mm: 2.0,
            crown_mm: 1.8,
            shape_a: 2.0,
            shape_b: 2.0,
            crest_bias: 0.0,
            edge_round_mm: 0.1,
            comfort_fit_mm: 0.25,
            side_draft_deg: 2.0,
            flange: Flange::default(),
            drop_curve: DropCurve::default(),
            morph: None,
        };
        p.apply_style(ProfileStyle::HalfRound);
        p
    }
}

impl BandProfile {
    /// Overwrite the shape parameters from a style preset, keeping the overall
    /// width and thickness.
    pub fn apply_style(&mut self, style: ProfileStyle) {
        self.style = style;
        if style == ProfileStyle::Custom {
            return;
        }
        let (a, b, crown_frac, round_frac) = style.preset();
        self.shape_a = a;
        self.shape_b = b;
        self.crown_mm = self.thickness_mm * crown_frac;
        self.edge_round_mm = self.thickness_mm * round_frac;
    }

    /// Square the two side faces to the mould pull and shrink the fillet that
    /// eats them, which is what lets those faces hold deep relief.
    ///
    /// The face this leaves is `thickness - crown` wide, so it is only worth
    /// having on a style that keeps some of its thickness at the edge — a
    /// half-round spends 90% of it on the crown and has no side to square up.
    pub fn flatten_sides(&mut self) {
        self.side_draft_deg = 0.0;
        self.edge_round_mm = self.edge_round_mm.min(SQUARED_SIDE_FILLET_MM);
    }

    /// Crown clamped so the outer edge stays castably thick.
    pub fn effective_crown_mm(&self) -> f64 {
        self.crown_mm
            .clamp(0.0, (self.thickness_mm - MIN_EDGE_MM).max(0.0))
    }

    /// Radial thickness remaining at the outer edges.
    pub fn edge_thickness_mm(&self) -> f64 {
        (self.thickness_mm - self.effective_crown_mm()).max(MIN_EDGE_MM)
    }

    /// How far toward the morph target the section at a ring angle sits, 0..1.
    pub fn morph_weight(&self, theta_deg: f64) -> f64 {
        match &self.morph {
            None => 0.0,
            Some(m) => {
                let c = (theta_deg - TOP_DEG).to_radians().cos() * 0.5 + 0.5;
                c.powf(m.focus.clamp(0.5, 8.0))
            }
        }
    }

    /// Normalized drop from the crest, `x` in 0..1.
    ///
    /// Monotonically non-decreasing, and so undercut-free, whether it comes
    /// from the superellipse or from a monotone hand-drawn curve.
    pub fn drop(&self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        if self.style == ProfileStyle::Custom && self.drop_curve.is_active() {
            return self.drop_curve.eval(x);
        }
        superellipse_drop(x, self.shape_a, self.shape_b)
    }

    /// Seed the hand-drawn crown from the exponents currently in force, so
    /// picking up the pencil starts from the shape already on screen.
    pub fn adopt_drop_curve(&mut self, points: usize) {
        self.style = ProfileStyle::Custom;
        self.drop_curve = DropCurve::from_superellipse(self.shape_a, self.shape_b, points);
    }

    /// Go back to the superellipse, keeping the exponents.
    pub fn clear_drop_curve(&mut self) {
        self.drop_curve = DropCurve::default();
    }

    /// Sample the unmodulated cross-section loop.
    pub fn sample(&self, inner_r: f64, n: usize) -> ProfileLoop {
        self.sample_mod(inner_r, n, &ShankMod::identity())
    }

    /// Sample the cross-section loop with shank modulation applied.
    ///
    /// An enabled flange replaces the outer surface across its axial band with
    /// two flat faces and a rim, and its rim becomes the crest.
    pub fn sample_mod(&self, inner_r: f64, n: usize, m: &ShankMod) -> ProfileLoop {
        self.sample_spaced(inner_r, n, m, None, None)
    }

    /// Sample the cross-section, optionally placing the vertices by height
    /// field detail across `v` rather than at equal arc length.
    ///
    /// `field_v` is indexed by normalized `v`, which is what the layer stack is
    /// evaluated against, so one density computed from the reference profile
    /// applies to every modulated cross-section.
    ///
    /// `reference` pins everything about the row layout that must not vary
    /// per slice. A sweep must pass its reference loop, and the same one to
    /// every slice, for two reasons with the same shape:
    ///
    /// - the **feature fractions** rows snap onto: each slice's own features
    ///   drift with the modulation, and rows snapping to drifting targets
    ///   tear the grid along theta — measured as a 0.013% phantom undercut
    ///   on a bare signet head;
    /// - the **bore/surface row split**: rounded per slice it steps by one
    ///   wherever the surface's share of the loop crosses a half-row, every
    ///   surface row renumbers, and the whole grid tears a vertical zipper —
    ///   measured as 60-82 degree folds down a signet's shoulder at exactly
    ///   the slices where the split stepped.
    pub fn sample_spaced(
        &self,
        inner_r: f64,
        n: usize,
        m: &ShankMod,
        field_v: Option<&Density>,
        reference: Option<&ProfileLoop>,
    ) -> ProfileLoop {
        let n = n.clamp(MIN_PROFILE_STEPS, MAX_PROFILE_STEPS);
        let width = (self.width_mm * m.width_scale).max(0.4);
        let thickness = match m.outer_r {
            Some(r) => (r - inner_r).max(0.3),
            None => (self.thickness_mm * m.thickness_scale).max(0.3),
        };

        let hw = width * 0.5;
        // The section spans two intervals, not one symmetric half-width: the
        // **bore** carries the band's body and the **crest** carries whatever is
        // faceted onto it. On a signet those are different shapes — the face is
        // a flat facet cut across the crown of a wider swell — and the draft
        // between them is what makes a head read as a head. Both are absolute in
        // the section's own frame, which is what lets a face that stands upright
        // sit off-centre by a different amount at its crest than at its bore.
        let half_w = self.width_mm * 0.5;
        // Sanitised: both spans feed every corner of the section now, so a
        // non-finite one would put NaN into the loop rather than a bad shape.
        let ok = |v: f64| if v.is_finite() { v } else { 0.0 };
        let b_c = ok(m.z_center_frac * half_w);
        let (b_lo, b_hi) = (b_c - hw, b_c + hw);

        let comfort = self.comfort_fit_mm.clamp(0.0, hw * 0.8);
        // Morph the crown parameters toward the profile's target. A blend of
        // two monotone drops is monotone, so castability survives the ride.
        let mt = if self.morph.is_some() { m.drop_blend.clamp(0.0, 1.0) } else { 0.0 };
        let mlerp = |a: f64, b: f64| a + (b - a) * mt;
        let (crown_src, edge_src, morph_ab) = match (&self.morph, mt > 1e-9) {
            (Some(mo), true) => (
                mlerp(self.crown_mm, mo.crown_mm),
                mlerp(self.edge_round_mm, mo.edge_round_mm),
                Some((mo.shape_a, mo.shape_b)),
            ),
            _ => (self.crown_mm, self.edge_round_mm, None),
        };
        // The comfort dome eats into the band from the inside, so the crown may
        // only take what it leaves. Without this the bore reaches past the outer
        // surface at the band edge and the cross-section folds over itself — a
        // 0.25 mm comfort fit does not fit inside a 0.2 mm edge.
        let crown_cap = (thickness - comfort - MIN_EDGE_MM).max(0.0);
        let crown = (crown_src * m.thickness_scale * m.crown_scale).clamp(0.0, crown_cap);
        let crown = match m.crown_min_mm {
            Some(c) => (-monotone_cap(-crown, -ok(c).clamp(0.0, crown_cap), 0.12)).min(crown_cap),
            None => crown,
        };
        let edge_t = (thickness - crown).max(MIN_EDGE_MM + comfort);
        let draft = self.side_draft_deg.clamp(-20.0, 30.0).to_radians();
        let head_w = m.head.clamp(0.0, 1.0);
        // Side faces slope inward over the edge thickness, narrowing the band.
        // Not under a head: the face span already carries the head's own
        // draft, and the band's on top of it pulls the table in from the
        // silhouette the outline drew. Sanitised because the smooth clamps
        // below propagate a NaN where the hard ones used to swallow it.
        let side_inset = ok((edge_t * draft.tan()).clamp(-hw * 0.4, hw * 0.4)) * (1.0 - head_w);

        // The crest is drafted in from whatever span it was handed, so a mod
        // that hands it the bore's own span behaves exactly as it always did.
        let (t_lo, t_hi) = match m.crest_span {
            Some((lo, hi)) => (ok(lo * half_w), ok(hi * half_w)),
            None => (b_lo, b_hi),
        };
        let (t_lo, t_hi) = if t_lo < t_hi { (t_lo, t_hi) } else { (b_lo, b_hi) };
        let keep0 = (hw * 0.075).max(0.05);
        // The rim fillet takes its radius out of the crest span's ends, so
        // the flat that must straddle the parting plane is measured past it:
        // a 0.6 mm rim on a 0.28 mm straddle rounded the crest away from the
        // plane, and the span-must-reach-the-plane ceiling came back through
        // the fillet at -54 degrees over 0.18% of a Draft heart.
        let keep = keep0 + m.head_rim_mm.clamp(0.0, 2.0) * head_w;
        // The straddle clamps engage and release mid-sweep on an upright
        // outline — a heart's lobe is a patch on one side of the band — and a
        // hard clamp is a slope step in theta that sweeps a crease down the
        // wall at the locus where it bites. Rounded, they cost a whisker of
        // the held flat run and nothing else.
        let kr = keep0 * 0.5;
        let t_mid = 0.5 * (t_lo + t_hi);
        let c_lo = smin(t_lo + side_inset, t_mid - keep, kr);
        let c_hi = smax(t_hi - side_inset, t_mid + keep, kr);

        // The crest sits where the mould parts, plus whatever bias was asked
        // for. A section pushed along the finger has to keep it there: let the
        // crest ride down with the section and the flank between the two leans
        // back over the mould half it sits in — measured at -19 degrees over
        // 0.67% of the surface on a shield head, a real undercut and not facet
        // noise.
        //
        // Which means the crest span has to **reach** the parting plane. An
        // upright outline at its last station does not straddle it — a heart's
        // lobe is a patch on one side of the band and nothing on the other — so
        // a span taken as drawn puts the crest below the plane and turns
        // everything between the two into a ceiling. Measured on a heart:
        // 0.24% of the surface at -77 degrees, and it did not fall with the
        // sweep, which is what tells a real undercut from the crest-line
        // phantom. Widening costs the head's end a flat run of `keep`.
        let want = 0.5 * self.crest_bias.clamp(-1.0, 1.0) * (c_hi - c_lo);
        // The span edge can plunge through this floor at millimetres per
        // degree — a heart's lobe boundary moves 0.86 mm/deg — and a
        // crossfade with a small value-space radius transits in under a
        // degree at that speed, which is still a kink at any sweep
        // resolution: measured as 100 degree grid folds at exactly the two
        // slices where the edge crossed the floor. So the radius follows the
        // station: wide near a face's along-ring ends, where the plunge
        // lives, and tight over the plate's middle, where a wide one drags
        // boundaries that sit legitimately close to the floor — it pulled a
        // heart's cleft half shut. Biased up by the crossfade's worst
        // undershoot of a true max — 0.087 of the radius, at 0.4 radii of
        // separation — so the crest still reaches the parting plane.
        let r_w = kr + ((hw * 0.25).max(keep) - kr) * m.straddle_soft.clamp(0.0, 1.0);
        let (c_lo, c_hi) = (
            smin(c_lo, want - keep - 0.1 * r_w, r_w),
            smax(c_hi, want + keep + 0.1 * r_w, r_w),
        );
        let c_span = (c_hi - c_lo).max(1e-9);
        let margin = (keep / c_span).min(0.45);
        let base_crest_t = ((want - c_lo) / c_span).clamp(margin, 1.0 - margin);
        let flange_v = self.flange.v_pos.clamp(0.0, 1.0);
        // A castable flange position takes the crest with it.
        let crest_t = match self.flange.enabled {
            true if flange_v <= EDGE_FLANGE_T => 0.0,
            true if flange_v >= 1.0 - EDGE_FLANGE_T => 1.0,
            true if (flange_v - base_crest_t).abs() <= CREST_FLANGE_T => flange_v,
            _ => base_crest_t,
        };
        let crest_z = c_lo + c_span * crest_t;

        let facet_rim = ok(m.facet_rim_mm).clamp(0.0, 2.0);
        let cap_r = move |r: f64| match m.outer_max_r {
            Some(cap) => {
                let cap = cap.max(inner_r + MIN_EDGE_MM);
                // The cut-dome arris rounds by the head's own rim radius; a
                // zero radius is the hard cut every other cap wants.
                monotone_cap(r, cap, facet_rim)
            }
            None => r,
        };
        let dome_w = m.dome_drop.clamp(0.0, 1.0);
        let ridge_w = ok(m.ridge_drop).clamp(0.0, 1.0);
        let drop_at = |x: f64| -> f64 {
            let base = match morph_ab {
                None => self.drop(x),
                Some((a2, b2)) => mlerp(self.drop(x), superellipse_drop(x, a2, b2)),
            };
            let d = base + (superellipse_drop(x, 2.0, 2.0) - base) * dome_w;
            let ridge = match m.ridge_table {
                Some(tab) => {
                    let f = x.clamp(0.0, 1.0) * (RIDGE_TABLE - 1) as f64;
                    let i = (f.floor() as usize).min(RIDGE_TABLE - 2);
                    let u = f - i as f64;
                    ok(tab[i] + (tab[i + 1] - tab[i]) * u)
                }
                None => superellipse_drop(x, 2.0, 1.0),
            };
            d + (ridge - d) * ridge_w
        };
        // The flank skew is a power on the normalized distance: monotone in,
        // monotone out, so a skewed flank is still a drop from a single crest.
        let bias = m.flank_bias.clamp(-1.0, 1.0);
        let gamma = |low: bool| {
            let sign = if low { 1.0 } else { -1.0 };
            (1.0 + 0.5 * bias * sign).clamp(0.45, 2.2)
        };
        // Raise the dome's apex and increase its drop by the same amount:
        // lift * (1 - drop) = crown * drop at the requested facet width.
        // This holds the side-wall corner fixed while the cap cuts the face,
        // and preserves the section's single-plateau monotone drop.
        let e_facet = match (m.facet_half > 1e-6, m.outer_max_r.is_some()) {
            (true, true) => {
                let w = ok(m.facet_half * half_w).max(0.0);
                let hi = (c_hi - crest_z).max(1e-6);
                let lo = (crest_z - c_lo).max(1e-6);
                let x = (0.5 * (w / hi + w / lo)).clamp(0.0, 1.0);
                let drop = drop_at(x).clamp(0.0, 0.99);
                crown * drop / (1.0 - drop)
            }
            _ => 0.0,
        };
        // Hold the wall-side corner fixed. Lifting the entire section to cut
        // the facet inflated the cheek into a shelf beneath the face.
        let edge_t = (thickness - crown).max(MIN_EDGE_MM + comfort);
        let r_at = |z: f64| -> f64 {
            let z = z.clamp(c_lo, c_hi);
            let (x, low) = if z <= crest_z {
                ((crest_z - z) / (crest_z - c_lo).max(1e-9), true)
            } else {
                ((z - crest_z) / (c_hi - crest_z).max(1e-9), false)
            };
            let x = if bias.abs() > 1e-9 { x.powf(gamma(low)) } else { x };
            cap_r(inner_r + thickness + e_facet - (crown + e_facet) * drop_at(x))
        };
        // The hollow lifts the whole bore chord; capped so the side wall
        // still has an edge to rise to.
        let lift = ok(m.bore_lift_mm).clamp(0.0, (edge_t - comfort - MIN_EDGE_MM).max(0.0));
        // The comfort dome's apex sits on the parting plane, not on the
        // section's mid-plane: centred on a section slid along the finger,
        // the flank between the two widens toward the plane and locks the
        // bore's sand — 36 ray-release obstructions 0.9 mm deep on a bypass
        // at comfort 0.2. Each side reaches the full depth at its own edge.
        let apex = 0.0_f64.clamp(b_lo, b_hi);
        let (reach_lo, reach_hi) = (apex - b_lo, b_hi - apex);
        let bore_r = |z: f64| -> f64 {
            let reach = if z < apex { reach_lo } else { reach_hi };
            inner_r + lift + comfort * ((z - apex) / reach.max(1e-9)).powi(2)
        };

        // --- Flange band, clamped to sit inside the outer profile. ---
        let flange = self.flange.enabled.then(|| {
            let max_t = c_span * 0.8;
            let t = self.flange.thickness_mm.clamp(MIN_EDGE_MM.min(max_t), max_t);
            let z_c = c_lo + c_span * flange_v;
            let z_lo = (z_c - 0.5 * t).clamp(c_lo, c_hi - t);
            let extent = self.flange.extent_mm.clamp(0.0, width.max(thickness));
            FlangeBand {
                z_lo,
                z_hi: z_lo + t,
                // Floored clear of the dome crest, so the rim is the crest.
                rim_r: cap_r((r_at(z_c) + extent).max(inner_r + thickness + MIN_EDGE_MM)),
            }
        });

        const DENSE: usize = 12;

        // --- Bore span: +hw down to -hw, outward normal facing the finger. ---
        let nb = n * DENSE / 3;
        let bore: Vec<[f64; 2]> = (0..=nb)
            .map(|i| {
                let z = b_hi - (b_hi - b_lo) * (i as f64 / nb as f64);
                [bore_r(z), z]
            })
            .collect();

        // --- Surface span: bottom side face, over the crown, top side face. ---
        let corner_b = [inner_r + edge_t, c_lo];
        let corner_t = [inner_r + edge_t, c_hi];
        let side_b_start = [bore_r(b_lo), b_lo];
        let side_t_end = [bore_r(b_hi), b_hi];

        let ns = n * DENSE * 2 / 3;
        let dome = |z0: f64, z1: f64, steps: usize| -> Vec<[f64; 2]> {
            let steps = steps.max(1);
            (0..=steps)
                .map(|i| {
                    let z = z0 + (z1 - z0) * (i as f64 / steps as f64);
                    [r_at(z), z]
                })
                .collect()
        };

        // Points where the section's slope is discontinuous; a sample row is
        // snapped onto each so the facets meet at the feature instead of
        // chording across it.
        let mut feats: Vec<[f64; 2]> = vec![[r_at(crest_z), crest_z]];

        let outer: Vec<[f64; 2]> = match &flange {
            None => dome(c_lo, c_hi, ns),
            Some(f) => {
                let lo_span = f.z_lo - c_lo;
                let hi_span = c_hi - f.z_hi;
                let span = (lo_span + hi_span).max(1e-9);
                let steps = |s: f64| ((ns as f64 * s / span) as usize).max(2);
                let fillet = |dome_span: f64, flat: f64| {
                    self.flange.edge_round_mm.clamp(0.0, (dome_span.min(flat) * 0.4).max(0.0))
                };
                let mut o: Vec<[f64; 2]> = Vec::with_capacity(ns + 4 * ARC_STEPS);
                if lo_span > 1e-9 {
                    let fr = fillet(lo_span, f.rim_r - r_at(f.z_lo));
                    let d = dome(c_lo, f.z_lo - fr, steps(lo_span));
                    let p0 = *d.last().unwrap_or(&corner_b);
                    o.extend(d);
                    push_arc(&mut o, p0, [r_at(f.z_lo), f.z_lo], [r_at(f.z_lo) + fr, f.z_lo]);
                    feats.push(p0);
                    feats.push([r_at(f.z_lo) + fr, f.z_lo]);
                } else {
                    o.push(corner_b);
                }
                o.push([f.rim_r, f.z_lo]);
                o.push([f.rim_r, f.z_hi]);
                feats.push([f.rim_r, f.z_lo]);
                feats.push([f.rim_r, f.z_hi]);
                if hi_span > 1e-9 {
                    let fr = fillet(hi_span, f.rim_r - r_at(f.z_hi));
                    let d = dome(f.z_hi + fr, c_hi, steps(hi_span));
                    let p0 = [r_at(f.z_hi) + fr, f.z_hi];
                    o.push(p0);
                    push_arc(&mut o, p0, [r_at(f.z_hi), f.z_hi], d[0]);
                    feats.push(p0);
                    feats.push(d[0]);
                    o.extend(d.into_iter().skip(1));
                } else {
                    o.push(corner_t);
                }
                o
            }
        };

        let cap = thickness.min(c_span * 0.5) * 0.45;
        // Under a head the rim rounding is the head's own, not the band's
        // edge fillet: the plate rim is the one edge a signet has, and how
        // hard it reads should not depend on how the shank's edges are broken.
        let er = (edge_src + (m.head_rim_mm - edge_src) * head_w).clamp(0.0, cap);
        // Each end fillet is capped by the dome the flange leaves at that edge.
        let (er_b, er_t) = match &flange {
            Some(f) => (er.min((f.z_lo - c_lo) * 0.4), er.min((c_hi - f.z_hi) * 0.4)),
            None => (er, er),
        };
        // Where the straddle floor holds the span past the outline's own
        // reach, the forced run rolls as one fillet instead of flat plus
        // corner: without it the plate's end is a hard corner migrating
        // across fixed sample rows, which tessellates as 130 degree folds at
        // the face's end. The fillet takes at most 0.85 of the forced run,
        // so the flat still reaches the outline everywhere, and it stops
        // short of the parting plane: the crest has to reach that flat.
        let roll = |er0: f64, w_f: f64, room: f64| {
            if w_f <= 1e-9 {
                er0
            } else {
                er0.max((0.85 * w_f).min(room.max(0.0))).min(cap)
            }
        };
        let w_f_lo = (t_lo + side_inset - c_lo).max(0.0) * head_w;
        let w_f_hi = (c_hi - (t_hi - side_inset)).max(0.0) * head_w;
        let er_b = roll(er_b, w_f_lo, -c_lo * 0.9);
        let er_t = roll(er_t, w_f_hi, c_hi * 0.9);

        // A head's wall is one convex C² curve: vertical into the rim fillet
        // so the plate holds the outline's own shape, vertical again into the
        // bore corner, the whole bore-to-crest offset carried in the belly
        // between — the inflated near-prism the reference heads are, with the
        // heart's cleft riding down it as a smooth cove. Off the head it is
        // the straight chord of the band's own draft. `head` crossfades the
        // two blend weights; both are monotone in `z`, so the wall can never
        // fold back into a ceiling at any mix.
        // A split shank's channel: an inward excursion over the middle of the
        // wall's radial run. The floor faces along the pull and the walls it
        // raises stand radial, so on a side face it is castable the same way
        // any side-face relief is. Capped so the two faces' grooves cannot
        // meet in the middle of the band.
        let groove_cap = ((hw * 0.35).min((thickness - comfort) * 0.9)).max(0.0);
        let groove = ok(m.side_groove_mm).clamp(0.0, groove_cap);
        // A lofted head hands each wall its own profile: finger offsets from
        // the bore edge at evenly spaced radii, read at this radius and
        // pinned to the corner so the fillet lands where it always did.
        let wall_mix = ok(m.wall_mix).clamp(0.0, 1.0);
        // The table's radii are not evenly spaced, so each read finds its
        // span; the table is dense enough along the wall for chords.
        let table_at = |tab: &WallShape, low: bool, r: f64| -> f64 {
            let f = ((r - inner_r) / edge_t.max(1e-9)).clamp(0.0, 1.0);
            let vals = if low { &tab.lo } else { &tab.hi };
            let k = tab.r.partition_point(|&x| x < f).clamp(1, WALL_TABLE - 1);
            let (ra, rb) = (tab.r[k - 1], tab.r[k]);
            let u = if rb > ra { ((f - ra) / (rb - ra)).clamp(0.0, 1.0) } else { 1.0 };
            ok((vals[k - 1] + (vals[k] - vals[k - 1]) * u) * half_w)
        };
        let wall = |z_a: f64, z_b: f64, r0: f64, r1: f64, inward: f64| -> Vec<[f64; 2]> {
            let tab = m.wall;
            let low = inward > 0.0;
            let end = tab.map(|t| table_at(&t, low, r1)).unwrap_or(0.0);
            let lofted_at = |t: f64| -> f64 {
                let r = r0 + (r1 - r0) * t;
                z_a + tab.map(|tb| table_at(&tb, low, r)).unwrap_or(0.0) + (z_b - z_a - end) * t
            };
            // A lofted wall is a curve rather than a chord, so its vertices
            // go by arc length along it rather than by radius: the steep
            // run under the ridge gets its share.
            let ts: Vec<f64> = if tab.is_some() && wall_mix > 1e-9 {
                const FINE: usize = 96;
                let mut cum = Vec::with_capacity(FINE + 1);
                let mut acc = 0.0;
                cum.push(0.0);
                let mut prev = [r0, lofted_at(0.0)];
                for k in 1..=FINE {
                    let t = k as f64 / FINE as f64;
                    let p = [r0 + (r1 - r0) * t, lofted_at(t)];
                    acc += dist(prev, p);
                    cum.push(acc);
                    prev = p;
                }
                let total = acc.max(1e-12);
                (1..FLANK_STEPS)
                    .map(|i| {
                        let want = total * i as f64 / FLANK_STEPS as f64;
                        let k = cum.partition_point(|&c| c < want).clamp(1, FINE);
                        let seg = (cum[k] - cum[k - 1]).max(1e-12);
                        ((k - 1) as f64 + (want - cum[k - 1]) / seg) / FINE as f64
                    })
                    .collect()
            } else {
                (1..FLANK_STEPS).map(|i| i as f64 / FLANK_STEPS as f64).collect()
            };
            ts.into_iter()
                .map(|t| {
                    let s = crate::field::smootherstep(0.0, 1.0, t);
                    let mut z = z_a + (z_b - z_a) * (t + (s - t) * head_w);
                    if tab.is_some() && wall_mix > 1e-9 {
                        z += (lofted_at(t) - z) * wall_mix;
                    }
                    if groove > 1e-9 {
                        let gt = crate::field::smootherstep(0.22, 0.42, t)
                            * (1.0 - crate::field::smootherstep(0.58, 0.78, t));
                        z += inward * groove * gt;
                    }
                    [r0 + (r1 - r0) * t, z]
                })
                .collect()
        };
        let flank_b = wall(b_lo, c_lo, side_b_start[0], corner_b[0], 1.0);
        let flank_t = {
            let mut v = wall(b_hi, c_hi, side_t_end[0], corner_t[0], -1.0);
            v.reverse();
            v
        };
        // The fillet's wall-side tangency sits a full radius back along the
        // wall, so the wall's last `er` of arc belongs to the fillet. On a
        // straight wall the split point is exactly where the fillet's own
        // back-off used to land, so ordinary bands are unchanged.
        let split_at = |pts: &[[f64; 2]], corner: [f64; 2], er: f64, from_end: bool| {
            let mut left = er.max(0.0);
            let mut prev = corner;
            let order: Vec<usize> =
                if from_end { (0..pts.len()).rev().collect() } else { (0..pts.len()).collect() };
            for k in order {
                let p = pts[k];
                let d = dist(prev, p);
                if d >= left {
                    let t = left / d.max(1e-12);
                    let at = [prev[0] + (p[0] - prev[0]) * t, prev[1] + (p[1] - prev[1]) * t];
                    return (if from_end { k + 1 } else { k }, at);
                }
                left -= d;
                prev = p;
            }
            if from_end {
                (0, *pts.first().unwrap_or(&corner))
            } else {
                (pts.len(), *pts.last().unwrap_or(&corner))
            }
        };

        let mut surface: Vec<[f64; 2]> =
            Vec::with_capacity(outer.len() + 2 * FLANK_STEPS + 4 * DENSE + 4);
        surface.push(side_b_start);
        let (kb, side_b_at) = split_at(&flank_b, corner_b, er_b, true);
        surface.extend_from_slice(&flank_b[..kb]);
        let (fb0, fb1) = push_fillet(&mut surface, side_b_at, corner_b, &outer, false, er_b);
        surface.extend(trim_outer(&outer, er_b, er_t));
        let (kt, side_t_at) = split_at(&flank_t, corner_t, er_t, false);
        let (ft0, ft1) = push_fillet(&mut surface, side_t_at, corner_t, &outer, true, er_t);
        surface.extend_from_slice(&flank_t[kt..]);
        surface.push(side_t_end);
        dedup(&mut surface);
        feats.extend([fb0, fb1, ft0, ft1]);
        let feature_v = project_fractions(&surface, &feats);

        // --- Place the vertex budget. ---
        let len_b = polyline_len(&bore);
        let len_s = polyline_len(&surface);

        let pts: Vec<ProfileSample> = match field_v {
            // Equal arc length: the budget goes by span length and the samples
            // sit evenly along each, except that a sample is snapped onto
            // every feature so no facet chords across a slope discontinuity.
            None => {
                let total = (len_b + len_s).max(1e-9);
                // The split comes from the reference loop when there is one:
                // rounding it per slice renumbers every surface row at the
                // slices where it steps, and the grid tears there.
                let n_s = match reference {
                    Some(rl) if !rl.pts.is_empty() => {
                        let frac =
                            (rl.pts.len() - rl.surface_start) as f64 / rl.pts.len() as f64;
                        ((n as f64 * frac).round() as usize).clamp(12, n - 12)
                    }
                    _ => ((n as f64 * len_s / total).round() as usize).clamp(12, n - 12),
                };
                let even = |c: usize| (0..c).map(|i| i as f64 / c as f64).collect::<Vec<f64>>();
                let bore_pts = resample_at(&bore, &even(n - n_s));
                let surf_pts = resample_at(
                    &surface,
                    &snap_positions(n_s, reference.map_or(&feature_v[..], |rl| &rl.feature_v)),
                );
                bore_pts
                    .into_iter()
                    .map(|p| ProfileSample::bare(p[0], p[1], false))
                    .chain(surf_pts.into_iter().map(|p| ProfileSample::bare(p[0], p[1], true)))
                    .collect()
            }
            // By detail. Resampled as one closed polyline rather than two spans:
            // the corners where the bore meets the side faces are then interior
            // to the curvature density and always earn a sample. Sampling the
            // spans apart leaves those corners cut across by a chord, and a
            // chopped corner shrinks only as 1/n where a chorded curve shrinks
            // as 1/n² — so it comes to dominate however large the budget gets.
            Some(f) => {
                let mut closed = bore.clone();
                closed.extend_from_slice(&surface[1..]);
                let mut d = adaptive::curvature_density(&closed);
                d.finish_against(d.peak());
                // The field only displaces the surface span, which is the tail
                // of the loop.
                let total = (len_b + len_s).max(1e-9);
                d.combine_range(f, len_b / total, 1.0);

                resample_at(&closed, &d.positions(n))
                    .into_iter()
                    .zip(d.positions(n))
                    .map(|(p, t)| ProfileSample::bare(p[0], p[1], t * total >= len_b))
                    .collect()
            }
        };

        finish_loop(pts, feature_v)
    }
}

/// One vertex of the swept cross-section.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProfileSample {
    /// Radius from the ring axis, mm.
    pub r: f64,
    /// Axial position, mm.
    pub z: f64,
    /// Outward 2D normal, radial component.
    pub nr: f64,
    /// Outward 2D normal, axial component.
    pub nz: f64,
    /// Arc distance along the non-bore surface, mm.
    pub v_mm: f64,
    /// Whether this vertex lies on the displaceable outer surface.
    pub surface: bool,
    /// Displacement weight, fading to zero at the bore corners.
    pub weight: f64,
}

impl ProfileSample {
    fn bare(r: f64, z: f64, surface: bool) -> Self {
        Self { r, z, surface, ..Default::default() }
    }
}

/// A closed cross-section loop plus the parameterization the height field uses.
#[derive(Clone, Debug, Default)]
pub struct ProfileLoop {
    pub pts: Vec<ProfileSample>,
    /// Total arc length of the displaceable surface, mm. This is the `v` span.
    pub surface_len_mm: f64,
    /// `v` of the crest (maximum radius), mm.
    pub crest_v_mm: f64,
    /// Maximum radius, mm.
    pub crest_radius_mm: f64,
    /// Index of the first displaceable vertex.
    pub surface_start: usize,
    /// Normalized positions (0..1 along the surface span) of the section's
    /// slope discontinuities: crest, fillet tangencies, flange corners. A
    /// sample row sits on each, and refinement can split at them.
    pub feature_v: Vec<f64>,
}

impl ProfileLoop {
    /// The weighted mean of loops sampled alike; everything but position and direction comes from `mid`.
    pub(crate) fn averaged(cuts: &[(f64, &ProfileLoop)], mid: &ProfileLoop) -> ProfileLoop {
        let mut out = mid.clone();
        let n = out.pts.len();
        let cuts: Vec<&(f64, &ProfileLoop)> = cuts.iter().filter(|(_, l)| l.pts.len() == n).collect();
        let total: f64 = cuts.iter().map(|(w, _)| w).sum();
        for (i, p) in out.pts.iter_mut().enumerate() {
            let mean = |f: fn(&ProfileSample) -> f64| cuts.iter().map(|(w, l)| w * f(&l.pts[i])).sum::<f64>() / total;
            (p.r, p.z) = (mean(|p| p.r), mean(|p| p.z));
            let (nr, nz) = (mean(|p| p.nr), mean(|p| p.nz));
            let len = nr.hypot(nz);
            if len > 1e-6 {
                (p.nr, p.nz) = (nr / len, nz / len);
            }
        }
        if let Some(top) = out.pts.iter().map(|p| p.r).max_by(f64::total_cmp) {
            out.crest_radius_mm = top;
        }
        out
    }

    /// Surface arc at which the outermost metal crosses the band's mid-plane, mm.
    pub fn middle_v_mm(&self) -> Option<f64> {
        self.pts
            .windows(2)
            .filter(|w| w[0].surface && w[1].surface && (w[0].z <= 0.0) != (w[1].z <= 0.0))
            .map(|w| {
                let t = w[0].z / (w[0].z - w[1].z);
                (w[0].r + (w[1].r - w[0].r) * t, w[0].v_mm + (w[1].v_mm - w[0].v_mm) * t)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, v)| v)
    }

    pub fn len(&self) -> usize {
        self.pts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pts.is_empty()
    }

    /// Axial extent (min z, max z), mm.
    pub fn z_range(&self) -> (f64, f64) {
        self.pts.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
            (lo.min(p.z), hi.max(p.z))
        })
    }
}

// --- Shank modulation ------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShankKind {
    Uniform,
    Tapered,
    ReverseTaper,
    Pinched,
    Bombe,
    Saddle,
    Cathedral,
    Wave,
    Twist,
    EuroFlat,
    FlatTop,
    Split,
    /// The two arms pass each other over the top.
    Bypass,
    Signet,
    /// Authored stations interpolated smoothly around the ring.
    Keyframes,
}

impl ShankKind {
    pub const ALL: &'static [ShankKind] = &[
        ShankKind::Uniform,
        ShankKind::Tapered,
        ShankKind::ReverseTaper,
        ShankKind::Pinched,
        ShankKind::Bombe,
        ShankKind::Saddle,
        ShankKind::Cathedral,
        ShankKind::Wave,
        ShankKind::Twist,
        ShankKind::EuroFlat,
        ShankKind::FlatTop,
        ShankKind::Split,
        ShankKind::Bypass,
        ShankKind::Signet,
        ShankKind::Keyframes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ShankKind::Uniform => "Uniform",
            ShankKind::Tapered => "Tapered",
            ShankKind::ReverseTaper => "Reverse Taper",
            ShankKind::Pinched => "Pinched",
            ShankKind::Bombe => "Bombé",
            ShankKind::Saddle => "Saddle",
            ShankKind::Cathedral => "Cathedral",
            ShankKind::Wave => "Wave",
            ShankKind::Twist => "Twist",
            ShankKind::EuroFlat => "Euro (flat bottom)",
            ShankKind::FlatTop => "Flat top",
            ShankKind::Split => "Split shank",
            ShankKind::Bypass => "Bypass",
            ShankKind::Signet => "Signet",
            ShankKind::Keyframes => "Keyframes",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ShankKind::Uniform => "Constant section all the way around.",
            ShankKind::Tapered => "Narrows toward the bottom of the finger.",
            ShankKind::ReverseTaper => "Narrows toward the top, widening at the palm.",
            ShankKind::Pinched => "Waists in just below the top, so the crown reads set-off.",
            ShankKind::Bombe => "Swells full and round at the top, slimming to the palm.",
            ShankKind::Saddle => "Low, wide top hugging the finger, round through the palm.",
            ShankKind::Split => "Flares wide over the top with a channel carved into each side \
                                 face, so the shank reads as two diverging rails. A real split — \
                                 two crests — cannot part from a two-part mould; the groove lives \
                                 on the side faces, whose walls stay parallel to the pull.",
            ShankKind::Bypass => "The two arms of the shank slide past each other over the top: \
                                  one rides up the finger, the other down, and the band widens to \
                                  carry both where they cross. One crest the whole way, held on the \
                                  parting plane, with the arms told apart by a channel in each side \
                                  face — a seam along the crest would be a valley no mould parts.",
            ShankKind::Keyframes => "Your own stations around the ring — width, thickness and \
                                     crown at each, blended smoothly and closing on itself.",
            ShankKind::Cathedral => "Shoulders swell toward the top of the ring.",
            ShankKind::Wave => {
                "The band's edges wave along the finger while the crest stays level — one \
                 wave is the curved band that hugs a solitaire."
            }
            ShankKind::Twist => {
                "Reads as a twisted band: the edges wave while the steep flank alternates \
                 sides, so the light-line spirals — and everything still pulls. A true helix \
                 locks in the sand."
            }
            ShankKind::EuroFlat => "Flat chord across the bottom so the ring will not spin.",
            ShankKind::FlatTop => "Flat chord faceted across the top of the ring.",
            ShankKind::Signet => {
                "Narrow shank swelling into a broad, flat-topped head. The head is the band \
                 itself — the face outline is the band's own silhouette and the table is its \
                 crest — so set Width to the head and let the taper make the rest."
            }
        }
    }
}

/// A signet head: the band's own swell into a broad, flat-topped face.
///
/// Not a pad standing on the band — the head *is* the band over its arc. The
/// **body** is the band's plan silhouette, the union of the face's outline and
/// a long swell that carries the width back to the shank; the **table** is the
/// band's crest, solved onto a plane; and the **shoulder** is the arc over
/// which that crest falls back to the shank. Everything is one continuous
/// sweep, which is why there is no seam where a head meets a shoulder.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct SignetHead {
    /// Plan silhouette of the face. The band's width follows it over the head.
    pub outline: SignetOutline,
    /// Where the head sits round the ring, degrees. 90 is the top.
    pub theta_deg: f64,
    /// Extent of the face around the ring, mm, measured on the table plane.
    /// The extent *across* the band is the profile's own width.
    pub length_mm: f64,
    /// How far the centre of the table stands above the band's crest, mm. The
    /// ends of a flat table stand higher still — that is what a plane does over
    /// a curve, and it is the chunk a signet head reads as.
    pub rise_mm: f64,
    /// Arc over which the crest falls from the head back to the shank, degrees.
    pub shoulder_deg: f64,
    /// Arc over which the *width* comes back to the shank, degrees. Much longer
    /// than the face or the shoulder: this is what a signet reads as from the
    /// side. `None` takes it from the head's own half-angle, which is what
    /// makes a big head flare further than a small one.
    #[serde(default)]
    pub swell_deg: Option<f64>,
    /// How far the body under the table rounds away from the face's outline.
    /// 0 extrudes the face straight down to the finger; 1 leaves the shape on
    /// the table and fairs everything beneath it.
    #[serde(default = "default_body_fair")]
    pub body_fair: f64,
    /// How flat the table is: 1 is a true plane, 0 keeps the profile's own
    /// crown so the head stays domed.
    pub table_flat: f64,
    /// Dome standing on the table's centre, mm — a cabochon or buff-top head.
    /// Besides the look, a domed table has real draft everywhere, where a
    /// dead-flat one is the zero-draft plane behind the refined-build phantom.
    #[serde(default)]
    pub table_dome_mm: f64,
    /// Hollow under the head, mm: a scoop from the finger hole up into the
    /// head's belly, full under the face and fading with the head's own
    /// presence over the shoulder. Lightens a heavy head. The bore is a
    /// vertical wall at any radius, so it costs nothing at the pull; the
    /// wall it leaves is what the verdict measures.
    #[serde(default)]
    pub hollow_mm: f64,
    /// Rounding between the table and the head's walls, mm. The face outline
    /// is the head's one real edge, and this is how hard it reads. Measured on
    /// the reference heart: the rim's rounding reaches 0.9 mm below the plane,
    /// and it is the only place on the whole head with any edge at all.
    #[serde(default = "default_rim_round")]
    pub rim_round_mm: f64,
    /// 0 keeps the reference construction — the band's plan follows the faired
    /// outline and the wall stands as an inflated prism. 1 cuts the face from
    /// a swollen dome instead: the plan ignores the outline entirely, every
    /// section keeps its own crown, and the facet is a radius cap at the table
    /// plane — the outline emerges as the curve where the plane meets the
    /// dome. Each section is then a single-plateau monotone drop, so the cut
    /// releases by construction and the outline's corners never pinch the
    /// flank.
    #[serde(default)]
    pub dome: f64,
    /// Share of the lofted construction, 0..1: the head as CrossGems builds
    /// it, one loose cubic loft from the table's rim through a grown body
    /// outline down to the ring's equator silhouette. The flank bulges a
    /// few tenths under the table and curls back under toward the finger,
    /// and the shoulder is one smooth sheet to the shank. 0 keeps the
    /// reference prism and its swell.
    #[serde(default)]
    pub loft: f64,
    /// Lofted heads only: how much wider than the table the body outline
    /// is along the ring, mm, three millimetres under the table.
    #[serde(default = "default_loft_grow")]
    pub loft_frontal_mm: f64,
    /// Lofted heads only: the same growth across the band, mm.
    #[serde(default = "default_loft_grow")]
    pub loft_lateral_mm: f64,
    /// Radius, mm, rounding the crest's corner at the table's theta-end on a
    /// lofted head. 0 leaves the corner as the loft draws it.
    ///
    /// Inside the table the crest is the plane solve and *climbs* as
    /// `plane / cos`; past the table's end it is the loft's own fall and
    /// *dives*. The slope flips sign at that station, which is a corner in
    /// the silhouette and reads as a hard ridge down the head's flank —
    /// measured on a 13 mm cushion as a curvature step of 0.0353 per deg^2
    /// against 0.0004 either side. The prism construction rounds the same
    /// pair with `smin(climb, dive, rim)`; this is that fillet for the loft.
    /// Left at 0 by default so the factory rebuilds stay bit-identical.
    #[serde(default)]
    pub crest_round_mm: f64,
    /// Half-arc, degrees, over which neighbouring sections are averaged where
    /// the face ends and where a loft hands over to the shank. 0 averages nothing.
    #[serde(default)]
    pub fair_deg: f64,
}

fn default_loft_grow() -> f64 {
    LOFT_GROW_MM
}

fn default_body_fair() -> f64 {
    HEAD_BODY_FAIR
}

fn default_rim_round() -> f64 {
    HEAD_RIM_ROUND
}

/// Extent of a signet face around the ring, mm.
pub const HEAD_LENGTH_MM: f64 = 12.0;
/// How far the centre of a signet table stands above the band's crest, mm.
pub const HEAD_RISE_MM: f64 = 0.3;
/// Arc a signet shoulder takes to fall from the head to the shank, degrees.
///
/// Measured off `BlankSignet.obj`: its crest follows the table plane out to the
/// face's edge at 31.6 degrees, peaks at the table's corner, and is back on the
/// shank by 75 — 43 degrees of fall.
pub const HEAD_SHOULDER_DEG: f64 = 43.0;
/// Shape of that fall as `(1 - s)^p`.
///
/// The reference leaves the table's rim **already diving** and eases into the
/// shank, which is the opposite of a Hermite: 0.85 of the drop left 3 degrees
/// past the rim against a Hermite's 0.97, and 0.14 at 23 degrees against 0.23.
/// A rim is an edge, and the flank under it is a fillet running out flat.
pub const HEAD_SHOULDER_POW: f64 = 2.4;
/// Arc a signet's *width* takes to come back to the shank, as a multiple of the
/// head's own half-angle.
///
/// A **ratio** and not an angle, because the swell is the head's influence and a
/// bigger head reaches further. Two real signets, measured off their meshes and
/// agreeing to within a tenth:
///
/// | | half-angle | swell | ratio |
/// | --- | --- | --- | --- |
/// | `BlankSignet.obj`, 14.7 mm round face | 32.4° | 78° | 2.4 |
/// | the heart signet, 18.5 mm face on a size 7 | 41.7° | 100° | 2.4 |
///
/// A fixed 75° came from the first alone, and on the second it ran the swell out
/// by 80 degrees where the ring is still flaring past 90.
pub const HEAD_SWELL_RATIO: f64 = 2.4;
/// How far the body under a signet's table rounds away from the face outline.
pub const HEAD_BODY_FAIR: f64 = 1.0;
/// Half-angle a head may reach before a table plane runs away from the band:
/// the plane's radius goes as `1/cos`, so this is what bounds the length.
pub const HEAD_MAX_HALF_DEG: f64 = 70.0;
/// Shank width as a fraction of the head at full strength.
pub const SIGNET_MIN_SHANK_FRAC: f64 = 0.16;
/// How much a signet shank rounds off as it narrows. The crown clamp caps it.
pub const SIGNET_SHANK_ROUNDING: f64 = 9.0;
/// How much of its thickness a signet shank gives up behind the head. It keeps
/// most of it, which is what leaves a round wire at the back rather than a
/// ribbon.
pub const SIGNET_SHANK_THIN: f64 = 0.10;
/// How much narrower the face is at the table than where it meets the band, as
/// a share of the head's width.
///
/// A signet's head is not a straight-sided slab: its flanks are drafted, so the
/// table is a slightly smaller copy of the outline that carries it. Measured on
/// `BlankSignet.obj`, the body is 16.0 mm across where its table is 14.7 — and
/// those flanks are the surface a two-part mould has to slide off, so drafting
/// them is worth more than the look.
pub const HEAD_FACE_DRAFT: f64 = 0.02;

/// Crown depth of a cut-dome head, as a share of the head's thickness. The
/// facet cap needs a dome worth slicing: at a band's own shallow crown the
/// cut bites microns and the facet edge turns to a wavy smear.
pub const HEAD_DOME_CROWN: f64 = 0.5;

/// How far the cut-dome facet inscribes inside the dome's own span. The
/// reference blank carries a 14.7 mm table on a 16.0 mm body — 0.92 — and a
/// facet allowed to reach the band edge exits through the corner instead of
/// the dome: measured -7.7 degrees where a diamond's widest vertex met the
/// edge fillet.
pub const HEAD_DOME_INSET: f64 = 0.90;
/// Taper strength a fresh signet head starts at.
pub const SIGNET_TAPER: f64 = 0.85;
/// Angle off the head at which a loft hands over to the plain shank, degrees.
const LOFT_END_DEG: f64 = 89.35;
/// Share a section `x` of the way out along a fairing arc has in the average.
pub(crate) fn fair_weight(x: f64) -> f64 {
    (1.0 - x * x).max(0.0).powi(2)
}
/// Default rounding between a head's table and its walls, mm.
///
/// The reference heart has **no sharp edges at all** outside its bore break —
/// a dihedral census over its mesh finds 0.0 mm of >=15 degree creases
/// anywhere else, with the rim's rounding reaching 0.9 mm below the plane.
/// The face outline still reads as an edge because the fillet is small
/// against the head; it is just never a corner.
pub const HEAD_RIM_ROUND: f64 = 0.6;
/// Fillet where the outline crosses the swell, as a share of the width the
/// taper takes away. A bare crossing is a corner in the silhouette.
pub const HEAD_SHANK_FILLET: f64 = 0.12;
/// Arc over which the body hands the head's outline over to the swell, as a
/// share of the face's own half-angle, ending at the face's end.
pub const HEAD_EDGE_BREAK: f64 = 0.45;
/// How far into the swell the outline-against-swell fillet opens to full size,
/// as a share of the swell's arc.
///
/// It has to open somewhere: at the head the two are equal, and a fillet there
/// would round the tie upward and push the band past full width. Opening it over
/// the whole swell instead leaves it too small where a straight-sided outline
/// crosses — a rectangle steps 0.25 of full width per degree against 0.10.
pub const HEAD_FILLET_ON: f64 = 0.12;
/// How far inside its end the face's outline read is held, as a share of the
/// half-length.
///
/// Zero: the outline is read to its true end, which is what closes a heart's
/// lobes instead of chopping them. The fin this hold once prevented — a table
/// read at a point wedging the section to nothing — is prevented at the source
/// now: the straddle floor keeps every crest span a real strip and the forced
/// run rolls as one fillet. The approach to the hold is still smoothed
/// ([`ShankStyle::head_at`]), so raising this again cannot kink the sweep.
pub const HEAD_TAKEOFF: f64 = 0.0;

// Tie-exact smooth maximum; the design rationale lives on its definition. Two
// curves meeting tangentially — the outline and the swell — are a tie
// everywhere they touch, and a quadratic smooth-max rounding that tie outward
// once fattened the whole shank by 4%.
use crate::field::smax;

/// Minimum with the same rounded corner.
fn smin(a: f64, b: f64, r: f64) -> f64 {
    -smax(-a, -b, r)
}

/// Rounded minimum with nonnegative partial derivatives. Unlike the tie-exact
/// union, it cannot turn a monotone section into an undercut beside the cap.
/// Rounding removes material only in a radius-wide neighbourhood of the join.
fn monotone_cap(surface: f64, cap: f64, radius: f64) -> f64 {
    if radius <= 1e-9 {
        return surface.min(cap);
    }
    let h = (1.0 - (surface - cap).abs() / radius).max(0.0);
    surface.min(cap) - radius * h * h * 0.25
}

#[cfg(test)]
#[test]
fn rounded_cap_cannot_introduce_a_reverse_slope() {
    for radius in [0.0, 0.05, 0.55, 2.0] {
        let mut previous = f64::NEG_INFINITY;
        for i in 0..4001 {
            let surface = 8.0 + i as f64 * 0.001;
            let value = monotone_cap(surface, 10.0, radius);
            assert!(
                value + 1e-12 >= previous,
                "reverse slope at {surface}, radius {radius}"
            );
            assert!(value <= surface.min(10.0) + 1e-12, "rounding adds a lip");
            previous = value;
        }
    }
}

#[cfg(test)]
#[test]
fn widening_a_cut_face_does_not_inflate_its_side_wall() {
    let profile = BandProfile {
        width_mm: 12.0,
        thickness_mm: 3.0,
        crown_mm: 1.5,
        edge_round_mm: 0.0,
        comfort_fit_mm: 0.0,
        side_draft_deg: 0.0,
        ..Default::default()
    };
    let wall_top = |facet_half| {
        let section = profile.sample_mod(
            10.0,
            1024,
            &ShankMod {
                outer_r: Some(13.0),
                outer_max_r: Some(13.0),
                facet_half,
                dome_drop: 1.0,
                ..ShankMod::identity()
            },
        );
        section
            .pts
            .iter()
            .filter(|p| p.surface && p.z.abs() > 6.0 - 1e-9)
            .map(|p| p.r)
            .fold(0.0_f64, f64::max)
    };
    let (narrow, wide) = (wall_top(0.2), wall_top(0.75));
    assert!((narrow - wide).abs() < 0.003,
        "forming the face must not raise a shelf on the cheek: {narrow} -> {wide}");
}

impl Default for SignetHead {
    fn default() -> Self {
        Self {
            outline: SignetOutline::Oval,
            theta_deg: TOP_DEG,
            length_mm: HEAD_LENGTH_MM,
            rise_mm: HEAD_RISE_MM,
            shoulder_deg: HEAD_SHOULDER_DEG,
            swell_deg: None,
            body_fair: HEAD_BODY_FAIR,
            table_flat: 1.0,
            table_dome_mm: 0.0,
            hollow_mm: 0.0,
            rim_round_mm: HEAD_RIM_ROUND,
            dome: 0.0,
            loft: 0.0,
            loft_frontal_mm: LOFT_GROW_MM,
            loft_lateral_mm: LOFT_GROW_MM,
            crest_round_mm: 0.0,
            fair_deg: 0.0,
        }
    }
}

impl SignetHead {
    /// The default head on the lofted body: what a new signet gets.
    pub fn lofted() -> Self {
        Self { loft: 1.0, ..Self::default() }
    }

    /// The effective `(loft, dome)` strengths: the cut dome takes precedence,
    /// so a deeply lobed plan sent onto the dome by `suggest_dome` lands
    /// there whether or not the head is lofted.
    pub fn mix(&self) -> (f64, f64) {
        let dome = self.dome.clamp(0.0, 1.0);
        (self.loft.clamp(0.0, 1.0) * (1.0 - dome), dome)
    }

    /// The arc the width takes to come back to the shank, given the head's own
    /// half-angle. Set outright if asked, and otherwise scaled with the head.
    pub fn swell_arc_deg(&self, face_half_deg: f64) -> f64 {
        self.swell_deg
            .unwrap_or(face_half_deg * HEAD_SWELL_RATIO)
            .clamp(1.0, 170.0)
    }

    /// Size the face to the shape, so picking an outline gives that shape
    /// rather than the last one stretched to a new silhouette.
    pub fn fit_length_to(&mut self, band_width_mm: f64) {
        self.length_mm = (band_width_mm.max(1.0) * self.outline.head_aspect()).clamp(2.0, 40.0);
    }
}

/// Where one ring angle falls on a signet head.
#[derive(Clone, Copy, Debug)]
pub struct HeadAt {
    /// Position along the table plane in half-lengths: 0 at the centre, ±1 at
    /// the two ends, saturating there. Signed, because an outline need not be
    /// symmetric — a shield's flat top and its point are opposite ends of the
    /// head, and folding them together would leave two flat tops.
    pub x: f64,
    /// How far the **body** reaches across the band here, as `(low, high)`
    /// fractions of the head's half-width. An interval rather than a width: an
    /// upright outline reaches further one way than the other, and that is what
    /// moves the band off its own mid-plane.
    pub reach: (f64, f64),
    /// How far it reaches at the **crest**, in the same units — the table, a
    /// drafted copy of the same shape. `reach` is what the band spans at its
    /// bore; the difference between the two is the draft on the head's flanks.
    pub face: (f64, f64),
    /// 1 anywhere on the table, falling to 0 where the shank is plain again.
    pub on_head: f64,
    /// Facet half-width across the band for the cut-dome construction, in the
    /// same half-width fractions as `face`, already closed at the face ends.
    pub facet_half: f64,
    /// The table plane's radius at this angle — the cut-dome's radial cap.
    pub cap_r: f64,
    /// Radius the crest reaches here, mm.
    pub outer_r: f64,
    /// A lofted head's own wall profile between the bore and the crest.
    pub wall: Option<WallShape>,
    /// How far the section follows `wall` over the band's own wall, 0..1.
    pub wall_mix: f64,
    /// A lofted head's rounded ridge past the table: how far the crest
    /// stands over the chord `face` spans, mm. Zero on the table.
    pub ridge_crown: f64,
    /// That ridge's own drop law over the chord, from the loft.
    pub ridge_table: Option<[f64; RIDGE_TABLE]>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ShankStyle {
    pub kind: ShankKind,
    /// Strength of the modulation, 0..1. On a signet this is how far the shank
    /// narrows behind the head.
    pub amount: f64,
    /// Wave only: waves per revolution. Integer, so the band closes on itself.
    #[serde(default = "default_waves")]
    pub waves: u32,
    /// Signet only: the head the band swells into.
    #[serde(default)]
    pub head: SignetHead,
    /// Further heads — a toi et moi carries two. Each is a full
    /// [`SignetHead`]; the band is the union of all of them and the shank.
    /// Faces work side by side; overlapping tables union by `smax` and read
    /// as one wider head.
    #[serde(default)]
    pub extra_heads: Vec<SignetHead>,
    /// Authored stations for [`ShankKind::Keyframes`], any order, capped at
    /// 16. `amount` scales how far each pulls from the plain band.
    #[serde(default)]
    pub keys: Vec<ShankKey>,
    /// Imported signet plans, indexed by [`SignetOutline::Custom`]. In the
    /// design and not a global library, so a file with a custom head renders
    /// identically on any machine.
    #[serde(default)]
    pub custom_outlines: Vec<crate::field::CustomOutline>,
    /// Bypass only: degrees along the ring the arms' union is faired over,
    /// so each arm's tip ramps into the other arm instead of stepping; 0
    /// keeps the hard union. Written only when non-zero, and fenced at
    /// format 6 then.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub bypass_fair_deg: f64,
}

fn default_waves() -> u32 {
    1
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// Circular local maxima of a boundary-radius table with prominence over
/// 0.02 of the unit box — the lobe count of a plan.
fn prominent_maxima(r: &[f32]) -> usize {
    let n = r.len();
    if n < 8 {
        return 0;
    }
    let at = |i: isize| r[i.rem_euclid(n as isize) as usize] as f64;
    let mut count = 0;
    for i in 0..n as isize {
        let v = at(i);
        if at(i - 1) >= v || at(i + 1) > v {
            continue;
        }
        // Prominence: how far the radius falls on the shallower side before
        // rising past this peak again.
        let drop = |dir: isize| {
            let mut lowest = v;
            for k in 1..n as isize {
                let w = at(i + dir * k);
                if w > v {
                    break;
                }
                lowest = lowest.min(w);
            }
            v - lowest
        };
        if drop(1).min(drop(-1)) > 0.02 {
            count += 1;
        }
    }
    count
}

/// One authored station for [`ShankKind::Keyframes`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShankKey {
    /// Where round the ring, degrees. 90 is the top.
    pub theta_deg: f64,
    pub width_scale: f64,
    pub thickness_scale: f64,
    /// Crown rounding at this station; 1 is the profile's own.
    pub crown_scale: f64,
}

impl Default for ShankKey {
    fn default() -> Self {
        Self { theta_deg: TOP_DEG, width_scale: 1.0, thickness_scale: 1.0, crown_scale: 1.0 }
    }
}

impl Default for ShankStyle {
    fn default() -> Self {
        Self {
            kind: ShankKind::Uniform,
            amount: 0.5,
            waves: default_waves(),
            custom_outlines: Vec::new(),
            head: SignetHead::default(),
            extra_heads: Vec::new(),
            keys: Vec::new(),
            bypass_fair_deg: 0.0,
        }
    }
}

impl ShankStyle {
    /// The imported plan a [`SignetOutline::Custom`] names, if it is on this
    /// design.
    pub fn custom_outline(&self, o: SignetOutline) -> Option<&crate::field::CustomOutline> {
        match o {
            SignetOutline::Custom(i) => self.custom_outlines.get(i as usize),
            _ => None,
        }
    }

    /// [`SignetOutline::extent`], with `Custom` resolved against this
    /// design's own registry — the one reader the head construction uses.
    pub fn outline_extent(&self, o: SignetOutline, x: f64) -> (f64, f64) {
        match self.custom_outline(o) {
            Some(c) => c.extent_at(x),
            None => o.extent(x),
        }
    }

    /// [`SignetOutline::body_extent`], resolved the same way.
    pub fn outline_body_extent(&self, o: SignetOutline, x: f64) -> (f64, f64) {
        match self.custom_outline(o) {
            Some(c) => c.body_extent_at(x),
            None => o.body_extent(x),
        }
    }

    /// [`SignetOutline::head_aspect`], with `Custom` reading the imported
    /// shape's own box ratio.
    pub fn outline_aspect(&self, o: SignetOutline) -> f64 {
        match self.custom_outline(o) {
            Some(c) => c.aspect.clamp(0.05, 20.0),
            None => o.head_aspect(),
        }
    }

    /// The cut-dome share a plan reads best at: 0 for the builtins and for
    /// gently shaped imports — the prism carries their outline cleanly, a
    /// heart's cleft riding the wall as one smooth cove — and 1 for deeply
    /// lobed imports, whose four-plus coves corrugate a prism's flank. On
    /// the dome the body is one smooth lens and the lobes read in the
    /// arris, which is the castable read of a clover or a star. The
    /// importer's `fair_r` already measures exactly this (it grows with the
    /// plan's hull defect), so it is the signal.
    pub fn suggest_dome(&self, o: SignetOutline) -> f64 {
        match self.custom_outline(o) {
            Some(c) if c.fair_r > 1.2 => 1.0,
            // Many shallow lobes corrugate a prism just as surely as few
            // deep ones — a six-lobe rosette ripples at a hull defect a
            // heraldic shield's single notch exceeds. Four or more prominent
            // radius maxima with any real concavity is the lobed signature;
            // a square's four corners have the maxima but no defect, a
            // shield or heart has the defect but only three maxima.
            Some(c) if c.fair_r > 0.9 && prominent_maxima(&c.r) >= 4 => 1.0,
            _ => 0.0,
        }
    }

    /// Adopt an imported plan and aim a head at it: appends to the registry
    /// (reusing a same-named entry) and returns the variant to set.
    pub fn adopt_outline(&mut self, outline: crate::field::CustomOutline) -> SignetOutline {
        let i = match self.custom_outlines.iter().position(|c| c.name == outline.name) {
            Some(i) => {
                self.custom_outlines[i] = outline;
                i
            }
            None => {
                self.custom_outlines.push(outline);
                self.custom_outlines.len() - 1
            }
        };
        SignetOutline::Custom(i.min(u8::MAX as usize) as u8)
    }

    /// Switch to a signet and give the head proportions that read as one,
    /// rather than leaving it on whatever the last style used. A new signet
    /// is lofted; a head read from a file without `loft` stays the prism.
    pub fn apply_signet(&mut self, band_width_mm: f64) {
        self.kind = ShankKind::Signet;
        self.amount = SIGNET_TAPER;
        self.head.fit_length_to(band_width_mm);
        self.head.loft = 1.0;
    }

    /// Share of the head width left at a ring angle, and where that width sits
    /// across the band — the band is the **union** of two strips, the shank
    /// running the whole way round and the face standing where it stands.
    ///
    /// A union, not a blend. The outline is followed as drawn wherever it
    /// stands clear: easing it into the shank fattens the shape, and the whole
    /// point of the head is that its silhouette *is* the face. What the two
    /// need is a fillet where they cross, which is what [`smax`] and [`smin`]
    /// give.
    ///
    /// Returns `(width_frac, centre_frac)`, both against the unmodulated width.
    pub fn signet_band(
        &self,
        theta_deg: f64,
        inner_r: f64,
        base_outer_r: f64,
        band: &BandProfile,
    ) -> (f64, f64) {
        let (lo, hi) = self.signet_span(theta_deg, inner_r, base_outer_r, band);
        ((hi - lo) * 0.5, (hi + lo) * 0.5)
    }

    /// The band's span at its bore, as `(low, high)` fractions of the head's
    /// half-width — the union of every head's reach and the shank strip.
    pub fn signet_span(
        &self,
        theta_deg: f64,
        inner_r: f64,
        base_outer_r: f64,
        band: &BandProfile,
    ) -> (f64, f64) {
        let shank = self.signet_shank_frac(theta_deg);
        // A floor, not a blend. The swell already lands on the shank, so this
        // only catches an outline narrower across the band than the shank it
        // stands on — a heart's dimple against a barely-tapered band. A hard
        // floor, deliberately: a crossfaded one dips below `reach` near the
        // swell's tail, past the crest span's 2% draft margin, and the crest
        // pokes through the body as a thin ceiling ring — measured 0.18% on a
        // Draft heart. Behind the head the floor is an exact tie and costs
        // nothing. Heads union by the same tie-exact fold the outline-vs-
        // swell union uses, so two swells crossing between two heads fillet
        // rather than crease.
        let mut lo = -shank;
        let mut hi = shank;
        for h in self.all_heads() {
            let a = self.head_at_for(h, theta_deg, inner_r, base_outer_r, band);
            lo = smin(lo, a.reach.0, 0.04);
            hi = smax(hi, a.reach.1, 0.04);
        }
        (lo.min(-shank), hi.max(shank))
    }

    /// Fraction of the band width the head leaves at a ring angle.
    pub fn signet_width_frac(
        &self,
        theta_deg: f64,
        inner_r: f64,
        base_outer_r: f64,
        band: &BandProfile,
    ) -> f64 {
        self.signet_band(theta_deg, inner_r, base_outer_r, band).0
    }

    /// Half-width of the shank strip, against the head's own.
    ///
    /// A constant. The reference signet's shank varies by 1% over the whole
    /// 215 degrees behind its head — what makes it read as tapering is the
    /// length of the swell in front, not any taper in the strip itself.
    pub fn signet_shank_frac(&self, _theta_deg: f64) -> f64 {
        let k = self.amount.clamp(0.0, 1.0);
        1.0 - (1.0 - SIGNET_MIN_SHANK_FRAC) * k
    }

    /// 0 beneath the nearest head, 1 opposite it.
    fn away_from_head(&self, theta_deg: f64) -> f64 {
        self.all_heads()
            .map(|h| (1.0 - (theta_deg - h.theta_deg).to_radians().cos()) * 0.5)
            .fold(1.0, f64::min)
    }

    /// Half-arc, degrees, over which [`SignetHead::fair_deg`] averages sections at a ring angle.
    pub fn fair_arc_deg(&self, theta_deg: f64, base_outer_r: f64) -> f64 {
        if self.kind != ShankKind::Signet {
            return 0.0;
        }
        self.all_heads()
            .filter(|h| h.fair_deg > 0.0)
            .map(|h| {
                let plane = base_outer_r + h.rise_mm.max(0.0);
                let edge = (h.length_mm.max(0.5) * 0.5 / plane).atan().to_degrees().min(HEAD_MAX_HALF_DEG);
                let d = crate::field::wrap_delta(theta_deg - h.theta_deg, 360.0).abs();
                let near = |at: f64, reach: f64| 1.0 - crate::field::smootherstep(0.0, reach, (d - at).abs());
                let fair = h.fair_deg.min(10.0);
                (fair * near(edge, 5.0 * fair)).max(2.0 * fair * h.mix().0 * near(LOFT_END_DEG, 8.0 * fair))
            })
            .fold(0.0, f64::max)
    }

    /// The primary head and every extra, in order.
    pub fn all_heads(&self) -> impl Iterator<Item = &SignetHead> {
        std::iter::once(&self.head).chain(self.extra_heads.iter())
    }

    /// Where a ring angle falls on the signet head: what the **body** spans
    /// there, what the **table** spans, and where the crest sits.
    ///
    /// The body is the union of two things that run out at different rates, and
    /// keeping them apart is what makes the head read as a head.
    ///
    /// - The **face** is the outline, read at the position this angle projects
    ///   to *on the table plane* rather than at the angle itself. It runs out
    ///   where the plane does, which for a 12 mm head on a size 7 is about 30
    ///   degrees off the top.
    /// - The **swell** is the head's own span at its centre, faded to the shank
    ///   over [`SignetHead::swell_deg`] — two and a half times as far.
    ///
    /// Take the union and the body follows the outline wherever the outline
    /// stands clear of the swell — a heart's lobes, a shield's shoulders — and
    /// follows the swell everywhere else, which is the whole tail. That is the
    /// thing a signet reads as from the side, and it is what the face alone
    /// could not do: the band's silhouette *was* the face outline, so the swell
    /// was over the moment the face was, 30 degrees where the reference takes
    /// 75.
    ///
    /// The table is the same outline drafted in by [`HEAD_FACE_DRAFT`], handed
    /// to the section as its crest span. Past the face it eases to the body's
    /// own drafted span, which is an ordinary dome.
    ///
    /// **The crest cannot leave the face flat.** With a plain ramp off the end
    /// of the table, measured on a cushion head, the crest went from climbing at
    /// 0.14 mm per degree to nothing in one step: a lip standing 2.9 mm proud,
    /// which is the thing a real signet does not have. So the fall is a Hermite
    /// landing flat on the shank, and it takes [`HEAD_SHOULDER_DEG`] rather than
    /// the whole swell — the width goes on widening under a crest that has
    /// already come down, which is exactly the broad thin shoulder of the
    /// reference.
    pub fn head_at(&self, theta_deg: f64, inner_r: f64, base_outer_r: f64, band: &BandProfile) -> HeadAt {
        self.head_at_for(&self.head, theta_deg, inner_r, base_outer_r, band)
    }

    /// [`head_at`](Self::head_at) for one specific head of a multi-head band.
    pub fn head_at_for(
        &self,
        head: &SignetHead,
        theta_deg: f64,
        inner_r: f64,
        base_outer_r: f64,
        band: &BandProfile,
    ) -> HeadAt {
        let half_w_mm = band.width_mm * 0.5;
        let k = self.amount.clamp(0.0, 1.0);
        let t0 = (base_outer_r - inner_r).max(0.05);
        // A lofted head's shank keeps its thickness all the way round.
        let (loft_k, dome_k) = head.mix();
        let thin = SIGNET_SHANK_THIN * k * (1.0 - loft_k);
        let r_shank = inner_r + t0 * (1.0 - thin * self.away_from_head(theta_deg));

        let plane_r = base_outer_r + head.rise_mm.max(0.0);
        let half_l = (head.length_mm.max(0.5) * 0.5)
            .min(plane_r * HEAD_MAX_HALF_DEG.to_radians().tan());
        let signed =
            crate::field::wrap_delta(theta_deg - head.theta_deg, 360.0).to_radians();
        let d = signed.abs();
        let end = if signed < 0.0 { -1.0 } else { 1.0 };
        let face_edge = (half_l / plane_r).atan();

        // --- Body: the outline faired out, at the station this angle lands on.
        //
        // The band follows the **body**, not the face. They are different shapes
        // and have to be: extruding a face down to the finger gives a prism, and
        // a heart's dimple then runs the whole depth of the ring while its lobes
        // leave a crease down each flank. `body_extent` is the face's own reach
        // dilated and blurred, so it holds the head's proportions and none of
        // its detail — and contains the face, so the flank stays drafted.
        let x = (plane_r * d.min(face_edge).tan() / half_l).clamp(0.0, 1.0);
        let k_fair = head.body_fair.clamp(0.0, 1.0);
        let face_at = |s: f64| self.outline_extent(head.outline, s);
        // A cut dome's plan owes the outline nothing: the body widens toward
        // the outline's full bounding box and the swell alone shapes it.
        let body_at = |s: f64| {
            let b = blend_span(face_at(s), self.outline_body_extent(head.outline, s), k_fair);
            blend_span(b, (-1.0, 1.0), dome_k)
        };
        let body = body_at(end * x);

        // --- Swell: the head's span at its centre, faded to the shank. ---
        let shank = self.signet_shank_frac(theta_deg);
        let arc = head.swell_arc_deg(face_edge.to_degrees());
        let g = 1.0 - crate::field::smoothstep(0.0, 1.0, d.to_degrees() / arc);
        let swell = blend_span(body_at(0.0), (-shank, shank), 1.0 - g);

        // The outline hands the band over to the swell across its end, rather
        // than stopping where the face does.
        //
        // A straight-ended outline reaches full width right up to its last
        // station and nothing past it — a shield's flat top runs the whole
        // length of the head — so an outline that simply stops steps the band
        // from full width onto the swell in one sample. Measured on a shield:
        // 1.76 of full width per degree, which is a wall. Faired onto the swell
        // it is 0.002, and what it costs is a chamfer on the head's last sixth
        // in plan, which is the edge break a corner wanted anyway.
        // It closes *at* the face's end and not across it, so that whatever the
        // outline does at its last station is multiplied by nothing. The
        // silhouette's slope is discontinuous there for any shape with a
        // straight end — the station stops advancing while the outline is still
        // plunging — and a fade still half open at that point carries the kink
        // straight through: a rectangle steps 0.19 of full width per degree
        // against 0.01 when the fade has already closed.
        let e = HEAD_EDGE_BREAK.clamp(1e-3, 0.9);
        let fade = 1.0 - crate::field::smootherstep(face_edge * (1.0 - e), face_edge, d);
        let faired = blend_span(swell, body, fade);

        // Filleted where the outline crosses the swell — a heart's lobes, a
        // shield's shoulders — because a bare crossing is a corner in the
        // silhouette.
        //
        // The radius closes to nothing wherever the two are equal by
        // construction: at the head, and everywhere past the outline's end. A
        // smooth maximum rounds a tie *upward*, so leaving it open there would
        // push the head past full width and fatten the whole shank.
        let r = HEAD_SHANK_FILLET
            * (1.0 - shank)
            * fade
            * crate::field::smoothstep(0.0, HEAD_FILLET_ON, d.to_degrees() / arc);
        let reach = (smin(faired.0, swell.0, r), smax(faired.1, swell.1, r));
        // A cut dome needs one continuous shoulder sweep. Carrying the face's
        // full bounding box down the body makes a shelf before the taper.
        let reach = blend_span(reach, swell, dome_k);

        // --- Table: the sharp outline, read a little inside the face's end. ---
        // At the end itself the outline is a *point*, so a table read there
        // would run to nothing and wedge the section to a fin. The hold is
        // approached smoothly: a hard `min` freezes the read in one step, and
        // that slope step swept a crease down the flank at the take-off
        // locus. One-sided, so the approach stays monotone and the hold is
        // exact past `take`.
        let take = (face_edge.tan() * (1.0 - HEAD_TAKEOFF)).atan();
        let tw = take * 0.15;
        let d_take = d + (take - d) * crate::field::smootherstep(take - tw, take, d);
        let xf = (plane_r * d_take.tan() / half_l).clamp(0.0, 1.0);
        let face = face_at(end * xf);

        // --- Crest: on the table plane over the face, then the shoulder. ---
        // A parabolic cap rides on the plane solve: full at the face's centre,
        // gone at its edge, so the edge break and shoulder are untouched.
        let xr = (plane_r * d.min(face_edge).tan() / half_l).clamp(0.0, 1.0);
        // Keep the cap's parabola, then land tangent to zero over its last
        // tenth. A clamped parabola changes slope abruptly at the shoulder.
        let cap_drop = if xr <= 0.9 { 1.0 - xr * xr } else {
            let t = (xr - 0.9) / 0.1;
            (2.0*t.powi(3)-3.0*t*t+1.0)*0.19 + (t.powi(3)-2.0*t*t+t)*(-0.18)
        };
        let cap = head.table_dome_mm.clamp(0.0, 3.0) * cap_drop;
        let span = head.shoulder_deg.clamp(1.0, 150.0).to_radians();
        let s_raw = (d - face_edge) / span;
        let s = s_raw.clamp(0.0, 1.0);
        let h00 = (1.0 - s).powf(HEAD_SHOULDER_POW);
        // The crest's *span* follows its height curve: the reference's head
        // falls off its plate corner as one funnel, and a span held wider
        // than the falling crest reads as a shelf beside the plate. The
        // crease this hold once patched is gone at the source — the wall is
        // one C² curve and the closure hands over in station space.
        let h_span = h00;

        // The table cannot reach past the body it is cut into. `body_extent`
        // already contains the face, but the fillet against the swell rounds a
        // crossing *down* by up to its own radius, so the last word belongs
        // here — a crest outside the bore is an undercut by construction.
        let crest = blend_span(draft_span(reach), draft_span(face), h_span);
        let crest = (crest.0.max(reach.0), crest.1.min(reach.1));

        // The crest line's corner at the plate's theta-end carries the rim
        // rounding as well. The prism keeps its reference construction; a
        // cut dome uses a monotone blend to avoid a second shoulder ridge.
        let rim = head.rim_round_mm.clamp(0.0, 2.0);
        let plane_track = plane_r / d.min(HEAD_MAX_HALF_DEG.to_radians()).cos().max(1e-6);
        let climb = plane_track + cap;
        let dive_h = (1.0 - s_raw.max(-0.25)).max(0.0).powf(HEAD_SHOULDER_POW);
        let dive = r_shank + (plane_r / face_edge.cos().max(1e-6) - r_shank) * dive_h;
        // Blend the two tracks with nonnegative weights. The tie-exact
        // minimum can turn back near the crossing and makes a secondary
        // shoulder ridge under reflective lighting.
        let prism_r = smin(climb, dive, rim);
        let outer_r = prism_r + (monotone_cap(climb, dive, rim * 4.0) - prism_r) * dome_k;

        // The cut-dome facet closes with the same fade that hands the plan to
        // the swell, so the dome's kiss with the plane ends exactly at the
        // face's end and never steps. Inscribed inside the dome's span so the
        // cut always exits through dome, never through the band's corner.
        let facet_half = 0.5 * (face.1 - face.0).max(0.0) * fade * HEAD_DOME_INSET;

        // --- The lofted head, blended in by `loft`. ---
        // Read from the loft, the crest may reach past the bore span: the
        // flank curls under the table toward the finger. That is not a
        // ceiling — every section stays a single-valued width over its
        // radius, so each wall faces its own mould half — and the field
        // verdict is what says so. The union with the shank and every
        // other head goes on as before, on the blended spans.
        // The loft's tail converges on the shank only at the equator itself,
        // so the last few degrees hand over by a fade rather than a cut.
        let loft_w = loft_k * (1.0 - crate::field::smootherstep(89.2, 89.5, d.to_degrees()));
        let (reach, crest, outer_r, wall, ridge_crown, ridge_table) = if loft_w > 1e-6 {
            let side_r = inner_r + t0 * (1.0 - thin * 0.5);
            let tent = self.tent_for(head, inner_r, base_outer_r, band, side_r, shank);
            match tent.at(signed, inner_r) {
                Some(t) => {
                    let hw = half_w_mm.max(1e-6);
                    let frac = |(a, b): (f64, f64)| (a / hw, b / hw);
                    let mut w = t.wall;
                    for v in w.lo.iter_mut().chain(w.hi.iter_mut()) {
                        *v /= hw;
                    }
                    (
                        blend_span(reach, frac(t.reach), loft_w),
                        blend_span(crest, frac(t.face), loft_w),
                        outer_r + (t.crest_r - outer_r) * loft_w,
                        Some(w),
                        t.crown * loft_w,
                        t.ridge,
                    )
                }
                None => (reach, crest, outer_r, None, 0.0, None),
            }
        } else {
            (reach, crest, outer_r, None, 0.0, None)
        };

        HeadAt {
            x: end * x,
            reach,
            face: crest,
            on_head: h00,
            facet_half,
            // The cab cap rides the cut: a buff-top's "facet" is the domed
            // table itself, and a cap left at the bare plane slices the cab
            // off and leaves a step where the two disagree.
            cap_r: plane_track + cap,
            outer_r,
            wall,
            wall_mix: loft_w,
            ridge_crown,
            ridge_table,
        }
    }

    /// The lofted head's control rows for one head, built once per shape
    /// and kept while nothing about it changes.
    fn tent_for(
        &self,
        head: &SignetHead,
        inner_r: f64,
        base_outer_r: f64,
        band: &BandProfile,
        side_r: f64,
        shank: f64,
    ) -> std::sync::Arc<Tent> {
        use std::hash::{Hash, Hasher};
        let plane = base_outer_r + head.rise_mm.max(0.0);
        let half_l = (head.length_mm.max(0.5) * 0.5)
            .min(plane * HEAD_MAX_HALF_DEG.to_radians().tan());
        let half_w = (band.width_mm * 0.5).max(0.2);
        let frontal = head.loft_frontal_mm.clamp(0.0, 20.0);
        let lateral = head.loft_lateral_mm.clamp(0.0, 20.0);
        let cap_mm = head.table_dome_mm.clamp(0.0, 3.0);
        let crest_round = head.crest_round_mm.clamp(0.0, 3.0);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        cap_mm.to_bits().hash(&mut h);
        // Anything the tent is built from has to be in its key, or the cache
        // hands back a tent built for a different head.
        crest_round.to_bits().hash(&mut h);
        for v in [
            half_l,
            half_w,
            plane,
            frontal,
            lateral,
            side_r,
            shank,
            inner_r,
            band.thickness_mm,
            band.crown_mm,
            band.shape_a,
            band.shape_b,
            band.edge_round_mm,
            band.comfort_fit_mm,
            band.side_draft_deg,
            band.crest_bias,
        ] {
            v.to_bits().hash(&mut h);
        }
        std::mem::discriminant(&band.style).hash(&mut h);
        band.flange.enabled.hash(&mut h);
        std::mem::discriminant(&head.outline).hash(&mut h);
        if let SignetOutline::Custom(i) = head.outline {
            i.hash(&mut h);
        }
        if let Some(c) = self.custom_outline(head.outline) {
            c.name.hash(&mut h);
            c.fair_r.to_bits().hash(&mut h);
            for r in &c.r {
                r.to_bits().hash(&mut h);
            }
        }
        tent_cached(h.finish(), || {
            // The equator silhouette is the band's own section at the shank's
            // width and the side's radius, seen along the head axis: its
            // outer radius at each finger position, mirrored. The loft's
            // last rows are therefore exactly what the shank sweeps, and the
            // two meet at the equator by construction.
            let hull = {
                let m = ShankMod {
                    width_scale: shank.max(SIGNET_MIN_SHANK_FRAC),
                    outer_r: Some(side_r),
                    ..ShankMod::identity()
                };
                let l = band.sample_mod(inner_r, 96, &m);
                // The outer surface, low edge over the crest to the high
                // edge, is the silhouette's right half as it stands.
                let right: Vec<[f64; 2]> = l.pts[l.surface_start.min(l.pts.len())..]
                    .iter()
                    .map(|p| [p.r, p.z])
                    .collect();
                let mut poly = right.clone();
                poly.extend(right.iter().rev().map(|p| [-p[0], p[1]]));
                poly
            };
            Tent::build(
                &|s| self.outline_extent(head.outline, s),
                half_l,
                half_w,
                plane,
                frontal,
                lateral,
                &hull,
                cap_mm,
                crest_round,
            )
        })
    }
}

/// The span a head's table reaches, given what its body reaches at the bore:
/// the same shape, drawn in by [`HEAD_FACE_DRAFT`] about its own centre.
///
/// Proportional, so it cannot wedge. Insetting by a distance rather than a
/// share drafts a narrow station to nothing and leaves a fin standing off the
/// end of the head, which is what a heart does first.
fn draft_span(body: (f64, f64)) -> (f64, f64) {
    let mid = 0.5 * (body.0 + body.1);
    let k = 1.0 - HEAD_FACE_DRAFT;
    (mid + (body.0 - mid) * k, mid + (body.1 - mid) * k)
}

/// Blend one span toward another. Spans, not widths: an upright face is
/// off-centre, and averaging its width would put its crest in the wrong place.
fn blend_span(from: (f64, f64), to: (f64, f64), t: f64) -> (f64, f64) {
    (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)
}

/// Which head owns this angle: the strongest presence, then the furthest crest.
/// The section and its *construction* both come from that head: a toi et moi
/// can carry a lofted oval beside a cut-dome clover, and reading
/// `self.head.mix()` built the second head's whole arc with the first head's
/// construction — a dome where a loft was asked for, or the reverse.
fn dominant_index(reads: &[HeadAt]) -> usize {
    reads
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            (a.on_head, a.outer_r)
                .partial_cmp(&(b.on_head, b.outer_r))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
        .expect("at least the primary head")
}

/// How far each bypass arm slides off the mid-plane at the crossing, as a
/// fraction of the half-width. Under Wave's measured 0.6 cap.
pub const BYPASS_OFFSET: f64 = 0.45;
/// Where an arm's tip ends, degrees past the top.
pub const BYPASS_TIP_DEG: f64 = 35.0;
/// The arc over which an arm rounds off to its tip, degrees.
pub const BYPASS_TIP_LEN_DEG: f64 = 30.0;
/// The arc before the top over which an arm slides out from the mid-plane:
/// from this far out to `BYPASS_SLIDE_END_DEG` before the top.
pub const BYPASS_SLIDE_ARC_DEG: f64 = 100.0;
pub const BYPASS_SLIDE_END_DEG: f64 = 30.0;
/// Channel depth in each side face at the crossing, mm — Split's read of
/// the seam.
pub const BYPASS_GROOVE_MM: f64 = 1.0;

/// One bypass arm read at `off` degrees from the top, as `(centre, half
/// width)` in half-width units, or `None` past its tip. The arm runs in
/// from the negative side, slides out to `+BYPASS_OFFSET` and ends in a
/// rounded tip past the top; the other arm is this one mirrored.
fn bypass_arm(off: f64, k: f64) -> Option<(f64, f64)> {
    if off >= BYPASS_TIP_DEG {
        return None;
    }
    let centre = BYPASS_OFFSET * k
        * crate::field::smootherstep(-BYPASS_SLIDE_ARC_DEG, -BYPASS_SLIDE_END_DEG, off);
    let into_tip = ((off - (BYPASS_TIP_DEG - BYPASS_TIP_LEN_DEG)) / BYPASS_TIP_LEN_DEG).clamp(0.0, 1.0);
    let half = (1.0 - into_tip * into_tip).max(0.0).sqrt();
    Some((centre, half))
}

/// The bypass section's span at `off` degrees from the top, `(lo, hi)` in
/// half-width units: the union of the arms present there.
pub fn bypass_span(off: f64, k: f64) -> (f64, f64) {
    let a = bypass_arm(off, k);
    let b = bypass_arm(-off, k).map(|(c, h)| (-c, h));
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    for (c, h) in [a, b].into_iter().flatten() {
        lo = lo.min(c - h);
        hi = hi.max(c + h);
    }
    if lo > hi {
        (-1.0, 1.0)
    } else {
        (lo, hi)
    }
}

/// [`bypass_span`] faired along the ring: its span averaged over
/// `off ± fair_deg` with weights `(1 - t²)²`, so an arm's rounded tip ramps
/// into the other arm instead of leaving a re-entrant corner in the plan.
/// `fair_deg <= 0` is the hard union, bit for bit.
pub fn bypass_span_faired(off: f64, k: f64, fair_deg: f64) -> (f64, f64) {
    if fair_deg <= 0.0 {
        return bypass_span(off, k);
    }
    const N: i32 = 12;
    let (mut lo, mut hi, mut sum) = (0.0, 0.0, 0.0);
    for i in -N..=N {
        let t = i as f64 / N as f64;
        let w = (1.0 - t * t).powi(2);
        let (l, h) = bypass_span(off + t * fair_deg, k);
        lo += w * l;
        hi += w * h;
        sum += w;
    }
    (lo / sum, hi / sum)
}

/// Per-angle modulation of the cross-section.
#[derive(Clone, Copy, Debug)]
pub struct ShankMod {
    pub width_scale: f64,
    pub thickness_scale: f64,
    /// Scale on the crown, so a section can round off independently of the
    /// style. The crown is clamped to the section, so a large value simply
    /// means "fully domed here".
    pub crown_scale: f64,
    /// Crest radius for this section, mm, replacing `thickness_scale` outright.
    /// The signet head needs it: its table is a plane, so the section's depth
    /// is set by where that plane sits, not by a fraction of the band's own.
    pub outer_r: Option<f64>,
    /// Where this section sits along the finger axis, as a fraction of the
    /// unmodulated half-width. A swept band is centred on its own mid-plane;
    /// an upright signet face is not, because it reaches further to its flat
    /// top than to its point.
    pub z_center_frac: f64,
    /// The span the section reaches at its **crest**, as `(low, high)`
    /// fractions of the unmodulated half-width — before the profile's own side
    /// draft, which is applied on top.
    ///
    /// `None` hands it the bore's span, which is the ordinary band: one shape,
    /// drafted by one angle. A signet hands it the face, so the flat facet and
    /// the body it is cut into can be different shapes, and the draft between
    /// them varies per angle. It is a span and not a width because an upright
    /// face is off-centre by a different amount at its crest than at its bore.
    pub crest_span: Option<(f64, f64)>,
    /// Hard radial cap, used by the Euro flat chord.
    pub outer_max_r: Option<f64>,
    /// How far toward [`BandProfile::morph`]'s target this section sits, 0..1.
    /// Filled by [`crate::RingDesign::modulation_at`], not by the shank kind,
    /// so morphing composes with every kind.
    pub drop_blend: f64,
    /// Skews the crown's two flanks against each other, -1..1: positive
    /// steepens the low-`z` flank and eases the high one. Applied as a power
    /// on the normalized distance, so each flank stays a monotone drop and
    /// the castability guarantee survives.
    pub flank_bias: f64,
    /// How much of a head this section is, 0..1. It reshapes the section's
    /// walls from the band's straight drafted chord into the head's convex
    /// wall, and swaps the edge fillet for [`SignetHead::rim_round_mm`]. C²
    /// along the sweep — a weight with a slope step sweeps a crease line down
    /// the whole wall.
    pub head: f64,
    /// Rounding between table and wall when `head` is 1, mm.
    pub head_rim_mm: f64,
    /// Channel depth carved into each side face, mm — the split-shank read.
    /// The groove's floor faces along the pull and its walls stand radial,
    /// so it is castable wherever a side face is.
    pub side_groove_mm: f64,
    /// Extra bore radius here, mm — the hollow under a head, a scoop from
    /// the finger hole up into the head's belly. The bore is a vertical
    /// wall whichever radius it takes, so the scoop costs nothing at the
    /// pull; the wall it leaves is what the field verdict measures.
    pub bore_lift_mm: f64,
    /// Cut-dome facet half-width in unmodulated half-width units; 0 is none.
    /// With `outer_max_r` set, the section raises its dome so the cap slices
    /// it open to exactly this half-width.
    pub facet_half: f64,
    /// Rounding of the facet's cut edge, mm — the arris where the cap meets
    /// the dome. 0 leaves the cut sharp.
    pub facet_rim_mm: f64,
    /// Floor on the section's crown depth, mm. The cut-dome head sets it to a
    /// share of its own thickness: a band's shallow crown leaves the facet
    /// cap slicing microns and the cut edge turns to mush.
    pub crown_min_mm: Option<f64>,
    /// Blend of the crown's drop law toward a circular quadrant, 0..1 — the
    /// cut-dome head wants a round dome, not the band's plateaued drop.
    pub dome_drop: f64,
    /// How softly the crest span's parting-plane floor engages here, 0..1.
    /// Near a face's along-ring ends the outline's edge plunges through the
    /// floor at millimetres per degree and the crossfade needs a wide radius
    /// to span whole degrees; over the plate's middle the same radius drags
    /// boundaries that sit legitimately close to the floor — it pulled a
    /// heart's cleft half shut — so the width follows the station.
    pub straddle_soft: f64,
    /// A lofted head's own wall profile. `None` is the band's own wall.
    pub wall: Option<WallShape>,
    /// How far the walls follow that profile, 0..1.
    pub wall_mix: f64,
    /// Blend of the crown's drop law toward the ridge's own, 0..1: a lofted
    /// head's ridge read off the loft (`ridge_table`), or a parabola when no
    /// table came with it, so the crown meets the wall where the loft does.
    pub ridge_drop: f64,
    /// The ridge's own drop law, depth shares at evenly spaced shares of
    /// the chord's half-width, from the loft.
    pub ridge_table: Option<[f64; RIDGE_TABLE]>,
}

impl ShankMod {
    pub fn identity() -> Self {
        Self {
            width_scale: 1.0,
            thickness_scale: 1.0,
            crown_scale: 1.0,
            outer_r: None,
            z_center_frac: 0.0,
            crest_span: None,
            outer_max_r: None,
            drop_blend: 0.0,
            flank_bias: 0.0,
            head: 0.0,
            head_rim_mm: 0.0,
            side_groove_mm: 0.0,
            bore_lift_mm: 0.0,
            facet_half: 0.0,
            facet_rim_mm: 0.0,
            crown_min_mm: None,
            dome_drop: 0.0,
            straddle_soft: 0.0,
            wall: None,
            wall_mix: 0.0,
            ridge_drop: 0.0,
            ridge_table: None,
        }
    }
}

impl ShankStyle {
    /// Modulation at a ring angle. `base_outer_r` is the unmodulated crest
    /// radius, used to position the Euro chord and the signet's table plane.
    pub fn modulation(
        &self,
        theta_deg: f64,
        inner_r: f64,
        base_outer_r: f64,
        band: &BandProfile,
    ) -> ShankMod {
        let k = self.amount.clamp(0.0, 1.0);
        // 0 at the top of the ring, 1 at the bottom of the shank.
        let d = ((theta_deg - TOP_DEG).to_radians().cos() * -0.5 + 0.5).clamp(0.0, 1.0);
        match self.kind {
            ShankKind::Uniform => ShankMod::identity(),
            ShankKind::Keyframes => {
                let mut keys: Vec<ShankKey> = self
                    .keys
                    .iter()
                    .take(16)
                    .map(|s| ShankKey { theta_deg: s.theta_deg.rem_euclid(360.0), ..*s })
                    .collect();
                if keys.is_empty() {
                    return ShankMod::identity();
                }
                keys.sort_by(|a, b| a.theta_deg.total_cmp(&b.theta_deg));
                let read = |kk: &ShankKey| [kk.width_scale, kk.thickness_scale, kk.crown_scale];
                let vals = if keys.len() == 1 {
                    read(&keys[0])
                } else {
                    // Periodic Catmull-Rom over the segment containing
                    // theta, with both neighbours wrapped round the joint —
                    // and parameterized by the **knot angles**, not by knot
                    // index.
                    //
                    // Uniform-parameter Catmull-Rom estimates its tangents as
                    // `(v2 - v0) / 2` whatever the spacing, so unevenly
                    // spaced stations overshoot: authored at 20/90/160/270
                    // with a largest width of 1.00, it reached **1.26** at
                    // 75 degrees and hit the 0.30 clamp floor at 255. The
                    // clamp then turns the overshoot into a *step*, and a
                    // step in width between neighbouring slices sweeps a
                    // radial wall down the band — plainly visible as a sheet
                    // across the ring. Scaling each tangent by its own
                    // interval is the standard fix and reduces to the uniform
                    // form exactly when the stations are evenly spaced.
                    let n = keys.len();
                    let t360 = theta_deg.rem_euclid(360.0);
                    let i1 = match keys.iter().rposition(|kk| kk.theta_deg <= t360) {
                        Some(i) => i,
                        None => n - 1,
                    };
                    let i0 = (i1 + n - 1) % n;
                    let i2 = (i1 + 1) % n;
                    let i3 = (i1 + 2) % n;
                    let a1 = keys[i1].theta_deg;
                    let mut a2 = keys[i2].theta_deg;
                    if a2 <= a1 {
                        a2 += 360.0;
                    }
                    let mut a0 = keys[i0].theta_deg;
                    if a0 >= a1 {
                        a0 -= 360.0;
                    }
                    let mut a3 = keys[i3].theta_deg;
                    while a3 <= a2 {
                        a3 += 360.0;
                    }
                    let mut t = t360;
                    if t < a1 {
                        t += 360.0;
                    }
                    let d = (a2 - a1).max(1e-9);
                    let f = ((t - a1) / d).clamp(0.0, 1.0);
                    let (p0, p1, p2, p3) =
                        (read(&keys[i0]), read(&keys[i1]), read(&keys[i2]), read(&keys[i3]));
                    let mut out = [0.0; 3];
                    for c in 0..3 {
                        let (v0, v1, v2, v3) = (p0[c], p1[c], p2[c], p3[c]);
                        // Tangents in value-per-degree, scaled to this
                        // segment's own span.
                        let m1 = (v2 - v0) / (a2 - a0).max(1e-9) * d;
                        let m2 = (v3 - v1) / (a3 - a1).max(1e-9) * d;
                        let (f2, f3) = (f * f, f * f * f);
                        out[c] = v1 * (2.0 * f3 - 3.0 * f2 + 1.0)
                            + m1 * (f3 - 2.0 * f2 + f)
                            + v2 * (-2.0 * f3 + 3.0 * f2)
                            + m2 * (f3 - f2);
                    }
                    out
                };
                // `amount` is the master strength, and Catmull-Rom can
                // overshoot, so the result is pulled toward 1 then clamped
                // to sane section scales.
                let mix = |v: f64, lo: f64, hi: f64| (1.0 + (v - 1.0) * k).clamp(lo, hi);
                ShankMod {
                    width_scale: mix(vals[0], 0.3, 3.0),
                    thickness_scale: mix(vals[1], 0.3, 3.0),
                    crown_scale: mix(vals[2], 0.0, 2.5),
                    ..ShankMod::identity()
                }
            }
            ShankKind::Pinched => {
                // Waist concentrated just off the top, on both shoulders.
                let p = (((theta_deg - TOP_DEG).to_radians().cos() * 0.5 + 0.5) as f64).powi(3);
                ShankMod {
                    width_scale: 1.0 - 0.35 * k * p,
                    thickness_scale: 1.0 + 0.15 * k * p,
                    ..ShankMod::identity()
                }
            }
            ShankKind::Bombe => {
                let s = (1.0 - d).powf(1.5);
                ShankMod {
                    width_scale: (1.0 + 0.50 * k * s) * (1.0 - 0.25 * k * d),
                    thickness_scale: (1.0 + 0.35 * k * s) * (1.0 - 0.20 * k * d),
                    crown_scale: 1.0 + 0.6 * k * s,
                    ..ShankMod::identity()
                }
            }
            ShankKind::Saddle => {
                let p = (1.0 - d).powf(2.0);
                ShankMod {
                    width_scale: 1.0 + 0.45 * k * p,
                    thickness_scale: 1.0 - 0.35 * k * p,
                    ..ShankMod::identity()
                }
            }
            ShankKind::Wave => {
                // The section slides along the finger; the crest span is
                // widened to the parting plane by construction, so the crest
                // circle stays level while the edges wave. The swing is capped
                // at 0.6 of the half-width: measured undercut converges to
                // 0.008% there and to 0.05% at -7 degrees by 0.85, where the
                // edge fillet starts leaning over the mould half beneath it.
                let waves = self.waves.clamp(1, 8) as f64;
                let phase = (theta_deg - TOP_DEG).to_radians() * waves;
                ShankMod {
                    z_center_frac: 0.6 * k * phase.sin(),
                    ..ShankMod::identity()
                }
            }
            ShankKind::Twist => {
                // The wave's slide plus a phase-locked flank skew: the steep
                // flank alternates sides as the edge crosses its mid-line, so
                // the light-line spirals. Both flanks stay monotone drops.
                // Capped where the measured undercut converges to phantom
                // scale: 0.011% at half these strengths, 0.089% at -5.6
                // degrees when the slide reaches 0.45 and the bias 0.8.
                let waves = self.waves.clamp(1, 8) as f64;
                let phase = (theta_deg - TOP_DEG).to_radians() * waves;
                ShankMod {
                    z_center_frac: 0.28 * k * phase.sin(),
                    flank_bias: 0.45 * k * phase.cos(),
                    ..ShankMod::identity()
                }
            }
            ShankKind::FlatTop => {
                let c = (theta_deg - TOP_DEG).to_radians().cos();
                let flat_depth = 0.35 * k * base_outer_r.min(12.0) * 0.25;
                let cap = if c > 0.05 {
                    Some((base_outer_r - flat_depth) / c)
                } else {
                    None
                };
                ShankMod { outer_max_r: cap, ..ShankMod::identity() }
            }
            ShankKind::Tapered => ShankMod {
                width_scale: 1.0 - 0.45 * k * d,
                thickness_scale: 1.0 - 0.30 * k * d,
                ..ShankMod::identity()
            },
            ShankKind::ReverseTaper => ShankMod {
                width_scale: 1.0 - 0.45 * k * (1.0 - d),
                thickness_scale: 1.0 - 0.30 * k * (1.0 - d),
                ..ShankMod::identity()
            },
            ShankKind::Cathedral => {
                // Swell concentrated on the shoulders either side of the top.
                let s = (1.0 - d).powf(2.2);
                ShankMod {
                    width_scale: 1.0 + 0.55 * k * s,
                    thickness_scale: 1.0 + 0.25 * k * s,
                    ..ShankMod::identity()
                }
            }
            ShankKind::EuroFlat => {
                let bottom = TOP_DEG + 180.0;
                let c = (theta_deg - bottom).to_radians().cos();
                let flat_depth = 0.35 * k * base_outer_r.min(12.0) * 0.25;
                // Chord perpendicular to the bottom direction.
                let cap = if c > 0.05 {
                    Some((base_outer_r - flat_depth) / c)
                } else {
                    None
                };
                ShankMod { outer_max_r: cap, ..ShankMod::identity() }
            }
            ShankKind::Split => {
                // The castable read of a split: the rails diverge because the
                // band widens over the top, and the gap between them is a
                // channel in each side face — walls parallel to the pull —
                // rather than a second crest, which would be a valley no
                // single parting plane clears.
                let arc = 110.0;
                let off = crate::field::wrap_delta(theta_deg - TOP_DEG, 360.0).abs();
                let g = 1.0 - crate::field::smootherstep(0.0, arc * 0.5, off);
                ShankMod {
                    width_scale: 1.0 + 0.55 * k * g,
                    side_groove_mm: 1.6 * k * g,
                    ..ShankMod::identity()
                }
            }
            ShankKind::Bypass => {
                // The castable read of a bypass: two arms, each the band's
                // own width, sliding to either side of the mid-plane as they
                // near the top and each ending in a rounded tip past it. The
                // section at any angle is the union of whatever arms are
                // present, so the tips show as steps in the plan outline; the
                // crest span is widened to the parting plane exactly as Wave's
                // is, so the crest circle stays level and every flank keeps
                // its draft. A channel in each side face marks the seam, as
                // Split's does: the seam itself, along the crest, would be the
                // valley no single parting plane clears.
                let off = crate::field::wrap_delta(theta_deg - TOP_DEG, 360.0);
                let (lo, hi) = bypass_span_faired(off, k, self.bypass_fair_deg);
                let both = 1.0 - crate::field::smootherstep(0.0, BYPASS_TIP_DEG, off.abs());
                ShankMod {
                    width_scale: (hi - lo) * 0.5,
                    z_center_frac: (hi + lo) * 0.5,
                    side_groove_mm: BYPASS_GROOVE_MM * k * both,
                    ..ShankMod::identity()
                }
            }
            ShankKind::Signet => {
                // Every head read here, then folded: the crest radius unions
                // by tie-exact smax; span, centre and softness blend by each
                // head's own presence, so far from all heads the shank wins
                // and at a head that head does.
                let reads: Vec<HeadAt> = self
                    .all_heads()
                    .map(|h| self.head_at_for(h, theta_deg, inner_r, base_outer_r, band))
                    .collect();
                let dominant = dominant_index(&reads);
                let a = reads[dominant];
                let span = self.signet_span(theta_deg, inner_r, base_outer_r, band);
                let (w, centre) = ((span.1 - span.0) * 0.5, (span.1 + span.0) * 0.5);
                // The construction comes from the head that owns this angle,
                // not from the primary. Presences cross far from both faces,
                // where every read has converged to the shank, so the switch
                // is as invisible as the section switch above it.
                let (loft_k, dome_k) = self
                    .all_heads()
                    .nth(dominant)
                    .unwrap_or(&self.head)
                    .mix();
                // The table is the face's own outline, not the body's: the two
                // are different extents, and that difference is the head's
                // drafted flank. The cut dome hands the crown the whole span
                // instead: its facet is exactly the level curve where the
                // plane meets the dome. Exactly — a cap masked to a smaller
                // region leaves a recessed flat beside proud dome, and that
                // pocket locks in the sand (measured -89 degrees at a heart's
                // cleft), which is why a cleft cannot be cut from above and a
                // heart keeps the prism construction.
                let crest = blend_span(a.face, span, dome_k);
                // The shank rounds off toward a wire as it narrows, so a flat
                // head sits on a round shank. The crown clamp caps it at a full
                // dome, so a large value only ever means "more domed here".
                //
                // A lofted head's shank keeps the band's own section instead,
                // unrounded — `crown_scale` comes out exactly 1.0, measured by
                // `probe_signet_shank_crown`. That is deliberate: the factory
                // shank is the top of a tall ellipse, 3.0 x 1.49 mm on a
                // 6 x 1.75 band, and the preset builder puts that shape in the
                // *profile*, so adding rounding here would round it twice.
                //
                // It does mean the shank is only as domed as the band it came
                // from, and `apply_signet` does not set one — so a signet built
                // on a squared band (which `templates::signet` does on purpose,
                // for the side faces) gets a squared shank. That is a choice,
                // not the flat-topped factory section an earlier version of
                // this comment claimed: CLAUDE.md measured that one and found
                // "not flat-topped; forcing it flat put the shank 0.35 mm off".
                let shank_crown = 1.0
                    + SIGNET_SHANK_ROUNDING * k * (1.0 - w) * (1.0 - loft_k);
                let table_crown = 1.0 - self.head.table_flat.clamp(0.0, 1.0);
                // The cut dome keeps the section fully crowned: flattening is
                // the cap's job there, and a flattened crown would leave the
                // cap nothing to slice.
                let table_crown = table_crown + (1.0 - table_crown) * dome_k;
                // The crest radius is the union of every head's — tie-exact,
                // so between two heads neither fattens the other.
                let mut outer_r = a.outer_r;
                let mut on_head = a.on_head;
                let mut cap_r = a.cap_r;
                let mut facet_half = a.facet_half;
                for r in &reads {
                    outer_r = smax(outer_r, r.outer_r, 0.3);
                    on_head = on_head.max(r.on_head);
                    cap_r = smax(cap_r, r.cap_r, 0.3);
                    facet_half = facet_half.max(r.facet_half);
                }
                ShankMod {
                    width_scale: w,
                    crest_span: Some(crest),
                    // Unused: `outer_r` sets the section's depth outright, so
                    // the crown stays a fraction of the profile's own.
                    thickness_scale: 1.0,
                    // A lofted section carries the loft's own ridge as its
                    // crown and nothing of the band's; the band's returns as
                    // the loft fades into the shank.
                    crown_scale: (shank_crown + (table_crown - shank_crown) * {
                        let t = ((1.0 - on_head) / 0.15).clamp(0.0, 1.0);
                        if on_head > 0.85 { 1.0 - 0.15*(2.0*t*t-t.powi(3)) } else { on_head }
                    })
                        * (1.0 - a.wall_mix),
                    outer_r: Some(outer_r),
                    z_center_frac: centre,
                    outer_max_r: (dome_k > 1e-6).then_some(cap_r),
                    drop_blend: 0.0,
                    flank_bias: 0.0,
                    // `on_head` kinks where the shoulder starts; smoothing it
                    // here keeps the wall-shape weight C² along the sweep.
                    // The cut dome's wall is the band's own chord, so the
                    // prism reshaping fades out with `dome`.
                    head: crate::field::smootherstep(0.0, 1.0, on_head) * (1.0 - dome_k),
                    // Past the table a lofted head's ridge is its own rounding;
                    // the rim fillet belongs to the table's edge and fades out
                    // as the ridge crown takes over.
                    head_rim_mm: self.head.rim_round_mm.clamp(0.0, 2.0)
                        * (1.0 - crate::field::smoothstep(0.0, 0.3, a.ridge_crown) * a.wall_mix),
                    side_groove_mm: 0.0,
                    facet_half: facet_half * dome_k,
                    // Use a monotone minimum here. The tie-exact crossfade
                    // used elsewhere overshoots and creates an undercut lip;
                    // replacing it with a hard min left a visible crease on
                    // every cut-dome head, even at export resolution.
                    facet_rim_mm: self.head.rim_round_mm.clamp(0.0, 2.0) * dome_k,
                    crown_min_mm: {
                        let dome = (dome_k > 1e-6).then(|| {
                            HEAD_DOME_CROWN * (outer_r - inner_r).max(0.3)
                                * dome_k
                                * crate::field::smootherstep(0.0, 1.0, on_head)
                        });
                        let ridge = (a.ridge_crown > 1e-6).then_some(a.ridge_crown);
                        match (dome, ridge) {
                            (Some(x), Some(y)) => Some(x.max(y)),
                            (x, y) => x.or(y),
                        }
                    },
                    dome_drop: dome_k * crate::field::smootherstep(0.0, 1.0, on_head),
                    ridge_drop: a.wall_mix * crate::field::smoothstep(0.0, 0.05, a.ridge_crown),
                    ridge_table: a.ridge_table,
                    straddle_soft: crate::field::smootherstep(0.55, 0.92, a.x.abs()),
                    // The hollow follows the dominant head's own presence.
                    bore_lift_mm: self.head.hollow_mm.clamp(0.0, 4.0)
                        * crate::field::smootherstep(0.0, 1.0, a.on_head),
                    wall: a.wall,
                    wall_mix: a.wall_mix,
                }
            }
        }
    }
}

// --- The lofted head -------------------------------------------------------
//
// CrossGems' Signet_Ring builds a head as one loose cubic B-spline loft
// through five closed plan curves at fixed heights over the ring's centre:
// the table outline at 0.98, the outline, the outline grown by the frontal
// and lateral distances three millimetres under the table, and the ring's
// equator silhouette at +3 and at 0. The curves are the surface's control
// rows, not sections it passes through, so the grown outline shows as a
// bulge of a few tenths rather than a shelf, and the whole shoulder from
// the table's rim to the shank is one sheet. Read per ring angle it gives
// the section's crest radius, crest span, bore span and the wall's own
// profile between them. Decoded from the cluster's wiring and re-executed
// (tools/harvest/signet_tent.py) against the ring meshes cached in the
// factory presets: crest 12.10/12.10 mm at the centre, 15.58/15.59 at the
// table's corner, widths within a tenth everywhere.

/// Samples round each loft row.
const LOFT_U: usize = 256;
/// Radii in a wall-shape table, evenly spaced from the bore to the crest.
pub const WALL_TABLE: usize = 40;
/// Depth of the grown body outline below the table plane, mm.
pub const LOFT_BODY_DROP_MM: f64 = 3.0;
/// Height of the upper silhouette row over the equator plane, mm.
pub const LOFT_EQUATOR_LIFT_MM: f64 = 3.0;
/// The flat table's share of the outline; the rim rolls over the rest.
pub const LOFT_RIM_INSET: f64 = 0.98;
/// Default growth of the body outline under the table, mm in each axis.
pub const LOFT_GROW_MM: f64 = 2.0;
/// Share of the bore-to-ridge run below a ridge at which its chord is read.
const LOFT_RIDGE_STEP: f64 = 0.12;
/// The smooth table's second row: the outline scaled about its centroid, at
/// the apex's height — what makes a lobed plan read as a lobed dome.
const LOFT_CAP_INSET: f64 = 0.6;
/// Most control rows a loft carries: five for the flat table, six under a cap.
const LOFT_MAX_ROWS: usize = 8;
/// Samples in a ridge's own drop law, from the apex out to the chord's end.
pub const RIDGE_TABLE: usize = 9;

/// A head wall's across-band profile at one ring angle: finger offsets from
/// the bore edge at [`WALL_TABLE`] radii between the bore and the corner the
/// crown stands on, in half-width fractions. The radii sit at equal arc
/// length along the wall rather than at equal spacing — the rim's ledge
/// under a table is a tenth of a millimetre deep and millimetres wide, and
/// evenly spaced radii chord straight across it — and are kept as fractions
/// of the bore-to-corner run in `r`. `lo` runs toward negative `z` and `hi`
/// toward positive, like the spans.
#[derive(Clone, Copy, Debug)]
pub struct WallShape {
    pub r: [f64; WALL_TABLE],
    pub lo: [f64; WALL_TABLE],
    pub hi: [f64; WALL_TABLE],
}

/// One angle's read of a lofted head, all in mm.
struct TentAt {
    crest_r: f64,
    face: (f64, f64),
    reach: (f64, f64),
    wall: WallShape,
    /// How far the ridge stands above the chord `face` spans, mm: the
    /// rounded top of a section past the table. Zero on the table.
    crown: f64,
    /// The ridge's own drop law over the chord: the loft's depth below the
    /// apex at evenly spaced shares of the chord's half-width, as shares of
    /// `crown`. A cap's rounded plateau and a shoulder's ridge differ here,
    /// and a parabola is right for neither.
    ridge: Option<[f64; RIDGE_TABLE]>,
}

/// The five control rows of a lofted head in the head's plan frame: `x`
/// along the ring from the head's centre, `y` across the band, both mm,
/// each row at its own height over the ring's centre along the head axis.
struct Tent {
    rows: Vec<Vec<[f64; 2]>>,
    z: Vec<f64>,
    knots: Vec<f64>,
    /// Height of the table plane — the outline row — over the ring's centre.
    plane: f64,
    /// The table is a smooth cap: the loft starts at an apex over the plane
    /// and there is no flat face at all.
    cap: bool,
    /// [`SignetHead::crest_round_mm`], the fillet on the crest's corner at
    /// the table's theta-end.
    crest_round: f64,
}

/// Cubic B-spline basis over a clamped `knots` vector at `v`, one weight per
/// control row (`knots.len() - 4` of them, at most [`LOFT_MAX_ROWS`]).
fn loft_basis(v: f64, knots: &[f64]) -> [f64; LOFT_MAX_ROWS] {
    let n = knots.len() - 4;
    let mut out = [0.0; LOFT_MAX_ROWS];
    let v = v.clamp(0.0, 1.0);
    if v >= 1.0 {
        out[n - 1] = 1.0;
        return out;
    }
    let m = knots.len() - 1;
    let mut b = [0.0; LOFT_MAX_ROWS + 3];
    for i in 0..m {
        b[i] = if knots[i] <= v && v < knots[i + 1] { 1.0 } else { 0.0 };
    }
    for p in 1..=3 {
        let mut next = [0.0; LOFT_MAX_ROWS + 3];
        for i in 0..(m - p) {
            let a = if knots[i + p] > knots[i] {
                (v - knots[i]) / (knots[i + p] - knots[i]) * b[i]
            } else {
                0.0
            };
            let c = if knots[i + p + 1] > knots[i + 1] {
                (knots[i + p + 1] - v) / (knots[i + p + 1] - knots[i + 1]) * b[i + 1]
            } else {
                0.0
            };
            next[i] = a + c;
        }
        b = next;
    }
    out[..n].copy_from_slice(&b[..n]);
    out
}

/// A closed polygon resampled to [`LOFT_U`] points by arc length, counter-
/// clockwise from where it crosses the negative `y` axis — the seam every
/// row is given, which is what makes the rows correspond.
fn resample_row(poly: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let n = poly.len();
    if n < 3 {
        return vec![[0.0, 0.0]; LOFT_U];
    }
    let mut p: Vec<[f64; 2]> = poly.to_vec();
    let area: f64 = (0..n)
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum();
    if area < 0.0 {
        p.reverse();
    }
    let mut best: Option<(f64, usize, f64)> = None;
    for i in 0..n {
        let (a, b) = (p[i], p[(i + 1) % n]);
        if (a[0] <= 0.0 && b[0] > 0.0) || (b[0] <= 0.0 && a[0] > 0.0) {
            let t = if (b[0] - a[0]).abs() > 1e-12 { -a[0] / (b[0] - a[0]) } else { 0.0 };
            let y = a[1] + (b[1] - a[1]) * t;
            if best.is_none_or(|(by, _, _)| y < by) {
                best = Some((y, i, t));
            }
        }
    }
    let (start, k0) = match best {
        Some((y, i, _)) => ([0.0, y], i),
        None => (p[0], 0),
    };
    let mut q: Vec<[f64; 2]> = Vec::with_capacity(n + 1);
    q.push(start);
    for j in 1..=n {
        q.push(p[(k0 + j) % n]);
    }
    let m = q.len();
    let mut cum = Vec::with_capacity(m + 1);
    let mut acc = 0.0;
    cum.push(0.0);
    for i in 0..m {
        acc += dist(q[i], q[(i + 1) % m]);
        cum.push(acc);
    }
    let total = acc.max(1e-12);
    let mut out = Vec::with_capacity(LOFT_U);
    let mut e = 0usize;
    for j in 0..LOFT_U {
        let s = total * j as f64 / LOFT_U as f64;
        while e + 1 < m && cum[e + 1] < s {
            e += 1;
        }
        let (a, b) = (q[e], q[(e + 1) % m]);
        let len = (cum[e + 1] - cum[e]).max(1e-12);
        let u = ((s - cum[e]) / len).clamp(0.0, 1.0);
        out.push([a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u]);
    }
    out
}

/// The polygon's area centroid.
fn centroid(p: &[[f64; 2]]) -> [f64; 2] {
    let n = p.len();
    let (mut a2, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for i in 0..n {
        let (u, w) = (p[i], p[(i + 1) % n]);
        let c = u[0] * w[1] - w[0] * u[1];
        a2 += c;
        cx += (u[0] + w[0]) * c;
        cy += (u[1] + w[1]) * c;
    }
    if a2.abs() < 1e-12 {
        return [0.0, 0.0];
    }
    [cx / (3.0 * a2), cy / (3.0 * a2)]
}

fn scale_about(p: &[[f64; 2]], c: [f64; 2], sx: f64, sy: f64) -> Vec<[f64; 2]> {
    p.iter().map(|q| [c[0] + (q[0] - c[0]) * sx, c[1] + (q[1] - c[1]) * sy]).collect()
}

/// Lofts are rebuilt only when something about them changes: the last few
/// are kept by a hash of everything that shapes them.
fn tent_cached(key: u64, build: impl FnOnce() -> Tent) -> std::sync::Arc<Tent> {
    static CACHE: std::sync::Mutex<Vec<(u64, std::sync::Arc<Tent>)>> =
        std::sync::Mutex::new(Vec::new());
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, t)) = c.iter().find(|(k, _)| *k == key) {
        return t.clone();
    }
    let t = std::sync::Arc::new(build());
    if c.len() >= 8 {
        c.remove(0);
    }
    c.push((key, t.clone()));
    t
}

impl Tent {
    #[allow(clippy::too_many_arguments)]
    fn build(
        extent: &dyn Fn(f64) -> (f64, f64),
        half_l: f64,
        half_w: f64,
        plane: f64,
        frontal: f64,
        lateral: f64,
        hull: &[[f64; 2]],
        cap_mm: f64,
        crest_round: f64,
    ) -> Self {
        // The table outline as a polygon: the extent table read at stations
        // along the ring, the low edge out and the high edge back.
        const STEPS: usize = 192;
        let mut poly = Vec::with_capacity(2 * STEPS + 2);
        for k in 0..=STEPS {
            let s = -1.0 + 2.0 * k as f64 / STEPS as f64;
            poly.push([s * half_l, extent(s).0 * half_w]);
        }
        for k in (0..=STEPS).rev() {
            let s = -1.0 + 2.0 * k as f64 / STEPS as f64;
            poly.push([s * half_l, extent(s).1 * half_w]);
        }
        let c = centroid(&poly);
        let (ymin, ymax) = poly
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p[1]), hi.max(p[1])));
        let box_y = (ymax - ymin).max(1e-6);
        let grow_x = (2.0 * half_l + frontal) / (2.0 * half_l).max(1e-6);
        let grow_y = (box_y + lateral) / box_y;
        let table = resample_row(&poly);
        let rim = resample_row(&scale_about(&poly, c, LOFT_RIM_INSET, LOFT_RIM_INSET));
        let body = resample_row(&scale_about(&poly, c, grow_x, grow_y));
        let hull = resample_row(hull);
        // A smooth table lofts from an apex point `cap_mm` over the plane,
        // through the outline scaled about its centroid at that height, to
        // the outline at the plane: no rim row and no flat face.
        let cap = cap_mm > 1e-6;
        let (rows, z): (Vec<Vec<[f64; 2]>>, Vec<f64>) = if cap {
            let apex = vec![c; LOFT_U];
            let inner = resample_row(&scale_about(&poly, c, LOFT_CAP_INSET, LOFT_CAP_INSET));
            (
                vec![apex, inner, table, body, hull.clone(), hull],
                vec![plane + cap_mm, plane + cap_mm, plane, plane - LOFT_BODY_DROP_MM, LOFT_EQUATOR_LIFT_MM, 0.0],
            )
        } else if crest_round > 1e-6 {
            // The factory row set puts `rim` and `table` both at the plane, so
            // the table's rim is a flat ledge and the surface leaves it
            // straight into the three-millimetre plunge to `body`. The crest
            // is then constant at `plane` under the table and falling hard
            // past it — a corner, and the ridge it draws down the head's end.
            // A roll row just outside the outline and a little under the plane
            // gives that edge a radius. Only built when asked, so the factory
            // rebuilds keep the five rows they were decoded from.
            let g = 1.0 + crest_round / (2.0 * half_l).max(1e-6);
            let roll = resample_row(&scale_about(&poly, c, g, g));
            (
                vec![rim, table, roll, body, hull.clone(), hull],
                vec![
                    plane,
                    plane,
                    plane - crest_round * 0.5,
                    plane - LOFT_BODY_DROP_MM,
                    LOFT_EQUATOR_LIFT_MM,
                    0.0,
                ],
            )
        } else {
            (
                vec![rim, table, body, hull.clone(), hull],
                vec![plane, plane, plane - LOFT_BODY_DROP_MM, LOFT_EQUATOR_LIFT_MM, 0.0],
            )
        };
        // Uniform clamped cubic knots, as Rhino's loose loft.
        let n = rows.len();
        let mut knots = vec![0.0; 4];
        for j in 1..=(n - 4) {
            knots.push(j as f64 / (n - 3) as f64);
        }
        knots.extend([1.0, 1.0, 1.0, 1.0]);
        Tent { rows, z, knots, plane, cap, crest_round }
    }

    fn z_at(&self, v: f64) -> f64 {
        let n = loft_basis(v, &self.knots);
        (0..self.z.len()).map(|k| n[k] * self.z[k]).sum()
    }

    /// Loft parameter at height `z`: the heights are monotone, so bisection.
    fn v_at_z(&self, z: f64) -> f64 {
        if z >= self.z[0] {
            return 0.0;
        }
        if z <= self.z[self.z.len() - 1] {
            return 1.0;
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..40 {
            let mid = 0.5 * (lo + hi);
            if self.z_at(mid) > z {
                lo = mid
            } else {
                hi = mid
            }
        }
        0.5 * (lo + hi)
    }

    fn row_at(&self, v: f64, out: &mut Vec<[f64; 2]>) {
        let n = loft_basis(v, &self.knots);
        out.clear();
        for j in 0..LOFT_U {
            let mut p = [0.0, 0.0];
            for k in 0..self.rows.len() {
                p[0] += n[k] * self.rows[k][j][0];
                p[1] += n[k] * self.rows[k][j][1];
            }
            out.push(p);
        }
    }

    /// Across-band extent of a closed row at the along-ring position `x`.
    fn y_extent(row: &[[f64; 2]], x: f64) -> Option<(f64, f64)> {
        let n = row.len();
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for i in 0..n {
            let (a, b) = (row[i], row[(i + 1) % n]);
            if (a[0] <= x && x < b[0]) || (b[0] <= x && x < a[0]) {
                let y = a[1] + (b[1] - a[1]) * (x - a[0]) / (b[0] - a[0]);
                lo = lo.min(y);
                hi = hi.max(y);
            }
        }
        (lo <= hi).then_some((lo, hi))
    }

    /// The section the loft gives at `theta` radians off the head's centre,
    /// or `None` past the equator, where the shank is its own.
    fn at(&self, theta: f64, inner_r: f64) -> Option<TentAt> {
        let (s, c) = theta.sin_cos();
        if c < 0.008 {
            return None;
        }
        let tan = s / c;
        let mut row = Vec::with_capacity(LOFT_U);
        // The crest. Under a flat table — the inset row, the plane the flat
        // face fills — it is the plane itself. Past it, and everywhere under
        // a cap, it is the first row down the loft that the ray at this
        // angle enters: the cap or the rim's roll first, then the
        // shoulder's ridge.
        let table_face =
            if self.cap { None } else { Self::y_extent(&self.rows[0], self.plane * tan) };
        let inside = |v: f64, row: &mut Vec<[f64; 2]>| -> bool {
            self.row_at(v, row);
            Self::y_extent(row, self.z_at(v) * tan).is_some()
        };
        // Under the flat table the ray meets `rows[0]` and the bisection
        // converges on v = 0, so the fast path and the search agree; it is
        // only worth skipping when the corner is not being rounded.
        let bisect = |row: &mut Vec<[f64; 2]>| {
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..30 {
                let mid = 0.5 * (lo + hi);
                if inside(mid, row) {
                    hi = mid
                } else {
                    lo = mid
                }
            }
            hi
        };
        let round = self.crest_round;
        let v_crest = if table_face.is_some() && round <= 0.0 { 0.0 } else { bisect(&mut row) };
        let z_crest = self.z_at(v_crest);
        // The crest's corner at the table's theta-end. Inside the table the
        // crest is the plane solve and climbs as `plane / cos`; past the end
        // it is the loft's own fall and dives. The slope flips sign there,
        // which is a corner in the silhouette and reads as a ridge down the
        // flank. The two branches are equal by construction under the table —
        // a tie, not a crossing — so a tie-exact `smin` leaves the table and
        // the shoulder exactly as drawn and rounds only the corner between
        // them. This is the prism's `smin(climb, dive, rim)`, for the loft.
        let crest_r = if round > 0.0 && !self.cap {
            smin(self.plane / c, z_crest / c, round)
        } else {
            z_crest / c
        };
        let z_bore = inner_r * c;
        if z_bore >= z_crest {
            return None;
        }
        let v_bore = self.v_at_z(z_bore);
        // Past the table the ray enters the loft at a ridge — the row's
        // extreme vertex, a point sitting wherever that vertex happens to —
        // so the face is read a step down the wall, where it is a chord
        // centred on the ridge, and the ridge's height over that chord is
        // handed on as the section's crown: a parabolic top over the chord,
        // which is the loft's own rounded ridge to within a tenth. The
        // chord sits a share of the bore-to-ridge drop below the ridge,
        // never deeper than the ridge stands off the table plane — under a
        // cap that is the cap's own height here, past the rim the ridge's
        // fall — so the crown grows from nothing at the rim instead of
        // stepping, from either side.
        let depth = match table_face {
            Some(_) => 0.0,
            None => (LOFT_RIDGE_STEP * (z_crest - z_bore)).min((z_crest - self.plane).abs()).max(0.0),
        };
        let v_face = if depth > 1e-9 { self.v_at_z(z_crest - depth) } else { v_crest };
        let face = match table_face {
            Some(f) => f,
            None => {
                self.row_at(v_face, &mut row);
                Self::y_extent(&row, self.z_at(v_face) * tan)?
            }
        };
        let crown = depth / c;
        // The top between the apex and the chord, read off the loft: the
        // half-extent at evenly spaced depths, inverted onto evenly spaced
        // shares of the chord so the section's drop law is the loft's own.
        let ridge = (depth > 1e-9).then(|| {
            let w = (0.5 * (face.1 - face.0)).max(1e-6);
            let mid = 0.5 * (face.0 + face.1);
            let mut pairs: Vec<(f64, f64)> = Vec::with_capacity(RIDGE_TABLE + 1);
            pairs.push((0.0, 0.0));
            for k in 1..=RIDGE_TABLE {
                let dk = depth * k as f64 / RIDGE_TABLE as f64;
                let zk = z_crest - dk;
                self.row_at(self.v_at_z(zk), &mut row);
                let half = match Self::y_extent(&row, zk * tan) {
                    Some((lo, hi)) => (0.5 * ((hi - mid).abs() + (mid - lo).abs()) / w).clamp(0.0, 1.0),
                    None => 0.0,
                };
                let last = pairs.last().map_or(0.0, |p| p.0);
                pairs.push((half.max(last), dk / depth));
            }
            let mut tab = [0.0; RIDGE_TABLE];
            for (j, slot) in tab.iter_mut().enumerate() {
                let x = j as f64 / (RIDGE_TABLE - 1) as f64;
                let k = pairs.partition_point(|p| p.0 < x).clamp(1, pairs.len() - 1);
                let (a, b) = (pairs[k - 1], pairs[k]);
                let u = if b.0 > a.0 { ((x - a.0) / (b.0 - a.0)).clamp(0.0, 1.0) } else { 1.0 };
                *slot = (a.1 + (b.1 - a.1) * u).clamp(0.0, 1.0);
            }
            tab[0] = 0.0;
            tab[RIDGE_TABLE - 1] = 1.0;
            tab
        });
        self.row_at(v_bore, &mut row);
        let reach = Self::y_extent(&row, inner_r * s)?;
        // The wall, bore edge to the chord's corner — the radius the crown
        // stands on, so the table's last entry is the face itself exactly
        // where the section builds its corner. Traced finely down the loft
        // first, then tabulated at equal arc length along the high edge.
        let chord_r = crest_r - crown;
        const FINE: usize = 96;
        let mut trace: Vec<[f64; 3]> = Vec::with_capacity(FINE + 1);
        for k in 0..=FINE {
            let v = v_face + (v_bore - v_face) * k as f64 / FINE as f64;
            let (lo, hi) = if k == 0 {
                face
            } else if k == FINE {
                reach
            } else {
                self.row_at(v, &mut row);
                Self::y_extent(&row, self.z_at(v) * tan).unwrap_or(reach)
            };
            trace.push([self.z_at(v) / c, lo, hi]);
        }
        trace.reverse();
        let mut cum = Vec::with_capacity(FINE + 1);
        let mut acc = 0.0;
        cum.push(0.0);
        for w in trace.windows(2) {
            acc += (w[1][0] - w[0][0]).hypot(w[1][2] - w[0][2]);
            cum.push(acc);
        }
        let total = acc.max(1e-12);
        let run = (chord_r - inner_r).max(1e-9);
        let mut wall = WallShape { r: [0.0; WALL_TABLE], lo: [0.0; WALL_TABLE], hi: [0.0; WALL_TABLE] };
        for k in 0..WALL_TABLE {
            let want = total * k as f64 / (WALL_TABLE - 1) as f64;
            let j = cum.partition_point(|&x| x < want).clamp(1, FINE);
            let seg = (cum[j] - cum[j - 1]).max(1e-12);
            let u = ((want - cum[j - 1]) / seg).clamp(0.0, 1.0);
            let (a, b) = (trace[j - 1], trace[j]);
            let p = [a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u, a[2] + (b[2] - a[2]) * u];
            wall.r[k] = ((p[0] - inner_r) / run).clamp(0.0, 1.0);
            wall.lo[k] = p[1] - reach.0;
            wall.hi[k] = p[2] - reach.1;
        }
        wall.r[0] = 0.0;
        wall.r[WALL_TABLE - 1] = 1.0;
        Some(TentAt { crest_r, face, reach, wall, crown, ridge })
    }
}

// --- Polyline helpers ------------------------------------------------------

/// The superellipse drop law, monotone for any positive exponents.
fn superellipse_drop(x: f64, a: f64, b: f64) -> f64 {
    let a = a.max(0.05);
    let b = b.max(0.05);
    (1.0 - (1.0 - x.clamp(0.0, 1.0).powf(a)).max(0.0).powf(1.0 / b)).clamp(0.0, 1.0)
}

fn polyline_len(p: &[[f64; 2]]) -> f64 {
    p.windows(2).map(|w| dist(w[0], w[1])).sum()
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
}

fn dedup(p: &mut Vec<[f64; 2]>) {
    p.dedup_by(|a, b| dist(*a, *b) < 1e-9);
}

/// Trim the arc length each end fillet takes over off the outer curve.
fn trim_outer(outer: &[[f64; 2]], er_lo: f64, er_hi: f64) -> Vec<[f64; 2]> {
    if outer.len() < 4 { return outer.to_vec(); }
    let total = polyline_len(outer);
    let (lo, p0) = at_arc(outer, er_lo.min(total * 0.4).max(0.0), false);
    let (hi, p1) = at_arc(outer, er_hi.min(total * 0.4).max(0.0), true);
    let mut result = vec![p0];
    if lo < hi { result.extend_from_slice(&outer[lo + 1..=hi]); }
    result.push(p1);
    result
}

/// Exact position within a polyline segment. Snapping to a vertex quantizes
/// fillet tangencies as the section changes around a signet, leaving stripes
/// even when the final sweep has millions of triangles.
fn at_arc(p: &[[f64; 2]], distance: f64, from_end: bool) -> (usize, [f64; 2]) {
    let target = if from_end { polyline_len(p) - distance } else { distance }.max(0.0);
    let mut acc = 0.0;
    for i in 0..p.len() - 1 {
        let len = dist(p[i], p[i + 1]);
        if acc + len >= target {
            let t = ((target - acc) / len.max(1e-12)).clamp(0.0, 1.0);
            return (i, [p[i][0] + t * (p[i + 1][0] - p[i][0]),
                        p[i][1] + t * (p[i + 1][1] - p[i][1])]);
        }
        acc += len;
    }
    (p.len() - 2, p[p.len() - 1])
}

/// The flange's axial band and rim radius, after clamping.
struct FlangeBand {
    z_lo: f64,
    z_hi: f64,
    rim_r: f64,
}

/// Points per quadratic Bezier corner.
const ARC_STEPS: usize = 64;

/// Vertices along each curved side wall.
const FLANK_STEPS: usize = 128;

/// Append a quadratic Bezier from `p0` to `p2` with `corner` as the control
/// point, excluding `p0` itself.
fn push_arc(out: &mut Vec<[f64; 2]>, p0: [f64; 2], corner: [f64; 2], p2: [f64; 2]) {
    for i in 1..=ARC_STEPS {
        let t = i as f64 / ARC_STEPS as f64;
        let m = 1.0 - t;
        out.push([
            m * m * p0[0] + 2.0 * m * t * corner[0] + t * t * p2[0],
            m * m * p0[1] + 2.0 * m * t * corner[1] + t * t * p2[1],
        ]);
    }
}

/// Append a quadratic Bezier blending the side face into the outer surface.
/// The control point sits at the sharp corner, so the join is tangent
/// continuous at both ends and stays inside the corner's convex hull.
/// Returns the arc's two tangency points, or the sharp corner when there is
/// no arc — the slope discontinuities a sample row should land on.
fn push_fillet(
    out: &mut Vec<[f64; 2]>,
    side_end: [f64; 2],
    corner: [f64; 2],
    outer: &[[f64; 2]],
    top: bool,
    er: f64,
) -> ([f64; 2], [f64; 2]) {
    if er <= 1e-9 || outer.len() < 4 {
        if !top {
            out.push(corner);
        }
        return (corner, corner);
    }
    let total = polyline_len(outer);
    let er_o = er.min(total * 0.4);
    let (_, on_outer) = at_arc(outer, er_o, top);

    // The caller already trimmed the curved wall to this tangency.
    let on_side = side_end;
    let steps = ARC_STEPS;
    let (p0, p2) = if top { (on_outer, on_side) } else { (on_side, on_outer) };
    for i in 0..=steps {
        let t = i as f64 / steps as f64;
        let m = 1.0 - t;
        out.push([
            m * m * p0[0] + 2.0 * m * t * corner[0] + t * t * p2[0],
            m * m * p0[1] + 2.0 * m * t * corner[1] + t * t * p2[1],
        ]);
    }
    (p0, p2)
}

/// Normalized arc position along `p` of the vertex nearest each feature
/// point. Features further than 0.5 mm from the polyline are not on this
/// span and are dropped.
fn project_fractions(p: &[[f64; 2]], feats: &[[f64; 2]]) -> Vec<f64> {
    if p.len() < 2 || feats.is_empty() {
        return Vec::new();
    }
    let mut cum = Vec::with_capacity(p.len());
    let mut acc = 0.0;
    cum.push(0.0);
    for w in p.windows(2) {
        acc += dist(w[0], w[1]);
        cum.push(acc);
    }
    let total = acc.max(1e-12);

    let mut out: Vec<f64> = feats
        .iter()
        .filter_map(|f| {
            let (mut best, mut best_d) = (0usize, f64::MAX);
            for (i, q) in p.iter().enumerate() {
                let d = dist(*q, *f);
                if d < best_d {
                    best_d = d;
                    best = i;
                }
            }
            (best_d < 0.5).then_some(cum[best] / total)
        })
        .collect();
    out.sort_by(|a, b| a.total_cmp(b));
    out.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    out
}

/// Even arc positions with the nearest one moved onto each feature fraction.
/// A feature moves its sample by at most half a step, so the sequence stays
/// strictly monotone and the span's endpoints stay put.
fn snap_positions(count: usize, feats: &[f64]) -> Vec<f64> {
    let mut pos: Vec<f64> = (0..count).map(|i| i as f64 / count as f64).collect();
    if count < 4 {
        return pos;
    }
    for &f in feats {
        let i = (f * count as f64).round() as usize;
        if i == 0 || i + 1 >= count {
            continue;
        }
        pos[i] = f;
    }
    for i in 1..count {
        if pos[i] <= pos[i - 1] {
            pos[i] = pos[i - 1] + 1e-9;
        }
    }
    pos
}

/// Resample a polyline at normalized arc-length positions, which must be
/// monotone. The end point is never emitted: spans are joined head-to-tail
/// around the closed loop.
fn resample_at(p: &[[f64; 2]], targets: &[f64]) -> Vec<[f64; 2]> {
    if p.len() < 2 || targets.is_empty() {
        return p.iter().take(targets.len()).copied().collect();
    }
    let mut cum = Vec::with_capacity(p.len());
    let mut acc = 0.0;
    cum.push(0.0);
    for w in p.windows(2) {
        acc += dist(w[0], w[1]);
        cum.push(acc);
    }
    let total = acc.max(1e-12);

    let mut out = Vec::with_capacity(targets.len());
    let mut seg = 0usize;
    for &at in targets {
        let target = total * at.clamp(0.0, 1.0);
        while seg + 2 < p.len() && cum[seg + 1] < target {
            seg += 1;
        }
        let span = (cum[seg + 1] - cum[seg]).max(1e-12);
        let t = ((target - cum[seg]) / span).clamp(0.0, 1.0);
        out.push([
            p[seg][0] + (p[seg + 1][0] - p[seg][0]) * t,
            p[seg][1] + (p[seg + 1][1] - p[seg][1]) * t,
        ]);
    }
    out
}

/// Compute normals, `v` coordinates, and displacement weights for a finished
/// closed loop.
pub(crate) fn finish_loop(mut pts: Vec<ProfileSample>, feature_v: Vec<f64>) -> ProfileLoop {
    let n = pts.len();
    if n < 3 {
        return ProfileLoop::default();
    }

    // Central-difference tangents around the closed loop; outward normal of a
    // CCW loop with tangent (dr, dz) is (dz, -dr).
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let next = pts[(i + 1) % n];
        let dr = next.r - prev.r;
        let dz = next.z - prev.z;
        let len = (dr * dr + dz * dz).sqrt().max(1e-12);
        pts[i].nr = dz / len;
        pts[i].nz = -dr / len;
    }

    let surface_start = pts.iter().position(|p| p.surface).unwrap_or(0);

    // Walk the surface span accumulating arc length.
    let mut v = 0.0;
    let mut crest_v = 0.0;
    let mut crest_r = f64::MIN;
    let mut count = 0usize;
    for k in 0..n {
        let i = (surface_start + k) % n;
        if !pts[i].surface {
            break;
        }
        if k > 0 {
            let prev = pts[(surface_start + k - 1) % n];
            v += ((pts[i].r - prev.r).powi(2) + (pts[i].z - prev.z).powi(2)).sqrt();
        }
        pts[i].v_mm = v;
        if pts[i].r > crest_r {
            crest_r = pts[i].r;
            crest_v = v;
        }
        count += 1;
    }
    let surface_len = v.max(1e-9);

    // Fade displacement to zero approaching the bore corners.
    for k in 0..count {
        let i = (surface_start + k) % n;
        let d = pts[i].v_mm.min(surface_len - pts[i].v_mm);
        pts[i].weight = (d / EDGE_FADE_MM).clamp(0.0, 1.0);
    }
    for p in pts.iter_mut().filter(|p| !p.surface) {
        p.weight = 0.0;
    }

    ProfileLoop {
        pts,
        surface_len_mm: surface_len,
        crest_v_mm: crest_v,
        crest_radius_mm: crest_r,
        surface_start,
        feature_v,
    }
}

#[cfg(test)]
mod tests {

    // --- Twist --------------------------------------------------------------

    /// The twist reads as a spiral because the steep flank alternates sides;
    /// it must actually alternate, and the band must still release.
    #[test]
    fn a_twist_band_alternates_its_steep_flank_and_releases() {
        let lib = crate::AlphaLibrary::builtin();
        let mut d = crate::RingDesign::default();
        d.profile.apply_style(super::ProfileStyle::LowDome);
        d.shank = super::ShankStyle {
            kind: super::ShankKind::Twist,
            amount: 1.0,
            waves: 3,
            ..Default::default()
        };
        let inner_r = d.inner_radius_mm();
        let crest_r = d.reference_loop().crest_radius_mm;

        // Radial drop of each flank a fixed way out from the crest; the
        // steeper flank has dropped further.
        let flank_drop = |theta: f64| {
            let m = d.modulation_at(theta, inner_r, crest_r);
            let l = d.profile.sample_spaced(inner_r, 128, &m, None, None);
            let crest = l.crest_radius_mm;
            let crest_z = l
                .pts
                .iter()
                .filter(|p| p.surface)
                .max_by(|a, b| a.r.total_cmp(&b.r))
                .map(|p| p.z)
                .unwrap_or(0.0);
            let probe = |side: f64| {
                let z = crest_z + side * 1.4;
                l.pts
                    .iter()
                    .filter(|p| p.surface && (p.z - z).abs() < 0.25)
                    .map(|p| p.r)
                    .fold(0.0f64, f64::max)
            };
            (crest - probe(-1.0), crest - probe(1.0))
        };
        // Peak positive bias a quarter-wave apart from peak negative.
        let (lo_a, hi_a) = flank_drop(TOP_DEG);
        let (lo_b, hi_b) = flank_drop(TOP_DEG + 60.0);
        assert!(
            (lo_a - hi_a) * (lo_b - hi_b) < 0.0,
            "the steep flank should swap sides: {lo_a:.3}/{hi_a:.3} vs {lo_b:.3}/{hi_b:.3}"
        );

        let out = crate::mesh::build(
            &d,
            &lib,
            crate::BuildParams { theta_steps: 384, profile_steps: 128, ..Default::default() },
        );
        assert!(out.report.validation.watertight, "{:?}", out.report.validation);
        let cast = crate::castability::analyze(&out.mesh, &d.draft, inner_r);
        assert!(
            cast.undercut_fraction() < 0.002 && cast.worst_draft_deg > -5.0,
            "twist locks: {:.4}% at {:.1}",
            cast.undercut_fraction() * 100.0,
            cast.worst_draft_deg
        );
    }

    // --- Cab dome -----------------------------------------------------------

    /// A cabochon table stands proud at its centre, stays inside the plane at
    /// the face's edge, and still releases.
    #[test]
    fn a_cab_dome_raises_the_table_centre_and_releases() {
        let lib = crate::AlphaLibrary::builtin();
        let mut flat = crate::RingDesign::default();
        flat.profile.width_mm = 8.0;
        flat.shank.apply_signet(8.0);
        let mut cab = flat.clone();
        cab.shank.head.table_dome_mm = 1.0;

        let r_at_top = |d: &crate::RingDesign| {
            let inner_r = d.inner_radius_mm();
            let crest_r = d.reference_loop().crest_radius_mm;
            d.shank.head_at(TOP_DEG, inner_r, crest_r, &d.profile).outer_r
        };
        // head_at on ShankStyle:
        let flat_r = flat.shank.head_at(TOP_DEG, flat.inner_radius_mm(), flat.reference_loop().crest_radius_mm, &flat.profile).outer_r;
        let cab_r = r_at_top(&cab);
        assert!(
            (cab_r - flat_r - 1.0).abs() < 0.05,
            "the dome should stand ~1 mm proud at centre: {flat_r:.3} -> {cab_r:.3}"
        );

        let out = crate::mesh::build(
            &cab,
            &lib,
            crate::BuildParams { theta_steps: 256, profile_steps: 96, ..Default::default() },
        );
        assert!(out.report.validation.watertight, "{:?}", out.report.validation);
        let cast = crate::castability::analyze(&out.mesh, &cab.draft, cab.inner_radius_mm());
        assert!(
            cast.undercut_fraction() < 0.001,
            "cab head locks: {:.4}% at {:.1}",
            cast.undercut_fraction() * 100.0,
            cast.worst_draft_deg
        );
    }

    // --- Profile morph ------------------------------------------------------

    /// D-shape at the palm easing to a flat crown at the top: the section
    /// really changes, the mesh still closes, and the blend of two monotone
    /// drops keeps every angle castable.
    #[test]
    fn a_profile_morph_changes_the_top_and_stays_castable() {
        let lib = crate::AlphaLibrary::builtin();
        let mut d = crate::RingDesign::default();
        d.profile.apply_style(super::ProfileStyle::DShape);
        d.profile.morph =
            Some(super::ProfileMorph::from_style(super::ProfileStyle::Flat, &d.profile));

        let inner_r = d.inner_radius_mm();
        let reference = d.reference_loop();
        let crest_r = reference.crest_radius_mm;

        // How far the dome has dropped 80% of the way to the band edge. At a
        // given z the section has a dome point and a side-face point; the dome
        // is the outer of the two.
        let hw = d.profile.width_mm * 0.5;
        let section_crown = |theta: f64| {
            let m = d.modulation_at(theta, inner_r, crest_r);
            let l = d.profile.sample_spaced(inner_r, 96, &m, None, None);
            let crest = l.crest_radius_mm;
            let dome = l
                .pts
                .iter()
                .filter(|p| p.surface && (p.z.abs() - 0.8 * hw).abs() < 0.15)
                .map(|p| p.r)
                .fold(0.0f64, f64::max);
            crest - dome
        };
        let top = section_crown(TOP_DEG);
        let bottom = section_crown(TOP_DEG + 180.0);
        assert!(
            bottom - top > 0.2,
            "the top should flatten: crown drop {top:.3} vs palm {bottom:.3}"
        );

        let out = crate::mesh::build(
            &d,
            &lib,
            crate::BuildParams { theta_steps: 256, profile_steps: 96, ..Default::default() },
        );
        assert!(out.report.validation.watertight, "{:?}", out.report.validation);
        let cast = crate::castability::analyze(&out.mesh, &d.draft, inner_r);
        assert!(
            cast.undercut_fraction() < 0.001,
            "morphed band locks: {:.4}% at {:.1} deg",
            cast.undercut_fraction() * 100.0,
            cast.worst_draft_deg
        );
    }

    // --- Wave shank ---------------------------------------------------------

    /// The whole trick of the wave band: the bore span slides along the finger
    /// while the crest span is widened to contain the parting plane, so the
    /// crest circle stays level and every flank keeps its draft.
    #[test]
    fn a_wave_band_keeps_its_crest_level_and_releases() {
        let lib = crate::AlphaLibrary::builtin();
        for waves in [1u32, 2, 3] {
            let mut d = crate::RingDesign::default();
            d.profile.apply_style(super::ProfileStyle::LowDome);
            d.shank = super::ShankStyle {
                kind: super::ShankKind::Wave,
                amount: 1.0,
                waves,
                ..Default::default()
            };
            let out = crate::mesh::build(
                &d,
                &lib,
                crate::BuildParams { theta_steps: 256, profile_steps: 96, ..Default::default() },
            );
            assert!(out.report.validation.watertight, "{waves} waves: {:?}", out.report.validation);

            // The crest of every slice sits on the parting plane.
            let inner_r = d.inner_radius_mm();
            let reference = d.reference_loop();
            for i in 0..32 {
                let theta = i as f64 / 32.0 * 360.0;
                let m = d.shank.modulation(theta, inner_r, reference.crest_radius_mm, &d.profile);
                let l = d.profile.sample_spaced(inner_r, 96, &m, None, None);
                let crest_z = l
                    .pts
                    .iter()
                    .filter(|p| p.surface)
                    .max_by(|a, b| a.r.total_cmp(&b.r))
                    .map(|p| p.z)
                    .unwrap_or(f64::NAN);
                assert!(
                    crest_z.abs() < 0.12,
                    "{waves} waves: crest rode to z {crest_z:.3} at theta {theta:.0}"
                );
            }

            let cast = crate::castability::analyze(&out.mesh, &d.draft, inner_r);
            // What is left at this sweep is the crest-line phantom: measured
            // 0.040% at 384x144 falling to 0.006% at 768x256.
            assert!(
                cast.undercut_fraction() < 0.002 && cast.worst_draft_deg > -4.0,
                "{waves} waves lock in the sand: {:.4}% at {:.1} deg",
                cast.undercut_fraction() * 100.0,
                cast.worst_draft_deg
            );
        }
    }

    // --- Feature lines -----------------------------------------------------

    /// Before feature snapping, the crest sample sat wherever the even grid
    /// left it, and the reported crest radius was the chord's, not the
    /// surface's.
    #[test]
    fn a_sample_row_lands_exactly_on_the_crest() {
        for &style in super::ProfileStyle::ALL {
            if style == super::ProfileStyle::Custom {
                continue;
            }
            let mut p = super::BandProfile::default();
            p.apply_style(style);
            let inner_r = 8.57;
            // A coarse loop, where a missed crest costs the most.
            let l = p.sample(inner_r, 48);
            let expect = inner_r + p.thickness_mm;
            assert!(
                (l.crest_radius_mm - expect).abs() < 1e-6,
                "{style:?}: crest sampled at {:.6}, surface peaks at {expect:.6}",
                l.crest_radius_mm
            );
            assert!(!l.feature_v.is_empty(), "{style:?} records its crest");
            for &f in &l.feature_v {
                assert!((0.0..=1.0).contains(&f), "{style:?}: feature at {f}");
            }
        }
    }

    /// The flange rim is two sharp corners; a chord across either rounds the
    /// rim the whole point of a flange is to keep square.
    #[test]
    fn flange_rim_corners_each_get_a_sample() {
        let mut p = super::BandProfile::default();
        p.flange.enabled = true;
        p.flange.v_pos = 0.5;
        p.flange.extent_mm = 0.8;
        p.flange.thickness_mm = 0.6;
        p.flange.edge_round_mm = 0.0;
        let l = p.sample(8.57, 64);
        let rim_r = l.crest_radius_mm;
        let on_rim: Vec<f64> = l
            .pts
            .iter()
            .filter(|q| q.surface && (q.r - rim_r).abs() < 1e-6)
            .map(|q| q.z)
            .collect();
        let z_lo = on_rim.iter().cloned().fold(f64::MAX, f64::min);
        let z_hi = on_rim.iter().cloned().fold(f64::MIN, f64::max);
        assert!(
            z_hi - z_lo > 0.5,
            "both rim corners sampled at full radius: rim z {z_lo:.4}..{z_hi:.4}"
        );
    }

    // --- Drop curve --------------------------------------------------------

    /// The whole point: a curve the editor accepts cannot fall back, so the
    /// crown it shapes cannot lean under itself however it is drawn.
    #[test]
    fn a_monotone_drop_curve_never_reverses() {
        let mut c = DropCurve::default();
        // Deliberately out of order, out of range, and falling.
        for (x, d) in [(0.5, 0.9), (0.2, 0.3), (0.8, 0.1), (1.4, 2.0), (-0.3, -1.0), (0.35, 0.6)] {
            c.insert(x, d);
        }
        let pts = c.points().to_vec();
        for w in pts.windows(2) {
            assert!(w[1][0] >= w[0][0], "points came back unsorted: {pts:?}");
            assert!(w[1][1] >= w[0][1], "drop falls back at {:?}", w[1]);
        }
        assert!(
            c.worst_reversal() < 1e-9,
            "interpolation reversed by {:.6} between control points",
            c.worst_reversal()
        );
    }

    /// A plain cubic would overshoot through a step and dip on the way out,
    /// which is an undercut the control points never asked for.
    #[test]
    fn interpolation_does_not_overshoot_a_step() {
        let mut c = DropCurve::default();
        for (x, d) in [(0.0, 0.0), (0.45, 0.02), (0.5, 0.95), (1.0, 1.0)] {
            c.insert(x, d);
        }
        let mut prev = c.eval(0.0);
        for i in 1..=512 {
            let y = c.eval(i as f64 / 512.0);
            assert!(y >= prev - 1e-9, "dipped from {prev:.6} to {y:.6}");
            assert!((0.0..=1.0).contains(&y), "left the unit range: {y}");
            prev = y;
        }
    }

    #[test]
    fn an_unlocked_curve_can_be_drawn_backwards() {
        let mut c = DropCurve { monotone: false, ..DropCurve::default() };
        for (x, d) in [(0.0, 0.0), (0.5, 0.8), (1.0, 0.2)] {
            c.insert(x, d);
        }
        assert!(
            c.worst_reversal() > 0.4,
            "unlocking should allow a real reversal, got {:.3}",
            c.worst_reversal()
        );
    }

    #[test]
    fn a_curve_adopted_from_a_superellipse_matches_it() {
        for (a, b) in [(2.0, 2.0), (8.0, 1.0), (2.5, 1.6)] {
            let mut p = BandProfile::default();
            p.shape_a = a;
            p.shape_b = b;
            let plain: Vec<f64> = (0..=20).map(|i| p.drop(i as f64 / 20.0)).collect();
            p.adopt_drop_curve(MAX_DROP_POINTS);
            for (k, want) in plain.iter().enumerate() {
                let got = p.drop(k as f64 / 20.0);
                assert!(
                    (got - want).abs() < 0.03,
                    "a={a} b={b} at x={:.2}: {got:.4} vs {want:.4}",
                    k as f64 / 20.0
                );
            }
        }
    }

    #[test]
    fn the_curve_cannot_outgrow_its_cap() {
        let mut c = DropCurve::default();
        for i in 0..200 {
            c.insert(i as f64 / 200.0, i as f64 / 200.0);
        }
        assert!(c.len() <= MAX_DROP_POINTS, "{} points", c.len());
        assert!(c.points().windows(2).all(|w| w[1][0] > w[0][0]), "duplicate x survived");
    }

    #[test]
    fn the_ends_of_the_curve_stay_pinned() {
        let mut c = DropCurve::from_superellipse(2.0, 2.0, 6);
        let n = c.len();
        c.set(0, 0.7, 0.5);
        c.set(n - 1, 0.2, 0.5);
        assert_eq!(c.points()[0][0], 0.0, "the crest end moved");
        assert_eq!(c.points()[c.len() - 1][0], 1.0, "the edge end moved");
        c.remove(0);
        c.remove(c.len() - 1);
        assert_eq!(c.len(), n, "an end point was removed");
    }

    /// A drawn crown goes through the same sweep as any other, so it has to
    /// come out watertight and undercut-free like the presets do.
    #[test]
    fn a_drawn_crown_builds_watertight_and_releases() {
        let lib = crate::AlphaLibrary::builtin();
        let mut d = crate::RingDesign::default();
        d.build = crate::BuildParams {
            theta_steps: 192,
            profile_steps: 128,
            min_wall_mm: crate::mesh::MIN_WALL_MM,
            adaptive: false,
            refine: None,
            soften_mm: 0.0,
        };
        d.profile.adopt_drop_curve(6);
        // A deliberately lumpy crown: a shelf, then a fast fall.
        d.profile.drop_curve.set(1, 0.18, 0.04);
        d.profile.drop_curve.set(2, 0.30, 0.08);
        d.profile.drop_curve.set(3, 0.55, 0.72);
        d.profile.drop_curve.set(4, 0.78, 0.86);

        let out = crate::mesh::build(&d, &lib, d.build);
        assert!(out.report.validation.watertight, "{:?}", out.report.validation);
        let rep = crate::castability::analyze(&out.mesh, &d.draft, d.inner_radius_mm());
        println!(
            "drawn crown: {} undercut faces, {:.4}% of area, worst {:.2} deg",
            rep.undercut,
            rep.undercut_fraction() * 100.0,
            rep.worst_draft_deg
        );
        assert_eq!(rep.undercut, 0, "a monotone drawn crown must not undercut");
    }
    use super::*;

    fn loop_for(style: ProfileStyle) -> ProfileLoop {
        let mut p = BandProfile::default();
        p.apply_style(style);
        p.sample(8.65, 192)
    }

    #[test]
    fn drop_is_monotonic_for_every_style() {
        for &style in ProfileStyle::ALL {
            let mut p = BandProfile::default();
            p.apply_style(style);
            let mut prev = -1.0;
            for i in 0..=200 {
                let d = p.drop(i as f64 / 200.0);
                assert!(d >= prev - 1e-9, "{:?} drop not monotonic at {i}", style);
                prev = d;
            }
        }
    }

    #[test]
    fn loop_has_requested_vertex_count() {
        for &style in ProfileStyle::ALL {
            assert_eq!(loop_for(style).len(), 192, "{:?}", style);
        }
    }

    #[test]
    fn surface_span_is_contiguous_and_bore_is_excluded() {
        for &style in ProfileStyle::ALL {
            let l = loop_for(style);
            let n = l.len();
            let flags: Vec<bool> = (0..n).map(|k| l.pts[(l.surface_start + k) % n].surface).collect();
            let first_false = flags.iter().position(|f| !f).unwrap();
            assert!(
                flags[first_false..].iter().all(|f| !f),
                "{:?} surface span is not contiguous",
                style
            );
            assert!(l.surface_len_mm > 1.0, "{:?}", style);
        }
    }

    #[test]
    fn normals_point_away_from_the_ring_axis_on_the_surface() {
        for &style in ProfileStyle::ALL {
            let l = loop_for(style);
            let crest = l
                .pts
                .iter()
                .filter(|p| p.surface)
                .max_by(|a, b| a.r.total_cmp(&b.r))
                .unwrap();
            assert!(crest.nr > 0.5, "{:?} crest normal points inward: {:?}", style, crest);
            let bore = l.pts.iter().find(|p| !p.surface).unwrap();
            assert!(bore.nr < 0.0, "{:?} bore normal points outward", style);
        }
    }

    #[test]
    fn edges_keep_minimum_castable_thickness() {
        let mut p = BandProfile::default();
        p.apply_style(ProfileStyle::KnifeEdge);
        assert!(p.edge_thickness_mm() >= MIN_EDGE_MM - 1e-9);
    }

    /// A size-7 band: bore radius and unmodulated crest radius.
    const BORE_R: f64 = 8.65;
    const CREST_R: f64 = 10.65;
    /// The default band the constants above describe: a 6 x 2 half-round.
    fn band() -> BandProfile {
        BandProfile::default()
    }

    /// The lofted head: a size-7 cushion signet with CrossGems' own numbers
    /// (20 x 20 table standing 3.5 mm over the bore on a 6 x 1.75 shank).
    #[test]
    fn a_new_signet_is_lofted_and_fields_clean() {
        assert_eq!(SignetHead::default().loft, 0.0, "the serde default keeps old files on the prism");
        assert_eq!(SignetHead::lofted().loft, 1.0);
        let mut v = serde_json::to_value(SignetHead::lofted()).unwrap();
        v.as_object_mut().unwrap().remove("loft");
        let h: SignetHead = serde_json::from_value(v).unwrap();
        assert_eq!(h.loft, 0.0, "a head without `loft` deserializes to the prism");

        let mut d = crate::RingDesign::default();
        d.profile.apply_style(ProfileStyle::Flat);
        d.profile.width_mm = 12.0;
        d.profile.thickness_mm = 1.8;
        d.profile.flatten_sides();
        d.shank.apply_signet(12.0);
        assert_eq!(d.shank.kind, ShankKind::Signet);
        assert_eq!(d.shank.head.loft, 1.0, "a new signet is lofted");
        let lib = crate::AlphaLibrary::default();
        let f = crate::castability::analyze_field(&d, &lib, &d.draft, 160, 96);
        assert!(
            f.undercut_fraction() < 5e-4,
            "a new signet fields {:.4}% at {:.1} deg",
            f.undercut_fraction() * 100.0,
            f.worst_draft_deg
        );

        // The cut dome takes precedence: a lobed plan sent there by
        // `suggest_dome` is the dome, not the loft.
        let ir = d.inner_radius_mm();
        let cr = ir + d.profile.thickness_mm;
        let m = d.modulation_at(TOP_DEG, ir, cr);
        assert!(m.wall_mix > 0.99 && m.dome_drop < 1e-9, "lofted: wall {} dome {}", m.wall_mix, m.dome_drop);
        d.shank.head.dome = 1.0;
        let m = d.modulation_at(TOP_DEG, ir, cr);
        assert!(m.dome_drop > 0.99 && m.wall_mix < 1e-9, "domed: wall {} dome {}", m.wall_mix, m.dome_drop);
    }

    fn lofted_cushion() -> crate::RingDesign {
        let mut d = crate::RingDesign::default();
        d.size = crate::RingSize::new(7.0);
        // The presets' shank section is the top of a tall ellipse: a
        // 1.49 mm dome on a 1.75 mm band.
        d.profile.apply_style(ProfileStyle::HalfRound);
        d.profile.width_mm = 20.0;
        d.profile.thickness_mm = 1.75;
        d.profile.crown_mm = 1.49;
        d.profile.edge_round_mm = 0.05;
        d.shank.apply_signet(20.0);
        d.shank.amount = (1.0 - 0.3) / (1.0 - SIGNET_MIN_SHANK_FRAC);
        d.shank.head.outline = SignetOutline::Cushion;
        d.shank.head.length_mm = 20.0;
        d.shank.head.rise_mm = 3.5 - 1.75;
        d.shank.head.rim_round_mm = 0.3;
        d.shank.head.loft = 1.0;
        d
    }

    #[test]
    fn a_lofted_head_follows_the_factory_recipe_and_still_pulls() {
        let d = lofted_cushion();
        let ir = d.inner_radius_mm();
        let cr = ir + d.profile.thickness_mm;
        let at = |off: f64| d.shank.head_at(TOP_DEG + off, ir, cr, &d.profile);
        // The table plane at the centre, its corner the furthest point.
        let plane = cr + d.shank.head.rise_mm;
        assert!((at(0.0).outer_r - plane).abs() < 0.05, "{}", at(0.0).outer_r);
        let corner = (0..60).map(|k| at(k as f64).outer_r).fold(0.0, f64::max);
        assert!((corner - plane.hypot(10.0)).abs() < 0.4, "corner {corner}");
        // Under the table the flank curls back toward the finger: the crest
        // is wider than the bore span, which the prism forbids.
        let a0 = at(0.0);
        let crest_w = a0.face.1 - a0.face.0;
        let bore_w = a0.reach.1 - a0.reach.0;
        assert!(crest_w > bore_w + 0.08, "crest {crest_w} bore {bore_w}");
        assert!(a0.wall.is_some() && a0.wall_mix == 1.0);
        // At the equator the loft hands over to the shank without a step.
        let (e, s) = (at(89.0), at(91.0));
        assert!((e.outer_r - s.outer_r).abs() < 0.1, "{} vs {}", e.outer_r, s.outer_r);
        assert!(((e.reach.1 - e.reach.0) - (s.reach.1 - s.reach.0)).abs() < 0.05);
        // Every section a single-valued width over its radius: the verdict.
        let lib = crate::AlphaLibrary::default();
        let f = crate::castability::analyze_field(&d, &lib, &d.draft, 256, 128);
        assert!(f.undercut_fraction() < 5e-4, "{}% at {}", f.undercut_fraction() * 100.0, f.worst_draft_deg);
        assert!(f.thinnest_wall_mm > 1.0, "thinnest wall {}", f.thinnest_wall_mm);
    }

    #[test]
    fn a_smooth_table_is_an_apex_loft_and_still_pulls() {
        let flat = lofted_cushion();
        let mut d = lofted_cushion();
        d.shank.head.table_dome_mm = 0.5;
        let ir = d.inner_radius_mm();
        let cr = ir + d.profile.thickness_mm;
        let at = |d: &crate::RingDesign, off: f64| d.shank.head_at(TOP_DEG + off, ir, cr, &d.profile);
        let plane = cr + d.shank.head.rise_mm;
        // The crest at the centre is the apex, the cap's height over the plane.
        let a0 = at(&d, 0.0);
        assert!((a0.outer_r - (plane + 0.5)).abs() < 0.05, "apex {}", a0.outer_r);
        assert!(a0.ridge_crown > 0.35 && a0.ridge_crown < 0.6, "crown {}", a0.ridge_crown);
        // The chord under the apex is nearly the whole table, not a point.
        let f0 = at(&flat, 0.0);
        let span = |a: &HeadAt| a.face.1 - a.face.0;
        assert!(span(&a0) > 0.6 * span(&f0), "chord {} vs flat {}", span(&a0), span(&f0));
        // Off the centre the crest only ever comes down: the cap, the rim,
        // the shoulder, one monotone fall in height.
        let mut last = f64::MAX;
        for k in 0..=89 {
            let h = at(&d, k as f64).outer_r * (k as f64).to_radians().cos();
            assert!(h <= last + 1e-3, "crest height rises at {k} deg: {h} > {last}");
            last = h;
        }
        // A domed table has real draft everywhere, and still pulls.
        let lib = crate::AlphaLibrary::default();
        let f = crate::castability::analyze_field(&d, &lib, &d.draft, 256, 128);
        assert!(f.undercut_fraction() < 5e-4, "{}% at {}", f.undercut_fraction() * 100.0, f.worst_draft_deg);
        assert!(f.thinnest_wall_mm > 1.0, "thinnest wall {}", f.thinnest_wall_mm);
    }

    #[test]
    fn loft_zero_leaves_the_prism_untouched() {
        let mut d = lofted_cushion();
        d.shank.head.loft = 0.0;
        let ir = d.inner_radius_mm();
        let cr = ir + d.profile.thickness_mm;
        for off in [0.0, 20.0, 45.0, 80.0] {
            let a = d.shank.head_at(TOP_DEG + off, ir, cr, &d.profile);
            assert!(a.wall.is_none() && a.wall_mix == 0.0);
            assert!(a.face.0 >= a.reach.0 - 1e-9 && a.face.1 <= a.reach.1 + 1e-9);
            let m = d.shank.modulation(TOP_DEG + off, ir, cr, &d.profile);
            assert!(m.wall.is_none());
        }
    }

    fn signet_shank() -> ShankStyle {
        ShankStyle { kind: ShankKind::Signet, amount: 0.85, ..Default::default() }
    }

    #[test]
    fn a_signet_shank_is_widest_at_the_top_and_narrowest_at_the_bottom() {
        let sh = signet_shank();
        let w = |t: f64| sh.signet_width_frac(t, BORE_R, CREST_R, &band());
        let top = w(TOP_DEG);
        let bottom = w(TOP_DEG + 180.0);
        assert!((top - 1.0).abs() < 1e-12, "the head is not full width: {top}");
        assert!(bottom < 0.30, "the shank is not narrow enough: {bottom}");

        // Monotone from head to shank, and symmetric either side.
        let mut last = top;
        for step in 1..=36 {
            let d = step as f64 * 5.0;
            let at = w(TOP_DEG + d);
            assert!(at <= last + 1e-12, "width grew again at {d} deg: {at} after {last}");
            let mirror = w(TOP_DEG - d);
            assert!((at - mirror).abs() < 1e-12, "lopsided at {d} deg: {at} vs {mirror}");
            last = at;
        }
    }

    /// A fuller outline holds the **table** wider further round than a pointed
    /// one. The table, and not the band: the body under it is faired, and a
    /// pointed outline has more to fair out.
    ///
    /// Both of those are right. A real marquise signet is a pointed plate on a
    /// rounded body — the shape lives in the table, which is the outline as
    /// drawn, while the band beneath carries the swell and whatever the fairing
    /// leaves of the outline.
    #[test]
    fn a_fuller_outline_holds_the_width_further_round() {
        let head = |o: SignetOutline| ShankStyle {
            head: SignetHead { outline: o, ..SignetHead::default() },
            ..signet_shank()
        };
        let styles = [
            SignetOutline::Marquise,
            SignetOutline::Oval,
            SignetOutline::Cushion,
            SignetOutline::Rectangle,
        ];
        let at = TOP_DEG + 20.0;
        let table = |o: SignetOutline| {
            let a = head(o).head_at(at, BORE_R, CREST_R, &band());
            a.face.1 - a.face.0
        };
        let got: Vec<f64> = styles.iter().map(|&o| table(o)).collect();
        for pair in got.windows(2) {
            assert!(pair[0] <= pair[1] + 1e-12, "fullness inverted at {at} deg: {got:?}");
        }
        assert!(
            got[3] > got[0] + 0.05,
            "a rectangle table is no fuller than a marquise at {at} deg: {got:?}"
        );
        // Every one still reaches full width at the top and shank width behind.
        for &o in &styles {
            let sh = head(o);
            let top = sh.signet_width_frac(TOP_DEG, BORE_R, CREST_R, &band());
            assert!((top - 1.0).abs() < 1e-9, "{o:?} is not full width at the top: {top}");
            assert!(sh.signet_width_frac(TOP_DEG + 180.0, BORE_R, CREST_R, &band()) < 0.30, "{o:?}");
        }
    }

    /// A crease is a *step* in slope, not slope itself. The outline is followed
    /// as drawn, so the width really does dive at the end of an oval — what
    /// must not happen is a corner, and a corner is what refusing to shrink
    /// with the step size looks like.
    #[test]
    fn the_head_taper_joins_the_shank_without_a_crease() {
        let sh = signet_shank();
        let w = |t: f64| sh.signet_width_frac(TOP_DEG + t, BORE_R, CREST_R, &band());
        let half = (sh.head.length_mm * 0.5 / (CREST_R + sh.head.rise_mm)).atan().to_degrees();

        // Flat at the top of the head: the face does not come to a peak there.
        let peak = (w(0.5) - w(0.0)) / 0.5;
        assert!(peak.abs() < 1e-3, "the head is peaked, not flat: {peak}");

        // Worst change in slope per sample, over the head, the shoulder and a
        // little of the plain shank beyond it.
        let jump = |step: f64| {
            let slope = |t: f64| (w(t + step) - w(t)) / step;
            let mut worst: f64 = 0.0;
            let mut prev = slope(0.0);
            let mut t = step;
            while t < half + sh.head.shoulder_deg + 8.0 {
                let s = slope(t);
                worst = worst.max((s - prev).abs());
                prev = s;
                t += step;
            }
            worst
        };
        // The worst of it sits just inside the head's tip, where the outline's
        // own curvature is running away — an oval really does turn hard there.
        // A corner would hold its jump as the sample shrinks; a curve, however
        // tight, gives it up.
        let (coarse, fine) = (jump(0.25), jump(0.0625));
        println!("worst slope step: {coarse:.5} per degree at 0.25 deg, {fine:.5} at 0.0625 deg");
        assert!(
            fine < coarse * 0.6,
            "slope steps by {fine:.5} at a quarter of the sample, against {coarse:.5} — it is \
             not shrinking with the step, which is a corner"
        );
    }

    #[test]
    fn a_signet_head_is_flat_topped_and_its_shank_rounds_off() {
        let mut p = BandProfile::default();
        p.apply_style(ProfileStyle::HalfRound);
        p.width_mm = 12.0;
        p.thickness_mm = 2.0;
        let sh = signet_shank();
        let head = sh.modulation(TOP_DEG, BORE_R, CREST_R, &band());
        let back = sh.modulation(TOP_DEG + 180.0, BORE_R, CREST_R, &band());
        // The head flattens whatever the profile is: a signet's table does not
        // inherit the shank's dome.
        assert!(head.crown_scale.abs() < 1e-12, "the head kept a crown: {}", head.crown_scale);
        assert!(back.crown_scale > 3.0, "the shank did not round off: {}", back.crown_scale);

        // The crown clamp keeps the rounding from eating the section.
        let loop_ = p.sample_mod(BORE_R, 128, &back);
        let depth = loop_.crest_radius_mm - BORE_R;
        assert!(depth <= p.thickness_mm + 1e-6, "section grew: {depth} vs {}", p.thickness_mm);
    }

    /// The head is the band, not a pad on it: the section at the top of the
    /// ring has to be deeper than the shank's by the rise, and wider by the
    /// taper.
    #[test]
    fn the_head_is_the_band_swelling_not_a_pad() {
        let mut p = BandProfile::default();
        p.apply_style(ProfileStyle::HalfRound);
        p.width_mm = 12.0;
        p.thickness_mm = 2.0;
        let sh = signet_shank();
        let at = |t: f64| {
            let m = sh.modulation(t, BORE_R, CREST_R, &band());
            let l = p.sample_mod(BORE_R, 256, &m);
            let (lo, hi) = l.z_range();
            (l.crest_radius_mm - BORE_R, hi - lo)
        };
        let (head_t, head_w) = at(TOP_DEG);
        let (shank_t, shank_w) = at(TOP_DEG + 180.0);
        assert!(
            head_t > shank_t + sh.head.rise_mm * 0.9,
            "the head is only {head_t:.3} mm deep against a {shank_t:.3} mm shank"
        );
        assert!(head_w > shank_w * 3.0, "the head is {head_w:.2} mm wide, shank {shank_w:.2} mm");
    }

    /// The table is a plane, not a slice of cylinder. Swept into world space,
    /// every crest point over the face has to land on one flat.
    /// Two heads on one band: each face carries its own plate, the swells
    /// union between them without a crease, and the whole ring still fields
    /// clean — the toi et moi.
    #[test]
    fn two_heads_share_a_band_and_still_release() {
        use crate::alpha::AlphaLibrary;
        let mut d = crate::RingDesign::default();
        d.shank.kind = ShankKind::Signet;
        d.shank.amount = 0.75;
        d.shank.head.outline = SignetOutline::Oval;
        d.shank.head.theta_deg = TOP_DEG - 26.0;
        d.shank.head.length_mm = 8.0;
        let second = SignetHead {
            outline: SignetOutline::Round,
            theta_deg: TOP_DEG + 26.0,
            length_mm: 6.5,
            ..SignetHead::default()
        };
        d.shank.extra_heads.push(second);

        let ir = d.inner_radius_mm();
        let base = ir + d.profile.thickness_mm;
        // Each head owns its own angle: width peaks at both, and the trough
        // between them stays wider than the far shank — the swells union.
        let w = |t: f64| d.shank.signet_width_frac(t, ir, base, &d.profile);
        let (w1, w2) = (w(TOP_DEG - 26.0), w(TOP_DEG + 26.0));
        let mid = w(TOP_DEG);
        let back = w(TOP_DEG + 180.0);
        assert!(w1 > 0.9 && w2 > 0.8, "faces not at full width: {w1:.2} {w2:.2}");
        assert!(mid > back + 0.05, "no union between the heads: mid {mid:.2} back {back:.2}");

        let lib = AlphaLibrary::builtin();
        let out = crate::mesh::build(
            &d,
            &lib,
            crate::BuildParams { theta_steps: 384, profile_steps: 144, ..Default::default() },
        );
        assert!(out.report.validation.watertight);
        let f = crate::castability::analyze_field(&d, &lib, &d.draft, 192, 128);
        assert!(
            f.undercut_fraction() < 2e-4,
            "toi et moi undercuts {:.4}% worst {:.1}",
            f.undercut_fraction() * 100.0,
            f.worst_draft_deg
        );
    }

    /// A bypass slides one arm up the finger and the other down, widens to
    /// carry both at the top, keeps one level crest the whole way and
    /// fields clean — Wave's slide on Split's read.
    #[test]
    fn a_bypass_shank_slides_its_arms_past_each_other_and_releases() {
        use crate::alpha::AlphaLibrary;
        let mut d = crate::RingDesign::default();
        d.profile.apply_style(ProfileStyle::LowDome);
        d.profile.width_mm = 5.0;
        d.shank.kind = ShankKind::Bypass;
        d.shank.amount = 1.0;
        let ir = d.inner_radius_mm();
        let base = ir + d.profile.thickness_mm;
        let at = |t: f64| d.modulation_at(t, ir, base);
        let (before, top, after, back) = (at(TOP_DEG - 40.0), at(TOP_DEG), at(TOP_DEG + 40.0), at(TOP_DEG + 180.0));
        assert!(before.z_center_frac > 0.3, "the arm coming in rides up: {}", before.z_center_frac);
        assert!(after.z_center_frac < -0.3, "the arm going out rides down: {}", after.z_center_frac);
        assert!(top.z_center_frac.abs() < 1e-9 && top.width_scale > 1.3, "the crossing is the union of both arms: {:?}", (top.z_center_frac, top.width_scale));
        assert!(top.side_groove_mm > 0.8, "the seam is a side-face channel: {}", top.side_groove_mm);
        assert!((back.width_scale - 1.0).abs() < 1e-9 && back.z_center_frac.abs() < 1e-9 && back.side_groove_mm == 0.0, "plain band at the palm");
        // The tip shows: the high edge steps down from the ending arm to the
        // continuing one over the tip's arc.
        let edge = |off: f64| super::bypass_span(off, 1.0).1;
        assert!(edge(0.0) > 1.4 && edge(25.0) < edge(0.0) - 0.2 && (edge(40.0) - 0.55).abs() < 0.05, "{:?}", (edge(0.0), edge(25.0), edge(40.0)));

        // One level crest the whole way round.
        let reference = d.reference_loop();
        for i in 0..48 {
            let theta = i as f64 / 48.0 * 360.0;
            let m = d.shank.modulation(theta, ir, reference.crest_radius_mm, &d.profile);
            let l = d.profile.sample_spaced(ir, 96, &m, None, None);
            let crest_z = l.pts.iter().filter(|p| p.surface).max_by(|a, b| a.r.total_cmp(&b.r)).map(|p| p.z).unwrap_or(f64::NAN);
            assert!(crest_z.abs() < 0.12, "crest rode to z {crest_z:.3} at theta {theta:.0}");
        }

        let lib = AlphaLibrary::builtin();
        let f = crate::castability::analyze_field(&d, &lib, &d.draft, 256, 128);
        assert!(f.undercut_fraction() < 5e-4, "a bypass locks: {:.4}%", f.undercut_fraction() * 100.0);
        let out = crate::mesh::build(&d, &lib, crate::BuildParams { theta_steps: 256, profile_steps: 96, ..Default::default() });
        assert!(out.report.validation.watertight);
    }

    /// `bypass_fair_deg` fairs the arms' union into a ramp. At 0 it is the
    /// hard union bit for bit, and it neither writes itself nor lifts the
    /// format; at 4 degrees the tip's step spreads over the arc, the band
    /// still fields clean, and the file is fenced at format 6.
    #[test]
    fn a_faired_bypass_ramps_its_arm_tips_and_zero_keeps_the_hard_union() {
        use crate::alpha::AlphaLibrary;
        use crate::library;
        for i in -720..=720 {
            let off = i as f64 * 0.25;
            for k in [0.3, 1.0] {
                let (a, b) = (super::bypass_span(off, k), super::bypass_span_faired(off, k, 0.0));
                assert!(a.0.to_bits() == b.0.to_bits() && a.1.to_bits() == b.1.to_bits(), "fair 0 moved the span at {off}");
            }
        }
        // The steepest change of the high edge per degree, hard and faired.
        let steep = |fair: f64| (0..800).map(|i| {
            let off = i as f64 * 0.1;
            (super::bypass_span_faired(off + 0.1, 1.0, fair).1 - super::bypass_span_faired(off, 1.0, fair).1).abs() / 0.1
        }).fold(0.0, f64::max);
        let (hard, faired) = (steep(0.0), steep(4.0));
        assert!(faired < 0.6 * hard, "4 degrees should soften the tip's step: {hard:.3} -> {faired:.3} per degree");

        let mut d = crate::RingDesign::default();
        d.profile.apply_style(ProfileStyle::LowDome);
        d.profile.width_mm = 6.0;
        d.shank.kind = ShankKind::Bypass;
        d.shank.amount = 1.0;
        let lib = AlphaLibrary::builtin();
        let p = crate::BuildParams { theta_steps: 256, profile_steps: 96, ..Default::default() };
        // An existing bypass file, written before the field existed, reads as
        // 0 and builds exactly as before.
        let text = library::design_json(&d).unwrap();
        assert!(!text.contains("bypass_fair_deg"), "a zero fair is not written");
        assert_eq!(library::format_version_for(&d), library::PLAIN_FORMAT_VERSION);
        let old = library::read_design(&text, library::PLAIN_FORMAT_VERSION).unwrap();
        assert_eq!(old.shank.bypass_fair_deg, 0.0);
        let (a, b) = (crate::mesh::build(&d, &lib, p), crate::mesh::build(&old, &lib, p));
        assert!(a.mesh.vertices == b.mesh.vertices && a.mesh.faces == b.mesh.faces && a.mesh.normals == b.mesh.normals);
        let curated = crate::templates::settings::toi_et_moi();
        let again = library::read_design(&library::design_json(&curated).unwrap(), library::FORMAT_VERSION).unwrap();
        assert_eq!(again.shank.bypass_fair_deg, 0.0);
        let (a, b) = (crate::mesh::build(&curated, &lib, p), crate::mesh::build(&again, &lib, p));
        assert!(a.mesh.vertices == b.mesh.vertices && a.mesh.faces == b.mesh.faces, "the curated bypass rebuilds identically");

        d.shank.bypass_fair_deg = 4.0;
        assert_eq!(library::format_version_for(&d), library::FORMAT_VERSION);
        let text = library::design_json(&d).unwrap();
        assert!(read_design_refused(&text), "a released reader must refuse a faired bypass");
        let back = library::read_design(&text, library::FORMAT_VERSION).unwrap();
        assert_eq!(back.shank.bypass_fair_deg, 4.0);
        let f = crate::castability::analyze_field(&d, &lib, &d.draft, 256, 128);
        assert!(f.undercut_fraction() < 5e-4, "a faired bypass locks: {:.4}%", f.undercut_fraction() * 100.0);
        let out = crate::mesh::build(&d, &lib, p);
        assert!(out.report.validation.watertight && out.report.quality.degenerate_faces == 0);
    }

    /// A comfort dome on a sliding section keeps its apex on the parting
    /// plane. Centred on the section's own mid-plane it turned the bore's
    /// drafted flanks toward the wrong mould half: 46 ray-release
    /// obstructions up to 1.2 mm deep on Corvus at comfort 0.2, and on this
    /// band 36 on the bore, 0.90 mm deep. Now none.
    #[test]
    fn a_comfort_fit_on_a_sliding_bypass_arm_keeps_its_apex_on_the_parting_plane() {
        use crate::alpha::AlphaLibrary;
        let mut d = crate::RingDesign::default();
        d.profile.apply_style(ProfileStyle::LowDome);
        d.profile.width_mm = 6.0;
        d.profile.thickness_mm = 2.8;
        d.profile.comfort_fit_mm = 0.2;
        d.shank.kind = ShankKind::Bypass;
        d.shank.amount = 1.0;
        let ir = d.inner_radius_mm();
        let base = ir + d.profile.thickness_mm;

        // On an arm that rides off the plane, the bore is narrowest at z = 0
        // and widens monotonically away from it on both sides.
        let m = d.modulation_at(TOP_DEG - 40.0, ir, base);
        assert!(m.z_center_frac > 0.3, "{}", m.z_center_frac);
        let l = d.profile.sample_mod(ir, 96, &m);
        let bore: Vec<_> = l.pts.iter().filter(|p| !p.surface && (p.r - ir) < d.profile.comfort_fit_mm + 1e-9).collect();
        let apex = bore.iter().min_by(|a, b| a.r.total_cmp(&b.r)).unwrap();
        assert!((apex.r - ir).abs() < 1e-3, "the dome's apex left the bore radius: {:.4}", apex.r - ir);
        for w in bore.windows(2) {
            let (a, b) = (w[0], w[1]);
            let away = if a.z.abs() > b.z.abs() { a.r >= b.r - 1e-12 } else { b.r >= a.r - 1e-12 };
            assert!(away || a.z.signum() != b.z.signum(), "the bore narrows away from the plane at z {:.3}", a.z);
        }

        let lib = AlphaLibrary::builtin();
        let out = crate::mesh::build(&d, &lib, crate::BuildParams { theta_steps: 256, profile_steps: 96, ..Default::default() });
        assert!(out.report.validation.watertight);
        let setup = crate::manufacturing::Setup { auto_parting: false, parting_mm: 0.0, sample_pitch_mm: 0.1, ..Default::default() };
        let rel = crate::manufacturing::release::analyze(&out.mesh, &setup).unwrap();
        // The bore's obstructions: those within the comfort band of the finger.
        let on_bore = |o: &&crate::manufacturing::release::Obstruction| o.world[0].hypot(o.world[1]) < ir + d.profile.comfort_fit_mm + 0.15;
        let bore_hits: Vec<_> = rel.obstructions.iter().filter(on_bore).collect();
        let deepest = bore_hits.iter().map(|o| o.depth_mm).fold(0.0, f64::max);
        assert!(bore_hits.is_empty(), "{} bore obstructions, deepest {deepest:.3} mm", bore_hits.len());
        // What remains is the crest row standing a hair off z = 0 — one
        // 0.024 mm sample at the crest, there before the change and not the
        // bore's.
        assert!(rel.obstructions.iter().all(|o| o.samples == 1 && o.depth_mm < 0.05), "{:?}", rel.obstructions);
        assert_eq!(rel.unresolved_rays, 0);
        let f = crate::castability::analyze_field(&d, &lib, &d.draft, 256, 128);
        assert!(f.undercut_fraction() < 5e-4, "{:.4}%", f.undercut_fraction() * 100.0);
    }

    fn read_design_refused(text: &str) -> bool {
        crate::library::read_design(text, crate::library::PLAIN_FORMAT_VERSION).is_err()
    }

    /// The split's channel is real, and it costs nothing: the groove's floor
    /// faces along the pull and its walls stand radial, so the whole ring
    /// still fields clean.
    #[test]
    fn a_split_shank_grooves_its_side_faces_and_still_releases() {
        use crate::alpha::AlphaLibrary;
        let mut d = crate::RingDesign::default();
        d.profile.apply_style(ProfileStyle::Flat);
        d.profile.width_mm = 7.0;
        d.shank.kind = ShankKind::Split;
        d.shank.amount = 0.8;

        // The section at the top carries an inward excursion on both walls.
        let ir = d.inner_radius_mm();
        let base = ir + d.profile.thickness_mm;
        let m = d.modulation_at(TOP_DEG, ir, base);
        assert!(m.side_groove_mm > 0.8, "no groove at the top: {}", m.side_groove_mm);
        let l = d.profile.sample_mod(ir, 256, &m);
        let (mut z_min_at_mid_r, mut z_edge) = (f64::MAX, f64::MAX);
        for p in l.pts.iter().filter(|p| p.surface && p.z < 0.0) {
            let t = (p.r - ir) / d.profile.thickness_mm;
            if (0.4..0.6).contains(&t) {
                z_min_at_mid_r = z_min_at_mid_r.min(p.z.abs());
            }
            if t < 0.1 {
                z_edge = z_edge.min(p.z.abs());
            }
        }
        // Mid-wall sits measurably inboard of the wall's own base reach.
        assert!(
            z_min_at_mid_r < z_edge + 0.5,
            "no channel: mid-wall |z| {z_min_at_mid_r:.2} vs edge {z_edge:.2}"
        );

        // Off the arc the section is the plain band again.
        let m_back = d.modulation_at(TOP_DEG + 180.0, ir, base);
        assert_eq!(m_back.side_groove_mm, 0.0);
        assert!((m_back.width_scale - 1.0).abs() < 1e-9);

        // And the whole thing fields castable — the groove is side-face relief.
        let lib = AlphaLibrary::builtin();
        let f = crate::castability::analyze_field(&d, &lib, &d.draft, 192, 128);
        assert_eq!(
            f.undercut_area_mm2, 0.0,
            "split shank undercuts: {:.4} mm2 worst {:.1}",
            f.undercut_area_mm2, f.worst_draft_deg
        );
    }

    #[test]
    fn the_signet_table_is_a_true_plane() {
        let mut p = BandProfile::default();
        p.apply_style(ProfileStyle::Flat);
        p.width_mm = 12.0;
        p.thickness_mm = 2.6;
        let sh = signet_shank();
        // The table faces +Y at the top of the ring, so a plane is a constant y.
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for i in 0..=720 {
            let theta = TOP_DEG - 40.0 + 80.0 * i as f64 / 720.0;
            let a = sh.head_at(theta, BORE_R, CREST_R, &band());
            // The middle of the plate: the last stretch of the face carries
            // the rim's own rounding, like the reference's plate edge.
            if a.on_head < 1.0 || a.x.abs() > 0.85 {
                continue;
            }
            let m = sh.modulation(theta, BORE_R, CREST_R, &band());
            let l = p.sample_mod(BORE_R, 256, &m);
            let y = l.crest_radius_mm * theta.to_radians().sin();
            lo = lo.min(y);
            hi = hi.max(y);
        }
        assert!(hi > lo, "no samples landed on the table");
        assert!(hi - lo < 0.02, "the table is {:.4} mm out of flat; a graver needs a true \
             surface", hi - lo);
    }

    /// The crest leaves the table's rim **already falling**, and the band's
    /// width never stops on its way to the shank.
    ///
    /// A rim is an edge, and the flank under it is a fillet running out flat —
    /// so the fall is steep first and eases in, which is the opposite of a
    /// Hermite. Measured off `BlankSignet.obj` against the Hermite this
    /// replaced:
    ///
    /// | past the rim | 3 deg | 13 deg | 23 deg |
    /// | --- | --- | --- | --- |
    /// | reference | 0.85 | 0.39 | 0.14 |
    /// | Hermite | 0.97 | 0.66 | 0.23 |
    ///
    /// Starting flat put a shelf at exactly the place the eye goes: with a
    /// plain ramp off the end of the face the band's edge went from diving at
    /// 0.50 mm per degree to 0.003 in one step, a lip standing 2.9 mm proud.
    #[test]
    fn the_shoulder_leaves_the_rim_already_falling() {
        let hd = SignetHead::default();
        let edge = (hd.length_mm * 0.5 / (CREST_R + hd.rise_mm)).atan().to_degrees();

        let sh = signet_shank();
        let h = |past: f64| sh.head_at(TOP_DEG + edge + past, BORE_R, CREST_R, &band()).on_head;
        let tenth = h(hd.shoulder_deg * 0.1);
        println!("{:.3} of the crest left a tenth of the way down the shoulder", tenth);
        assert!(
            tenth < 0.85,
            "the crest is still {tenth:.3} up a tenth of the way past the rim — it leaves flat, \
             which is a shelf"
        );
        assert!(h(hd.shoulder_deg * 0.95) < 0.02, "the crest does not ease into the shank");

        // And past the face the width goes on narrowing without a flat spot.
        // Only past it: a rectangle's outline really is straight-sided over the
        // face, and holding the band at full width there is the shape, not a
        // shelf.
        for &o in SignetOutline::ALL {
            let sh = ShankStyle {
                head: SignetHead { outline: o, ..SignetHead::default() },
                ..signet_shank()
            };
            let at = |d: f64| sh.signet_width_frac(TOP_DEG + d, BORE_R, CREST_R, &band());
            let mut d = edge;
            let arc = hd.swell_arc_deg(edge);
            while d < arc - 4.0 {
                let fall = at(d) - at(d + 1.0);
                assert!(
                    fall > 1e-4,
                    "{o:?} stops narrowing at {d:.1} deg, which is a shelf: {fall:.5} per degree"
                );
                d += 0.5;
            }
        }

        // Past the swell the band is the shank strip alone, exactly — the
        // fillet has to close there or the whole back of the ring gains width
        // it was never asked for.
        let sh = signet_shank();
        let past = hd.swell_arc_deg(edge) + 6.0;
        let a = sh.head_at(TOP_DEG + past, BORE_R, CREST_R, &band());
        let strip = sh.signet_shank_frac(TOP_DEG + past);
        assert_eq!(a.on_head, 0.0, "the crest never lands");
        assert_eq!(a.reach, (-strip, strip), "the swell never lands on the shank");
        assert!(
            (sh.signet_width_frac(TOP_DEG + past, BORE_R, CREST_R, &band()) - strip).abs() < 1e-9,
            "the band is not the bare shank past the swell"
        );
    }

    /// Seen from the side, a signet reads as tapering because the **swell** in
    /// front of the shank is long, not because the shank itself tapers.
    ///
    /// Measured on `BlankSignet.obj`: its shank varies by 1% over the 215
    /// degrees behind the head, while the swell takes 75 degrees to come down.
    /// Tapering the strip as well was a wrong turn — this pins it flat.
    #[test]
    fn the_shank_is_flat() {
        let sh = signet_shank();
        let at = |d: f64| sh.signet_width_frac(TOP_DEG + d, BORE_R, CREST_R, &band());
        let shank = at(180.0);
        for d in [90.0, 120.0, 150.0, 180.0, 210.0, 270.0] {
            assert!(
                (at(d) - shank).abs() < 1e-9,
                "the shank is not flat: {:.4} at {d} deg against {shank:.4}",
                at(d)
            );
        }
    }

    /// The silhouette against a real signet, measured off `BlankSignet.obj` —
    /// a 14.7 mm round face on a 20 mm bore, 7 mm shank, 1.75 mm thick, its
    /// table 0.265 mm proud and its body 16.0 mm across.
    ///
    /// Both columns, because they are two different curves and getting one
    /// right is not getting the head right. The **width** comes down over 75
    /// degrees; the **crest** follows the table plane out to the face's edge at
    /// 31.6, peaks at the table's corner, and is on the shank by 75. Those are
    /// [`HEAD_SWELL_DEG`] and [`HEAD_SHOULDER_DEG`], and this is where they
    /// come from.
    ///
    /// It closed a real gap. When the band's silhouette *was* the face outline,
    /// the swell was half gone by 22 degrees and over by 28 against the
    /// reference's 37 and 75 — worst error 0.63 of the drop. It is 0.04 now.
    #[test]
    fn the_swell_matches_a_real_signet() {
        // Degrees off the top, width as a fraction of the head, crest radius mm.
        const REF: [(f64, f64, f64); 19] = [
            (0., 1.000, 11.93), (5., 0.987, 12.01), (10., 0.965, 12.13),
            (15., 0.903, 12.47), (20., 0.846, 12.76), (25., 0.742, 13.36),
            (30., 0.654, 13.88), (35., 0.522, 13.54), (40., 0.441, 13.08),
            (45., 0.309, 12.51), (50., 0.234, 12.26), (55., 0.149, 11.97),
            (60., 0.105, 11.84), (65., 0.061, 11.73), (70., 0.042, 11.68),
            (75., 0.021, 11.65), (80., 0.011, 11.65), (85., 0.003, 11.67),
            (90., 0.002, 11.67),
        ];
        let inner_r = 9.905;
        let crest_r = inner_r + 1.75;
        let sh = ShankStyle {
            kind: ShankKind::Signet,
            amount: (1.0 - 7.0 / 16.0) / (1.0 - SIGNET_MIN_SHANK_FRAC),
            waves: 1,
            extra_heads: Vec::new(),
            keys: Vec::new(),
            custom_outlines: Vec::new(),
            bypass_fair_deg: 0.0,
            head: SignetHead {
                outline: SignetOutline::Round,
                length_mm: 14.7,
                rise_mm: 0.265,
                ..SignetHead::default()
            },
        };
        let raw = |d: f64| sh.signet_width_frac(TOP_DEG + d, inner_r, crest_r, &band());
        let (head, shank) = (raw(0.0), raw(180.0));
        // Both normalized to their own head and shank, so what is compared is
        // the shape of the curve and not two rings' proportions.
        let w = |d: f64| (raw(d) - shank) / (head - shank);
        let r = |d: f64| sh.head_at(TOP_DEG + d, inner_r, crest_r, &band()).outer_r;
        let (peak, base) = (13.88, 11.65);
        let h = |d: f64| (r(d) - crest_r) / (peak - crest_r);

        let (mut worst_w, mut worst_h) = (0.0f64, 0.0f64);
        println!(" deg   width          crest");
        for (d, want_w, want_r) in REF {
            let want_h = (want_r - base) / (peak - base);
            println!(
                "{d:4.0}  {want_w:.3} {:.3} {:+.3}   {want_h:.3} {:.3} {:+.3}",
                w(d),
                w(d) - want_w,
                h(d),
                h(d) - want_h
            );
            worst_w = worst_w.max((w(d) - want_w).abs());
            worst_h = worst_h.max((h(d) - want_h).abs());
        }
        println!("worst: width {worst_w:.4}, crest {worst_h:.4}");
        assert!(worst_w < 0.06, "the swell is {worst_w:.4} off the reference");
        assert!(worst_h < 0.12, "the shoulder is {worst_h:.4} off the reference");

        let half_way = (1..=180).map(|i| i as f64).find(|&d| w(d) <= 0.5).unwrap();
        let landed = (1..=180).map(|i| i as f64).find(|&d| w(d) <= 1e-3).unwrap();
        println!("half gone by {half_way} deg (ref 37), on the shank by {landed} deg (ref 75)");
        assert!((half_way - 37.0).abs() < 5.0, "half gone by {half_way} deg, not 37");
        assert!((landed - 75.0).abs() < 6.0, "on the shank by {landed} deg, not 75");

        // Monotone all the way down, with no step.
        let mut last = f64::MAX;
        for i in 0..=180 {
            let at = raw(i as f64);
            assert!(at <= last + 1e-12, "the swell grows again at {i} deg");
            last = at;
        }
    }

    /// A head saved before the swell existed loads with one, rather than with a
    /// zero that would collapse the band to its shank the moment the face ends.
    #[test]
    fn an_older_head_gains_the_swell_it_was_saved_without() {
        let json = r#"{"outline":"Heart","theta_deg":90.0,"length_mm":12.0,
            "rise_mm":0.8,"shoulder_deg":34.0,"table_flat":1.0}"#;
        let head: SignetHead = serde_json::from_str(json).unwrap();
        assert_eq!(head.swell_deg, None);
        assert_eq!(head.body_fair, HEAD_BODY_FAIR);
        assert_eq!(head.outline, SignetOutline::Heart);
    }

    /// The band's silhouette runs from head to shank without a crease.
    ///
    /// A crease is a step in **curvature**, not in slope — a surface can be C¹
    /// and still catch the light in a line. Worst curvature of the bore's reach
    /// per degree squared, with the body extruded from the face against faired
    /// off it:
    ///
    /// | | heart | hexagon | rectangle | oval |
    /// | --- | --- | --- | --- | --- |
    /// | extruded | 2.67 | 2.44 | 0.0071 | 0.0043 |
    /// | faired | 0.0091 | 0.0154 | 0.0070 | 0.0010 |
    ///
    /// The shapes with a concavity or a corner in plan are the ones that had a
    /// crease, and they are the ones the fairing is for. What is left on a heart
    /// is its own curvature, not a join.
    #[test]
    fn the_head_runs_to_the_shank_without_a_crease() {
        // Against the extruded body rather than a remembered number, so the
        // comparison stays honest if the head's proportions ever move.
        let worst_of = |o: SignetOutline, fair: f64| {
            let sh = ShankStyle {
                head: SignetHead { outline: o, body_fair: fair, ..SignetHead::default() },
                ..signet_shank()
            };
            let reach = |t: f64| sh.head_at(TOP_DEG + t, BORE_R, CREST_R, &band()).reach;
            const H: f64 = 0.02;
            let (mut worst, mut at) = (0.0f64, 0.0);
            let mut t = H;
            while t < 90.0 {
                let (a, b, c) = (reach(t - H), reach(t), reach(t + H));
                for pick in [|s: (f64, f64)| s.0, |s: (f64, f64)| s.1] {
                    let k = (pick(c) - 2.0 * pick(b) + pick(a)) / (H * H);
                    if k.abs() > worst {
                        (worst, at) = (k.abs(), t);
                    }
                }
                t += H;
            }
            (worst, at)
        };

        println!("worst curvature of the bore's reach, per degree squared:");
        for &o in SignetOutline::ALL {
            let (extruded, _) = worst_of(o, 0.0);
            let (faired, at) = worst_of(o, 1.0);
            println!(
                "  {:<10} extruded {extruded:.4}   faired {faired:.4} at {at:.2} deg",
                o.label()
            );
            // Where the outline has something to fair — a hexagon's plan corner,
            // a heart's dimple — the body has to take most of it out. Below
            // about 0.005 the two are the same head and the difference is the
            // tip rounding, so there is nothing to compare.
            if extruded > 0.02 {
                assert!(
                    faired < extruded * 0.5,
                    "{o:?}: fairing the body left {faired:.4} of an extruded {extruded:.4}"
                );
            }
            // What is left below this is the outline's own plan curvature: an
            // oval reads 0.001 and a hexagon 0.015, because a hexagonal head is
            // meant to show the corner where its flat side meets its slanted
            // one. The body fillets that corner rather than passing it through.
            assert!(
                faired < 0.02,
                "{o:?} kinks at {faired:.4} per degree squared, {at:.2} deg off the top"
            );
        }
    }

    /// The table never reaches past the body it is cut into.
    ///
    /// Which is the head's flank being drafted rather than leaning back over the
    /// mould half it sits in — the same undercut `castability` would find, said
    /// where it can be said for certain instead of sampled off a mesh.
    #[test]
    fn the_table_stays_inside_the_body() {
        for &o in SignetOutline::ALL {
            let sh = ShankStyle {
                head: SignetHead { outline: o, ..SignetHead::default() },
                ..signet_shank()
            };
            for i in 0..=3600 {
                let t = i as f64 * 0.1;
                let a = sh.head_at(TOP_DEG + t, BORE_R, CREST_R, &band());
                assert!(
                    a.face.0 >= a.reach.0 - 1e-12 && a.face.1 <= a.reach.1 + 1e-12,
                    "{o:?} at {t:.1} deg: table {:?} reaches past body {:?}",
                    a.face,
                    a.reach
                );
            }
        }
    }

    /// An upright face reaches further to its top than to its point, so the
    /// band has to move along the finger to carry it. A swept section is
    /// centred on its own mid-plane unless something moves it.
    #[test]
    fn an_upright_face_moves_the_band_off_its_mid_plane() {
        let mut p = BandProfile::default();
        p.apply_style(ProfileStyle::Flat);
        p.width_mm = 12.0;
        let sh = ShankStyle {
            head: SignetHead { outline: SignetOutline::Shield, ..SignetHead::default() },
            ..signet_shank()
        };
        let centre = |t: f64| {
            let m = sh.modulation(t, BORE_R, CREST_R, &band());
            let l = p.sample_mod(BORE_R, 256, &m);
            let (lo, hi) = l.z_range();
            (lo + hi) * 0.5
        };
        // Read over the whole head rather than at one angle. The swell is
        // centred and the face is not, so how far off the band sits depends on
        // which of the two is carrying it there.
        let pick = |f: &dyn Fn(f64) -> f64| {
            (0..=200).map(|i| f(TOP_DEG + i as f64 * 0.2)).fold(0.0f64, |a, c| {
                if c.abs() > a.abs() { c } else { a }
            })
        };
        let back = centre(TOP_DEG + 180.0);
        assert!(back.abs() < 1e-9, "the plain shank is off centre by {back:.4} mm");
        let worst = pick(&centre);
        assert!(
            worst.abs() > 0.25,
            "a shield sits centred to within {worst:.4} mm all the way round, so it has no \
             point and no top"
        );

        // The **table** carries more of it than the band does, and has to: the
        // body under it is faired, so it is nearer symmetric than the face it
        // holds. Measured on a shield, 0.29 mm at the bore against 0.47 at the
        // crest.
        let table = |t: f64| {
            let a = sh.head_at(t, BORE_R, CREST_R, &band());
            (a.face.0 + a.face.1) * 0.5 * p.width_mm * 0.5
        };
        let crest = pick(&table);
        assert!(
            crest.abs() > worst.abs() * 1.3,
            "the table is off centre by {crest:.4} mm against the band's {worst:.4} — the body \
             is carrying the face's own shape rather than a faired one"
        );
        assert!(
            (centre(TOP_DEG + 20.0) - centre(TOP_DEG - 20.0)).abs() < 1e-9,
            "the shield is lopsided round the ring"
        );

        // A symmetric face does not move it, and neither does any other style.
        for o in [SignetOutline::Oval, SignetOutline::Cushion, SignetOutline::Hexagon] {
            let sym = ShankStyle {
                head: SignetHead { outline: o, ..SignetHead::default() },
                ..signet_shank()
            };
            let m = sym.modulation(TOP_DEG, BORE_R, CREST_R, &band());
            assert!(m.z_center_frac.abs() < 1e-9, "{o:?} moved the band: {}", m.z_center_frac);
        }
        // Signet, Wave, Twist and Bypass are the kinds whose whole point is
        // moving the section along the finger; everything else must stay
        // centred.
        for &kind in ShankKind::ALL {
            let s = ShankStyle { kind, amount: 1.0, ..Default::default() };
            let m = s.modulation(TOP_DEG + 40.0, BORE_R, CREST_R, &band());
            assert!(
                matches!(kind, ShankKind::Signet | ShankKind::Wave | ShankKind::Twist | ShankKind::Bypass)
                    || m.z_center_frac == 0.0,
                "{kind:?} moved the band off centre"
            );
        }
    }

    /// Stations are rarely evenly spaced, and uniform-parameter Catmull-Rom
    /// does not care — it estimates every tangent as `(v2 - v0) / 2`. On the
    /// 20/90/160/270 layout a halo shank wants, that overshot a largest key
    /// of 1.00 to 1.26 and drove the far side into the 0.30 clamp floor;
    /// the clamp turned the overshoot into a step, and a step in width
    /// between neighbouring slices sweeps a radial wall down the band. It
    /// was plainly visible as a sheet across the ring, which is how it was
    /// found.
    #[test]
    fn unevenly_spaced_keyframes_do_not_overshoot_their_own_stations() {
        let mut d = crate::RingDesign::default();
        d.profile.apply_style(crate::ProfileStyle::LowDome);
        d.profile.width_mm = 11.0;
        d.profile.thickness_mm = 3.2;
        d.shank.kind = ShankKind::Keyframes;
        d.shank.amount = 1.0;
        let w = [1.0, 0.72, 0.42, 0.72];
        d.shank.keys = vec![
            ShankKey { theta_deg: TOP_DEG, width_scale: w[0], thickness_scale: 1.0, crown_scale: 1.0 },
            ShankKey { theta_deg: TOP_DEG + 70.0, width_scale: w[1], thickness_scale: 0.92, crown_scale: 1.0 },
            ShankKey { theta_deg: TOP_DEG + 180.0, width_scale: w[2], thickness_scale: 0.82, crown_scale: 1.0 },
            ShankKey { theta_deg: TOP_DEG + 290.0, width_scale: w[3], thickness_scale: 0.92, crown_scale: 1.0 },
        ];
        let ir = d.inner_radius_mm();
        let cr = ir + d.profile.thickness_mm;
        let at = |t: f64| d.shank.modulation(t, ir, cr, &d.profile).width_scale;

        let (lo, hi) = (0.42, 1.0);
        let mut worst_hi = 0.0f64;
        let mut worst_step = 0.0f64;
        let mut prev = at(0.0);
        for i in 1..=3600 {
            let t = i as f64 * 0.1;
            let v = at(t);
            worst_hi = worst_hi.max(v);
            worst_step = worst_step.max((v - prev).abs());
            assert!(v >= lo - 0.02, "under its own stations at {t}: {v}");
            prev = v;
        }
        assert!(worst_hi <= hi + 0.02, "overshoots its own stations: {worst_hi:.3}");
        // Continuity is the property the sail broke: no step anywhere.
        assert!(worst_step < 0.01, "a step of {worst_step:.4} per 0.1 deg is a wall");

        // Still exact at every authored station.
        for (k, want) in d.shank.keys.iter().zip(w) {
            let got = at(k.theta_deg);
            assert!((got - want).abs() < 1e-9, "knot {:.0}: {got} vs {want}", k.theta_deg);
        }

        // And the band it sweeps is clean.
        let lib = crate::alpha::AlphaLibrary::builtin();
        let v = crate::castability::analyze_field(&d, &lib, &d.draft, 256, 128);
        assert!(
            v.undercut_fraction() < 1e-4,
            "a keyframed shank locks: {:.4}%",
            v.undercut_fraction() * 100.0
        );
    }

    #[test]
    fn keyframes_interpolate_periodically_and_still_release() {
        use crate::alpha::AlphaLibrary;
        let mut d = crate::RingDesign::default();
        d.shank.kind = ShankKind::Keyframes;
        d.shank.amount = 1.0;
        d.shank.keys = vec![
            ShankKey { theta_deg: TOP_DEG, width_scale: 1.5, thickness_scale: 1.3, crown_scale: 1.0 },
            ShankKey { theta_deg: TOP_DEG + 120.0, width_scale: 0.8, thickness_scale: 0.9, crown_scale: 1.2 },
            ShankKey { theta_deg: TOP_DEG + 240.0, width_scale: 0.8, thickness_scale: 0.9, crown_scale: 0.6 },
        ];
        let ir = d.inner_radius_mm();
        let cr = ir + d.profile.thickness_mm;

        // Authored stations are hit exactly (a knot on the curve).
        let m = d.shank.modulation(TOP_DEG, ir, cr, &d.profile);
        assert!((m.width_scale - 1.5).abs() < 1e-9, "{}", m.width_scale);

        // Continuous across the 0/360 joint: value and slope agree.
        let a = d.shank.modulation(0.05, ir, cr, &d.profile).width_scale;
        let b = d.shank.modulation(359.95, ir, cr, &d.profile).width_scale;
        assert!((a - b).abs() < 2e-3, "joint tears: {a} vs {b}");
        let da = d.shank.modulation(0.55, ir, cr, &d.profile).width_scale - a;
        let db = b - d.shank.modulation(359.45, ir, cr, &d.profile).width_scale;
        assert!((da - db).abs() < 2e-3, "joint kinks: {da} vs {db}");

        // `amount` at zero is the plain band.
        d.shank.amount = 0.0;
        let m0 = d.shank.modulation(TOP_DEG, ir, cr, &d.profile);
        assert!((m0.width_scale - 1.0).abs() < 1e-9);
        d.shank.amount = 1.0;

        // And an authored band still pulls from the sand.
        let lib = AlphaLibrary::builtin();
        let out = crate::mesh::build(
            &d,
            &lib,
            crate::BuildParams { theta_steps: 192, profile_steps: 96, ..Default::default() },
        );
        assert!(out.report.validation.watertight);
        let field = crate::castability::analyze_field(&d, &lib, &d.draft, 160, 96);
        assert_ne!(
            field.verdict,
            crate::castability::Verdict::NotCastable,
            "{:?}",
            field.notes
        );
    }

    /// A head has to be able to sit anywhere round the ring, including across
    /// the 0/360 joint, without the silhouette tearing.
    #[test]
    fn a_head_at_the_joint_stays_whole() {
        let sh = ShankStyle {
            head: SignetHead { theta_deg: 0.0, ..SignetHead::default() },
            ..signet_shank()
        };
        let w = |t: f64| sh.signet_width_frac(t, BORE_R, CREST_R, &band());
        assert!((w(0.0) - 1.0).abs() < 1e-9, "the head is not full width at its centre");
        for d in [2.0, 6.0, 12.0, 20.0] {
            let (a, b) = (w(d), w(360.0 - d));
            assert!((a - b).abs() < 1e-9, "torn at the joint {d} deg out: {a} vs {b}");
        }
        assert!(w(180.0) < 0.30, "the shank did not narrow opposite the head");
    }

    #[test]
    fn shank_thickness_scale_keeps_the_crown_proportional() {
        let mut p = BandProfile::default();
        p.apply_style(ProfileStyle::HalfRound);
        p.edge_round_mm = 0.0;
        p.side_draft_deg = 0.0;
        p.comfort_fit_mm = 0.0;
        let inner_r = 8.65;
        let m = ShankMod { thickness_scale: 0.5, ..ShankMod::identity() };
        let l = p.sample_mod(inner_r, 256, &m);

        let hwo = p.width_mm * 0.5;
        let probe_z = hwo * 0.95;
        let near = l
            .pts
            .iter()
            .filter(|q| q.surface)
            .min_by(|a, b| (a.z - probe_z).abs().total_cmp(&(b.z - probe_z).abs()))
            .unwrap();

        // thickness 1.0 and crown 0.8 give this drop; a crown scaled twice
        // would leave the band roughly 0.27 mm fatter here.
        let expected = inner_r + 1.0 - 0.8 * p.drop(0.95);
        assert!(
            (near.r - expected).abs() < 0.06,
            "edge radius {} not {expected}: crown was not scaled once",
            near.r
        );
    }

    #[test]
    fn comfort_fit_bore_is_narrowest_at_the_centre() {
        let mut p = BandProfile::default();
        p.comfort_fit_mm = 0.4;
        let l = p.sample(8.65, 192);
        let bore: Vec<&ProfileSample> = l.pts.iter().filter(|p| !p.surface).collect();
        let centre = bore.iter().min_by(|a, b| a.z.abs().total_cmp(&b.z.abs())).unwrap();
        let edge = bore.iter().max_by(|a, b| a.z.abs().total_cmp(&b.z.abs())).unwrap();
        assert!(centre.r < edge.r, "comfort fit bore is inverted");
        assert!((centre.r - 8.65).abs() < 0.02, "size is not measured at the contact band");
    }

    #[test]
    fn sample_is_clamped_at_both_ends_so_a_design_file_cannot_explode_it() {
        let p = BandProfile::default();
        // A design JSON can carry any usize here; mesh::build clamps to the
        // same range, so the swept grid stays aligned with what comes back.
        assert_eq!(p.sample(8.65, 4_000_000).len(), MAX_PROFILE_STEPS);
        assert_eq!(p.sample(8.65, 0).len(), MIN_PROFILE_STEPS);
        assert_eq!(p.sample(8.65, 192).len(), 192);
    }

    // --- Flange ------------------------------------------------------------

    const BORE: f64 = 8.65;

    /// Twice the area enclosed by the loop; positive when it is wound CCW.
    fn shoelace(l: &ProfileLoop) -> f64 {
        let n = l.len();
        (0..n)
            .map(|i| {
                let (a, b) = (l.pts[i], l.pts[(i + 1) % n]);
                a.r * b.z - b.r * a.z
            })
            .sum()
    }

    /// Shortest step between neighbouring vertices, mm.
    fn min_step(l: &ProfileLoop) -> f64 {
        let n = l.len();
        (0..n)
            .map(|i| {
                let (a, b) = (l.pts[i], l.pts[(i + 1) % n]);
                (a.r - b.r).hypot(a.z - b.z)
            })
            .fold(f64::MAX, f64::min)
    }

    /// The axial band a flange occupies on a profile with no side draft.
    fn flange_band(p: &BandProfile) -> (f64, f64) {
        let hw = p.width_mm * 0.5;
        let t = p.flange.thickness_mm;
        let z_lo = (-hw + 2.0 * hw * p.flange.v_pos - 0.5 * t).clamp(-hw, hw - t);
        (z_lo, z_lo + t)
    }

    fn flanged(style: ProfileStyle, v_pos: f64) -> BandProfile {
        let mut p = BandProfile::default();
        p.apply_style(style);
        p.flange = Flange { enabled: true, v_pos, ..Flange::default() };
        p
    }

    #[test]
    fn every_style_takes_a_flange_at_any_position() {
        for &style in ProfileStyle::ALL {
            // crest_bias -0.5 puts the crest at v 0.25.
            for v in [0.0, 0.25, 0.5, 1.0] {
                let mut p = flanged(style, v);
                p.crest_bias = -0.5;
                let l = p.sample(BORE, 192);
                let tag = format!("{style:?} with a flange at v {v}");
                assert_eq!(l.len(), 192, "{tag}");
                assert!(
                    l.pts.iter().all(|q| q.r.is_finite() && q.z.is_finite() && q.nr.is_finite()),
                    "{tag}: loop is not finite"
                );
                assert!(shoelace(&l) > 0.0, "{tag}: loop is wound clockwise");
                assert!(min_step(&l) > 1e-9, "{tag}: loop doubles back on a vertex");

                let n = l.len();
                let flags: Vec<bool> =
                    (0..n).map(|k| l.pts[(l.surface_start + k) % n].surface).collect();
                let first_bore = flags.iter().position(|f| !f).unwrap();
                assert!(flags[first_bore..].iter().all(|f| !f), "{tag}: surface span is split");
            }
        }
    }

    #[test]
    fn the_crest_sits_on_the_flange() {
        for &style in ProfileStyle::ALL {
            for v in [0.0, 0.3, 0.5, 1.0] {
                let mut p = flanged(style, v);
                p.side_draft_deg = 0.0;
                let mut plain = p;
                plain.flange.enabled = false;
                let tag = format!("{style:?} with a flange at v {v}");

                let l = p.sample(BORE, 256);
                assert!(
                    l.crest_radius_mm > plain.sample(BORE, 256).crest_radius_mm + 0.1,
                    "{tag}: the rim is not the widest silhouette"
                );

                let (z_lo, z_hi) = flange_band(&p);
                for q in l.pts.iter().filter(|q| q.r >= l.crest_radius_mm - 1e-9) {
                    assert!(
                        q.z >= z_lo - 1e-6 && q.z <= z_hi + 1e-6,
                        "{tag}: crest at z {} is outside the flange band {z_lo}..{z_hi}",
                        q.z
                    );
                }
                let at_crest_v = l
                    .pts
                    .iter()
                    .find(|q| q.surface && (q.v_mm - l.crest_v_mm).abs() < 1e-9)
                    .unwrap();
                assert!(
                    (at_crest_v.r - l.crest_radius_mm).abs() < 1e-9,
                    "{tag}: crest_v_mm addresses r {} not the crest",
                    at_crest_v.r
                );
            }
        }
    }

    #[test]
    fn an_edge_flange_widens_the_side_face_into_one_flat_run() {
        let mut p = BandProfile::default();
        p.side_draft_deg = 0.0;
        p.comfort_fit_mm = 0.0;
        p.flange = Flange { enabled: true, v_pos: 0.0, ..Flange::default() };
        let l = p.sample(BORE, 256);

        let z_edge = -p.width_mm * 0.5;
        let run: Vec<&ProfileSample> = l
            .pts
            .iter()
            .filter(|q| q.surface && (q.z - z_edge).abs() < 1e-6)
            .collect();
        assert!(run.len() > 8, "the edge face carries only {} vertices", run.len());

        let lo = run.iter().map(|q| q.r).fold(f64::MAX, f64::min);
        let hi = run.iter().map(|q| q.r).fold(f64::MIN, f64::max);
        assert!(
            (lo - BORE).abs() < 1e-6,
            "the flat run starts at r {lo}, clear of the bore corner"
        );
        assert!(
            hi - lo >= p.edge_thickness_mm() + p.flange.extent_mm - 1e-6,
            "the flat run spans only {:.2} mm",
            hi - lo
        );
        let axial = run.iter().filter(|q| q.nz < -0.99).count();
        assert!(axial >= run.len() - 2, "only {axial} of {} vertices face -Z", run.len());
    }

    #[test]
    fn absurd_flange_dimensions_cannot_break_the_loop() {
        let mut p = BandProfile::default();
        for f in [
            Flange { enabled: true, v_pos: 0.5, extent_mm: 1e6, thickness_mm: 1e6, edge_round_mm: 1e6 },
            Flange { enabled: true, v_pos: -9.0, extent_mm: -9.0, thickness_mm: -9.0, edge_round_mm: -9.0 },
            Flange { enabled: true, v_pos: 0.35, extent_mm: 0.0, thickness_mm: 0.0, edge_round_mm: 0.0 },
        ] {
            p.flange = f;
            let l = p.sample(BORE, 192);
            assert_eq!(l.len(), 192, "{f:?}");
            assert!(shoelace(&l) > 0.0, "{f:?}: loop is wound clockwise");
            let (z0, z1) = l.z_range();
            let hw = p.width_mm * 0.5;
            assert!(z0 >= -hw - 1e-9 && z1 <= hw + 1e-9, "{f:?}: flange grew the band to {z0}..{z1}");
            assert!(
                l.crest_radius_mm > BORE && l.crest_radius_mm <= BORE + p.thickness_mm + p.width_mm + 1e-9,
                "{f:?}: rim reached r {}",
                l.crest_radius_mm
            );
        }
    }

    /// Mesh a default band carrying a flange and analyse it for draft.
    fn flanged_report(v_pos: f64) -> (crate::CastReport, bool) {
        let mut d = crate::RingDesign::default();
        d.profile.flange = Flange { enabled: true, v_pos, ..Flange::default() };
        let out = crate::mesh::build(
            &d,
            &crate::AlphaLibrary::builtin(),
            crate::BuildParams { theta_steps: 128, profile_steps: 96, min_wall_mm: crate::mesh::MIN_WALL_MM, adaptive: true, refine: None, soften_mm: 0.0 },
        );
        let report = crate::castability::analyze(
            &out.mesh,
            &crate::DraftSettings::default(),
            d.inner_radius_mm(),
        );
        (report, out.report.validation.watertight)
    }

    /// Deepest re-entrancy of the swept outer surface under a ±Z pull, mm.
    ///
    /// For a body of revolution the cope lifts cleanly only where `r` never
    /// grows with `z` above the parting plane, and symmetrically below it. The
    /// worst such growth, minimized over parting heights, is the undercut depth.
    fn analytic_undercut_depth(p: &BandProfile, inner_r: f64) -> (f64, f64) {
        let l = p.sample(inner_r, 1024);
        let mut outer: Vec<(f64, f64)> =
            l.pts.iter().filter(|s| s.surface).map(|s| (s.z, s.r)).collect();
        outer.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (z_lo, z_hi) = (outer[0].0, outer[outer.len() - 1].0);
        let mut best = f64::MAX;
        let mut best_z = 0.0;
        for i in 0..=2048 {
            let zp = z_lo + (z_hi - z_lo) * i as f64 / 2048.0;
            let mut worst = 0.0f64;
            // Above the plane: r must never climb as z rises.
            let mut lowest = f64::MAX;
            for &(_, r) in outer.iter().filter(|(z, _)| *z >= zp) {
                lowest = lowest.min(r);
                worst = worst.max(r - lowest);
            }
            // Below it: r must never climb as z falls.
            let mut lowest = f64::MAX;
            for &(_, r) in outer.iter().rev().filter(|(z, _)| *z < zp) {
                lowest = lowest.min(r);
                worst = worst.max(r - lowest);
            }
            if worst < best {
                best = worst;
                best_z = zp;
            }
        }
        (best, best_z)
    }

    #[test]
    fn scratch_flange_analytic_depth() {
        let p0 = crate::RingDesign::default();
        let inner_r = p0.inner_radius_mm();
        let (base, base_z) = analytic_undercut_depth(&p0.profile, inner_r);
        println!(
            "control, no flange: analytic depth {base:.6} mm ({:.1} um) at parting z {base_z:+.3}",
            base * 1000.0
        );
        println!("== flange v_pos: analytic undercut depth of the swept section ==");
        for k in 0..=20 {
            let v = k as f64 / 20.0;
            let mut p = p0.profile;
            p.flange = Flange { enabled: true, v_pos: v, ..Flange::default() };
            let (depth, zp) = analytic_undercut_depth(&p, inner_r);
            let claimed = p.flange.is_castable_at(0.5);
            println!(
                "v={v:.2} claims {:9} | analytic undercut depth {depth:9.6} mm ({:8.1} um) at parting z {zp:+.3}",
                if claimed { "castable" } else { "undercut" },
                depth * 1000.0
            );
        }
        // A high-resolution analysis of the two positions the sweep disagreed on.
        for v in [0.40, 0.45, 0.5] {
            let mut d = crate::RingDesign::default();
            d.profile.flange = Flange { enabled: true, v_pos: v, ..Flange::default() };
            for steps in [96usize, 384, 1024] {
                let out = crate::mesh::build(
                    &d,
                    &crate::AlphaLibrary::builtin(),
                    crate::BuildParams { theta_steps: 128, profile_steps: steps, min_wall_mm: crate::mesh::MIN_WALL_MM, adaptive: true, refine: None, soften_mm: 0.0 },
                );
                let rep = crate::castability::analyze(
                    &out.mesh,
                    &crate::DraftSettings::default(),
                    d.inner_radius_mm(),
                );
                println!(
                    "v={v:.2} profile_steps={steps:4}: undercut {:5} faces {:7.4}% worst {:7.3} deg",
                    rep.undercut,
                    rep.undercut_fraction() * 100.0,
                    rep.worst_draft_deg
                );
            }
        }
    }

    #[test]
    fn scratch_flange_proof() {
        let base_crest_t = 0.5;
        println!("== flange v_pos: is_castable_at vs measured undercut ==");
        let mut optimistic: Vec<String> = Vec::new();
        let mut conservative: Vec<String> = Vec::new();
        for k in 0..=20 {
            let v = k as f64 / 20.0;
            let f = Flange { enabled: true, v_pos: v, ..Flange::default() };
            let claimed = f.is_castable_at(base_crest_t);
            let (rep, watertight) = flanged_report(v);
            let pct = rep.undercut_fraction() * 100.0;
            let measured = rep.undercut == 0;
            println!(
                "v={v:.2} claims {:9} | undercut {:5} faces {pct:6.3}% ({:.2} mm2) worst {:7.2} deg | {:?} | watertight {watertight}",
                if claimed { "castable" } else { "undercut" },
                rep.undercut,
                rep.undercut_area_mm2,
                rep.worst_draft_deg,
                rep.verdict
            );
            assert!(watertight, "flange at v {v} broke the mesh");
            match (claimed, measured) {
                (true, false) => optimistic.push(format!("v={v:.2} ({pct:.3}%)")),
                (false, true) => conservative.push(format!("v={v:.2}")),
                _ => {}
            }
        }
        println!("optimistic (claimed safe, undercuts): {optimistic:?}");
        println!("conservative (claimed unsafe, releases): {conservative:?}");
        assert!(optimistic.is_empty(), "is_castable_at called an undercutting position safe");
    }

    #[test]
    fn scratch_flange_watertight_every_style() {
        println!("== every profile style with a flange enabled ==");
        for &style in ProfileStyle::ALL {
            for v in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let mut d = crate::RingDesign::default();
                d.profile.apply_style(style);
                d.profile.flange = Flange { enabled: true, v_pos: v, ..Flange::default() };
                let out = crate::mesh::build(
                    &d,
                    &crate::AlphaLibrary::builtin(),
                    crate::BuildParams { theta_steps: 128, profile_steps: 96, min_wall_mm: crate::mesh::MIN_WALL_MM, adaptive: true, refine: None, soften_mm: 0.0 },
                );
                assert!(
                    out.report.validation.watertight,
                    "{style:?} with a flange at v {v}: {:?}",
                    out.report.validation
                );
            }
            println!("{style:?}: watertight at v 0, 0.25, 0.5, 0.75, 1");
        }
    }

    #[test]
    fn a_mid_band_flange_off_the_crest_undercuts_as_the_doc_says() {
        let f = Flange { enabled: true, v_pos: 0.25, ..Flange::default() };
        assert!(!f.is_castable_at(0.5));
        let (rep, watertight) = flanged_report(0.25);
        assert!(watertight, "mid-band flange broke the mesh");
        assert!(rep.undercut > 0, "the dome under the rim released: {:?}", rep.notes);
        assert_ne!(rep.verdict, crate::castability::Verdict::Castable);
    }

    #[test]
    fn an_edge_flange_releases_as_the_doc_says() {
        for v in [0.0, 1.0] {
            let f = Flange { enabled: true, v_pos: v, ..Flange::default() };
            assert!(f.is_castable_at(0.5));
            let (rep, watertight) = flanged_report(v);
            assert!(watertight, "edge flange at v {v} broke the mesh");
            assert_eq!(rep.undercut, 0, "edge flange at v {v}: {:?}", rep.notes);
            assert_eq!(rep.verdict, crate::castability::Verdict::Castable, "at v {v}");
        }
    }

    #[test]
    fn a_flange_level_with_the_crest_releases() {
        let f = Flange { enabled: true, v_pos: 0.5, ..Flange::default() };
        assert!(f.is_castable_at(0.5));
        let (rep, watertight) = flanged_report(0.5);
        assert!(watertight);
        assert_eq!(rep.undercut, 0, "{:?}", rep.notes);
    }
    /// The lofted head's crest is the table plane under the table — constant —
    /// and the loft's own fall past it, so its slope flips sign at the table's
    /// theta-end. That corner is the ridge that reads down the head's flank.
    /// `crest_round_mm` gives the rim a radius by lofting through a roll row
    /// just outside and under the outline; at 0 the factory five rows are
    /// built unchanged, which is what keeps the preset rebuilds honest.
    #[test]
    fn the_lofted_crest_corner_rounds_when_asked() {
        let lib = crate::AlphaLibrary::builtin();
        let build = |round: f64| {
            let mut d = crate::RingDesign::default();
            d.profile.apply_style(crate::ProfileStyle::Flat);
            d.profile.width_mm = 13.0;
            d.profile.thickness_mm = 2.9;
            d.profile.flatten_sides();
            d.shank.apply_signet(13.0);
            d.shank.head.outline = crate::field::SignetOutline::Cushion;
            d.shank.head.fit_length_to(13.0);
            d.shank.head.crest_round_mm = round;
            d
        };
        // Worst second difference of the crest radius in theta: a corner shows
        // as a spike against its neighbours, which is what the eye reads.
        let worst = |d: &crate::RingDesign| {
            let ir = d.inner_radius_mm();
            let cr = ir + d.profile.thickness_mm;
            let step = 0.25;
            let r: Vec<f64> = (0..=360)
                .map(|i| {
                    let t = TOP_DEG + i as f64 * step;
                    d.shank.modulation(t, ir, cr, &d.profile).outer_r.unwrap_or(cr)
                })
                .collect();
            (1..r.len() - 1)
                .map(|i| (r[i + 1] - 2.0 * r[i] + r[i - 1]).abs())
                .fold(0.0f64, f64::max)
        };

        let bare = build(0.0);
        let rounded = build(1.0);
        let (a, b) = (worst(&bare), worst(&rounded));
        assert!(b < a * 0.5, "rounding must at least halve the corner: {a:.6} -> {b:.6}");

        // Default off, and absent from an older file, so nothing already saved
        // and nothing rebuilt from a factory preset moves.
        assert_eq!(SignetHead::default().crest_round_mm, 0.0);
        let mut j = serde_json::to_value(SignetHead::default()).unwrap();
        j.as_object_mut().unwrap().remove("crest_round_mm").expect("field is serialized");
        let older: SignetHead = serde_json::from_value(j).unwrap();
        assert_eq!(older.crest_round_mm, 0.0);

        // And the rounded head still pulls.
        let f = crate::castability::analyze_field(&rounded, &lib, &rounded.draft, 256, 128);
        assert!(f.undercut_fraction() < 5e-4, "{:.4}%", f.undercut_fraction() * 100.0);
    }

    #[test]
    fn shared_cuts_average_to_the_same_sections() {
        let mut d = crate::RingDesign::default();
        d.profile.apply_style(ProfileStyle::Flat);
        d.shank.apply_signet(14.0);
        d.shank.head.outline = SignetOutline::Heart;
        d.shank.head.fair_deg = 5.0;
        let (shared, reference) = (d.faired_sections(192, |_| true).unwrap(), d.reference_loop());
        let mut most = (0.0f64, 0.0);
        for i in 0..720 {
            let t = 0.5 * i as f64 + 0.07 * (i % 5) as f64;
            let (a, b) = (shared.at(t), d.section_at(t, 192, None, Some(&reference)));
            assert_eq!(a.len(), b.len());
            for (p, q) in a.pts.iter().zip(&b.pts) {
                let off = (p.r - q.r).hypot(p.z - q.z);
                if off > most.0 { most = (off, t); }
            }
        }
        assert!(most.0 < 0.01, "{} mm at {}", most.0, most.1);
    }

    #[test]
    fn across_reads_true_millimetres_on_a_lopsided_face() {
        for (outline, fair) in [(SignetOutline::Shield, 0.0), (SignetOutline::Shield, 5.0), (SignetOutline::Heart, 5.0)] {
            let mut d = crate::RingDesign::default();
            d.profile.apply_style(ProfileStyle::Flat);
            d.profile.width_mm = 14.0;
            d.shank.apply_signet(14.0);
            d.shank.head.outline = outline;
            d.shank.head.fit_length_to(14.0);
            d.shank.head.fair_deg = fair;
            let stamp = crate::field::DecalLayer { on_face: true, decals: vec![crate::field::Decal::default()], ..Default::default() };
            d.layers.layers.push(crate::field::LayerEntry::new("Letters", crate::field::Layer::Decals(stamp)));
            assert_eq!(d.layers.face_stamp_angles(), vec![90.0]);
            let ctx = d.field_context();
            let reference = d.reference_loop();
            let mut most = (0.0f64, 0.0);
            for i in 0..=60 {
                let t = 75.0 + 0.5 * i as f64 + if i % 2 == 0 { 0.0 } else { 0.13 };
                let s = d.section_at(t, 192, None, Some(&reference));
                for p in s.pts.iter().filter(|p| p.surface && p.nr > 0.999 && p.z.abs() < 2.5) {
                    let v = p.v_mm / s.surface_len_mm * ctx.band_v_len_mm;
                    let off = (ctx.across_mm(t, v) - p.z).abs();
                    if off > most.0 { most = (off, t); }
                }
            }
            assert!(most.0 < 0.08, "{outline:?} faired {fair}: {} mm at {}", most.0, most.1);
        }
    }

    #[test]
    fn fairing_averages_sections_only_where_asked() {
        let mut d = crate::RingDesign::default();
        d.profile.apply_style(ProfileStyle::Flat);
        d.profile.width_mm = 13.0;
        d.shank.apply_signet(13.0);
        d.shank.head.outline = SignetOutline::Round;
        d.shank.head.fit_length_to(13.0);
        let reference = d.reference_loop();
        let inner = d.inner_radius_mm();
        let plain = |d: &crate::RingDesign, t: f64| d.profile.sample_spaced(inner, 96, &d.modulation_at(t, inner, reference.crest_radius_mm), None, Some(&reference));
        let radii = |l: &ProfileLoop| l.pts.iter().map(|p| p.r).collect::<Vec<_>>();
        for t in [90.0, 121.0, 179.4, 270.0] {
            assert_eq!(radii(&d.section_at(t, 96, None, Some(&reference))), radii(&plain(&d, t)));
        }
        let step = |d: &crate::RingDesign| {
            let at = |t: f64| radii(&d.section_at(t, 96, None, Some(&reference)));
            at(179.0).iter().zip(at(179.6)).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max)
        };
        let before = step(&d);
        d.shank.head.fair_deg = 5.0;
        assert!(step(&d) < before * 0.25, "{} against {before}", step(&d));
        for t in [90.0, 270.0] {
            assert_eq!(radii(&d.section_at(t, 96, None, Some(&reference))), radii(&plain(&d, t)));
        }
    }

    #[test]
    fn the_loft_knots_are_uniform() {
        // A round table 20 across over a rectangular equator silhouette.
        let circle = |s: f64| -> (f64, f64) {
            let h = (1.0 - s * s).max(0.0).sqrt();
            (-h, h)
        };
        let hull = [[-10.75, -3.0], [10.75, -3.0], [10.75, 3.0], [-10.75, 3.0]];
        let flat = Tent::build(&circle, 10.0, 10.0, 12.5, 2.0, 2.0, &hull, 0.0, 0.0);
        assert_eq!(flat.knots, vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0]);
        // At its one interior knot a clamped uniform cubic reads (P1 + 2 P2 + P3) / 4.
        assert!((flat.z_at(0.5) - (12.5 + 2.0 * 9.5 + 3.0) / 4.0).abs() < 1e-9, "{}", flat.z_at(0.5));
        let mut row = Vec::new();
        flat.row_at(0.5, &mut row);
        // The seam sample: the table at -10, the body at -11, the hull at -3.
        assert!(row[0][0].abs() < 1e-6 && (row[0][1] - (-10.0 - 2.0 * 11.0 - 3.0) / 4.0).abs() < 1e-3, "{:?}", row[0]);
        let capped = Tent::build(&circle, 10.0, 10.0, 12.5, 2.0, 2.0, &hull, 1.5, 0.0);
        let thirds = [0.0, 0.0, 0.0, 0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0, 1.0, 1.0, 1.0];
        assert!(capped.knots.len() == thirds.len() && capped.knots.iter().zip(&thirds).all(|(a, b)| (a - b).abs() < 1e-12), "{:?}", capped.knots);
    }
}

#[cfg(test)]
mod hollow_tests {
    use super::*;

    #[test]
    fn a_hollow_under_the_head_scoops_the_bore_and_still_fields_clean() {
        let mut v = serde_json::to_value(SignetHead::default()).unwrap();
        v.as_object_mut().unwrap().remove("hollow_mm");
        assert_eq!(serde_json::from_value::<SignetHead>(v).unwrap().hollow_mm, 0.0);

        let mut d = crate::RingDesign::default();
        d.profile.apply_style(ProfileStyle::Flat);
        d.profile.width_mm = 12.0;
        d.profile.thickness_mm = 1.8;
        d.profile.flatten_sides();
        d.shank.apply_signet(12.0);
        let lib = crate::AlphaLibrary::default();
        let params = crate::BuildParams { theta_steps: 192, profile_steps: 96, ..Default::default() };
        let solid = crate::mesh::build(&d, &lib, params);
        let ir = d.inner_radius_mm();
        let cr = ir + d.profile.thickness_mm;
        let section = |d: &crate::RingDesign, t: f64| d.profile.sample_mod(ir, 192, &d.modulation_at(t, ir, cr));
        let bore_of = |l: &ProfileLoop| l.pts.iter().filter(|p| !p.surface).map(|p| p.r).fold(f64::MAX, f64::min);
        let crest_of = |l: &ProfileLoop| l.pts.iter().filter(|p| p.surface).map(|p| p.r).fold(f64::MIN, f64::max);
        let before = section(&d, TOP_DEG);

        d.shank.head.hollow_mm = 0.6;
        let top = section(&d, TOP_DEG);
        assert!((bore_of(&top) - (ir + 0.6)).abs() < 0.02, "under the face the bore lifts by the hollow: {}", bore_of(&top) - ir);
        assert!((crest_of(&top) - crest_of(&before)).abs() < 1e-9, "the outside is untouched");
        assert!((bore_of(&section(&d, TOP_DEG + 180.0)) - ir).abs() < 1e-6, "the palm keeps its bore");
        // A 12 mm face spans about ±35°; somewhere on the shoulder past it
        // the scoop is partway out, and by 120° it is gone.
        let lifts: Vec<f64> = (30..=120).step_by(5).map(|off| bore_of(&section(&d, TOP_DEG + off as f64)) - ir).collect();
        assert!(lifts.iter().any(|&l| l > 0.05 && l < 0.55), "the scoop fades over the shoulder: {lifts:?}");
        assert!(lifts.last().unwrap().abs() < 1e-6, "gone by 120 degrees: {lifts:?}");
        assert!(lifts.windows(2).all(|w| w[1] <= w[0] + 1e-4), "and it only falls: {lifts:?}");

        let f = crate::castability::analyze_field(&d, &lib, &d.draft, 160, 96);
        assert!(f.undercut_fraction() < 5e-4, "{:.4}% at {:.1} deg", f.undercut_fraction() * 100.0, f.worst_draft_deg);
        let hollow = crate::mesh::build(&d, &lib, params);
        assert!(hollow.report.validation.watertight);
        assert!(hollow.report.volume_mm3 < solid.report.volume_mm3 - 1.0, "lighter: {} vs {}", hollow.report.volume_mm3, solid.report.volume_mm3);

        // The lift is capped so the side wall still has an edge to rise to.
        d.shank.head.hollow_mm = 4.0;
        let deep = section(&d, TOP_DEG);
        assert!(bore_of(&deep) < crest_of(&deep) - MIN_EDGE_MM, "a wall survives the deepest scoop");
    }

}

#[cfg(test)]
mod signet_shank_probe {
    /// What a new signet's shank section actually is, at the palm.
    ///
    /// A probe, in the house sense: it asserts the one invariant worth holding
    /// and prints the rest for a person to read. The invariant is that a
    /// lofted head leaves the band's own section alone — `crown_scale` is
    /// exactly 1 — because the factory's tall-ellipse shank lives in the
    /// profile, and rounding it here would round it twice.
    #[test]
    fn probe_signet_shank_crown() {
        for (name, style, flatten) in [
            ("default HalfRound", crate::ProfileStyle::HalfRound, false),
            ("squared Flat (what templates::signet uses)", crate::ProfileStyle::Flat, true),
        ] {
            let mut d = crate::RingDesign::default();
            d.profile.apply_style(style);
            d.profile.width_mm = 9.0;
            d.profile.thickness_mm = 2.6;
            if flatten {
                d.profile.flatten_sides();
            }
            let before = d.profile.crown_mm;
            d.shank.apply_signet(d.profile.width_mm);
            let inner_r = d.inner_radius_mm();
            let crest_r = inner_r + d.profile.thickness_mm;
            // 270 deg is the palm, the far side from the head.
            let m = d.shank.modulation(270.0, inner_r, crest_r, &d.profile);
            let loop_ = d.profile.sample_mod(inner_r, 96, &m);
            let z: Vec<f64> = loop_.pts.iter().filter(|p| p.surface).map(|p| p.z).collect();
            let r: Vec<f64> = loop_.pts.iter().filter(|p| p.surface).map(|p| p.r).collect();
            let (zmin, zmax) = (z.iter().cloned().fold(f64::MAX, f64::min), z.iter().cloned().fold(f64::MIN, f64::max));
            let rmax = r.iter().cloned().fold(f64::MIN, f64::max);
            // Crown = how far the crest stands over the section's edges.
            let edge_r = r.first().copied().unwrap_or(0.0).max(r.last().copied().unwrap_or(0.0));
            println!(
                "{name:44} crown_mm {before:.3} -> crown_scale {:.3}  section z {zmin:.2}..{zmax:.2}  crest r {rmax:.3}  edge r {edge_r:.3}  rise {:.3}",
                m.crown_scale,
                rmax - edge_r
            );
            assert!(
                (m.crown_scale - 1.0).abs() < 1e-9,
                "{name}: a lofted head must leave the band's crown alone, got {:.6}",
                m.crown_scale
            );
        }
    }
}

#[cfg(test)]
mod toi_et_moi_tests {
    use super::*;
    use crate::field::SignetOutline;

    /// A toi et moi is two heads on one band, and they need not be the same
    /// construction — a lofted oval beside a cut-dome clover is exactly the
    /// case `suggest_dome` exists to produce. The section switched to whichever
    /// head owned the angle and then read the *primary's* construction weights
    /// for it, so the second head was built as a copy of the first's kind.
    #[test]
    fn each_head_is_built_with_its_own_construction() {
        let mut d = crate::RingDesign::default();
        d.profile.apply_style(crate::ProfileStyle::Flat);
        d.profile.width_mm = 9.0;
        d.profile.thickness_mm = 2.6;
        d.profile.flatten_sides();
        d.shank.apply_signet(d.profile.width_mm);

        // Primary: a lofted oval at the top. Second: a cut dome, a quarter turn away.
        d.shank.head.outline = SignetOutline::Oval;
        d.shank.head.loft = 1.0;
        d.shank.head.dome = 0.0;
        d.shank.head.theta_deg = TOP_DEG;

        let mut second = SignetHead::lofted();
        second.outline = SignetOutline::Round;
        second.loft = 0.0;
        second.dome = 1.0;
        second.theta_deg = TOP_DEG + 90.0;
        second.length_mm = d.shank.head.length_mm;
        d.shank.extra_heads.push(second);

        let inner_r = d.inner_radius_mm();
        let crest_r = inner_r + d.profile.thickness_mm;
        let at = |deg: f64| d.shank.modulation(deg, inner_r, crest_r, &d.profile);

        // Over the primary the cut dome's cap must be absent; over the second
        // it must be present. `outer_max_r` is set only when dome_k > 0.
        let over_primary = at(TOP_DEG);
        let over_second = at(TOP_DEG + 90.0);
        assert!(
            over_primary.outer_max_r.is_none(),
            "the lofted head must not be given the other head's dome cap"
        );
        assert!(
            over_second.outer_max_r.is_some(),
            "the cut-dome head must get its own cap, not the primary's loft"
        );
    }

    /// And the whole thing still pulls, which is the only reason the switch is
    /// allowed to exist.
    #[test]
    fn a_mixed_construction_toi_et_moi_still_fields_clean() {
        let lib = crate::AlphaLibrary::builtin();
        let mut d = crate::RingDesign::default();
        d.profile.apply_style(crate::ProfileStyle::Flat);
        d.profile.width_mm = 9.0;
        d.profile.thickness_mm = 2.6;
        d.profile.flatten_sides();
        d.shank.apply_signet(d.profile.width_mm);
        d.shank.head.theta_deg = TOP_DEG - 28.0;
        let mut second = SignetHead::lofted();
        second.loft = 0.0;
        second.dome = 1.0;
        second.outline = SignetOutline::Round;
        second.theta_deg = TOP_DEG + 28.0;
        d.shank.extra_heads.push(second);

        let f = crate::castability::analyze_field(&d, &lib, &d.draft, 256, 128);
        assert_ne!(
            f.verdict,
            crate::castability::Verdict::NotCastable,
            "{:?}",
            f.notes
        );
    }
}
