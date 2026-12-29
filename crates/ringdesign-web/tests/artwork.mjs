import test from "node:test";
import assert from "node:assert/strict";
import { makeMask, place, initialPlacement, validArtwork } from "../web/artwork.js";
import { plain, configuration, fragment } from "../web/design.js";

function mark(width, height, ink) {
  const pixels = Uint8Array.from({ length: width * height }, (_, i) =>
    ink(i % width, Math.floor(i / width)) ? 0 : 255);
  return { width, height, pixels, alpha: new Uint8Array(pixels.length).fill(255), threshold: 128, invert: false };
}
const source = mark(64, 64, (x, y) => x < 18 || y > 49);
const artwork = { ...initialPlacement, mask: makeMask(source) };

test("trim paper without mirroring or distorting a mark", () => {
  const padded = mark(100, 120, (x, y) => x >= 10 && x < 74 && y >= 18 && y < 82 && (x < 28 || y > 67));
  assert.equal(makeMask(padded), artwork.mask);
  assert.equal(artwork.mask.length, 24576);
  const bytes = Buffer.from(artwork.mask, "base64");
  const ink = (x, y) => Boolean(bytes[y * 48 + (x >> 3)] & (128 >> (x % 8)));
  assert(ink(90, 100));
  assert(ink(280, 300));
  assert(!ink(280, 100));
  assert(!ink(0, 0));
});

test("white on transparent matches black on white and blank art fails", () => {
  const white = mark(64, 64, () => false);
  assert.throws(() => makeMask(white), /No clear mark/);
  const alpha = source.pixels.map(value => 255 - value);
  assert.equal(makeMask({ ...white, alpha, invert: true }), artwork.mask);
  assert.throws(() => makeMask(mark(384, 384, (x, y) => (x + y) % 2 === 0)), /fine detail/);
});

test("drag, resize and rotate respect the reserved metal at the rim", () => {
  const moved = place(artwork, { x: 7, y: -6, rotation: 32 });
  assert(validArtwork(moved));
  assert.equal(artwork.x, 0);
  assert(validArtwork(place(artwork, { x: -600, y: 346 })));
  const enlarged = place(moved, { scale: 100 });
  assert.equal(Math.hypot(enlarged.x, enlarged.y), 0);
  assert(!validArtwork({ ...enlarged, y: 1 }));
  assert(!validArtwork({ ...moved, depth: 280.5 }));
});

test("a private engraving replaces the crest and drops out on a band", () => {
  const b = { id: "SignetRound", signet: true, beads: true };
  const s = { ...plain, base: b.id, face: "artwork", crest: "taiko-giri", monogram: "KM", artwork, beads: true };
  const c = configuration(s, b);
  assert.equal(c.artwork, artwork);
  assert.equal(c.crest, null);
  assert.equal(c.monogram, "");
  assert.equal(c.milgrain, false);
  assert.equal(fragment(c, b), "#s=SignetRound");
  assert.equal(configuration({ ...s, base: "Court" }, { id: "Court", signet: false }).artwork, null);
});
