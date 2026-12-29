import { Stage, Painter, METALS } from "./stage.js";

const $ = (id) => document.getElementById(id);
const form = $("choices");
const root = document.documentElement;
const VIEWS = { three: [-0.62, 0.5], front: [0, 0.02], top: [-Math.PI / 2, 1.5], side: [-Math.PI / 2, 0.12] };
const METAL_INDEX = { silver: 0, bronze: 1, gold: 0 };

let stage = null;
let catalog = null;
let info = null;
let latest = 0;
let settle = 0;
const state = {};

const base = () => catalog.bases.find((b) => b.id === state.base);
const mm = (v) => `${Number(v.toFixed(1))} mm`;
const checked = (name) => form.querySelector(`[name=${name}]:checked`)?.value;

/** The choices in the shape the engine reads. */
function config() {
  const b = base();
  let stone = "None";
  if (b.stones && state.stone === "one") stone = { Solitaire: { cut: state.cut, mm: state.gem } };
  if (b.row && state.stone === "row") stone = { Eternity: { mm: state.melee } };
  return {
    base: state.base, size: state.size, metal: METAL_INDEX[state.metal], gold_plated: state.metal === "gold",
    stone, stone_color: state.color, bezel: state.setting === "collar",
    pattern: b.sides && state.pattern >= 0 ? state.pattern : null,
    milgrain: b.beads && state.beads, engraving: b.sides ? state.engraving : "", monogram: b.signet ? state.monogram : "",
    script_font: state.font === "script", customer: "", width_mm: state.width,
  };
}

const SHORT = { base: "s", size: "z", metal: "m", width: "w", stone: "g", cut: "c", color: "k", setting: "t", gem: "d", melee: "e", pattern: "p", beads: "b", engraving: "x", monogram: "a", font: "f" };

function defaults() {
  return {
    base: "Court", size: 9, metal: "silver", width: null, stone: "none", cut: "Round", color: "Red", setting: "claws",
    gem: 6, melee: 2, pattern: -1, beads: false, engraving: "", monogram: "", font: "serif",
  };
}

/** The design as the address carries it. */
function fragment() {
  const plain = defaults();
  const out = new URLSearchParams();
  for (const [k, short] of Object.entries(SHORT)) if (state[k] !== plain[k]) out.set(short, state[k]);
  return `#${out}`;
}

/** Browsers refuse address changes that come too fast; the next one catches up. */
function save() {
  try {
    history.replaceState(null, "", fragment());
  } catch {
    clearTimeout(save.later);
    save.later = setTimeout(save, 3000);
  }
}

/** Reads a design from the address, keeping only what the page offers. */
function restore() {
  Object.assign(state, defaults());
  const from = new URLSearchParams(location.hash.slice(1));
  const pick = (k, ok) => {
    const v = from.get(SHORT[k]);
    if (v === null) return;
    const value = typeof state[k] === "number" || k === "width" ? Number(v) : typeof state[k] === "boolean" ? v === "true" : v;
    if (ok(value)) state[k] = value;
  };
  const among = (list) => (v) => list.includes(v);
  const between = (lo, hi) => (v) => Number.isFinite(v) && v >= lo && v <= hi;
  pick("base", among(catalog.bases.map((b) => b.id)));
  pick("size", (v) => between(...catalog.size)(v) && Number.isInteger(v * 4));
  pick("metal", among(["silver", "bronze", "gold"]));
  pick("width", between(base().width[0], base().width[2]));
  pick("stone", among(["none", "one", "row"]));
  pick("cut", among(catalog.cuts.map((c) => c.id)));
  pick("color", among(catalog.colors.map((c) => c[0])));
  pick("setting", among(["claws", "collar"]));
  pick("gem", between(3, 8));
  pick("melee", between(1, 2.5));
  pick("pattern", among(catalog.patterns.map((_, i) => i)));
  pick("beads", () => true);
  pick("engraving", (v) => v.length <= catalog.engraving_max);
  pick("monogram", (v) => v.length <= catalog.monogram_max);
  pick("font", among(["serif", "script"]));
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
    const c = Object.assign(document.createElement("canvas"), { width: 200, height: 200 });
    c.dataset.thumb = id;
    c.setAttribute("aria-hidden", "true");
    return c;
  });
  radios($("cuts"), "cut", catalog.cuts.map((c) => ({ value: c.id, label: c.label })));
  radios($("colors"), "color", catalog.colors.map((c) => ({ value: c[0], label: c[1] })), (id) => {
    const i = document.createElement("i");
    i.className = "gem";
    i.style.setProperty("--c", toHex(catalog.colors.find((c) => c[0] === id)[2]));
    return i;
  });
  radios($("patterns"), "pattern", [{ value: -1, label: "Plain" }, ...catalog.patterns.map((p, i) => ({ value: i, label: p }))]);
  for (let s = catalog.size[0]; s <= catalog.size[1]; s += 0.25) $("size").add(new Option(String(s), s));
}

