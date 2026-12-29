//! Customer studio, quote form, private review links and access-controlled workshop.

use crate::store::{ArtworkApproval, DifferentArtwork, Request, Store};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::Router;
use crate::Shop;
use ringdesign_order::{Base, Config, Stone};
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

/// The path the page also answers on, for hosts that share one address.
pub const PREFIX: &str = "/ring-designer";
const WINDOW: Duration = Duration::from_secs(600);
const PER_VISITOR: usize = 5;
const IN_ALL: usize = 600;
const QUOTE_LIMIT: usize = 16 * 1024;
// A 384 × 384 one-bit artwork mask adds exactly 24 KiB in base64.
const UPLOAD_LIMIT: usize = QUOTE_LIMIT + 24 * 1024;

const POLICY: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self' 'unsafe-inline'; \
    font-src 'self'; img-src 'self' blob:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

struct Asset {
    plain: Bytes,
    packed: Option<Bytes>,
    /// Brotli made by the page's build.
    tight: Option<Bytes>,
    kind: &'static str,
    tag: String,
}

struct Desk {
    assets: HashMap<String, Asset>,
    store: Arc<Store>,
    builder: UnboundedSender<String>,
    recent: Mutex<VecDeque<(Instant, String)>>,
    /// Proxies in front of this server; the visitor is that many from the right in `X-Forwarded-For`.
    hops: usize,
}

fn kind_of(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

// The process selects a storefront once. Neither a link nor the request body
// can re-enable the jeweler's settings on the Kings of Alchemy desk.
impl Shop {
    fn index(self, mut html: String) -> String {
        if self == Self::Jeweler {
            html = html
                .replace("data-shop=\"kings\"", "data-shop=\"jeweler\"")
                .replace("Kings of Alchemy", "Jeweler Studio")
                .replace("https://kingsofalchemy.com/", "./")
                .replace("<!-- stones-tab -->", r##"<button type="button" aria-controls="stone-section" aria-pressed="false"><svg><use href="#gem-icon"/></svg>Stones</button>"##)
                .replace("<!-- stones -->", include_str!("../../ringdesign-web/jeweler-stones.html"));
        }
        if crate::setting("QUOTE_DESK_PREVIEW", "0") == "1" {
            html = html.replacen("<html ", "<html data-preview ", 1);
        }
        html
    }
}

fn load(dir: &Path, under: &str, into: &mut HashMap<String, Asset>, shop: Shop) -> anyhow::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = format!("{under}{}", e.file_name().to_string_lossy());
        if e.file_type()?.is_dir() {
            load(&e.path(), &format!("{name}/"), into, shop)?;
            continue;
        }
        if name.ends_with(".br") {
            continue;
        }
        let (plain, tight) = if matches!(name.as_str(), "index.html" | "workshop.html" | "review.html") {
            // These documents depend on the storefront selected at startup.
            (shop.index(std::fs::read_to_string(e.path())?).into_bytes(), None)
        } else {
            (std::fs::read(e.path())?, std::fs::read(dir.join(format!("{}.br", e.file_name().to_string_lossy()))).ok().map(Bytes::from))
        };
        let packed = if name.ends_with(".woff2") {
            None
        } else {
            let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
            z.write_all(&plain)?;
            Some(z.finish()?).filter(|p| p.len() < plain.len()).map(Bytes::from)
        };
        // FNV-1a over the bytes names the version.
        let hash = plain.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3));
        into.insert(name.clone(), Asset { kind: kind_of(&name), tag: format!("\"{hash:016x}\""), plain: plain.into(), packed, tight });
    }
    Ok(())
}

