//! Quote requests on disk: one private folder each, `quote.json` first and the ring's files after.

use anyhow::Context;
use ringdesign_order::{order_files, Config, OrderParams};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

/// The names a quote's folder can hand out.
pub const FILES: &[(&str, &str)] = &[
    ("hero.png", "image/png"),
    ("turntable.gif", "image/gif"),
    ("casting_sheet.html", "text/html; charset=utf-8"),
    ("ring.stl", "model/stl"),
    ("ring.glb", "model/gltf-binary"),
    ("design.ring.json", "application/json"),
    ("choices.json", "application/json"),
];

/// Files kept gzipped on disk.
const PACKED: &[&str] = &["ring.stl", "ring.glb"];
/// Builds a request gets before it is given up on.
const TRIES: u32 = 3;

/// The customer's confirmations for one specific design. Only the desk
/// supplies the timestamp, after matching the proof against the saved choices.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtworkApproval {
    pub proof: String,
    pub rights: bool,
    pub placement: bool,
    pub approved_at: chrono::DateTime<chrono::Utc>,
}

/// What a visitor sent.
#[derive(Clone, Debug, Default)]
pub struct Request {
    pub name: String,
    pub email: String,
    pub notes: String,
    pub config: Config,
    pub approval: Option<ArtworkApproval>,
    pub design: String,
    pub submission: String,
    pub suspect: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Quote {
    pub reference: String,
    pub received: chrono::DateTime<chrono::Utc>,
    pub name: String,
    pub email: String,
    pub notes: String,
    pub config: Config,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ArtworkApproval>,
    /// The page address fragment that reopens the design.
    pub design: String,
    /// The page's own number for this press of the button; a repeat is the same request.
    #[serde(default)]
    pub submission: String,
    /// The field people never see was filled in.
    #[serde(default)]
    pub suspect: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Files {
    Building,
    Ready,
    Failed,
}

struct Receipt {
    reference: String,
    proof: Option<String>,
}

impl Quote {
    fn receipt(self) -> (String, Receipt) {
        (self.submission, Receipt { reference: self.reference, proof: self.approval.map(|a| a.proof) })
    }

    /// A queued request may be picked up by a later build of the designer.
    pub fn approval_matches(&self) -> bool {
        match &self.approval {
            Some(a) => a.rights && a.placement && self.config.artwork_proof().as_deref() == Some(a.proof.as_str()),
            None => self.config.artwork.is_none(),
        }
    }
}

#[derive(Debug)]
pub struct DifferentArtwork;

impl std::fmt::Display for DifferentArtwork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("This request was already used for a different design. Review your artwork and start a new request.")
    }
}

impl std::error::Error for DifferentArtwork {}

pub struct Store {
    pub(crate) shop: crate::Shop,
    pub(crate) root: PathBuf,
    /// Only the receipt stays in memory, never the uploaded mask.
    sent: Mutex<HashMap<String, Receipt>>,
    /// Disk space builds leave alone, bytes.
    keep_free: u64,
}

pub(crate) fn private_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let part = path.with_extension("part");
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    fs::rename(part, path)
}

/// Whether text could be a reference this store made.
pub fn is_reference(s: &str) -> bool {
    s.len() == 8 && (s.starts_with("KA-") || s.starts_with("JS-")) && s[3..].bytes().all(|b| ALPHABET.contains(&b))
}

const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

