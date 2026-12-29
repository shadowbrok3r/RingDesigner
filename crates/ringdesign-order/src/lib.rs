//! The customer's choices, and the one function that turns them into a ring.
//!
//! [`Config`] is small, serializable data — a web frontend or an order file
//! can carry it verbatim — and [`compose`] is pure, so the same choices
//! always build the same design. Each base gates the features it can carry.
//! The field verdict covers the band. Check the separate seat and fine
//! detail findings when quoting a piece.

mod artwork;
pub mod crests;
mod files;
pub use artwork::Artwork;
pub use files::{order_files, OrderParams};

use ringdesign_core::field::{
    Blend, Decal, DecalLayer, Layer, LayerEntry, MilgrainLayer, SeatPadLayer, SeatRunLayer, SeatStyle,
    SignetOutline, VGate, Window, SIDE_FACE_MIN_DRAFT_DEG,
};
use ringdesign_core::tiling::TilingLayer;
use ringdesign_core::castability::CastProcess;
use ringdesign_core::gem::{Gem, GemCut};
use ringdesign_core::profile::TOP_DEG;
use ringdesign_core::setting::SolidKind;
use ringdesign_core::text::{TextAlpha, TextFont};
use ringdesign_core::{ProfileStyle, RingDesign, RingSize, ShankKind};
use serde::{Deserialize, Serialize};

/// The band the customer starts from. Curated: every base is castable bare.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Base {
    Court,
    WideBand,
    Cathedral,
    Wave,
    Twist,
    Split,
    SignetOval,
    SignetHeart,
    SignetRound,
    SignetCushion,
    SignetShield,
    SignetOctagon,
}

impl Base {
    pub const ALL: &'static [Base] = &[
        Base::Court,
        Base::WideBand,
        Base::Cathedral,
        Base::Wave,
        Base::Twist,
        Base::Split,
        Base::SignetOval,
        Base::SignetHeart,
        Base::SignetRound,
        Base::SignetCushion,
        Base::SignetShield,
        Base::SignetOctagon,
    ];

    /// The head outline, for the signet bases.
    pub fn signet(self) -> Option<SignetOutline> {
        Some(match self {
            Base::SignetOval => SignetOutline::Oval,
            Base::SignetHeart => SignetOutline::Heart,
            Base::SignetRound => SignetOutline::Round,
            Base::SignetCushion => SignetOutline::Cushion,
            Base::SignetShield => SignetOutline::Shield,
            Base::SignetOctagon => SignetOutline::Octagon,
            _ => return None,
        })
    }

    /// Narrowest, usual and widest band, mm. On a signet, the head's width across the finger's length.
    pub fn width_mm(self) -> (f64, f64, f64) {
        match self {
            Base::Court => (3.0, 4.0, 7.0),
            Base::WideBand => (5.0, 7.0, 10.0),
            Base::Cathedral => (3.5, 4.0, 6.0),
            Base::Wave => (3.0, 3.6, 5.0),
            Base::Twist => (3.0, 3.8, 5.0),
            Base::Split => (5.0, 5.5, 8.0),
            _ => (11.0, 14.0, 17.0),
        }
    }

    /// Shank modulation presets, from subtle through the original shape to pronounced.
    pub fn strength(self) -> Option<(&'static str, [f64; 3])> {
        Some(match self {
            Base::Cathedral => ("Shoulder fullness", [0.35, 0.8, 1.0]),
            Base::Wave => ("Wave depth", [0.35, 0.7, 1.0]),
            Base::Twist => ("Twist strength", [0.4, 0.8, 1.0]),
            Base::Split => ("Rail separation", [0.35, 0.65, 0.85]),
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Base::Court => "Classic court",
            Base::WideBand => "Wide band",
            Base::Cathedral => "Cathedral",
            Base::Wave => "Wishbone wave",
            Base::Twist => "Twist",
            Base::Split => "Split shank",
            Base::SignetOval => "Oval signet",
            Base::SignetHeart => "Heart signet",
            Base::SignetRound => "Round signet",
            Base::SignetCushion => "Cushion signet",
            Base::SignetShield => "Shield signet",
            Base::SignetOctagon => "Octagon signet",
        }
    }

    pub fn blurb(self) -> &'static str {
        match self {
            Base::Court => "The timeless rounded band.",
            Base::WideBand => "A broad flat band — the canvas for patterns and engraving.",
            Base::Cathedral => "Shoulders that rise toward a center stone.",
            Base::Wave => "One gentle wave, made to sit against a solitaire.",
            Base::Twist => "The light-line spirals around the band.",
            Base::Split => "Reads as two rails from the side.",
            Base::SignetOval => "A classic oval plate, blank for engraving.",
            Base::SignetHeart => "A heart-shaped plate with softly faired sides.",
            Base::SignetRound => "A round plate, the shape of an old seal.",
            Base::SignetCushion => "A soft-cornered square plate.",
            Base::SignetShield => "A shield plate, point toward the finger's end.",
            Base::SignetOctagon => "Eight flat sides around a flat plate.",
        }
    }

    /// Whether this base carries the squared side faces that patterns,
    /// engraving and side pavé need.
    pub fn has_sides(self) -> bool {
        matches!(self, Base::WideBand | Base::Split) || self.signet().is_some()
    }

    /// Whether a stone belongs on this base at all — a signet's face is the
    /// feature, and stones would fight it.
    pub fn takes_stones(self) -> bool {
        self.signet().is_none()
    }

    /// Whether a full row of stones sits square on this base: the row runs at one `v`.
    pub fn takes_row(self) -> bool {
        self.takes_stones() && self.crest_is_stationary()
    }

    /// Whether the crest stays at one `v` all the way round. Wave, Twist,
    /// and the asymmetric heart head move it across the section. A fixed-v
    /// bead row then lands on the flank and undercuts the mould (1.29% of
    /// the heart's surface at 37.6° with the accurately sampled fillets).
    pub fn crest_is_stationary(self) -> bool {
        !matches!(self, Base::Wave | Base::Twist | Base::SignetHeart | Base::SignetShield)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Stone {
    None,
    /// One center stone on a gypsy mound with prong stock.
    Solitaire { cut: GemCut, mm: f64 },
    /// A row of identical stones, with its arc chosen by `Config::row_coverage`.
    Eternity { mm: f64 },
}

impl Stone {
    pub fn label(self) -> String {
        match self {
            Stone::None => "No stone".into(),
            Stone::Solitaire { cut, mm } => format!("{} solitaire {mm:.1} mm", cut.label()),
            Stone::Eternity { mm } => format!("Eternity row {mm:.1} mm"),
        }
    }
}

/// How far the bead-set stones run around the band, centred on its top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowCoverage {
    #[default]
    Full,
    Half,
    ThreeQuarter,
}

