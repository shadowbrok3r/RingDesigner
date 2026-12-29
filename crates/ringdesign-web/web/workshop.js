import { Stage } from "./stage.js";
import { validArtwork, drawMask } from "./artwork.js";
import { Editor } from "./workshop-canvas.js";

const $ = id => document.getElementById(id);
const ref = new URLSearchParams(location.search).get("ref");
const reference = /^(KA|JS)-[2-9A-HJ-NP-Z]{5}$/;
const endpoint = "api/workshop" + (ref ? "/" + encodeURIComponent(ref) : "");
const status = {
  pending:"Awaiting review", revoked:"Link revoked", expired:"Link expired", approved:"Approved",
  changes:"Changes requested", superseded:"Replaced", original:"Original", draft:"Draft",
};
const date = value => new Date(value).toLocaleString(undefined, { dateStyle:"medium", timeStyle:"short" });
const el = (tag, text, cls) => {
  const node = document.createElement(tag);
  node.textContent = text;
  if (cls) node.className = cls;
  return node;
};
let quote, editor, saved, stage, worker, preview, proof, renderId = 0, settle;
let writing = false, conflict = false, valid = false;
const latest = () => quote.history.at(-1);
const dirty = () => !!editor && (saved.mask !== editor.mask || saved.message !== $("message").value);
const config = mask => ({ ...quote.approved, artwork: { ...quote.approved.artwork, mask } });

async function request(body) {
  const response = await fetch(endpoint, {
    cache: "no-store", credentials: "same-origin",
    ...(body ? { method:"POST", headers:{ "Content-Type":"application/json", "X-Workshop":"1" },
      body: JSON.stringify(body) } : {}),
  });
  const data = await response.json().catch(() => null);
  if (response.ok && data) return data;
  const message = response.status === 403 ? "This workshop is private. Use the studio computer or the owner’s Tailscale account."
    : response.status === 404 ? "No matching artwork. Open All quotes to choose a request."
    : data?.error || "The workshop did not respond. Check the connection and try again.";
  throw Object.assign(new Error(message), { status:response.status });
}

function notice(error) {
  $("workshop-notice").hidden = !error;
  if (!error) return;
  conflict ||= error.status === 409 && !!editor;
  $("alert-text").textContent = error instanceof TypeError
    ? "Couldn’t reach the workshop. Check the connection and try again." : error.message;
  $("refresh").hidden = error.status === 403 || error.status === 404;
  $("refresh").textContent = editor ? "Reload quote" : "Retry";
  $("recover").hidden = !conflict || !editor;
  $("workshop-notice").scrollIntoView({ block:"nearest" });
}

function inbox(quotes) {
  $("inbox").hidden = false;
  const entries = quotes.filter(q => reference.test(q.reference)).map(q => {
    const a = document.createElement("a");
    a.href = "workshop.html?ref=" + encodeURIComponent(q.reference);
    const state = el("span", status[q.status] || q.status);
    state.dataset.status = q.status;
    a.append(el("strong", q.reference), el("span", q.label + (q.revision ? " · v" + q.revision : ""), "style"),
      state, el("time", date(q.received)));
    return a;
  });
  $("quotes").replaceChildren(...entries);
  $("filter").oninput = () => {
    const needle = $("filter").value.trim().toLowerCase();
    for (const a of entries) a.hidden = !a.textContent.toLowerCase().includes(needle);
    $("no-results").hidden = entries.some(a => !a.hidden);
    $("no-results").textContent = entries.length ? "No match. Try a different reference or ring style."
      : "Quotes with uploaded artwork will appear here.";
  };
  $("filter").oninput();
}

// Only a proof for the current mask can enable sharing. A new stroke
// invalidates it immediately, even while a previous worker job is running.
function result(message, tone = "") {
  $("fine").textContent = message;
  $("fine").dataset.tone = tone;
}

function previewFailed(message) {
  proof = null;
  clearTimeout(settle);
  $("retry").hidden = false;
  $("render-state").textContent = "Preview unavailable";
  result(message, "warn");
  controls();
}

