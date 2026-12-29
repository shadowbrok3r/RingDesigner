import { ANGLE, METALS, Painter } from "./stage.js";

const $ = id => document.getElementById(id);
const token = location.hash.slice(1);
const canvases = [$("original"), $("revised")];
const views = [];
const serial = proof => proof.slice(3, 15).toUpperCase();
let current, worker, expiry, buildTimeout, frame;
let active = true, verified = false, sending = false, deadline = 0;

function closeReview(title, text, retry = false) {
  if (!active) return;
  active = false;
  verified = false;
  worker?.terminate();
  clearTimeout(buildTimeout);
  clearTimeout(expiry);
  cancelAnimationFrame(frame);
  for (const { painter, ring } of views.splice(0)) {
    painter.drop(ring);
    painter.canvas.width = 0;
  }
  current = null;
  $("map").close();
  $("delta").width = 0;
  $("review").remove();
  $("notice").hidden = false;
  $("notice-title").textContent = title;
  $("notice-text").textContent = text;
  $("retry").hidden = !retry;
}

function unavailable() {
  closeReview("This link is no longer available", "Open the most recent link from the workshop or ask for a new one.");
}
function stale() {
  closeReview("This proof has changed", "Reload the review to check the latest version before responding.", true);
}
function renderingFailed() {
  closeReview("We couldn’t show both proofs", "Reload this page or open your link in a browser with 3D graphics enabled.", true);
}
function expired() {
  if (Date.now() >= deadline) unavailable();
  return !active;
}

$("retry").onclick = () => location.reload();
window.addEventListener("hashchange", () => location.reload());
window.addEventListener("pageshow", e => { if (e.persisted) location.reload(); });
document.addEventListener("visibilitychange", () => { if (current && !document.hidden) expired(); });

// The private link is never copied into a resource URL, error message or web storage.
async function post(path, fields = {}) {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 20000);
  try {
    const response = await fetch(path, {
      method: "POST", mode: "same-origin", redirect: "error", cache: "no-store",
      headers: { "Content-Type": "application/json" }, referrerPolicy: "no-referrer",
      signal: controller.signal, body: JSON.stringify({ token, ...fields }),
    });
    if (!active || token !== location.hash.slice(1)) return;
    if (response.status === 404 || response.status === 410) return unavailable();
    if (response.status === 409) return stale();
    if (response.status === 422 && sending) {
      sending = false;
      $("decision").hidden = false;
      $("response").textContent = "Check your confirmation or change request. Use at most 600 characters.";
      return;
    }
    if (!response.ok) throw new Error();
    const data = await response.json();
    if (active && token === location.hash.slice(1)) return data;
  } catch {
    if (sending) {
      closeReview("We couldn’t confirm your response", "Reload to check whether the workshop received it before trying again.", true);
    } else {
      closeReview("We couldn’t open this review", "Check your connection and reload the proof.", true);
    }
  } finally {
    clearTimeout(timer);
  }
}

// One camera for both models. The top view uses an orthographic projection
// and the wider of the two faces so a change in size stays visible.
let yaw = 0, pitch = Math.PI / 2, zoom = 1;

function draw() {
  frame = 0;
  if (!active || !views.every(v => v.ring)) return;
  const infos = views.map(v => v.ring.info);
  const y = (infos[0].ball[1] + infos[1].ball[1]) / 2;
  const radius = Math.max(...infos.map(({ ball: [x, cy, z, r] }) => r + Math.hypot(x, cy - y, z)));
  const close = Math.max(...infos.map(i => i.face_span_mm)) * 0.61;
  const tilt = Math.min(1, Math.abs(Math.cos(pitch)) * 1.6);
  const half = close + (radius * 1.08 - close) * tilt;
  const scale = Math.min(window.devicePixelRatio || 1, 2);
  const width = Math.round(canvases[0].clientWidth * scale);
  const height = Math.round(canvases[0].clientHeight * scale);
  if (!width || !height) return;
  try {
    for (const { painter, ring } of views) {
      const { gl, canvas } = painter;
      if (canvas.width !== width || canvas.height !== height) {
        canvas.width = width;
        canvas.height = height;
      }
      const cfg = ring.info.config;
      const tint = cfg.gold_plated ? METALS.gold : cfg.metal === 1 ? METALS.bronze : METALS.silver;
      painter.draw(ring, {
        yaw, pitch, zoom, mid: [0, y, 0], radius, tint,
        ortho: half * Math.max(1, height / width) / zoom,
      });
      if (gl.isContextLost() || (!verified && gl.getError() !== gl.NO_ERROR)) return renderingFailed();
    }
  } catch {
    return renderingFailed();
  }
  if (!verified && views.every(v => v.finished)) {
    // The two checked meshes have been drawn. Allow the browser to present
    // this frame before presenting the approval controls.
    verified = true;
    $("loading").hidden = true;
    requestAnimationFrame(() => { if (active && !expired()) showDecision(); });
  }
}

