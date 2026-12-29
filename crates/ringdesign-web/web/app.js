import { ANGLE, Stage, Painter, METALS } from "./stage.js";
import { plain, kingsDesigns, jewelerDesigns, storefront, configuration, fragment, readDesign } from "./design.js";

import { drawDimensions } from "./dimensions.js";
import { readArtwork, makeMask, drawMask, initialPlacement, place, validArtwork } from "./artwork.js";
import { reviewProof, saveProof } from "./proof.js";

const jeweler = document.documentElement.dataset.shop === "jeweler";
const starters = jeweler ? jewelerDesigns : kingsDesigns;
const $ = (id) => document.getElementById(id);
const form = $("choices");
const preview = document.documentElement.hasAttribute("data-preview");
let initialView = new URLSearchParams(location.search).get("view");
const VIEWS = { three: ANGLE, front: [0, 0], top: [0, Math.PI / 2], side: [-Math.PI / 2, 0] };
const metals = { silver: "Sterling silver", gold: "24k gold plate", bronze: "Bronze" };
let stage, catalog, info, worker, polisher, little;
let latest = 0, settle = 0, stumbles = 0, camera = "three";
let state = { ...plain };
const categoryButtons = document.querySelectorAll(".categories button");
function category(id, reveal = false) {
  if (!catalog) return;
  if (id === "stone-section" && (!jeweler || !base().stones)) id = "band-section";
  if (id === "face-section" && !base().signet) id = "band-section";
  if (id !== "face-section" && stage?.placing) moving(false);
  for (const button of categoryButtons) {
    const section = button.getAttribute("aria-controls");
    button.setAttribute("aria-pressed", String(section === id));
    $(section).hidden = section !== id;
  }
  if (reveal) {
    if (matchMedia("(max-width:860px)").matches) {
      document.querySelector(".categories").scrollIntoView({ block: "start" });
    } else document.querySelector(".scroll").scrollTop = 0;
  }
}
for (const button of categoryButtons) button.onclick = () => category(button.getAttribute("aria-controls"), true);
$("change-band").onclick = () => category("band-section", true);

const base = (s = state) => catalog.bases.find((b) => b.id === s.base);
const config = (s = state) => configuration(s, base(s));
const mm = (v) => `${Number(v.toFixed(1))} mm`;
const stoneColor = (s = state) => catalog.colors.find((c) => c[0] === s.color);
const crestById = (id) => catalog.crests.find((c) => c.id === id);
const crestNames = { "mitsuba-aoi": "Hollyhock", "mitsu-uroko": "Three scales", "maru-ni-juji": "Cross",
  "takeda-bishi": "Diamonds", "ichimonji-mitsuboshi": "Three stars", "rokumonsen": "Six coins", "taiko-giri": "Paulownia" };
function title(s) {
  if (base(s).signet && s.face === "artwork") return "Custom " + base(s).label.toLowerCase();
  if (base(s).signet && s.face === "crest" && s.crest) return crestById(s.crest).label;
  return base(s).label + (s.stone === "one" && base(s).stones ? " solitaire" : "");
}
const grams = (i) => `${(i.config.metal === 1 ? i.bronze_g : i.silver_g).toFixed(1)} g`;
function incoming() {
  if (!location.hash && ["artwork", "sample"].includes(initialView)) {
    return { ...plain, base: "SignetRound", width: 15, face: "artwork" };
  }
  if (location.hash || location.href.endsWith("#")) {
    const params = new URLSearchParams(location.hash.slice(1));
    if (!jeweler && (params.get("s") === "Cathedral" || ["one","row"].includes(params.get("g")))) {
      notice("This design is outside our collection. Showing a signet instead.");
      return { ...plain, ...starters[0][1] };
    }
    const design = readDesign(location.hash, catalog);
    if (params.has("private") && base(design).signet) {
      design.face = "artwork";
      notice("Private artwork stays off links. Open Designs to restore a saved copy.");
    }
    return design;
  }
  // Shopify's crest picker uses ?crest=<id>. A shared studio fragment always wins.
  const crest = new URLSearchParams(location.search).get("crest");
  return { ...plain, ...starters[0][1], ...(!jeweler && crestById(crest) ? { crest } : {}) };
}

function openCategory(reveal = false) {
  const c = config();
  const id = c.crest || c.monogram || (base().signet && state.face === "artwork") ? "face-section" : c.pattern != null || c.engraving ? "detail-section" :
    c.stone.Eternity ? "stone-section" : "band-section";
  category(id, reveal);
}

function notice(text) {
  clearTimeout(notice.timer);
  $("notice").textContent = text;
  $("notice").hidden = false;
  notice.timer = setTimeout(() => $("notice").hidden = true, 3000);
}

function save() {
  clearTimeout(save.later);
  try {
    const c = info?.config ?? config();
    const url = new URL(location.href);
    url.searchParams.delete("view");
    url.searchParams.delete("crest");
    // Private artwork, lettering and the proof ID never belong in shared URLs.
    url.hash = c.artwork ? "#s=" + c.base + "&private=1" : fragment(c, base());
    history.replaceState(null, "", url);
  } catch {
    save.later = setTimeout(save, 2500);
  }
}

function cutIcon(name) {
  const paths = {
    Round: "M16 2a14 14 0 1 0 .01 0Z", Oval: "M16 2a10 14 0 1 0 .01 0Z",
    Cushion: "M16 3Q4 3 4 9Q2 16 4 23Q4 29 16 29Q28 29 28 23Q30 16 28 9Q28 3 16 3Z",
    Princess: "M3 3H29V29H3Z", Pear: "M16 2Q5 14 5 20a11 10 0 1 0 22 0Q27 14 16 2Z",
  };
  const icon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  icon.setAttribute("viewBox", "0 0 32 32");
  icon.setAttribute("aria-hidden", "true");
  const path = document.createElementNS(icon.namespaceURI, "path");
  path.setAttribute("d", paths[name] + " M16 3L22 16 16 29 10 16Z M10 16L16 10 22 16 16 22Z");
  icon.append(path);
  return icon;
}