function startPreview() {
  try {
    if (!stage) {
      stage = new Stage($("metal"));
      const angle = [-0.3, 1.18];
      [stage.yaw, stage.pitch] = angle;
      const camera = key => {
        for (const id of ["angle","top"]) $(id).setAttribute("aria-pressed", id === key);
      };
      stage.onturn = () => camera(null);
      stage.onrestore = () => { preview = null; changed(); };
      $("metal").addEventListener("webglcontextlost", () => previewFailed("The 3D view stopped. Try the preview again."));
      for (const id of ["angle","top"]) $(id).onclick = () => {
        stage.face(...(id === "angle" ? angle : [0, Math.PI / 2]));
        stage.magnify(0);
        camera(id);
      };
      $("out").onclick = () => stage.magnify(-1);
      $("in").onclick = () => stage.magnify(1);
    }
    worker?.terminate();
    worker = new Worker("worker.js", { type:"module" });
    worker.onerror = () => previewFailed("Couldn’t start the ring engine. Retry before sharing.");
    worker.onmessage = ({data}) => {
      if (data.kind === "ready") return;
      if (data.kind === "failed") return previewFailed("Couldn’t load the ring engine. Retry before sharing.");
      if (data.id !== renderId) return;
      if (data.error) return previewFailed(data.error);
      const info = data.info;
      if (info.config.artwork?.mask !== editor.visible) return previewFailed("Artwork changed. Recheck the preview.");
      try {
        stage.setMetal(info.config.gold_plated ? "gold" : info.config.metal === 1 ? "bronze" : "silver");
        stage.show(data);
      } catch {
        return previewFailed("The 3D view stopped. Try the preview again.");
      }
      if (!editor.pitch) {
        const diameter = info.artwork_diameter_mm * info.config.artwork.scale / 100;
        editor.units(diameter);
        $("label").textContent = info.label;
        $("spec").textContent = ref + " · " + info.ordered.filter(([name]) => ["Metal","Finish","Face width"].includes(name))
          .map(([,value]) => value).join(" · ") + " · US " + info.config.size;
      }
      if (data.detail === 1) {
        $("render-state").textContent = "Refining the engraving…";
        const job = { kind:"ring", id:data.id, config:config(editor.visible), detail:2 };
        settle = setTimeout(() => worker.postMessage(job), 380);
        return;
      }
      if (!info.artwork_proof || stage.painter.gl.isContextLost()) return previewFailed("Couldn’t verify this proof. Retry the preview.");
      proof = info.artwork_proof;
      $("render-state").textContent = editor.originalView ? "Original upload" : "Working artwork";
      result(info.fine_artwork ? "Fine detail needs review. Some strokes or gaps may be too small to cast."
        : "Detail check complete. No fine strokes or gaps flagged.", info.fine_artwork ? "warn" : "ok");
      controls();
    };
    preview = null;
    changed();
  } catch {
    previewFailed("3D needs a browser with WebGL 2. You can still edit and save a draft.");
  }
}

function changed() {
  valid = validArtwork(config(editor.mask).artwork);
  $("mask-error").hidden = valid;
  $("mask-error").textContent = valid ? "" : "Leave at least 16 ink pixels and simplify noisy edges. Undo the last change or remove specks.";
  const key = editor.visible;
  if (worker && key !== preview) {
    preview = key;
    proof = null;
    clearTimeout(settle);
    renderId++;
    $("retry").hidden = true;
    const usable = valid || editor.originalView;
    $("render-state").textContent = usable ? "Updating preview…" : "Previous preview";
    result(usable ? "Checking the detail in metal…" : "Fix the mask to update the 3D ring.", usable ? "" : "warn");
    if (usable) worker.postMessage({ id:renderId, kind:"ring", detail:1, config:config(key) });
  }
  controls();
}

function controls() {
  $("save-state").textContent = writing ? "Saving…" : dirty() ? "Unsaved edits" : quote.draft ? "Draft saved" : "Up to date";
  $("save-state").toggleAttribute("data-dirty", dirty());
  $("count").textContent = $("message").value.length + " / 600";
  $("accepted").disabled = editor.mask === quote.approved.artwork.mask;
  $("accepted").hidden = quote.approved.artwork.mask === quote.original.artwork.mask;
  $("save").disabled = conflict || writing || !valid || (!dirty() && !!quote.draft);
  $("discard").hidden = !quote.draft;
  for (const id of ["revoke","renew","discard"]) $(id).disabled = writing || conflict;
  const same = editor.mask === quote.approved.artwork.mask;
  const pending = latest()?.status === "pending";
  const why = conflict ? "Resolve the version conflict before saving or sharing."
    : editor.originalView ? "Switch back to Working before sharing a revision."
    : !valid ? "Fix the ink mask before sharing."
    : same ? "Edit the approved artwork to create a new proof."
    : pending && editor.mask === latest().mask && $("message").value.trim() === latest().message
      ? "This revision is already awaiting review. Renew the link to get a new address."
    : !proof ? "Wait for the current 3D proof before sharing." : "";
  $("publish").disabled = writing || !!why;
  const access = location.hostname.endsWith(".ts.net") ? " The recipient needs Tailscale access to this preview." : "";
  $("publish-hint").textContent = why || "The private link lasts seven days. " +
    (pending ? "Creating it replaces the active link. Saving a draft keeps the current link active." : "Send it to the customer after copying it here.") + access;
}