function redraw() {
  if (!frame && active) frame = requestAnimationFrame(draw);
}

function magnify(value) {
  zoom = Math.max(0.65, Math.min(2.5, value));
  $("reset").textContent = Math.round(zoom * 100) + "%";
  $("out").disabled = zoom <= 0.65;
  $("in").disabled = zoom >= 2.5;
  redraw();
}
function camera(view) {
  $("top").setAttribute("aria-pressed", String(view === "top"));
  $("angle").setAttribute("aria-pressed", String(view === "angle"));
  if (view) {
    [yaw, pitch] = view === "top" ? [0, Math.PI / 2] : ANGLE;
    magnify(1);
  }
}
function turn(dx, dy) {
  camera(null);
  yaw += dx;
  pitch += dy;
  redraw();
}
$("top").onclick = () => camera("top");
$("angle").onclick = () => camera("angle");
$("in").onclick = () => magnify(zoom * 1.22);
$("out").onclick = () => magnify(zoom / 1.22);
$("reset").onclick = () => magnify(1);

// A pinch may start with one finger on each version.
const pointers = new Map();
function controls(canvas) {
  canvas.onpointerdown = e => {
    if (e.button !== 0 || pointers.size >= 2) return;
    canvas.setPointerCapture(e.pointerId);
    pointers.set(e.pointerId, e);
  };
  canvas.onpointermove = e => {
    const last = pointers.get(e.pointerId);
    if (!last) return;
    if (pointers.size === 2) {
      const other = [...pointers.values()].find(p => p !== last);
      const distance = p => Math.max(1, Math.hypot(p.clientX - other.clientX, p.clientY - other.clientY));
      magnify(zoom * distance(e) / distance(last));
    } else {
      const rate = 3.7 / canvas.clientWidth;
      turn((e.clientX - last.clientX) * rate, (e.clientY - last.clientY) * rate);
    }
    pointers.set(e.pointerId, e);
  };
  canvas.onpointercancel = canvas.onpointerup = canvas.onlostpointercapture = e => pointers.delete(e.pointerId);
  canvas.onkeydown = e => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const steps = { ArrowLeft: [-.13, 0], ArrowRight: [.13, 0], ArrowDown: [0, .13], ArrowUp: [0, -.13] };
    if (steps[e.key]) turn(...steps[e.key]);
    else if (["+", "=", "-"].includes(e.key)) magnify(zoom * (e.key === "-" ? 1 / 1.22 : 1.22));
    else if (e.key === "Home") camera("top");
    else return;
    e.preventDefault();
  };
  canvas.addEventListener("wheel", e => {
    if (e.ctrlKey || e.metaKey) return;
    e.preventDefault();
    magnify(zoom * Math.exp(-Math.sign(e.deltaY) * .09));
  }, { passive: false });
  canvas.addEventListener("webglcontextlost", renderingFailed);
}

