//! An artwork submission stays immutable. Only the mask is editable, and only
//! a customer decision can move the bench to another version of the design.

use crate::store::{ArtworkApproval, Files, Quote, Store, is_reference, private_write};
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Duration, Utc};
use ringdesign_order::Config;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc::UnboundedSender;

const LINK_DAYS: i64 = 7;
const FILE: &str = "workshop.json";
const INVALID: Problem = Problem(StatusCode::NOT_FOUND, "This review link is unavailable. Ask the workshop for a new link.");
const MISSING: Problem = Problem(StatusCode::NOT_FOUND, "No matching customer artwork.");
const STALE: Problem = Problem(StatusCode::CONFLICT, "This proof has changed. Reload before continuing.");
const DENIED: Problem =
    Problem(StatusCode::FORBIDDEN, "Open the workshop on the studio computer or with the owner's Tailscale account.");
const DAMAGED: Problem =
    Problem(StatusCode::CONFLICT, "The stored artwork does not match its proof. Review the original files.");
const DISK: Problem = Problem(StatusCode::INTERNAL_SERVER_ERROR, "The workshop could not access this record. Try again.");
const MALFORMED: Problem = Problem(StatusCode::UNPROCESSABLE_ENTITY, "Check your request and try again.");

#[derive(Debug)]
pub(crate) struct Problem(StatusCode, &'static str);
type Result<T> = std::result::Result<T, Problem>;

#[derive(Serialize, Deserialize, Clone)]
struct Draft {
    mask: String,
    message: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Pending,
    Approved,
    Changes,
    Superseded,
    Revoked,
    Expired,
}

#[derive(Serialize, Deserialize)]
struct Revision {
    revision: u32,
    mask: String,
    message: String,
    proof: String,
    created: DateTime<Utc>,
    expires: DateTime<Utc>,
    status: Status,
    decided_at: Option<DateTime<Utc>>,
    feedback: String,
    // The bearer link is issued once. Persist only a digest of its secret.
    token_digest: Option<String>,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct History {
    version: u64,
    original_proof: String,
    draft: Option<Draft>,
    history: Vec<Revision>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Draft,
    Publish,
    Renew,
    Revoke,
    Discard,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    action: Action,
    version: u64,
    #[serde(default)]
    mask: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    proof: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Decision {
    Approve,
    Changes,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    token: String,
    proof: String,
    decision: Decision,
    #[serde(default)]
    confirmed: bool,
    #[serde(default)]
    feedback: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    token: String,
}

fn note(input: &str) -> Result<String> {
    let clean = input.trim();
    if clean.chars().count() > 600 || clean.chars().any(|c| c.is_control() && c != '\n' && c != '\r' && c != '\t') {
        return Err(Problem(StatusCode::UNPROCESSABLE_ENTITY, "Use up to 600 characters of plain text."));
    }
    Ok(clean.to_owned())
}

fn fingerprint(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

fn issue(reference: &str) -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| DISK)?;
    let secret = bytes.iter().map(|n| format!("{n:02x}")).collect::<String>();
    Ok(format!("{reference}.{secret}"))
}

fn proposed(q: &Quote, mask: &str) -> Result<(Config, String)> {
    let mut config = q.config.clone();
    config.customer.clear();
    config.artwork.as_mut().ok_or(MISSING)?.mask = mask.to_owned();
    let proof = config.artwork_proof().ok_or(Problem(
        StatusCode::UNPROCESSABLE_ENTITY,
        "Keep the mark inside the guide and simplify fine or scattered ink.",
    ))?;
    Ok((config, proof))
}

impl Revision {
    fn state(&self, now: DateTime<Utc>) -> Status {
        if self.status == Status::Pending && self.expires <= now { Status::Expired } else { self.status }
    }

    fn checked(&self, original: &Quote) -> Result<Config> {
        let (config, proof) = proposed(original, &self.mask)?;
        if self.proof != proof {
            return Err(DAMAGED);
        }
        Ok(config)
    }

    fn staff(&self, now: DateTime<Utc>) -> Value {
        json!({
            "revision":self.revision, "mask":self.mask, "proof":self.proof,
            "created":self.created, "expires":self.expires, "status":self.state(now),
            "message":self.message, "feedback":self.feedback, "decided_at":self.decided_at
        })
    }
}

impl History {
    pub(crate) fn load(store: &Store, q: &Quote) -> Result<Self> {
        let data = match fs::read(store.root.join(&q.reference).join(FILE)) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self {
                    original_proof: q.approval.as_ref().map(|a| a.proof.clone()).unwrap_or_default(),
                    ..Self::default()
                });
            }
            Err(_) => return Err(DISK),
        };
        let book: Self = serde_json::from_slice(&data).map_err(|_| DAMAGED)?;
        if q.approval.as_ref().map(|a| &a.proof) != Some(&book.original_proof)
            || book.history.iter().enumerate().any(|(i, v)| v.revision as usize != i + 1)
        {
            return Err(DAMAGED);
        }
        Ok(book)
    }

    fn save(&mut self, store: &Store, q: &Quote) -> Result<()> {
        if store.crowded() {
            return Err(Problem(StatusCode::INSUFFICIENT_STORAGE, "The workshop is low on space. Try again later."));
        }
        self.version += 1;
        let data = serde_json::to_vec(self).map_err(|_| DISK)?;
        private_write(&store.root.join(&q.reference).join(FILE), &data).map_err(|_| DISK)
    }

    pub(crate) fn accepted(&self, original: &Quote) -> Result<(Quote, u32)> {
        let mut q = original.clone();
        let Some(r) = self.history.iter().rev().find(|r| r.status == Status::Approved) else {
            return Ok((q, 0));
        };
        if !original.approval_matches() {
            return Err(DAMAGED);
        }
        q.config = r.checked(original)?;
        // The original rights confirmation covers the customer's mark. Each
        // revised placement is confirmed separately on the comparison page.
        q.approval = Some(ArtworkApproval {
            proof: r.proof.clone(),
            rights: true,
            placement: true,
            approved_at: r.decided_at.ok_or(DAMAGED)?,
        });
        Ok((q, r.revision))
    }

    fn staff(&self, store: &Store, q: &Quote) -> Result<Value> {
        let (approved, revision) = self.accepted(q)?;
        let bench = store.bundle(approved, revision);
        let now = Utc::now();
        let files = match bench.files() {
            Files::Ready => "ready",
            Files::Building => "building",
            Files::Failed => "failed",
        };
        Ok(json!({
            "reference":q.reference, "version":self.version, "files":files, "draft":self.draft,
            "original":q.config, "original_proof":self.original_proof,
            "approved":bench.quote.config, "approved_proof":bench.quote.approval.as_ref().ok_or(MISSING)?.proof,
            "approved_revision":revision, "history":self.history.iter().map(|r|r.staff(now)).collect::<Vec<_>>()
        }))
    }

    fn change(&mut self, q: &Quote, edit: Edit, now: DateTime<Utc>) -> Result<Option<String>> {
        if edit.version != self.version {
            return Err(STALE);
        }
        match edit.action {
            Action::Draft | Action::Publish => {
                let message = note(&edit.message)?;
                let (_, proof) = proposed(q, &edit.mask)?;
                if matches!(edit.action, Action::Draft) {
                    self.draft = Some(Draft { mask: edit.mask, message });
                    return Ok(None);
                }
                if edit.proof != proof {
                    return Err(STALE);
                }
                let (active, _) = self.accepted(q)?;
                if active.approval.as_ref().is_some_and(|a| a.proof == proof) {
                    return Err(Problem(
                        StatusCode::UNPROCESSABLE_ENTITY,
                        "Edit the artwork before creating another proof.",
                    ));
                }
                let token = issue(&q.reference)?;
                if let Some(last) = self.history.last_mut() {
                    if last.status == Status::Pending {
                        last.status = if last.expires <= now { Status::Expired } else { Status::Superseded };
                    }
                    last.token_digest = None;
                }
                self.history.push(Revision {
                    revision: self.history.len() as u32 + 1,
                    mask: edit.mask,
                    proof,
                    message,
                    created: now,
                    expires: now + Duration::days(LINK_DAYS),
                    status: Status::Pending,
                    token_digest: Some(fingerprint(&token)),
                    decided_at: None,
                    feedback: String::new(),
                });
                self.draft = None;
                return Ok(Some(token));
            }
            Action::Discard => self.draft = None,
            Action::Renew | Action::Revoke => {
                let r = self.history.last_mut().ok_or(STALE)?;
                if matches!(edit.action, Action::Revoke) {
                    r.token_digest = None;
                    if r.status == Status::Pending {
                        r.status = Status::Revoked;
                    }
                } else {
                    if !matches!(r.status, Status::Pending | Status::Revoked) {
                        return Err(STALE);
                    }
                    r.checked(q)?;
                    let token = issue(&q.reference)?;
                    r.token_digest = Some(fingerprint(&token));
                    r.expires = now + Duration::days(LINK_DAYS);
                    r.status = Status::Pending;
                    return Ok(Some(token));
                }
            }
        }
        Ok(None)
    }

    fn linked(&mut self, token: &str, now: DateTime<Utc>) -> Result<&mut Revision> {
        let r = self.history.last_mut().ok_or(INVALID)?;
        if r.expires <= now
            || !matches!(r.status, Status::Pending | Status::Approved | Status::Changes)
            || r.token_digest.as_ref() != Some(&fingerprint(token))
        {
            return Err(INVALID);
        }
        Ok(r)
    }

    fn compare(&mut self, q: &Quote, token: &str, now: DateTime<Utc>) -> Result<Value> {
        let r = self.linked(token, now)?;
        let revised = r.checked(q)?;
        Ok(json!({
            "original":q.config, "revised":revised, "original_proof":q.approval.as_ref().ok_or(INVALID)?.proof,
            "revision":r.revision, "proof":r.proof, "message":r.message,
            "status":r.status, "expires":r.expires
        }))
    }

    fn decide(&mut self, q: &Quote, answer: Answer, now: DateTime<Utc>) -> Result<(Value, bool)> {
        let r = self.linked(&answer.token, now)?;
        if answer.proof != r.proof {
            return Err(STALE);
        }
        r.checked(q)?;
        let feedback = note(&answer.feedback)?;
        let status = match answer.decision {
            Decision::Approve if answer.confirmed => Status::Approved,
            Decision::Changes if !feedback.is_empty() => Status::Changes,
            _ => {
                return Err(Problem(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Confirm this proof or tell the workshop what to change.",
                ));
            }
        };
        let fresh = r.status == Status::Pending;
        if fresh {
            r.status = status;
            r.decided_at = Some(now);
            r.feedback = feedback;
        } else if r.status != status || r.feedback != feedback {
            return Err(Problem(StatusCode::CONFLICT, "This proof already has a response. Reload to see it."));
        }
        Ok((json!({"status":status, "revision":r.revision, "proof":r.proof}), fresh))
    }
}

