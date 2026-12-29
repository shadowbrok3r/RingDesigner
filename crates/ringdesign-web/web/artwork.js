// The file stays in this browser. The only image data an approved quote sends
// is a fixed 384², 1-bit engraving mask, read in row order by ringdesign-order.
const N = 384, HALF = N / 2, R = 190;
const MAX_SIDE = 1024;
const MAX_EDGES = 16384;
const fail = (message) => { throw new Error(message); };
const simplify = "Too much fine detail. Try a simpler outline or a higher contrast image.";
const blank = "No clear mark found. Adjust the ink threshold or try a dark mark on a light background.";

// Rebuild simple, static vector shapes in a detached document. Never mount the
// uploaded document or pass its markup to the server, even for a saved proof.
function vector(source) {
  const unsupported = "Use an SVG with outlined paths and solid colors, or export your design as a PNG.";
  if (source.length > 1000000 || /<!DOCTYPE|<!ENTITY/i.test(source)) fail(unsupported);
  const root = new DOMParser().parseFromString(source, "image/svg+xml").documentElement;
  const ns = "http://www.w3.org/2000/svg";
  if (root.localName !== "svg" || root.getElementsByTagName("*").length > 4000) fail(unsupported);
  const view = root.getAttribute("viewBox")?.trim().split(/[\s,]+/).map(Number) ??
    [0, 0, parseFloat(root.getAttribute("width")), parseFloat(root.getAttribute("height"))];
  if (view.length !== 4 || !view.every(Number.isFinite) || view[2] <= 0 || view[3] <= 0) fail(unsupported);
  const elements = new Set(["g","path","rect","circle","ellipse","line","polyline","polygon"]);
  const attributes = new Set(["d","x","y","width","height","rx","ry","cx","cy","r","x1","x2","y1","y2","points","transform",
    "fill","fill-rule","fill-opacity","opacity","stroke","stroke-opacity","stroke-width","stroke-linecap","stroke-linejoin","stroke-miterlimit"]);
  function copy(node, depth) {
    if (depth > 36 || (node !== root && !elements.has(node.localName))) fail(unsupported);
    const el = document.createElementNS(ns, node.localName);
    function apply(name, value) {
      if (!attributes.has(name) || /url|[\\@#{}<>]/i.test(value.replace(/^#[a-f\d]{3,8}$/i, ""))) fail(unsupported);
      el.setAttribute(name, value);
    }
    for (const { name, value } of node.attributes) {
      if (attributes.has(name)) apply(name, value.trim());
      else if (name === "style") {
        for (const rule of value.split(";").filter(s => s.trim())) {
          const [key, val] = rule.split(":");
          apply(key.trim(), (val || "").trim());
        }
      } else if (!/^(xmlns(:.*)?|viewBox|id|version|class|role|aria-.*|data-.*|xml:space)$/.test(name)) fail(unsupported);
    }
    for (const child of node.children) {
      if (!["title","desc","metadata"].includes(child.localName)) el.append(copy(child, depth + 1));
    }
    return el;
  }
  const svg = copy(root, 0);
  const scale = MAX_SIDE / Math.max(view[2], view[3]);
  svg.setAttribute("viewBox", view.join(" "));
  svg.setAttribute("width", Math.max(1, Math.round(view[2] * scale)));
  svg.setAttribute("height", Math.max(1, Math.round(view[3] * scale)));
  return new Blob([new XMLSerializer().serializeToString(svg)], { type: "image/svg+xml" });
}

// Reject oversized photos before decoding. Only the three raster formats
// below and reserialized vector shapes ever reach an image decoder.
function raster(bytes) {
  const d = new DataView(bytes);
  const tag = at => String.fromCharCode(...new Uint8Array(bytes, at, 4));
  const u24 = at => d.getUint16(at, true) + 65536 * d.getUint8(at + 2);
  let w, h, type;
  if (bytes.byteLength < 32) fail("The image file is incomplete.");
  if (d.getUint32(0) === 0x89504e47 && tag(12) === "IHDR") {
    type = "image/png";
    w = d.getUint32(16);
    h = d.getUint32(20);
  } else if (tag(0) === "RIFF" && tag(8) === "WEBP") {
    type = "image/webp";
    if (tag(12) === "VP8X") {
      if (d.getUint8(20) & 2) fail("Choose a still image for your engraving.");
      w = u24(24) + 1;
      h = u24(27) + 1;
    } else if (tag(12) === "VP8L") {
      w = (d.getUint32(21, true) & 16383) + 1;
      h = ((d.getUint32(21, true) >>> 14) & 16383) + 1;
    } else if (tag(12) === "VP8 ") {
      w = d.getUint16(26, true) & 16383;
      h = d.getUint16(28, true) & 16383;
    }
  } else if (d.getUint16(0) === 0xffd8) {
    type = "image/jpeg";
    let i = 2;
    while (i + 9 < bytes.byteLength && d.getUint8(i) === 0xff) {
      const marker = d.getUint8(i + 1);
      if (marker === 0xff) { i++; continue; }
      if ([0xc0,0xc1,0xc2].includes(marker)) {
        h = d.getUint16(i + 5);
        w = d.getUint16(i + 7);
        break;
      }
      const size = d.getUint16(i + 2);
      if (size < 2 || marker === 0xda) break;
      i += 2 + size;
    }
  }
  if (!w || !h) fail("Choose a valid PNG, JPEG, WebP or simple SVG.");
  if (w * h > 25000000 || Math.max(w, h) > 12000) fail("Resize this image to 25 megapixels or less, up to 12,000 px per side.");
  return new Blob([bytes], { type });
}

export async function readArtwork(file) {
  if (file.size > 8 * 1024 * 1024) fail("Choose an image under 8 MB.");
  const blob = file.type === "image/svg+xml" || /\.svg$/i.test(file.name || "")
    ? vector(await file.text()) : raster(await file.arrayBuffer());
  const image = new Image();
  const url = URL.createObjectURL(blob);
  const ctx = document.createElement("canvas").getContext("2d");
  try {
    image.src = url;
    await image.decode();
    const ratio = Math.min(1, MAX_SIDE / Math.max(image.naturalWidth, image.naturalHeight));
    ctx.canvas.width = Math.max(1, Math.round(image.naturalWidth * ratio));
    ctx.canvas.height = Math.max(1, Math.round(image.naturalHeight * ratio));
    ctx.drawImage(image, 0, 0, ctx.canvas.width, ctx.canvas.height);
  } catch {
    fail("This image could not be opened. Try exporting it as a PNG.");
  } finally {
    URL.revokeObjectURL(url);
  }
  const { width, height } = ctx.canvas;
  const rgba = ctx.getImageData(0, 0, width, height).data;
  const pixels = new Uint8Array(width * height), alpha = new Uint8Array(width * height);
  let border = 0, borderCount = 0, dark = 0, visible = 0;
  for (let i = 0; i < pixels.length; i++) {
    const j = i * 4;
    pixels[i] = Math.round(0.299 * rgba[j] + 0.587 * rgba[j + 1] + 0.114 * rgba[j + 2]);
    alpha[i] = rgba[j + 3];
    if (alpha[i] < 100) continue;
    visible++;
    dark += pixels[i] < 128;
    if (i < width || i >= pixels.length - width || i % width === 0 || i % width === width - 1) {
      border += pixels[i];
      borderCount++;
    }
  }
  if (!visible) fail(blank);
  // White on transparent and white painted onto dark paper need different tests.
  const invert = borderCount > (width + height) ? border / borderCount < 128 : dark < visible / 2;
  let minInk = 255, maxInk = 0;
  for (let i = 0; i < pixels.length; i++) {
    const density = alpha[i] * (invert ? pixels[i] : 255 - pixels[i]) / 255;
    minInk = Math.min(minInk, density);
    maxInk = Math.max(maxInk, density);
  }
  if (maxInk - minInk < 5) fail("This image has no visible contrast. Try a darker drawing or a lighter background.");
  const threshold = Math.round(256 - (minInk + maxInk) / 2);
  return { pixels, alpha, width, height, invert, threshold };
}

function check(bytes) {
  let edges = 0, ink = 0;
  const at = i => (bytes[i >> 3] >> (7 - i % 8)) & 1;
  for (let i = 0; i < N * N; i++) {
    if (!at(i)) continue;
    const dx = i % N + 0.5 - HALF, dy = Math.floor(i / N) + 0.5 - HALF;
    if (dx * dx + dy * dy > 190.75 ** 2) fail("Artwork extends beyond the engraving area.");
    ink++;
    edges += 4 - at(i - 1) - at(i + 1) - at(i - N) - at(i + N);
  }
  if (ink < 16) fail(blank);
  if (edges > MAX_EDGES) fail(simplify);
}

// Tight crop first, then scale uniformly to the furthest ink pixel. This keeps
// rectangular marks, rotated arms and round seals within the same safe circle.
export function makeMask({ pixels, alpha, width, height, threshold, invert }) {
  const ink = new Uint8Array(pixels.length);
  let l = width, t = height, r = -1, b = -1;
  for (let i = 0; i < ink.length; i++) {
    if (alpha[i] * (invert ? pixels[i] : 255 - pixels[i]) < (256 - threshold) * 255) continue;
    const x = i % width, y = Math.floor(i / width);
    l = Math.min(l, x); t = Math.min(t, y);
    r = Math.max(r, x); b = Math.max(b, y);
    ink[i] = 1;
  }
  if (r < l || b < t) fail(blank);
  if (r - l < 2 || b - t < 2) fail("The mark is too small. Choose a larger image.");
  const cx = (l + r + 1) / 2, cy = (t + b + 1) / 2;
  let extent = 0;
  for (let y = t; y <= b; y++) {
    for (let x = l; x <= r; x++) {
      if (ink[x + width * y]) extent = Math.max(extent, (Math.abs(x + 0.5 - cx) + 0.5) ** 2 + (Math.abs(y + 0.5 - cy) + 0.5) ** 2);
    }
  }
  const step = Math.sqrt(extent) / R;
  const bytes = new Uint8Array(N * N / 8);
  for (let y = 0; y < N; y++) {
    const sy = Math.floor(cy + (y + 0.5 - HALF) * step);
    if (sy < t || sy > b) continue;
    for (let x = 0; x < N; x++) {
      const sx = Math.floor(cx + (x + 0.5 - HALF) * step);
      if (sx < l || sx > r || !ink[sx + sy * width]) continue;
      const i = x + y * N;
      bytes[i >> 3] |= 128 >> (i % 8);
    }
  }
  check(bytes);
  return btoa(String.fromCharCode(...bytes));
}

export function validArtwork(a) {
  if (!a || a.mask?.length !== N * N / 6 || ![a.scale,a.x,a.y,a.rotation,a.depth].every(Number.isInteger) ||
    a.scale < 20 || a.scale > 100 || Math.hypot(a.x, a.y) + a.scale > 100 ||
    Math.abs(a.rotation) > 180 || a.depth < 150 || a.depth > 350 || a.depth % 10) return false;
  try {
    check(Uint8Array.from(atob(a.mask), c => c.charCodeAt(0)));
    return true;
  } catch { return false; }
}

export function drawMask(canvas, mask) {
  const binary = atob(mask), ctx = canvas.getContext("2d");
  canvas.width = canvas.height = N;
  const image = ctx.createImageData(N, N);
  for (let i = 0; i < N * N; i++) {
    const color = binary.charCodeAt(i >> 3) & (128 >> (i % 8)) ? 12 : 232;
    image.data.set([color, color + 3, color + 4, 255], i * 4);
  }
  ctx.putImageData(image, 0, 0);
}

export const initialPlacement = { x: 0, y: 0, scale: 80, rotation: 0, depth: 240 };

export function place(a, changes) {
  const next = { ...a, ...changes };
  const limit = 100 - next.scale, distance = Math.hypot(next.x, next.y);
  if (distance > limit) {
    next.x = Math.trunc(next.x * limit / distance);
    next.y = Math.trunc(next.y * limit / distance);
  }
  return next;
}
