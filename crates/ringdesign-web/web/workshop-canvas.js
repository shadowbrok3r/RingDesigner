import { N, RADIUS, unpack, pack, stroke, offset, clean } from "./workshop-mask.js";

const $ = (id) => document.getElementById(id);
const clamp = (n, limit) => Math.max(-limit, Math.min(limit, n));
const choose = (attr, key) => document.querySelectorAll("[" + attr + "]").forEach(
  (b) => b.setAttribute("aria-pressed", b.getAttribute(attr) === key));

// Keep camera changes separate from the mark. All history steps store just
// the packed binary mask in the original customer frame.
export class Editor {
  constructor(original, mask, changed) {
    this.original = original;
    this.source = unpack(original);
    this.pixels = unpack(mask);
    this.mask = mask;
    this.changed = changed;
    this.mode = "edit";
    this.tool = "pen";
    this.widenSize = 32;
    this.undo = [];
    this.redo = [];
    this.zoom = 1;
    this.x = this.y = 0;
    this.canvas = $("mask");
    this.ctx = this.canvas.getContext("2d");
    this.plate = document.createElement("canvas");
    this.plate.width = this.plate.height = N;
    this.image = this.plate.getContext("2d").createImageData(N, N);
    this.accent = getComputedStyle(document.documentElement).getPropertyValue("--accent");
    this.watch();
    this.units(null);
    this.update();
  }

  units(diameter) {
    this.pitch = diameter / (2 * RADIUS);
    const measure = (n) => n + " px" + (this.pitch ? " · " + (n * this.pitch).toFixed(3) + " mm" : "");
    const options = (id, values, label) => {
      const value = $(id).value;
      $(id).replaceChildren(...values.map(n => new Option(label(n), n)));
      if (value) $(id).value = value;
    };
    options("step", [1, 2, 3, 4, 6, 8], measure);
    $("step").onchange = () => {
      $("widen-hint").textContent = "Brush over fine lines to add " + measure(+$("step").value) +
        " per edge. Adjust Stroke edge below to change the amount.";
    };
    $("step").onchange();
    options("area", [16, 36, 64, 100, 192, 384], n => n + " px²" +
      (this.pitch ? " · " + (n * this.pitch ** 2).toFixed(3) + " mm²" : ""));
    $("brush").oninput = () => {
      $("brush-size").value = this.pitch ? (this.pitch * +$("brush").value).toFixed(2) + " mm" : $("brush").value + " px";
      $("brush").setAttribute("aria-valuetext", measure(+$("brush").value));
      this.draw();
    };
    $("brush").oninput();
    $("scale-note").textContent = diameter ? "Ø " + diameter.toFixed(2) + " mm" : "384 × 384";
  }

  get originalView() { return this.mode === "original"; }
  get visible() { return this.originalView ? this.original : this.mask; }

  compare(mode) {
    if (this.drag) return;
    this.mode = mode;
    choose("data-mode", mode);
    $("legend").innerHTML = mode === "diff" ? '<span class="add">Added ink</span><span class="remove">Removed ink</span>'
      : this.originalView ? "Original upload · view only" : "Dark ink cuts into the metal.";
    this.update();
    this.changed();
  }

  commit(mask, history = true) {
    if (mask === this.mask) {
      $("edit-result").textContent = "No change";
      return;
    }
    if (history) {
      this.undo.push(this.mask);
      if (this.undo.length > 64) this.undo.shift();
      this.redo.length = 0;
    }
    this.mask = mask;
    this.pixels = unpack(mask);
    $("edit-result").textContent = "";
    this.update();
    this.changed();
  }

  update() {
    this.raster();
    $("undo").disabled = this.originalView || !this.undo.length;
    $("redo").disabled = this.originalView || !this.redo.length;
    $("retouch").disabled = this.originalView;
    $("restore").disabled = this.mask === this.original;
    $("brush").disabled = this.originalView || this.tool === "pan";
    $("widen-hint").hidden = this.originalView || this.tool !== "widen";
    this.canvas.toggleAttribute("data-pan", this.originalView || this.tool === "pan");
  }

  raster() {
    const image = this.image.data;
    const ink = [15, 22, 26], paper = [231, 234, 233], added = [12, 151, 139], gone = [224, 122, 76];
    for (let i = 0; i < this.source.length; i++) {
      const current = this.originalView ? this.source[i] : this.pixels[i];
      const diff = this.mode === "diff" && current !== this.source[i];
      const color = diff ? current ? added : gone : current ? ink : paper;
      image[i * 4] = color[0];
      image[i * 4 + 1] = color[1];
      image[i * 4 + 2] = color[2];
      image[i * 4 + 3] = 255;
    }
    this.plate.getContext("2d").putImageData(this.image, 0, 0);
    this.draw();
  }