impl Store {
    pub fn open(root: PathBuf, keep_free: u64) -> anyhow::Result<Self> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&root).with_context(|| format!("opening {}", root.display()))?;
        let store = Self { shop: crate::Shop::Kings, root, sent: Mutex::default(), keep_free };
        let sent = store.list().into_iter().filter(|q| !q.submission.is_empty()).map(Quote::receipt).collect();
        Ok(Self { sent: Mutex::new(sent), ..store })
    }

    /// A retry can skip the rate limit. Only save can return its reference.
    pub fn known(&self, submission: &str) -> bool {
        self.sent.lock().unwrap_or_else(|e| e.into_inner()).contains_key(submission)
    }

    /// Whether builds are waiting for disk space.
    pub fn crowded(&self) -> bool {
        rustix::fs::statvfs(&self.root).is_ok_and(|s| s.f_bavail.saturating_mul(s.f_frsize) < self.keep_free)
    }

    /// Saves a request under a fresh reference; `true` when it is new rather than a repeat.
    pub fn save(&self, ask: Request) -> anyhow::Result<(String, bool)> {
        let mut sent = self.sent.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = sent.get(&ask.submission) {
            // Check under the same lock as insertion, including concurrent retries
            // and attempts to reuse an upload's submission without its artwork.
            if r.proof.as_deref() != ask.approval.as_ref().map(|a| a.proof.as_str()) {
                return Err(DifferentArtwork.into());
            }
            return Ok((r.reference.clone(), false));
        }
        let Request { name, email, notes, config, approval, design, submission, suspect } = ask;
        for _ in 0..16 {
            let mut raw = [0u8; 5];
            getrandom::fill(&mut raw).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
            let prefix = if self.shop == crate::Shop::Jeweler { "JS" } else { "KA" };
            let reference = format!("{prefix}-{}", raw.map(|b| ALPHABET[b as usize % 32] as char).iter().collect::<String>());
            let dir = self.root.join(&reference);
            match fs::DirBuilder::new().mode(0o700).create(&dir) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                other => other?,
            }
            let q = Quote { reference, received: chrono::Utc::now(), name, email, notes, config, approval, design, submission, suspect };
            if let Err(e) = private_write(&dir.join("quote.json"), &serde_json::to_vec_pretty(&q)?) {
                let _ = fs::remove_dir_all(&dir);
                return Err(e.into());
            }
            let reference = q.reference.clone();
            if !q.submission.is_empty() {
                let (submission, receipt) = q.receipt();
                sent.insert(submission, receipt);
            }
            return Ok((reference, true));
        }
        anyhow::bail!("no free reference")
    }

    pub fn get(&self, reference: &str) -> Option<Quote> {
        if !is_reference(reference) {
            return None;
        }
        let quote: Quote = serde_json::from_slice(&fs::read(self.root.join(reference).join("quote.json")).ok()?).ok()?;
        (quote.reference == reference).then_some(quote)
    }

    /// Every request, newest first.
    pub fn list(&self) -> Vec<Quote> {
        let names = fs::read_dir(&self.root).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
        let mut all: Vec<Quote> = names.filter_map(|n| self.get(&n)).collect();
        all.sort_by(|a, b| b.received.cmp(&a.received));
        all
    }

    /// Read the accepted choices and their output folder as a single snapshot.
    /// Never fall back to the original if a revision record is damaged.
    pub fn bench(&self, reference: &str) -> Option<Bench> {
        let original = self.get(reference)?;
        let history = crate::revision::History::load(self, &original).ok()?;
        let (chosen, revision) = history.accepted(&original).ok()?;
        Some(self.bundle(chosen, revision))
    }

    pub(crate) fn bundle(&self, quote: Quote, revision: u32) -> Bench {
        let mut dir = self.root.join(&quote.reference);
        if revision > 0 {
            dir.push(format!("revision-{revision}"));
        }
        Bench { quote, revision, dir }
    }

    pub fn files(&self, reference: &str) -> Files {
        self.bench(reference).map_or(Files::Failed, |b| b.files())
    }

    #[cfg(test)]
    fn failure(&self, reference: &str) -> String {
        self.bench(reference).unwrap().failure()
    }

    pub fn file(&self, reference: &str, name: &str) -> Option<(Vec<u8>, &'static str)> {
        self.bench(reference)?.file(name)
    }

    fn build(&self, reference: &str, params: &OrderParams) -> anyhow::Result<()> {
        let Some(bench) = self.bench(reference) else { return Ok(()) };
        if bench.files() != Files::Building {
            return Ok(());
        }
        bench.build(params)
    }
}

