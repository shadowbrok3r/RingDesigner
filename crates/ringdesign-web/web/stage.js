// The ring's stage: WebGL2, no library.

const STUDIO = `
vec3 card(vec3 ray, vec3 centre, vec2 extent, float blur, vec3 light) {
  vec3 axis = normalize(centre);
  vec3 right = normalize(cross(vec3(0.0, 1.0, 0.0), axis));
  vec3 up = cross(axis, right);
  float facing = dot(ray, axis);
  vec2 uv = vec2(dot(ray, right), dot(ray, up)) / max(facing, 0.001);
  vec2 edge = abs(uv) - extent;
  float d = length(max(edge, vec2(0.0))) + min(max(edge.x, edge.y), 0.0);
  float glow = exp(-0.5 * dot(uv / extent, uv / extent));
  return light * (1.0 - smoothstep(-blur, blur, d)) * glow * smoothstep(0.0, 0.15, facing);
}
vec3 studio(vec3 ray, float blur) {
  vec3 room = mix(vec3(0.012, 0.013, 0.016), vec3(0.20, 0.21, 0.23), smoothstep(-0.5, 1.0, ray.y));
  room += vec3(0.10, 0.095, 0.085) * pow(max(ray.z, 0.0), 3.0);
  room += card(ray, vec3(-0.35, 0.95, 0.55), vec2(0.62, 0.70), blur, vec3(4.3, 4.15, 3.85));
  room += card(ray, vec3(1.0, 0.18, 0.35), vec2(0.13, 1.5), blur, vec3(3.0, 3.15, 3.4));
  room += card(ray, vec3(-1.0, 0.05, 0.25), vec2(0.20, 1.1), blur, vec3(1.5, 1.45, 1.35));
  room += card(ray, vec3(-0.2, 0.55, -0.9), vec2(1.1, 0.22), blur, vec3(2.0, 2.1, 2.3));
  room += card(ray, vec3(0.15, -0.85, 0.5), vec2(1.2, 0.16), blur, vec3(0.75, 0.66, 0.52));
  room += vec3(1.25, 1.22, 1.15) * smoothstep(0.35, 1.0, dot(ray, vec3(-0.196, 0.784, -0.588)));
  // Broad reflected softbox on the underside, with the edges left dark
  // so a low dome still reads differently from a flat band.
  room += card(ray, vec3(0.77, -0.62, -0.3), vec2(0.38, 0.64), blur + 0.2, vec3(1.7, 1.55, 1.4));
  room += vec3(0.14, 0.16, 0.16) * pow(max(-ray.z, 0.0), 2.0);
  room += card(ray, vec3(-0.86, 0.36, -0.7), vec2(0.13, 1.05), blur + 0.08, vec3(0.46, 1.12, 1.25));
  return room;
}
vec3 display(vec3 c) {
  c = max(c, 0.0);
  c = c * (1.0 + c / 9.0) / (1.0 + c);
  return mix(12.92 * c, 1.055 * pow(c, vec3(1.0 / 2.4)) - 0.055, step(vec3(0.0031308), c));
}
`;

const VERTEX = `#version 300 es
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_nrm;
layout(location = 2) in float a_extra;
uniform mat4 u_proj;
uniform mat3 u_rot;
uniform vec3 u_mid;
uniform float u_back;
centroid out vec3 v_pos;
centroid out vec3 v_nrm;
centroid out float v_extra;
flat out int v_stone;
void main() {
  vec3 seen = u_rot * (a_pos - u_mid);
  v_pos = a_pos;
  v_nrm = a_nrm;
  v_extra = a_extra;
  v_stone = int(a_extra + 0.5);
  gl_Position = u_proj * vec4(seen - vec3(0.0, 0.0, u_back), 1.0);
}`;