impl RowCoverage {
    /// Keep whole seats. Put a stone at the top for an odd count, a gap for
    /// an even one, and centre the short fade in the gap after the last seat.
    fn window(self, run: &mut SeatRunLayer) -> Window {
        let stations = run.count.clamp(1, 200);
        let count = match self {
            Self::Full => return Window::default(), // Preserve the original station angles.
            Self::Half => stations.div_ceil(2),
            Self::ThreeQuarter => (3 * stations + 2) / 4,
        };
        run.centre_phase = Some(if count % 2 == 0 { 0.5 } else { 0.0 });
        let arc = 360.0 * count as f64 / stations as f64;
        Window { fade_deg: 1.0, ..Window::around(TOP_DEG, arc - 1.0) }
    }
}

/// Old orders used a 0.05 mm bridge target. Preserve their exact station
/// count on load. New rows use the seat report's recommended clearance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RowSpacing {
    #[default]
    Legacy,
    Standard,
    Open,
}

impl RowSpacing {
    fn bridge_mm(self, min_section: f64) -> f64 {
        let standard = min_section * ringdesign_core::stones::TIGHT_MULTIPLE;
        match self {
            Self::Legacy => 0.05,
            Self::Standard => standard,
            Self::Open => 2.0 * standard,
        }
    }
}

/// A stone's colour as the customer picks it. The bench names the actual stone in the quote.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StoneColor {
    #[default]
    Clear,
    Blue,
    LightBlue,
    Purple,
    Red,
    Green,
}

impl StoneColor {
    pub const ALL: &'static [StoneColor] = &[
        StoneColor::Clear,
        StoneColor::Blue,
        StoneColor::LightBlue,
        StoneColor::Purple,
        StoneColor::Red,
        StoneColor::Green,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StoneColor::Clear => "Clear",
            StoneColor::Blue => "Blue",
            StoneColor::LightBlue => "Light blue",
            StoneColor::Purple => "Purple",
            StoneColor::Red => "Red",
            StoneColor::Green => "Green",
        }
    }

    /// Linear RGB preview colour.
    pub fn tint(self) -> [f32; 3] {
        match self {
            StoneColor::Clear => [0.90, 0.94, 0.98],
            StoneColor::Blue => [0.03, 0.10, 0.62],
            StoneColor::LightBlue => [0.22, 0.62, 0.86],
            StoneColor::Purple => [0.32, 0.08, 0.58],
            StoneColor::Red => [0.62, 0.02, 0.06],
            StoneColor::Green => [0.02, 0.42, 0.14],
        }
    }
}

/// Smallest and largest US finger size an order takes.
pub const SIZE_RANGE: (f64, f64) = (3.0, 16.0);

/// Widest stone a full row takes on any band, mm.
pub const ROW_MAX_MM: f64 = 2.5;

/// Letters an engraving holds, and letters a signet face holds.
pub const ENGRAVING_MAX: usize = 24;
pub const MONOGRAM_MAX: usize = 3;

/// Cuts the kiosk offers for a solitaire. All are set at the bench; the
/// cast stock is the same gypsy mound with prongs either way.
pub const SOLITAIRE_CUTS: &[GemCut] =
    &[GemCut::Round, GemCut::Oval, GemCut::Cushion, GemCut::Princess, GemCut::Pear];

/// Per-gram metal prices, read from `prices.json` beside the designs folder:
/// `{"Silver 925": 1.2, "Gold 14k": 55.0}`. Absent file or metal means no
/// price is shown — the sheet still carries weights either way.
pub fn load_prices() -> std::collections::HashMap<String, f64> {
    let path = ringdesign_core::library::default_design_dir().with_file_name("prices.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Curated side-face patterns — bold builtins that hold up in sand at band
/// scale, with the repeat count that reads well.
pub const PATTERNS: &[(&str, u32)] = &[
    ("Waves", 6),
    ("Braid", 8),
    ("Chevron", 9),
    ("Rope", 10),
    ("Florentine", 7),
];

/// Adjust the spacing between motifs while keeping the relief on the same side faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PatternSpacing {
    #[default]
    Classic,
    Wide,
    Close,
}

impl PatternSpacing {
    fn repeats(self, classic: u32) -> u32 {
        match self {
            Self::Classic => classic,
            Self::Wide => classic.saturating_sub(2).max(1),
            Self::Close => classic + 2,
        }
    }
}

/// The bench finish affects the appearance of the metal, never the cut of the stones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Finish {
    #[default]
    Polished,
    Satin,
    Matte,
}

