//! Customer signet artwork. Only a fixed-size ink mask crosses the upload
//! boundary. The design carries the placed image, ready for desktop use.

use crate::{Config, Stone, crests};
use anyhow::{Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ringdesign_core::profile::SignetHead;
use ringdesign_core::{Alpha, AlphaLibrary, EmbeddedAlpha, FieldContext, RingDesign};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const SIDE: usize = 384;
const BYTES: usize = SIDE * SIDE / 8;
const RADIUS: f64 = 190.0;
const MAX_PERIMETER: usize = 16_384;

// A single key keeps the studio's long-lived library bounded. Unpacking
// the design replaces the previous raster even when the name is unchanged.
pub(crate) const ALPHA_NAME: &str = "Customer artwork";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Artwork {
    /// Standard base64 of 384 × 384 bits, row-major, high bit first. Ink = 1.
    pub mask: String,
    /// Percent of the usable diameter.
    pub scale: u8,
    /// Percent of the usable radius, right and down in the top view.
    pub x: i16,
    pub y: i16,
    /// Degrees clockwise in that view.
    pub rotation: i16,
    /// Engraving depth in micrometres.
    pub depth: u16,
}

// Avoid putting a private image in diagnostics for the surrounding Config.
impl std::fmt::Debug for Artwork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Artwork")
            .field("scale", &self.scale)
            .field("x", &self.x)
            .field("y", &self.y)
            .field("rotation", &self.rotation)
            .field("depth", &self.depth)
            .finish_non_exhaustive()
    }
}

fn ink(bytes: &[u8], i: usize) -> bool {
    bytes[i / 8] & (0x80 >> (i % 8)) != 0
}

impl Artwork {
    pub(crate) fn depth_mm(&self) -> f64 {
        f64::from(self.depth) / 1000.0
    }

    fn checked_mask(&self, cfg: &Config) -> Result<Vec<u8>> {
        ensure!(cfg.base.signet().is_some(), "Uploaded artwork needs a signet face.");
        ensure!(
            cfg.crest.is_none() && cfg.monogram.trim().is_empty() && cfg.stone == Stone::None && !cfg.milgrain,
            "Remove the crest, monogram, stones or beads before adding artwork."
        );
        ensure!((20..=100).contains(&self.scale), "Artwork scale must be 20–100%.");
        let (x, y) = (i64::from(self.x), i64::from(self.y));
        ensure!(
            x * x + y * y <= (100 - i64::from(self.scale)).pow(2),
            "Move the artwork closer to the centre or reduce its size."
        );
        ensure!((-180..=180).contains(&self.rotation), "Artwork rotation must be between −180° and 180°.");
        ensure!(
            (150..=350).contains(&self.depth) && self.depth % 10 == 0,
            "Artwork depth must be 0.15–0.35 mm in 0.01 mm steps."
        );

        // BYTES is divisible by three. Exactly this many bytes decoded at
        // exactly this length also rules out alternate padded encodings.
        ensure!(self.mask.len() == BYTES / 3 * 4, "Invalid artwork mask length.");
        let bytes = STANDARD.decode(&self.mask).map_err(|_| anyhow::anyhow!("Invalid artwork mask encoding."))?;
        ensure!(bytes.len() == BYTES, "Invalid artwork mask size.");
        let (mut count, mut perimeter) = (0, 0);
        for i in 0..SIDE * SIDE {
            if !ink(&bytes, i) {
                continue;
            }
            count += 1;
            // Allow a rasterized boundary pixel's half-diagonal. Even at
            // this tolerance the entire outermost row and column are empty.
            let dx = (i % SIDE) as f64 - 191.5;
            let dy = (i / SIDE) as f64 - 191.5;
            ensure!(dx * dx + dy * dy <= (RADIUS + 0.75).powi(2), "Keep the artwork inside the circular guide.");
            // The clear outer border makes all four neighbours valid.
            for j in [i - SIDE, i + SIDE, i - 1, i + 1] {
                perimeter += usize::from(!ink(&bytes, j));
            }
            ensure!(perimeter <= MAX_PERIMETER, "Simplify the artwork or remove background noise.");
        }
        ensure!(count >= 16, "Artwork needs at least 16 ink pixels.");
        Ok(bytes)
    }
}