  draw() {
    if (this.request) return;
    this.request = requestAnimationFrame(() => {
      this.request = null;
      const c = this.ctx, { w, h, cx, cy, scale } = this.frame();
      const ratio = Math.min(2, devicePixelRatio || 1);
      if (this.canvas.width !== Math.round(w * ratio) || this.canvas.height !== Math.round(h * ratio)) {
        this.canvas.width = Math.round(w * ratio);
        this.canvas.height = Math.round(h * ratio);
      }
      c.setTransform(ratio, 0, 0, ratio, 0, 0);
      c.clearRect(0, 0, w, h);
      const circle = (x, y, r) => { c.beginPath(); c.arc(x, y, r, 0, 2 * Math.PI); };
      const r = RADIUS * scale;
      c.save();
      circle(cx, cy, (RADIUS + 0.75) * scale);
      c.clip();
      c.imageSmoothingEnabled = scale * ratio < 1.6;
      c.drawImage(this.plate, cx - scale * N / 2, cy - scale * N / 2, scale * N, scale * N);
      c.restore();
      c.strokeStyle = this.accent;
      c.lineWidth = 1;
      circle(cx, cy, r + 4);
      c.stroke();
      c.beginPath();
      for (let i = 0; i < 120; i++) {
        const cos = Math.cos(i * Math.PI / 60), sin = Math.sin(i * Math.PI / 60);
        const len = i % 10 === 0 ? 13 : i % 5 === 0 ? 9 : 5;
        c.moveTo(cx + (r + 7) * cos, cy + (r + 7) * sin);
        c.lineTo(cx + (r + 7 + len) * cos, cy + (r + 7 + len) * sin);
      }
      c.strokeStyle = "#adbdc677";
      c.stroke();
      if (this.pointer && !this.originalView && this.tool !== "pan" && !this.drag?.pan) {
        const [u, v] = this.pointer;
        circle(cx + (u - N / 2) * scale, cy + (v - N / 2) * scale, Math.max(2, +$("brush").value * scale / 2));
        c.strokeStyle = "#101619";
        c.lineWidth = 3;
        c.stroke();
        c.strokeStyle = this.tool === "erase" ? "#ffae84" : "#73eee1";
        c.lineWidth = 1.5;
        c.stroke();
      }
    });
  }

  frame() {
    const w = this.canvas.clientWidth, h = this.canvas.clientHeight;
    const scale = Math.max(1, Math.min(w - 52, h - 82)) * this.zoom / N;
    return { w, h, scale, cx: w / 2 + this.x, cy: h / 2 - 13 + this.y };
  }

  point(e) {
    const { left, top } = this.canvas.getBoundingClientRect();
    const { cx, cy, scale } = this.frame();
    return [(e.clientX - left - cx) / scale + N / 2, (e.clientY - top - cy) / scale + N / 2];
  }

  move(x, y) {
    const { scale } = this.frame();
    this.x = clamp(x, scale * RADIUS);
    this.y = clamp(y, scale * RADIUS);
    this.draw();
  }

  magnify(factor, point = [N / 2, N / 2]) {
    if (this.drag) return;
    const old = this.frame().scale;
    this.zoom = Math.max(1, Math.min(12, this.zoom * factor));
    const diff = old - this.frame().scale;
    if (this.zoom === 1) this.move(0, 0);
    else this.move(this.x + (point[0] - N / 2) * diff, this.y + (point[1] - N / 2) * diff);
    $("fit").textContent = Math.round(this.zoom * 100) + "%";
    $("larger").disabled = this.zoom === 12;
    $("smaller").disabled = this.zoom === 1;
  }

