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
