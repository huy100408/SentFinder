/* ===== download ===== */
(() => {
  SF.register("download", ({ gsap, ScrollTrigger, SplitText, reduced, el }) => {
    if (!el) return;
    const $ = (s, r = el) => r.querySelector(s);
    const $$ = (s, r = el) => [...r.querySelectorAll(s)];
    const links = SF.links;

    /* ---------- scrub-driven big type + peeking mascot + live flag ---------- */
    const title = $(".download-title");
    const lines = $$(".download-line", title);
    if (!reduced && SplitText && lines.length) {
      const tl = gsap.timeline({ scrollTrigger: { trigger: title, start: "top 94%", end: "top 38%", scrub: 0.7 } });
      lines.forEach((line, li) => {
        const split = SplitText.create(line, { type: "chars" });
        if (line.classList.contains("download-line--grad")) {
          // per-char colour: background-clip on transformed children is unreliable
          split.chars.forEach((c, i, a) => { c.style.color = gsap.utils.interpolate(["#0A84FF", "#2aa3fb", "#5AC8FA"], i / Math.max(1, a.length - 1)); });
        }
        tl.fromTo(split.chars, { yPercent: 118, rotate: 7, opacity: 0 }, { yPercent: 0, rotate: 0, opacity: 1, ease: "power3.out", duration: 1, stagger: 0.07 }, li * 0.35);
      });
      tl.fromTo($$(".download-head > :not(.download-title)"), { opacity: 0, y: 28 }, { opacity: 1, y: 0, ease: "power2.out", duration: 0.8, stagger: 0.12 }, 0.9);
    } else {
      lines.forEach((l) => l.classList.contains("download-line--grad") && l.classList.add("sf-grad-text"));
    }
    const peek = $(".download-mascot__peek");
    if (peek && !reduced) {
      gsap.fromTo(peek, { xPercent: 55, rotate: 14, opacity: 0 }, { xPercent: 0, rotate: 0, opacity: 1, ease: "power3.out", scrollTrigger: { trigger: el, start: "top 75%", end: "top 15%", scrub: 0.8 } });
    }
    // CSS animations (card glow) only run while the section is on screen
    ScrollTrigger.create({ trigger: el, start: "top bottom", end: "bottom top", toggleClass: { targets: el, className: "is-live" } });

    /* ---------- typing animation ---------- */
    const typed = new WeakSet();
    const inView = (n) => { const r = n.getBoundingClientRect(); return r.top < innerHeight * 0.92 && r.bottom > 0; };
    const typeCode = (code) => {
      if (reduced || typed.has(code)) return;
      const full = code.textContent;
      if (!full) return;
      typed.add(code);
      const box = code.closest(".sf-code");
      box.style.minHeight = box.offsetHeight + "px"; // no layout jump while it types
      code.textContent = "";
      code.classList.add("is-typing");
      const o = { n: 0 };
      gsap.to(o, {
        n: full.length, delay: 0.25, duration: Math.max(1.4, full.length * 0.017),
        ease: (p) => Math.min(1, p + 0.012 * Math.sin(p * 90)), // slightly uneven, human rhythm
        onUpdate() { code.textContent = full.slice(0, Math.round(o.n)); code.scrollLeft = code.scrollWidth; },
        onComplete() { code.textContent = full; code.classList.remove("is-typing"); box.style.minHeight = ""; code.scrollLeft = 0; },
      });
    };
    const installCodes = $$(".download-panel .download-code code");
    installCodes.forEach((code) => {
      const panel = code.closest(".download-panel");
      ScrollTrigger.create({ trigger: code, start: "top 90%", once: true, onEnter: () => panel.classList.contains("is-active") && typeCode(code) });
    });

    /* ---------- platform switcher ---------- */
    const sw = $(".download-switch");
    const tabs = $$('[role="tab"]', sw);
    const panels = Object.fromEntries($$(".download-panel").map((p) => [p.dataset.plat, p]));
    const ORDER = ["mac", "win", "ios"];
    let current = ["win", "ios"].includes(SF.os) ? SF.os : "mac";
    let busy = null;
    const wipe = (side) => (side === "left" ? "inset(0% 100% 0% 0% round 32px)" : "inset(0% 0% 0% 100% round 32px)");
    const full = "inset(0% 0% 0% 0% round 32px)";

    const mark = (plat) => {
      sw.dataset.active = plat;
      tabs.forEach((t) => { const on = t.dataset.plat === plat; t.setAttribute("aria-selected", on); t.tabIndex = on ? 0 : -1; });
    };
    const settle = (plat) => {
      Object.entries(panels).forEach(([k, p]) => {
        const on = k === plat;
        p.classList.toggle("is-active", on); p.setAttribute("aria-hidden", on ? "false" : "true"); p.inert = !on;
        gsap.set(p, { clearProps: "all" });
        gsap.set($$(".download-way", p), { clearProps: "transform" });
      });
    };
    const show = (plat) => {
      if (plat === current) return;
      const from = panels[current], to = panels[plat], dir = ORDER.indexOf(plat) > ORDER.indexOf(current) ? 1 : -1;
      if (busy) { busy.kill(); busy = null; settle(current); }
      current = plat; mark(plat);
      if (reduced) { settle(plat); ScrollTrigger.refresh(); return; }
      to.classList.add("is-active"); to.setAttribute("aria-hidden", "false"); to.inert = false; from.inert = true; from.setAttribute("aria-hidden", "true");
      busy = gsap.timeline({ onComplete: () => { settle(plat); busy = null; ScrollTrigger.refresh(); } });
      busy.fromTo(from, { clipPath: full, opacity: 1, filter: "blur(0px)", x: 0 }, { clipPath: wipe(dir > 0 ? "left" : "right"), opacity: 0, filter: "blur(12px)", x: -46 * dir, duration: 0.65, ease: "power3.inOut" }, 0)
        .fromTo(to, { clipPath: wipe(dir > 0 ? "right" : "left"), opacity: 0, filter: "blur(14px)", x: 46 * dir }, { clipPath: full, opacity: 1, filter: "blur(0px)", x: 0, duration: 0.85, ease: "expo.out" }, 0.12)
        .fromTo($$(".download-way", to), { y: 24 }, { y: 0, duration: 0.8, ease: "expo.out", stagger: 0.08 }, 0.18);
      const code = $(".download-code code", to);
      if (code && inView(code)) gsap.delayedCall(0.35, () => typeCode(code));
    };
    tabs.forEach((t, i) => {
      t.addEventListener("click", () => show(t.dataset.plat));
      t.addEventListener("keydown", (e) => {
        const k = e.key; if (!["ArrowLeft", "ArrowRight", "Home", "End"].includes(k)) return;
        e.preventDefault(); const n = k === "Home" ? 0 : k === "End" ? tabs.length - 1 : (i + (k === "ArrowRight" ? 1 : -1) + tabs.length) % tabs.length;
        tabs[n].focus(); show(tabs[n].dataset.plat);
      });
    });
    $$("[data-plat-switch]").forEach((b) => b.addEventListener("click", () => {
      tabs.find((t) => t.dataset.plat === b.dataset.platSwitch)?.focus({ preventScroll: true });
      show(b.dataset.platSwitch);
      sw.scrollIntoView({ block: "nearest", behavior: reduced ? "auto" : "smooth" });
    }));
    // Links elsewhere on the page can select a platform before scrolling here.
    document.querySelectorAll("[data-plat-link]").forEach((a) => a.addEventListener("click", () => show(a.dataset.platLink)));
    // default platform = detected OS ('other' -> macOS); no animation on first paint
    mark(current); settle(current);

    /* ---------- decorative progress-ring flourish on click (link still navigates) ---------- */
    $$(".download-file").forEach((card) => {
      const ring = $(".download-ico__ring circle", card), arrow = $(".download-ico__arrow", card), check = $(".download-ico__check", card), ico = $(".download-ico", card);
      let tl;
      card.addEventListener("click", () => {
        if (reduced || !card.hasAttribute("data-asset-ready")) return;
        tl?.kill();
        tl = gsap.timeline({ onComplete: () => gsap.set([ring, check, arrow], { clearProps: "all" }) });
        tl.set(ring, { strokeDashoffset: 100, opacity: 1 })
          .to(arrow, { y: 9, opacity: 0, duration: 0.25, ease: "power2.in" }, 0)
          .to(ring, { strokeDashoffset: 0, duration: 1.0, ease: "power2.inOut" }, 0)
          .fromTo(check, { strokeDashoffset: 100, opacity: 1 }, { strokeDashoffset: 0, duration: 0.45, ease: "power2.out" }, 0.85)
          .fromTo(ico, { scale: 1 }, { scale: 1.12, duration: 0.18, yoyo: true, repeat: 1, ease: "power2.out" }, 0.9)
          .to([ring, check], { opacity: 0, duration: 0.4 }, 2.0)
          .to(arrow, { y: 0, opacity: 1, duration: 0.4, ease: "power2.out" }, 2.1);
      });
    });

    /* ---------- uninstall accordion ---------- */
    const tog = $(".download-uninstall__toggle"), body = $(".download-uninstall__body");
    if (tog && body) {
      body.inert = true;
      tog.addEventListener("click", () => {
        const open = tog.getAttribute("aria-expanded") !== "true";
        tog.setAttribute("aria-expanded", open); body.inert = !open;
        const done = () => ScrollTrigger.refresh();
        if (reduced) done(); else { body.addEventListener("transitionend", function f(e) { if (e.propertyName !== "grid-template-rows") return; body.removeEventListener("transitionend", f); done(); }); }
      });
    }

    /* ---------- real release check (lazy, never breaks the page) ---------- */
    const chip = $(".download-ver"), notice = $(".download-notice"), iosStatus = $("[data-ios-status]");
    const fmt = (b) => (b >= 1048576 ? (b / 1048576).toFixed(1) + " MB" : Math.max(1, Math.round(b / 1024)) + " KB");
    const pop = (n) => { n.hidden = false; if (!reduced) gsap.fromTo(n, { opacity: 0, y: 12, scale: 0.96 }, { opacity: 1, y: 0, scale: 1, duration: 0.7, ease: "back.out(1.6)", clearProps: "transform" }); };
    const apply = (rel) => {
      const assets = new Map((Array.isArray(rel.assets) ? rel.assets : []).filter((asset) =>
        asset?.state === "uploaded" && Number.isFinite(asset.size) && asset.size > 0 && typeof asset.name === "string" &&
        asset.browser_download_url === `${links.releases}/download/${encodeURIComponent(rel.tag_name)}/${encodeURIComponent(asset.name)}`
      ).map((asset) => [asset.name, asset]));
      $$("[data-asset]").forEach((a) => {
        const asset = assets.get(a.dataset.asset);
        if (!asset) return;
        a.href = asset.browser_download_url;
        a.hidden = false;
        a.setAttribute("data-asset-ready", "");
        const label = $("[data-asset-label]", a), size = $(".download-size", a);
        if (label) label.textContent = label.dataset.assetLabel;
        if (size) size.textContent = fmt(asset.size);
      });
      const cli = $(".download-cli__files");
      cli.hidden = !$("[data-asset-ready]", cli);
      iosStatus.textContent = assets.has("SentFinder-ios-unsigned.ipa")
        ? `Unsigned IPA available in ${rel.tag_name}.`
        : `No iPhone IPA in the latest stable release (${rel.tag_name}).`;
      $("[data-ver]", chip).textContent = rel.tag_name;
      pop(chip);
      el.dataset.release = rel.tag_name;
    };
    let checked = false;
    const checkRelease = async () => {
      if (checked) return; checked = true;
      const ac = new AbortController(), timer = setTimeout(() => ac.abort(), 4000);
      try {
        // /releases/latest answers 404 until the first release exists, which the browser logs as a failed
        // request. The list endpoint answers 200 ([]) in that case, so we pick the latest published one ourselves.
        const r = await fetch("https://api.github.com/repos/huy100408/SentFinder/releases?per_page=10", { signal: ac.signal });
        if (!r.ok) throw new Error("status " + r.status);
        const list = await r.json();
        const rel = Array.isArray(list) ? list.find((x) => x && !x.draft && !x.prerelease && typeof x.tag_name === "string" && x.tag_name) : null;
        if (!rel) throw new Error("no stable release");
        apply(rel);
      } catch {
        iosStatus.textContent = "Could not verify IPA availability. Check GitHub Releases.";
        el.dataset.release = "none";
        pop(notice);
      } finally {
        clearTimeout(timer);
        ScrollTrigger.refresh();
      }
    };
    ScrollTrigger.create({ trigger: el, start: "top 250%", once: true, onEnter: checkRelease });
    if (el.getBoundingClientRect().top < innerHeight * 2.5) checkRelease();
  });
})();