const toHex = (c) => `rgb(${c.map((v) => Math.round(255 * (v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055))).join(" ")})`;

function radios(host, name, list, mark) {
  for (const { value, label } of list) {
    const l = document.createElement("label");
    const i = Object.assign(document.createElement("input"), { type: "radio", name, value });
    l.append(i);
    if (mark) l.append(mark(value));
    l.append(label);
    host.append(l);
  }
}

function furnish() {
  radios($("shape-list"), "base", catalog.bases.map((b) => ({ value: b.id, label: b.label })), (id) => {
    const c = Object.assign(document.createElement("canvas"), { width: 280, height: 240 });
    c.dataset.thumb = id;
    c.setAttribute("aria-hidden", "true");
    return c;
  });
  // The SVGs come only from the compiled, versioned shop catalog.
  radios($("crest-list"), "crest", catalog.crests.map((c) => ({ value: c.id, label: crestNames[c.id] || c.label })), (id) => {
    const art = crestById(id);
    const svg = new DOMParser().parseFromString(art.svg, "image/svg+xml").documentElement;
    svg.setAttribute("aria-hidden", "true");
    svg.removeAttribute("width");
    svg.removeAttribute("height");
    return document.importNode(svg, true);
  });
  for (const button of document.querySelectorAll(".quick-metal button")) button.disabled = false;
  if (jeweler) {
    radios($("cuts"), "cut", catalog.cuts.map((c) => ({ value: c.id, label: c.label })), cutIcon);
    radios($("colors"), "color", catalog.colors.map((c) => ({ value: c[0], label: c[1] })), (id) => {
      const i = document.createElement("i");
      i.className = "gem";
      i.style.setProperty("--c", toHex(catalog.colors.find((c) => c[0] === id)[2]));
      return i;
    });
  }
  radios($("patterns"), "pattern", [{ value: -1, label: "Plain" }, ...catalog.patterns.map((p, i) => ({ value: i, label: p }))]);
  for (const [s] of catalog.measurements) $("size").add(new Option(String(s), s));
  if (preview) $("send").textContent = "Save test request";
}

function browse(signet) {
  for (const button of form.querySelectorAll("[data-family]")) {
    button.setAttribute("aria-pressed", String(signet === (button.dataset.family === "signet")));
  }
  for (const radio of form.querySelectorAll("[name=base]")) {
    radio.parentElement.hidden = base({ base: radio.value }).signet !== signet;
    radio.disabled = radio.parentElement.hidden;
  }
}

function reflectStone(b, c) {
  document.querySelector('[aria-controls="stone-section"]').hidden = !b.stones;
  if (!$("stone-section").hidden && !b.stones) category("band-section");
  $("row-option").hidden = !b.row;
  const one = Boolean(c.stone.Solitaire);
  $("stone-more").hidden = c.stone === "None";
  $("cuts").hidden = $("settings").hidden = !one;
  $("coverage").hidden = $("row-spacing").hidden = one;
  $("old-row").hidden = one || state.rowSpacing !== "Legacy";
  for (const radio of form.querySelectorAll("[name=rowSpacing]")) radio.checked = radio.value === state.rowSpacing;
  const top = one ? (info?.stone_max_mm ?? 8) : (info?.row_max_mm ?? 2.5);
  const size = Math.min(one ? state.gem : state.melee, top);
  Object.assign($("gem"), { min: one ? 3 : 1, max: top, step: one ? 0.5 : 0.1, value: size });
  $("gem-out").value = mm(size);
  $("stone-count").textContent = info && c.stone !== "None"
    ? `${info.stones} ${info.stones === 1 ? "stone" : "stones"} · Up to ${mm(top)} each at this width` +
      (info.bridge_mm == null ? "" : ` · ${info.bridge_mm.toFixed(2)} mm between seats`) : "";
  const cut = state.cut === "Round" ? "Round" : catalog.cuts.find((x) => x.id === state.cut).label;
  return one ? `${mm(size)} ${cut.toLowerCase()}` : c.stone.Eternity ?
    `${{ Half: "Half", ThreeQuarter: "Three-quarter", Full: "Full" }[state.coverage]} eternity` : "";
}

// The shop's planned Kamon retail prices (listing review, December 2026).
// A size-matched point of comparison in the preview, never the quote amount.
function referencePrice(c) {
  if (!preview || jeweler || !c.crest || c.size < 5 || c.size > 16) return "";
  const silver = [140,140,145,145,145,150,150,155,155,160,160,165,170,170,175,175,180,185,190,190,195,200,205];
  const size = Math.ceil(c.size * 2) / 2;
  const usd = c.metal === 1 ? 50 : silver[(size - 5) * 2] + (c.gold_plated ? 45 : 0);
  return `Kamon reference · US ${size} · $${usd} USD`;
}

