/* SentFinder site core: smooth scroll, ScrollTrigger wiring, shared behaviours, section registry.
   Sections call SF.register("id", (ctx) => { ... }) and get { gsap, ScrollTrigger, SplitText, reduced, lenis, el, isMobile }. */
(() => {
  const root = document.documentElement;
  root.classList.add("sf-js");
  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const isMobile = matchMedia("(max-width: 760px)").matches;
  const queue = [];

  const REPO = "https://github.com/huy100408/SentFinder";
  const LATEST = `${REPO}/releases/latest/download`;
  const SF = (window.SF = {
    reduced, isMobile,
    links: {
      repo: REPO,
      releases: `${REPO}/releases`,
      dmg: `${LATEST}/SentFinder-macos-universal.dmg`,
      exe: `${LATEST}/SentFinder-windows-x64-setup.exe`,
      cliMacArm: `${LATEST}/sentfinder-macos-arm64`,
      cliMacX64: `${LATEST}/sentfinder-macos-x64`,
      cliWin: `${LATEST}/sentfinder-windows-x64.exe`,
      installMac: "curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-macos.sh | bash",
      installWin: "irm https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-windows.ps1 | iex",
      uninstallMac: "curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/uninstall-macos.sh | bash",
      uninstallWin: "irm https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/uninstall-windows.ps1 | iex",
    },
    os: /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent) ? "mac" : /Win/.test(navigator.platform || navigator.userAgent) ? "win" : "other",
    register(id, fn) { queue.push({ id, fn }); },
    lenis: null,
  });

  // [data-href="dmg"] etc. → real links (single source of truth for URLs)
  const wireLinks = () => {
    document.querySelectorAll("[data-href]").forEach((a) => { const u = SF.links[a.dataset.href]; if (u) a.setAttribute("href", u); });
    document.querySelectorAll("[data-text]").forEach((n) => { const u = SF.links[n.dataset.text]; if (u) n.textContent = u; });
    document.querySelectorAll("[data-copy-key]").forEach((n) => { const u = SF.links[n.dataset.copyKey]; if (u) n.dataset.copy = u; });
  };

  // copy buttons: any .sf-copy inside an element with data-copy
  document.addEventListener("click", async (e) => {
    const btn = e.target.closest(".sf-copy");
    if (!btn) return;
    const text = btn.closest("[data-copy]")?.dataset.copy;
    if (!text) return;
    try { await navigator.clipboard.writeText(text); } catch {
      const ta = Object.assign(document.createElement("textarea"), { value: text }); document.body.append(ta); ta.select(); document.execCommand("copy"); ta.remove();
    }
    const label = btn.textContent; btn.dataset.copied = ""; btn.textContent = "Copied ✓";
    setTimeout(() => { delete btn.dataset.copied; btn.textContent = label; }, 1600);
  });

  const boot = () => {
    wireLinks();
    const { gsap, ScrollTrigger, SplitText } = window;
    if (!gsap || !ScrollTrigger) { root.classList.remove("sf-js"); console.error("GSAP failed to load"); return; }
    gsap.registerPlugin(ScrollTrigger, ...(SplitText ? [SplitText] : []));

    if (!reduced && window.Lenis) {
      const lenis = new Lenis({ lerp: 0.1, wheelMultiplier: 1, smoothWheel: true });
      SF.lenis = lenis;
      lenis.on("scroll", ScrollTrigger.update);
      gsap.ticker.add((t) => lenis.raf(t * 1000));
      gsap.ticker.lagSmoothing(0);
      // in-page anchors go through Lenis
      document.addEventListener("click", (e) => {
        const a = e.target.closest('a[href^="#"]');
        if (!a || a.getAttribute("href").length < 2) return;
        const target = document.querySelector(a.getAttribute("href"));
        if (!target) return;
        e.preventDefault(); lenis.scrollTo(target, { offset: 0, duration: 1.6 });
      });
    }

    // top progress bar
    const bar = document.querySelector(".sf-progress");
    if (bar) gsap.to(bar, { scaleX: 1, ease: "none", scrollTrigger: { start: 0, end: "max", scrub: 0.3 } });

    // generic reveals
    if (reduced) gsap.set("[data-reveal]", { opacity: 1 });
    else ScrollTrigger.batch("[data-reveal]", {
      start: "top 88%", once: true,
      onEnter: (els) => gsap.fromTo(els, { opacity: 0, y: 40, filter: "blur(6px)" }, { opacity: 1, y: 0, filter: "blur(0px)", duration: 1.1, ease: "expo.out", stagger: 0.09, clearProps: "filter" }),
    });

    // [data-parallax="0.2"]: drifts against the scroll
    if (!reduced) document.querySelectorAll("[data-parallax]").forEach((n) => {
      const k = parseFloat(n.dataset.parallax) || 0.15;
      gsap.fromTo(n, { yPercent: -k * 50 }, { yPercent: k * 50, ease: "none", scrollTrigger: { trigger: n, start: "top bottom", end: "bottom top", scrub: true } });
    });

    // [data-magnetic]: buttons lean toward the pointer
    if (!reduced && matchMedia("(hover: hover)").matches) document.querySelectorAll("[data-magnetic]").forEach((n) => {
      const xTo = gsap.quickTo(n, "x", { duration: 0.6, ease: "elastic.out(1, 0.4)" }), yTo = gsap.quickTo(n, "y", { duration: 0.6, ease: "elastic.out(1, 0.4)" });
      n.addEventListener("pointermove", (e) => { const r = n.getBoundingClientRect(); xTo((e.clientX - r.left - r.width / 2) * 0.3); yTo((e.clientY - r.top - r.height / 2) * 0.35); });
      n.addEventListener("pointerleave", () => { xTo(0); yTo(0); });
    });

    for (const { id, fn } of queue) {
      try { fn({ gsap, ScrollTrigger, SplitText, reduced, isMobile, lenis: SF.lenis, el: document.getElementById(id) }); }
      catch (err) { console.error(`[section ${id}]`, err); }
    }
    ScrollTrigger.refresh();
    window.__siteReady = true;
  };

  const start = () => (document.fonts?.ready ?? Promise.resolve()).then(boot);
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", start); else start();
  window.addEventListener("load", () => window.ScrollTrigger?.refresh());
})();
