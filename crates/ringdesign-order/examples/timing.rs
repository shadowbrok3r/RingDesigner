//! Times each style, size, width and dress on its own: `cargo run --release --example timing -- [min_ms]`.
use ringdesign_core::{alpha::AlphaLibrary, castability, gem::GemCut, mesh, mesh::BuildParams};
use ringdesign_order::{compose, Base, Config, Stone};
use std::time::Instant;

fn main() {
    let floor: u128 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let mut lib = AlphaLibrary::builtin();
    for &base in Base::ALL {
        let (lo, _, hi) = base.width_mm();
        for (size, width) in [(3.0, lo), (16.0, hi)] {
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
                let d = compose(&cfg.sanitized());
                let t = Instant::now();
                d.bake_texts(&mut lib);
                let bake = t.elapsed().as_millis();
                let t = Instant::now();
                let _ = mesh::build(&d, &lib, BuildParams { theta_steps: 96, profile_steps: 64, ..Default::default() });
                let built = t.elapsed().as_millis();
                let t = Instant::now();
                let _ = castability::analyze_field(&d, &lib, &d.draft, 144, 96);
                let field = t.elapsed().as_millis();
                if bake + built + field >= floor {
                    println!("{base:?} size {size} width {width} dress {dress}: bake {bake} build {built} field {field}");
                }
            }
        }
    }
}