const METAL = `#version 300 es
precision highp float;
precision highp int;
centroid in vec3 v_pos;
centroid in vec3 v_nrm;
centroid in float v_extra;
out vec4 o_color;
uniform mat3 u_rot;
uniform vec3 u_eye;
uniform vec3 u_tint;
uniform vec2 u_bore;
uniform float u_roughness;
${STUDIO}
void main() {
  vec3 f0 = u_tint;
  vec3 n = normalize(v_nrm);
  vec3 look = normalize(v_pos - u_eye);
  float soft = 0.09 + u_roughness * u_roughness * 1.8 + min(length(fwidth(n)) * 0.55, 0.45);
  float away = dot(n, look);
  if (away > -0.04) n = normalize(n - (away + 0.04) * look);
  float nv = clamp(-dot(n, look), 0.0, 1.0);
  vec3 mirror = f0 + (1.0 - f0) * pow(1.0 - nv, 5.0);
  vec3 ray = reflect(look, n);
  vec3 at = v_pos;
  vec3 light = vec3(0.0);
  // Light that crosses the bore and meets metal again.
  for (int i = 0; i < 3; i++) {
    float out_r = length(at.xy);
    float open = 1.0;
    vec3 hit = at;
    if (out_r < u_bore.x + 0.3 && dot(ray.xy, at.xy) < 0.0) {
      float a = dot(ray.xy, ray.xy);
      float t = -2.0 * dot(at.xy, ray.xy) / max(a, 1e-5);
      hit = at + ray * t;
      open = smoothstep(u_bore.y * 0.82, u_bore.y * 1.04, abs(hit.z));
    }
    light += mirror * open * studio(u_rot * ray, soft + 0.05 * float(i));
    mirror *= (1.0 - open) * f0;
    if (max(mirror.r, mirror.g) < 0.02) break;
    ray = reflect(ray, vec3(-normalize(hit.xy), 0.0));
    at = hit;
  }
  // A broader lobe lets more of the surrounding studio contribute.
  float sky = 0.26 + 0.33 * max(0.0, dot(u_rot * n, normalize(vec3(-0.4, 0.85, 0.65))));
  light = mix(light, sky * f0, smoothstep(0.12, 0.85, u_roughness) * 0.84);
  light *= mix(1.0, 0.055, smoothstep(0.04, 0.56, v_extra));
  o_color = vec4(display(light), 1.0);
}`;

const GEM = `#version 300 es
precision highp float;
precision highp int;
centroid in vec3 v_pos;
centroid in vec3 v_nrm;
flat in int v_stone;
out vec4 o_color;
uniform mat3 u_rot;
uniform vec3 u_eye;
uniform vec3 u_tint;
uniform vec3 u_metal;
uniform float u_ior;
uniform float u_depth;
uniform int u_planes;
uniform highp sampler2D u_facets;
uniform highp sampler2D u_middles;
${STUDIO}
float fresnel(float c, float eta) {
  float g = eta * eta - 1.0 + c * c;
  if (g <= 0.0) return 1.0;
  g = sqrt(g);
  float a = (g - c) / (g + c);
  float b = (c * (g + c) - 1.0) / (c * (g - c) + 1.0);
  return 0.5 * a * a * (1.0 + b * b);
}
void main() {
  vec3 n = normalize(v_nrm);
  vec3 look = normalize(v_pos - u_eye);
  float c = clamp(-dot(n, look), 0.0, 1.0);
  float f = fresnel(c, u_ior);
  vec3 middle = texelFetch(u_middles, ivec2(v_stone, 0), 0).xyz;
  vec3 up = normalize(vec3(middle.xy, 0.0));
  vec3 light = 0.55 * f * studio(u_rot * reflect(look, n), 0.06);
  vec3 ray = refract(look, n, 1.0 / u_ior);
  vec3 at = v_pos;
  float left = 1.0 - f;
  float gone = 0.0;
  vec3 soak = -log(clamp(u_tint, 0.004, 0.995)) / u_depth;
  for (int i = 0; i < 7; i++) {
    float best = 1e6;
    vec3 wall = -ray;
    for (int k = 0; k < u_planes; k++) {
      vec4 p = texelFetch(u_facets, ivec2(k, v_stone), 0);
      float s = dot(p.xyz, ray);
      if (s > 1e-4) {
        float t = (p.w - dot(p.xyz, at)) / s;
        if (t < best) { best = t; wall = p.xyz; }
      }
    }
    best = max(best, 0.0);
    at += ray * best;
    gone += best;
    float cw = clamp(dot(wall, ray), 0.0, 1.0);
    float back = fresnel(cw, 1.0 / u_ior);
    if (back < 0.999) {
      vec3 seen;
      for (int ch = 0; ch < 3; ch++) {
        vec3 leave = refract(ray, -wall, u_ior * (1.0 + 0.012 * float(ch - 1)));
        if (dot(leave, leave) < 0.5) leave = reflect(ray, -wall);
        vec3 sky = studio(u_rot * leave, 0.08);
        float seat = 1.0 - smoothstep(-0.45, 0.15, dot(leave, up));
        seen[ch] = mix(sky[ch], u_metal[ch] * 0.10 + 0.25 * sky[ch], seat);
      }
      light += 1.35 * left * (1.0 - back) * exp(-soak * gone) * seen;
    }
    left *= back;
    if (left < 0.015) break;
    ray = reflect(ray, wall);
  }
  // Diffuse return from the seat tints facets that remain internally
  // reflected after the ray budget. Keep the white specular highlights.
  light += left * exp(-soak * gone) * 0.22;
  light += u_tint * (0.14 + 0.24 * f) * (1.0 - max(u_tint.b, u_tint.r) * 0.65);
  o_color = vec4(display(light), 1.0);
}`;