impl Finish {
    pub fn label(self) -> &'static str {
        match self {
            Self::Polished => "Polished",
            Self::Satin => "Satin",
            Self::Matte => "Matte",
        }
    }

    /// The studio calls its matte setting "Rough".
    pub fn roughness(self) -> f32 {
        let index = match self {
            Self::Polished => 0,
            Self::Satin => 1,
            Self::Matte => 2,
        };
        ringdesign_core::render::POLISHES[index].1
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    pub base: Base,
    /// US finger size, held to [`SIZE_RANGE`] by `compose`.
    pub size: f64,
    /// Index into [`ringdesign_core::metal::METALS`].
    pub metal: usize,
    #[serde(default)]
    pub finish: Finish,
    pub stone: Stone,
    #[serde(default)]
    pub row_coverage: RowCoverage,
    #[serde(default)]
    pub row_spacing: RowSpacing,
    /// Index into [`PATTERNS`], on the side faces.
    pub pattern: Option<usize>,
    #[serde(default)]
    pub pattern_spacing: PatternSpacing,
    /// Milgrain beads along the crest.
    pub milgrain: bool,
    /// Raised inscription on the side face.
    pub engraving: String,
    pub script_font: bool,
    /// Customer name, carried into the design and the order file.
    pub customer: String,
    /// Band width, or a signet head's width, mm. `None` is the base's usual.
    #[serde(default)]
    pub width_mm: Option<f64>,
    /// One of the base's three modulation presets. Absent means the original shape.
    #[serde(default)]
    pub shank_strength: Option<f64>,
    #[serde(default)]
    pub stone_color: StoneColor,
    /// 24k gold plate over the cast metal.
    #[serde(default)]
    pub gold_plated: bool,
    /// A solitaire stands in a metal collar instead of prongs.
    #[serde(default)]
    pub bezel: bool,
    /// Letters cut into a signet's face.
    #[serde(default)]
    pub monogram: String,
    /// A design from the Kamon catalogue, engraved instead of a monogram.
    #[serde(default)]
    pub crest: Option<String>,
    /// Percent of the usable circular area on this signet face.
    #[serde(default = "crests::default_scale")]
    pub crest_scale: u8,
    /// A private, bounded black-and-white engraving supplied by the customer.
    #[serde(default)]
    pub artwork: Option<Artwork>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            base: Base::Court,
            size: 7.0,
            metal: 0,
            finish: Finish::Polished,
            stone: Stone::None,
            row_coverage: RowCoverage::Full,
            row_spacing: RowSpacing::Standard,
            pattern: None,
            pattern_spacing: PatternSpacing::Classic,
            milgrain: false,
            engraving: String::new(),
            script_font: false,
            customer: String::new(),
            width_mm: None,
            shank_strength: None,
            stone_color: StoneColor::Clear,
            gold_plated: false,
            bezel: false,
            monogram: String::new(),
            crest: None,
            crest_scale: crests::default_scale(),
            artwork: None,
        }
    }
}

impl Config {
    /// The same order with every value inside what the bench offers, for input from outside the app.
    pub fn sanitized(mut self) -> Self {
        let clean = |s: &str, max: usize| -> String {
            s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
        };
        let quarter = |v: f64| (v * 4.0).round() / 4.0;
        self.size = if self.size.is_finite() { quarter(self.size).clamp(SIZE_RANGE.0, SIZE_RANGE.1) } else { 9.0 };
        self.metal = self.metal.min(ringdesign_core::metal::METALS.len() - 1);
        self.stone = match self.stone {
            Stone::Solitaire { cut, mm } if mm.is_finite() && SOLITAIRE_CUTS.contains(&cut) => {
                Stone::Solitaire { cut, mm: mm.clamp(3.0, 8.0) }
            }
            Stone::Eternity { mm } if mm.is_finite() => Stone::Eternity { mm: mm.clamp(1.0, ROW_MAX_MM) },
            _ => Stone::None,
        };
        self.pattern = self.pattern.filter(|p| *p < PATTERNS.len());
        self.width_mm = self.width_mm.filter(|w| w.is_finite());
        if let Stone::Solitaire { mm, .. } = &mut self.stone {
            let width = Config { width_mm: self.width_mm, base: self.base, ..Config::default() };
            *mm = mm.min(width.stone_max_mm());
        }
        if let Stone::Eternity { mm } = self.stone {
            self.stone = Stone::Eternity { mm: mm.min(self.row_max_mm()) };
        }
        let font = self.font();
        let drawn = |s: &str, max: usize| clean(&s.chars().filter(|c| font.draws(*c)).collect::<String>(), max);
        self.engraving = drawn(&self.engraving, ENGRAVING_MAX);
        self.monogram = drawn(&self.monogram, MONOGRAM_MAX);
        self.customer = clean(&self.customer, 80);
        self.reconcile();
        self
    }

    /// The width `compose` cuts, inside the base's range.
    pub fn width(&self) -> f64 {
        let (lo, usual, hi) = self.base.width_mm();
        self.width_mm.filter(|w| w.is_finite()).unwrap_or(usual).clamp(lo, hi)
    }

    /// Use only the calibrated shapes, even for an order passed straight to compose.
    fn shank_preset(&self) -> Option<(&'static str, f64, &'static str)> {
        let (label, [subtle, original, pronounced]) = self.base.strength()?;
        Some(match self.shank_strength {
            Some(v) if v == subtle => (label, subtle, "Subtle"),
            Some(v) if v == pronounced => (label, pronounced, "Pronounced"),
            _ => (label, original, "Original"),
        })
    }

    /// The deep split needs more stock. The original 2 mm wall drops below
    /// 0.7 mm in the groove at the pronounced setting on a 5.5 mm band.
    fn split_thickness_mm(&self) -> f64 {
        match self.base.strength() {
            Some((_, [_, _, deep])) if self.shank_strength == Some(deep) => 2.7,
            _ => 2.0,
        }
    }

    /// On the new split variants, end the pattern before the side-face
    /// channels. Carrying it through the groove can lock a narrow shank.
    /// Older orders have no strength field and use the original full pattern.
    pub fn pattern_below_split(&self) -> bool {
        self.base == Base::Split
            && self.pattern.is_some()
            && (self.shank_strength.is_some() || self.pattern_spacing != PatternSpacing::Classic)
    }

    /// Whether a choice undercuts a two-part mould. Lost-wax casting takes it.
    pub fn needs_lost_wax(&self) -> bool {
        self.has_face_artwork() || self.stone != Stone::None
    }

