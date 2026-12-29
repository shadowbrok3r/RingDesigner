//! Signet engravings. Each order names a catalogue item and the design
//! carries the actual SVG, so the metal does not depend on a web asset.

use ringdesign_core::field::{Blend, Decal, DecalLayer, FieldContext, Layer, LayerEntry};
use ringdesign_core::profile::{SignetHead, TOP_DEG};
use ringdesign_core::svg::SvgAlpha;
use ringdesign_core::RingDesign;
use serde::Serialize;

pub const REVISION: u8 = 1;
pub const SCALE: [u8; 3] = [70, 90, 100];

pub fn default_scale() -> u8 {
    SCALE[1]
}

#[derive(Serialize)]
pub struct Crest {
    pub id: &'static str,
    pub label: &'static str,
    pub name2: &'static str,
    pub gloss: &'static str,
    pub group: &'static str,
    pub fine_detail: bool,
    pub svg: &'static str,
}

// Names, identifiers and detail flags follow the shop's Kamon catalogue.
// These vectors were drawn for the engraved version of each motif.
pub const ALL: &[Crest] = &[
    Crest {
        id: "ichimonji-mitsuboshi", label: "Ichimonji ni mitsuboshi", name2: "一文字に三つ星",
        gloss: "The character 'one' above three stars", group: "celestial", fine_detail: false,
        svg: include_str!("../kamon/ichimonji-mitsuboshi.svg"),
    },
    Crest {
        id: "maru-ni-juji", label: "Maru ni juji", name2: "丸に十字",
        gloss: "Cross in a circle", group: "geometric", fine_detail: false,
        svg: include_str!("../kamon/maru-ni-juji.svg"),
    },
    Crest {
        id: "mitsu-uroko", label: "Mitsu-uroko", name2: "三つ鱗",
        gloss: "Three triangles (scales) stacked in a pyramid", group: "geometric", fine_detail: false,
        svg: include_str!("../kamon/mitsu-uroko.svg"),
    },
    Crest {
        id: "mitsuba-aoi", label: "Maru ni mitsuba aoi", name2: "丸に三つ葉葵",
        gloss: "Three hollyhock (wild ginger) leaves in a circle", group: "plant", fine_detail: true,
        svg: include_str!("../kamon/mitsuba-aoi.svg"),
    },
    Crest {
        id: "rokumonsen", label: "Rokumonsen", name2: "六文銭",
        gloss: "Six coins in two rows of three", group: "object", fine_detail: false,
        svg: include_str!("../kamon/rokumonsen.svg"),
    },
    Crest {
        id: "taiko-giri", label: "Taiko-giri", name2: "太閤桐",
        gloss: "Stylised paulownia of the Taiko (Toyotomi Hideyoshi)", group: "plant", fine_detail: false,
        svg: include_str!("../kamon/taiko-giri.svg"),
    },
    Crest {
        id: "takeda-bishi", label: "Takeda-bishi", name2: "武田菱",
        gloss: "Lozenge split into four diamonds", group: "geometric", fine_detail: false,
        svg: include_str!("../kamon/takeda-bishi.svg"),
    },
];

pub fn lookup(id: &str) -> Option<&'static Crest> {
    ALL.iter().find(|item| item.id == id)
}

/// The largest centred disc inside the outline, less the rim fillet and
/// a land for finishing. Slide its centre along the axis of symmetry so
/// the mark clears a heart's notch and the narrowing end of a shield.
pub(crate) fn seat(head: &SignetHead, width: f64) -> (f64, f64) {
    const N: usize = 128;
    let half_length = head.length_mm / 2.0;
    let edge: [_; N + 1] = std::array::from_fn(|i| {
        let t = i as f64 / N as f64;
        let (lo, hi) = head.outline.extent(t);
        (t * half_length, lo * width / 2.0, hi * width / 2.0)
    });
    let mut best = (0.0, 0.0);
    for i in 0..=N {
        let z = edge[0].1 + (edge[0].2 - edge[0].1) * i as f64 / N as f64;
        let r2 = edge.iter().fold(half_length * half_length, |r2, &(x, lo, hi)| {
            r2.min(x * x + (z - lo).powi(2).min((z - hi).powi(2)))
        });
        if r2 > best.1 {
            best = (z, r2);
        }
    }
    (best.0, (best.1.sqrt() - head.rim_round_mm - 0.35).max(0.0))
}

pub(crate) fn engrave(d: &mut RingDesign, ctx: &FieldContext, crest: &Crest, scale: u8) {
    let name = format!("Kamon · {} · v{REVISION}", crest.label);
    d.svgs.push(SvgAlpha { name: name.clone(), svg: crest.svg.into(), invert: false });
    let scale = f64::from(scale.clamp(SCALE[0], SCALE[2])) / 100.0;
    let depth_mm = if crest.fine_detail { 0.22 } else { 0.32 };
    cut_face(d, ctx, name, scale, depth_mm);
}

/// At the top of the ring, a half-turn puts alpha X to the viewer's
/// right (world +X) and alpha Y down (world +Z).
pub(crate) fn cut_face(d: &mut RingDesign, ctx: &FieldContext, name: String, scale: f64, depth_mm: f64) {
    let (z, radius) = seat(&d.shank.head, d.profile.width_mm);
    let v_mm = ctx.crest_v_mm + (z - ctx.across_mm(TOP_DEG, ctx.crest_v_mm)) / ctx.station_stretch(TOP_DEG);
    let decal = Decal {
        theta_deg: TOP_DEG,
        v_mm,
        size_mm: 2.0 * radius * scale,
        rotation_deg: 180.0,
        height_mm: depth_mm,
        flip: false,
    };
    let layer = DecalLayer {
        alpha: name.clone(),
        decals: vec![decal],
        on_face: true,
        feather_mm: 0.05,
        ..Default::default()
    };
    let mut entry = LayerEntry::new(name, Layer::Decals(layer));
    entry.blend = Blend::Subtract;
    d.layers.layers.push(entry);
}