/// Revision zero is the original submission. Later approvals each get
/// their own directory, even if the previous build is still in progress.
pub struct Bench {
    pub quote: Quote,
    pub revision: u32,
    dir: PathBuf,
}

impl Bench {
    pub fn files(&self) -> Files {
        let dir = &self.dir;
        if dir.join("failed.txt").exists() {
            Files::Failed
        } else if dir.join("ready").exists() {
            Files::Ready
        } else {
            Files::Building
        }
    }

    pub fn failure(&self) -> String {
        fs::read_to_string(self.dir.join("failed.txt")).unwrap_or_default()
    }

    pub fn file(&self, name: &str) -> Option<(Vec<u8>, &'static str)> {
        let (_, kind) = FILES.iter().find(|(n, _)| *n == name)?;
        if self.files() != Files::Ready || !self.quote.approval_matches() {
            return None;
        }
        let dir = &self.dir;
        if !PACKED.contains(&name) {
            return Some((fs::read(dir.join(name)).ok()?, kind));
        }
        let mut out = Vec::new();
        flate2::read::GzDecoder::new(fs::File::open(dir.join(format!("{name}.gz"))).ok()?).read_to_end(&mut out).ok()?;
        Some((out, kind))
    }

    /// Builds one request's files and marks how it went.
    fn build(self, params: &OrderParams) -> anyhow::Result<()> {
        let mut q = self.quote;
        let dir = self.dir;
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        let reference = if self.revision == 0 { q.reference.clone() } else { format!("{} / revision {}", q.reference, self.revision) };
        q.config = Config { customer: q.name.clone(), ..q.config }.sanitized();
        if !q.approval_matches() {
            return Ok(private_write(&dir.join("failed.txt"), b"the saved artwork does not match the approved design")?);
        }
        let tries = fs::read_to_string(dir.join("tries")).ok().and_then(|t| t.parse().ok()).unwrap_or(0u32);
        if tries >= TRIES {
            return Ok(private_write(&dir.join("failed.txt"), b"the build stopped every time it was tried")?);
        }
        private_write(&dir.join("tries"), (tries + 1).to_string().as_bytes())?;
        let made = std::panic::catch_unwind(|| order_files(&q.config, params, Some(&reference))).unwrap_or_else(|_| Err(anyhow::anyhow!("the ring engine stopped on this design")));
        match made {
            Ok(files) => {
                for (name, bytes) in files {
                    if PACKED.contains(&name) {
                        let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
                        z.write_all(&bytes)?;
                        private_write(&dir.join(format!("{name}.gz")), &z.finish()?)?;
                    } else {
                        private_write(&dir.join(name), &bytes)?;
                    }
                }
                private_write(&dir.join("ready"), b"")?;
            }
            Err(e) => private_write(&dir.join("failed.txt"), format!("{e:#}").as_bytes())?,
        }
        Ok(())
    }

}