pub fn router(web: &Path, store: Arc<Store>, builder: UnboundedSender<String>, hops: usize) -> anyhow::Result<Router> {
    // A side-by-side studio preview has its own directory on the same host.
    // Redirect the slashless URL there so relative modules and quotes stay together.
    let mount = crate::setting("QUOTE_DESK_MOUNT", PREFIX);
    anyhow::ensure!(
        mount.starts_with('/') && mount.len() > 1 && mount[1..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "QUOTE_DESK_MOUNT must be a single path like /ring-designer"
    );
    let folder = format!("{mount}/");
    let redirect = Redirect::permanent(&folder);
    let mut assets = HashMap::new();
    load(web, "", &mut assets, store.shop)?;
    anyhow::ensure!(assets.contains_key("index.html"), "{} holds no index.html; run crates/ringdesign-web/build.sh", web.display());
    let revisions = crate::revision::router(store.clone(), builder.clone(), &folder);
    let desk = Arc::new(Desk { assets, store, builder, recent: Mutex::new(VecDeque::new()), hops });
    let page = Router::new()
        .route("/api/quote", post(quote))
        .fallback(get(asset))
        .with_state(desk)
        .merge(revisions)
        .layer(DefaultBodyLimit::max(UPLOAD_LIMIT));
    Ok(Router::new()
        .route(&mount, get(move || std::future::ready(redirect.clone())))
        .nest(&folder, page.clone())
        .merge(page))
}

async fn asset(State(desk): State<Arc<Desk>>, uri: Uri, headers: HeaderMap) -> Response {
    let name = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        n => n,
    };
    let Some(a) = desk.assets.get(name) else {
        return (StatusCode::NOT_FOUND, "There is no page here.").into_response();
    };
    let private = matches!(name, "workshop.html" | "review.html");
    let common = [
        (header::ETAG, a.tag.as_str()),
        (header::CACHE_CONTROL, if private { "private, no-store" } else { "no-cache" }),
        (header::VARY, "accept-encoding"),
        (header::CONTENT_SECURITY_POLICY, POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, if private { "no-referrer" } else { "strict-origin-when-cross-origin" }),
    ];
    let has = |h: header::HeaderName, v: &str| headers.get(h).and_then(|x| x.to_str().ok()).is_some_and(|x| x.contains(v));
    if has(header::IF_NONE_MATCH, &a.tag) {
        return (StatusCode::NOT_MODIFIED, common).into_response();
    }
    if let Some(t) = a.tight.as_ref().filter(|_| has(header::ACCEPT_ENCODING, "br")) {
        return (common, [(header::CONTENT_TYPE, a.kind), (header::CONTENT_ENCODING, "br")], t.clone()).into_response();
    }
    match &a.packed {
        Some(p) if has(header::ACCEPT_ENCODING, "gzip") => {
            (common, [(header::CONTENT_TYPE, a.kind), (header::CONTENT_ENCODING, "gzip")], p.clone()).into_response()
        }
        _ => (common, [(header::CONTENT_TYPE, a.kind)], a.plain.clone()).into_response(),
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Confirmation {
    proof: String,
    rights: bool,
    placement: bool,
}

#[derive(Deserialize)]
struct Ask {
    config: Config,
    approval: Option<Confirmation>,
    #[serde(default)]
    design: String,
    name: String,
    email: String,
    #[serde(default)]
    notes: String,
    /// Left empty by people; filled by form robots.
    #[serde(default)]
    website: String,
    #[serde(default)]
    submission: String,
}

/// Validate the raw mask and placement before reconciliation can remove
/// incompatible options. The fingerprint covers the exact choices we keep.
fn approved_design(config: Config, approval: Option<Confirmation>) -> Result<(Config, Option<ArtworkApproval>), &'static str> {
    if config.artwork.is_none() {
        if approval.is_some() {
            return Err("The artwork is missing. Add it again and review the placement.");
        }
        return Ok((config.sanitized(), None));
    }
    let Some(Confirmation { proof, rights: true, placement: true }) = approval else {
        return Err("Confirm you have permission to use this artwork and approve its placement on the ring.");
    };
    config.validate_artwork().map_err(|_| "We couldn’t use this artwork on the ring. Add it again and check the placement.")?;
    let config = config.sanitized();
    if config.artwork_proof().as_deref() != Some(proof.as_str()) {
        return Err("The design has changed. Review the artwork on this ring and approve its placement again.");
    }
    let approval = ArtworkApproval { proof, rights: true, placement: true, approved_at: chrono::Utc::now() };
    Ok((config, Some(approval)))
}

/// Who a request counts against: an address, or an IPv6 network of 64 bits.
fn visitor(headers: &HeaderMap, hops: usize) -> String {
    let all: Vec<&str> = headers.get_all("x-forwarded-for").iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(',')).map(str::trim).collect();
    let Some(from) = all.len().checked_sub(hops.max(1)).and_then(|i| all.get(i)) else { return String::new() };
    match from.parse::<std::net::IpAddr>().map(|a| a.to_canonical()) {
        Ok(std::net::IpAddr::V6(a)) => format!("{:x}:{:x}:{:x}:{:x}::/64", a.segments()[0], a.segments()[1], a.segments()[2], a.segments()[3]),
        Ok(a) => a.to_string(),
        Err(_) => String::new(),
    }
}