function reflect() {
  const b = base();
  const c = config();
  for (const name of ["base","metal","finish","stone","cut","setting","color","pattern","font","spacing","coverage","face","crest","faceFont"]) {
    const value = name === "faceFont" ? state.font : name === "stone" && c.stone === "None" ? "none" : state[name];
    const box = form.querySelector(`[name=${name}][value="${value}"]`);
    if (box) box.checked = true;
  }
  $("size").value = state.size;
  $("beads").checked = c.milgrain;
  for (const id of ["engraving","monogram"]) if ($(id).value !== state[id]) $(id).value = state[id];
  const [lo, usual, hi] = b.width;
  const width = state.width ?? usual;
  Object.assign($("width"), { min: lo, max: hi, value: width });
  $("width-out").value = mm(width);
  $("width-name").textContent = b.signet ? "Face width" : "Band width";
  $("blurb").textContent = b.blurb;
  $("strength").hidden = !b.strength;
  if (b.strength) {
    $("strength-name").textContent = {
      Cathedral: "Shoulder fullness", Wave: "Wave depth", Twist: "Twist strength", Split: "Rail separation",
    }[b.id];
    form.querySelector(`[name=strength][value="${state.strength}"]`).checked = true;
  }
  const lines = Object.fromEntries(info?.ordered ?? []);
  $("split-note").hidden = !lines["Band thickness"];
  if (lines["Band thickness"]) $("split-note").textContent = `Band thickness is ${lines["Band thickness"]}. A deeper groove needs more metal under the rails.`;
  $("placement").hidden = !info?.pattern_below_split;
  $("fine-pattern").hidden = !info?.fine_pattern;
  const stone = jeweler ? reflectStone(b, c) : "";
  document.querySelector('[aria-controls="face-section"]').hidden = !b.signet;
  if (!b.signet && !$("face-section").hidden) category("band-section");
  $("kamon").hidden = state.face !== "crest";
  $("personal").hidden = state.face !== "letters";
  $("blank-face").hidden = state.face !== "plain";
  $("inspect").hidden = !stage || state.face === "artwork";
  if (c.crest) {
    const art = crestById(c.crest);
    $("crest-name").textContent = art.label;
    $("crest-gloss").textContent = art.gloss;
    $("delicate").hidden = !info?.fine_crest;
    $("crestScale").value = state.crestScale;
    $("crest-out").value = (info?.crest_mm ? mm(info.crest_mm) + " · " : "") + state.crestScale + "%";
  }
  for (const button of document.querySelectorAll(".quick-metal button")) {
    button.setAttribute("aria-pressed", String(button.dataset.metal === state.metal));
  }
  $("collection").textContent = c.artwork ? "Private engraving" : c.crest ? b.label + "  /  Kamon" : jeweler ? "Jeweler collection" : b.signet ? "Signet collection" : "Band collection";
  $("finish-note").textContent = {
    Polished: "Mirror-like surfaces with crisp reflections.",
    Satin: "A soft sheen with broad highlights that follow the shape.",
    Matte: "A low sheen that keeps the focus on the silhouette.",
  }[state.finish];
  $("sides").hidden = !b.sides;
  $("side-note").hidden = b.sides;
  $("spacing").hidden = c.pattern === null;
  $("beads-wrap").hidden = !b.beads || Boolean(c.monogram.trim() || c.crest || c.artwork);
  $("fonts").hidden = !c.engraving.trim();
  $("title").textContent = title(state);
  const summary = c.stone.Eternity && info ? `${info.stones} stones` : stone || mm(width);
  $("tally").textContent = [metals[state.metal], summary, `US ${state.size}`].join(" · ");
  $("inside").textContent = `${catalog.measurements.find((m) => m[0] === state.size)[1].toFixed(2)} mm inside`;
  $("weight").textContent = info ? grams(info) : "—";
  const price = referencePrice(c);
  $("reference-price").hidden = !price;
  $("reference-price").textContent = price;
  $("dimensions").disabled = $("bookmark").disabled = $("review").disabled = $("compare").disabled = $("copy").disabled = !info || $("ring").dataset.ready !== "true";
  reflectArtwork(c);
  $("undo").disabled = !past.length;
  $("redo").disabled = !future.length;
  document.querySelector("[data-view=edge]").hidden = info?.engraving_low == null;
  if (stage) {
    stage.setMetal(state.metal);
    stage.setStone(stoneColor()[2], state.color === "Clear");
  }
}

// The artwork mask and its placement are immutable history values. A separate
// in-memory copy of the source tones makes threshold edits non-destructive.
let uploadSerial = 0, artLoading = false, shownMask, seatSize;
let approval = null;
const editingArtwork = () => base().signet && state.face === "artwork";

function moving(enabled) {
  if (!stage) return;
  if (enabled) showView("top");
  stage.placing = enabled;
  stage.ask();
  $("ring").classList.toggle("moving", enabled);
  $("ring").setAttribute("aria-label", enabled
    ? "Drag the engraving, or use arrow keys to move it. Choose Angle to rotate the ring."
    : "3D ring. Drag or use arrow keys to rotate. Use plus and minus to zoom.");
  $("move-art").setAttribute("aria-pressed", String(enabled));
  $("move-hint").textContent = enabled
    ? "Drag on the ring or use the arrow keys. Reduce the size to move farther."
    : "Choose Move art to drag on the ring. Reduce the size for more room around the edge.";
}

function artMessage(text, error = false) {
  $("art-status").textContent = text;
  $("art-status").hidden = !text;
  $("art-status").classList.toggle("wrong", error);
}

function reflectArtwork(c) {
  const enabled = editingArtwork();
  const a = c.artwork;
  const ready = !!(stage && !stage.painter.gl.isContextLost() && info?.artwork_proof && $("ring").dataset.ready === "true");
  $("art-editor").hidden = !enabled;
  $("art-start").hidden = Boolean(a);
  $("art-controls").hidden = !a;
  $("move-art").hidden = !stage || !a;
  if (!a && stage?.placing) moving(false);
  $("copy").hidden = enabled;
  $("download").hidden = !a;
  $("download").disabled = !ready || artLoading;
  $("review").textContent = enabled ? (a && !ready ? "Building proof…" : "Review engraving") : "Review & request quote";
  if (!enabled) return;
  $("bookmark").disabled ||= !a || artLoading;
  $("review").disabled = !a || !ready || artLoading;
  if (!stage) artMessage("A browser with 3D support is needed to review your engraving.", true);
  if (!a) return;
  if (shownMask !== a.mask) {
    drawMask($("ink"), a.mask);
    shownMask = a.mask;
  }
  $("ink-settings").hidden = !state.ink;
  if (state.ink) {
    $("threshold").value = state.ink.threshold;
    $("threshold-out").value = state.ink.threshold;
    $("invert").checked = state.ink.invert;
  }
  if (info?.artwork_diameter_mm) seatSize = info.artwork_diameter_mm;
  const metric = (n, fallback) => seatSize ? (seatSize * n / 100).toFixed(2) + " mm" : fallback;
  const span = Math.floor(Math.sqrt((100 - a.scale) ** 2 - a.y ** 2));
  const height = Math.floor(Math.sqrt((100 - a.scale) ** 2 - a.x ** 2));
  for (const [name, limit] of [["x",span], ["y",height]]) {
    Object.assign($("art-" + name), { min: -limit, max: limit, disabled: !limit });
  }
  $("art-center").disabled = !(a.x || a.y);
  for (const name of ["scale","x","y","rotation","depth"]) $("art-" + name).value = a[name];
  $("art-scale-out").value = metric(a.scale, "") + (seatSize ? " · " : "") + a.scale + "%";
  $("art-rotation-out").value = a.rotation + "°";
  $("art-depth-out").value = (a.depth / 1000).toFixed(2) + " mm";
  $("art-x-out").value = metric(a.x / 2, a.x + "%");
  $("art-y-out").value = metric(a.y / 2, a.y + "%");
  $("fine-art").hidden = !info?.fine_artwork;
}

