import { ANGLE, METALS } from "./stage.js";

const $ = id => document.getElementById(id);
const shortID = info => info.artwork_proof.slice(3, 15).toUpperCase();
const mm = value => value.toFixed(2) + " mm";

function details(info) {
  const a = info.config.artwork, diameter = info.artwork_diameter_mm;
  const spec = Object.fromEntries(info.ordered);
  return [
    [spec.Shape, spec["Face width"] + " · US " + info.config.size],
    [spec.Metal, spec.Finish],
    ["Artwork span", mm(diameter * a.scale / 100) + " · " + a.scale + "%"],
    ["Horizontal", a.x ? mm(diameter * Math.abs(a.x) / 200) + (a.x < 0 ? " left" : " right") : "Centered"],
    ["Vertical", a.y ? mm(diameter * Math.abs(a.y) / 200) + (a.y < 0 ? " up" : " down") : "Centered"],
    ["Rotation", a.rotation ? Math.abs(a.rotation) + "° " + (a.rotation < 0 ? "left" : "right") : "0°"],
    ["Cut depth", mm(a.depth / 1000)],
  ];
}

// Paint the same GPU buffers customers can rotate. A square crop of the
// orthographic view frames the table even on a very wide or very tall screen.
function capture(stage, info, angle, target) {
  const ctx = target.getContext("2d");
  const source = stage.canvas;
  const [x, y, z, radius] = info.ball;
  const [yaw, pitch] = angle ? ANGLE : [0, Math.PI / 2];
  const size = Math.min(source.width, source.height);
  const ortho = angle ? 0 : info.face_span_mm * 0.58 * source.height / size;
  const bg = ctx.createRadialGradient(450, 400, 0, 450, 400, 650);
  bg.addColorStop(0, "#2a393d");
  bg.addColorStop(1, "#060809");
  ctx.fillStyle = bg;
  ctx.fillRect(0, 0, 900, 900);
  try {
    stage.painter.draw(stage.ring, { yaw, pitch, mid: angle ? [x,y,z] : [0,y,0], radius, ortho,
      tint: METALS[stage.metalName], stone: stage.stone, clear: stage.clear });
    ctx.drawImage(source, (source.width - size) / 2, (source.height - size) / 2, size, size, 0, 0, 900, 900);
  } finally {
    stage.paint();
  }
}

export function saveProof(stage, info) {
  const ref = shortID(info);
  const page = Object.assign(document.createElement("canvas"), { width: 1800, height: 1420 });
  const panel = Object.assign(document.createElement("canvas"), { width: 900, height: 900 });
  const ctx = page.getContext("2d");
  ctx.fillStyle = "#080b0d";
  ctx.fillRect(0, 0, page.width, page.height);
  ctx.font = "500 58px 'Grenze Gotisch', Georgia, serif";
  ctx.fillStyle = "#ebeeee";
  ctx.fillText(document.querySelector(".wordmark").textContent.trim() + "   /   Engraving proof", 44, 78);
  ctx.textAlign = "right";
  ctx.fillStyle = getComputedStyle(document.body).getPropertyValue("--accent");
  ctx.font = "500 34px 'Alegreya Sans', sans-serif";
  ctx.fillText(ref, 1756, 76);
  for (const angle of [false, true]) {
    capture(stage, info, angle, panel);
    ctx.drawImage(panel, angle ? 900 : 0, 112);
  }
  ctx.font = "400 34px 'Alegreya Sans', sans-serif";
  details(info).forEach(([name, value], i) => {
    const x = i < 4 ? 44 : 934, y = 1080 + i % 4 * 66;
    ctx.fillStyle = "#99b0b4";
    ctx.textAlign = "left";
    ctx.fillText(name, x, y);
    ctx.fillStyle = "#f1f3f3";
    ctx.textAlign = "right";
    ctx.fillText(value, x + 810, y);
  });
  ctx.textAlign = "left";
  ctx.fillStyle = "#b2bdbe";
  ctx.font = "400 26px 'Alegreya Sans', sans-serif";
  ctx.fillText("Design reference    " + info.artwork_proof, 44, 1370);
  page.toBlob(blob => {
    if (!blob) return;
    const link = document.createElement("a");
    link.href = URL.createObjectURL(blob);
    link.download = "engraving-" + ref + ".png";
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 30000);
  });
}

export function reviewProof(stage, info, accept) {
  const dialog = $("proof");
  const id = info.artwork_proof;
  $("proof-id").textContent = "Proof · " + shortID(info);
  $("proof-spec").replaceChildren();
  for (const [name, value] of details(info)) {
    const dt = document.createElement("dt"), dd = document.createElement("dd");
    dt.textContent = name;
    dd.textContent = value;
    $("proof-spec").append(dt, dd);
  }
  $("proof-note").textContent = (info.fine_artwork ? $("fine-art").textContent + " " : "") +
    "The workshop will review this engraving for lost-wax casting. Edits require a new proof. No order is placed.";
  $("rights").checked = $("approve").checked = false;
  const acceptButton = $("accept-proof");
  acceptButton.disabled = true;
  $("rights").onchange = $("approve").onchange = () => {
    acceptButton.disabled = !$("rights").checked || !$("approve").checked;
  };
  const view = angle => {
    capture(stage, info, angle, $("proof-image"));
    $("proof-angle").setAttribute("aria-pressed", String(angle));
    $("proof-top").setAttribute("aria-pressed", String(!angle));
  };
  $("proof-top").onclick = () => view(false);
  $("proof-angle").onclick = () => view(true);
  $("proof-save").onclick = () => saveProof(stage, info);
  $("edit-proof").onclick = () => dialog.close();
  acceptButton.onclick = () => {
    if (!$("rights").checked || !$("approve").checked) return;
    dialog.close();
    accept({ proof: id, rights: true, placement: true });
  };
  view(false);
  dialog.showModal();
  dialog.scrollTop = 0;
}
