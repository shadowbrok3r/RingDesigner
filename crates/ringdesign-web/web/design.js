// The original short keys and defaults are part of every shared design URL.
const SHORT = {
  base: "s", size: "z", metal: "m", width: "w", stone: "g", cut: "c", color: "k", setting: "t",
  gem: "d", melee: "e", pattern: "p", beads: "b", engraving: "x", monogram: "a", font: "f",
  coverage: "r", spacing: "i", strength: "h", rowSpacing: "q", crest: "crest", crestScale: "scale", finish: "finish",
};

export const plain = {
  base: "Court", size: 9, metal: "silver", width: null, stone: "none", cut: "Round", color: "Red", setting: "claws",
  gem: 6, melee: 2, pattern: -1, beads: false, engraving: "", monogram: "", font: "serif",
  coverage: "Full", spacing: "Classic", strength: 1, rowSpacing: "Standard",
  face: "plain", crest: "", crestScale: 90, finish: "Polished", artwork: null, ink: null,
};

export const kingsDesigns = [
  ["Hollyhock seal", { base: "SignetRound", face: "crest", crest: "mitsuba-aoi", width: 15 }],
  ["Takeda shield", { base: "SignetShield", face: "crest", crest: "takeda-bishi", metal: "bronze", finish: "Satin", pattern: 2, spacing: "Wide" }],
  ["Octagonal monogram", { base: "SignetOctagon", face: "letters", metal: "gold", monogram: "KA" }],
  ["Braided band", { base: "WideBand", pattern: 1, metal: "silver", beads: true }],
];

export const jewelerDesigns = [
  ["Cathedral solitaire", { base: "Cathedral", stone: "one", color: "Green", metal: "gold", cut: "Cushion" }],
  ["Half eternity", { stone: "row", coverage: "Half", color: "Clear" }],
  ["Oval signet", { base: "SignetOval", metal: "gold", face: "letters", monogram: "K" }],
  ["Braided band", { base: "WideBand", pattern: 1, metal: "bronze", beads: true }],
];

export function storefront(catalog, jeweler) {
  if (jeweler) return catalog;
  return {
    ...catalog,
    bases: catalog.bases.filter((b) => b.id !== "Cathedral").map((b) => ({ ...b, stones: false, row: false })),
  };
}

export function configuration(s, b) {
  const one = b.stones && s.stone === "one";
  const row = b.row && s.stone === "row";
  const crest = b.signet && s.face === "crest" ? s.crest || null : null;
  const artwork = b.signet && s.face === "artwork" ? s.artwork : null;
  const monogram = b.signet && s.face === "letters" ? s.monogram : "";
  const engraving = b.sides ? s.engraving : "";
  const pattern = b.sides && s.pattern >= 0 && !engraving.trim() ? s.pattern : null;
  return {
    // Explicit strength also selects the protected pattern area on new split shanks.
    shank_strength: s.strength === 1 && (s.base !== "Split" || s.legacySplit) ? null : b.strength?.[s.strength] ?? null,
    base: s.base, size: s.size, metal: s.metal === "bronze" ? 1 : 0, gold_plated: s.metal === "gold",
    stone: one ? { Solitaire: { cut: s.cut, mm: s.gem } } : row ? { Eternity: { mm: s.melee } } : "None",
    stone_color: one || row ? s.color : "Clear", bezel: one && s.setting === "collar",
    row_coverage: row ? s.coverage : plain.coverage, row_spacing: row ? s.rowSpacing : plain.rowSpacing, pattern,
    pattern_spacing: pattern === null ? plain.spacing : s.spacing,
    milgrain: b.beads && !monogram.trim() && !crest && !artwork && s.beads, engraving, monogram,
    crest, crest_scale: crest ? s.crestScale : plain.crestScale, finish: s.finish, artwork,
    script_font: Boolean((engraving || monogram) && s.font === "script"), customer: "", width_mm: s.width,
  };
}