async function importArtwork(file) {
  const id = ++uploadSerial;
  artLoading = true;
  artMessage("Preparing the artwork on this device…");
  reflect();
  try {
    if (!file) {
      const res = await fetch("compass.svg");
      if (!res.ok) throw new Error("The sample could not be loaded.");
      file = await res.blob();
    }
    const ink = await readArtwork(file);
    if (id !== uploadSerial || !editingArtwork()) return;
    const mask = makeMask(ink);
    remember();
    startRevision();
    state.artwork = { mask, ...initialPlacement };
    state.ink = ink;
    $("ink-settings").open = false;
    artMessage("");
    moving(true);
    change();
  } catch (err) {
    if (id === uploadSerial && editingArtwork()) {
      artMessage(err.message + (state.artwork ? " Your previous artwork is still selected." : ""), true);
    }
  } finally {
    if (id === uploadSerial) {
      artLoading = false;
      reflect();
    }
  }
}

$("art-pick").onclick = $("art-replace").onclick = () => $("art-file").click();
$("art-file").onchange = event => {
  const file = event.target.files[0];
  event.target.value = "";
  if (file) importArtwork(file);
};
$("art-editor").ondragover = event => {
  event.preventDefault();
  event.dataTransfer.dropEffect = "copy";
  $("art-editor").classList.add("over");
};
$("art-editor").ondragleave = () => $("art-editor").classList.remove("over");
$("art-editor").ondrop = event => {
  event.preventDefault();
  $("art-editor").classList.remove("over");
  const file = event.dataTransfer.files[0];
  if (file) importArtwork(file);
};
$("art-sample").onclick = () => importArtwork(null);
$("art-remove").onclick = () => {
  remember();
  replace({ ...state, artwork: null, ink: null }, true);
  $("art-pick").focus();
};
$("move-art").onclick = () => moving(!stage.placing);
$("art-center").onclick = () => {
  remember();
  state.artwork = place(state.artwork, { x: 0, y: 0 });
  change();
};
function dragArtwork(delta) {
  if (!delta) { editing = null; return; }
  if (!editingArtwork() || !state.artwork || artLoading) return;
  const a = state.artwork;
  const next = place(a, { x: delta.x ?? a.x + delta.dx, y: delta.y ?? a.y + delta.dy });
  if (a.x === next.x && a.y === next.y) return;
  if (editing !== $("ring")) remember();
  editing = $("ring");
  state.artwork = next;
  change();
}
$("art-controls").oninput = ({ target }) => {
  if (!state.artwork || artLoading) return;
  const { id, valueAsNumber } = target;
  if (editing !== target) remember();
  editing = target;
  if (id === "threshold" || id === "invert") {
    const ink = { ...state.ink, threshold: $("threshold").valueAsNumber, invert: $("invert").checked };
    $("threshold-out").value = ink.threshold;
    try {
      state.artwork = { ...state.artwork, mask: makeMask(ink) };
      state.ink = ink;
      artMessage("");
    } catch (e) {
      // Restore the last valid values on release so there is no ambiguity
      // between the settings shown and the geometry that can be approved.
      artMessage(e.message + " Keeping the last valid engraving.", true);
      return;
    }
  } else {
    state.artwork = place(state.artwork, { [id.slice(4)]: valueAsNumber });
  }
  change();
};
$("ink-settings").onchange = () => reflect();
$("download").onclick = () => saveProof(stage, info);

function specifications(i) {
  const ordered = i.ordered.map(([label, value]) => label === "Artwork proof" ? [label, value.slice(3, 15).toUpperCase()] : [label, value]);
  const rows = [...ordered, ["Inside diameter", `${i.inside_mm.toFixed(2)} mm`], ["Est. metal weight", grams(i)]];
  if (i.stones) rows.push(["Stone count", i.stones]);
  if (i.bridge_mm != null) rows.push(["Between seats", `${i.bridge_mm.toFixed(2)} mm`]);
  return rows;
}

function specs(list, i) {
  list.replaceChildren();
  for (const [label, value] of specifications(i)) {
    const dt = document.createElement("dt"), dd = document.createElement("dd");
    dt.textContent = label;
    dd.textContent = value;
    list.append(dt, dd);
  }
}

function showView(name) {
  if (!stage) return;
  if (stage.placing) moving(false);
  camera = name;
  for (const button of document.querySelectorAll("[data-view]")) {
    button.setAttribute("aria-pressed", String(button.dataset.view === name));
  }
  if (!name) return;
  stage.face(...(name === "edge" ? [info?.engraving_low ? Math.PI : 0, 0] : VIEWS[name]));
  stage.magnify(0);
}