/** Puts the state on the controls and hides what the shape cannot carry. */
function reflect() {
  const b = base();
  for (const name of ["base", "metal", "stone", "cut", "setting", "color", "pattern", "font"]) {
    const box = form.querySelector(`[name=${name}][value="${state[name]}"]`);
    if (box) box.checked = true;
  }
  root.dataset.metal = state.metal;
  $("size").value = state.size;
  $("beads").checked = state.beads;
  for (const id of ["engraving", "monogram"]) if ($(id).value !== state[id]) $(id).value = state[id];
  const [lo, usual, hi] = b.width;
  Object.assign($("width"), { min: lo, max: hi });
  $("width").value = state.width ?? usual;
  $("width-out").value = mm(state.width ?? usual);
  $("width-name").textContent = b.signet ? "Face width" : "Band width";
  $("blurb").textContent = b.blurb;
  $("metal-note").hidden = state.metal !== "gold";
  $("stones").hidden = !b.stones;
  $("row-option").hidden = !b.row;
  const one = state.stone === "one";
  const some = b.stones && (one || (state.stone === "row" && b.row));
  if (b.stones && !b.row && state.stone === "row") form.querySelector("[name=stone][value=none]").checked = true;
  $("stone-more").hidden = !some;
  $("cuts").hidden = $("settings").hidden = !one;
  const known = info?.config.base === state.base;
  const top = one ? (known ? info.stone_max_mm : 8) : known ? info.row_max_mm : 2.5;
  Object.assign($("gem"), { min: one ? 3 : 1, max: top });
  const size = Math.min(one ? state.gem : state.melee, top);
  $("gem").step = one ? 0.5 : 0.1;
  $("gem").value = size;
  $("gem-out").value = mm(size);
  $("monogram-wrap").hidden = !b.signet;
  $("sides").hidden = !b.sides;
  $("beads-wrap").hidden = !b.beads || (b.signet && state.monogram.trim() !== "");
  $("fonts").hidden = !((b.signet && state.monogram.trim()) || (b.sides && state.engraving.trim()));
  if (stage) {
    stage.setMetal(state.metal);
    const [, , tint] = catalog.colors.find((c) => c[0] === state.color);
    stage.setStone(tint, state.color === "Clear");
  }
}

const METAL_WORDS = { silver: ".925 silver", bronze: "bronze", gold: "24k gold plate over silver" };