// Generate links from the active, reconciled ring. A previous inscription or
// a hidden gemstone must never travel with a different design.
export function fragment(c, b) {
  const single = c.stone.Solitaire, row = c.stone.Eternity;
  const choices = {
    base: c.base, size: c.size, width: c.width_mm, finish: c.finish ?? "Polished",
    metal: c.gold_plated ? "gold" : c.metal === 1 ? "bronze" : "silver",
    beads: c.milgrain, engraving: c.engraving, monogram: c.monogram,
    font: c.script_font ? "script" : "serif",
  };
  if (c.shank_strength != null && b.strength) choices.strength = b.strength.indexOf(c.shank_strength);
  if (c.crest) Object.assign(choices, { crest: c.crest, crestScale: c.crest_scale });
  if (single) Object.assign(choices, { stone: "one", color: c.stone_color, cut: single.cut, gem: single.mm, setting: c.bezel ? "collar" : "claws" });
  if (row) Object.assign(choices, { stone: "row", color: c.stone_color, melee: row.mm, coverage: c.row_coverage });
  if (row && c.row_spacing !== "Legacy") choices.rowSpacing = c.row_spacing;
  if (c.pattern !== null) Object.assign(choices, { pattern: c.pattern, spacing: c.pattern_spacing });
  const out = new URLSearchParams();
  for (const [k, value] of Object.entries(choices)) {
    if (["base", "strength", "rowSpacing"].includes(k) || value !== plain[k]) out.set(SHORT[k], value);
  }
  return `#${out}`;
}

export function readDesign(hash, catalog) {
  const state = { ...plain };
  const from = new URLSearchParams(hash.slice(1));
  const pick = (k, ok) => {
    const v = from.get(SHORT[k]);
    if (v === null) return;
    const value = typeof state[k] === "number" || k === "width" ? Number(v) : typeof state[k] === "boolean" ? v === "true" : v;
    if (ok(value)) state[k] = value;
  };
  const among = (list) => (v) => list.includes(v);
  const between = (lo, hi) => (v) => Number.isFinite(v) && v >= lo && v <= hi;
  pick("base", among(catalog.bases.map((b) => b.id)));
  const b = catalog.bases.find((b) => b.id === state.base);
  const [lo, , hi] = b.width;
  pick("size", (v) => between(...catalog.size)(v) && Number.isInteger(v * 4));
  pick("metal", among(["silver", "bronze", "gold"]));
  pick("finish", among(["Polished", "Satin", "Matte"]));
  pick("width", between(lo, hi));
  if (b.stones) pick("stone", among(b.row ? ["none", "one", "row"] : ["none", "one"]));
  pick("cut", among(catalog.cuts.map((c) => c.id)));
  pick("color", among(catalog.colors.map((c) => c[0])));
  pick("setting", among(["claws", "collar"]));
  pick("gem", between(3, 8));
  pick("melee", between(1, 2.5));
  pick("coverage", among(["Half", "ThreeQuarter", "Full"]));
  pick("rowSpacing", among(["Standard", "Open"]));
  if (state.stone === "row" && !from.has(SHORT.rowSpacing) && !from.has(SHORT.coverage)) state.rowSpacing = "Legacy";
  pick("pattern", among(catalog.patterns.map((_, i) => i)));
  pick("strength", among([0, 1, 2]));
  if (state.base === "Split" && !from.has(SHORT.strength)) state.legacySplit = true;
  pick("spacing", among(["Classic", "Wide", "Close"]));
  pick("beads", () => true);
  pick("engraving", (v) => v.length <= catalog.engraving_max);
  if (b.signet) {
    pick("crest", among(catalog.crests.map((c) => c.id)));
    const [min, , max] = catalog.crest_scale;
    pick("crestScale", (v) => Number.isInteger(v) && between(min, max)(v));
    if (state.crest) state.face = "crest";
    else {
      pick("monogram", (v) => v.length <= catalog.monogram_max);
      if (state.monogram) state.face = "letters";
    }
  }
  pick("font", among(["serif", "script"]));
  return state;
}