function ready(data) {
  info = data.info;
  if (stage) {
    stage.show(data);
    $("wait").hidden = true;
  }
  const finished = data.detail >= 2;
  $("ring").dataset.ready = String(finished);
  if (data.detail === 2 && (info.config.monogram || info.config.crest || info.config.artwork)) settle = setTimeout(polish, 500);
  // Mirror the bench's stone cap when a narrower band is selected.
  const c = info.config;
  if (c.stone.Solitaire && state.gem !== c.stone.Solitaire.mm) {
    state.gem = c.stone.Solitaire.mm;
    notice(`Stone size adjusted to ${mm(state.gem)} to fit the band.`);
  }
  if (c.stone.Eternity && state.melee !== c.stone.Eternity.mm) {
    state.melee = c.stone.Eternity.mm;
    notice(`Row stones adjusted to ${mm(state.melee)} to fit the band.`);
  }
  const dropped = (text, drawn) => [...text].filter((x) => x.trim() && !drawn.includes(x));
  const missing = [
    ...dropped(base().signet && state.face === "letters" ? state.monogram : "", c.monogram),
    ...dropped(base().sides ? state.engraving : "", c.engraving),
  ];
  const warnings = [];
  if (missing.length) warnings.push(`This font leaves out ${[...new Set(missing)].join(" ")}. Try the other font or describe the lettering in your notes.`);
  if (info.fine_lettering) warnings.push("Some letter strokes may be too fine to cast clearly. Try shorter wording or the other font.");
  $("undrawn").hidden = !warnings.length;
  $("undrawn").textContent = warnings.join(" ");
  if (camera === "edge" && info.engraving_low == null) showView("three");
  if (focusDetail === "edge" && camera !== "edge" && info.engraving_low != null) showView("edge");
  if (focusDetail === "top" && camera !== "top" && c.monogram) showView("top");
  focusDetail = null;
  reflect();
  if (finished) {
    save();
    if (initialView === "dimensions") showDimensions();
    if (initialView === "metal") category("metal-section");
    if (initialView === "sample" && state.face === "artwork") $("art-sample").click();
    initialView = null;
  }
}

function engine() {
  worker?.terminate();
  drawing = queued = null;
  worker = new Worker("worker.js", { type: "module" });
  worker.onmessage = hear;
  worker.onerror = () => catalog ? stumbled() : noStage("The ring didn't load. Reload the page to try again.");
}

function stumbled() {
  info = null;
  reflect();
  $("ring").dataset.ready = "failed";
  noStage("The preview stopped. Change an option or undo to try again.");
  clearTimeout(settle);
  if (++stumbles <= 2) return engine();
  worker.terminate();
  worker = null;
}

/** Sharpens letters in a worker of its own, so the controls never wait for it. */
function polish() {
  if (!polisher) {
    polisher = new Worker("worker.js", { type: "module" });
    polisher.onmessage = ({ data }) => {
      if (data.kind === "ring" && !data.error && data.id === latest && !$("proof").open && !$("quote").open) hear({ data });
    };
  }
  polisher.postMessage({ kind: "ring", id: latest, config: config(), detail: 3 });
}

// Keep at most one build waiting on the main worker during an artwork drag.
// Display intermediate geometry while the latest placement is being cut.
let drawing, queued;
function build(detail) {
  latest += 1;
  if (!worker) engine();
  const job = { kind: "ring", id: latest, config: config(), detail };
  if (drawing) queued = job;
  else worker.postMessage(drawing = job);
}

const past = [], future = [];
let editing, focusDetail;
function remember() {
  past.push({ ...state });
  if (past.length > 60) past.shift();
  future.length = 0;
}

function change() {
  approval = null;
  info = null;
  $("undrawn").hidden = true;
  $("ring").dataset.ready = "false";
  reflect();
  save();
  build(1);
  clearTimeout(settle);
  settle = setTimeout(() => build(2), 260);
}

function replace(next, resetView = false) {
  uploadSerial++;
  artLoading = false;
  artMessage("");
  const prev = state;
  state = { ...next };
  editing = focusDetail = null;
  browse(base().signet);
  if (prev.metal !== state.metal) redrawShapes();
  if (resetView) showView("three");
  change();
}

function historyMove(from, to) {
  if (!from.length || !catalog) return;
  to.push({ ...state });
  replace(from.pop());
}

// One offscreen painter is shared by the shape palette and the gallery.
const thumbs = new Map();
function drawThumb(id) {
  const ring = thumbs.get(id);
  const canvas = document.querySelector(`[data-thumb="${id}"]`);
  if (!ring || !canvas || !little) return;
  const [x, y, z, r] = ring.info.ball;
  const preset = canvas.dataset.starter;
  const s = preset === undefined ? state : { ...plain, ...starters[preset][1] };
  // Show the face outline on signets and the channel on a split shank.
  const [yaw, pitch] = preset !== undefined ? ANGLE : base({ base: id }).signet ? [-0.22, 1.27] :
    id === "Split" ? [-0.27, 0.34] : ANGLE;
  little.draw(ring, { yaw, pitch, tint: METALS[s.metal], stone: stoneColor(s)[2],
    clear: s.color === "Clear", mid: [x, y, z], radius: r, zoom: 1.02 });
  const ctx = canvas.getContext("2d");
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.drawImage(little.canvas, 0, 0, canvas.width, canvas.height);
}

function redrawShapes() {
  for (const b of catalog.bases) drawThumb(b.id);
}

function orderThumbs() {
  if (!little) return;
  for (const b of catalog.bases) {
    worker.postMessage({ kind: "thumb", id: b.id, detail: 0, config: { ...catalog.default, base: b.id, size: 9 } });
  }
  starters.forEach(([, patch], i) => {
    worker.postMessage({ kind: "thumb", id: "start" + i, detail: 1, config: config({ ...plain, ...patch }) });
  });
}

function gallery() {
  starters.forEach(([name, patch], i) => {
    const button = document.createElement("button");
    const canvas = Object.assign(document.createElement("canvas"), { width: 420, height: 360 });
    canvas.dataset.thumb = "start" + i;
    canvas.dataset.starter = i;
    canvas.hidden = !little;
    canvas.setAttribute("aria-hidden", "true");
    button.append(canvas, name);
    button.onclick = () => {
      remember();
      replace({ ...plain, ...patch, size: state.size }, true);
      $("designs").close();
      if (patch.stone === "one") category("stone-section", true);
      else openCategory(true);
    };
    $("starters").append(button);
  });
}