function tell() {
  if (!info) return;
  const grams = state.metal === "bronze" ? info.bronze_g : info.silver_g;
  const what = `${info.label}, size ${state.size}`;
  const weight = `About ${grams.toFixed(1)} g in ${METAL_WORDS[state.metal]}`;
  const color = catalog.colors.find((c) => c[0] === state.color)[1].toLowerCase();
  const gem = info.config.stone;
  let stones = "";
  if (gem.Solitaire) {
    const cut = catalog.cuts.find((c) => c.id === gem.Solitaire.cut).label.toLowerCase();
    stones = `${mm(gem.Solitaire.mm)} ${color} ${cut} stone`;
  } else if (gem.Eternity) stones = `${info.stones} ${color} stones, ${mm(gem.Eternity.mm)} each`;
  $("tally").replaceChildren(Object.assign(document.createElement("b"), { textContent: what }), weight);
  $("inside").textContent = `${info.inside_mm.toFixed(1)} mm across the inside`;
  $("sum").textContent = [`${what}. ${weight}`, stones].filter(Boolean).join(", ") + ".";
  $("bar-say").textContent = `${what}, ${grams.toFixed(1)} g`;
  const lost = (typed, cut) => [...typed].filter((c) => c.trim() && ![...cut].includes(c));
  const b = base();
  const gone = [...(b.signet ? lost(state.monogram, info.config.monogram) : []), ...(b.sides ? lost(state.engraving, info.config.engraving) : [])];
  $("undrawn").hidden = !gone.length;
  $("undrawn").textContent = gone.length ? `This lettering has no ${[...new Set(gone)].join(" ")}, so it's left out. Try the other lettering, or tell us in the notes.` : "";
}

/** Says plainly that the picture is not the ring being asked about. */
function undrawn() {
  info = null;
  const what = `${base().label}, size ${state.size}`;
  $("tally").replaceChildren(Object.assign(document.createElement("b"), { textContent: what }), "This one didn't draw, so the picture is an earlier ring.");
  $("sum").textContent = `${what}. The picture didn't draw, but your choices are saved with your request.`;
  $("bar-say").textContent = what;
  $("inside").textContent = "";
  $("ring").dataset.ready = "failed";
}

let worker = null;
let stumbles = 0;

/** Starts the engine, or a fresh one after a build stopped it. */
function engine() {
  worker?.terminate();
  worker = new Worker("worker.js", { type: "module" });
  worker.onmessage = hear;
  worker.onerror = () => (catalog ? stumbled() : noStage("The ring didn't load. Reload the page to try again."));
}

function stumbled() {
  undrawn();
  stumbles += 1;
  if (stumbles <= 3) return engine();
  worker.terminate();
  worker = null;
}

let polisher = null;

/** Sharpens letters in a worker of its own, so the controls never wait for it. */
function polish() {
  if (!polisher) {
    polisher = new Worker("worker.js", { type: "module" });
    polisher.onmessage = ({ data }) => {
      if (data.kind === "ring" && !data.error && data.id === latest) hear({ data });
    };
  }
  polisher.postMessage({ kind: "ring", id: latest, config: config(), detail: 3 });
}

function build(detail) {
  latest += 1;
  if (!worker) engine();
  worker.postMessage({ kind: "ring", id: latest, config: config(), detail });
}

/** A quick build now and the fine one when the controls rest. */
function change() {
  save();
  reflect();
  $("ring").dataset.ready = "false";
  build(1);
  clearTimeout(settle);
  settle = setTimeout(() => build(2), 260);
}

const thumbs = new Map();
let little = null;

function drawThumb(id) {
  const ring = thumbs.get(id);
  const canvas = document.querySelector(`[data-thumb="${id}"]`);
  if (!ring || !canvas || !little) return;
  const [x, y, z, r] = ring.info.ball;
  little.draw(ring, { yaw: -0.62, pitch: 0.62, tint: METALS[state.metal], mid: [x, y, z], radius: r, zoom: 1.02 });
  canvas.getContext("2d").drawImage(little.canvas, 0, 0, canvas.width, canvas.height);
}

function orderThumbs() {
  try {
    little = new Painter(Object.assign(document.createElement("canvas"), { width: 200, height: 200 }));
  } catch {
    return;
  }
  for (const b of catalog.bases) {
    worker.postMessage({ kind: "thumb", id: b.id, detail: 0, config: { ...catalog.default, base: b.id, size: 9 } });
  }
}

function noStage(why) {
  $("wait").textContent = why;
}

