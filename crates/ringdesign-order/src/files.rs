//! The files a finished order carries, built from the choices alone.

use crate::{compose, Config};
use ringdesign_core::alpha::AlphaLibrary;
use ringdesign_core::castability::CastProcess;
use ringdesign_core::refine::RefineParams;
use ringdesign_core::mesh::BuildParams;
use ringdesign_core::{library, render};

/// How an order is built: the full pass, or a small one for tests.
pub struct OrderParams {
    pub build: BuildParams,
    /// Refinement for face artwork, whose strokes cross a grid at a slant.
    pub letters: Option<RefineParams>,
    pub hero_px: usize,
    pub gif_frames: usize,
    pub gif_px: usize,
    /// Every ring is cast from wax, whatever a sand mould would make of it.
    pub wax: bool,
}

impl OrderParams {
    pub const FULL: OrderParams = OrderParams {
        build: BuildParams { theta_steps: 768, profile_steps: 256, min_wall_mm: 0.5, adaptive: false, refine: None, soften_mm: 0.0 },
        letters: Some(RefineParams { tolerance_mm: 0.004, normal_tolerance_deg: 9.0, base_cell_mm: 0.8, max_level: 6 }),
        hero_px: 1280,
        gif_frames: 36,
        gif_px: 480,
        wax: false,
    };
    /// The full pass for a shop that casts everything from wax.
    pub const WAX: OrderParams = OrderParams { wax: true, ..Self::FULL };
}

/// The thinnest wall a ring leaves the bench without a second look, mm.
const SAFE_WALL_MM: f64 = 0.8;

/// The casting sheet's first block: what was asked for, and a warning when a wall came out thin.
fn ordered(cfg: &Config, reference: Option<&str>, wall_mm: f64) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let mut h = String::from("<h2>Ordered</h2><table>");
    for (label, value) in reference.map(|r| ("Reference", r.to_string())).into_iter().chain(cfg.ordered()) {
        h.push_str(&format!("<tr><th>{label}</th><td>{}</td></tr>", esc(&value)));
    }
    h.push_str("</table>");
    if wall_mm < SAFE_WALL_MM {
        h.push_str(&format!("<p class=\"warn\">Thinnest wall is {wall_mm:.2} mm. Look at it before casting.</p>"));
    }
    h
}

/// The order's files as name and bytes: design, choices, sheet, STL, GLB, hero and turntable.
/// A ring that is not one closed solid, or will not cast, is refused.
/// `reference` names the request on the sheet.
pub fn order_files(cfg: &Config, p: &OrderParams, reference: Option<&str>) -> anyhow::Result<Vec<(&'static str, Vec<u8>)>> {
    cfg.validate_artwork()?;
    let mut lib = AlphaLibrary::builtin();
    let mut d = compose(cfg);
    if p.wax {
        CastProcess::LostWax.apply(&mut d.draft);
    }
    d.unpack_embedded(&mut lib);
    anyhow::ensure!(
        cfg.artwork.is_none() || lib.get(crate::artwork::ALPHA_NAME).is_some(),
        "the approved face artwork could not be loaded"
    );
    d.bake_all(&mut lib);
    let out = ringdesign_core::mesh::try_build(&d, &lib, BuildParams { refine: p.letters.filter(|_| cfg.has_face_artwork()).or(p.build.refine), ..p.build })?;
    if !out.report.validation.watertight {
        anyhow::bail!("the ring's mesh is not closed, so there is nothing to send to the bench");
    }
    let field = ringdesign_core::castability::attributed_field_report(&d, &lib, &d.draft, 192, 128);
    if d.draft.process == CastProcess::SandTwoPart && field.verdict == ringdesign_core::castability::Verdict::NotCastable {
        anyhow::bail!(
            "this ring will not release from a two-part sand mould, so there is nothing to send to the bench: {}",
            field.notes.join(" ")
        );
    }
    let stones = ringdesign_core::stones::report(&d, field.parting_z_mm);
    let dfm = ringdesign_core::dfm::findings_in(&d, &lib);
    let sheet = ringdesign_core::spec::html(
        &d,
        &out.report,
        &field,
        stones.as_ref(),
        &dfm,
        concat!("Build-a-Ring ", env!("CARGO_PKG_VERSION")),
    );
    let sheet = sheet.replacen("<h2>Cast check</h2>", &format!("{}<h2>Cast check</h2>", ordered(cfg, reference, field.thinnest_wall_mm)), 1);
    let sheet = if p.wax { sheet.replace("the sand's", "the wax's") } else { sheet };
    let finished = render::finished_from(&d, &lib, out);
    let tint = cfg.metal_tint();
    let roughness = cfg.finish.roughness();
    let mut parts = finished.parts(tint);
    for metal in parts.iter_mut().filter(|p| !p.gem) {
        metal.roughness = f64::from(roughness);
    }
    Ok(vec![
        ("design.ring.json", library::design_json(&d)?.into_bytes()),
        ("choices.json", serde_json::to_string_pretty(cfg)?.into_bytes()),
        ("casting_sheet.html", sheet.into_bytes()),
        ("ring.stl", ringdesign_core::stl::to_stl_binary(&finished.metal, &d.name)),
        ("ring.glb", ringdesign_core::gltf::to_glb_with_roughness(&finished.metal, &d.name, tint, roughness)),
        ("hero.png", render::png_parts_bytes(&parts, 0.55, 1.12, p.hero_px)?),
        ("turntable.gif", render::turntable_parts_gif_bytes(&parts, p.gif_frames, p.gif_px)?),
    ])
}
