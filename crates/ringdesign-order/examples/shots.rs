//! Renders a few choices to PNG for a look: `cargo run --release --example shots -- <dir>`.
use ringdesign_core::{alpha::AlphaLibrary, mesh::BuildParams, render};
use ringdesign_order::{compose, Base, Config, Stone};

fn main() -> anyhow::Result<()> {
    let dir = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    use ringdesign_core::gem::GemCut::*;
    let stone = |base, cut, mm, bezel| Config { base, stone: Stone::Solitaire { cut, mm }, bezel, stone_color: ringdesign_order::StoneColor::Red, ..Config::default() };
    let row = |base, mm| Config { base, stone: Stone::Eternity { mm }, stone_color: ringdesign_order::StoneColor::Blue, ..Config::default() };
    let shots = [
        ("a", row(Base::Court, 1.5)),
        ("b", row(Base::Court, 2.5)),
        ("c", row(Base::WideBand, 2.0)),
        ("d", row(Base::Cathedral, 2.0)),
        ("e", row(Base::Split, 2.0)),
        ("f", Config { size: 3.0, ..row(Base::Court, 2.5) }),
        ("g", Config { size: 16.0, width_mm: Some(3.0), ..row(Base::Court, 2.5) }),
        ("h", Config { base: Base::Wave, ..stone(Base::Wave, Oval, 5.5, false) }),
    ];
    for (name, cfg) in shots {
        let cfg = cfg.sanitized();
        let mut lib = AlphaLibrary::builtin();
        let d = compose(&cfg);
        d.bake_texts(&mut lib);
        let f = render::finished(&d, &lib, BuildParams { theta_steps: 640, profile_steps: 256, ..Default::default() })?;
        println!("{name} volume {:.1} relief", f.metal.volume_mm3());
        render::write_png_parts(format!("{dir}/{name}-top.png"), &f.parts(cfg.metal_tint()), 0.0, 0.05, 420)?;
        render::write_png_parts(format!("{dir}/{name}.png"), &f.parts(cfg.metal_tint()), 0.55, 1.12, 420)?;
    }
    Ok(())
}