function hear({ data }) {
  if (data.kind === "ready" && catalog) {
    if (stumbles < 2) build(2);
  } else if (data.kind === "ready") {
    catalog = data.catalog;
    furnish();
    restore();
    try {
      stage = new Stage($("ring"));
      stage.metalName = state.metal;
      stage.onrestore = () => build(2);
      $("ring").dataset.ready = "false";
    } catch {
      noStage("This browser can't draw in 3D. Your choices still work, and we can still price them.");
    }
    reflect();
    build(2);
    orderThumbs();
  } else if (data.kind === "failed") {
    noStage("The ring didn't load. Reload the page to try again.");
  } else if (data.kind === "thumb") {
    if (data.error || !little) return;
    thumbs.set(data.id, little.load(data));
    drawThumb(data.id);
  } else if (data.id === latest) {
    if (data.error) return stumbled();
    stumbles = 0;
    info = data.info;
    if (stage) {
      stage.show(data);
      $("wait").hidden = true;
    }
    $("ring").dataset.ready = String(data.detail >= 2);
    if (data.detail === 2 && base().signet && info.config.monogram) settle = setTimeout(polish, 500);
    reflect();
    tell();
  }
}
engine();

form.addEventListener("submit", (e) => e.preventDefault());
form.addEventListener("input", ({ target }) => {
  const { name, id, value } = target;
  if (name === "base") {
    state.base = value;
    state.width = null;
  } else if (name === "pattern") {
    state.pattern = Number(value);
    if (state.pattern >= 0) state.engraving = "";
  } else if (name === "metal") {
    state.metal = value;
    save();
    reflect();
    tell();
    for (const b of catalog.bases) drawThumb(b.id);
    return;
  } else if (name === "color") {
    state.color = value;
    save();
    reflect();
    tell();
    return;
  } else if (name) state[name] = value;
  else if (id === "size") state.size = Number(value);
  else if (id === "width") state.width = Number(value);
  else if (id === "gem") state[state.stone === "one" ? "gem" : "melee"] = Number(value);
  else if (id === "beads") state.beads = target.checked;
  else {
    state[id] = value;
    if (id === "engraving" && value.trim()) state.pattern = -1;
  }
  change();
});

document.querySelector(".views").addEventListener("click", ({ target }) => {
  const view = VIEWS[target.dataset?.view];
  if (view && stage) stage.face(...view);
});

$("copy").addEventListener("click", async ({ target }) => {
  save();
  const say = (t) => {
    target.textContent = t;
    setTimeout(() => (target.textContent = "Copy a link to this ring"), 2200);
  };
  try {
    await navigator.clipboard.writeText(location.href);
    say("Link copied");
  } catch {
    say("Copy the address from the address bar");
  }
});

$("again").addEventListener("click", () => {
  Object.assign(state, defaults());
  change();
  tell();
});

/** Moves to a part of the page and leaves the design in the address alone. */
function jump(link, to, focus) {
  link.addEventListener("click", (e) => {
    e.preventDefault();
    to.scrollIntoView();
    focus.focus({ preventScroll: true });
  });
}
jump(document.querySelector(".skip"), $("panel"), $("panel"));
jump(document.querySelector(".bar .btn"), $("ask"), $("ask").elements.name);

addEventListener("hashchange", () => {
  if (location.hash.length > 1 && !location.hash.includes("=")) return save();
  restore();
  change();
});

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
  const what = { config: config(), design: fragment(), name: name.value, email: email.value, notes: notes.value, website: website.value };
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
    if (!reply.ok) throw new Error(said.error || "");
    $("ref").textContent = said.reference;
    $("to").textContent = email.value.trim();
    ask.hidden = true;
    $("done").hidden = false;
    $("done").focus();
    $("done").scrollIntoView({ block: "center" });
  } catch (err) {
    wrong(err.message && err.name === "Error" ? err.message : "That didn't send. Your design is still here, so try again in a minute.");
  } finally {
    clearTimeout(patience);
    send.disabled = false;
    send.textContent = "Ask for a price";
  }
});

$("more").addEventListener("click", () => {
  sent.body = "";
  $("done").hidden = true;
  ask.hidden = false;
  $("panel").scrollIntoView();
});

new IntersectionObserver(([e]) => $("bar").classList.toggle("is-away", e.isIntersecting), { rootMargin: "0px 0px -80px" }).observe(ask);