function program(gl, vertex, fragment) {
  const p = gl.createProgram();
  for (const [type, text] of [[gl.VERTEX_SHADER, vertex], [gl.FRAGMENT_SHADER, fragment]]) {
    const s = gl.createShader(type);
    gl.shaderSource(s, text);
    gl.compileShader(s);
    gl.attachShader(p, s);
  }
  gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS) && !gl.isContextLost()) {
    const logs = gl.getAttachedShaders(p).map((s) => gl.getShaderInfoLog(s)).join("\n");
    throw new Error(`shader: ${gl.getProgramInfoLog(p)} ${logs}`);
  }
  const at = {};
  for (let i = 0; i < gl.getProgramParameter(p, gl.ACTIVE_UNIFORMS); i++) {
    const { name } = gl.getActiveUniform(p, i);
    at[name] = gl.getUniformLocation(p, name);
  }
  return { p, at };
}

export const METALS = {
  silver: [0.94, 0.95, 0.96],
  bronze: [0.80, 0.46, 0.25],
  gold: [1.0, 0.74, 0.30],
};

/** One WebGL canvas that can hold and draw rings. */
export class Painter {
  constructor(canvas) {
    this.canvas = canvas;
    const gl = canvas.getContext("webgl2", { antialias: true, alpha: true, powerPreference: "high-performance" });
    if (!gl) throw new Error("no WebGL2");
    this.gl = gl;
    this.setup();
  }

  setup() {
    const { gl } = this;
    this.metal = program(gl, VERTEX, METAL);
    this.gem = program(gl, VERTEX, GEM);
    gl.enable(gl.DEPTH_TEST);
    gl.clearColor(0, 0, 0, 0);
  }