function noStage(why) {
  $("wait").textContent = why;
  $("wait").hidden = false;
}

function hear({ data }) {
  if (data.kind === "ready" && catalog) {
    build(2);
  } else if (data.kind === "ready") {
    catalog = storefront(data.catalog, jeweler);
    furnish();
    state = incoming();
    browse(base().signet);
    openCategory();
    try {
      stage = new Stage($("ring"));
      stage.onplace = dragArtwork;
      stage.onrestore = () => build(2);
      stage.onturn = () => { if (camera) showView(null); };
      stage.onzoom = (z) => {
        $("closer").disabled = z >= 2.25;
        $("farther").disabled = z <= 0.65;
      };
    } catch {
      noStage("3D is unavailable in this browser. You can still choose options and request a quote.");
      document.querySelector(".zoom").hidden = document.querySelector(".look__foot").hidden = true;
    }
    try {
      little = new Painter(Object.assign(document.createElement("canvas"), { width: 420, height: 360 }));
    } catch {
      for (const c of form.querySelectorAll("canvas[data-thumb]")) c.hidden = true;
    }
    form.inert = false;
    $("gallery").disabled = $("again").disabled = false;
    gallery();
    reflect();
    build(2);
    orderThumbs();
  } else if (data.kind === "failed") {
    noStage("The ring didn't load. Reload the page to try again.");
  } else if (data.kind === "thumb") {
    if (data.error || !little) return;
    little.drop(thumbs.get(data.id));
    thumbs.set(data.id, little.load(data));
    drawThumb(data.id);
  } else {
    if (drawing?.id === data.id) {
      drawing = null;
      if (queued) {
        worker.postMessage(drawing = queued);
        queued = null;
      }
    }
    if (data.id === latest) {
      if (data.error) return stumbled();
      stumbles = 0;
      ready(data);
    } else if (data.detail === 1 && data.info?.config.artwork && editingArtwork() &&
        data.info.config.artwork.mask === state.artwork?.mask && data.info.config.base === state.base) {
      stage?.show(data);
    }
  }
}

function startRevision() {
  delete state.legacySplit;
  if (state.rowSpacing === "Legacy") {
    state.rowSpacing = "Standard";
    notice("Stone spacing updated. Check the new count or undo to restore the original.");
  }
}

form.addEventListener("submit", (e) => e.preventDefault());
form.addEventListener("input", ({ target }) => {
  if (target.closest("#art-editor")) return;
  const { name, id, value } = target;
  // Keep a drag or an uninterrupted text edit as one undo step.
  if (editing !== target) remember();
  startRevision();
  editing = target.type === "range" || target.type === "text" ? target : null;
  if (name === "base") {
    state.base = value;
    state.width = null;
    state.strength = 1;
    showView("three");
  } else if (name === "face") {
    uploadSerial++;
    artLoading = false;
    state.face = value;
    artMessage("");
    if (value === "crest" && !state.crest) state.crest = catalog.crests[0].id;
    if (value === "artwork" && state.artwork) moving(true);
  } else if (name === "crest") {
    state.crest = value;
    if (camera !== "top") showView("top");
  } else if (name === "faceFont") {
    state.font = value;
  } else if (name === "strength") {
    state.strength = Number(value);
  } else if (name === "pattern") {
    state.pattern = Number(value);
    if (state.pattern >= 0) {
      state.engraving = "";
      showView("front");
    }
  } else if (name) {
    state[name] = value;
    if (name === "metal") redrawShapes();
    if (name === "stone") showView("three");
  } else if (id === "size") state.size = Number(value);
  else if (id === "crestScale") state.crestScale = Number(value);
  else if (id === "width") state.width = Number(value);
  else if (id === "gem") state[state.stone === "one" ? "gem" : "melee"] = Number(value);
  else if (id === "beads") state.beads = target.checked;
  else {
    state[id] = value;
    if (id === "engraving" && value.trim()) {
      state.pattern = -1;
      focusDetail = "edge";
    } else if (id === "monogram" && value.trim()) focusDetail = "top";
  }
  change();
});
form.addEventListener("change", () => editing = null);
form.addEventListener("focusout", () => editing = null);
for (const button of document.querySelectorAll("[data-family]")) {
  button.onclick = () => browse(button.dataset.family === "signet");
}
for (const button of document.querySelectorAll("[data-view]")) {
  button.onclick = () => showView(button.dataset.view);
}
$("inspect").onclick = () => {
  showView("top");
  stage.magnify(1);
};
for (const button of document.querySelectorAll(".quick-metal button")) {
  button.onclick = () => {
    if (state.metal === button.dataset.metal) return;
    form.querySelector(`[name=metal][value="${button.dataset.metal}"]`).click();
  };
}
function showDimensions() {
  drawDimensions(stage, info, $("drawing"), $("dimensions-list"));
  $("measurements").showModal();
}
$("dimensions").onclick = showDimensions;
$("closer").onclick = () => stage?.magnify(1);
$("farther").onclick = () => stage?.magnify(-1);
$("fit-view").onclick = () => showView("three");
$("undo").onclick = () => historyMove(past, future);
$("redo").onclick = () => historyMove(future, past);
addEventListener("keydown", (e) => {
  if (!(e.ctrlKey || e.metaKey) || e.key.toLowerCase() !== "z" || document.querySelector("dialog[open]")) return;
  if (e.target.matches("input[type=text],input:not([type]),textarea")) return;
  e.preventDefault();
  if (e.shiftKey) historyMove(future, past);
  else historyMove(past, future);
});