function useMask(mask) {
  editor.compare("edit");
  editor.commit(mask);
}

function historyRow(v) {
  const row = document.createElement("li"), thumb = document.createElement("canvas"), text = document.createElement("div");
  drawMask(thumb, v.mask);
  thumb.setAttribute("aria-hidden", "true");
  const heading = el("strong", "v" + v.revision + " · " + status[v.status]);
  heading.dataset.status = v.status;
  text.append(heading, el("p", date(v.created)));
  if (v.message) text.append(el("p", v.message));
  if (v.feedback) text.append(el("p", "Customer response · " + v.feedback));
  const load = el("button", "Use artwork");
  load.setAttribute("aria-label", "Use artwork from revision " + v.revision);
  load.onclick = () => { useMask(v.mask); $("mask").focus(); };
  row.append(thumb, text, load);
  return row;
}

function current() {
  const v = latest(), pending = v?.status === "pending";
  $("current").textContent = v ? "v" + v.revision + " · " + status[v.status] +
    (pending ? " · Expires " + date(v.expires) : "") : "No revisions shared yet.";
  $("feedback").hidden = !v?.feedback;
  $("feedback").textContent = v?.feedback ? "Customer response · " + v.feedback : "";
  $("renew").hidden = !["pending","expired","revoked"].includes(v?.status);
  $("revoke").hidden = !pending;
  $("history").replaceChildren(...quote.history.slice().reverse().map(historyRow));
  $("history").hidden = !v;
  $("history-title").hidden = !v;
  const ready = quote.files === "ready";
  const active = quote.approved_revision ? "Approved v" + quote.approved_revision : "Original upload";
  $("files-status").textContent = active + (ready ? "" : quote.files === "building" ? " · Preparing files…" : " · File preparation failed");
  for (const [id,file] of [["desktop","design.ring.json"],["sheet","casting_sheet.html"]]) {
    $(id).hidden = !ready;
    if (ready) $(id).href = endpoint + "/files/" + file + "?proof=" + encodeURIComponent(quote.approved_proof);
    else $(id).removeAttribute("href");
  }
}

function privateLink(token, reviewUrl) {
  let link = "";
  if (token) {
    const local = ["localhost","127.0.0.1","[::1]"].includes(location.hostname);
    const url = new URL(local && reviewUrl ? reviewUrl : "review.html", location.href);
    url.hash = token;
    link = url.href;
  }
  $("private").hidden = !link;
  $("url").value = link;
  $("share-link").hidden = !navigator.share;
}

// A saved draft is separate from the live revision. If the customer
// accepts one, the next edit starts from that approved design by default.
function load(data, keep = false) {
  if (data.reference !== ref || !validArtwork(data.approved?.artwork) || !validArtwork(data.original?.artwork)) {
    throw Error("This quote doesn’t have usable signet artwork.");
  }
  if (quote && quote.original_proof !== data.original_proof) throw Error("The original artwork changed. Reopen the quote.");
  const {token, review_url, ...record} = data;
  if (token || latestChanged(quote, record)) privateLink(token, review_url);
  quote = record;
  const v = latest();
  const start = quote.draft || (v && v.status !== "approved" ? v : null);
  saved = { mask:start?.mask || quote.approved.artwork.mask, message:start?.message || "" };
  current();
  conflict = false;
  notice(null);
  if (!keep) $("message").value = saved.message;
  if (!editor) {
    $("work").hidden = false;
    $("label").textContent = "Artwork workshop";
    $("spec").textContent = ref;
    document.title = ref + " · " + document.title;
    const a = quote.approved.artwork;
    const placement = [["Scale",a.scale + "%"],["Depth",(a.depth / 1000).toFixed(2) + " mm"],
      ["Position",a.x + "% / " + a.y + "%"],["Rotation",a.rotation + "°"]];
    for (const [label, value] of placement) $("placement").append(el("dt",label), el("dd",value));
    editor = new Editor(quote.original.artwork.mask, saved.mask, changed);
    startPreview();
  } else if (!keep && editor.mask !== saved.mask) useMask(saved.mask);
  changed();
}

