//! Close-ups of a monogram at the page's resolution and at the casting file's: `letters <dir>`.
use ringdesign_core::{alpha::AlphaLibrary, mesh::BuildParams, refine::RefineParams, render};
use ringdesign_order::{compose, Base, Config};

fn main() -> anyhow::Result<()> {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    for (name, base, text, script) in [("heart", Base::SignetHeart, "HEH", false), ("shield", Base::SignetShield, "WMW", true), ("oval", Base::SignetOval, "KA", true)] {
        let cfg = Config { base, monogram: text.into(), script_font: script, ..Config::default() }.sanitized();
        let mut lib = AlphaLibrary::builtin();
        let d = compose(&cfg);
        let started = std::time::Instant::now();
        d.field_context();
        println!("{name} tables {:.0} ms", started.elapsed().as_secs_f64() * 1e3);
        d.bake_texts(&mut lib);
        let refined = |tolerance_mm, normal_tolerance_deg, max_level| Some(RefineParams { tolerance_mm, normal_tolerance_deg, base_cell_mm: 0.8, max_level });
        for (tag, theta_steps, profile_steps, refine) in [("file", 768, 256, None), ("fine", 1536, 384, None), ("tree", 0, 0, refined(0.006, 14.0, 5)), ("deep", 0, 0, refined(0.004, 9.0, 6))] {
            let started = std::time::Instant::now();
            let f = render::finished(&d, &lib, BuildParams { theta_steps, profile_steps, refine, ..Default::default() })?;
            println!("{name} {tag} {} faces tight {} {:.1}s", f.metal.faces.len(), f.metal.validate().watertight, started.elapsed().as_secs_f64());
            render::write_png_parts(format!("{dir}/{name}-{tag}.png"), &f.parts(cfg.metal_tint()), 0.0, 1.45, 1400)?;
        }
    }
    Ok(())
}
