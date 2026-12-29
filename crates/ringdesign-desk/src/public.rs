//! The public side: the designer's files from memory, and the quote form's one address.

use crate::store::{Request, Store};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::Router;
use ringdesign_order::Config;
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

const POLICY: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; style-src 'self' 'unsafe-inline'; \
    font-src 'self'; img-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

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

fn load(dir: &Path, under: &str, into: &mut HashMap<String, Asset>) -> anyhow::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let name = format!("{under}{}", e.file_name().to_string_lossy());
        if e.file_type()?.is_dir() {
            load(&e.path(), &format!("{name}/"), into)?;
            continue;
        }
        if name.ends_with(".br") {
            continue;
        }
        let plain = std::fs::read(e.path())?;
        let tight = std::fs::read(dir.join(format!("{}.br", e.file_name().to_string_lossy()))).ok().map(Bytes::from);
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
    let mut assets = HashMap::new();
    load(web, "", &mut assets)?;
    anyhow::ensure!(assets.contains_key("index.html"), "{} holds no index.html; run crates/ringdesign-web/build.sh", web.display());
    let desk = Arc::new(Desk { assets, store, builder, recent: Mutex::new(VecDeque::new()), hops });
    let page = Router::new()
        .route("/api/quote", post(quote))
        .fallback(get(asset))
        .layer(DefaultBodyLimit::max(16 * 1024))
        .with_state(desk);
    Ok(Router::new()
        .route(PREFIX, get(|| async { Redirect::permanent(concat!("/ring-designer", "/")) }))
        .nest(&format!("{PREFIX}/"), page.clone())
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
    let common = [
        (header::ETAG, a.tag.as_str()),
        (header::CACHE_CONTROL, "no-cache"),
        (header::VARY, "accept-encoding"),
        (header::CONTENT_SECURITY_POLICY, POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "strict-origin-when-cross-origin"),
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

#[derive(Deserialize)]
struct Ask {
    config: Config,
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
    let Ok(ask) = serde_json::from_slice::<Ask>(&body) else {
        return say(StatusCode::BAD_REQUEST, "That design didn't read right. Reload the page and try again.");
    };
    let (name, email) = (tidy(&ask.name, 80, false), tidy(&ask.email, 120, false));
    if name.is_empty() {
        return say(StatusCode::BAD_REQUEST, "Add your name so we know who to answer.");
    }
    if !looks_like_email(&email) {
        return say(StatusCode::BAD_REQUEST, "Add an email address we can send the price to.");
    }
    let submission: String = ask.submission.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(64).collect();
    if let Some(reference) = desk.store.known(&submission) {
        return axum::Json(serde_json::json!({ "reference": reference })).into_response();
    }
    if !desk.admit(&visitor(&headers, desk.hops)) {
        return say(StatusCode::TOO_MANY_REQUESTS, "That's a lot of rings at once. Try again in ten minutes.");
    }
    let store = desk.store.clone();
    let request = Request {
        name,
        email,
        notes: tidy(&ask.notes, 1500, true),
        config: ask.config.sanitized(),
        design: fragment(&ask.design),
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
