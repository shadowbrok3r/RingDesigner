//! Component checks and an atomic assembly package. Reference stones are
//! included in the manifest and clearance check, excluded from metal exports.
use super::{AlphaLibrary, BuildParams, Evaluated, RingDesign, brep};
use crate::manufacturing::{
    self as mf,
    package::{escape, fingerprint},
};
use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::json;
use std::{fmt::Write, path::Path};

#[derive(Clone, Debug, Serialize)]
pub struct PairReport {
    pub a: u64,
    pub b: u64,
    pub interference_mm3: Option<f64>,
    pub required_clearance_mm: f64,
    pub clearance_estimate_mm: Option<f64>,
    pub note: String,
}
fn aabb_distance(a: &crate::Mesh, b: &crate::Mesh) -> f64 {
    let Some((al, ah)) = a.bounds() else {
        return f64::INFINITY;
    };
    let Some((bl, bh)) = b.bounds() else {
        return f64::INFINITY;
    };
    [
        (bl.0 - ah.0).max(al.0 - bh.0).max(0.0) as f64,
        (bl.1 - ah.1).max(al.1 - bh.1).max(0.0) as f64,
        (bl.2 - ah.2).max(al.2 - bh.2).max(0.0) as f64,
    ]
    .iter()
    .map(|v| v * v)
    .sum::<f64>()
    .sqrt()
}
pub fn inspect(d: &RingDesign, e: &Evaluated) -> Vec<PairReport> {
    let joints = d.cad.as_ref().map(|d| d.joints.as_slice()).unwrap_or(&[]);
    let mut reports = Vec::new();
    for (i, a) in e.components.iter().enumerate() {
        for b in e.components.iter().skip(i + 1) {
            let required = joints
                .iter()
                .find(|j| (j.a == a.id && j.b == b.id) || (j.a == b.id && j.b == a.id))
                .map_or(0.0, |j| j.clearance_mm);
            let lower = aabb_distance(&a.mesh, &b.mesh);
            let (interference, note) = if lower > 1e-6 {
                (Some(0.0), "Disjoint component bounds".to_string())
            } else if a.made.is_some() || b.made.is_some() || super::spline_faces(&a.body) + super::spline_faces(&b.body) > super::MAX_SPLINE_BOOLEAN_FACES {
                // A part a builder made is a mesh, and spline walls are slow in the kernel: csg measures the overlap.
                let solid = |c: &super::EvaluatedComponent| crate::csg::Solid { v: c.trace.positions.clone(), f: c.mesh.faces.clone() };
                match crate::csg::combine(&solid(a), &solid(b), crate::csg::Op::Intersect) {
                    Ok(common) => (Some(common.volume()), "Mesh intersection measured by csg".into()),
                    Err(crate::csg::Snag::Empty) => (Some(0.0), "No solid intersection; touching surfaces may remain".into()),
                    Err(err) => (None, format!("Intersection is unresolved: {err}")),
                }
            } else if a.body.faces.len() + b.body.faces.len() > 2000 {
                (
                    None,
                    "Complex surfaces: interference requires manual inspection".into(),
                )
            } else {
                match brep::combine(
                    a.body.clone(),
                    b.body.clone(),
                    brep::Operation::Intersection,
                    1e-6,
                ) {
                    Ok(body) if body.roots.is_empty() => (
                        Some(0.0),
                        "No solid intersection; touching surfaces may remain".into(),
                    ),
                    Ok(body) => match super::tessellate(&body, 0.02) {
                        Ok(m) => (
                            Some(m.volume_mm3()),
                            "Solid intersection measured by tessellation".into(),
                        ),
                        Err(err) => (None, format!("Intersection is unresolved: {err}")),
                    },
                    Err(err) => (None, format!("Intersection is unresolved: {err:?}")),
                }
            };
            reports.push(PairReport {a:a.id,b:b.id,interference_mm3:interference,required_clearance_mm:required,clearance_estimate_mm:Some(lower),note:format!("{note}. Clearance is an AABB lower bound: a bound below the target requires closer inspection.")});
        }
    }
    // The band is an anchor with no body here: a part joined to or cut from it meets it in the
    // build's resolve stage, on the swept mesh, which no B-rep intersection can measure.
    if let Some(band) = e.band {
        for c in e.components.iter().filter(|c| !c.settings.reference && c.attach != super::Attach::Separate) {
            let how = match c.attach {
                super::Attach::Join => "joined to",
                super::Attach::Cut => "cut from",
                super::Attach::Separate => continue,
            };
            reports.push(PairReport {
                a: band,
                b: c.id,
                interference_mm3: None,
                required_clearance_mm: 0.0,
                clearance_estimate_mm: None,
                note: format!("{} is {how} the procedural shank: the attachment is judged by the build (the resolve stage on the swept band), not by B-rep intersection.", c.name),
            });
        }
    }
    reports
}
pub fn manifest(d: &RingDesign, e: &Evaluated) -> serde_json::Value {
    // Attachments are to the band, so a ring of parts only lists none.
    let attachments = d.cad.as_ref().map(|doc| {
        let listed = if doc.band().is_some() { doc.attachments() } else { Vec::new() };
        listed.into_iter().map(|(id, attach, stage)| json!({"id": id, "attach": attach, "stage": stage})).collect::<Vec<_>>()
    });
    let parts=e.components.iter().map(|c|{
        let bytes=crate::stl::to_stl_binary(&c.mesh,&c.name);let mass=if c.settings.reference {None} else {crate::metal::find(&c.settings.material).map(|m|c.mesh.volume_mm3()*m.density/1000.0)};
        json!({"id":c.id,"name":c.name,"settings":c.settings,"units":"millimeter","stage":"nominal","volume_mm3":c.mesh.volume_mm3(),"grams":mass,"bounds":c.mesh.bounds().map(|(lo,hi)|[[lo.0,lo.1,lo.2],[hi.0,hi.1,hi.2]]),"geometry_fingerprint":format!("{:016x}",fingerprint(&bytes[80..])),"mesh":c.mesh.validate(),"local_wall":(!c.settings.reference).then(||super::measure::thickness(&c.mesh,c.settings.manufacturing.as_ref().map_or(d.draft.min_section_mm,|s|s.recipe.min_section_mm)))})
    }).collect::<Vec<_>>();
    json!({"format":"ringdesigner-assembly-v1","design":d.name,"nominal_size":d.size.display(),"units":"millimeter","components":parts,"pairs":inspect(d,e),"joints":d.cad.as_ref().map(|c|&c.joints),"band":e.band,"attachments":attachments,"features":e.features,"limits":["Components remain separate; total volume sums overlaps","Clearance bounds do not prove a seat fits a stone","A component recipe does not alter its nominal mesh; pattern files are separately identified","Attachments to the procedural shank are resolved by the build, not measured here"]})
}
fn threemf(e: &Evaluated, name: &str) -> Vec<u8> {
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\"><metadata name=\"Title\">{}</metadata><resources>",
        escape(name)
    );
    let mut ids = Vec::new();
    for (index, c) in e
        .components
        .iter()
        .filter(|c| !c.settings.reference)
        .enumerate()
    {
        let id = index + 1;
        ids.push(id);
        let _ = write!(
            xml,
            "<object id=\"{id}\" type=\"model\" name=\"{}\"><mesh><vertices>",
            escape(&c.name)
        );
        for p in &c.mesh.vertices {
            let _ = write!(xml, "<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", p.0, p.1, p.2);
        }
        xml.push_str("</vertices><triangles>");
        for f in &c.mesh.faces {
            let _ = write!(
                xml,
                "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>",
                f[0], f[1], f[2]
            );
        }
        xml.push_str("</triangles></mesh></object>");
    }
    xml.push_str("</resources><build>");
    for id in ids {
        let _ = write!(xml, "<item objectid=\"{id}\"/>");
    }
    xml.push_str("</build></model>");
    crate::threemf::zip_store(&[
        crate::threemf::Entry {name:"[Content_Types].xml".into(),data:b"<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"model\" ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/></Types>".to_vec()},
        crate::threemf::Entry {name:"_rels/.rels".into(),data:b"<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/></Relationships>".to_vec()},
        crate::threemf::Entry {name:"3D/3dmodel.model".into(),data:xml.into_bytes()},
    ])
}
fn section_svg(mesh: &crate::Mesh, axis: usize, offset: f64) -> String {
    let lines = super::measure::section(mesh, axis, offset);
    if lines.is_empty() {
        return "<p>Section plane misses this part.</p>".into();
    }
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for p in lines.iter().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let width = hi[0] - lo[0] + 4.0;
    let height = hi[1] - lo[1] + 7.0;
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\" viewBox=\"{} {} {width} {height}\">",
        lo[0] - 2.0,
        -hi[1] - 2.0
    );
    for line in lines {
        let _ = write!(
            svg,
            "<path d=\"M {} {} L {} {}\" fill=\"none\" stroke=\"#222\" stroke-width=\"0.1\"/>",
            line[0][0], -line[0][1], line[1][0], -line[1][1]
        );
    }
    let _ = write!(
        svg,
        "<text x=\"{}\" y=\"{}\" font-size=\"1.2\">{:.3} × {:.3} mm</text></svg>",
        lo[0],
        -lo[1] + 3.0,
        hi[0] - lo[0],
        hi[1] - lo[1]
    );
    svg
}
pub fn files(
    d: &RingDesign,
    lib: &AlphaLibrary,
    params: BuildParams,
) -> Result<mf::package::Package> {
    let evaluated = super::evaluate(d, lib, params)?;
    let mut manifest = manifest(d, &evaluated);
    let mut entries = Vec::new();
    let mut sheet = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>{}</title><style>body{{font:15px system-ui;margin:24px}}table{{border-collapse:collapse}}td,th{{padding:8px;border:1px solid #bbb}}</style><h1>{}</h1><p>Nominal assembly • {} • all dimensions millimeters</p><table><tr><th>Component</th><th>Material</th><th>Dimensions</th><th>Bench instructions</th></tr>",
        escape(&d.name),
        escape(&d.name),
        escape(&d.size.display())
    );
    for c in &evaluated.components {
        if !c.settings.reference {
            entries.push(crate::threemf::Entry {
                name: format!("component-{}-nominal.stl", c.id),
                data: crate::stl::to_stl_binary(&c.mesh, &c.name),
            });
            if let Some(setup) = &c.settings.manufacturing {
                let mut setup = setup.clone();
                setup.component = Some(c.id);
                let package = mf::package::files(d, lib, &setup, params, true)?;
                entries.extend(package.entries.into_iter().map(|e| crate::threemf::Entry {
                    name: format!("component-{}-pattern-review/{}", c.id, e.name),
                    data: e.data,
                }));
            }
        }
        let (lo, hi) = c.mesh.bounds().unwrap();
        write!(
            sheet,
            "<tr><td>#{} {}{}</td><td>{}</td><td>{:.3} × {:.3} × {:.3}</td><td>{}</td></tr>",
            c.id,
            escape(&c.name),
            if c.settings.reference {
                " (reference stone)"
            } else {
                ""
            },
            escape(&c.settings.material),
            hi.0 - lo.0,
            hi.1 - lo.1,
            hi.2 - lo.2,
            escape(&c.settings.bench_notes)
        )?;
    }
    sheet.push_str("</table><p>Reference stones are excluded from metal files. See manifest.json for component identities, measured intersections, clearance bounds, and joints.</p>");
    for pair in inspect(d, &evaluated) {
        write!(
            sheet,
            "<p>#{} / #{}: {}; intersection {:?} mm³</p>",
            pair.a,
            pair.b,
            escape(&pair.note),
            pair.interference_mm3
        )?;
    }
    if let Some(doc) = &d.cad {
        for joint in &doc.joints {
            write!(
                sheet,
                "<p>Joint #{} → #{}: {}; clearance {:.3} mm. {}</p>",
                joint.a,
                joint.b,
                escape(&joint.method),
                joint.clearance_mm,
                escape(&joint.notes)
            )?;
        }
    }
    for c in &evaluated.components {
        let (lo, hi) = c.mesh.bounds().unwrap();
        write!(
            sheet,
            "<h2>#{} {}</h2><p>XY cut at Z={:.3} mm; YZ cut at X={:.3} mm. Print at 100%.</p>{}{}",
            c.id,
            escape(&c.name),
            (lo.2 + hi.2) / 2.0,
            (lo.0 + hi.0) / 2.0,
            section_svg(&c.mesh, 2, ((lo.2 + hi.2) / 2.0) as f64),
            section_svg(&c.mesh, 0, ((lo.0 + hi.0) / 2.0) as f64)
        )?;
    }
    entries.push(crate::threemf::Entry {
        name: "assembly-nominal.3mf".into(),
        data: threemf(&evaluated, &d.name),
    });
    // STEP carries the whole ring: kernel bodies exact, the band and every part a builder made as faceted solids, the band's facets sized.
    let metal = evaluated.components.iter().filter(|c| !c.settings.reference);
    let band = d.band_is_procedural();
    let mut step = None;
    if band || metal.clone().next().is_some() {
        let sized = super::step::ring_sized(d, lib, params, super::step::BAND_TOLERANCE_MM, &d.name)?;
        manifest["step"] = json!({
            "summary": sized.summary(),
            "bytes": sized.text.len(),
            "band": sized.band.map(|b| json!({"built_facets": b.built, "written_facets": b.written, "deviation_mm": b.deviation_mm})),
        });
        step = Some(sized.summary());
        entries.push(crate::threemf::Entry { name: "assembly-nominal.step".into(), data: sized.text.into_bytes() });
    }
    // On a band a builder's joined or cut part is inside the band's own faceted solid.
    let apart = |c: &&super::EvaluatedComponent| c.made.is_some() && (!band || c.attach == super::Attach::Separate);
    let meshes: Vec<String> = band
        .then(|| "the band, with its cuts and the parts builders made on it".to_string())
        .into_iter()
        .chain(metal.filter(apart).map(|c| format!("#{} {}", c.id, escape(&c.name))))
        .collect();
    if !meshes.is_empty() {
        write!(sheet, "<p>In the STEP file each kernel part is an exact solid of its own, and these are faceted: {}.</p>", meshes.join("; "))?;
    }
    if let Some(said) = step {
        write!(sheet, "<p>assembly-nominal.step: {}.</p>", escape(&said))?;
    }
    entries.push(crate::threemf::Entry {
        name: "manifest.json".into(),
        data: serde_json::to_vec_pretty(&manifest)?,
    });
    entries.push(crate::threemf::Entry {
        name: "assembly-sheet.html".into(),
        data: sheet.into_bytes(),
    });
    let mut saved = d.clone();
    saved.embed_alphas(&mf::source_library(d, lib));
    entries.push(crate::threemf::Entry {
        name: "design.ring.json".into(),
        data: crate::library::design_json(&saved)?.into_bytes(),
    });
    Ok(mf::package::Package {
        report: manifest,
        entries,
    })
}
pub fn export(
    dir: &Path,
    d: &RingDesign,
    lib: &AlphaLibrary,
    params: BuildParams,
) -> Result<serde_json::Value> {
    ensure!(!dir.exists(), "Assembly destination already exists");
    let package = files(d, lib, params)?;
    package.write(dir)?;
    Ok(package.report)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad::{Component, Document, Feature, Operation};
    #[test]
    fn reference_stones_are_excluded_and_actual_overlap_is_located() {
        let mut doc = Document::default();
        for id in 1..=2 {
            doc.append(Feature {
                id,
                name: format!("Part {id}"),
                enabled: true,
                operation: Operation::Box { size: [4.0; 3] },
                component: Component {
                    reference: id == 2,
                    ..Default::default()
                },
            })
            .unwrap();
        }
        let mut d = RingDesign::default();
        d.cad = Some(doc);
        let e =
            super::super::evaluate(&d, &AlphaLibrary::builtin(), BuildParams::default()).unwrap();
        let r = inspect(&d, &e);
        assert!(r[0].interference_mm3.unwrap() > 63.9);
        assert!((super::super::combined(&e, false).volume_mm3() - 64.0).abs() < 1e-6);
        let zip = threemf(&e, "Test");
        assert!(zip.windows(12).any(|w| w == b"objectid=\"1\""));
        assert!(!zip.windows(12).any(|w| w == b"objectid=\"2\""));
    }
    #[test]
    fn the_assembly_step_carries_the_band_and_every_part_a_builder_made() {
        use crate::cad::{Attach, Placement, builders};
        use crate::gem::{Gem, GemCut};
        let lib = AlphaLibrary::builtin();
        let params = BuildParams { theta_steps: 128, profile_steps: 64, refine: None, ..Default::default() };
        // The claw solitaire with a loose bezel round a second stone and a spacer, both kept beside the band.
        let mut d = crate::cad::examples::design("claw-solitaire").unwrap();
        let doc = d.cad.as_mut().unwrap();
        let gem = Gem::calibrated(GemCut::Round, 3.0);
        doc.append(builders::stone_feature(5, gem, Placement::ring(270.0, builders::stand_off_mm("bezel", gem)))).unwrap();
        let mut bezel = builders::feature_on(6, "Loose bezel", builders::BEZEL, 5, serde_json::json!({}));
        bezel.component.attach = Attach::Separate;
        doc.append(bezel).unwrap();
        let spacer = Component { placement: Placement::ring(180.0, 2.0), ..Component::default() };
        doc.append(Feature { id: 7, name: "Spacer".into(), enabled: true, operation: Operation::Box { size: [1.5; 3] }, component: spacer }).unwrap();
        let package = files(&d, &lib, params).unwrap();
        let step = package.entries.iter().find(|e| e.name == "assembly-nominal.step").expect("a STEP file");
        let solids = crate::cad::step::read_solids(std::str::from_utf8(&step.data).unwrap()).unwrap();
        // The spacer exact; the band with its head and seat, and the loose bezel, faceted; neither stone is metal.
        assert_eq!(solids.iter().map(|s| (s.name.as_str(), s.faceted)).collect::<Vec<_>>(), [("Spacer", false), ("claw-solitaire", true), ("Loose bezel", true)]);
        assert_eq!(solids[0].faces, 6);
        let built = crate::mesh::try_build(&d, &lib, params).unwrap();
        let objects = crate::threemf::objects(&built, &d.name);
        for s in solids.iter().filter(|s| s.faceted) {
            let read = s.mesh.as_ref().unwrap();
            assert!(read.validate().watertight, "{}", s.name);
            let o = objects.iter().find(|o| o.name == s.name).unwrap_or_else(|| panic!("no object {}", s.name));
            let (a, b) = (read.volume_mm3(), o.mesh.volume_mm3());
            eprintln!("assembly STEP {}: {a:.4} mm³ read back against {b:.4} built", s.name);
            assert!((a - b).abs() < 5e-3 * b, "{}: {a} against {b}", s.name);
        }
        let sheet = package.entries.iter().find(|e| e.name == "assembly-sheet.html").unwrap();
        let sheet = String::from_utf8_lossy(&sheet.data).to_string();
        assert!(sheet.contains("these are faceted: the band, with its cuts and the parts builders made on it; #6 Loose bezel."), "{sheet}");
        // The band's facets sized within 0.01 mm of the build, said on the sheet and in the manifest.
        let said = &package.report["step"];
        let band = &said["band"];
        let (built, written, deviation) = (band["built_facets"].as_u64().unwrap(), band["written_facets"].as_u64().unwrap(), band["deviation_mm"].as_f64().unwrap());
        eprintln!("assembly STEP: {}", said["summary"]);
        assert!(written * 2 < built && deviation <= crate::cad::step::BAND_TOLERANCE_MM, "{band}");
        assert_eq!(said["bytes"].as_u64().unwrap() as usize, step.data.len());
        let summary = said["summary"].as_str().unwrap();
        assert!(summary.starts_with("1 exact and 2 faceted solids • ") && summary.contains("every vertex of the export build within"), "{summary}");
        assert!(sheet.contains(&format!("<p>assembly-nominal.step: {}.</p>", escape(summary))), "{sheet}");
    }

    #[test]
    fn a_part_on_the_band_is_judged_by_the_build_and_the_manifest_lists_the_attachments() {
        use crate::cad::{Attach, Boolean, Stage};
        let mut doc = Document::default();
        let add = |doc: &mut Document, id, operation, component| {
            doc.append(Feature { id, name: format!("Part {id}"), enabled: true, operation, component }).unwrap();
        };
        add(&mut doc, 0, Operation::Band, Component::default());
        add(&mut doc, 1, Operation::Cylinder { radius_mm: 2.0, height_mm: 1.0 }, Component { attach: Attach::Join, ..Default::default() });
        add(&mut doc, 2, Operation::Cylinder { radius_mm: 1.0, height_mm: 4.0 }, Component::default());
        add(&mut doc, 3, Operation::Boolean { a: 0, b: 2, kind: Boolean::Subtract }, Component { stage: Stage::Bench, ..Default::default() });
        add(&mut doc, 4, Operation::Sphere { radius_mm: 1.0 }, Component { reference: true, attach: Attach::Join, ..Default::default() });
        let mut d = RingDesign::default();
        d.cad = Some(doc);
        let e = super::super::evaluate(&d, &AlphaLibrary::builtin(), BuildParams::default()).unwrap();
        assert_eq!(e.band, Some(0));
        let r = inspect(&d, &e);
        // Three components pair among themselves, then the joined collar and the cut pilot against the band; the reference stone never.
        let against_band: Vec<&PairReport> = r.iter().filter(|p| p.a == 0).collect();
        assert_eq!(against_band.iter().map(|p| p.b).collect::<Vec<_>>(), vec![1, 3]);
        assert!(against_band.iter().all(|p| p.interference_mm3.is_none() && p.clearance_estimate_mm.is_none()));
        assert!(against_band[0].note.contains("joined to the procedural shank") && against_band[0].note.contains("judged by the build"), "{}", against_band[0].note);
        assert!(against_band[1].note.contains("cut from the procedural shank"), "{}", against_band[1].note);
        assert_eq!(r.len(), 3 + 2);
        let m = manifest(&d, &e);
        assert_eq!(m["band"], 0);
        assert_eq!(m["attachments"], serde_json::json!([{"id": 1, "attach": "join", "stage": "cast"}, {"id": 3, "attach": "cut", "stage": "bench"}]));
        assert_eq!(m["features"][0]["status"], "Ok");
        assert!(m["limits"].as_array().unwrap().iter().any(|l| l.as_str().unwrap().contains("resolved by the build")));
        // A ring of parts only has no band row and no attachments.
        let solo = crate::cad::examples::design("gallery").unwrap();
        let e = super::super::evaluate(&solo, &AlphaLibrary::builtin(), BuildParams::default()).unwrap();
        assert!(inspect(&solo, &e).iter().all(|p| p.interference_mm3.is_some() || p.note.contains("unresolved") || p.note.contains("manual")));
        let m = manifest(&solo, &e);
        assert!(m["band"].is_null() && m["attachments"].as_array().unwrap().is_empty());
    }
}
