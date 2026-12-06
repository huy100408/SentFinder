// Assembles the static site: src/index.html + src/sections/*.html → index.html,
// src/css/base.css + section CSS → styles.css, src/js/core.js + section JS → app.js.
// The "What's new" section is generated from ../CHANGELOG.md at build time (override with SF_CHANGELOG=path).
// usage: node site/build.mjs
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const src = path.join(here, "src");
const read = (p) => (fs.existsSync(p) ? fs.readFileSync(p, "utf8") : "");
const ORDER = ["hero", "features", "v030", "v050", "v040", "more", "iphone", "whatsnew", "why", "requirements", "download", "thanks"];
const REPO = "https://github.com/huy100408/SentFinder";
const missing = [];

/* ---------------- CHANGELOG.md → HTML ---------------- */
const esc = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
const source = `${REPO}/blob/main/CHANGELOG.md`;
// The changelog uses a small Markdown subset; HTML is always emitted as text.
function inline(raw) {
  let out = "", cursor = 0;
  for (const match of raw.matchAll(/`([^`]+)`|\*\*(.+?)\*\*|\[([^\]]+)\]\(([^)\s]+)\)/g)) {
    const [token, code, bold, label, url] = match;
    out += esc(raw.slice(cursor, match.index));
    if (code) out += `<code>${esc(code)}</code>`;
    else if (bold) out += `<strong>${inline(bold)}</strong>`;
    else {
      const relative = !/^[\w+.-]+:|^[\\/]/.test(url);
      const href = /^https?:\/\//i.test(url) ? url : relative ? new URL(url, source).href : null;
      out += href ? `<a href="${esc(href)}" target="_blank" rel="noopener">${esc(label)}</a>` : esc(token);
    }
    cursor = match.index + token.length;
  }
  return out + esc(raw.slice(cursor));
}

function parseBlocks(body) {
  const blocks = [];
  let paragraph = [], list = [];
  const flushParagraph = () => {
    if (!paragraph.length) return;
    const flat = paragraph.join(" ");
    const title = flat.match(/^\*\*(.+?)\*\*\s+(.+)$/);
    blocks.push(title
      ? { kind: "item", title: title[1].replace(/[.:]$/, ""), text: title[2] }
      : { kind: "note", text: flat });
    paragraph = [];
  };
  const flushList = () => {
    if (list.length) blocks.push({ kind: "ul", lines: list });
    list = [];
  };
  for (const raw of body.split("\n")) {
    const line = raw.trim();
    if (!line) { flushParagraph(); flushList(); continue; }
    const sub = line.match(/^###\s+(.+)$/);
    const entry = line.match(/^[-*]\s+(.+)$/);
    if (sub) { flushParagraph(); flushList(); blocks.push({ kind: "h", text: sub[1] }); }
    else if (entry) { flushParagraph(); list.push(entry[1]); }
    else if (list.length && /^\s/.test(raw)) list[list.length - 1] += ` ${line}`;
    else { flushList(); paragraph.push(line); }
  }
  flushParagraph();
  flushList();
  return blocks;
}

function parseChangelog(md) {
  const releases = [];
  for (const chunk of md.replace(/\r\n/g, "\n").split(/^##[ \t]+/m).slice(1)) {
    const [head, ...lines] = chunk.split("\n");
    const match = head.trim().match(/^\[?(?:v?(\d+\.\d+\.\d+(?:-[\w.-]+)?(?:\+[\w.-]+)?)|(Unreleased))\]?\s*(?:[—–-]\s*(.*))?$/i);
    if (!match) continue;
    const [, version, unreleased, title] = match;
    const items = parseBlocks(lines.join("\n"));
    if (unreleased && !items.length) continue;
    releases.push({ version, title, items });
  }
  return releases;
}

function renderChangelog(releases) {
  if (!releases.length) return `<p class="wn-empty">Release notes live on <a href="${REPO}/releases" target="_blank" rel="noopener">GitHub Releases</a>.</p>`;
  const firstVersion = releases.find((r) => r.version) ?? releases[0];
  return releases.map((r) => {
    const body = r.items.map((it) => {
      if (it.kind === "h") return `<h3 class="wn-sub">${inline(it.text)}</h3>`;
      if (it.kind === "ul") return `<ul class="wn-list">${it.lines.map((l) => `<li>${inline(l)}</li>`).join("")}</ul>`;
      if (it.kind === "item") return `<div class="wn-item"><h3>${inline(it.title)}</h3><p>${inline(it.text)}</p></div>`;
      return `<p class="wn-note">${inline(it.text)}</p>`;
    }).join("\n        ");
    const id = r.version ? `v${r.version}` : "unreleased";
    return `<details class="wn-rel" id="${id}"${r === firstVersion ? " open" : ""}>
      <summary>
        <span class="wn-ver">${r.version ? id : "Unreleased"}</span>
        <span class="wn-name">${inline(r.title || (r.version ? "Release notes" : "In development"))}</span>
        <svg class="wn-chev" viewBox="0 0 24 24" aria-hidden="true"><path d="M6 9l6 6 6-6"/></svg>
      </summary>
      <div class="wn-body">
        ${body}
      </div>
    </details>`;
  }).join("\n    ");
}

const changelogPath = process.env.SF_CHANGELOG || path.join(here, "..", "CHANGELOG.md");
const releases = parseChangelog(read(changelogPath));
if (!releases.length) console.warn(`warning: no changelog entries parsed from ${changelogPath}`);

let html = read(path.join(src, "index.html")).replace(/<!-- @section (\w+) -->/g, (_, id) => {
  const frag = read(path.join(src, "sections", `${id}.html`));
  if (!frag) missing.push(id);
  return frag || `<!-- section ${id} not built yet -->`;
});
html = html.replace(/<!-- @changelog -->/g, () => renderChangelog(releases)).replace(/[ \t]+$/gm, "");
const css = ["base", ...ORDER].map((id) => read(path.join(src, "css", `${id}.css`))).filter(Boolean).join("\n\n");
const js = ["core", ...ORDER].map((id) => read(path.join(src, "js", `${id}.js`))).filter(Boolean).join("\n;\n");

// GitHub Pages serves a single page, but crawlers and link unfurlers still want a
// sitemap and an explicit robots policy. Regenerated every build so lastmod can
// never drift from what was actually deployed.
const SITE_URL = (process.env.SF_SITE_URL || "https://huy100408.github.io/SentFinder/").replace(/\/?$/, "/");
const sitemap = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
  <url>
    <loc>${SITE_URL}</loc>
    <lastmod>${new Date().toISOString().slice(0, 10)}</lastmod>
    <changefreq>weekly</changefreq>
    <priority>1.0</priority>
  </url>
</urlset>
`;
const robots = `User-agent: *
Allow: /

Sitemap: ${new URL("sitemap.xml", SITE_URL).href}
`;

fs.writeFileSync(path.join(here, "index.html"), html);
fs.writeFileSync(path.join(here, "styles.css"), css);
fs.writeFileSync(path.join(here, "app.js"), js);
fs.writeFileSync(path.join(here, "sitemap.xml"), sitemap);
fs.writeFileSync(path.join(here, "robots.txt"), robots);
console.log(`built index.html (${Buffer.byteLength(html)} B), styles.css (${Buffer.byteLength(css)} B), app.js (${Buffer.byteLength(js)} B), sitemap.xml, robots.txt; changelog: ${releases.length} entries${missing.length ? "; missing sections: " + missing.join(", ") : ""}`);
