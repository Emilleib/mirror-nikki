// The original engine's own answers, for tests/same.rs. Needs Electron, for its WebGL:
//   electron tests/tools/original_engine.js ENGINE_FOLDER(@ikijs) FIGURE.iki OUT_FOLDER
// Writes values.json (every parameter over 20 s, and where every vertex lands at four moments) and frames as raw RGBA.
const { app, BrowserWindow } = require("electron");
const fs = require("node:fs");
const http = require("node:http");
const path = require("node:path");
const [iki, figure, out] = process.argv.slice(-3);
const PAGE = `<!DOCTYPE html><script type="importmap">{"imports":{"@ikijs/engine":"/engine/dist/index.mjs","@ikijs/format":"/format/dist/index.mjs"}}</script>
<style>body{margin:0}canvas{width:312px;height:438px}</style><canvas id="c"></canvas><script type="module">
import { IkiMotion, IkiPlayer, landParts } from "@ikijs/engine";
import { loadIkiModel } from "@ikijs/format";
window.make = async () => {
  let a = 12345; // mulberry32, as Chance in motion.rs
  Math.random = () => { a |= 0; a = a + 0x6D2B79F5 | 0; let t = Math.imul(a ^ a >>> 15, 1 | a); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; };
  const model = loadIkiModel(await (await fetch("/figure")).text());
  const canvas = document.getElementById("c");
  const player = new IkiPlayer(canvas);
  await player.load(model);
  const bounds = player.getContentBounds();
  const motion = new IkiMotion(model, (id) => player.getParameter(id), (id, v) => player.setParameter(id, v));
  const ids = model.parameters.map((p) => p.id);
  const height = bounds.height * 1.06;
  const width = height * 312 / 438;
  const h = Math.max(height, bounds.width * 438 / 312);
  player.setView({ x: bounds.x, y: bounds.y - bounds.height / 2 + h / 2, width: h * 312 / 438, height: h });
  const values = [], landed = [], frames = [];
  const shot = () => {
    player.renderFrame();
    const gl = canvas.getContext("webgl2");
    const px = new Uint8Array(312 * 438 * 4);
    gl.readPixels(0, 0, 312, 438, gl.RGBA, gl.UNSIGNED_BYTE, px);
    let s = ""; for (let i = 0; i < px.length; i += 8192) s += String.fromCharCode(...px.subarray(i, i + 8192));
    frames.push(btoa(s));
  };
  const pose = () => Object.fromEntries(ids.map((id) => [id, player.getParameter(id)]));
  for (let i = 0; i <= 1200; i++) {
    motion.update(1000 + i * 16.7);
    values.push(ids.map((id) => player.getParameter(id)));
    if ([0, 300, 700, 1200].includes(i)) {
      landed.push({ at: i, parts: Object.fromEntries([...landParts(model, pose(), model.parts.map((p) => p.id))].map(([id, v]) => [id, [...v]])) });
      shot();
    }
  }
  const special = [{ ParamMouthOpenY: 1 }, { ParamEyeLOpen: 0, ParamEyeROpen: 0 }, { ParamAngleX: -20, ParamAngleY: 12, ParamEyeBallX: 0.8 }, { ParamAngleZ: 15, ParamMouthOpenY: 0.5, ParamEyeLSmile: 1 }];
  for (const set of special) {
    for (const p of model.parameters) player.setParameter(p.id, p.default);
    for (const [id, v] of Object.entries(set)) player.setParameter(id, v);
    landed.push({ set, parts: Object.fromEntries([...landParts(model, pose(), model.parts.map((p) => p.id))].map(([id, v]) => [id, [...v]])) });
    shot();
  }
  return { ids, bounds, values, landed, frames, samples: canvas.getContext("webgl2").getParameter(0x80A9) };
};</script>`;
app.whenReady().then(async () => {
  const server = http.createServer((q, r) => {
    if (q.url === "/") return r.setHeader("content-type", "text/html").end(PAGE);
    if (q.url === "/figure") return r.end(fs.readFileSync(figure));
    r.setHeader("content-type", "text/javascript").end(fs.readFileSync(path.join(iki, q.url)));
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const win = new BrowserWindow({ show: false, width: 400, height: 500 });
  await win.loadURL(`http://127.0.0.1:${server.address().port}/`);
  const { frames, ...made } = await win.webContents.executeJavaScript("make()");
  fs.mkdirSync(out, { recursive: true });
  fs.writeFileSync(path.join(out, "values.json"), JSON.stringify(made));
  frames.forEach((f, i) => fs.writeFileSync(path.join(out, `${i}.rgba`), Buffer.from(f, "base64")));
  console.log(`${frames.length} frames, ${made.values.length} moments, ${made.samples} samples, bounds ${JSON.stringify(made.bounds)}`);
  app.quit();
}).catch((err) => { console.error(err); app.exit(1); });
