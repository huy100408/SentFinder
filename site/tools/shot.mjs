// Screenshot the built site in headless Edge (no installs). Parallel-safe: random ports + temp profile.
// usage: node site/tools/shot.mjs <outDir> [--w 1440] [--h 900] [--mobile] <pos> ...
//   pos = pixel offset (e.g. 2400) | #id (top of element) | #id+300 | #id@0.5 (50% through element's scroll range)
// Prints console errors, page height and each section's offsetTop. Run `node site/build.mjs` first.
import { spawn } from "node:child_process";
import http from "node:http";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const args = process.argv.slice(2);
const opt = (k, d) => { const i = args.indexOf(k); if (i < 0) return d; const v = args[i + 1]; args.splice(i, 2); return v; };
const mobile = args.includes("--mobile"); if (mobile) args.splice(args.indexOf("--mobile"), 1);
const W = Number(opt("--w", mobile ? 390 : 1440)), H = Number(opt("--h", mobile ? 844 : 900));
const [outDir, ...positions] = args;
if (!outDir) { console.error("usage: node shot.mjs <outDir> [--w N --h N --mobile] <pos>..."); process.exit(1); }
fs.mkdirSync(outDir, { recursive: true });

const types = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".png": "image/png", ".jpg": "image/jpeg", ".svg": "image/svg+xml", ".woff2": "font/woff2", ".mp4": "video/mp4", ".webp": "image/webp" };
const server = http.createServer((req, res) => {
  const p = path.join(root, decodeURIComponent(new URL(req.url, "http://x").pathname).replace(/^\/$/, "/index.html"));
  if (!p.startsWith(root) || !fs.existsSync(p) || fs.statSync(p).isDirectory()) { res.writeHead(404).end(); return; }
  res.writeHead(200, { "content-type": types[path.extname(p)] ?? "application/octet-stream" });
  fs.createReadStream(p).pipe(res);
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const port = server.address().port;

const profile = fs.mkdtempSync(path.join(process.env.TMPDIR || os.tmpdir(), "sf-shot-"));
const edge = "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe";
const browser = spawn(edge, ["--headless=new", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "--hide-scrollbars", "--no-first-run", "--mute-audio", `--window-size=${W},${H}`, "about:blank"], { stdio: "ignore" });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let wsUrl;
for (let i = 0; i < 80 && !wsUrl; i++) {
  try {
    const dp = fs.readFileSync(path.join(profile, "DevToolsActivePort"), "utf8").split("\n")[0].trim();
    const list = await (await fetch(`http://127.0.0.1:${dp}/json/list`)).json();
    wsUrl = list.find((x) => x.type === "page")?.webSocketDebuggerUrl;
  } catch {}
  if (!wsUrl) await sleep(250);
}
if (!wsUrl) throw new Error("Edge DevTools not reachable");
const ws = new WebSocket(wsUrl);
await new Promise((r) => ws.addEventListener("open", r, { once: true }));
let seq = 0; const pending = new Map(); const errors = [];
ws.addEventListener("message", (m) => {
  const d = JSON.parse(m.data);
  if (d.id && pending.has(d.id)) { pending.get(d.id)(d); pending.delete(d.id); }
  else if (d.method === "Runtime.consoleAPICalled" && (d.params.type === "error" || d.params.type === "warning")) errors.push(`[console.${d.params.type}] ` + d.params.args.map((a) => a.value ?? a.description).join(" "));
  else if (d.method === "Runtime.exceptionThrown") errors.push("[exception] " + (d.params.exceptionDetails.exception?.description ?? d.params.exceptionDetails.text));
  else if (d.method === "Network.loadingFailed" && !d.params.canceled) errors.push("[network] " + d.params.errorText + " " + (d.params.requestId));
  else if (d.method === "Network.responseReceived" && d.params.response.status >= 400) errors.push(`[http ${d.params.response.status}] ${d.params.response.url}`);
});
const cdp = (method, params = {}) => new Promise((r, j) => { const id = ++seq; pending.set(id, (d) => (d.error ? j(new Error(method + ": " + d.error.message)) : r(d.result))); ws.send(JSON.stringify({ id, method, params })); });
const evaluate = async (expr) => { const r = await cdp("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true }); if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text); return r.result.value; };

try {
  await cdp("Runtime.enable"); await cdp("Network.enable");
  await cdp("Emulation.setDeviceMetricsOverride", { width: W, height: H, deviceScaleFactor: 1, mobile });
  await cdp("Page.navigate", { url: `http://127.0.0.1:${port}/index.html` });
  for (let i = 0; i < 80; i++) { try { if (await evaluate("window.__siteReady === true")) break; } catch {} await sleep(250); }
  await sleep(1200);
  const info = await evaluate(`({ height: document.documentElement.scrollHeight, sections: [...document.querySelectorAll("body > header[id], body > section[id], main > section[id], main > div[id], footer[id]")].map(s => s.id + "@" + Math.round(s.getBoundingClientRect().top + scrollY) + "(" + Math.round(s.offsetHeight) + ")") })`);
  console.log("page height", info.height, "| sections", info.sections.join("  "));
  for (const pos of positions) {
    const y = await evaluate(`(() => {
      const p = ${JSON.stringify(pos)}; const m = p.match(/^#([\\w-]+)(?:([+-]\\d+)|@([\\d.]+))?$/);
      if (!m) return Number(p);
      const el = document.getElementById(m[1]); if (!el) return -1;
      const top = el.getBoundingClientRect().top + scrollY;
      if (m[3] != null) return top + (el.offsetHeight - innerHeight) * Number(m[3]);
      return top + Number(m[2] || 0);
    })()`);
    if (y < 0) { console.log("no element for", pos); continue; }
    // walk there in steps so scrubbed/once-triggers fire like a real scroll
    await evaluate(`(async () => { const target = ${y}; const s = window.SF?.lenis; const from = scrollY; const steps = Math.min(40, Math.max(4, Math.abs(target - from) / 400 | 0));
      for (let i = 1; i <= steps; i++) { const v = from + (target - from) * i / steps; if (s) s.scrollTo(v, { immediate: true, force: true }); else scrollTo(0, v); window.ScrollTrigger?.update(); await new Promise(r => requestAnimationFrame(r)); } })()`);
    await sleep(1500);
    const { data } = await cdp("Page.captureScreenshot", { format: "png" });
    const name = String(pos).replace(/[^\w.@+-]/g, "_");
    fs.writeFileSync(path.join(outDir, `${name}.png`), Buffer.from(data, "base64"));
    console.log("shot", name, "y=" + Math.round(y));
  }
} finally {
  console.log(errors.length ? "PAGE ERRORS:\n" + [...new Set(errors)].join("\n") : "no page errors");
  ws.close(); browser.kill(); server.close();
  setTimeout(() => { try { fs.rmSync(profile, { recursive: true, force: true }); } catch {} process.exit(0); }, 500);
}
