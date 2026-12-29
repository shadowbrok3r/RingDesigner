import { METALS } from "./stage.js";

// Two orthographic renders directly from the viewer's current buffers. Both
// use the same px/mm so the dimension lines touch the projected extremes.
export function drawDimensions(stage, info, canvas, list) {
  const { min, max } = info.bounds;
  const span = max.map((v, i) => v - min[i]);
  const mid = max.map((v, i) => (v + min[i]) / 2);
  const mm = (n) => n.toFixed(2) + " mm";
  list.replaceChildren();
  for (const [label, value] of [["Inside diameter", info.inside_mm], ["Outside span", span[0]],
    ["Overall height", span[1]], ["Widest point", span[2]]]) {
    const term = document.createElement("dt"), desc = document.createElement("dd");
    term.textContent = label;
    desc.textContent = mm(value);
    list.append(term, desc);
  }
  canvas.hidden = !stage;
  if (!stage) return;
  const ctx = canvas.getContext("2d");
  const src = stage.canvas;
  const scale = 470 / Math.max(...span);
  const crop = Math.min(src.width, src.height);
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.font = "500 33px 'Alegreya Sans', sans-serif";
  ctx.textAlign = "center";
  ctx.lineWidth = 2;
  const accent = "#6ee6e8", guide = "#619899";
  function line(x1, y1, x2, y2) {
    ctx.beginPath();
    ctx.moveTo(x1, y1);
    ctx.lineTo(x2, y2);
    ctx.stroke();
  }
  const y = 302;
  try {
    for (const [x, axis, yaw] of [[375, 0, 0], [970, 2, Math.PI / 2]]) {
      stage.painter.draw(stage.ring, { yaw, pitch: 0, mid, radius: info.ball[3],
        ortho: 260 / scale * src.height / crop, tint: METALS[stage.metalName],
        stone: stage.stone, clear: stage.clear });
      ctx.drawImage(src, (src.width - crop) / 2, (src.height - crop) / 2, crop, crop,
        x - 260, y - 260, 520, 520);
      const half = span[axis] * scale / 2;
      ctx.strokeStyle = guide;
      for (const end of [x - half, x + half]) line(end, y + 240, end, 595);
      ctx.strokeStyle = accent;
      line(x - half, 583, x + half, 583);
      ctx.fillStyle = accent;
      ctx.fillText(mm(span[axis]), x, 635);
      ctx.fillStyle = "#d8e0e3";
      ctx.fillText(axis ? "Side" : "Front", x, 694);
    }
  } finally {
    stage.paint();
  }
  const half = span[1] * scale / 2;
  ctx.strokeStyle = guide;
  line(70, y - half, 260, y - half);
  line(70, y + half, 260, y + half);
  ctx.strokeStyle = accent;
  line(85, y - half, 85, y + half);
  ctx.save();
  ctx.translate(53, y);
  ctx.rotate(-Math.PI / 2);
  ctx.fillStyle = accent;
  ctx.fillText(mm(span[1]), 0, 0);
  ctx.restore();
  const cx = 375 - mid[0] * scale, cy = y + mid[1] * scale;
  const r = info.inside_mm * scale / 2;
  ctx.strokeStyle = accent;
  line(cx - r, cy, cx + r, cy);
  ctx.fillStyle = accent;
  ctx.fillText("Ø " + mm(info.inside_mm), cx, cy - 14);
}