function latestChanged(prev, next) {
  const v = next.history.at(-1);
  return !prev || v?.status !== "pending" || prev.history.at(-1)?.revision !== v.revision
    || prev.history.at(-1)?.expires !== v.expires;
}

function feedback(text, error = false) {
  $("action-result").textContent = text;
  $("action-result").toggleAttribute("data-error", error);
}

async function write(action) {
  if (writing || conflict || editor.drag) return;
  const needsMask = action === "publish" || action === "draft";
  if (needsMask && !valid || action === "publish" && (!proof || editor.originalView || preview !== editor.mask)) return;
  const v = latest();
  const warning = {
    revoke:"Disable this private review link now?",
    renew:"Issue a new link for v" + v?.revision + "? The previous link will stop working. Draft edits stay private.",
    discard:"Discard the saved draft and any unsaved edits?",
    publish:v?.status === "pending" ? "Replace the active private link with this new revision?" : null,
  }[action];
  if (warning && !confirm(warning)) return;
  writing = true;
  $("work").inert = true;
  feedback("");
  controls();
  try {
    const body = { action, version:quote.version };
    if (needsMask) Object.assign(body, {mask:editor.mask, message:$("message").value});
    if (action === "publish") body.proof = proof;
    const response = await request(body);
    load(response, action === "revoke" || action === "renew");
    if (response.token) {
      feedback("Link ready. No message was sent.");
      $("private").scrollIntoView({ block:"nearest" });
    } else feedback({draft:"Draft saved.", revoke:"Link revoked.", discard:"Draft discarded."}[action] || "");
  } catch (error) {
    notice(error);
    feedback(error.message, true);
  } finally {
    writing = false;
    $("work").inert = false;
    controls();
  }
}

async function refresh(keep = false) {
  if (writing) return;
  if (editor && !keep && dirty() && !confirm("Replace your unsaved edits with the latest saved artwork?")) return;
  if (keep && !confirm("Keep your edits against the latest quote? Check the new revision history before saving.")) return;
  writing = true;
  $("work").inert = true;
  try {
    if (ref && !reference.test(ref)) throw Error("Invalid quote reference. Open All quotes to choose a request.");
    const response = await request();
    notice(null);
    if (ref) load(response, keep);
    else inbox(response.quotes);
    feedback(keep ? "Your edits are still local. Review the new history before saving." : "");
  } catch (error) {
    notice(error);
  } finally {
    $("loading").hidden = true;
    writing = false;
    $("work").inert = false;
    if (editor) controls();
  }
}

$("refresh").onclick = () => refresh();
$("recover").onclick = () => refresh(true);
$("check").onclick = async () => {
  if (writing || conflict) return;
  const snapshot = quote;
  $("check").disabled = true;
  try {
    const next = await request();
    if (writing || quote !== snapshot) return;
    if (next.version !== quote.version && (dirty() || editor.drag)) {
      throw Object.assign(Error("This quote changed while you were editing. Reload or keep your edits."), {status:409});
    }
    load(next, dirty() || !!editor.drag);
    feedback("Status updated.");
  } catch (error) {
    notice(error);
    controls();
  } finally {
    $("check").disabled = false;
  }
};
$("message").oninput = controls;
$("accepted").onclick = () => useMask(quote.approved.artwork.mask);
$("retry").onclick = startPreview;
for (const action of ["draft","publish","discard","revoke","renew"]) {
  $(action === "draft" ? "save" : action).onclick = () => write(action);
}
$("copy-link").onclick = async () => {
  const url = $("url").value;
  if (!url) return;
  try {
    await navigator.clipboard.writeText(url);
    feedback("Private link copied.");
  } catch {
    $("url").focus();
    $("url").select();
    feedback("Copy the selected link with your device’s Copy command.");
  }
};
$("share-link").onclick = async () => {
  const url = $("url").value;
  if (!url) return;
  try {
    await navigator.share({ title:"Your signet artwork", text:"Review the revised engraving on your ring.", url });
  } catch (error) {
    if (error.name !== "AbortError") $("copy-link").click();
  }
};
window.addEventListener("beforeunload", e => {
  if (dirty() || writing && editor) { e.preventDefault(); e.returnValue = ""; }
});
refresh();