  watch() {
    const c = this.canvas;
    new ResizeObserver(() => this.draw()).observe(c);
    document.querySelectorAll("[data-tool]").forEach(b => b.onclick = () => {
      if (this.drag) return;
      if ((this.tool === "widen") !== (b.dataset.tool === "widen")) {
        const size = $("brush").value;
        $("brush").value = this.widenSize;
        this.widenSize = size;
        $("brush").oninput();
      }
      this.tool = b.dataset.tool;
      if (this.originalView && this.tool !== "pan") this.compare("edit");
      choose("data-tool", this.tool);
      this.update();
    });
    document.querySelectorAll("[data-mode]").forEach(b => b.onclick = () => this.compare(b.dataset.mode));
    $("larger").onclick = () => this.magnify(1.5);
    $("smaller").onclick = () => this.magnify(1 / 1.5);
    $("fit").onclick = () => this.magnify(0);
    this.magnify(0);
    c.addEventListener("wheel", e => {
      if (e.ctrlKey || e.metaKey) return;
      e.preventDefault();
      this.magnify(e.deltaY < 0 ? 1.2 : 1 / 1.2, this.point(e));
    }, { passive: false });
    const limit = () => this.tool === "widen" ? offset(this.pixels, +$("step").value) : null;
    const paint = (p, q, guide) => {
      const size = +$("brush").value;
      const align = ([x, y]) => size === 1 ? [Math.floor(x) + .5, Math.floor(y) + .5] : [x, y];
      stroke(this.pixels, align(p), align(q), size, this.tool !== "erase", guide);
    };
    c.onpointerdown = e => {
      if (this.drag || (e.button !== 0 && e.button !== 1)) return;
      c.setPointerCapture(e.pointerId);
      const pan = this.originalView || this.tool === "pan" || e.button === 1 || e.shiftKey;
      this.pointer = this.point(e);
      this.drag = { id: e.pointerId, pan, x: e.clientX - this.x, y: e.clientY - this.y };
      if (!pan) {
        this.drag.guide = limit();
        paint(this.pointer, this.pointer, this.drag.guide);
        this.raster();
      }
    };
    c.onpointermove = e => {
      if (this.drag && e.pointerId !== this.drag.id) return;
      if (this.drag?.pan) return this.move(e.clientX - this.drag.x, e.clientY - this.drag.y);
      const p = this.point(e);
      if (this.drag) {
        paint(this.pointer, p, this.drag.guide);
        this.raster();
      }
      this.pointer = p;
      this.draw();
    };
    c.onpointerleave = () => { if (!this.drag) this.pointer = null; this.draw(); };
    c.onlostpointercapture = c.onpointercancel = c.onpointerup = e => {
      if (this.drag?.id !== e.pointerId) return;
      const { pan, guide } = this.drag;
      this.drag = null;
      if (pan) return;
      if (e.type !== "pointerup") {
        this.pixels = unpack(this.mask);
        return this.raster();
      }
      paint(this.pointer, this.point(e), guide);
      this.commit(pack(this.pixels));
    };
    c.onkeydown = e => {
      if (e.ctrlKey || e.metaKey || this.drag) return;
      const dir = { ArrowUp: [0,-1], ArrowDown: [0,1], ArrowLeft: [-1,0], ArrowRight: [1,0] }[e.key];
      if (dir) {
        e.preventDefault();
        const step = e.shiftKey ? 8 : 1;
        if (this.originalView || this.tool === "pan") this.move(this.x + dir[0]*12, this.y + dir[1]*12);
        else this.pointer = (this.pointer || [N / 2, N / 2]).map((v, i) => Math.max(0, Math.min(N - 1, v + step * dir[i])));
        this.draw();
      } else if (e.key === "Enter" && !this.originalView && this.tool !== "pan") {
        e.preventDefault();
        this.pointer ||= [N / 2, N / 2];
        paint(this.pointer, this.pointer, limit());
        this.commit(pack(this.pixels));
      }
    };
    $("undo").onclick = () => { this.redo.push(this.mask); this.commit(this.undo.pop(), false); };
    $("redo").onclick = () => { this.undo.push(this.mask); this.commit(this.redo.pop(), false); };
    $("restore").onclick = () => { this.compare("edit"); this.commit(this.original); };
    $("thicker").onclick = () => this.commit(pack(offset(this.pixels, +$("step").value)));
    $("thinner").onclick = () => this.commit(pack(offset(this.pixels, -$("step").value)));
    $("despeckle").onclick = () => this.commit(pack(clean(this.pixels, +$("area").value, true)));
    $("fill").onclick = () => this.commit(pack(clean(this.pixels, +$("area").value, false)));
    window.addEventListener("keydown", e => {
      if (this.drag || $("work").inert || e.target.matches("input,textarea,select,[contenteditable]")) return;
      const key = e.key.toLowerCase();
      if ((e.ctrlKey || e.metaKey) && ["z","y"].includes(key)) {
        e.preventDefault();
        $(key === "y" || e.shiftKey ? "redo" : "undo").click();
      } else if (!e.ctrlKey && !e.metaKey && !e.altKey) {
        const tool = { b:"pen", e:"erase", w:"widen", h:"pan" }[key];
        if (tool) document.querySelector('[data-tool="' + tool + '"]').click();
      }
    });
  }
}