  /** Copies a built ring onto the card. */
  load(m) {
    const { gl } = this;
    const ring = { info: m.info, count: m.faces.length, gems: m.stones.length / 7, planes: m.planesPerStone };
    const mesh = (data, index) => {
      const vao = gl.createVertexArray();
      gl.bindVertexArray(vao);
      const buffers = [gl.createBuffer()];
      gl.bindBuffer(gl.ARRAY_BUFFER, buffers[0]);
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
      [[0, 3, 0], [1, 3, 12], [2, 1, 24]].forEach(([i, size, offset]) => {
        gl.enableVertexAttribArray(i);
        gl.vertexAttribPointer(i, size, gl.FLOAT, false, 28, offset);
      });
      if (index) {
        buffers.push(gl.createBuffer());
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, buffers[1]);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, index, gl.STATIC_DRAW);
      }
      gl.bindVertexArray(null);
      return { vao, buffers };
    };
    const table = (data, width, height) => {
      const t = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, t);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, width, height, 0, gl.RGBA, gl.FLOAT, data);
      for (const k of [gl.TEXTURE_MIN_FILTER, gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D, k, gl.NEAREST);
      return t;
    };
    ring.metal = mesh(m.metal, m.faces);
    if (ring.gems && ring.planes) {
      const count = m.centres.length / 3;
      const middles = new Float32Array(count * 4);
      for (let i = 0; i < count; i++) middles.set(m.centres.subarray(i * 3, i * 3 + 3), i * 4);
      ring.stone = mesh(m.stones);
      ring.facets = table(m.planes, ring.planes, count);
      ring.middles = table(middles, count, 1);
      let deep = 0;
      for (let i = 0; i < m.stones.length; i += 7) {
        const s = m.stones[i + 6] * 3;
        deep = Math.max(deep, Math.hypot(m.stones[i] - m.centres[s], m.stones[i + 1] - m.centres[s + 1], m.stones[i + 2] - m.centres[s + 2]));
      }
      ring.depth = deep * 1.7;
    }
    return ring;
  }

  drop(ring) {
    const { gl } = this;
    for (const m of [ring?.metal, ring?.stone]) {
      if (!m) continue;
      m.buffers.forEach((b) => gl.deleteBuffer(b));
      gl.deleteVertexArray(m.vao);
    }
    for (const t of [ring?.facets, ring?.middles]) if (t) gl.deleteTexture(t);
  }

  draw(ring, { yaw, pitch, tint, stone, clear, mid, radius, zoom = 1, shift = [0, 0], ortho = 0 }) {
    const { gl, canvas } = this;
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    if (!ring) return;
    const aspect = canvas.width / canvas.height;
    const lens = Math.tan(0.19);
    const back = (radius * 1.08) / Math.sin(0.19) / Math.min(1, aspect) / zoom;
    const [cy, sy, cp, sp] = [Math.cos(yaw), Math.sin(yaw), Math.cos(pitch), Math.sin(pitch)];
    // Column-major: turn about the upright axis, then tip towards the eye.
    const rot = [cy, sp * sy, -cp * sy, 0, cp, sp, sy, -sp * cy, cp * cy];
    const near = Math.max(back - radius * 2, 0.5);
    const far = back + radius * 2;
    // In the dimension drawing, ortho is the half-height in millimeters.
    const proj = ortho ? [
      1 / (ortho * aspect), 0, 0, 0, 0, 1 / ortho, 0, 0,
      0, 0, -1 / (2 * radius), 0, 0, 0, -back / (2 * radius), 1,
    ] : [
      1 / (lens * aspect), 0, 0, 0, 0, 1 / lens, 0, 0,
      -shift[0], -shift[1], (near + far) / (near - far), -1, 0, 0, (2 * near * far) / (near - far), 0,
    ];
    const eye = [mid[0] + rot[2] * back, mid[1] + rot[5] * back, mid[2] + rot[8] * back];
    const common = ({ p, at }) => {
      gl.useProgram(p);
      gl.uniformMatrix4fv(at.u_proj, false, proj);
      gl.uniformMatrix3fv(at.u_rot, false, rot);
      gl.uniform3fv(at.u_mid, mid);
      gl.uniform1f(at.u_back, back);
      gl.uniform3fv(at.u_eye, eye);
    };
    common(this.metal);
    gl.uniform1f(this.metal.at.u_roughness, { Polished: 0.14, Satin: 0.38, Matte: 0.66 }[ring.info.config.finish] ?? 0.14);
    gl.uniform3fv(this.metal.at.u_tint, tint);
    gl.uniform2f(this.metal.at.u_bore, ring.info.bore_mm, ring.info.half_width_mm);
    gl.bindVertexArray(ring.metal.vao);
    gl.drawElements(gl.TRIANGLES, ring.count, gl.UNSIGNED_INT, 0);
    if (ring.stone) {
      const { at } = this.gem;
      common(this.gem);
      gl.uniform3fv(at.u_tint, stone);
      gl.uniform3fv(at.u_metal, tint);
      gl.uniform1f(at.u_ior, clear ? 2.2 : 1.77);
      gl.uniform1f(at.u_depth, ring.depth);
      gl.uniform1i(at.u_planes, ring.planes);
      gl.uniform1i(at.u_facets, 0);
      gl.uniform1i(at.u_middles, 1);
      gl.activeTexture(gl.TEXTURE1);
      gl.bindTexture(gl.TEXTURE_2D, ring.middles);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, ring.facets);
      gl.bindVertexArray(ring.stone.vao);
      gl.drawArrays(gl.TRIANGLES, 0, ring.gems);
    }
    gl.bindVertexArray(null);
  }
}

