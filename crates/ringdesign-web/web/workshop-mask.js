// A 384² signet mask. Drawing coordinates start at the top left, with
// pixel centres at (x + 0.5, y + 0.5). A value of 1 removes metal.
export const N = 384;
export const RADIUS = 190;
const size = N * N;
const inSeat = (x, y) => (x + 0.5 - N / 2) ** 2 + (y + 0.5 - N / 2) ** 2 <= RADIUS ** 2;

export function unpack(mask) {
  if (typeof mask !== "string" || mask.length !== size / 6) throw Error("Invalid artwork length.");
  const bytes = atob(mask);
  if (bytes.length !== size / 8) throw Error("Invalid artwork data.");
  const pixels = new Uint8Array(size);
  for (let i = 0; i < size; i++) pixels[i] = (bytes.charCodeAt(i >> 3) >> (7 - i % 8)) & 1;
  return pixels;
}

export function pack(pixels) {
  if (pixels.length !== size) throw Error("Invalid artwork size.");
  const bytes = new Uint8Array(size / 8);
  for (let i = 0; i < size; i++) if (pixels[i]) bytes[i >> 3] |= 128 >> (i % 8);
  return btoa(String.fromCharCode(...bytes));
}

// Cover the swept disc between samples, even when the stylus moves
// faster than the pointer event rate. The eraser can reach the last
// partially covered pixels of an imported mark.
// For local widening, limit new ink to the offset made at pointer-down.
// Passes over the same line during a single stroke never compound.
export function stroke(pixels, [x, y], [x1, y1], diameter, ink, limit = null) {
  const r = diameter / 2, dx = x1 - x, dy = y1 - y;
  const length2 = dx * dx + dy * dy;
  const left = Math.max(0, Math.floor(Math.min(x, x1) - r));
  const top = Math.max(0, Math.floor(Math.min(y, y1) - r));
  const right = Math.min(N, Math.ceil(Math.max(x, x1) + r));
  const bottom = Math.min(N, Math.ceil(Math.max(y, y1) + r));
  for (let j = top; j < bottom; j++) {
    for (let i = left; i < right; i++) {
      const u = i + 0.5 - x, v = j + 0.5 - y;
      const t = length2 ? Math.max(0, Math.min(1, (u * dx + v * dy) / length2)) : 0;
      if ((u - t * dx) ** 2 + (v - t * dy) ** 2 <= r * r && (!ink || inSeat(i, j))) {
        const index = j * N + i;
        if (!limit || limit[index]) pixels[index] = ink ? 1 : 0;
      }
    }
  }
}

// Expand or contract with a circular brush. Every decision reads the
// untouched input so rotating the mark does not favour one direction.
export function offset(pixels, radius) {
  const r = Math.abs(radius), target = radius > 0 ? 1 : 0;
  const result = pixels.slice();
  for (let y = 0; y < N; y++) {
    pixel: for (let x = 0; x < N; x++) {
      const i = y * N + x;
      if (pixels[i] === target || !inSeat(x, y) && target) continue;
      for (let dy = -r; dy <= r; dy++) {
        const row = y + dy, reach = Math.floor(Math.sqrt(r * r - dy * dy));
        if (row < 0 || row >= N || x < reach || x + reach >= N) {
          if (!target) {
            result[i] = 0;
            continue pixel;
          }
          if (row < 0 || row >= N) continue;
        }
        for (let col = Math.max(0, x - reach); col <= Math.min(N - 1, x + reach); col++) {
          if (pixels[row * N + col] === target) {
            result[i] = target;
            continue pixel;
          }
        }
      }
    }
  }
  return result;
}

// Clean only complete islands up to maxArea. Diagonal contact joins ink,
// but cannot leak the background through an otherwise closed outline.
export function clean(pixels, maxArea, ink) {
  const target = ink ? 1 : 0;
  const result = pixels.slice(), visited = new Uint8Array(size), queue = new Int32Array(size);
  for (let seed = 0; seed < size; seed++) {
    if (visited[seed] || pixels[seed] !== target) continue;
    let n = 1, outside = false;
    queue[0] = seed;
    visited[seed] = 1;
    for (let j = 0; j < n; j++) {
      const i = queue[j], x = i % N, y = Math.floor(i / N);
      if (!inSeat(x, y)) outside = true;
      for (let dy = -1; dy <= 1; dy++) {
        if (y + dy < 0 || y + dy >= N) continue;
        for (let dx = -1; dx <= 1; dx++) {
          if (x + dx < 0 || x + dx >= N || (!ink && dx && dy)) continue;
          const k = i + dx + dy * N;
          if (visited[k] || pixels[k] !== target) continue;
          visited[k] = 1;
          queue[n++] = k;
        }
      }
    }
    if (n <= maxArea && (ink || !outside)) {
      for (let j = 0; j < n; j++) result[queue[j]] = 1 - target;
    }
  }
  return result;
}