// Use the same polished grid as the studio approval dialog. Queue one job
// at a time because worker.js coalesces pending ring requests.
function build() {
  try {
    for (const canvas of canvases) {
      views.push({ painter: new Painter(canvas) });
      controls(canvas);
    }
    new ResizeObserver(redraw).observe(canvases[0]);
    worker = new Worker("worker.js", { type: "module" });
  } catch {
    return renderingFailed();
  }

  const designs = [current.original, current.revised];
  const proofs = [current.original_proof, current.proof];
  let job = 0;
  const next = () => {
    const detail = job < 2 ? 1 : 2;
    const i = job % 2;
    $("loading").textContent = ["Building the original ring…", "Building the revision…", "Checking the original proof…", "Checking the revised proof…"][job];
    worker.postMessage({ id: job, kind: "ring", detail, config: designs[i] });
  };
  buildTimeout = setTimeout(renderingFailed, 90000);
  worker.onerror = worker.onmessageerror = renderingFailed;
  worker.onmessage = ({ data }) => {
    if (!active) return;
    if (data.kind === "ready") return next();
    if (data.error || data.kind !== "ring" || data.id !== job || !data.faces?.length) return renderingFailed();
    const i = job % 2, final = job >= 2;
    if (final && (data.detail !== 2 || data.info?.artwork_proof !== proofs[i])) return stale();
    const v = views[i];
    try {
      v.painter.drop(v.ring);
      v.ring = v.painter.load(data);
    } catch {
      return renderingFailed();
    }
    v.finished = final;
    redraw();
    if (++job < 4) return next();
    worker.terminate();
    clearTimeout(buildTimeout);
    specifications(views.map(v => v.ring.info));
  };
}

function specifications(infos) {
  const mm = n => n.toFixed(2) + " mm";
  const offset = (n, negative, positive) => n === 0 ? "Centered" : mm(Math.abs(n)) + " " + (n < 0 ? negative : positive);
  const specs = infos.map(i => {
    const d = i.artwork_diameter_mm;
    const a = i.config.artwork;
    const ordered = Object.fromEntries(i.ordered);
    // Share of the circular seat occupied by the scaled ink mask.
    let ink = 0;
    for (const byte of atob(a.mask)) {
      for (let bits = byte.charCodeAt(0); bits; bits &= bits - 1) ink++;
    }
    const coverage = ink * (a.scale / 100) ** 2 / (Math.PI * 190 ** 2);
    return {
      Shape: ordered.Shape, Size: "US " + i.config.size, Face: ordered["Face width"], Metal: ordered.Metal, Finish: ordered.Finish,
      "Ink coverage": (coverage * 100).toFixed(2) + "%",
      Span: mm(d * a.scale / 100),
      Horizontal: offset(a.x * d / 200, "left", "right"),
      Vertical: offset(a.y * d / 200, "up", "down"),
      Rotation: a.rotation === 0 ? "0°" : Math.abs(a.rotation) + "° " + (a.rotation < 0 ? "left" : "right"),
      Depth: mm(a.depth / 1000),
    };
  });
  const same = [];
  for (const [key, value] of Object.entries(specs[0])) {
    const revised = specs[1][key];
    if (value === revised && ["Shape", "Size", "Face", "Metal", "Finish"].includes(key)) {
      same.push(key === "Face" ? value + " face" : value);
      continue;
    }
    const row = $("measurements").insertRow();
    if (value !== revised) row.className = "changed";
    const th = document.createElement("th");
    th.scope = "row";
    th.textContent = key;
    row.append(th);
    row.insertCell().textContent = value;
    row.insertCell().textContent = revised;
  }
  $("ring").textContent = same.join(" · ");
  const [a, b] = infos.map(i => i.config.artwork);
  if (["mask", "scale", "x", "y", "rotation"].some(k => a[k] !== b[k]) || infos[0].artwork_diameter_mm !== infos[1].artwork_diameter_mm) {
    $("overlay").hidden = false;
    $("overlay").onclick = () => {
      outlines(infos);
      $("map").showModal();
    };
  }
}

