//! The private side: every quote request, its files, and a way back into its design.

use crate::store::{Files, Quote, Store, FILES};
use axum::extract::{Path, RawQuery, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde_json::json;
use std::fmt::Write;
use std::sync::Arc;

pub const PREFIX: &str = "/ring-quotes";

struct Desk {
    store: Arc<Store>,
    page_url: String,
}

const POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src 'self' data:; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

const STYLE: &str = "body{margin:0;background:#081114;color:#e2eef1;font:18px/1.5 system-ui,sans-serif;overflow-wrap:anywhere}main{max-width:1000px;margin:auto;padding:32px 20px}\
a{color:#76e1ec}h1{font-size:1.7rem;margin:0 0 20px}ul{list-style:none;margin:0;padding:0}li{border-top:1px solid #264047}\
li a{display:grid;grid-template-columns:96px 1fr auto;gap:18px;align-items:center;padding:14px 0;color:inherit;text-decoration:none}li a:hover b{text-decoration:underline}\
li img,li i{width:96px;height:96px;object-fit:cover;background:#112529;display:block}span{color:#a6bec5;display:block}\
li small{color:#ffc586}li .ready{color:#76e1ec}li .failed{color:#ff9e9e}\
.two{display:grid;grid-template-columns:minmax(0,1fr) minmax(0,1fr);gap:32px}.two img{width:100%;display:block;margin-bottom:8px}\
dl{display:grid;grid-template-columns:auto 1fr;gap:6px 18px;margin:0 0 24px}dt{color:#a9adae}dd{margin:0;white-space:pre-wrap;overflow-wrap:anywhere}\
p a{display:inline-block;margin:0 18px 8px 0;padding:6px 0}\
form{border-top:1px solid #264047;padding-top:18px}h2{font-size:1.2rem;margin:0 0 8px}form p{color:#a6bec5;font-size:1rem;margin:0 0 16px}\
form div{display:flex;gap:10px;flex-wrap:wrap;margin-top:6px}input,button{font:inherit;border:1px solid #45717a;border-radius:5px;padding:9px 12px}\
input{flex:1;min-width:8ch;background:#112529;color:inherit}button{background:#76e1ec;color:#081114;cursor:pointer;font-weight:600}button:hover{background:#b3f5ff}\
@media(max-width:700px){.two{grid-template-columns:1fr}li a{grid-template-columns:72px 1fr;gap:4px 14px}li img,li i{width:72px;height:72px;grid-row:span 2}li small{grid-column:2}}";

const DRAFT_FORM: &str = r#"<form method="get" action="shopify-draft.json">
<h2>Shopify draft order</h2>
<p>The JSON file includes the customer’s email and ring choices. Nothing is sent to Shopify.</p>
<label for="usd">Reviewed item price (USD)</label>
<div><input id="usd" name="usd" type="number" inputmode="decimal" min="0.01" step="0.01" required autocomplete="off">
<button type="submit">Download draft JSON</button></div></form>"#;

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
        .route("/{reference}/shopify-draft.json", get(shopify_draft))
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
    let crowded = desk.store.crowded();
    for q in &all {
        let r = &q.reference;
        let (picture, status) = match desk.store.files(r) {
            Files::Ready => (format!("<img src=\"{r}/hero.png\" alt=\"\" loading=lazy>"), "<small class=ready>Files ready</small>"),
            Files::Building if crowded => ("<i></i>".into(), "<small>Waiting for disk space</small>"),
            Files::Building => ("<i></i>".into(), "<small>Building files</small>"),
            Files::Failed => ("<i></i>".into(), "<small class=failed>Build failed</small>"),
        };
        let source = if q.approval.is_some() { " · Customer artwork" } else { "" };
        let _ = write!(
            body,
            "<li><a href=\"{r}/\">{picture}<div><b>{}</b><span>{}, size {}, {}{source}</span><span>{r}, {}</span></div>{status}</a></li>",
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
    let Some(bench) = desk.store.bench(&reference) else {
        return (StatusCode::NOT_FOUND, page("Not found", "<h1>No such quote</h1><p><a href=\"../\">All quotes</a></p>")).into_response();
    };
    let q = &bench.quote;
    let mut body = format!("<p><a href=\"../\">All quotes</a></p><h1>{} from {}</h1>", esc(&q.reference), esc(&q.name));
    if q.approval.is_some() {
        let edition = if bench.revision == 0 { "Original submission".to_owned() } else { format!("Approved revision {}", bench.revision) };
        let _ = write!(body, "<p><a href=\"{}workshop.html?ref={reference}\">Open artwork workshop</a>Bench files · {edition}</p>", esc(&desk.page_url));
    }
    body.push_str("<div class=two><div>");
    let files = bench.files();
    let approved = q.approval_matches();
    match files {
        Files::Ready if q.approval.is_some() => body.push_str("<h2>Artwork proof</h2><a href=\"hero.png\"><img src=\"hero.png\" alt=\"Open the full-size ring proof\"></a><img src=\"turntable.gif\" alt=\"The ring turning\">"),
        Files::Ready => body.push_str("<img src=\"hero.png\" alt=\"The ring as designed\"><img src=\"turntable.gif\" alt=\"The ring turning\">"),
        Files::Building if desk.store.crowded() => body.push_str("<p>The disk is nearly full, so the files are waiting. Free some space and they build on their own.</p>"),
        Files::Building => body.push_str("<p>The files are still being built. Reload in a few seconds.</p>"),
        Files::Failed => {
            let _ = write!(body, "<p>The files could not be built: {}</p>", esc(&bench.failure()));
        }
    }
    let _ = write!(body, "</div><div><dl><dt>Email</dt><dd><a href=\"mailto:{3}?subject=Your%20ring%20design%20{1}\">{0}</a></dd><dt>Received</dt><dd>{2}</dd>", esc(&q.email), esc(&q.reference), when(&q), mail(&q.email));
    if q.suspect {
        body.push_str("<dt>Spam?</dt><dd>This one filled in a field people don't see. It may be a robot.</dd>");
    }
    if !q.notes.is_empty() {
        let _ = write!(body, "<dt>Notes</dt><dd>{}</dd>", esc(&q.notes));
    }
    if let Some(a) = &q.approval {
        let _ = write!(
            body,
            "<dt>Artwork rights</dt><dd>{}</dd><dt>Placement</dt><dd>{}</dd>\
             <dt>Confirmed</dt><dd>{}</dd>",
            if a.rights { "Customer confirmed permission" } else { "Unconfirmed" },
            if a.placement { "Customer approved" } else { "Unapproved" },
            a.approved_at.format("%b %-d, %Y at %H:%M:%S UTC")
        );
        // ordered() already includes the proof ID for matching designs.
        if !approved {
            let _ = write!(body, "<dt>Original proof</dt><dd>{}</dd>", esc(&a.proof));
        }
    }
    if !approved {
        body.push_str("<dt>Review required</dt><dd>The saved design has no matching artwork approval. Request a new proof before proceeding.</dd>");
    }
    for (label, value) in q.config.ordered() {
        let _ = write!(body, "<dt>{label}</dt><dd>{}</dd>", esc(&value));
    }
    body.push_str("</dl><p>");
    if q.config.artwork.is_none() && !q.design.is_empty() {
        let _ = write!(body, "<a href=\"{}{}\">Open in the designer</a>", esc(&desk.page_url), esc(&q.design));
    }
    if files == Files::Ready {
        for (file, label) in [("casting_sheet.html", "Casting sheet"), ("ring.stl", "STL"), ("ring.glb", "GLB"), ("design.ring.json", "Ring Designer file"), ("choices.json", "Design choices")] {
            let _ = write!(body, "<a href=\"{file}\">{label}</a>");
        }
    }
    body.push_str("</p>");
    if files == Files::Ready && approved {
        body.push_str(DRAFT_FORM);
    }
    body.push_str("</div></div>");
    page(&q.reference, &body)
}

/// The form sends one ASCII decimal. Keep cents exact and reject extra fields.
fn reviewed_usd(query: &str) -> Option<String> {
    let value = query.strip_prefix("usd=")?;
    let (whole, cents) = match value.split_once('.') {
        Some((whole, fraction)) if (1..=2).contains(&fraction.len()) => (whole, fraction),
        Some(_) => return None,
        None => (value, ""),
    };
    if !whole.bytes().chain(cents.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let dollars = whole.parse::<u64>().ok()?;
    if dollars == 0 && cents.bytes().all(|b| b == b'0') {
        return None;
    }
    Some(format!("{dollars}.{cents:0<2}"))
}

/// GraphQL variables for draftOrderCreate($input: DraftOrderInput!). This file
/// stays local and uses a custom item so a catalog price cannot replace the quote.
async fn shopify_draft(
    State(desk): State<Arc<Desk>>,
    Path(reference): Path<String>,
    RawQuery(query): RawQuery,
) -> Response {
    let Some(bench) = desk.store.bench(&reference) else {
        return (StatusCode::NOT_FOUND, "No such quote.").into_response();
    };
    let q = &bench.quote;
    if bench.files() != Files::Ready {
        return (StatusCode::CONFLICT, "Build the ring files before preparing an order.").into_response();
    }
    if !q.approval_matches() {
        return (StatusCode::CONFLICT, "Request a new artwork approval before preparing an order.").into_response();
    }
    let Some(amount) = query.as_deref().and_then(reviewed_usd) else {
        return (StatusCode::BAD_REQUEST, "Enter a positive USD price with at most two decimal places.").into_response();
    };

    // Export display values only. The private mask stays in choices and the design.
    // Keep US size and Metal as individual line properties for OrderTracker.
    let mut attributes: Vec<_> = q.config.ordered().into_iter()
        .map(|(key, value)| json!({ "key": key, "value": value }))
        .collect();
    if bench.revision > 0 {
        attributes.push(json!({ "key": "Approved revision", "value": bench.revision.to_string() }));
    }
    if let Some(c) = q.config.face_crest() {
        // Match the properties the shop theme puts on its catalog item.
        attributes.push(json!({ "key": "Crest ID", "value": c.id }));
        attributes.push(json!({ "key": "Crest", "value": c.label }));
    }
    let title = format!("{} · {} · US size {} · {reference}", q.config.base.label(), q.config.metal_label(), q.config.size);
    let variables = json!({
        "input": {
            "email": q.email,
            "presentmentCurrencyCode": "USD",
            "tags": ["RingDesigner", reference],
            "lineItems": [{
                "title": title,
                "quantity": 1,
                "requiresShipping": true,
                "originalUnitPriceWithCurrency": { "amount": amount, "currencyCode": "USD" },
                "customAttributes": attributes
            }]
        }
    });
    let disposition = format!("attachment; filename=\"{reference}-shopify-draft.json\"");
    ([
        (header::CONTENT_DISPOSITION, disposition.as_str()),
        (header::CACHE_CONTROL, "private, no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ], axum::Json(variables)).into_response()
}

async fn file(State(desk): State<Arc<Desk>>, Path((reference, name)): Path<(String, String)>) -> Response {
    let Some((bytes, kind)) = desk.store.file(&reference, &name) else {
        return (StatusCode::NOT_FOUND, "No such file.").into_response();
    };
    let shown = FILES[..3].iter().any(|(n, _)| *n == name);
    let place = if shown { "inline".to_string() } else { format!("attachment; filename=\"{reference}-{name}\"") };
    let cache = "private, no-store";
    ([(header::CONTENT_TYPE, kind.to_string()), (header::CONTENT_DISPOSITION, place), (header::CONTENT_SECURITY_POLICY, POLICY.to_string()), (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()), (header::CACHE_CONTROL, cache.into())], bytes)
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