    /// The widest solitaire this band carries, mm.
    pub fn stone_max_mm(&self) -> f64 {
        let over = if self.base == Base::Split { 1.0 } else { 2.5 };
        ((self.width() + over) * 2.0).floor().mul_add(0.5, 0.0).clamp(3.0, 8.0)
    }

    /// The widest row stone that leaves this band an edge either side, mm.
    pub fn row_max_mm(&self) -> f64 {
        ((self.width() * 6.0).floor() / 10.0).clamp(1.0, ROW_MAX_MM)
    }

    pub fn font(&self) -> TextFont {
        if self.script_font { TextFont::Script } else { TextFont::Serif }
    }

    /// Whether letters are cut into a signet's face.
    pub fn has_letters(&self) -> bool {
        self.base.signet().is_some() && !self.monogram.trim().is_empty() && self.face_crest().is_none()
    }

    pub fn face_crest(&self) -> Option<&'static crests::Crest> {
        self.base.signet()?;
        self.crest.as_deref().and_then(crests::lookup)
    }

    pub fn has_face_artwork(&self) -> bool {
        self.has_letters() || self.face_crest().is_some() || (self.artwork.is_some() && self.base.signet().is_some())
    }

    /// Everything that was chosen, as label and value, for the people making it.
    pub fn ordered(&self) -> Vec<(&'static str, String)> {
        let mut out = vec![
            ("Shape", self.base.label().to_string()),
            ("US size", self.size.to_string()),
            ("Metal", self.metal_label()),
            ("Finish", self.finish.label().into()),
            (if self.base.signet().is_some() { "Face width" } else { "Band width" }, format!("{:.1} mm", self.width())),
        ];
        if let Some((label, _, preset)) = self.shank_preset() {
            out.push((label, preset.into()));
            if self.base == Base::Split {
                out.push(("Band thickness", format!("{:.1} mm", self.split_thickness_mm())));
            }
        }
        if self.stone != Stone::None {
            out.push(("Stones", format!("{}, {}", self.stone.label(), self.stone_color.label().to_lowercase())));
            if matches!(self.stone, Stone::Solitaire { .. }) {
                out.push(("Setting", if self.bezel { "Metal collar" } else { "Claws" }.into()));
            } else {
                let arc = match self.row_coverage {
                    RowCoverage::Full => "Full eternity",
                    RowCoverage::Half => "Half eternity",
                    RowCoverage::ThreeQuarter => "Three-quarter eternity",
                };
                out.push(("Coverage", arc.into()));
                let spacing = match self.row_spacing {
                    RowSpacing::Legacy => "Original (review required)",
                    RowSpacing::Standard => "Standard",
                    RowSpacing::Open => "Open",
                };
                out.push(("Stone spacing", spacing.into()));
            }
        }
        if let Some(&(name, _)) = self.pattern.and_then(|p| PATTERNS.get(p)) {
            out.push(("Pattern", name.into()));
            let spacing = match self.pattern_spacing {
                PatternSpacing::Classic => "Classic",
                PatternSpacing::Wide => "Wide",
                PatternSpacing::Close => "Close",
            };
            out.push(("Pattern spacing", spacing.into()));
            if self.pattern_below_split() {
                out.push(("Pattern placement", "Below the split rails".into()));
            }
        }
        if let Some(crest) = self.face_crest() {
            out.push(("Face crest", crest.label.into()));
            out.push(("Crest scale", format!("{}%", self.crest_scale)));
            out.push(("Crest source", format!("Kamon v{} · {}", crests::REVISION, crest.id)));
        }
        if let (Some(art), Some(proof)) = (&self.artwork, self.artwork_proof()) {
            out.push(("Artwork proof", proof));
            out.push(("Artwork scale", format!("{}% of face seat", art.scale)));
            out.push(("Artwork position", format!("X {:+}%, Y {:+}% of radius (right, down)", art.x, art.y)));
            out.push(("Artwork rotation", format!("{:+}° clockwise", art.rotation)));
            out.push(("Artwork depth", format!("{:.2} mm", art.depth_mm())));
        }
        for (label, text) in [("Letters on the face", &self.monogram), ("Words on the edge", &self.engraving)] {
            if !text.trim().is_empty() {
                out.push((label, format!("{text} ({})", if self.script_font { "script" } else { "serif" })));
            }
        }
        if self.milgrain {
            out.push(("Beads", "A line down the middle".into()));
        }
        out
    }

    /// The metal as a customer reads it.
    pub fn metal_label(&self) -> String {
        let name = ringdesign_core::metal::METALS.get(self.metal).map_or("Silver 925", |m| m.name);
        if self.gold_plated { format!("24k gold plated over {name}") } else { name.to_string() }
    }

    /// Reflectance the renders draw the metal in.
    pub fn metal_tint(&self) -> [f32; 3] {
        let name = ringdesign_core::metal::METALS.get(self.metal).map_or("", |m| m.name);
        let finish = match name {
            _ if self.gold_plated => "Yellow gold",
            "Bronze" => "Bronze",
            "Brass" => "Brass",
            n if n.starts_with("Gold") => "Yellow gold",
            n if n.starts_with("Platinum") || n.starts_with("Palladium") => "Platinum",
            _ => "Silver",
        };
        ringdesign_core::render::METAL_FINISHES.iter().find(|(n, _)| *n == finish).map_or([0.95, 0.93, 0.88], |(_, t)| *t)
    }

    /// Drop choices the current base cannot carry, so switching bases never
    /// leaves an impossible combination behind.
    pub fn reconcile(&mut self) {
        if self.validate_artwork().is_err() {
            self.artwork = None;
        }
        self.shank_strength = self.shank_strength.filter(|v| self.base.strength().is_some_and(|(_, presets)| presets.contains(v)));
        if !self.base.takes_stones() {
            self.stone = Stone::None;
        } else {
            self.monogram.clear();
        }
        if self.face_crest().is_some() {
            self.monogram.clear();
            self.crest_scale = self.crest_scale.clamp(crests::SCALE[0], crests::SCALE[2]);
        } else {
            self.crest = None;
            self.crest_scale = crests::default_scale();
        }
        if matches!(self.stone, Stone::Eternity { .. }) && !self.base.takes_row() {
            self.stone = Stone::None;
        }
        if !matches!(self.stone, Stone::Eternity { .. }) {
            self.row_coverage = RowCoverage::Full;
            self.row_spacing = RowSpacing::Standard;
        }
        if !self.base.has_sides() {
            self.pattern = None;
            self.engraving.clear();
        }
        // A bead row would run straight through the artwork on the face.
        if !self.base.crest_is_stationary() || self.has_face_artwork() {
            self.milgrain = false;
        }
        // Engraving over a pattern is illegible in metal: one per side.
        if !self.engraving.trim().is_empty() {
            self.pattern = None;
        }
        if self.pattern.is_none() {
            self.pattern_spacing = PatternSpacing::Classic;
        }
    }
}