const ease = (t) => 1 - Math.pow(1 - t, 3);
const still = matchMedia("(prefers-reduced-motion: reduce)");

export const ANGLE = [-0.61, 0.83];

/** The big interactive ring. */
export class Stage {
  constructor(canvas) {
    this.canvas = canvas;
    this.painter = new Painter(canvas);
    [this.yaw, this.pitch] = ANGLE;
    this.zoom = 1;
    this.spin = [0, 0];
    this.view = null;
    this.metalName = "silver";
    this.stone = [0.9, 0.94, 0.98];
    this.clear = true;
    this.asked = false;
    this.watch();
  }

  watch() {
    const { canvas } = this;
    new ResizeObserver(() => this.fit()).observe(canvas);
    canvas.addEventListener("webglcontextlost", (e) => e.preventDefault());
    canvas.addEventListener("webglcontextrestored", () => {
      this.painter.setup();
      this.ring = null;
      this.onrestore?.();
    });
    let last = null, drag = null;
    canvas.addEventListener("pointerdown", (e) => {
      if (this.placing && this.ring?.info.config.artwork) {
        if (drag || e.button !== 0) return;
        const { artwork_diameter_mm: diameter, config: { artwork } } = this.ring.info;
        drag = { id: e.pointerId, x: e.clientX, y: e.clientY, artwork,
          units: 400 * this.artOrtho() / (canvas.clientHeight * diameter) };
        canvas.setPointerCapture(e.pointerId);
        return;
      }
      last = [e.clientX, e.clientY, e.timeStamp];
      this.spin = [0, 0];
      this.glide = null;
      canvas.setPointerCapture(e.pointerId);
    });
    canvas.addEventListener("pointermove", (e) => {
      if (drag && drag.id === e.pointerId) {
        if (this.placing) this.onplace({
          x: drag.artwork.x + Math.round((e.clientX - drag.x) * drag.units),
          y: drag.artwork.y + Math.round((e.clientY - drag.y) * drag.units),
        });
        return;
      }
      if (!last || !canvas.hasPointerCapture(e.pointerId)) return;
      const dt = Math.max(e.timeStamp - last[2], 1);
      const turn = [(e.clientX - last[0]) * 0.0085, (e.clientY - last[1]) * 0.0085];
      last = [e.clientX, e.clientY, e.timeStamp];
      this.turn(...turn);
      this.spin = [turn[0] / dt, turn[1] / dt];
    });
    const drop = (e) => {
      if (drag && drag.id === e.pointerId) {
        drag = null;
        this.onplace(null);
      }
      if (last && e.timeStamp - last[2] > 80) this.spin = [0, 0];
      last = null;
      if (still.matches) this.spin = [0, 0];
      this.ask();
    };
    canvas.addEventListener("pointerup", drop);
    canvas.addEventListener("pointercancel", drop);
    canvas.addEventListener("lostpointercapture", e => { if (drag) drop(e); });
    canvas.addEventListener("keydown", (e) => {
      if (e.ctrlKey || e.metaKey) return;
      if (["+", "=", "-"].includes(e.key)) {
        e.preventDefault();
        this.magnify(e.key === "-" ? -1 : 1);
        return;
      }
      const step = { ArrowLeft: [-0.14, 0], ArrowRight: [0.14, 0], ArrowUp: [0, -0.12], ArrowDown: [0, 0.12] }[e.key];
      if (!step) return;
      e.preventDefault();
      if (this.placing && this.ring?.info.config.artwork) {
        this.onplace({ dx: Math.sign(step[0]), dy: Math.sign(step[1]) });
        this.onplace(null);
        return;
      }
      this.glide = null;
      this.turn(...step);
    });
  }

