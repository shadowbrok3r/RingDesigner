//! `walls`: the thinnest wall of every signet and split shank. `stones`: how near each stone comes to the finger hole.

use ringdesign_core::{alpha::AlphaLibrary, castability, mesh::BuildParams, render};
use ringdesign_order::{compose, Base, Config, Stone, SOLITAIRE_CUTS};

fn walls(lib: &AlphaLibrary) {
    for &base in Base::ALL.iter().filter(|b| b.signet().is_some() || matches!(b, Base::Split)) {
        let (lo, usual, hi) = base.width_mm();
        for size in [3.0, 9.0, 12.5, 16.0] {
            let row: Vec<String> = [lo, 0.5 * (lo + usual), usual, hi]
                .iter()
                .map(|&w| {
                    let d = compose(&Config { base, size, width_mm: Some(w), ..Config::default() }.sanitized());
                    let f = castability::analyze_field(&d, lib, &d.draft, 144, 72);
                    format!("{w:.1}:{:.2}@{:.0} f{:.1}", f.thinnest_wall_mm, f.thinnest_wall_theta_deg, d.shank.head.loft_frontal_mm)
                })
                .collect();
            println!("{base:?} {size}: {}", row.join("  "));
        }
    }
}

fn stones(lib: &AlphaLibrary) {
    for &base in Base::ALL.iter().filter(|b| b.takes_stones()) {
        let (lo, usual, hi) = base.width_mm();
        if base.takes_row() {
            let row: Vec<String> = [(9.0, lo), (9.0, usual), (3.0, hi), (16.0, hi)]
                .iter()
                .map(|&(size, w)| {
                    let cfg = Config { base, size, width_mm: Some(w), stone: Stone::Eternity { mm: 2.5 }, ..Config::default() }.sanitized();
                    let d = compose(&cfg);
                    let r = render::finished(&d, lib, BuildParams { theta_steps: 288, profile_steps: 96, ..Default::default() }).unwrap();
                    let low = r.stones.iter().flat_map(|(m, _)| m.vertices.iter()).map(|v| v.0.hypot(v.1) as f64).fold(f64::INFINITY, f64::min);
                    format!("{:.2} ({})", low - d.inner_radius_mm(), cfg.stone.label())
                })
                .collect();
            println!("{base:?} row: {}", row.join("  "));
        }
        for &cut in SOLITAIRE_CUTS {
            for bezel in [false, true] {
                let row: Vec<String> = [(9.0, lo), (9.0, usual), (3.0, hi), (16.0, hi)]
                    .iter()
                    .map(|&(size, w)| {
                        let cfg = Config { base, size, width_mm: Some(w), stone: Stone::Solitaire { cut, mm: 8.0 }, bezel, ..Config::default() }.sanitized();
                        let d = compose(&cfg);
                        let r = render::finished(&d, lib, BuildParams { theta_steps: 96, profile_steps: 48, ..Default::default() }).unwrap();
                        let low = r.stones.iter().flat_map(|(m, _)| m.vertices.iter()).map(|v| v.0.hypot(v.1) as f64).fold(f64::INFINITY, f64::min);
                        format!("{:.2}", low - d.inner_radius_mm())
                    })
                    .collect();
                println!("{base:?} {cut:?} {}: {}", if bezel { "collar" } else { "claws" }, row.join("  "));
            }
        }
    }
}

fn split(lib: &AlphaLibrary) {
    for w in [5.0, 5.5, 6.0, 6.5, 7.0, 8.0] {
        let row: Vec<String> = [0.75, 0.65, 0.55, 0.45]
            .iter()
            .map(|&a| {
                let mut d = compose(&Config { base: Base::Split, size: 9.0, width_mm: Some(w), ..Config::default() });
                d.shank.amount = a;
                let f = castability::analyze_field(&d, lib, &d.draft, 720, 96);
                format!("{a}: {:.2}@{:.0}", f.thinnest_wall_mm, f.thinnest_wall_theta_deg)
            })
            .collect();
        println!("Split w{w}: {}", row.join("  "));
    }
}

fn main() {
    let lib = AlphaLibrary::builtin();
    match std::env::args().nth(1).as_deref() {
        Some("stones") => stones(&lib),
        Some("split") => split(&lib),
        _ => walls(&lib),
    }
}