fn say(status: StatusCode, text: &str) -> Response {
    (status, axum::Json(serde_json::json!({ "error": text }))).into_response()
}

fn tidy(s: &str, max: usize, lines: bool) -> String {
    s.chars().filter(|c| !c.is_control() || (lines && *c == '\n')).take(max).collect::<String>().trim().to_string()
}

fn looks_like_email(s: &str) -> bool {
    let Some((user, host)) = s.split_once('@') else { return false };
    !user.is_empty() && host.contains('.') && !host.starts_with('.') && !host.ends_with('.') && !host.contains('@') && !s.contains(|c: char| c.is_whitespace() || "<>\"(),;:\\".contains(c))
}

/// Keeps a design fragment only when it is the page's own plain query text.
fn fragment(s: &str) -> String {
    let ok = s.len() <= 600 && s.starts_with('#') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"#=&.-_%+*".contains(&b));
    if ok { s.to_string() } else { String::new() }
}

impl Desk {
    /// Counts a request, or refuses it when too many came in the window.
    fn admit(&self, visitor: &str) -> bool {
        let mut recent = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        while recent.front().is_some_and(|(t, _)| t.elapsed() > WINDOW) {
            recent.pop_front();
        }
        if recent.len() >= IN_ALL || recent.iter().filter(|(_, v)| v == visitor).count() >= PER_VISITOR {
            return false;
        }
        recent.push_back((Instant::now(), visitor.to_string()));
        true
    }
}

