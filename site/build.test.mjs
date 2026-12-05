import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));

function buildFixture(t, changelog) {
  const root = mkdtempSync(path.join(process.env.TMPDIR || os.tmpdir(), "sentfinder-site-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  cpSync(path.join(here, "src"), path.join(root, "site", "src"), { recursive: true });
  cpSync(path.join(here, "build.mjs"), path.join(root, "site", "build.mjs"));
  const notes = path.join(root, "CHANGELOG.md");
  writeFileSync(notes, changelog);
  execFileSync(process.execPath, [path.join(root, "site", "build.mjs")], { env: { ...process.env, SF_CHANGELOG: notes } });
  return readFileSync(path.join(root, "site", "index.html"), "utf8");
}

const releaseSection = (html, id) => html.match(new RegExp(`<section id="${id}"[^>]*>[\\s\\S]*?<\\/section>`))?.[0] ?? "";

for (const [id, features] of Object.entries({
  v030: ["activity", "pause", "receipts", "stall", "pickup", "update"],
  v050: ["crew-hub", "recipes", "worktrees", "inbox", "recap", "rescue", "pairing", "phone-approvals", "away", "copy"],
  v040: ["stats", "budget", "health", "stats-cli", "schedule", "steer", "handoff", "notification", "replay", "file", "clipboard", "voice", "templates", "phone"],
})) {
  test(`${id} ships light, labeled illustrations and one short caption per feature`, (t) => {
    const html = buildFixture(t, "# Changelog\n\n## 0.4.0 — Insight\n\n## 0.3.0 — Coordination\n");
    const section = releaseSection(html, id);
    assert.match(section, /Illustrative (?:sequence|examples)/);
    assert.match(section, /href="#whatsnew"/);
    assert.doesNotMatch(section, /sf-night|sf-window|<img\b/);
    const css = readFileSync(path.join(here, "src", "css", `${id}.css`), "utf8");
    assert.match(css, new RegExp(`\\.${id}\\s*\\{[^}]*background:[^}]*(?:#fff|var\\(--bg\\)|var\\(--surface\\))`));
    assert.doesNotMatch(css, /var\(--night/);
    const articles = [...section.matchAll(/<article\b[^>]*data-feature="([^"]+)"[^>]*>([\s\S]*?)<\/article>/g)];
    assert.deepEqual(articles.map(([, feature]) => feature).sort(), [...features].sort());
    for (const [, feature, article] of articles) {
      assert.match(article, /<h[34]\b/);
      assert.match(article, /data-scene\b/);
      assert.match(article, /data-cue="[^"]+"/);
      const captions = [...article.matchAll(/<p class="release-caption">([^]*?)<\/p>/g)];
      assert.equal(captions.length, 1, feature);
      const caption = captions[0][1].replace(/<[^>]+>/g, "");
      assert.ok(caption.trim().split(/\s+/).length <= 27, feature);
      assert.match(caption, /^[^.!?]+[.!?]$/);
    }
  });
}

test("the pause demo ships a keyboard-operable button and a named live output region", (t) => {
  const section = releaseSection(buildFixture(t, "# Changelog\n"), "v030");
  assert.match(section, /<button\b(?=[^>]*type="button")(?=[^>]*aria-controls="v030-queue")(?=[^>]*data-queue-toggle)[^>]*>Pause queue demo<\/button>/);
  assert.match(section, /<[^>]+id="v030-queue"[^>]*>/);
  assert.match(section, /<[^>]+role="status"[^>]*data-queue-status/);
  assert.match(section, /does not control an agent/);
});

test("changelog entries are rendered without claiming unverified GitHub releases", (t) => {
  const html = buildFixture(t, `# Changelog

## [Unreleased]

### Added
- An unreleased change.

## [0.4.0] - 2026-12-05

### Added
- A line with **Statistics** and \`--days 7\`.
  A continuation of the same item.
- See the [guide](docs/guide.md#quick-start).

## 0.3.0 — Autopilot live coordination

**Activity.** Literal <sample>.
`);
  assert.match(html, /id="unreleased"/);
  assert.match(html, /<h3[^>]*>Added<\/h3>\s*<ul[^>]*><li>An unreleased change\.<\/li>/);
  assert.match(html, /id="v0\.4\.0"[^>]* open/);
  assert.match(html, /<li>A line with <strong>Statistics<\/strong> and <code>--days 7<\/code>\. A continuation of the same item\.<\/li>/);
  assert.match(html, /href="https:\/\/github\.com\/huy100408\/SentFinder\/blob\/main\/docs\/guide\.md#quick-start"/);
  assert.match(html, /Literal &lt;sample&gt;\./);
  assert.doesNotMatch(html, /v0\.4\.0 is out|\/releases\/tag\/v0\.[34]\.0|[^\S\r\n]+\r?$/m);
});

test("the site still has release navigation without a versioned changelog entry", (t) => {
  const html = buildFixture(t, "# Changelog\n");
  assert.doesNotMatch(html, /\{\{latest\}\}|Latest:\s*<strong>v<\/strong>|\bv is out/);
  assert.match(html, /class="wn-empty"[^>]*>.*href="https:\/\/github\.com\/huy100408\/SentFinder\/releases"/);
});

test("the unenhanced installer cards link only to the releases index", (t) => {
  const html = buildFixture(t, "# Changelog\n\n## 0.3.0 — Live coordination\n");
  const cards = [...html.matchAll(/<a class="download-file"[^>]*>/g)].map(([tag]) => tag);
  assert.equal(cards.length, 3);
  for (const card of cards) {
    assert.match(card, /href="https:\/\/github\.com\/huy100408\/SentFinder\/releases"/);
    assert.match(card, /data-asset="[^"]+"/);
  }
  assert.doesNotMatch(html, /href="[^"\s]*\/releases\/latest\/download\//);
});