$("copy").onclick = async () => {
  const url = new URL(location.href);
  url.searchParams.delete("crest");
  url.searchParams.delete("view");
  url.hash = fragment(info.config, base());
  try {
    await navigator.clipboard.writeText(url.href);
    notice("Design link copied");
  } catch {
    window.prompt("Copy this design link", url.href);
  }
};
$("again").onclick = () => {
  remember();
  replace(plain, true);
  category("band-section", true);
  notice("Reset to a plain band. Undo restores your design.");
};
document.querySelector(".skip").onclick = (e) => {
  e.preventDefault();
  $("panel").focus({ preventScroll: true });
  $("panel").scrollIntoView({ block: "nearest" });
};
addEventListener("hashchange", () => {
  if (!catalog) return;
  if (location.hash.length > 1 && !location.hash.includes("=")) return save();
  for (const d of document.querySelectorAll("dialog[open]")) d.close();
  remember();
  replace(incoming(), true);
  openCategory(true);
});

for (const dialog of document.querySelectorAll("dialog")) {
  dialog.querySelector(".close").onclick = () => dialog.close();
}
// Private masks are saved locally only by an explicit bookmark. Never store
// the original file, source pixels, contact details or prior approval.
const shelf = "ring-studio.shelf." + document.documentElement.dataset.shop;
function readShelf() {
  const saved = JSON.parse(localStorage.getItem(shelf) || "[]");
  if (!Array.isArray(saved)) return [];
  return saved.slice(0, 12).filter(entry => typeof entry === "string" ? entry.startsWith("#s=") :
    typeof entry?.hash === "string" && entry.hash.startsWith("#s=") && validArtwork(entry.artwork));
}
function showShelf(update) {
  const host = $("saved");
  host.replaceChildren();
  try {
    if (update) localStorage.setItem(shelf, JSON.stringify(update));
    const saved = readShelf();
    $("saved-note").textContent = saved.length ? "" : "Save up to 12 designs in this browser, including any lettering.";
    for (const entry of saved) {
      const choice = readDesign(entry.hash ?? entry, catalog);
      if (entry.artwork && base(choice).signet) {
        choice.face = "artwork";
        choice.artwork = entry.artwork;
      }
      const row = document.createElement("div");
      const load = document.createElement("button");
      const remove = document.createElement("button");
      const label = document.createElement("span");
      label.textContent = [metals[choice.metal], "US " + choice.size, choice.monogram || choice.engraving,
        choice.artwork && choice.artwork.scale + "% · " + choice.artwork.rotation + "°"].filter(Boolean).join(" · ");
      if (choice.artwork) {
        const thumbnail = document.createElement("canvas");
        drawMask(thumbnail, choice.artwork.mask);
        load.append(thumbnail);
      }
      load.append(title(choice), label);
      load.onclick = () => {
        remember();
        replace(choice, true);
        $("designs").close();
        openCategory(true);
      };
      remove.className = "plain";
      remove.textContent = "Remove";
      remove.onclick = () => showShelf(saved.filter((item) => item !== entry));
      row.append(load, remove);
      host.append(row);
    }
    return saved;
  } catch {
    $("saved-note").textContent = "This browser cannot save designs. Check your storage settings.";
    return null;
  }
}
$("gallery").onclick = () => {
  showShelf();
  $("designs").showModal();
};
$("bookmark").onclick = () => {
  const saved = showShelf();
  if (!saved) return;
  const hash = fragment(info.config, base());
  const entry = info.config.artwork ? { hash, artwork: info.config.artwork } : hash;
  const others = saved.filter(item => JSON.stringify(entry) !== JSON.stringify(item));
  if (others.length === 12) {
    $("saved-note").textContent = "Remove a saved design to make space.";
    return;
  }
  if (showShelf([entry, ...others])) $("saved-note").textContent = "Design saved in this browser.";
};

// Read a size from the same quarter-size ladder used for the bore.
function nearest() {
  const col = $("metric").value === "diameter" ? 1 : 2;
  const sizes = catalog.measurements;
  const input = $("millimeters");
  const lo = Math.floor(sizes[0][col] * 10) / 10;
  const hi = Math.ceil(sizes.at(-1)[col] * 10) / 10;
  const v = input.valueAsNumber;
  if (!Number.isFinite(v) || v < lo || v > hi) {
    $("nearest").textContent = `Enter a measurement from ${lo} to ${hi} mm.`;
    $("apply-size").disabled = true;
    return null;
  }
  const result = sizes.reduce((a, b) => Math.abs(a[col] - v) < Math.abs(b[col] - v) ? a : b);
  $("nearest").textContent = `Nearest fit is US ${result[0]} with a ${result[1].toFixed(2)} mm inside diameter.`;
  $("apply-size").disabled = false;
  return result[0];
}
$("size-guide").onclick = () => {
  $("measure").reset();
  nearest();
  $("sizing").showModal();
  $("millimeters").focus();
};
$("measure").oninput = nearest;
$("measure").onsubmit = (event) => {
  event.preventDefault();
  const size = nearest();
  if (size == null) return;
  remember();
  startRevision();
  state.size = size;
  change();
  $("sizing").close();
};

// Keep a single comparison in memory, independent of the undo stack. Use
// matching camera angles and a single WebGL context even on small devices.
let pinned, candidate;
function snapshot() {
  const shot = { state: { ...state }, rows: new Map(specifications(info)), radius: info.ball[3] };
  if (!stage) return shot;
  const canvas = shot.image = Object.assign(document.createElement("canvas"), { width: 480, height: 380 });
  const [x, y, z, radius] = info.ball;
  const [yaw, pitch] = ANGLE;
  stage.painter.draw(stage.ring, { yaw, pitch, tint: METALS[state.metal], stone: stoneColor()[2],
    clear: state.color === "Clear", mid: [x, y, z], radius });
  const src = $("ring");
  const scale = Math.min(canvas.width, canvas.height) / Math.max(1, Math.min(src.width, src.height));
  const w = scale * src.width, h = scale * src.height;
  const ctx = canvas.getContext("2d");
  ctx.drawImage(src, (canvas.width - w) / 2, (canvas.height - h) / 2, w, h);
  stage.paint();
  return shot;
}

