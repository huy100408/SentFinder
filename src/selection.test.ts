import { afterEach, describe, expect, it } from "vitest";
import { readFileSync } from "node:fs";

const css = readFileSync("src/styles/shell.css", "utf8");

// jsdom does not inherit user-select, so follow the matching CSS rules up the tree.
function selection(element: Element, property: string): string {
  for (let node: Element | null = element; node; node = node.parentElement) {
    let value = "";
    for (const rule of Array.from(document.querySelector("style[data-selection-test]")!.sheet!.cssRules)) {
      if ("selectorText" in rule && node.matches((rule as CSSStyleRule).selectorText)) {
        value = (rule as CSSStyleRule).style.getPropertyValue(property) || value;
      }
    }
    if (value && value !== "auto") return value;
  }
  return "auto";
}

afterEach(() => { document.head.innerHTML = ""; document.body.innerHTML = ""; });

describe("desktop text selection", () => {
  it("keeps chrome unselectable and content and editors selectable", () => {
    const style = document.createElement("style");
    style.dataset.selectionTest = "";
    style.textContent = css;
    document.head.append(style);
    document.body.innerHTML = `<div class="sf-shell">
      <nav><button><span id="navigation">Navigation</span></button></nav>
      <div class="fd-text"><span id="message">Message</span></div>
      <span class="fd-status-text" id="status">Status</span>
      <div class="fd-markdown" id="report">Report</div>
      <div class="fd-approval"><p><span id="approval">Approval</span></p></div>
      <span class="ac-step-text" id="step">Step</span><span class="ac-step-detail" id="detail">Detail</span>
      <div class="lf-bubble" id="chat">Chat</div><div class="lf-digest-list" id="digest">Digest</div>
      <pre id="log">Log</pre><code id="code">Code</code>
      <input id="input"><textarea id="textarea"></textarea><div contenteditable="true" id="editable">Edit</div>
    </div><div class="lf-modal-backdrop"><div class="lf-modal"><button id="modal-button">Close</button><div class="rp-viewer"><p id="replay">Replay</p></div></div></div>`;
    expect(css).toMatch(/-webkit-user-select:\s*none/);
    expect(css).toMatch(/-webkit-user-select:\s*text/);
    for (const property of ["user-select"]) {
      for (const id of ["navigation", "modal-button"]) expect(selection(document.getElementById(id)!, property), `${property}: ${id}`).toBe("none");
      for (const id of ["message", "status", "report", "approval", "step", "detail", "chat", "digest", "log", "code", "input", "textarea", "editable", "replay"]) {
        expect(selection(document.getElementById(id)!, property), `${property}: ${id}`).toBe("text");
      }
    }
  });
});