struct Desk {
    store: Arc<Store>,
    builder: UnboundedSender<String>,
    // Read, validate the last known version, and replace the record under
    // one lock. The mesh builder reads only committed snapshots.
    writes: Mutex<()>,
    owner: String,
    host: String,
    folder: String,
}

fn header_text<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    headers.get(name).and_then(|h| h.to_str().ok()).unwrap_or_default()
}

impl Desk {
    fn staff(&self, headers: &HeaderMap) -> bool {
        // The two listeners are bound to 127.0.0.1. Only trust a remote
        // identity on the exact host configured for Tailscale Serve.
        let host = header_text(headers, "host");
        let name = host.rsplit_once(':').filter(|(_, p)| p.parse::<u16>().is_ok()).map_or(host, |pair| pair.0);
        if matches!(name, "127.0.0.1" | "localhost") {
            return !headers.contains_key("x-forwarded-for") && !headers.contains_key("forwarded");
        }
        !self.host.is_empty()
            && name.eq_ignore_ascii_case(&self.host)
            && !self.owner.is_empty()
            && header_text(headers, "tailscale-user-login").eq_ignore_ascii_case(&self.owner)
    }

    fn original(&self, reference: &str) -> Result<Quote> {
        let mut q = self.store.get(reference).ok_or(MISSING)?;
        if q.approval.is_none() || !q.approval_matches() {
            return Err(MISSING);
        }
        q.config.customer.clear();
        Ok(q)
    }

