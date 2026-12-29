//! The private side: every quote request, its files, and a way back into its design.

use crate::store::{Files, Quote, Store, FILES};
use axum::extract::{Path, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use std::fmt::Write;
use std::sync::Arc;

pub const PREFIX: &str = "/ring-quotes";

struct Desk {
    store: Arc<Store>,
    page_url: String,
}

const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:; base-uri 'none'; frame-ancestors 'none'";

const STYLE: &str = "body{margin:0;background:#000;color:#e2e4e3;font:18px/1.5 system-ui,sans-serif}main{max-width:1000px;margin:auto;padding:32px 20px}\
a{color:inherit}h1{font-size:1.7rem;margin:0 0 20px}ul{list-style:none;margin:0;padding:0}li{border-top:1px solid #3b3e40}\
li a{display:grid;grid-template-columns:96px 1fr;gap:18px;align-items:center;padding:14px 0;text-decoration:none}li a:hover b{text-decoration:underline}\
li img,li i{width:96px;height:96px;object-fit:cover;background:#15171a;display:block}span{color:#a9adae;display:block}\
.two{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:32px}.two img{width:100%;display:block;margin-bottom:8px}\
dl{display:grid;grid-template-columns:auto 1fr;gap:6px 18px;margin:0 0 24px}dt{color:#a9adae}dd{margin:0;white-space:pre-wrap;overflow-wrap:anywhere}\
p a{display:inline-block;margin:0 18px 8px 0;padding:6px 0}@media(max-width:700px){.two{grid-template-columns:1fr}}";

fn esc(s: &str) -> String {
    s.chars().fold(String::with_capacity(s.len()), |mut o, c| {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
        o
    })
}

/// Percent-encodes everything in an address but plain letters, digits and `@.-_+`.
fn mail(s: &str) -> String {
    s.bytes().fold(String::new(), |mut o, b| {
        if b.is_ascii_alphanumeric() || b"@.-_+".contains(&b) {
            o.push(b as char);
        } else {
            let _ = write!(o, "%{b:02X}");
        }
        o
    })
}

/// Whether a request came from this machine by name, or from someone signed in to the tailnet.
fn is_ours(headers: &HeaderMap) -> bool {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    let name = host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(host.as_str(), |(n, _)| n);
    match name {
        "localhost" | "127.0.0.1" => !headers.contains_key("x-forwarded-for"),
        n => n.ends_with(".ts.net") && headers.get("tailscale-user-login").is_some_and(|v| !v.is_empty()),
    }
}

async fn guard(request: Request, next: Next) -> Response {
    if is_ours(request.headers()) { next.run(request).await } else { (StatusCode::FORBIDDEN, "This page is private.").into_response() }
}

fn page(title: &str, body: &str) -> Response {
    let html = format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>{}</title><style>{STYLE}</style><main>{body}</main></html>",
        esc(title)
    );
    ([(header::CONTENT_SECURITY_POLICY, POLICY), (header::CACHE_CONTROL, "no-store"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], Html(html)).into_response()
}

pub fn router(store: Arc<Store>, page_url: String) -> Router {
    let inner = Router::new()
        .route("/", get(list))
        .route("/{reference}/", get(detail))
        .route("/{reference}/{file}", get(file))
        .with_state(Arc::new(Desk { store, page_url }));
    Router::new()
        .route(PREFIX, get(|| async { axum::response::Redirect::permanent("/ring-quotes/") }))
        .nest(&format!("{PREFIX}/"), inner.clone())
        .merge(inner)
        .layer(from_fn(guard))
}

fn when(q: &Quote) -> String {
    q.received.with_timezone(&chrono::Local).format("%b %-d, %Y at %-I:%M %p").to_string()
}

async fn list(State(desk): State<Arc<Desk>>) -> Response {
    let all = desk.store.list();
    let mut body = String::from("<h1>Ring quotes</h1>");
    if all.is_empty() {
        body.push_str("<p>No requests yet. They show up here as soon as someone asks for a price.</p>");
    }
    body.push_str("<ul>");
    for q in &all {
        let r = &q.reference;
        let picture = match desk.store.files(r) {
            Files::Ready => format!("<img src=\"{r}/hero.png\" alt=\"\" loading=lazy>"),
            _ => "<i></i>".into(),
        };
        let _ = write!(
            body,
            "<li><a href=\"{r}/\">{picture}<div><b>{}</b><span>{}, size {}, {}</span><span>{r}, {}</span></div></a></li>",
            esc(&q.name),
            esc(q.config.base.label()),
            q.config.size,
            esc(&q.config.metal_label()),
            format!("{}{}", when(q), if q.suspect { ". Might be spam" } else { "" })
        );
    }
    body.push_str("</ul>");
    page("Ring quotes", &body)
}

async fn detail(State(desk): State<Arc<Desk>>, Path(reference): Path<String>) -> Response {
    let Some(q) = desk.store.get(&reference) else {
        return (StatusCode::NOT_FOUND, page("Not found", "<h1>No such quote</h1><p><a href=\"../\">All quotes</a></p>")).into_response();
    };
    let mut body = format!("<p><a href=\"../\">All quotes</a></p><h1>{} from {}</h1><div class=two><div>", esc(&q.reference), esc(&q.name));
    match desk.store.files(&reference) {
        Files::Ready => body.push_str("<img src=\"hero.png\" alt=\"The ring as designed\"><img src=\"turntable.gif\" alt=\"The ring turning\">"),
        Files::Building if desk.store.crowded() => body.push_str("<p>The disk is nearly full, so the files are waiting. Free some space and they build on their own.</p>"),
        Files::Building => body.push_str("<p>The files are still being built. Reload in a few seconds.</p>"),
        Files::Failed => {
            let _ = write!(body, "<p>The files could not be built: {}</p>", esc(&desk.store.failure(&reference)));
        }
    }
    let _ = write!(body, "</div><div><dl><dt>Email</dt><dd><a href=\"mailto:{3}?subject=Your%20ring%20design%20{1}\">{0}</a></dd><dt>Received</dt><dd>{2}</dd>", esc(&q.email), esc(&q.reference), when(&q), mail(&q.email));
    if q.suspect {
        body.push_str("<dt>Spam?</dt><dd>This one filled in a field people don't see. It may be a robot.</dd>");
    }
    if !q.notes.is_empty() {
        let _ = write!(body, "<dt>Notes</dt><dd>{}</dd>", esc(&q.notes));
    }
    for (label, value) in q.config.ordered() {
        let _ = write!(body, "<dt>{label}</dt><dd>{}</dd>", esc(&value));
    }
    body.push_str("</dl><p>");
    if !q.design.is_empty() {
        let _ = write!(body, "<a href=\"{}{}\">Open in the designer</a>", esc(&desk.page_url), esc(&q.design));
    }
    if desk.store.files(&reference) == Files::Ready {
        for (file, label) in [("casting_sheet.html", "Casting sheet"), ("ring.stl", "STL"), ("ring.glb", "GLB"), ("design.ring.json", "Ring Designer file")] {
            let _ = write!(body, "<a href=\"{file}\">{label}</a>");
        }
    }
    body.push_str("</p></div></div>");
    page(&q.reference, &body)
}

async fn file(State(desk): State<Arc<Desk>>, Path((reference, name)): Path<(String, String)>) -> Response {
    let Some((bytes, kind)) = desk.store.file(&reference, &name) else {
        return (StatusCode::NOT_FOUND, "No such file.").into_response();
    };
    let shown = FILES[..3].iter().any(|(n, _)| *n == name);
    let place = if shown { "inline".to_string() } else { format!("attachment; filename=\"{reference}-{name}\"") };
    ([(header::CONTENT_TYPE, kind.to_string()), (header::CONTENT_DISPOSITION, place), (header::CONTENT_SECURITY_POLICY, POLICY.to_string()), (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()), (header::CACHE_CONTROL, "private, max-age=300".into())], bytes)
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_cannot_add_to_the_reply() {
        assert_eq!(mail("a?bcc=x%40y.z&c@b.co"), "a%3Fbcc%3Dx%2540y.z%26c@b.co");
        assert_eq!(mail("first.last+ring@shop.example"), "first.last+ring@shop.example");
    }

    #[test]
    fn only_this_machine_or_the_tailnet_gets_in() {
        let ours = |pairs: &[(&'static str, &str)]| is_ours(&HeaderMap::from_iter(pairs.iter().map(|(k, v)| (header::HeaderName::from_static(k), v.parse().unwrap()))));
        assert!(ours(&[("host", "127.0.0.1:8942")]));
        assert!(ours(&[("host", "box.tail1.ts.net"), ("x-forwarded-for", "100.64.0.1"), ("tailscale-user-login", "a@b.co")]));
        assert!(!ours(&[("host", "box.tail1.ts.net"), ("x-forwarded-for", "203.0.113.9")]));
        assert!(!ours(&[("host", "127.0.0.1:8942"), ("x-forwarded-for", "203.0.113.9")]));
        assert!(!ours(&[("host", "evil.example")]) && !ours(&[]));
    }

    #[test]
    fn what_a_visitor_types_stays_text() {
        assert_eq!(esc("<img src=x onerror='a'>&\""), "&lt;img src=x onerror=&#39;a&#39;&gt;&amp;&quot;");
    }
}
