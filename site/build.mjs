// Assembles the static site: src/index.html + src/sections/*.html → index.html,
// src/css/base.css + section CSS → styles.css, src/js/core.js + section JS → app.js.
// usage: node site/build.mjs
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const src = path.join(here, "src");
const read = (p) => (fs.existsSync(p) ? fs.readFileSync(p, "utf8") : "");
const ORDER = ["hero", "features", "more", "why", "requirements", "download", "thanks"];
const missing = [];

let html = read(path.join(src, "index.html")).replace(/<!-- @section (\w+) -->/g, (_, id) => {
  const frag = read(path.join(src, "sections", `${id}.html`));
  if (!frag) missing.push(id);
  return frag || `<!-- section ${id} not built yet -->`;
});
const css = ["base", ...ORDER].map((id) => read(path.join(src, "css", `${id}.css`))).filter(Boolean).join("\n\n");
const js = ["core", ...ORDER].map((id) => read(path.join(src, "js", `${id}.js`))).filter(Boolean).join("\n;\n");

fs.writeFileSync(path.join(here, "index.html"), html);
fs.writeFileSync(path.join(here, "styles.css"), css);
fs.writeFileSync(path.join(here, "app.js"), js);
console.log(`built index.html (${html.length} B), styles.css (${css.length} B), app.js (${js.length} B)${missing.length ? "; missing sections: " + missing.join(", ") : ""}`);