    fn list(&self) -> Result<Value> {
        let mut quotes = Vec::new();
        for q in self.store.list() {
            if q.approval.is_none() || !q.approval_matches() {
                continue;
            }
            let book = History::load(&self.store, &q)?;
            let latest = book.history.last();
            let status = if book.draft.is_some() {
                json!("draft")
            } else if let Some(last) = latest {
                json!(last.state(Utc::now()))
            } else {
                json!("original")
            };
            quotes.push(json!({
                "reference":q.reference, "received":q.received, "label":q.config.base.label(),
                "revision":latest.map_or(0, |r|r.revision), "status":status
            }));
        }
        Ok(json!({"quotes":quotes}))
    }

    fn edit(&self, reference: &str, edit: Edit) -> Result<Value> {
        let _guard = self.writes.lock().map_err(|_| DISK)?;
        let q = self.original(reference)?;
        let mut book = History::load(&self.store, &q)?;
        let token = book.change(&q, edit, Utc::now())?;
        book.save(&self.store, &q)?;
        let mut result = book.staff(&self.store, &q)?;
        if let Some(token) = token {
            result["token"] = json!(token);
            if !self.host.is_empty() {
                result["review_url"] = json!(format!("https://{}{}review.html", self.host, self.folder));
            }
        }
        Ok(result)
    }