async fn quote(State(desk): State<Arc<Desk>>, headers: HeaderMap, body: Bytes) -> Response {
    // A form on another site cannot send JSON without the browser asking first.
    let json = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).is_some_and(|v| v.starts_with("application/json"));
    if !json {
        return say(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Send the design from the designer page.");
    }
    let ask = match serde_json::from_slice::<Ask>(&body) {
        Ok(ask) => ask,
        Err(e) if e.is_data() => return say(StatusCode::UNPROCESSABLE_ENTITY, "Check your design and any artwork, then try again."),
        Err(_) => return say(StatusCode::BAD_REQUEST, "That design didn't read right. Reload the page and try again."),
    };
    if body.len() > QUOTE_LIMIT && ask.config.artwork.is_none() {
        return say(StatusCode::PAYLOAD_TOO_LARGE, "This request is too large. Shorten your notes and try again.");
    }
    if desk.store.shop == Shop::Kings && (ask.config.base == Base::Cathedral || ask.config.stone != Stone::None || ask.config.bezel) {
        return say(StatusCode::UNPROCESSABLE_ENTITY, "Choose a signet or an unmounted band from this collection.");
    }
    let (name, email) = (tidy(&ask.name, 80, false), tidy(&ask.email, 120, false));
    if name.is_empty() {
        return say(StatusCode::BAD_REQUEST, "Add your name so we know who to answer.");
    }
    if !looks_like_email(&email) {
        return say(StatusCode::BAD_REQUEST, "Add an email address we can send the price to.");
    }
    let (config, approval) = match approved_design(ask.config, ask.approval) {
        Ok(verified) => verified,
        Err(message) => return say(StatusCode::UNPROCESSABLE_ENTITY, message),
    };
    // A link alone cannot reconstruct a private upload.
    let design = if approval.is_some() { String::new() } else { fragment(&ask.design) };
    let submission: String = ask.submission.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect();
    if !desk.store.known(&submission) && !desk.admit(&visitor(&headers, desk.hops)) {
        return say(StatusCode::TOO_MANY_REQUESTS, "That's a lot of rings at once. Try again in ten minutes.");
    }
    let store = desk.store.clone();
    let request = Request {
        name,
        email,
        notes: tidy(&ask.notes, 1500, true),
        config,
        approval,
        design,
        submission,
        suspect: !ask.website.trim().is_empty(),
    };
    let saved = tokio::task::spawn_blocking(move || store.save(request)).await;
    match saved {
        Ok(Ok((reference, new))) => {
            if new {
                let _ = desk.builder.send(reference.clone());
            }
            axum::Json(serde_json::json!({ "reference": reference })).into_response()
        }
        Ok(Err(e)) if e.is::<DifferentArtwork>() => say(StatusCode::UNPROCESSABLE_ENTITY, &e.to_string()),
        other => {
            eprintln!("a quote was not saved: {other:?}");
            say(StatusCode::INTERNAL_SERVER_ERROR, "We couldn't save that. Try again in a minute.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_is_private_and_bound_to_one_placement_even_on_retry() {
        // 384 columns at one bit per pixel = 64 base64 characters per row.
        let mut mask = "A".repeat(384 * 64);
        for row in 170..214 {
            mask.replace_range(row * 64 + 29..row * 64 + 35, "//////");
        }
        let mut design = Config {
            base: Base::SignetRound,
            artwork: Some(ringdesign_order::Artwork { mask, scale: 80, x: 7, y: -6, rotation: 0, depth: 240 }),
            ..Config::default()
        };
        let proof = design.artwork_proof().unwrap();
        let confirm = |rights, placement| Some(Confirmation { rights, placement, proof: proof.clone() });
        assert!(approved_design(design.clone(), None).is_err());
        assert!(approved_design(design.clone(), confirm(false, true)).is_err());
        assert!(approved_design(design.clone(), confirm(true, false)).is_err());

        let temp = crate::store::tests::Temp::new();
        let store = &temp.0;
        let send = |(config, approval)| store.save(Request {
            submission: "sample".into(), config, approval, ..Request::default()
        });
        let order = approved_design(design.clone(), confirm(true, true)).unwrap();
        let (reference, fresh) = send(order.clone()).unwrap();
        assert!(fresh);
        assert_eq!(send(order).unwrap(), (reference.clone(), false));
        let mut saved = store.get(&reference).unwrap();
        assert!(saved.approval_matches());
        saved.config.artwork.as_mut().unwrap().rotation = 25;
        assert!(!saved.approval_matches());
        design.artwork.as_mut().unwrap().x += 1;
        assert!(approved_design(design.clone(), confirm(true, true)).is_err());
        let new = Confirmation { proof: design.artwork_proof().unwrap(), rights: true, placement: true };
        assert!(send(approved_design(design, Some(new)).unwrap()).is_err());
        assert_eq!(store.get(&reference).unwrap().approval.unwrap().proof, proof);
    }

    #[test]
    fn emails_and_fragments_are_held_to_plain_ones() {
        for ok in ["a@b.co", "first.last+ring@shop.example"] {
            assert!(looks_like_email(ok), "{ok}");
        }
        for bad in ["", "a", "a@b", "@b.co", "a@.co", "a b@c.co", "a@b.co\"><x", "a@b.co,c@d.co", "a@@b.co"] {
            assert!(!looks_like_email(bad), "{bad}");
        }
        assert_eq!(fragment("#s=Court&x=Memento+mori%21"), "#s=Court&x=Memento+mori%21");
        for bad in ["javascript:alert(1)", "#\"onload=x", "s=Court", "#<b>"] {
            assert_eq!(fragment(bad), "", "{bad}");
        }
    }

    #[test]
    fn a_visitor_is_the_address_the_trusted_proxy_saw() {
        let from = |list: &str, hops| visitor(&HeaderMap::from_iter([(header::HeaderName::from_static("x-forwarded-for"), list.parse().unwrap())]), hops);
        assert_eq!(from("6.6.6.6, 203.0.113.9", 1), "203.0.113.9");
        assert_eq!(from("6.6.6.6, 203.0.113.9, 10.0.0.2", 2), "203.0.113.9");
        assert_eq!(from("2001:db8:1:2:aaaa::1", 1), from("2001:db8:1:2:bbbb::9", 1));
        assert_ne!(from("2001:db8:1:2::1", 1), from("2001:db8:1:3::1", 1));
        assert_eq!(from("::ffff:203.0.113.9", 1), "203.0.113.9");
        assert_eq!(from("nonsense", 1), "");
    }

    #[test]
    fn one_visitor_cannot_fill_the_inbox() {
        let t = crate::store::tests::Temp::new();
        let (builder, _keep) = tokio::sync::mpsc::unbounded_channel();
        let desk = Desk { assets: HashMap::new(), store: t.0.clone(), builder, recent: Mutex::new(VecDeque::new()), hops: 1 };
        assert_eq!((0..9).filter(|_| desk.admit("one")).count(), PER_VISITOR);
        assert!(desk.admit("two"));
        assert_eq!((0..900).filter(|i| desk.admit(&format!("v{i}"))).count(), IN_ALL - PER_VISITOR - 1);
    }
}