/// Builds files one ring at a time, starting with any left unfinished.
pub fn start_builder(store: Arc<Store>) -> mpsc::UnboundedSender<String> {
    let (send, mut wanted) = mpsc::unbounded_channel::<String>();
    for q in store.list().into_iter().rev().filter(|q| store.files(&q.reference) == Files::Building) {
        let _ = send.send(q.reference);
    }
    std::thread::spawn(move || {
        while let Some(reference) = wanted.blocking_recv() {
            loop {
                if store.crowded() {
                    eprintln!("{reference}: waiting for disk space");
                    std::thread::sleep(Duration::from_secs(60));
                    continue;
                }
                let Err(e) = store.build(&reference, &OrderParams::WAX) else { break };
                eprintln!("{reference}: {e:#}");
                // Retry in place. All outputs are written atomically and stay
                // unavailable until the final ready marker. Never clear history.
                std::thread::sleep(Duration::from_secs(20));
            }
        }
    });
    send
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use ringdesign_order::{Base, Stone};

    /// A store in a fresh folder that is removed afterwards.
    pub struct Temp(pub Arc<Store>, PathBuf);

    impl Temp {
        pub fn new() -> Self {
            let mut raw = [0u8; 8];
            getrandom::fill(&mut raw).unwrap();
            let dir = std::env::temp_dir().join(format!("quote-desk-{:016x}", u64::from_le_bytes(raw)));
            Self(Arc::new(Store::open(dir.clone(), 0).unwrap()), dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.1);
        }
    }

    const SMALL: OrderParams = OrderParams {
        build: ringdesign_core::BuildParams { theta_steps: 192, profile_steps: 96, min_wall_mm: 0.5, adaptive: false, refine: None, soften_mm: 0.0 },
        hero_px: 96,
        gif_frames: 2,
        gif_px: 48,
        letters: None,
        wax: true,
    };

    #[test]
    fn a_request_survives_and_gets_its_files() {
        use std::os::unix::fs::PermissionsExt;
        let t = Temp::new();
        let cfg = Config { base: Base::Cathedral, stone: Stone::Solitaire { cut: ringdesign_core::gem::GemCut::Oval, mm: 6.0 }, ..Config::default() };
        let (q, new) = t.0.save(Request { name: "A. Person".into(), email: "a@example.test".into(), config: cfg, design: "#s=Cathedral".into(), ..Request::default() }).unwrap();
        assert!(new && is_reference(&q), "{q}");
        assert_eq!(t.0.files(&q), Files::Building);
        t.0.build(&q, &SMALL).unwrap();
        assert_eq!(t.0.files(&q), Files::Ready, "{}", t.0.failure(&q));
        for (name, _) in FILES {
            assert!(!t.0.file(&q, name).unwrap().0.is_empty(), "{name}");
        }
        assert_eq!(&t.0.file(&q, "ring.glb").unwrap().0[..4], b"glTF");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&t.1), 0o700);
        assert_eq!(mode(&t.1.join(&q).join("quote.json")), 0o600);
        assert_eq!(t.0.list().len(), 1);
    }

    #[test]
    fn a_repeat_is_the_same_request_even_after_a_restart() {
        let t = Temp::new();
        let ask = Request { submission: "abc-123".into(), ..Request::default() };
        let (first, new) = t.0.save(ask.clone()).unwrap();
        assert!(new);
        assert_eq!(t.0.save(ask.clone()).unwrap(), (first.clone(), false));
        let again = Store::open(t.1.clone(), 0).unwrap();
        assert_eq!(again.save(ask).unwrap(), (first, false));
        assert!(again.save(Request::default()).unwrap().1 && again.save(Request::default()).unwrap().1);
        assert_eq!(again.list().len(), 3);
    }

    #[test]
    fn a_build_that_keeps_stopping_is_given_up_on() {
        let t = Temp::new();
        let (q, _) = t.0.save(Request::default()).unwrap();
        fs::write(t.1.join(&q).join("tries"), TRIES.to_string()).unwrap();
        t.0.build(&q, &SMALL).unwrap();
        assert_eq!(t.0.files(&q), Files::Failed);
        assert!(Store::open(t.1.clone(), u64::MAX).unwrap().crowded() && !t.0.crowded());
    }

    #[test]
    fn nothing_outside_a_quote_folder_can_be_named() {
        let t = Temp::new();
        for bad in ["..", "../x", "KA-../..", "KA-0OIL1", "ka-22222", "", "KA-22222/quote.json"] {
            assert!(t.0.get(bad).is_none() && t.0.file(bad, "hero.png").is_none(), "{bad}");
        }
        let (q, _) = t.0.save(Request::default()).unwrap();
        for bad in ["quote.json", "../quote.json", "ready", "failed.txt"] {
            assert!(t.0.file(&q, bad).is_none(), "{bad}");
        }
    }
}