    fn by_token(&self, token: &str) -> Result<(Quote, History)> {
        let (reference, secret) = token.split_once('.').ok_or(INVALID)?;
        if !is_reference(reference) || secret.len() != 64 || !secret.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(INVALID);
        }
        let q = self.original(reference).map_err(|_| INVALID)?;
        let history = History::load(&self.store, &q).map_err(|_| INVALID)?;
        Ok((q, history))
    }

    fn decide(&self, answer: Answer) -> Result<Value> {
        let _guard = self.writes.lock().map_err(|_| DISK)?;
        let (q, mut book) = self.by_token(&answer.token)?;
        let build = matches!(answer.decision, Decision::Approve);
        let (result, fresh) = book.decide(&q, answer, Utc::now())?;
        if fresh {
            book.save(&self.store, &q)?;
            if build {
                // If the process stops here, start_builder picks up the missing
                // revision's files on restart using the same committed record.
                let _ = self.builder.send(q.reference);
            }
        }
        Ok(result)
    }
}

fn private(mut response: Response) -> Response {
    let h = response.headers_mut();
    h.insert(header::CACHE_CONTROL, header::HeaderValue::from_static("private, no-store"));
    h.insert(header::REFERRER_POLICY, header::HeaderValue::from_static("no-referrer"));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, header::HeaderValue::from_static("nosniff"));
    h.insert(header::CONTENT_SECURITY_POLICY, header::HeaderValue::from_static(
        "default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"));
    response
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        private((self.0, Json(json!({"error": self.1}))).into_response())
    }
}

