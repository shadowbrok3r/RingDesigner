import test from "node:test";
import assert from "node:assert/strict";
import { N, clean, offset, pack, stroke, unpack } from "../web/workshop-mask.js";
import { makeMask } from "../web/artwork.js";

const blank = () => new Uint8Array(N * N);
const at = (x, y) => y * N + x;
const count = mask => mask.reduce((n, p) => n + p, 0);

test("workshop round trip preserves the customer's mask and its orientation", () => {
  const pixels = Uint8Array.from({length: 64 * 64}, (_, i) => i % 64 < 18 || i >= 50 * 64 ? 0 : 255);
  const mask = makeMask({width: 64, height: 64, pixels, alpha: new Uint8Array(pixels.length).fill(255),
    threshold: 128, invert: false});
  const art = unpack(mask);
  assert.equal(pack(art), mask);
  assert.equal(art[at(90, 100)], 1);
  assert.equal(art[at(280, 100)], 0);
  assert.equal(art[at(280, 300)], 1);
  assert.throws(() => unpack(mask.slice(1)));
});

test("a fast single brush move leaves a continuous line and stays inside the rim", () => {
  const art = blank();
  stroke(art, [-40, 192.5], [430, 192.5], 1, true);
  assert.equal(count(art), 380);
  assert(art.slice(at(2, 192), at(382, 192)).every(Boolean));
  stroke(art, [192.5, 192.5], [192.5, 192.5], 1, false);
  assert.equal(count(art), 379);
  assert.equal(art[at(192, 192)], 0);
  assert.equal(offset(art, 4)[at(1, 192)], 0);
});

test("line adjustment adds the selected radius to both edges without mutating the input", () => {
  const art = blank();
  stroke(art, [150.5, 192.5], [234.5, 192.5], 1, true);
  const thick = offset(art, 2);
  assert.equal(count(art), 85);
  assert.equal(count(thick.filter((_, i) => i % N === 192)), 5);
  assert.equal(thick[at(148, 190)], 0);
  assert.equal(thick[at(148, 192)], 1);
  assert.deepEqual(offset(thick, -2), art);
});

test("Widen thickens only brushed lines and crossing back never doubles the adjustment", () => {
  const art = blank();
  for (const y of [180, 210]) stroke(art, [150.5, y+.5], [234.5, y+.5], 1, true);
  const guide = offset(art, 2);
  const from = [136, 180], to = [248, 180];
  stroke(art, from, to, 24, true, guide);
  const first = art.slice();
  stroke(art, to, from, 24, true, guide);
  assert.deepEqual(art, first);
  assert.equal(art[at(192, 182)], 1);
  assert.equal(art[at(192, 183)], 0);
  assert.equal(art[at(192, 210)], 1);
  assert.equal(art[at(192, 211)], 0);
  assert.equal(art[at(136, 180)], 0);
});

test("cleanup preserves connected diagonal strokes and fills only small enclosed voids", () => {
  const art = blank();
  for (let i = 0; i < 6; i++) art[at(90 + i, 90 + i)] = 1;
  art[at(105, 105)] = 1;
  const cleaned = clean(art, 5, true);
  assert.equal(count(cleaned), 6);
  assert.equal(count(art), 7);
  stroke(cleaned, [180, 192], [204, 192], 12, true);
  for (const x of [183, 190, 191, 192]) cleaned[at(x, 192)] = 0;
  const filled = clean(cleaned, 2, false);
  assert.equal(filled[at(183, 192)], 1);
  assert.equal(filled[at(191, 192)], 0);
  assert.equal(count(filled), count(cleaned) + 1);
});