  // Use a true top projection while moving a mark, so a screen displacement
  // maps directly to millimeters on the table, independent of perspective.
  artOrtho() {
    return this.ring.info.face_span_mm * 0.61 * Math.max(1, this.canvas.height / this.canvas.width) / this.zoom;
  }

  magnify(steps) {
    this.zoom = steps ? Math.max(0.65, Math.min(2.25, this.zoom * 1.22 ** steps)) : 1;
    this.onzoom?.(this.zoom);
    this.ask();
  }

  turn(dx, dy) {
    this.onturn?.();
    this.yaw += dx;
    this.pitch = Math.min(Math.PI / 2, Math.max(-Math.PI / 2, this.pitch + dy));
    this.ask();
  }

  /** Turns to a named view. */
  face(yaw, pitch) {
    this.spin = [0, 0];
    const round = Math.round((this.yaw - yaw) / (2 * Math.PI)) * 2 * Math.PI;
    this.glide = { from: [this.yaw, this.pitch], to: [yaw + round, pitch], start: null, ms: still.matches ? 1 : 520 };
    this.ask();
  }

  show(model) {
    const first = !this.ring;
    const old = this.ring;
    this.ring = this.painter.load(model);
    this.painter.drop(old);
    const [x, y, z, r] = model.info.ball;
    this.aim = { mid: [x, y, z], radius: r };
    if (first) {
      this.view = { mid: [...this.aim.mid], radius: r };
    }
    this.ask();
  }

  setMetal(name) {
    if (name === this.metalName) return;
    this.metalName = name;
    this.ask();
  }

  setStone(tint, clear) {
    this.stone = tint;
    this.clear = clear;
    this.ask();
  }

  fit() {
    const ratio = Math.min(devicePixelRatio || 1, 2);
    const box = this.canvas.getBoundingClientRect();
    const [w, h] = [Math.max(1, Math.round(box.width * ratio)), Math.max(1, Math.round(box.height * ratio))];
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w;
      this.canvas.height = h;
    }
    this.paint();
  }

  ask() {
    if (this.asked) return;
    this.asked = true;
    requestAnimationFrame((now) => {
      this.asked = false;
      if (this.step(now)) this.ask();
      else this.last = null;
    });
  }

  step(now) {
    const dt = Math.min(now - (this.last ?? now), 50);
    this.last = now;
    let more = false;
    if (Math.hypot(...this.spin) > 2e-5) {
      this.yaw += this.spin[0] * dt;
      this.pitch = Math.min(Math.PI / 2, Math.max(-Math.PI / 2, this.pitch + this.spin[1] * dt));
      const slow = Math.exp(-dt / 320);
      this.spin = this.spin.map((v) => v * slow);
      more = true;
    }
    if (this.glide) {
      this.glide.start ??= now;
      const t = Math.min((now - this.glide.start) / this.glide.ms, 1);
      const k = ease(t);
      this.yaw = this.glide.from[0] + (this.glide.to[0] - this.glide.from[0]) * k;
      this.pitch = this.glide.from[1] + (this.glide.to[1] - this.glide.from[1]) * k;
      if (t >= 1) this.glide = null;
      else more = true;
    }
    if (this.aim && this.view) {
      const k = still.matches ? 1 : 1 - Math.exp(-dt / 90);
      const far = Math.abs(this.aim.radius - this.view.radius) + Math.hypot(...this.aim.mid.map((v, i) => v - this.view.mid[i]));
      this.view.radius += (this.aim.radius - this.view.radius) * k;
      this.view.mid = this.view.mid.map((v, i) => v + (this.aim.mid[i] - v) * k);
      if (far > 0.01) more = true;
    }
    this.paint();
    return more;
  }

  paint() {
    if (!this.view) return this.painter.draw(null, {});
    const { radius } = this.view;
    const placing = this.placing && this.ring?.info.config.artwork;
    this.painter.draw(this.ring, {
      yaw: placing ? 0 : this.yaw, pitch: placing ? Math.PI / 2 : this.pitch, tint: METALS[this.metalName],
      ortho: placing ? this.artOrtho() : 0,
      stone: this.stone, clear: this.clear, mid: this.view.mid, radius, zoom: this.zoom,
    });
  }
}