impl Config {
    /// Check raw requests before sanitizing, so an invalid engraving cannot
    /// silently become an order for a plain ring.
    pub fn validate_artwork(&self) -> Result<()> {
        if let Some(art) = &self.artwork {
            art.checked_mask(self)?;
        }
        Ok(())
    }

    /// Diameter at 100%, also available before the customer picks an image.
    pub fn artwork_diameter_mm(&self) -> Option<f64> {
        let mut head = SignetHead { outline: self.base.signet()?, ..Default::default() };
        head.fit_length_to(self.width());
        Some(2.0 * crests::seat(&head, self.width()).1)
    }

    /// Match a proof to the design without including the name added by the
    /// shop. The typed structs serialize in field order on both targets.
    /// Bump the revision when that wire format or the placement rules change.
    pub fn artwork_proof(&self) -> Option<String> {
        self.artwork.as_ref()?;
        self.validate_artwork().ok()?;
        let mut cfg = self.clone().sanitized();
        cfg.customer.clear();
        let mut digest = Sha256::new();
        digest.update(b"RingDesigner artwork v1\0");
        digest.update(serde_json::to_vec(&cfg).ok()?);
        Some(format!("v1-{:x}", digest.finalize()))
    }
}

// Half-pixel sample pitch, with a clear apron beyond the 190 px seat so
// the decal's edge feather never attenuates a mark at the maximum scale.
const HALF_SPAN: f64 = 194.0;
const GRID: usize = 777; // 2 * HALF_SPAN * 2 + 1, including both endpoints.

fn placed(art: &Artwork, bytes: &[u8]) -> Alpha {
    let data = (0..SIDE * SIDE).map(|i| f32::from(ink(bytes, i))).collect();
    let src = Alpha::new(ALPHA_NAME, SIDE, SIDE, data);
    let scale = f64::from(art.scale) / 100.0;
    let cx = RADIUS * f64::from(art.x) / 100.0;
    let cy = RADIUS * f64::from(art.y) / 100.0;
    let (sin, cos) = f64::from(art.rotation).to_radians().sin_cos();
    let span = (SIDE - 1) as f64 * scale;
    let pitch = 2.0 * HALF_SPAN / (GRID - 1) as f64;
    // Subsample when shrinking to less than one destination texel per
    // source pixel. At the smallest scale this needs only 3 × 3 taps.
    let n = (pitch / scale).ceil() as usize;
    let offset = |i: usize| ((i as f64 + 0.5) / n as f64 - 0.5) * pitch;
    let mut data = vec![0.0; GRID * GRID];
    let reach = (RADIUS + 2.0) * scale + pitch;
    for (i, value) in data.iter_mut().enumerate() {
        let x = (i % GRID) as f64 * pitch - HALF_SPAN - cx;
        let y = (i / GRID) as f64 * pitch - HALF_SPAN - cy;
        if x.abs() > reach || y.abs() > reach {
            continue;
        }
        for j in 0..n {
            for k in 0..n {
                let (u, v) = (x + offset(k), y + offset(j));
                // Inverse of a clockwise rotation in the Y-down top view.
                *value += src.sample(0.5 + (cos * u + sin * v) / span, 0.5 + (cos * v - sin * u) / span);
            }
        }
        *value /= (n * n) as f32;
    }
    Alpha::new(ALPHA_NAME, GRID, GRID, data)
}

