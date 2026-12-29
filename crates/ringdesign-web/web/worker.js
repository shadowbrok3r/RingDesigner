import init, { Studio } from "./engine/ringdesign_web.js";

let studio;
let waiting = null;
const quiet = [];
let busy = false;

// Measure both the finished metal and any set stones, in model coordinates.
// Sending six numbers avoids a second copy of the mesh for the dimension view.
function bounds({ metal, stones }) {
  const min = [Infinity, Infinity, Infinity], max = [-Infinity, -Infinity, -Infinity];
  for (const vertices of [metal, stones]) {
    for (let i = 0; i < vertices.length; i += 7) {
      for (let j = 0; j < 3; j++) {
        const v = vertices[i + j];
        if (v < min[j]) min[j] = v;
        if (v > max[j]) max[j] = v;
      }
    }
  }
  return { min, max };
}

function model({ id, kind, config, detail }) {
  try {
    const m = studio.build(JSON.stringify(config), detail);
    const out = {
      id, kind, detail,
      metal: m.metal(), faces: m.faces(), stones: m.stones(), planes: m.planes(),
      planesPerStone: m.planes_per_stone(), centres: m.stone_centres(), info: JSON.parse(m.info()),
    };
    m.free();
    if (kind === "ring" && detail >= 2) out.info.bounds = bounds(out);
    postMessage(out, [out.metal.buffer, out.faces.buffer, out.stones.buffer, out.planes.buffer, out.centres.buffer]);
  } catch (e) {
    postMessage({ id, kind, detail, error: String(e?.message ?? e) });
  }
}

// Only the newest ring request is built; thumbnails fill the gaps.
function next() {
  if (!studio || busy) return;
  const job = waiting ?? quiet.shift();
  if (!job) return;
  if (job === waiting) waiting = null;
  busy = true;
  model(job);
  setTimeout(() => { busy = false; next(); }, 0);
}

onmessage = ({ data }) => {
  if (data.kind === "thumb") quiet.push(data);
  else waiting = data;
  next();
};

init().then(() => {
  studio = new Studio();
  postMessage({ kind: "ready", catalog: JSON.parse(studio.catalog()) });
  next();
}, (e) => postMessage({ kind: "failed", error: String(e?.message ?? e) }));