/// Extra height that keeps a deep stone in a collar 0.6 mm clear of the finger.
fn collar_lift_mm(cfg: &Config, thickness_mm: f64) -> f64 {
    match cfg.stone {
        // A princess reaches 0.293 of its width further down per millimetre than its collar's floor.
        Stone::Solitaire { cut: GemCut::Princess, mm } if cfg.bezel => (0.6 - (thickness_mm + 0.285 - 0.293 * mm)).max(0.0),
        _ => 0.0,
    }
}

/// Widens the body under a signet's face until the shoulders stand clear of the finger.
fn fill_shoulders(d: &mut RingDesign) {
    const CLEAR_MM: f64 = 1.65;
    let (inner, crest) = (d.inner_radius_mm(), d.reference_loop().crest_radius_mm);
    let clear = |d: &RingDesign| {
        (3..=14)
            .flat_map(|i| [TOP_DEG - 4.0 * i as f64, TOP_DEG + 4.0 * i as f64])
            .filter_map(|t| d.modulation_at(t, inner, crest).outer_r)
            .fold(f64::INFINITY, f64::min)
            - inner
    };
    let mut lo = d.shank.head.loft_frontal_mm;
    if clear(d) >= CLEAR_MM {
        return;
    }
    let mut hi = 16.0;
    for _ in 0..6 {
        let mid = 0.5 * (lo + hi);
        d.shank.head.loft_frontal_mm = mid;
        if clear(d) >= CLEAR_MM { hi = mid } else { lo = mid }
    }
    d.shank.head.loft_frontal_mm = hi;
}

/// Build the design the choices describe. Pure: same `Config`, same ring.
pub fn compose(cfg: &Config) -> RingDesign {
    compose_with(cfg, None)
}

/// Interactive equivalent of [`compose`]. Put uploaded artwork directly
/// into the caller's library. Use [`compose`] for a portable design file.
pub fn compose_preview(cfg: &Config, lib: &mut ringdesign_core::AlphaLibrary) -> RingDesign {
    compose_with(cfg, Some(lib))
}