pub(crate) fn engrave(d: &mut RingDesign, ctx: &FieldContext, cfg: &Config, preview: Option<&mut AlphaLibrary>) {
    let Some(art) = &cfg.artwork else { return };
    let Ok(bytes) = art.checked_mask(cfg) else { return };
    let mut alpha = placed(art, &bytes);
    if let Some(lib) = preview {
        // Match the saved PNG's 16-bit levels without encoding or decoding it.
        for v in &mut alpha.data {
            *v = (*v * 65535.0).round() / 65535.0;
        }
        lib.insert(alpha);
    } else {
        let Ok(png) = alpha.to_png16() else { return };
        d.embedded.push(EmbeddedAlpha { name: ALPHA_NAME.into(), png: STANDARD.encode(png) });
    }
    crests::cut_face(d, ctx, ALPHA_NAME.into(), HALF_SPAN / RADIUS, art.depth_mm());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Base, compose, compose_preview};
    use ringdesign_core::library;

    // An off-centre mark lets these checks distinguish flipping from rotation.
    fn signet() -> Config {
        let mut bits = vec![0; BYTES];
        for y in 164..220 {
            for x in 256..320 {
                let i = y * SIDE + x;
                bits[i / 8] |= 128 >> (i % 8);
            }
        }
        Config {
            base: Base::SignetRound,
            width_mm: Some(15.0),
            artwork: Some(Artwork {
                mask: STANDARD.encode(bits),
                scale: 70,
                x: 14,
                y: -8,
                rotation: 90,
                depth: 270,
            }),
            ..Config::default()
        }
    }

    #[test]
    fn proof_follows_the_engraving_and_ring_but_not_the_contact_name() {
        let original = signet();
        let id = original.artwork_proof().unwrap();
        let mut changed = original.clone();
        changed.customer = "Studio sample".into();
        assert_eq!(changed.artwork_proof().unwrap(), id);
        changed.size += 0.5;
        assert_ne!(changed.artwork_proof().unwrap(), id);
        for edit in 0..6 {
            let mut changed = original.clone();
            let a = changed.artwork.as_mut().unwrap();
            match edit {
                0 => a.x += 1,
                1 => a.y -= 1,
                2 => a.scale -= 1,
                3 => a.rotation += 1,
                4 => a.depth += 10,
                _ => {
                    let mut bits = STANDARD.decode(&a.mask).unwrap();
                    bits[180 * SIDE / 8 + 34] = 0;
                    a.mask = STANDARD.encode(bits);
                }
            }
            assert_ne!(changed.artwork_proof().unwrap(), id);
        }
    }

    #[test]
    fn uploaded_artwork_cannot_be_approved_outside_the_usable_seat() {
        for edit in 0..10 {
            let mut cfg = signet();
            let a = cfg.artwork.as_mut().unwrap();
            match edit {
                0 => cfg.base = Base::Court,
                1 => cfg.monogram = "K".into(),
                2 => cfg.crest = Some("mitsuba-aoi".into()),
                3 => a.x = 30, // y is still -8
                4 => a.y = i16::MIN,
                5 => a.depth = 351,
                6 => a.mask = "bad".into(),
                7 => a.mask = STANDARD.encode(vec![0; BYTES]),
                8 => a.mask = STANDARD.encode(vec![255; BYTES]),
                _ => {
                    let mut noise = vec![0; BYTES];
                    noise[110 * SIDE / 8..270 * SIDE / 8].chunks_exact_mut(SIDE / 8)
                        .for_each(|row| row[16..32].fill(0b10101010));
                    a.mask = STANDARD.encode(noise);
                }
            }
            assert!(cfg.validate_artwork().is_err(), "invalid option {edit}");
            assert!(cfg.artwork_proof().is_none());
        }
    }

    #[test]
    fn preview_and_reopened_design_have_the_same_transformed_ink_and_depth() {
        let cfg = signet();
        let mut live = AlphaLibrary::default();
        let d = compose_preview(&cfg, &mut live);
        let portable = library::design_json(&compose(&cfg)).unwrap();
        let loaded = library::load_design_str(&portable).unwrap();
        let mut reopened = AlphaLibrary::default();
        loaded.unpack_embedded(&mut reopened);
        assert_eq!(serde_json::to_value(&d.layers).unwrap(), serde_json::to_value(&loaded.layers).unwrap());
        let a = live.get(ALPHA_NAME).unwrap();
        assert_eq!(a.data, reopened.get(ALPHA_NAME).unwrap().data);
        // A mark to the right moves down when turned clockwise, then shifts
        // with its centre. Coordinates use the decal's small outer apron.
        let x = 0.5 + 0.14 * RADIUS / (2.0 * HALF_SPAN);
        let y = 0.5 + (96.0 * 0.70 - 0.08 * RADIUS) / (2.0 * HALF_SPAN);
        assert!(a.sample(x, y) > 0.99);
        assert!(a.sample(x, 1.0 - y) < 0.01);
        let ringdesign_core::field::Layer::Decals(layer) = &loaded.layers.layers[0].layer else { panic!() };
        assert!(layer.on_face);
        assert_eq!(layer.decals[0].height_mm, 0.27);
        assert_eq!(loaded.layers.layers[0].blend, ringdesign_core::field::Blend::Subtract);
    }
}