// Overlay the ink in physical face coordinates, not the source pixel grids.
// Each mask uses the engine's 190 px radius with positive y pointing down.
function outlines(infos) {
  const target = $("delta");
  const width = target.width;
  const ctx = target.getContext("2d");
  const unit = width * .95 / Math.max(...infos.map(i => i.artwork_diameter_mm));
  const [before, after] = infos.map(info => {
    const a = info.config.artwork;
    const diameter = info.artwork_diameter_mm * unit;
    const mask = atob(a.mask);
    const source = Object.assign(document.createElement("canvas"), { width: 384, height: 384 });
    const ink = source.getContext("2d");
    const image = ink.createImageData(384, 384);
    for (let i = 0; i < 384 * 384; i++) {
      if (mask.charCodeAt(i >> 3) & (128 >> (i % 8))) image.data[4 * i + 3] = 255;
    }
    ink.putImageData(image, 0, 0);
    ctx.clearRect(0, 0, width, width);
    ctx.save();
    ctx.translate(width / 2 + a.x * diameter / 200, width / 2 + a.y * diameter / 200);
    ctx.rotate(a.rotation * Math.PI / 180);
    const side = diameter * a.scale / 100 * 384 / 380;
    ctx.drawImage(source, -side / 2, -side / 2, side, side);
    ctx.restore();
    return ctx.getImageData(0, 0, width, width).data;
  });
  const delta = ctx.createImageData(width, width);
  const shared = [140, 153, 158, 255], removed = [255, 188, 123, 255], added = [101, 228, 233, 255];
  for (let i = 0; i < before.length; i += 4) {
    const old = before[i + 3] > 127, revised = after[i + 3] > 127;
    if (old || revised) delta.data.set(old && revised ? shared : old ? removed : added, i);
  }
  ctx.putImageData(delta, 0, 0);
}
$("close-map").onclick = () => $("map").close();

function showDecision() {
  if (current.status === "pending") {
    $("accept").checked = false;
    $("accept").disabled = false;
    $("decision").hidden = false;
  } else {
    $("decision").hidden = true;
    $("response").hidden = false;
    $("response").textContent = current.status === "approved"
      ? "You approved revised proof " + serial(current.proof) + "."
      : "The workshop has your change request. This revision is still unapproved.";
  }
}

$("accept").onchange = () => {
  $("approve").disabled = !$("accept").checked;
};
function feedbackMode(writing) {
  $("accept").checked = false;
  $("approve").disabled = true;
  $("confirm").hidden = writing;
  $("changes").hidden = !writing;
  $(writing ? "feedback" : "request").focus();
}
$("request").onclick = () => feedbackMode(true);
$("cancel").onclick = () => feedbackMode(false);
$("feedback").oninput = () => {
  $("send").disabled = !$("feedback").value.trim();
  $("limit").textContent = (600 - $("feedback").value.length) + " characters left";
};
$("approve").onclick = () => decide("approve");
$("send").onclick = () => decide("changes");

async function decide(decision) {
  if (!verified || sending || !active || current.status !== "pending" || expired()) return;
  if (token !== location.hash.slice(1)) return stale();
  const approve = decision === "approve";
  const feedback = approve ? "" : $("feedback").value.trim();
  if (approve ? !$("accept").checked : !feedback || feedback.length > 600) return;
  if (views.some(v => !v.finished || v.painter.gl.isContextLost())) return renderingFailed();
  const { proof, revision } = current;
  sending = true;
  $("decision").hidden = true;
  $("response").hidden = false;
  $("response").textContent = "Saving your response…";
  const result = await post("api/review/decision", { proof, decision, confirmed: true, feedback });
  if (!active || !result || expired()) return;
  if (result.revision !== revision || result.proof !== proof || result.status !== (approve ? "approved" : "changes")) return stale();
  current.status = result.status;
  $("feedback").value = "";
  showDecision();
}

async function openReview() {
  if (!/^(KA|JS)-[A-Z2-9]{5}\.[a-f0-9]{64}$/.test(token)) return unavailable();
  const data = await post("api/review");
  if (!data) return;
  deadline = Date.parse(data.expires);
  if (!Number.isFinite(deadline) || expired()) return unavailable();
  if (!data.original?.artwork || !data.revised?.artwork ||
      ![data.proof, data.original_proof].every(p => /^v1-[0-9a-f]{64}$/.test(p)) ||
      !Number.isInteger(data.revision) || !["approved", "changes", "pending"].includes(data.status)) return stale();
  current = data;
  const checkExpiry = () => {
    if (!expired()) expiry = setTimeout(checkExpiry, Math.min(60000, deadline - Date.now()));
  };
  checkExpiry();
  $("notice").hidden = true;
  $("review").hidden = false;
  $("original-id").textContent = serial(data.original_proof);
  $("revised-id").textContent = $("confirm-id").textContent = serial(data.proof);
  $("revision").textContent = "Revision " + data.revision;
  $("message").textContent = data.message;
  $("message").hidden = !data.message;
  $("expiry").textContent = "Review link expires " + new Date(deadline).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) + ".";
  build();
}

openReview();