fn body<T: serde::de::DeserializeOwned>(headers: &HeaderMap, bytes: &[u8]) -> Result<T> {
    if !header_text(headers, "content-type").split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("application/json")
    {
        return Err(Problem(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Use the proof page to send your response."));
    }
    serde_json::from_slice(bytes).map_err(|_| MALFORMED)
}

async fn json_job(job: impl FnOnce() -> Result<Value> + Send + 'static) -> Result<Response> {
    let data = tokio::task::spawn_blocking(job).await.map_err(|_| DISK)??;
    Ok(private(Json(data).into_response()))
}

async fn index(State(d): State<Arc<Desk>>, h: HeaderMap) -> Result<Response> {
    if !d.staff(&h) {
        return Err(DENIED);
    }
    json_job(move || d.list()).await
}

async fn details(State(d): State<Arc<Desk>>, h: HeaderMap, Path(reference): Path<String>) -> Result<Response> {
    if !d.staff(&h) {
        return Err(DENIED);
    }
    json_job(move || {
        let q = d.original(&reference)?;
        History::load(&d.store, &q)?.staff(&d.store, &q)
    })
    .await
}

async fn files(
    State(d): State<Arc<Desk>>,
    h: HeaderMap,
    Path((reference, name)): Path<(String, String)>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> Result<Response> {
    if !d.staff(&h) {
        return Err(DENIED);
    }
    if !matches!(name.as_str(), "design.ring.json" | "casting_sheet.html") {
        return Err(MISSING);
    }
    tokio::task::spawn_blocking(move || {
        let bench = d.store.bench(&reference).ok_or(MISSING)?;
        let approval = bench.quote.approval.as_ref().ok_or(MISSING)?;
        if query.as_deref().and_then(|s| s.strip_prefix("proof=")) != Some(approval.proof.as_str()) {
            return Err(STALE);
        }
        let (data, kind) = bench.file(&name).ok_or(MISSING)?;
        let disposition = if name == "casting_sheet.html" {
            "inline".to_owned()
        } else {
            format!("attachment; filename=\"{reference}-v{}-{name}\"", bench.revision)
        };
        Ok(private(([(header::CONTENT_TYPE, kind), (header::CONTENT_DISPOSITION, &disposition)], data).into_response()))
    })
    .await
    .map_err(|_| DISK)?
}

async fn edit(State(d): State<Arc<Desk>>, h: HeaderMap, Path(reference): Path<String>, bytes: Bytes) -> Result<Response> {
    if !d.staff(&h) || header_text(&h, "x-workshop") != "1" {
        return Err(DENIED);
    }
    let edit = body(&h, &bytes)?;
    json_job(move || d.edit(&reference, edit)).await
}

async fn review(State(d): State<Arc<Desk>>, h: HeaderMap, bytes: Bytes) -> Result<Response> {
    let link: Link = body(&h, &bytes)?;
    json_job(move || {
        let (q, mut book) = d.by_token(&link.token)?;
        book.compare(&q, &link.token, Utc::now())
    })
    .await
}

async fn decide(State(d): State<Arc<Desk>>, h: HeaderMap, bytes: Bytes) -> Result<Response> {
    let answer = body(&h, &bytes)?;
    json_job(move || d.decide(answer)).await
}

pub fn router(store: Arc<Store>, builder: UnboundedSender<String>, folder: &str) -> Router {
    let desk = Arc::new(Desk {
        store,
        builder,
        writes: Mutex::new(()),
        folder: folder.to_owned(),
        owner: crate::setting("QUOTE_DESK_WORKSHOP_LOGIN", ""),
        host: crate::setting("QUOTE_DESK_WORKSHOP_HOST", ""),
    });
    Router::new()
        .route("/api/workshop", get(index))
        .route("/api/workshop/{reference}", get(details).post(edit))
        .route("/api/workshop/{reference}/files/{name}", get(files))
        .route("/api/review", post(review))
        .route("/api/review/decision", post(decide))
        .with_state(desk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Request, tests::Temp};
    use ringdesign_order::{Artwork, Base};

    fn ink(half: usize) -> String {
        let mut mask = "A".repeat(384 * 64);
        for row in 170..214 {
            let mid = row * 64 + 32;
            mask.replace_range(mid - half..mid + half, &"/".repeat(2 * half));
        }
        mask
    }

    struct Scene {
        temp: Temp,
        desk: Desk,
        original: Quote,
        queue: tokio::sync::mpsc::UnboundedReceiver<String>,
    }

    impl Scene {
        fn new() -> Self {
            let temp = Temp::new();
            let config = Config {
                base: Base::SignetRound,
                artwork: Some(Artwork { mask: ink(2), scale: 73, x: 14, y: -8, rotation: 32, depth: 270 }),
                ..Config::default()
            };
            let proof = config.artwork_proof().unwrap();
            let (reference, _) = temp
                .0
                .save(Request {
                    name: "Private test".into(),
                    email: "test@example.invalid".into(),
                    notes: "Private message".into(),
                    config,
                    approval: Some(ArtworkApproval { proof, rights: true, placement: true, approved_at: Utc::now() }),
                    ..Default::default()
                })
                .unwrap();
            let original = temp.0.get(&reference).unwrap();
            let (builder, queue) = tokio::sync::mpsc::unbounded_channel();
            let desk = Desk {
                store: temp.0.clone(),
                builder,
                writes: Mutex::new(()),
                host: "box.example.ts.net".to_string(),
                owner: "owner@example.invalid".into(),
                folder: "/ring-studio/".into(),
            };
            Self { temp, desk, original, queue }
        }

        fn edit(&self, action: Action, version: u64, half: usize) -> Edit {
            let mask = ink(half);
            let (_, proof) = proposed(&self.original, &mask).unwrap();
            Edit { action, version, mask, message: "Widened the ink.".into(), proof }
        }

        fn send(&self, action: Action, version: u64, half: usize) -> Result<Value> {
            self.desk.edit(&self.original.reference, self.edit(action, version, half))
        }

        fn book(&self) -> History {
            History::load(&self.temp.0, &self.original).unwrap()
        }
    }

    fn answer(link: &Value, decision: Decision) -> Answer {
        Answer {
            token: link["token"].as_str().unwrap().into(),
            proof: link["history"].as_array().unwrap().last().unwrap()["proof"].as_str().unwrap().into(),
            decision,
            confirmed: true,
            feedback: String::new(),
        }
    }

    #[test]
    fn owner_gate_requires_configured_identity_and_host_on_serve() {
        let s = Scene::new();
        let headers = |host: &'static str, user: &'static str| {
            HeaderMap::from_iter([
                (header::HOST, host.parse().unwrap()),
                (header::HeaderName::from_static("tailscale-user-login"), user.parse().unwrap()),
                (header::HeaderName::from_static("x-forwarded-for"), "100.64.0.1".parse().unwrap()),
            ])
        };
        assert!(s.desk.staff(&headers("box.example.ts.net", "owner@example.invalid")));
        assert!(!s.desk.staff(&headers("box.example.ts.net", "friend@example.invalid")));
        assert!(!s.desk.staff(&headers("other.example.ts.net", "owner@example.invalid")));
        assert!(!s.desk.staff(&headers("localhost:8943", "owner@example.invalid")));
        assert!(!s.desk.staff(&HeaderMap::new()));
    }

    #[test]
    fn approval_survives_restart_and_only_the_chosen_version_reaches_the_queue() {
        let mut s = Scene::new();
        let reference = &s.original.reference;
        let path = s.temp.0.root.join(reference).join("quote.json");
        let before = fs::read(&path).unwrap();
        let link = s.send(Action::Publish, 0, 3).unwrap();
        let token = link["token"].as_str().unwrap();
        let stored = fs::read_to_string(s.temp.0.root.join(reference).join(FILE)).unwrap();
        assert!(!stored.contains(token));
        let view = s.book().compare(&s.original, token, Utc::now()).unwrap();
        for private in ["Private test", "test@example.invalid", "Private message", "token_digest", "feedback", "submission"]
        {
            assert!(!view.to_string().contains(private));
        }
        let mut wrong = answer(&link, Decision::Approve);
        wrong.proof = view["original_proof"].as_str().unwrap().to_owned();
        assert!(s.desk.decide(wrong).is_err());
        let mut missing = answer(&link, Decision::Approve);
        missing.confirmed = false;
        assert!(s.desk.decide(missing).is_err());
        assert!(s.queue.try_recv().is_err());
        assert_eq!(s.temp.0.bench(reference).unwrap().revision, 0);
        for _ in 0..2 {
            let response = s.desk.decide(answer(&link, Decision::Approve)).unwrap();
            assert_eq!(response["status"], "approved");
        }
        assert_eq!(&s.queue.try_recv().unwrap(), reference);
        assert!(s.queue.try_recv().is_err());
        let reopened = Store::open(s.temp.0.root.clone(), 0).unwrap();
        let bench = reopened.bench(reference).unwrap();
        assert_eq!(bench.revision, 1);
        assert!(bench.quote.approval_matches());
        assert_eq!(bench.quote.config.artwork.unwrap().mask, ink(3));
        assert_eq!(fs::read(&path).unwrap(), before);
        let second = s.send(Action::Publish, 2, 4).unwrap();
        let mut feedback = answer(&second, Decision::Changes);
        assert!(s.desk.decide(answer(&second, Decision::Changes)).is_err());
        feedback.feedback = "Keep the outer rim thin please.".into();
        assert_eq!(s.desk.decide(feedback).unwrap()["status"], "changes");
        assert!(s.desk.decide(answer(&second, Decision::Approve)).is_err());
        assert_eq!(reopened.bench(reference).unwrap().revision, 1);
        assert!(s.queue.try_recv().is_err());
        assert_eq!(s.book().history[1].feedback, "Keep the outer rim thin please.");
    }

    #[test]
    fn drafts_are_private_and_old_links_cannot_vote_after_rotation_or_supersession() {
        let s = Scene::new();
        let link = s.send(Action::Publish, 0, 3).unwrap();
        let token = link["token"].as_str().unwrap();
        let now = Utc::now();
        let draft = s.send(Action::Draft, 1, 4).unwrap();
        assert!(draft.get("token").is_none());
        assert_eq!(draft["draft"]["mask"], ink(4));
        assert_eq!(s.book().compare(&s.original, token, now).unwrap()["revised"]["artwork"]["mask"], ink(3));
        assert!(s.send(Action::Discard, 1, 3).is_err());
        let after = now + Duration::days(LINK_DAYS);
        assert!(s.book().compare(&s.original, token, after).is_err());
        assert!(s.book().decide(&s.original, answer(&link, Decision::Approve), after).is_err());
        let renewed = s.send(Action::Renew, 2, 3).unwrap();
        assert_ne!(link["token"], renewed["token"]);
        assert!(s.desk.decide(answer(&link, Decision::Approve)).is_err());
        s.send(Action::Revoke, 3, 3).unwrap();
        assert!(s.desk.decide(answer(&renewed, Decision::Approve)).is_err());
        let restored = s.send(Action::Renew, 4, 3).unwrap();
        let next = s.send(Action::Publish, 5, 4).unwrap();
        assert_eq!(next["history"][0]["status"], "superseded");
        assert!(s.desk.decide(answer(&restored, Decision::Approve)).is_err());
        assert_eq!(s.book().compare(&s.original, next["token"].as_str().unwrap(), Utc::now()).unwrap()["revision"], 2);
    }

    #[test]
    fn a_damaged_record_never_substitutes_the_original_for_the_approved_revision() {
        let s = Scene::new();
        let mut edit = s.edit(Action::Publish, 0, 3);
        edit.mask = ink(4);
        assert!(s.desk.edit(&s.original.reference, edit).is_err());
        let link = s.send(Action::Publish, 0, 3).unwrap();
        s.desk.decide(answer(&link, Decision::Approve)).unwrap();
        let mut book = s.book();
        book.history[0].mask = ink(5);
        book.save(&s.temp.0, &s.original).unwrap();
        assert!(s.temp.0.bench(&s.original.reference).is_none());
        assert!(s.temp.0.file(&s.original.reference, "choices.json").is_none());
    }
}