fn compose_with(cfg: &Config, preview: Option<&mut ringdesign_core::AlphaLibrary>) -> RingDesign {
    let mut d = RingDesign::default();
    d.size = RingSize::new(cfg.size.clamp(SIZE_RANGE.0, SIZE_RANGE.1));
    d.name = if cfg.customer.trim().is_empty() {
        format!("{} ring", cfg.base.label())
    } else {
        format!("{} for {}", cfg.base.label(), cfg.customer.trim())
    };

    match cfg.base {
        Base::Court => {
            d.profile.apply_style(ProfileStyle::LowDome);
            d.profile.width_mm = cfg.width();
            d.profile.thickness_mm = 2.0;
        }
        Base::WideBand => {
            d.profile.apply_style(ProfileStyle::Flat);
            d.profile.width_mm = cfg.width();
            // Thick on purpose: the side faces carry lettering, and letter
            // strokes need to clear the sand's detail floor.
            d.profile.thickness_mm = 2.6;
            d.profile.flatten_sides();
        }
        Base::Cathedral => {
            d.profile.apply_style(ProfileStyle::DShape);
            d.profile.width_mm = cfg.width();
            d.profile.thickness_mm = 2.2;
            d.shank.kind = ShankKind::Cathedral;
        }
        Base::Wave => {
            d.profile.apply_style(ProfileStyle::DShape);
            d.profile.width_mm = cfg.width();
            d.profile.thickness_mm = 1.9;
            d.shank.kind = ShankKind::Wave;
            d.shank.waves = 1;
        }
        Base::Twist => {
            d.profile.apply_style(ProfileStyle::DShape);
            d.profile.width_mm = cfg.width();
            d.profile.thickness_mm = 2.0;
            d.shank.kind = ShankKind::Twist;
            d.shank.waves = 2;
        }
        Base::Split => {
            d.profile.apply_style(ProfileStyle::Flat);
            d.profile.width_mm = cfg.width();
            d.profile.thickness_mm = cfg.split_thickness_mm();
            d.profile.flatten_sides();
            d.shank.kind = ShankKind::Split;
        }
        _ => {
            let width = cfg.width();
            d.profile.apply_style(ProfileStyle::Flat);
            d.profile.width_mm = width;
            d.profile.thickness_mm = 2.0;
            d.profile.flatten_sides();
            d.shank.apply_signet(width);
            d.shank.head.outline = cfg.base.signet().unwrap_or_default();
            d.shank.head.fit_length_to(width);
            d.shank.head.fair_deg = 5.0;
            fill_shoulders(&mut d);
        }
    }
    if let Some((_, amount, _)) = cfg.shank_preset() {
        d.shank.amount = amount;
    }
    if cfg.needs_lost_wax() {
        CastProcess::LostWax.apply(&mut d.draft);
    }

    d.crisp_relief = cfg.has_face_artwork() || !cfg.engraving.trim().is_empty();
    let ctx = d.field_context();

    match cfg.stone {
        Stone::None => {}
        Stone::Solitaire { cut, mm } => {
            let mut seat = SeatPadLayer {
                theta_deg: TOP_DEG,
                v_mm: ctx.crest_v_mm,
                height_mm: 0.2 + collar_lift_mm(cfg, d.profile.thickness_mm),
                crown: 0.35,
                blend_mm: 2.4,
                style: SeatStyle::Boss,
                solid: if cfg.bezel { SolidKind::Bezel } else { SolidKind::Prong },
                ..Default::default()
            };
            seat.fit_stone(Gem { preview_tint: Some(cfg.stone_color.tint()), ..Gem::calibrated(cut, mm.clamp(2.0, 8.0)) });
            d.layers.layers.push(LayerEntry::new("Solitaire seat", Layer::SeatPad(seat)));
        }
        Stone::Eternity { mm } => {
            let mut run = SeatRunLayer::default();
            run.seat.solid = SolidKind::Bead;
            run.seat.height_mm = 0.12;
            run.seat.blend_mm = 0.3;
            run.bridge_mm = cfg.row_spacing.bridge_mm(d.draft.min_section_mm);
            run.seat.v_mm = ctx.crest_v_mm;
            run.gem = Gem { preview_tint: Some(cfg.stone_color.tint()), ..Gem::calibrated(GemCut::Round, mm.clamp(1.0, 3.0)) };
            run.solve_spacing(&ctx);
            let window = cfg.row_coverage.window(&mut run);
            d.layers.layers.push(LayerEntry::new("Eternity row", Layer::SeatRun(run)).with_window(window));
        }
    }

    if let Some(p) = cfg.pattern
        && let Some(&(alpha, repeats)) = PATTERNS.get(p)
    {
        let mut t = TilingLayer::default_for(alpha, &ctx);
        t.height_mm = 0.30;
        t.fit_to_side_faces(&ctx, SIDE_FACE_MIN_DRAFT_DEG);
        t.repeats_around = cfg.pattern_spacing.repeats(repeats);
        t.rows = 1;
        let mut e = LayerEntry::new(alpha, Layer::Tiling(t));
        // On a signet, keep the pattern off the head's own arc.
        if cfg.base.signet().is_some() {
            e.window = Window::except(TOP_DEG, 120.0);
        } else if cfg.pattern_below_split() {
            e.window = Window::except(TOP_DEG, 110.0);
        }
        d.layers.layers.push(e);
    }

    if cfg.milgrain && !cfg.has_face_artwork() {
        let beads = (ctx.circumference_mm / 0.55).round().max(24.0) as u32;
        d.layers.layers.push(LayerEntry::new(
            "Milgrain",
            Layer::Milgrain(MilgrainLayer {
                v_mm: ctx.crest_v_mm,
                bead_diameter_mm: 0.5,
                beads_around: beads,
                height_mm: 0.22,
                mirror: false,
            }),
        ));
    }

    let monogram = cfg.monogram.trim();
    if let Some(crest) = cfg.face_crest() {
        crests::engrave(&mut d, &ctx, crest, cfg.crest_scale);
    } else if cfg.artwork.is_some() {
        artwork::engrave(&mut d, &ctx, cfg, preview);
    } else if let Some(outline) = cfg.base.signet().filter(|_| !monogram.is_empty()) {
        d.texts.push(TextAlpha {
            name: "Monogram".into(),
            text: monogram.chars().take(MONOGRAM_MAX).collect(),
            font: cfg.font(),
            tracking: 0.04,
        });
        let letters = monogram.chars().count().min(MONOGRAM_MAX) as f64;
        // Share of the face's width between its middle and the middle of its broad part.
        let toward_broad = match outline {
            SignetOutline::Shield => 0.13,
            SignetOutline::Heart => 0.07,
            _ => 0.0,
        };
        let mut layer = DecalLayer::default();
        layer.alpha = "Monogram".into();
        layer.on_face = true;
        layer.feather_mm = 0.12;
        layer.decals = vec![Decal {
            theta_deg: TOP_DEG,
            v_mm: ctx.crest_v_mm - toward_broad * cfg.width() / ctx.station_stretch(TOP_DEG),
            size_mm: cfg.width() * (0.46 + 0.13 * (letters - 1.0)),
            rotation_deg: 180.0,
            height_mm: 0.5,
            flip: false,
        }];
        let mut e = LayerEntry::new("Monogram", Layer::Decals(layer));
        e.blend = Blend::Subtract;
        d.layers.layers.push(e);
    }

    let engraving = cfg.engraving.trim();
    if !engraving.is_empty()
        && cfg.base.has_sides()
        && let Some((lo, hi)) = ctx
            .side_faces(SIDE_FACE_MIN_DRAFT_DEG)
            .and_then(|f| f.wider())
    {
        let text = TextAlpha {
            name: "Engraving".into(),
            text: engraving.chars().take(ENGRAVING_MAX).collect(),
            font: cfg.font(),
            tracking: 0.06,
        };
        d.texts.push(text);
        // One free-placed stamp on the lower shoulder, sized to sit inside
        // the face: the raster is wide-short, so width follows the letter
        // count and the height is checked against the face's own span.
        let face_h = (hi - lo) * 0.8;
        let aspect = 0.22 + 0.03 * engraving.chars().count() as f64;
        let size = (face_h / 0.30 * aspect).clamp(4.0, ctx.circumference_mm * 0.42);
        let mut layer = DecalLayer::default();
        layer.alpha = "Engraving".into();
        layer.feather_mm = 0.25;
        // The (u, v) chart reads true from -Z, so a stamp on the high face
        // must mirror or the cast letters read backwards. Which face is the
        // wider one comes down to float noise on a symmetric band, so it is
        // read, never assumed.
        let low_face = 0.5 * (lo + hi) < ctx.crest_v_mm;
        layer.decals = vec![Decal {
            theta_deg: TOP_DEG + 180.0,
            v_mm: 0.5 * (lo + hi),
            size_mm: size,
            rotation_deg: 0.0,
            height_mm: 0.35,
            flip: !low_face,
        }];
        let mut e = LayerEntry::new("Engraving", Layer::Decals(layer));
        e.window.v_gate = VGate::SideFaces(
            ringdesign_core::field::SideFacePick::Wider,
        );
        d.layers.layers.push(e);
    }

    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use ringdesign_core::alpha::AlphaLibrary;
    use ringdesign_core::castability::{self, Verdict};
    use ringdesign_core::mesh::{build, BuildParams};

    /// Every base × every add-on family the UI can reach, held to the field
    /// verdict — a customer cannot compose an uncastable ring.
    #[test]
    fn every_offered_combination_is_castable() {
        let mut lib = AlphaLibrary::builtin();
        for &base in Base::ALL {
            // Two passes: the pattern-heavy dress and the engraved one —
            // reconcile makes them exclusive, so both must be proven.
            for engraved in [false, true] {
                let mut cfg = Config {
                    base,
                    stone: Stone::Solitaire { cut: GemCut::Round, mm: 5.0 },
                    pattern: Some(1),
                    milgrain: true,
                    engraving: if engraved { "Amor vincit".into() } else { String::new() },
                    script_font: true,
                    customer: "Test".into(),
                    ..Config::default()
                };
                cfg.reconcile();
                let d = compose(&cfg);
                d.bake_texts(&mut lib);
                let out = build(
                    &d,
                    &lib,
                    BuildParams { theta_steps: 160, profile_steps: 96, ..Default::default() },
                );
                assert!(out.report.validation.watertight, "{base:?} not watertight");
                let field = castability::attributed_field_report(&d, &lib, &d.draft, 144, 96);
                assert_ne!(
                    field.verdict,
                    Verdict::NotCastable,
                    "{base:?} engraved={engraved}: {:?}",
                    field.notes
                );
            }
        }
    }

    /// The corners the web page reaches: every base at the ends of its size and width ranges, bare and dressed.
    #[test]
    fn every_base_casts_at_the_ends_of_its_range() {
        let mut lib = AlphaLibrary::builtin();
        let mut bad = Vec::new();
        for &base in Base::ALL {
            let (lo, _, hi) = base.width_mm();
            for (size, width) in [(3.0, lo), (3.0, hi), (16.0, lo), (16.0, hi)] {
                for dress in 0..6 {
                    let mut cfg = Config { base, size, width_mm: Some(width), ..Config::default() };
                    match dress {
                        1 => cfg.stone = Stone::Solitaire { cut: GemCut::Pear, mm: 8.0 },
                        2 => cfg.stone = Stone::Eternity { mm: 2.5 },
                        3 => (cfg.pattern, cfg.milgrain) = (Some(1), true),
                        4 => cfg.engraving = "Memento mori 1987".into(),
                        5 => (cfg.stone, cfg.bezel) = (Stone::Solitaire { cut: GemCut::Oval, mm: 8.0 }, true),
                        _ => {}
                    }
                    let cfg = cfg.sanitized();
                    let d = compose(&cfg);
                    d.bake_texts(&mut lib);
                    let out = build(&d, &lib, BuildParams { theta_steps: 160, profile_steps: 96, ..Default::default() });
                    let field = castability::analyze_field(&d, &lib, &d.draft, 144, 96);
                    if !out.report.validation.watertight || !out.solids.notes.is_empty() || !cfg.needs_lost_wax() && field.verdict == Verdict::NotCastable {
                        bad.push(format!("{base:?} size {size} width {width} dress {dress}: watertight {} {:?} {:?}", out.report.validation.watertight, out.solids.notes, field.notes));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    #[test]
    fn outside_input_is_held_to_what_the_bench_offers() {
        let wild = Config {
            size: 900.0,
            metal: 99,
            stone: Stone::Solitaire { cut: GemCut::Round, mm: 1e9 },
            pattern: Some(77),
            engraving: "x\u{0}".repeat(500),
            width_mm: Some(f64::NAN),
            ..Config { base: Base::WideBand, ..Config::default() }
        }
        .sanitized();
        assert_eq!(wild.size, 16.0);
        assert!(wild.metal < ringdesign_core::metal::METALS.len());
        assert_eq!(wild.stone, Stone::Solitaire { cut: GemCut::Round, mm: 8.0 });
        let slim = Config { base: Base::Court, width_mm: Some(3.0), ..wild.clone() };
        assert_eq!(slim.stone_max_mm(), 5.5);
        assert_eq!(wild.pattern, None);
        assert_eq!(wild.engraving.chars().count(), 24);
        assert_eq!(wild.width(), 7.0);
    }

    #[test]
    fn a_monogram_cuts_metal_out_of_a_signet_face_only() {
        let volume = |cfg: &Config| {
            let mut lib = AlphaLibrary::builtin();
            let d = compose(cfg);
            d.bake_texts(&mut lib);
            let r = build(&d, &lib, BuildParams { theta_steps: 320, profile_steps: 128, ..Default::default() }).report;
            assert!(r.validation.watertight);
            r.volume_mm3
        };
        let bare = Config { base: Base::SignetRound, ..Config::default() };
        let cut = Config { monogram: "KA".into(), ..bare.clone() };
        assert!(volume(&cut) < volume(&bare) - 0.5);
        let band = Config { base: Base::Court, monogram: "KA".into(), ..Config::default() }.sanitized();
        assert!(band.monogram.is_empty());
    }

    #[test]
    fn no_offered_signet_or_split_has_a_thin_wall() {
        let lib = AlphaLibrary::builtin();
        let mut thin = Vec::new();
        for &base in Base::ALL.iter().filter(|b| b.signet().is_some() || **b == Base::Split) {
            let (lo, usual, hi) = base.width_mm();
            for (size, w) in [(9.0, lo), (16.0, lo), (16.0, usual), (16.0, hi)] {
                let d = compose(&Config { base, size, width_mm: Some(w), ..Config::default() });
                let wall = castability::analyze_field(&d, &lib, &d.draft, 144, 72).thinnest_wall_mm;
                if wall < 0.85 {
                    thin.push(format!("{base:?} size {size} width {w}: {wall:.2} mm"));
                }
            }
        }
        assert!(thin.is_empty(), "{}", thin.join("\n"));
    }

    #[test]
    fn no_offered_stone_reaches_the_finger() {
        let lib = AlphaLibrary::builtin();
        for &base in Base::ALL.iter().filter(|b| b.takes_stones()) {
            let (_, usual, hi) = base.width_mm();
            for &cut in SOLITAIRE_CUTS {
                for (w, bezel) in [(usual, true), (hi, true), (hi, false)] {
                    let cfg = Config { base, width_mm: Some(w), stone: Stone::Solitaire { cut, mm: 8.0 }, bezel, ..Config::default() }.sanitized();
                    let d = compose(&cfg);
                    let ring = ringdesign_core::render::finished(&d, &lib, BuildParams { theta_steps: 96, profile_steps: 48, ..Default::default() }).unwrap();
                    let low = ring.stones.iter().flat_map(|(m, _)| &m.vertices).map(|v| v.0.hypot(v.1) as f64).fold(f64::INFINITY, f64::min);
                    assert!(low - d.inner_radius_mm() > 0.5, "{base:?} {cut:?} width {w} collar {bezel}: {:.2} mm", low - d.inner_radius_mm());
                }
            }
        }
    }

    #[test]
    fn letters_no_font_draws_are_dropped() {
        let cfg = Config { base: Base::SignetOval, monogram: "愛K".into(), engraving: "永遠 Ada".into(), milgrain: true, ..Config::default() }.sanitized();
        assert_eq!((cfg.monogram.as_str(), cfg.engraving.as_str()), ("K", "Ada"));
        assert!(!cfg.milgrain, "beads would cross the letters");
    }

    #[test]
    fn the_sheet_says_what_was_ordered_and_how_it_casts() {
        let p = OrderParams { build: BuildParams { theta_steps: 192, profile_steps: 96, ..Default::default() }, letters: None, hero_px: 32, gif_frames: 1, gif_px: 32, wax: true };
        let cfg = Config { base: Base::SignetOval, monogram: "K&A".into(), gold_plated: true, ..Config::default() }.sanitized();
        let files = order_files(&cfg, &p, Some("KA-22222")).unwrap();
        let text = |name: &str| String::from_utf8(files.iter().find(|f| f.0 == name).unwrap().1.clone()).unwrap();
        let sheet = text("casting_sheet.html");
        for want in ["KA-22222", "24k gold plated over Silver 925", "K&amp;A (serif)", "lost-wax pattern"] {
            assert!(sheet.contains(want), "{want}");
        }
        assert!(!sheet.contains("sand-cast"));
        assert!(text("design.ring.json").contains("LostWax"));
    }

    /// An order saved before the newer choices existed still opens.
    #[test]
    fn an_older_order_still_reads() {
        let old = r#"{"base":"Court","size":7.0,"metal":0,"stone":"None","pattern":null,"milgrain":false,"engraving":"","script_font":false,"customer":"Ada"}"#;
        let cfg: Config = serde_json::from_str(old).unwrap();
        assert_eq!(cfg.width(), 4.0);
        assert!(!cfg.gold_plated);
    }

    /// The (u, v) chart reads true from -Z: an engraving stamp mirrors
    /// exactly when it sits on the high face, or its cast letters read
    /// backwards on the finished ring.
    #[test]
    fn engraving_reads_true_from_the_face_it_sits_on() {
        let mut cfg = Config {
            base: Base::WideBand,
            engraving: "Amor vincit".into(),
            ..Config::default()
        };
        cfg.reconcile();
        let d = compose(&cfg);
        let ctx = d.field_context();
        let e = d
            .layers
            .layers
            .iter()
            .find(|e| e.name == "Engraving")
            .expect("a wide band carries its engraving");
        let ringdesign_core::field::Layer::Decals(dl) = &e.layer else {
            panic!("engraving is a decal stamp")
        };
        let dec = &dl.decals[0];
        assert_eq!(dec.flip, !(dec.v_mm < ctx.crest_v_mm));
    }

    #[test]
    fn reconcile_strips_what_the_base_cannot_carry() {
        let mut cfg = Config {
            base: Base::SignetHeart,
            stone: Stone::Eternity { mm: 1.5 },
            pattern: Some(0),
            engraving: "hi".into(),
            ..Config::default()
        };
        cfg.reconcile();
        assert_eq!(cfg.stone, Stone::None);
        // A signet has side faces, so the engraving survives — and it
        // displaces the pattern rather than stacking on it.
        assert!(!cfg.engraving.is_empty());
        assert!(cfg.pattern.is_none());

        cfg.base = Base::Court;
        cfg.reconcile();
        assert!(cfg.pattern.is_none());
        assert!(cfg.engraving.is_empty());

        // Engraving displaces the pattern rather than stacking on it.
        let mut both = Config {
            base: Base::WideBand,
            pattern: Some(0),
            engraving: "hello".into(),
            ..Config::default()
        };
        both.reconcile();
        assert!(both.pattern.is_none());
    }

    #[test]
    fn the_config_round_trips_as_json() {
        let cfg = Config {
            base: Base::Split,
            stone: Stone::Eternity { mm: 1.5 },
            pattern: Some(2),
            customer: "Ada".into(),
            ..Config::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back.base, Base::Split);
        assert_eq!(back.customer, "Ada");
    }
}