function comparisonShot(id, shot, radius) {
  const canvas = $(id).querySelector("canvas");
  canvas.hidden = !shot.image;
  if (canvas.hidden) return;
  // Undo the viewer's per-ring auto-fit. A smaller ring must look smaller,
  // even after a resize or when the saved version is replaced.
  const ratio = shot.radius / radius;
  const w = canvas.width * ratio, h = canvas.height * ratio;
  const ctx = canvas.getContext("2d");
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.drawImage(shot.image, (canvas.width - w) / 2, (canvas.height - h) / 2, w, h);
}

function differences(saved, current) {
  const body = $("differences").tBodies[0];
  body.replaceChildren();
  for (const label of new Set([...saved.keys(), ...current.keys()])) {
    const row = body.insertRow();
    const heading = document.createElement("th");
    heading.scope = "row";
    heading.textContent = label;
    row.append(heading);
    row.insertCell().textContent = saved.get(label) ?? "—";
    row.insertCell().textContent = current.get(label) ?? "—";
    row.classList.toggle("changed", saved.get(label) !== current.get(label));
  }
}
$("compare").onclick = () => {
  candidate = snapshot();
  $("pinned").hidden = $("use-pin").hidden = $("differences").hidden = !pinned;
  $("compare-hint").textContent = pinned ? "Changed details are highlighted." + (stage ? " Both rings use the same scale." : "") :
    "Save this version, make changes, then open Compare to see both side by side. Saved until you leave this page.";
  $("pin").textContent = pinned ? "Replace saved design" : "Save for comparison";
  const radius = Math.max(candidate.radius, pinned?.radius ?? 0);
  comparisonShot("current", candidate, radius);
  if (pinned) {
    comparisonShot("pinned", pinned, radius);
    differences(pinned.rows, candidate.rows);
  }
  $("comparison").showModal();
  $("comparison").scrollTop = 0;
};
$("pin").onclick = () => {
  pinned = candidate;
  $("comparison").close();
  notice("Design saved for comparison");
};
$("use-pin").onclick = () => {
  remember();
  replace(pinned.state, true);
  $("comparison").close();
};

// Snapshot the reviewed configuration before submitting. A late refinement
// can improve the preview but cannot silently alter an open quote.
let reviewed;
$("review").onclick = () => {
  if (!info.config.artwork) return openQuote(null);
  const model = info;
  reviewProof(stage, model, accepted => {
    if (info !== model || info.artwork_proof !== accepted.proof) return notice("Review the updated engraving first.");
    openQuote(accepted);
  });
};
$("recheck").onclick = () => {
  $("quote").close();
  $("review").click();
};
function openQuote(accepted) {
  approval = accepted;
  reviewed = info.config;
  wrong("");
  $("recheck").hidden = !accepted;
  specs($("sum"), info);
  const price = referencePrice(reviewed);
  $("review-price").hidden = !price;
  $("review-price").textContent = price + ". This is a planned catalog price for comparison. Custom work is priced separately.";
  $("quote-note").textContent = [
    reviewed.crest || accepted ? "This engraved face is prepared for lost-wax casting." : "",
    info.fine_artwork ? $("fine-art").textContent : "",
    $("undrawn").hidden ? "" : $("undrawn").textContent,
    info.fine_crest ? $("delicate").textContent : "",
    info.fine_pattern ? $("fine-pattern").textContent : "",
    reviewed.row_spacing === "Legacy" ? "This saved row needs a spacing check before casting." : "",
    preview ? "Private preview. Use sample contact details. Test requests are saved separately and no email is sent." :
      "We’ll email you a quote. Most rings take 2 to 3 weeks to make.",
  ].filter(Boolean).join(" ");
  $("quote").showModal();
  $("quote").scrollTop = 0;
}
const ask = $("ask");
const sent = { body: "", id: "" };

/** One number per thing sent, so pressing again after a lost reply is not a second request. */
function submission(body) {
  if (sent.body !== body) {
    sent.body = body;
    sent.id = [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");
  }
  return sent.id;
}

function wrong(text, field) {
  $("wrong").textContent = text;
  $("wrong").hidden = !text;
  for (const f of ask.elements) f.removeAttribute("aria-invalid");
  if (field) {
    field.setAttribute("aria-invalid", "true");
    field.setAttribute("aria-describedby", "wrong");
    field.focus();
  }
}

ask.addEventListener("submit", async (e) => {
  e.preventDefault();
  const { name, email, notes, website } = ask.elements;
  if (!name.value.trim()) return wrong("Add your name so we know who to answer.", name);
  if (!email.value.trim() || !email.checkValidity()) return wrong("Add an email address we can send the price to.", email);
  if (!catalog) return wrong("The ring is still loading. Try again in a moment.");
  wrong("");
  const send = $("send");
  send.disabled = true;
  send.textContent = "Sending";
  const what = { config: reviewed, design: reviewed.artwork ? "" : fragment(reviewed, base({ base: reviewed.base })), name: name.value, email: email.value, notes: notes.value, website: website.value };
  if (reviewed.artwork) what.approval = approval;
  const quit = new AbortController();
  const patience = setTimeout(() => quit.abort(), 20000);
  try {
    const reply = await fetch("api/quote", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ ...what, submission: submission(JSON.stringify(what)) }),
      signal: quit.signal,
    });
    const said = await reply.json().catch(() => ({}));
    if (!reply.ok || !said.reference) throw new Error(said.error || "");
    $("ref").textContent = said.reference;
    $("delivery").textContent = preview ? "Test request saved. No email was sent." : `We’ll email a quote to ${what.email.trim()}.`;
    ask.hidden = true;
    $("done").hidden = false;
    $("done").focus();
    $("done").scrollIntoView({ block: "center" });
  } catch (err) {
    wrong(err.message && err.name === "Error" ? err.message : "That didn't send. Your design is still here, so try again in a minute.");
  } finally {
    clearTimeout(patience);
    send.disabled = false;
    send.textContent = preview ? "Save test request" : "Request quote";
  }
});
$("more").onclick = () => $("quote").close();
$("quote").addEventListener("close", () => {
  if (!$("done").hidden) {
    sent.body = "";
    $("done").hidden = true;
    ask.reset();
    ask.hidden = false;
  }
});
engine();
