/* SentFinder site core: smooth scroll, ScrollTrigger wiring, shared behaviours, section registry.
   Sections call SF.register("id", (ctx) => { ... }) and get { gsap, ScrollTrigger, SplitText, reduced, lenis, el, isMobile }. */
(() => {
  const root = document.documentElement;
  root.classList.add("sf-js");
  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const isMobile = matchMedia("(max-width: 760px)").matches;
  const queue = [];

  const REPO = "https://github.com/huy100408/SentFinder";

  const SF = (window.SF = {
    reduced, isMobile,
    links: {
      repo: REPO,
      releases: `${REPO}/releases`,
      installMac: "curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-macos.sh | bash",
      installWin: "irm https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/install-windows.ps1 | iex",
      uninstallMac: "curl -fsSL https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/uninstall-macos.sh | bash",
      uninstallWin: "irm https://raw.githubusercontent.com/huy100408/SentFinder/main/scripts/uninstall-windows.ps1 | iex",
    },
    os: /iPhone|iPad|iPod/.test(navigator.platform || navigator.userAgent) ? "ios" : /Mac/.test(navigator.platform || navigator.userAgent) ? "mac" : /Win/.test(navigator.platform || navigator.userAgent) ? "win" : "other",
    register(id, fn) { queue.push({ id, fn }); },
    lenis: null,
  });

  // [data-href="repo"] etc. → real links (asset links are wired only after the release check)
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
        const target = document.getElementById(a.hash.slice(1));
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

;
/* hero: nav, SplitText intro, live P2P canvas, pinned product rise, marquee */
(() => {
  SF.register("hero", ({ gsap, ScrollTrigger, SplitText, reduced, el }) => {
    if (!el) return;
    const q = (s, r = el) => r.querySelector(s);
    const qa = (s, r = el) => [...r.querySelectorAll(s)];
    const lerp = (a, b, t) => a + (b - a) * t;
    const smooth = (a, b, x) => { const t = Math.min(1, Math.max(0, (x - a) / (b - a))); return t * t * (3 - 2 * t); };

    const nav = q(".hero-nav"), bar = q(".hero-nav__bar");
    const stage = q(".hero-stage"), copy = q(".hero-copy"), title = q(".hero-title");
    const net = q(".hero-net"), canvas = q(".hero-net__canvas");
    const shotwrap = q(".hero-shotwrap"), shot = q(".hero-shot"), sheen = q(".hero-shot__sheen");
    const hint = q(".hero-scroll"), marquee = q(".hero-marquee"), track = q(".hero-marquee__track");
    const mascotEl = q("[data-mascot]"), mascotFollow = q(".hero-mascot__follow"), mascotImg = q(".hero-mascot__img"), mascotShadow = q(".hero-mascot__shadow");
    const stackMQ = matchMedia("(max-width: 760px), (prefers-reduced-motion: reduce)");
    const canHover = matchMedia("(hover: hover)").matches;

    /* ------------------------------------------------------------------ nav */
    const links = qa(".hero-nav__links a");
    let navHidden = false;
    const showNav = () => { if (!navHidden) return; navHidden = false; gsap.to(nav, { yPercent: 0, duration: 0.6, ease: "power3.out", overwrite: true }); };
    const hideNav = () => { if (navHidden) return; navHidden = true; gsap.to(nav, { yPercent: -140, duration: 0.5, ease: "power3.out", overwrite: true }); };
    ScrollTrigger.create({
      start: 0, end: "max",
      onUpdate: (self) => {
        const y = self.scroll();
        nav.classList.toggle("is-scrolled", y > 40);
        if (y > 260 && self.direction === 1) hideNav(); else if (self.direction === -1 || y <= 260) showNav();
      },
    });
    nav.addEventListener("focusin", showNav);
    links.forEach((a) => {
      const t = document.querySelector(a.getAttribute("href"));
      if (t) ScrollTrigger.create({ trigger: t, start: "top 55%", end: "bottom 55%", onToggle: (s) => a.classList.toggle("is-active", s.isActive) });
    });

    /* ------------------------------------------------------- P2P network */
    const PAD = 90;   // canvas bleeds past the net box so glows never get a hard edge
    const KEYS = ["mba", "spc", "bs"];
    const LAYOUT = {
      wide: { mba: [0.63, 0.19], spc: [0.9, 0.36], bs: [0.69, 0.85], mascot: [0.795, 0.6], bt: 0.5 },
      stack: { mba: [0.2, 0.1], spc: [0.82, 0.36], bs: [0.26, 0.88], mascot: [0.6, 0.6], bt: 0.64 },
    };
    const DEPTH = { mba: 10, spc: 16, bs: 8 };
    const LINKS = [
      { a: "mba", b: "spc", relay: false, bow: 0.055 },
      { a: "spc", b: "bs", relay: false, bow: 0.05 },
      { a: "bs", b: "mba", relay: true, bow: 0.055 },
    ].map((l, i) => ({ ...l, i, draw: 0, next: 0.5 + i * 0.35, ax: 0, ay: 0, bx: 0, by: 0, cx: 0, cy: 0 }));

    const setters = {};
    const place = (node, key) => {
      gsap.set(node, { xPercent: -50, yPercent: -50 });
      setters[key] = { x: gsap.quickSetter(node, "x", "px"), y: gsap.quickSetter(node, "y", "px") };
    };
    KEYS.forEach((k) => place(q(`[data-node="${k}"]`), k));
    place(q('[data-badge="direct"]'), "badgeDirect");
    place(q('[data-badge="relay"]'), "badgeRelay");
    place(mascotEl, "mascot");
    const badgeFor = { 0: "badgeDirect", 2: "badgeRelay" };

    const S = { conv: 0 };               // 0 = nodes at home, 1 = converged into the screenshot
    const ptr = { x: 0, y: 0 };
    const ctx = canvas.getContext("2d");
    let W = 0, H = 0, dpr = 1, visible = true, running = false, clock = 0;
    const packets = [], pulses = [];
    const pos = { mba: { x: 0, y: 0 }, spc: { x: 0, y: 0 }, bs: { x: 0, y: 0 } };

    const bez = (l, t, out) => {
      const u = 1 - t;
      out.x = u * u * l.ax + 2 * u * t * l.cx + t * t * l.bx;
      out.y = u * u * l.ay + 2 * u * t * l.cy + t * t * l.by;
      return out;
    };
    const tmp = { x: 0, y: 0 }, tmp2 = { x: 0, y: 0 };

    function layoutNodes(time) {
      const lay = stackMQ.matches ? LAYOUT.stack : LAYOUT.wide;
      const conv = S.conv, still = reduced;
      let gx = 0, gy = 0;
      KEYS.forEach((k, i) => {
        const b = lay[k];
        const sx = still ? 0 : Math.sin(time * 0.7 + i * 2.1) * 6 + ptr.x * DEPTH[k];
        const sy = still ? 0 : Math.cos(time * 0.55 + i * 1.7) * 6 + ptr.y * DEPTH[k] * 0.7;
        const px = b[0] * W + sx, py = b[1] * H + sy;
        const p = pos[k];
        p.x = px + (W / 2 - px) * conv; p.y = py + (H / 2 - py) * conv;
        setters[k].x(p.x); setters[k].y(p.y);
        gx += p.x; gy += p.y;
      });
      gx /= 3; gy /= 3;
      LINKS.forEach((l) => {
        const A = pos[l.a], B = pos[l.b];
        l.ax = A.x; l.ay = A.y; l.bx = B.x; l.by = B.y;
        const mx = (A.x + B.x) / 2, my = (A.y + B.y) / 2, dx = B.x - A.x, dy = B.y - A.y, len = Math.hypot(dx, dy) || 1;
        let nx = -dy / len, ny = dx / len;
        if (nx * (mx - gx) + ny * (my - gy) < 0) { nx = -nx; ny = -ny; }   // bow outwards from the centroid
        l.cx = mx + nx * len * l.bow * 2; l.cy = my + ny * len * l.bow * 2;
        if (badgeFor[l.i]) { bez(l, l.i === 0 ? lay.bt : 0.5, tmp); setters[badgeFor[l.i]].x(tmp.x); setters[badgeFor[l.i]].y(tmp.y); }
      });
      setters.mascot.x(lay.mascot[0] * W); setters.mascot.y(lay.mascot[1] * H);
    }

    function drawFrame(dt) {
      ctx.setTransform(dpr, 0, 0, dpr, PAD * dpr, PAD * dpr);
      ctx.clearRect(-PAD, -PAD, W + 2 * PAD, H + 2 * PAD);
      const conv = S.conv;
      const alpha = 1 - smooth(0.78, 1, conv);
      if (alpha <= 0.01) return;
      ctx.globalAlpha = alpha;
      ctx.lineCap = "round";

      // node halos
      KEYS.forEach((k) => {
        const p = pos[k], g = ctx.createRadialGradient(p.x, p.y, 0, p.x, p.y, 96);
        g.addColorStop(0, "rgba(90,200,250,0.30)"); g.addColorStop(1, "rgba(90,200,250,0)");
        ctx.fillStyle = g; ctx.fillRect(p.x - 96, p.y - 96, 192, 192);
      });

      // links
      LINKS.forEach((l) => {
        if (l.draw <= 0.001) return;
        const n = Math.max(3, Math.ceil(44 * l.draw));
        const path = () => { ctx.beginPath(); for (let s = 0; s <= n; s++) { bez(l, (l.draw * s) / n, tmp); s ? ctx.lineTo(tmp.x, tmp.y) : ctx.moveTo(tmp.x, tmp.y); } };
        if (l.relay) {
          ctx.setLineDash([2, 9]); ctx.lineDashOffset = -clock * 14;
          ctx.strokeStyle = "rgba(91,107,130,0.65)"; ctx.lineWidth = 2.2; path(); ctx.stroke();
          ctx.setLineDash([]);
        } else {
          const g = ctx.createLinearGradient(l.ax, l.ay, l.bx, l.by);
          g.addColorStop(0, "rgba(10,132,255,0.7)"); g.addColorStop(1, "rgba(90,200,250,0.7)");
          ctx.strokeStyle = "rgba(10,132,255,0.10)"; ctx.lineWidth = 9; path(); ctx.stroke();
          ctx.strokeStyle = g; ctx.lineWidth = 2; path(); ctx.stroke();
        }
      });

      if (!reduced) {
        // spawn packets
        LINKS.forEach((l) => {
          l.next -= dt;
          if (l.next <= 0 && l.draw >= 0.98 && conv < 0.25 && packets.length < 14) {
            const dir = Math.random() < 0.5 ? 1 : -1;
            packets.push({ l, t: dir > 0 ? 0 : 1, dir, v: (l.relay ? 0.2 : 0.4) + Math.random() * 0.14, r: l.relay ? 0.8 : 1 });
            l.next = (0.7 + Math.random() * 1.1) * (l.relay ? 1.9 : 1);
          }
        });
        // move + draw packets
        for (let i = packets.length - 1; i >= 0; i--) {
          const p = packets[i];
          p.t += p.dir * p.v * dt;
          if (p.t > 1 || p.t < 0) { pulses.push({ k: p.dir > 0 ? p.l.b : p.l.a, age: 0 }); packets.splice(i, 1); continue; }
          const rgb = p.l.relay ? "91,107,130" : "10,132,255";
          for (let s = 7; s >= 1; s--) {
            const tt = p.t - p.dir * s * 0.016;
            if (tt < 0 || tt > 1) continue;
            bez(p.l, tt, tmp2);
            ctx.fillStyle = `rgba(${rgb},${0.42 * (1 - s / 8)})`;
            ctx.beginPath(); ctx.arc(tmp2.x, tmp2.y, 3.4 * p.r * (1 - s / 10), 0, 6.2832); ctx.fill();
          }
          bez(p.l, p.t, tmp2);
          const g = ctx.createRadialGradient(tmp2.x, tmp2.y, 0, tmp2.x, tmp2.y, 17 * p.r);
          g.addColorStop(0, `rgba(${rgb},0.6)`); g.addColorStop(1, `rgba(${rgb},0)`);
          ctx.fillStyle = g; ctx.beginPath(); ctx.arc(tmp2.x, tmp2.y, 17 * p.r, 0, 6.2832); ctx.fill();
          ctx.fillStyle = "#fff"; ctx.beginPath(); ctx.arc(tmp2.x, tmp2.y, 3 * p.r, 0, 6.2832); ctx.fill();
          ctx.strokeStyle = `rgba(${rgb},0.95)`; ctx.lineWidth = 1.6; ctx.stroke();
        }
        // arrival pulses
        for (let i = pulses.length - 1; i >= 0; i--) {
          const u = pulses[i]; u.age += dt * 1.5;
          if (u.age >= 1) { pulses.splice(i, 1); continue; }
          const p = pos[u.k];
          ctx.strokeStyle = `rgba(10,132,255,${0.4 * (1 - u.age)})`; ctx.lineWidth = 2;
          ctx.beginPath(); ctx.arc(p.x, p.y, 26 + u.age * 40, 0, 6.2832); ctx.stroke();
        }
      }
      ctx.globalAlpha = 1;
    }

    function resize() {
      W = net.clientWidth; H = net.clientHeight;
      dpr = Math.min(window.devicePixelRatio || 1, 2);
      canvas.width = Math.round((W + 2 * PAD) * dpr); canvas.height = Math.round((H + 2 * PAD) * dpr);
      canvas.style.cssText = `left:${-PAD}px;top:${-PAD}px;width:${W + 2 * PAD}px;height:${H + 2 * PAD}px`;
      if (!running) renderOnce();
    }
    function renderOnce() { layoutNodes(0); drawFrame(0); }
    new ResizeObserver(resize).observe(net);
    resize();

    if (reduced) {
      LINKS.forEach((l) => (l.draw = 1));
      renderOnce();
      document.fonts?.ready.then(renderOnce);
      stackMQ.addEventListener?.("change", renderOnce);
    } else {
      running = true;
      gsap.ticker.add((_, deltaMs) => {
        if (!visible || document.hidden) return;
        const dt = Math.min(deltaMs / 1000, 0.05);
        clock += dt;
        layoutNodes(clock);
        drawFrame(dt);
      });
    }
    // pause everything heavy when the stage is offscreen
    const idle = [];
    new IntersectionObserver(([e]) => { visible = e.isIntersecting; idle.forEach((t) => t.paused(!visible)); }, { rootMargin: "80px" }).observe(stage);

    /* ---------------------------------------------------------- intro */
    if (!reduced) {
      const lines = qa(".hero-line");
      const split = SplitText.create(lines, { type: "lines,chars", mask: "lines", charsClass: "hero-ch" });
      gsap.set(title, { visibility: "visible" });
      gsap.set(split.chars, { yPercent: 118, rotate: 5 });
      const rise = { opacity: 0, y: 26, filter: "blur(8px)" }, riseTo = { opacity: 1, y: 0, filter: "blur(0px)", duration: 1.1, ease: "expo.out", clearProps: "filter" };

      const tl = gsap.timeline({ delay: 0.15, defaults: { ease: "expo.out" } });
      tl.fromTo(bar, { opacity: 0, y: -22 }, { opacity: 1, y: 0, duration: 1, clearProps: "transform" }, 0)
        .fromTo(q(".hero-eyebrow"), rise, riseTo, 0.15)
        .to(split.chars, { yPercent: 0, rotate: 0, duration: 1.25, stagger: 0.024 }, 0.28)
        .fromTo(q(".hero-lead"), rise, riseTo, 1.0)
        .fromTo(q(".hero-ctas"), rise, riseTo, 1.15)
        .fromTo(q(".hero-mascot__pop"), { opacity: 0, scale: 0, rotate: -14, transformOrigin: "50% 100%" }, { opacity: 1, scale: 1, rotate: 0, duration: 1.8, ease: "elastic.out(1, 0.55)" }, 0.6)
        .fromTo(qa(".hero-node__card"), { opacity: 0, scale: 0.55 }, { opacity: 1, scale: 1, duration: 0.9, ease: "back.out(2)", stagger: 0.16 }, 0.9)
        .fromTo(qa(".hero-badge__in"), { opacity: 0, y: 8, scale: 0.9 }, { opacity: 1, y: 0, scale: 1, duration: 0.8, stagger: 0.3 }, 2.1);
      LINKS.forEach((l) => tl.to(l, { draw: 1, duration: 1.5, ease: "power2.inOut" }, 0.9 + l.i * 0.3));

      // idle life: float + blink-squash + pointer follow
      const floatT = gsap.to(mascotImg, { y: -14, duration: 2.3, ease: "sine.inOut", yoyo: true, repeat: -1 });
      const shadowT = gsap.to(mascotShadow, { scaleX: 0.84, opacity: 0.7, duration: 2.3, ease: "sine.inOut", yoyo: true, repeat: -1 });
      const blink = () => {
        gsap.timeline({ delay: 2.6 + Math.random() * 2.6, onComplete: blink })
          .to(mascotImg, { scaleY: 0.93, scaleX: 1.04, duration: 0.1, ease: "power2.in" })
          .to(mascotImg, { scaleY: 1, scaleX: 1, duration: 0.9, ease: "elastic.out(1.1, 0.35)" });
      };
      tl.call(blink, null, 2.4);
      const blobs = qa(".hero-blob").map((b, i) => gsap.to(b, { x: (i % 2 ? -1 : 1) * 60, y: (i === 1 ? 1 : -1) * 40, scale: 1.1, duration: 11 + i * 3, ease: "sine.inOut", yoyo: true, repeat: -1 }));
      idle.push(floatT, shadowT, ...blobs);

      if (canHover) {
        const fx = gsap.quickTo(mascotFollow, "x", { duration: 0.9, ease: "power3.out" }), fy = gsap.quickTo(mascotFollow, "y", { duration: 0.9, ease: "power3.out" });
        const fr = gsap.quickTo(mascotFollow, "rotation", { duration: 1.1, ease: "power3.out" });
        const px = gsap.quickTo(ptr, "x", { duration: 1.4, ease: "power3.out" }), py = gsap.quickTo(ptr, "y", { duration: 1.4, ease: "power3.out" });
        stage.addEventListener("pointermove", (e) => {
          const nx = (e.clientX / innerWidth - 0.5) * 2, ny = (e.clientY / innerHeight - 0.5) * 2;
          fx(nx * 16); fy(ny * 10); fr(nx * 5); px(nx); py(ny);
        });
        stage.addEventListener("pointerleave", () => { fx(0); fy(0); fr(0); px(0); py(0); });
      }

      // marquee: endless, speeds up with scroll velocity
      const mq = gsap.to(track, { xPercent: -50, duration: 48, ease: "none", repeat: -1 });
      let boost = 0;
      ScrollTrigger.create({ trigger: marquee, start: "top bottom", end: "bottom top", onUpdate: (s) => { boost = Math.min(Math.abs(s.getVelocity()) / 260, 7); } });
      gsap.ticker.add(() => { boost *= 0.93; mq.timeScale(1 + boost); });
      new IntersectionObserver(([e]) => mq.paused(!e.isIntersecting)).observe(marquee);
    }

    /* ------------------------------------------------ scroll scenes */
    const mm = gsap.matchMedia();

    // desktop: pinned transition (headline recedes, product rises in 3D, network converges into it)
    mm.add("(min-width: 761px) and (prefers-reduced-motion: no-preference)", () => {
      gsap.set(shot, { opacity: 1, transformOrigin: "50% 0%" });
      const navH = () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue("--nav-h")) || 68;
      const startY = () => { const h = stage.offsetHeight, top0 = navH() + 8 + (h - navH() - 36 - shot.offsetHeight) / 2; return h - top0 + 40; };
      const tl = gsap.timeline({
        defaults: { ease: "none" },
        scrollTrigger: { trigger: stage, start: "top top", end: () => "+=" + Math.round(innerHeight * 1.7), pin: true, scrub: 0.6, anticipatePin: 1, invalidateOnRefresh: true },
      });
      tl.fromTo(copy, { scale: 1, opacity: 1, y: 0, filter: "blur(0px)" }, { scale: 0.82, opacity: 0, y: -70, filter: "blur(14px)", ease: "power2.in", duration: 3.4 }, 0)
        .set(copy, { pointerEvents: "none" }, 2.4)
        .set(copy, { visibility: "hidden" }, 3.4)
        .fromTo(mascotEl, { scale: 1, opacity: 1 }, { scale: 0.62, opacity: 0, ease: "power2.in", duration: 3 }, 0)
        .fromTo(hint, { opacity: 1 }, { opacity: 0, duration: 0.7 }, 0)
        .fromTo(qa(".hero-badge"), { opacity: 1 }, { opacity: 0, duration: 1.6 }, 0.4)
        .fromTo(shot, { y: startY, rotationX: 32, scale: 0.7 }, { y: 0, rotationX: 0, scale: 1, ease: "power2.inOut", duration: 6.4 }, 0.8)
        .fromTo(sheen, { xPercent: 0 }, { xPercent: 260, ease: "power1.inOut", duration: 3.2 }, 4.6)
        .to(S, { conv: 1, ease: "power2.inOut", duration: 3.8 }, 3)
        .fromTo(qa(".hero-node"), { opacity: 1 }, { opacity: 0, duration: 1.6 }, 5.4)
        .fromTo(q(".hero-dots"), { opacity: 0.55 }, { opacity: 0, duration: 4 }, 1)
        .fromTo(q(".hero-blob--a"), { yPercent: 0 }, { yPercent: 25, duration: 8 }, 0)
        .fromTo(q(".hero-blob--c"), { yPercent: 0 }, { yPercent: -35, duration: 8 }, 0)
        .to({}, { duration: 1.2 }, 7.8);   // short hold on the finished state
      return () => { S.conv = 0; gsap.set([copy, mascotEl, hint, shot, sheen, ...qa(".hero-badge"), ...qa(".hero-node")], { clearProps: "transform,opacity,filter,visibility,pointerEvents" }); };
    });

    // mobile: no pin, the product tilts in once as it enters the viewport
    mm.add("(max-width: 760px) and (prefers-reduced-motion: no-preference)", () => {
      gsap.set(shot, { opacity: 0 });
      gsap.fromTo(shot, { opacity: 0, rotationX: 22, y: 70, scale: 0.92, transformOrigin: "50% 100%" },
        { opacity: 1, rotationX: 0, y: 0, scale: 1, duration: 1.5, ease: "expo.out", scrollTrigger: { trigger: shotwrap, start: "top 90%", once: true } });
      gsap.fromTo(sheen, { xPercent: 0 }, { xPercent: 260, duration: 1.8, ease: "power2.inOut", delay: 0.5, scrollTrigger: { trigger: shotwrap, start: "top 90%", once: true } });
    });
  });
})();

;
/* features: scroll-scrubbed headline + pinned 8-step product story (desktop) / inline reveals (mobile). */
(() => {
  SF.register("features", ({ gsap, ScrollTrigger, SplitText, reduced, el }) => {
    if (!el) return;
    const $ = (s, r = el) => r.querySelector(s);
    const $$ = (s, r = el) => [...r.querySelectorAll(s)];

    // ---- 1. Headline: words light up as you scroll (all breakpoints) ----
    const title = $("[data-features-title]");
    if (title && !reduced && SplitText) {
      const split = SplitText.create(title, { type: "words", wordsClass: "features-w" });
      gsap.fromTo(split.words, { opacity: 0.12, yPercent: 30 }, {
        opacity: 1, yPercent: 0, ease: "none", stagger: 0.12,
        scrollTrigger: { trigger: title, start: "top 88%", end: "bottom 52%", scrub: 0.6 },
      });
    }
    if (reduced) return; // static list: everything already visible

    const mm = gsap.matchMedia();

    // ---- 2. Mobile: no pin, each step reveals with its screenshot inline ----
    mm.add("(max-width: 760px)", () => {
      $$(".features-step").forEach((step) => {
        const copy = $(".features-copy", step), num = $(".features-num", step), fig = $(".sf-window", step);
        const st = { trigger: step, start: "top 82%", once: true };
        gsap.from([num, copy], { opacity: 0, y: 28, duration: 0.8, ease: "expo.out", stagger: 0.08, scrollTrigger: st });
        gsap.from(fig, { opacity: 0, y: 44, clipPath: "inset(0 0 100% 0 round 14px)", duration: 1.1, ease: "expo.out", clearProps: "clipPath", scrollTrigger: { ...st, start: "top 70%" } });
      });
    });

    // ---- 3. Desktop: pinned story ----
    mm.add("(min-width: 761px)", () => {
      const story = $("[data-features-story]");
      const steps = $$(".features-step");
      const layers = $$(".features-layer");
      const zoom = $("[data-features-zoom]"), tilt = $("[data-features-tilt]");
      const fill = $("[data-features-fill]"), winTitle = $("[data-features-wintitle]"), counter = $("[data-features-n]");
      const chips = Object.fromEntries($$(".features-chip").map((c) => [c.dataset.chip, c]));
      const N = steps.length;
      const layerOf = [0, 1, 2, 3, 4, 5, 7, 8]; // step -> base layer (approved = 6, wipes in mid step 6)

      gsap.set(layers.slice(1), { clipPath: "inset(0% 100% 0% 0%)" });
      gsap.set(Object.values(chips), { xPercent: -50, yPercent: -50, opacity: 0, scale: 0.6 });
      gsap.set(zoom, { scale: 1, xPercent: 0, yPercent: 0 });
      gsap.set(tilt, { rotationY: -6, rotationX: 3, transformPerspective: 1700 });
      gsap.set(fill, { scaleY: 0 });

      const tl = gsap.timeline({ defaults: { ease: "none" } });
      tl.to(fill, { scaleY: 1, duration: N }, 0);
      // gentle scroll-linked 3D tilt, drifting side to side
      [[4, -1.5, 0, 3], [-3.5, 1.5, 3, 2.5], [5, -2, 5.5, 2.5]].forEach(([ry, rx, at, d]) =>
        tl.to(tilt, { rotationY: ry, rotationX: rx, duration: d, ease: "sine.inOut" }, at));

      const wipe = (layer, at, d = 0.24) =>
        tl.to(layer, { clipPath: "inset(0% 0% 0% 0%)", duration: d, ease: "power2.inOut" }, at);
      const chipIn = (c, at, d = 0.14) => tl.to(c, { opacity: 1, scale: 1, duration: d, ease: "back.out(2)" }, at);
      const chipOut = (c, at) => tl.to(c, { opacity: 0, scale: 0.8, duration: 0.1 }, at);

      steps.forEach((step, i) => {
        if (i > 0) wipe(layers[layerOf[i]], i - 0.14);
        const [ox, oy] = step.dataset.origin.split(" ").map(Number);
        tl.to(zoom, { scale: 1.12, xPercent: -(ox - 50) * 0.12, yPercent: -(oy - 50) * 0.12, duration: 0.58, ease: "sine.inOut" }, i + 0.1);
        if (i < N - 1) tl.to(zoom, { scale: 1, xPercent: 0, yPercent: 0, duration: 0.2, ease: "sine.inOut" }, i + 0.8);
        if (i === 5) {
          chipIn(chips["5"], i + 0.16); chipOut(chips["5"], i + 0.5);
          wipe(layers[6], i + 0.54, 0.16);
          chipIn(chips["5b"], i + 0.7); chipOut(chips["5b"], i + 0.86);
        } else {
          chipIn(chips[i], i + 0.2);
          if (i < N - 1) chipOut(chips[i], i + 0.84);
        }
      });
      tl.set({}, {}, N); // exact duration

      let current = -1;
      const setStep = (idx) => {
        if (idx === current) return;
        current = idx;
        steps.forEach((s, k) => s.classList.toggle("is-active", k === idx));
        counter.textContent = String(idx + 1).padStart(2, "0");
        gsap.killTweensOf(winTitle);
        gsap.fromTo(winTitle, { opacity: 0, y: 6 }, { opacity: 1, y: 0, duration: 0.45, ease: "expo.out", onStart: () => { winTitle.textContent = steps[idx].dataset.title; } });
      };
      setStep(0);

      ScrollTrigger.create({
        trigger: story, start: "top top",
        end: () => "+=" + Math.round(window.innerHeight * 0.9 * N),
        pin: true, anticipatePin: 1, invalidateOnRefresh: true, scrub: 0.7, animation: tl,
        onUpdate: (self) => setStep(Math.min(N - 1, Math.floor(self.progress * N + 0.14))),
      });
    });
  });
})();

;
/* Finite, scroll-triggered illustrative motion; all content works without animation. */
(() => {
  SF.register("v030", ({ gsap, ScrollTrigger, reduced, el }) => {
    if (!el) return;
    const toggle = el.querySelector("[data-queue-toggle]");
    if (toggle) toggle.addEventListener("click", () => {
      const paused = toggle.getAttribute("aria-pressed") !== "true";
      toggle.setAttribute("aria-pressed", String(paused));
      toggle.textContent = paused ? "Resume queue demo" : "Pause queue demo";
      el.querySelector("#v030-queue").classList.toggle("is-paused", paused);
      el.querySelector("[data-queue-status]").textContent = paused ? "Demo queue paused · sync continues" : "Demo queue running";
    });
    if (reduced) return;
    el.querySelectorAll("[data-scene]").forEach(scene => {
      const tl = gsap.timeline({ paused: true, defaults: { duration: .65, ease: "power2.out" } });
      scene.querySelectorAll("[data-cue]").forEach((cue, i) => {
        const type = cue.dataset.cue;
        const from = type === "bar" ? {scaleY: 0} : type === "fill" || type === "line" ? {scaleX: 0} : type === "wave" ? {scaleY:.2} : type === "turn" ? {rotation:-180,opacity:0} : {opacity:0, x: type === "transfer" ? -35 : 0, y: type === "transfer" ? 0 : 12};
        tl.from(cue, {...from, duration: type === "fill" ? 1.8 : .65}, i * .16);
      });
      ScrollTrigger.create({ trigger:scene, start:"top 88%", once:true, onEnter:() => tl.play() });
      scene.closest("article").addEventListener("pointerenter", () => { if (!tl.isActive()) tl.restart(); });
    });
  });
})();

;
/* Finite, scroll-triggered illustrative motion; all content works without animation. */
(() => {
  SF.register("v050", ({ gsap, ScrollTrigger, reduced, el }) => {
    if (!el) return;
    if (reduced) return;
    el.querySelectorAll("[data-scene]").forEach(scene => {
      const tl = gsap.timeline({ paused: true, defaults: { duration: .65, ease: "power2.out" } });
      scene.querySelectorAll("[data-cue]").forEach((cue, i) => {
        const type = cue.dataset.cue;
        const from = type === "bar" ? {scaleY: 0} : type === "fill" || type === "line" ? {scaleX: 0} : type === "wave" ? {scaleY:.2} : type === "turn" ? {rotation:-180,opacity:0} : {opacity:0, x: type === "transfer" ? -35 : 0, y: type === "transfer" ? 0 : 12};
        tl.from(cue, {...from, duration: type === "fill" ? 1.8 : .65}, i * .16);
      });
      ScrollTrigger.create({ trigger:scene, start:"top 88%", once:true, onEnter:() => tl.play() });
      scene.closest("article").addEventListener("pointerenter", () => { if (!tl.isActive()) tl.restart(); });
    });
  });
})();

;
/* Finite, scroll-triggered illustrative motion; all content works without animation. */
(() => {
  SF.register("v040", ({ gsap, ScrollTrigger, reduced, el }) => {
    if (!el) return;
    const toggle = el.querySelector("[data-queue-toggle]");
    if (toggle) toggle.addEventListener("click", () => {
      const paused = toggle.getAttribute("aria-pressed") !== "true";
      toggle.setAttribute("aria-pressed", String(paused));
      toggle.textContent = paused ? "Resume queue demo" : "Pause queue demo";
      el.querySelector("#v030-queue").classList.toggle("is-paused", paused);
      el.querySelector("[data-queue-status]").textContent = paused ? "Demo queue paused · sync continues" : "Demo queue running";
    });
    if (reduced) return;
    el.querySelectorAll("[data-scene]").forEach(scene => {
      const tl = gsap.timeline({ paused: true, defaults: { duration: .65, ease: "power2.out" } });
      scene.querySelectorAll("[data-cue]").forEach((cue, i) => {
        const type = cue.dataset.cue;
        const from = type === "bar" ? {scaleY: 0} : type === "fill" || type === "line" ? {scaleX: 0} : type === "wave" ? {scaleY:.2} : type === "turn" ? {rotation:-180,opacity:0} : {opacity:0, x: type === "transfer" ? -35 : 0, y: type === "transfer" ? 0 : 12};
        tl.from(cue, {...from, duration: type === "fill" ? 1.8 : .65}, i * .16);
      });
      ScrollTrigger.create({ trigger:scene, start:"top 88%", once:true, onEnter:() => tl.play() });
      scene.closest("article").addEventListener("pointerenter", () => { if (!tl.isActive()) tl.restart(); });
    });
  });
})();

;
/* more: tour video (scrubbed scale-in, in-view autoplay, sound toggle) + bento of mini motion graphics */
(() => {
  SF.register("more", ({ gsap, ScrollTrigger, reduced, isMobile, el }) => {
    if (!el) return;
    const $ = (s, r = el) => r.querySelector(s);
    const $$ = (s, r = el) => [...r.querySelectorAll(s)];

    /* ---------------- tour video ---------------- */
    const video = $(".more-tour__video");
    const win = $("[data-tour-win]");
    const btn = $("[data-sound]");
    const label = $("[data-sound-label]");
    let inView = false;
    const play = () => { const p = video.play(); if (p && p.catch) p.catch(() => { if (!video.muted) { video.muted = true; syncBtn(); video.play().catch(() => {}); } }); };

    const syncBtn = () => {
      const on = !video.muted && !video.paused;
      btn.setAttribute("aria-pressed", on ? "true" : "false");
      btn.setAttribute("aria-label", on ? "Mute tour video" : "Play tour with sound");
      label.textContent = on ? "Sound on" : "Play with sound";
    };
    btn.addEventListener("click", () => {
      if (!video.muted && !video.paused) { video.muted = true; } else { video.muted = false; video.currentTime = video.currentTime; play(); }
      syncBtn();
    });
    video.addEventListener("play", syncBtn);
    video.addEventListener("pause", syncBtn);

    new IntersectionObserver((ents) => {
      inView = ents[0].isIntersecting;
      if (inView) { if (!reduced || !video.muted) play(); } else video.pause();
    }, { threshold: 0.35 }).observe(video);
    if (reduced) video.removeAttribute("loop"), video.pause();

    if (!reduced && !isMobile) {
      gsap.fromTo(win,
        { scale: 0.7, borderRadius: 44 },
        { scale: 1, borderRadius: 18, ease: "power2.out", force3D: true,
          scrollTrigger: { trigger: ".more-tour", start: "top 92%", end: "top 22%", scrub: 0.6 } });
    }

    /* ---------------- bento ---------------- */
    if (reduced) {
      buildStatic();
      return;
    }

    const cells = {};
    $$("[data-cell]").forEach((c) => { cells[c.dataset.cell] = c; });
    const mk = (name, build) => {
      const c = cells[name]; if (!c) return null;
      const tl = gsap.timeline({ paused: true, onStart: () => c.classList.add("is-anim"), onComplete: () => c.classList.remove("is-anim") });
      build(tl, c);
      ScrollTrigger.create({ trigger: c, start: "top 82%", once: true, onEnter: () => tl.play() });
      return tl;
    };

    // Quick-drop: keycaps press in sequence, thumbnail flies to the @hermes pill
    mk("drop", (tl, c) => {
      const keys = $$("[data-key]", c), thumb = $("[data-thumb]", c), pill = $("[data-pill]", c);
      keys.forEach((k, i) => {
        tl.fromTo(k, { y: -18, opacity: 0 }, { y: 0, opacity: 1, duration: 0.45, ease: "back.out(2)", clearProps: "transform,opacity" }, i * 0.12);
      });
      keys.forEach((k, i) => {
        tl.call(() => k.classList.add("is-down"), null, 0.8 + i * 0.28);
        tl.call(() => k.classList.remove("is-down"), null, 1.12 + i * 0.28);
      });
      tl.fromTo(thumb, { scale: 0.2, opacity: 0, x: 0 }, { scale: 1, opacity: 1, duration: 0.4, ease: "back.out(2)" }, 1.9);
      tl.to(thumb, { x: () => pill.offsetLeft - thumb.offsetLeft + (pill.offsetWidth - thumb.offsetWidth) / 2, y: -26, rotation: 8, scale: 0.35, duration: 0.7, ease: "power3.in" }, 2.35);
      tl.to(thumb, { opacity: 0, duration: 0.12 }, 3.0);
      tl.call(() => pill.classList.add("is-hit"), null, 3.0);
      tl.call(() => pill.classList.remove("is-hit"), null, 3.5);
      tl.to(thumb, { x: 0, y: 0, rotation: 0, scale: 1, opacity: 1, duration: 0.5, ease: "power3.out", clearProps: "transform" }, 3.6);
    });

    // Rules engine: chip assembles piece by piece
    mk("rules", (tl, c) => {
      tl.from($$("[data-rp]", c), { opacity: 0, y: 22, scale: 0.7, duration: 0.5, stagger: 0.28, ease: "back.out(2.2)", clearProps: "transform,opacity" });
      tl.from($$("[data-opt]", c), { opacity: 0, y: 10, duration: 0.4, stagger: 0.1, ease: "power2.out", clearProps: "transform,opacity" }, "-=0.1");
    });

    // Pipelines: path draws, nodes pop, handoff.md travels
    const pipeCell = cells.pipe;
    if (pipeCell) {
      const path = $("[data-path]", pipeCell), doc = $("[data-doc]", pipeCell), nodes = $$("[data-node]", pipeCell);
      const base = $(".more-pipe__base", pipeCell), L = base.getTotalLength();
      const at = (p) => { const pt = base.getPointAtLength(L * p); return { x: pt.x, y: pt.y - 34 }; };
      const proxy = { p: 0 };
      const place = () => gsap.set(doc, at(proxy.p));
      const travel = () => gsap.timeline()
        .set(proxy, { p: 0 }).call(place)
        .fromTo(doc, { opacity: 0, scale: 0.6 }, { opacity: 1, scale: 1, duration: 0.3, transformOrigin: "50% 50%" })
        .to(proxy, { p: 1, duration: 2.6, ease: "power1.inOut", onUpdate: place }, "<")
        .to(nodes, { scale: 1.1, duration: 0.2, yoyo: true, repeat: 1, stagger: 0.85, transformOrigin: "50% 50%" }, "<0.1");
      let trav = null;
      mk("pipe", (tl) => {
        tl.fromTo(path, { strokeDasharray: 1, strokeDashoffset: 1 }, { strokeDashoffset: 0, duration: 1.4, ease: "power2.inOut" });
        tl.from(nodes, { scale: 0, duration: 0.5, stagger: 0.35, ease: "back.out(2.4)", transformOrigin: "50% 50%" }, 0);
        tl.add(() => { trav = travel(); }, 1.5);
      });
      gsap.set(doc, { ...at(0), opacity: 0 });
      pipeCell.addEventListener("pointerenter", () => { if (trav && !trav.isActive()) trav = travel(); });
    }

    // Autopilot: inbox pings, avatar wakes, replies
    mk("auto", (tl, c) => {
      const dot = $("[data-ping]", c), ring = $("[data-ring]", c), eyes = $$("[data-eye]", c), av = $("[data-avatar]", c), bub = $("[data-bubble]", c);
      tl.from(dot, { scale: 0, duration: 0.4, ease: "back.out(3)" });
      tl.fromTo(ring, { scale: 1, opacity: 0.8 }, { scale: 3.6, opacity: 0, duration: 0.8, repeat: 1, ease: "power2.out" }, 0.5);
      tl.from(av, { opacity: 0.35, y: 8, duration: 0.5, ease: "power2.out", clearProps: "opacity,transform" }, 0.4);
      tl.from(eyes, { scaleY: 0.08, duration: 0.45, ease: "power2.out", clearProps: "transform" }, 1.5);
      tl.from(bub, { scale: 0, opacity: 0, duration: 0.5, ease: "back.out(2)", clearProps: "transform,opacity" }, 2.1);
    });

    // MCP: tool names stream in like a terminal
    mk("mcp", (tl, c) => {
      $$("[data-tool]", c).forEach((li, i) => {
        const full = li.textContent, o = { n: 0 };
        tl.fromTo(li, { opacity: 0 }, { opacity: 1, duration: 0.01 }, i * 0.32);
        tl.to(o, { n: full.length, duration: Math.max(0.3, full.length * 0.022), ease: "none",
          onUpdate: () => { const n = Math.round(o.n); li.textContent = n >= full.length ? full : full.slice(0, n) + "▌"; } }, i * 0.32);
        tl.set(li, { opacity: 1, clearProps: "opacity" }, ">");
      });
    });

    // Join codes: split-flap SF-1234, plus a tiny QR-like grid
    buildQR();
    const joinCell = cells.join;
    if (joinCell) {
      const chars = $$("[data-ch]", joinCell), qr = $$("i", $("[data-qr]", joinCell)), tick = $(".more-ticket", joinCell);
      const target = chars.map((s) => s.textContent), pool = "0123456789ABCDEFGHJKLMNPQRSTUVWXYZ";
      const flip = () => {
        const f = gsap.timeline();
        chars.forEach((s, i) => {
          if (s.classList.contains("more-flap__dash")) return;
          const o = { n: 0 }; let last = -1;
          f.to(o, { n: 1, duration: 0.7 + i * 0.12, ease: "none", onUpdate: () => {
            const step = Math.floor(o.n * (6 + i * 2));
            if (step === last) return; last = step;
            s.textContent = o.n >= 0.999 ? target[i] : pool[Math.floor(Math.random() * pool.length)];
            gsap.fromTo(s, { rotationX: -80 }, { rotationX: 0, duration: 0.14, ease: "power2.out", overwrite: true });
          }, onComplete: () => { s.textContent = target[i]; } }, i * 0.06);
        });
        return f;
      };
      let ft = null;
      mk("join", (tl) => {
        tl.add(() => { ft = flip(); }, 0);
        tl.from(tick, { opacity: 0, scale: 0.7, duration: 0.5, ease: "back.out(2)", clearProps: "transform,opacity" }, 1.4);
        tl.from(qr, { scale: 0, duration: 0.35, ease: "back.out(2)", stagger: { each: 0.008, from: "random" }, clearProps: "transform" }, 1.6);
      });
      joinCell.addEventListener("pointerenter", () => { if (ft && !ft.isActive()) ft = flip(); });
    }

    function buildQR() {
      const q = $("[data-qr]"); if (!q || q.children.length) return;
      const N = 9, finder = (x, y) => (x < 3 && y < 3) || (x > 5 && y < 3) || (x < 3 && y > 5);
      let seed = 7;
      for (let y = 0; y < N; y++) for (let x = 0; x < N; x++) {
        seed = (seed * 1103515245 + 12345) & 0x7fffffff;
        const i = document.createElement("i");
        const on = finder(x, y) ? !((x % 2 === 1 || x === 7) && (y % 2 === 1 || y === 7) && (x === 1 || x === 7) && (y === 1 || y === 7)) : (seed >> 8) % 2 === 0;
        if (!on) i.className = "o";
        q.append(i);
      }
    }
    function buildStatic() { buildQR(); gsap.set(el.querySelector("[data-doc]"), { x: 180, y: 16 }); }
  });
})();

;
/* ===== iphone: phone bubbles pop in, float only while on screen ===== */
(() => {
  SF.register("iphone", ({ gsap, ScrollTrigger, reduced, el }) => {
    if (!el) return;
    ScrollTrigger.create({ trigger: el, start: "top bottom", end: "bottom top", toggleClass: { targets: el, className: "is-live" } });
    if (reduced) return;
    const bubbles = [...el.querySelectorAll("[data-bub]")];
    gsap.set(bubbles, { opacity: 0, y: 14, scale: 0.96 });
    ScrollTrigger.create({ trigger: ".iphone-stage", start: "top 80%", once: true,
      onEnter: () => gsap.to(bubbles, { opacity: 1, y: 0, scale: 1, duration: 0.6, ease: "back.out(1.5)", stagger: 0.45, delay: 0.2, clearProps: "transform" }) });
  });
})();

;
/* ===== whatsnew: keep ScrollTrigger positions right when a release is opened/closed ===== */
(() => {
  SF.register("whatsnew", ({ ScrollTrigger, el }) => {
    if (!el) return;
    el.querySelectorAll("details.wn-rel").forEach((d) => d.addEventListener("toggle", () => ScrollTrigger.refresh()));
    // deep link: /#v0.3.0 opens that release
    const open = () => {
      const note = document.getElementById(location.hash.slice(1));
      if (note?.matches("details.wn-rel") && el.contains(note)) note.open = true;
    };
    open(); addEventListener("hashchange", open);
  });
})();

;
/* ===== why: pinned motion reel (night) ===== */
(() => {
  SF.register("why", ({ gsap, ScrollTrigger, SplitText, el }) => {
    if (!el) return;
    const $ = (s, r = el) => r.querySelector(s);
    const $$ = (s, r = el) => [...r.querySelectorAll(s)];
    const clamp = gsap.utils.clamp, rnd = gsap.utils.random;
    const lerp = (a, b, t) => a + (b - a) * t;
    const sm = (a, b, x) => { const t = clamp(0, 1, (x - a) / (b - a)); return t * t * (3 - 2 * t); };
    const scenes = $$(".why-scene"), titles = $$(".why-title"), panel = $(".why-panel"), pin = $(".why-pin"), stage = $(".why-stage");
    const INK = "rgb(234,242,255)", INK0 = "rgba(234,242,255,0)", SKY = "rgb(90,200,250)", SKY0 = "rgba(90,200,250,0)";

    // generated log lines (illustrative content)
    const LOG = ["read src/sync.rs", "grep -rn 'peer' src/", "edit src/sync.rs", "$ cargo test", "test result: ok", "read src/feed.rs", "thinking: retry on timeout", "edit src/feed.rs", "$ cargo clippy", "git diff --stat", "write .sentfinder/reports/", "read README.md"];
    $(".why-logrows").innerHTML = Array.from({ length: 40 }, (_, i) => `<p><b>09:${String(10 + (i >> 2)).padStart(2, "0")}:${String((i * 17) % 60).padStart(2, "0")}</b>${LOG[(i * 5) % LOG.length]}</p>`).join("");

    /* ---------- a: cloud of dots → direct line ---------- */
    const dotsFx = (() => {
      const cv = $(".why-cv"), c = cv.getContext("2d"), dl = $(".why-dev--l"), dr = $(".why-dev--r");
      const S = { p: 1 }, COL = ["#5AC8FA", "#0A84FF", "#EAF2FF"]; let W = 0, H = 0, pts = [];
      const inCloud = (x, y) => [[-0.5, 0.1, 0.34], [-0.18, -0.12, 0.46], [0.2, -0.02, 0.4], [0.52, 0.12, 0.3]].some(([a, b, r]) => (x - a) ** 2 + (y - b) ** 2 < r * r) || (x > -0.5 && x < 0.52 && y > 0.1 && y < 0.42);
      const draw = () => {
        c.clearRect(0, 0, W, H); const p = S.p, n = pts.length;
        for (let i = 0; i < n; i++) {
          const q = pts[i], a = sm(0.1 + 0.2 * q.d, 0.45 + 0.2 * q.d, p), b = sm(0.5 + 0.2 * q.o, 0.74 + 0.2 * q.o, p);
          const wob = (1 - b) * Math.sin(i * 1.9 + p * 14) * (1 + 3 * a);
          c.globalAlpha = 1 - 0.5 * a * (1 - b); c.fillStyle = COL[q.k];
          c.beginPath(); c.arc(lerp(lerp(q.x, q.sx, a) + wob, q.lx, b), lerp(lerp(q.y, q.sy, a) + wob, q.ly, b), q.r * (1 + 0.15 * b), 0, 6.29); c.fill();
        }
        c.globalAlpha = 1;
      };
      const layout = () => {
        W = cv.clientWidth; H = cv.clientHeight; if (!W || !H) return;
        const dpr = Math.min(devicePixelRatio || 1, 2); cv.width = W * dpr; cv.height = H * dpr; c.setTransform(dpr, 0, 0, dpr, 0, 0);
        const u = Math.min(W * 0.26, H * 0.5), st = Math.max(8, u / 15) / u, base = [];
        for (let y = -0.62; y < 0.46; y += st) for (let x = -0.9; x < 0.9; x += st) if (inCloud(x, y)) base.push([W / 2 + x * u + rnd(-2, 2), H / 2 - 10 + y * u + rnd(-2, 2)]);
        base.sort((a, b) => a[0] - b[0]);
        const n = base.length, x0 = dl.offsetLeft + dl.offsetWidth + 16, x1 = dr.offsetLeft - 16;
        pts = base.map(([x, y], i) => { const a = rnd(0, 6.283), d = rnd(40, 200); return { x, y, sx: x + Math.cos(a) * d, sy: y + Math.sin(a) * d * 0.7 - rnd(0, 60), lx: x0 + (x1 - x0) * i / (n - 1), ly: H / 2 + rnd(-1.2, 1.2), r: rnd(1.3, 2.5), k: i % 3, d: Math.random(), o: i / n }; });
        draw();
      };
      new ResizeObserver(layout).observe(cv);
      return { S, draw, layout };
    })();

    /* ---------- title helpers ---------- */
    const split = (t) => {
      const sp = SplitText.create(t, { type: "lines,words,chars", linesClass: "why-ln", charsClass: "why-c" });
      gsap.set(t, { opacity: 1 });
      const o = sp.chars.filter((ch) => ch.closest(".why-o")), rest = sp.chars.filter((ch) => !ch.closest(".why-o"));
      return { chars: sp.chars, o, rest };
    };
    const tIn = (T) => gsap.timeline()
      .fromTo(T.chars, { yPercent: 118, rotate: 7 }, { yPercent: 0, rotate: 0, duration: 0.14, ease: "power3.out", stagger: { amount: 0.1 } }, 0)
      .fromTo(T.rest, { color: INK0 }, { color: INK, duration: 0.12, ease: "none", stagger: { amount: 0.1 } }, 0.02)
      .fromTo(T.o, { color: SKY0 }, { color: SKY0, duration: 0.01 }, 0);
    const tFill = (T, at) => gsap.fromTo(T.o, { color: SKY0 }, { color: SKY, duration: 0.14, ease: "none", stagger: { amount: 0.08 } });
    const tOut = (T) => gsap.to(T.chars, { yPercent: -118, rotate: -5, duration: 0.1, ease: "power2.in", stagger: { amount: 0.05 } });

    /* ---------- scene graphics (each returns a timeline of duration 1) ---------- */
    const gA = () => {
      const S = dotsFx.S, dv = $$(".why-dev"), gone = $(".why-gone"), g = gsap.timeline();
      g.fromTo(S, { p: 0 }, { p: 1, duration: 1, ease: "none", onUpdate: dotsFx.draw }, 0)
        .fromTo(dv, { opacity: 0.25, scale: 0.9 }, { opacity: 1, scale: 1, duration: 0.18, ease: "back.out(2)" }, 0.62)
        .fromTo(gone, { opacity: 0, y: 12 }, { opacity: 1, y: 0, duration: 0.12 }, 0.88);
      S.p = 0; dotsFx.draw(); return g;
    };
    const gB = () => {
      const bd = $$(".why-badge"), dir = $(".why-w-direct"), rel = $(".why-w-relay"), pd = $$(".why-pkt--d"), pr = $(".why-pkt--r"), lock = $(".why-lock"), rn = $(".why-relaynode"), wire = $(".why-wire");
      gsap.set(dir, { strokeDasharray: 1 });
      const sw = (a, b, at, g) => g.to(a, { opacity: 0, y: -10, duration: 0.05 }, at).fromTo(b, { opacity: 0, y: 10 }, { opacity: 1, y: 0, duration: 0.06 }, at + 0.04);
      const g = gsap.timeline();
      g.fromTo(dir, { strokeDashoffset: 1 }, { strokeDashoffset: 0, duration: 0.14, ease: "power2.out" }, 0)
        .fromTo([...pd, lock, bd[0]], { opacity: 0, scale: 0.6 }, { opacity: 1, scale: 1, duration: 0.1, stagger: 0.03 }, 0.1)
        .to(dir, { stroke: SKY, duration: 0.06 }, 0.36).fromTo(lock, { scale: 1.35 }, { scale: 1, duration: 0.1, ease: "back.out(3)" }, 0.36);
      sw(bd[0], bd[1], 0.34, g);
      g.to(dir, { opacity: 0, duration: 0.08 }, 0.66).to(pd, { opacity: 0, duration: 0.06 }, 0.66)
        .to(rel, { opacity: 1, duration: 0.1 }, 0.68).to(pr, { opacity: 1, duration: 0.08 }, 0.7).to(rn, { opacity: 1, duration: 0.1 }, 0.7)
        .to(lock, { y: () => -0.45 * wire.getBoundingClientRect().height, duration: 0.12, ease: "power2.inOut" }, 0.68);
      sw(bd[1], bd[2], 0.66, g);
      g.fromTo($$(".why-cap--b span"), { opacity: 0.25, y: 8 }, { opacity: 1, y: 0, duration: 0.1, stagger: 0.12 }, 0.08);
      return g;
    };
    const gC = () => {
      const L = $(".why-pc--l"), R = $(".why-pc--r"), kids = $$(".why-kids li", L), ghosts = $$(".why-ghosts li", R), dim = $$(".why-f--dim", L), root = $(".why-f--root", L), loc = $(".why-local", L);
      const syncs = kids.filter((k) => k.classList.contains("why-sync")), g = gsap.timeline();
      g.fromTo(kids, { opacity: 0, x: -14 }, { opacity: 1, x: 0, duration: 0.08, stagger: 0.025 }, 0)
        .fromTo(R, { opacity: 0.35 }, { opacity: 1, duration: 0.1 }, 0.1)
        .fromTo(dim, { opacity: 1 }, { opacity: 0.28, duration: 0.12, stagger: 0.02 }, 0.16)
        .fromTo(root, { color: "#eaf2ff" }, { color: "#5ac8fa", duration: 0.1 }, 0.16)
        .fromTo(ghosts, { x: (i, t) => ghDelta(syncs[i], t)[0], y: (i, t) => ghDelta(syncs[i], t)[1], opacity: 0, scale: 1.12 }, { x: 0, y: 0, opacity: 1, scale: 1, duration: 0.2, ease: "power3.inOut", stagger: 0.09 }, 0.3)
        .fromTo(syncs, { opacity: 1 }, { opacity: 0.45, duration: 0.05, stagger: 0.09, yoyo: true, repeat: 1 }, 0.3)
        .fromTo(loc, { x: 0 }, { x: 8, duration: 0.03, yoyo: true, repeat: 5, ease: "sine.inOut" }, 0.82)
        .to($("em", loc), { color: "#ffb340", scale: 1.06, duration: 0.08 }, 0.82);
      return g;
    };
    const ghDelta = (src, t) => { const a = src.getBoundingClientRect(), b = t.getBoundingClientRect(), cx = gsap.getProperty(t, "x") || 0, cy = gsap.getProperty(t, "y") || 0; return [a.left - (b.left - cx), a.top - (b.top - cy)]; };

    const mcpNS = "http://www.w3.org/2000/svg";
    const gD = (fx) => {
      const pills = $$(".why-pill"), hub = $(".why-hub"), chips = $$(".why-tools li"), tools = $(".why-tools"), g = gsap.timeline();
      if (!fx) {
        return g.fromTo(pills, { opacity: 0, y: 24 }, { opacity: 1, y: 0, duration: 0.2, stagger: 0.1 }, 0).fromTo(hub, { scale: 0.6, opacity: 0 }, { scale: 1, opacity: 1, duration: 0.2, ease: "back.out(2)" }, 0.3)
          .fromTo(chips, { opacity: 0, y: 16 }, { opacity: 1, y: 0, duration: 0.16, stagger: 0.06 }, 0.45);
      }
      const svg = $(".why-mcp-lines"), vis = $(".why-mcp"), O = { t: 0 };
      const mk = () => { const p = document.createElementNS(mcpNS, "path"); p.setAttribute("pathLength", 1); p.style.strokeDasharray = 1; svg.append(p); return p; };
      const toolLn = chips.map(mk), agentLn = pills.map(mk);
      const hc = () => [hub.offsetLeft + 56, hub.offsetTop + 56];
      const dock = (k) => [-Math.min(300, hc()[0] - 90), (k - 1) * 62];
      const lines = () => {
        const [hx, hy] = hc();
        chips.forEach((ch, i) => { const cx = tools.offsetLeft + ch.offsetLeft, cy = tools.offsetTop + ch.offsetTop + ch.offsetHeight / 2; toolLn[i].setAttribute("d", `M${hx + 56} ${hy}C${hx + 130} ${hy} ${cx - 70} ${cy} ${cx} ${cy}`); });
        pills.forEach((p, k) => { const [dx, dy] = dock(k); agentLn[k].setAttribute("d", `M${hx + dx + p.offsetWidth / 2} ${hy + dy}L${hx - 56} ${hy}`); });
      };
      ScrollTrigger.addEventListener("refreshInit", lines); lines();
      const place = () => {
        const t = O.t, rx = Math.min(215, vis.clientWidth * 0.17), ry = Math.min(105, vis.clientHeight * 0.3), s = gsap.parseEase("power2.inOut")(sm(0.55, 0.86, t));
        pills.forEach((p, k) => { const a = k * 2.094 + Math.min(t, 0.62) * 9.6, ox = Math.cos(a) * rx, oy = Math.sin(a) * ry, d = dock(k); gsap.set(p, { xPercent: -50, yPercent: -50, x: lerp(ox, d[0], s), y: lerp(oy, d[1], s), zIndex: oy > 0 && s < 1 ? 3 : 1 }); });
      };
      g.fromTo(O, { t: 0 }, { t: 1, duration: 1, ease: "none", onUpdate: place }, 0)
        .fromTo(pills, { opacity: 0, scale: 0.5 }, { opacity: 1, scale: 1, duration: 0.1, stagger: 0.04 }, 0)
        .fromTo(hub, { scale: 0.85 }, { scale: 1, duration: 0.15, ease: "back.out(2)" }, 0)
        .fromTo(agentLn, { strokeDashoffset: 1 }, { strokeDashoffset: 0, duration: 0.08, stagger: 0.02 }, 0.82)
        .to(hub, { scale: 1.12, duration: 0.05, yoyo: true, repeat: 1 }, 0.84)
        .fromTo(chips, { opacity: 0, scale: 0.5, x: (i, t) => hc()[0] - (tools.offsetLeft + t.offsetLeft + t.offsetWidth / 2), y: (i, t) => hc()[1] - (tools.offsetTop + t.offsetTop + t.offsetHeight / 2) }, { opacity: 1, scale: 1, x: 0, y: 0, duration: 0.16, ease: "power3.out", stagger: { amount: 0.1 } }, 0.62)
        .fromTo(toolLn, { strokeDashoffset: 1 }, { strokeDashoffset: 0, duration: 0.14, stagger: { amount: 0.1 } }, 0.62);
      place(); return g;
    };
    const gE = () => {
      const win = $(".why-logwin"), rows = $(".why-logrows"), card = $(".why-handoff"), ps = $$("p", card).concat($("header", card)), g = gsap.timeline();
      g.fromTo(rows, { y: 0 }, { y: () => -(rows.scrollHeight - win.clientHeight * 0.7), duration: 0.6, ease: "none" }, 0)
        .fromTo(win, { x: 0, scale: 1, opacity: 1 }, { x: () => card.getBoundingClientRect().left + card.offsetWidth / 2 - (win.getBoundingClientRect().left + win.offsetWidth / 2) + (win._x || 0), y: () => card.getBoundingClientRect().top + card.offsetHeight / 2 - (win.getBoundingClientRect().top + win.offsetHeight / 2), scale: 0.2, opacity: 0, duration: 0.3, ease: "power3.in" }, 0.55)
        .fromTo(card, { scale: 0.6, opacity: 0, y: 30 }, { scale: 1, opacity: 1, y: 0, duration: 0.25, ease: "back.out(1.6)" }, 0.7)
        .fromTo(ps, { opacity: 0, x: -10 }, { opacity: 1, x: 0, duration: 0.1, stagger: 0.04 }, 0.78);
      return g;
    };
    const gF = () => gsap.timeline().fromTo($(".why-rings"), { rotate: -40, scale: 0.65, opacity: 0 }, { rotate: 25, scale: 1, opacity: 1, duration: 1, ease: "none" }, 0);
    const builders = [gA, gB, gC, () => gD(el.classList.contains("why-fx")), gE, gF];

    // pause the always-running SMIL packets while the section is offscreen
    const wire = $(".why-wire");
    ScrollTrigger.create({ trigger: el, start: "top bottom", end: "bottom top", onToggle: (s) => { try { s.isActive ? wire.unpauseAnimations() : wire.pauseAnimations(); } catch (e) {} } });

    const mm = gsap.matchMedia();
    const content = (s) => $$(".why-eb, .why-vis, .why-cap, .why-cta", s);

    /* ---------- desktop: pinned, scrubbed reel ---------- */
    mm.add("(min-width: 761px) and (prefers-reduced-motion: no-preference)", () => {
      el.classList.add("why-fx");
      const N = scenes.length, T = titles.map(split), steps = $$(".why-steps button");
      gsap.set(scenes.slice(1), { autoAlpha: 0 });
      const full = "inset(0vh 0vw 0vh 0vw round 0px 0px 0px 0px)";

      // 1) the dark panel opens up as the section arrives
      gsap.timeline({ scrollTrigger: { trigger: el, start: "top bottom", end: "top top", scrub: true } })
        .fromTo(panel, { clipPath: "inset(16vh 5vw 0vh 5vw round 56px 56px 0px 0px)" }, { clipPath: full, ease: "none", duration: 1 }, 0)
        .fromTo(stage, { scale: 0.93, transformOrigin: "50% 100%" }, { scale: 1, ease: "none", duration: 1 }, 0)
        .add(tIn(T[0]).duration(0.5), 0.5)
        .fromTo(content(scenes[0]), { opacity: 0, y: 40 }, { opacity: 1, y: 0, duration: 0.4, stagger: 0.08 }, 0.55);

      // 2) the pinned sequence
      const master = gsap.timeline({ defaults: { ease: "none" }, scrollTrigger: { trigger: pin, start: "top top", end: () => "+=" + Math.round(innerHeight * 0.95 * N), pin: true, scrub: 0.6, anticipatePin: 1, invalidateOnRefresh: true,
        onUpdate: (s) => { const i = Math.min(N - 1, Math.floor(s.progress * N + 1e-4)); steps.forEach((b, k) => { b.classList.toggle("is-on", k === i); b.toggleAttribute("aria-current", k === i); }); } } });
      scenes.forEach((s, i) => {
        const c = content(s);
        if (i) master.fromTo(s, { autoAlpha: 0 }, { autoAlpha: 1, duration: 0.01 }, i - 0.02).add(tIn(T[i]), i).fromTo(c, { opacity: 0, y: 40 }, { opacity: 1, y: 0, duration: 0.12, stagger: 0.03 }, i + 0.03);
        master.add(builders[i]().duration(0.76), i + 0.12).add(tFill(T[i]), i + 0.28);
        if (i < N - 1) master.add(tOut(T[i]), i + 0.87).to(c, { opacity: 0, y: -40, duration: 0.08 }, i + 0.88).to(s, { autoAlpha: 0, duration: 0.01 }, i + 0.985);
      });
      master.to({}, { duration: 0.001 }, N);
      steps.forEach((b, i) => b.addEventListener("click", () => { const st = master.scrollTrigger, y = st.start + ((i + 0.55) / N) * (st.end - st.start); SF.lenis ? SF.lenis.scrollTo(y, { duration: 1.4 }) : scrollTo({ top: y, behavior: "smooth" }); }));

      // 3) roll back to light as the section ends
      gsap.fromTo(panel, { clipPath: full }, { clipPath: "inset(0vh 5vw 14vh 5vw round 0px 0px 56px 56px)", ease: "none", immediateRender: false, scrollTrigger: { trigger: el, start: "bottom bottom", end: "bottom 35%", scrub: true } });
      return () => { el.classList.remove("why-fx"); dotsFx.S.p = 1; };
    });

    /* ---------- mobile: no pin, each statement animates on enter ---------- */
    mm.add("(max-width: 760px) and (prefers-reduced-motion: no-preference)", () => {
      scenes.forEach((s, i) => {
        const T = split(titles[i]), tl = gsap.timeline({ paused: true });
        tl.add(tIn(T), 0).fromTo(content(s), { opacity: 0, y: 30 }, { opacity: 1, y: 0, duration: 0.14, stagger: 0.04 }, 0.08).add(builders[i]().duration(0.8), 0.2).add(tFill(T), 0.3);
        tl.timeScale(1 / 2.6);
        ScrollTrigger.create({ trigger: s, start: "top 75%", once: true, onEnter: () => tl.play() });
      });
    });

    /* ---------- reduced motion: final states, no pin ---------- */
    mm.add("(prefers-reduced-motion: reduce)", () => { gsap.set(titles, { opacity: 1 }); dotsFx.S.p = 1; dotsFx.draw(); });
  });
})();

;
/* ===== requirements ===== */
(() => {
  SF.register("requirements", ({ gsap, ScrollTrigger, reduced, el }) => {
    if (!el) return;
    const $ = (s, r = el) => r.querySelector(s);
    const $$ = (s, r = el) => [...r.querySelectorAll(s)];

    if (reduced) return; // CSS already shows every final state

    const slots = $$(".requirements-slot");
    const mm = gsap.matchMedia();

    /* ---------- checklist: items enter in sequence, each check is drawn ---------- */
    slots.forEach((slot, si) => {
      const panel = $(".requirements-panel", slot);
      const items = $$(".requirements-item", slot);
      const tl = gsap.timeline({ paused: true });
      tl.fromTo(panel, { opacity: 0, y: 70 }, { opacity: 1, y: 0, duration: 1.1, ease: "expo.out" }, 0);
      items.forEach((it, i) => {
        const ring = $(".requirements-tick__ring", it), mark = $(".requirements-tick__mark", it);
        const t = 0.45 + i * 0.42;
        tl.fromTo(it, { opacity: 0, x: -24 }, { opacity: 1, x: 0, duration: 0.7, ease: "power3.out" }, t)
          .fromTo(ring, { strokeDashoffset: 1 }, { strokeDashoffset: 0, duration: 0.55, ease: "power2.inOut" }, t)
          .fromTo(mark, { strokeDashoffset: 1 }, { strokeDashoffset: 0, duration: 0.45, ease: "power2.out" }, t + 0.35)
          .fromTo($(".requirements-tick", it), { scale: 0.85 }, { scale: 1, duration: 0.6, ease: "back.out(2.4)" }, t + 0.5);
      });
      ScrollTrigger.create({ trigger: slot, start: si ? "top 82%" : "top 78%", once: true, onEnter: () => tl.play() });
    });

    /* ---------- outlined numerals drift against the scroll ---------- */
    $$("[data-num]").forEach((n, i) => {
      gsap.fromTo(n, { yPercent: 14 + i * 6 }, {
        yPercent: -22 - i * 8, ease: "none",
        scrollTrigger: { trigger: n.parentElement, start: "top bottom", end: "bottom top", scrub: true },
      });
    });

    /* ---------- desktop only: layered offset + pointer tilt ---------- */
    mm.add("(min-width: 761px)", () => {
      const win = $(".requirements-slot--win");
      if (win) gsap.fromTo(win, { y: 40 }, { y: -40, ease: "none", scrollTrigger: { trigger: $(".requirements-stage"), start: "top bottom", end: "bottom top", scrub: true } });

      if (!matchMedia("(hover: hover)").matches) return;
      const cleanups = [];
      slots.forEach((slot) => {
        const panel = $(".requirements-panel", slot);
        gsap.set(slot, { transformPerspective: 0 });
        gsap.set(panel, { transformPerspective: 1100, transformOrigin: "50% 50%" });
        const rx = gsap.quickTo(panel, "rotationX", { duration: 0.7, ease: "power3.out" });
        const ry = gsap.quickTo(panel, "rotationY", { duration: 0.7, ease: "power3.out" });
        const move = (e) => {
          const r = panel.getBoundingClientRect();
          const px = (e.clientX - r.left) / r.width - 0.5, py = (e.clientY - r.top) / r.height - 0.5;
          ry(gsap.utils.clamp(-1, 1, px * 2) * 7);
          rx(gsap.utils.clamp(-1, 1, py * 2) * -6);
        };
        const leave = () => { rx(0); ry(0); };
        slot.addEventListener("pointermove", move);
        slot.addEventListener("pointerleave", leave);
        cleanups.push(() => { slot.removeEventListener("pointermove", move); slot.removeEventListener("pointerleave", leave); gsap.set(panel, { rotationX: 0, rotationY: 0 }); });
      });
      return () => cleanups.forEach((f) => f());
    });

    /* ---------- scrubbed connector draws down to the CTA ---------- */
    const end = $(".requirements-end"), line = $(".requirements-wire__line"), go = $(".requirements-go");
    if (end && line) {
      const tl = gsap.timeline({ scrollTrigger: { trigger: end, start: "top 88%", end: "top 28%", scrub: 0.6 } });
      tl.fromTo(line, { strokeDashoffset: 1 }, { strokeDashoffset: 0, ease: "none", duration: 1 })
        .fromTo(go, { opacity: 0.25, scale: 0.9 }, { opacity: 1, scale: 1, ease: "back.out(1.6)", duration: 0.35 }, 0.75);
    }
  });
})();

;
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

;
/* ===== thanks (finale) ===== */
(() => {
  SF.register("thanks", ({ gsap, ScrollTrigger, SplitText, reduced, el }) => {
    if (!el) return;
    const $ = (s, r = el) => r.querySelector(s);
    const $$ = (s, r = el) => [...r.querySelectorAll(s)];
    const stage = $(".thanks-stage"), title = $(".thanks-title"), mascot = $(".thanks-mascot");
    const wave = $(".thanks-mascot__wave"), hop = $(".thanks-mascot__hop");
    const canvas = $(".thanks-confetti"), hint = $(".thanks-hint"), eyebrow = $(".thanks-eyebrow");
    const dots = $$(".thanks-dot"), links = $$(".thanks-link");
    const rnd = gsap.utils.random;
    if (hint && matchMedia("(hover: none)").matches) hint.textContent = "Tap Lil Finder";

    // keep the CSS animations (packets, pings) idle while the section is off screen
    ScrollTrigger.create({ trigger: el, start: "top bottom", end: "bottom top", toggleClass: { targets: el, className: "is-live" } });

    /* ================= confetti (canvas 2D, cheap: only ticks while particles are alive) ================= */
    const g = canvas.getContext("2d");
    const COLORS = ["#0A84FF", "#5AC8FA", "#ffffff", "#8AD3FF", "#2F9BFF", "#D6EEFF", "#ffffff"];
    let W = 0, H = 0, dpr = 1, parts = [], ticking = false, fired = false;
    const fit = () => {
      dpr = Math.min(window.devicePixelRatio || 1, 2);
      W = stage.clientWidth; H = stage.clientHeight;
      canvas.width = Math.round(W * dpr); canvas.height = Math.round(H * dpr);
      g.setTransform(dpr, 0, 0, dpr, 0, 0);
      layoutNet();
    };
    // the constellation lives in real pixel space so dashes and stroke widths are never distorted
    const net = $(".thanks-net"), netPaths = $$("path", net);
    const layoutNet = () => {
      const P = dots.map((d) => [parseFloat(d.style.getPropertyValue("--x")) / 100 * W, parseFloat(d.style.getPropertyValue("--y")) / 100 * H]);
      const pairs = [[0, 1], [0, 2], [1, 2], [0, 1], [1, 2], [2, 0]];
      net.setAttribute("viewBox", `0 0 ${W} ${H}`); net.setAttribute("preserveAspectRatio", "xMidYMid meet");
      netPaths.forEach((n, i) => { const [a, b] = pairs[i]; n.setAttribute("d", `M${P[a][0].toFixed(1)} ${P[a][1].toFixed(1)} L${P[b][0].toFixed(1)} ${P[b][1].toFixed(1)}`); });
    };
    fit();
    if ("ResizeObserver" in window) new ResizeObserver(fit).observe(stage); else addEventListener("resize", fit);

    const spawn = (x, y, n, { angle = null, spread = Math.PI * 2, speed = [4, 15], bias = 4 } = {}) => {
      for (let i = 0; i < n; i++) {
        const a = angle == null ? rnd(0, Math.PI * 2) : angle + rnd(-spread / 2, spread / 2);
        const s = rnd(speed[0], speed[1]) * (angle == null ? rnd(0.45, 1) : 1);
        const shape = Math.random();
        parts.push({
          x, y, vx: Math.cos(a) * s, vy: Math.sin(a) * s - bias,
          w: rnd(6, 12), h: rnd(4, 8), r: rnd(0, 6.28), vr: rnd(-0.22, 0.22), t: rnd(0, 6.28), vt: rnd(0.06, 0.2),
          c: COLORS[(Math.random() * COLORS.length) | 0], k: shape < 0.62 ? 0 : shape < 0.84 ? 1 : 2,
          age: 0, life: rnd(2.4, 3.9),
        });
      }
    };
    const step = () => {
      const k = Math.min(gsap.ticker.deltaRatio(), 3);
      g.clearRect(0, 0, W, H);
      for (let i = parts.length - 1; i >= 0; i--) {
        const p = parts[i];
        p.vx *= Math.pow(0.985, k); p.vy = p.vy * Math.pow(0.985, k) + 0.3 * k;
        p.x += p.vx * k; p.y += p.vy * k; p.r += p.vr * k; p.t += p.vt * k; p.age += k / 60;
        if (p.age > p.life || p.y > H + 30) { parts.splice(i, 1); continue; }
        const fade = p.age > p.life * 0.68 ? 1 - (p.age - p.life * 0.68) / (p.life * 0.32) : 1;
        g.save(); g.translate(p.x, p.y); g.rotate(p.r); g.globalAlpha = Math.max(0, fade); g.fillStyle = p.c;
        if (p.k === 0) { g.scale(1, Math.cos(p.t)); g.fillRect(-p.w / 2, -p.h / 2, p.w, p.h); }
        else if (p.k === 1) { g.beginPath(); g.arc(0, 0, p.h * 0.55, 0, 6.283); g.fill(); }
        else { g.scale(Math.cos(p.t), 1); g.beginPath(); g.moveTo(0, -p.w * 0.7); g.lineTo(p.w * 0.5, 0); g.lineTo(0, p.w * 0.7); g.lineTo(-p.w * 0.5, 0); g.closePath(); g.fill(); }
        g.restore();
      }
      if (!parts.length) { gsap.ticker.remove(step); ticking = false; g.clearRect(0, 0, W, H); }
    };
    const run = () => { if (!ticking) { ticking = true; gsap.ticker.add(step); } };
    const burst = () => {
      if (reduced) return;
      const m = mascot.getBoundingClientRect(), s = stage.getBoundingClientRect();
      const x = m.left + m.width / 2 - s.left, y = m.top + m.height * 0.42 - s.top;
      spawn(x, y, 120, { speed: [4, 15], bias: 4 });
      gsap.delayedCall(0.18, () => {
        spawn(0, H * 0.96, 48, { angle: -Math.PI * 0.33, spread: 0.45, speed: [15, 25], bias: 0 });
        spawn(W, H * 0.96, 48, { angle: -Math.PI * 0.67, spread: 0.45, speed: [15, 25], bias: 0 });
        run();
      });
      run();
    };
    const fire = () => { if (fired) return; fired = true; burst(); };

    // click Lil Finder: hop + confetti again
    let hopTween;
    mascot.addEventListener("click", () => {
      if (reduced || gsap.getProperty(mascot, "opacity") < 0.6) return;
      hopTween?.kill();
      hopTween = gsap.timeline()
        .to(hop, { y: -52, scaleX: 0.94, scaleY: 1.08, duration: 0.26, ease: "power2.out" })
        .to(hop, { y: 0, scaleX: 1.08, scaleY: 0.9, duration: 0.24, ease: "power2.in" })
        .to(hop, { scaleX: 1, scaleY: 1, duration: 0.6, ease: "elastic.out(1, 0.35)" });
      burst();
    });

    /* ================= choreography ================= */
    const colourBrand = (chars) => {
      const brand = chars.filter((c) => c.closest(".thanks-line--brand"));
      brand.forEach((c, i) => { c.style.color = gsap.utils.interpolate(["#bfe8ff", "#5AC8FA", "#2a96ff"], i / Math.max(1, brand.length - 1)); });
    };
    const split = () => {
      const s = SplitText.create(title, { type: "words,chars", wordsClass: "thanks-word", charsClass: "thanks-char" });
      colourBrand(s.chars);
      return s;
    };
    const waveKeys = [{ rotation: -15 }, { rotation: 13 }, { rotation: -11 }, { rotation: 9 }, { rotation: -5 }, { rotation: 0 }];

    const mm = gsap.matchMedia();
    mm.add(
      {
        desk: "(min-width: 761px) and (prefers-reduced-motion: no-preference)",
        mob: "(max-width: 760px) and (prefers-reduced-motion: no-preference)",
      },
      (ctx) => {
        const { desk } = ctx.conditions;
        const s = split();
        const chars = s.chars;

        // devices light up as the stage scrolls in (not scrubbed)
        gsap.from(dots, { scale: 0, opacity: 0, duration: 0.9, ease: "back.out(2.2)", stagger: 0.15, scrollTrigger: { trigger: stage, start: "top 85%", once: true } });
        gsap.from(eyebrow, { opacity: 0, y: 18, duration: 0.9, ease: "power3.out", scrollTrigger: { trigger: stage, start: "top 80%", once: true } });
        gsap.set(mascot, { opacity: 0, yPercent: 38, scale: 0.15, rotate: -18 });
        gsap.set(hint, { opacity: 0 });

        if (desk) {
          const tl = gsap.timeline({
            defaults: { ease: "none" },
            onUpdate: () => stage.classList.toggle("is-linked", tl.time() >= 5.4),
            scrollTrigger: { trigger: stage, start: "top top", end: "+=150%", pin: true, scrub: 0.8, anticipatePin: 1, invalidateOnRefresh: true },
          });
          // 0–3.6: letters fly in from scattered 3D positions
          tl.from(chars, {
            x: () => rnd(-720, 720), y: () => rnd(-440, 440), z: () => rnd(-900, 380),
            rotationX: () => rnd(-130, 130), rotationY: () => rnd(-130, 130), rotation: () => rnd(-50, 50),
            scale: () => rnd(0.4, 1.7), opacity: 0, transformPerspective: 800,
            ease: "power3.out", duration: 1.3, stagger: { amount: 2.3, from: "random" },
          }, 0);
          // 0.6–5.6: the three devices link up behind the type
          tl.fromTo(links, { strokeDashoffset: 100 }, { strokeDashoffset: 0, duration: 3.2, ease: "power1.inOut", stagger: 0.9 }, 0.6);
          // headline complete → confetti (once)
          tl.call(fire, null, 3.8);
          // 3.9–4.9: Lil Finder pops up
          tl.to(mascot, { opacity: 1, yPercent: 0, scale: 1, rotate: 0, duration: 1, ease: "back.out(2.1)" }, 3.9);
          // 4.9–5.9: bounce
          tl.to(mascot, { y: -64, duration: 0.4, ease: "power2.out" }, 4.9)
            .to(mascot, { y: 0, duration: 0.6, ease: "bounce.out" }, 5.3)
            .to(wave, { scaleY: 0.9, scaleX: 1.06, duration: 0.12, yoyo: true, repeat: 1, ease: "power1.out" }, 5.3);
          // 6–8.3: wave
          tl.to(wave, { keyframes: waveKeys, duration: 2.3, ease: "sine.inOut" }, 6.1);
          // 8.4–9: hint, then hold
          tl.to(hint, { opacity: 1, duration: 0.6, ease: "power1.out" }, 8.4);
          tl.add(() => {}, 10);
          return () => { s.revert(); stage.classList.remove("is-linked"); };
        }

        // mobile: no pin, one simple on-enter timeline
        gsap.set(links, { strokeDashoffset: 100 });
        gsap.set(chars, { y: 46, rotationX: -70, opacity: 0, transformPerspective: 600 });
        const tl = gsap.timeline({ paused: true });
        tl.to(chars, { y: 0, rotationX: 0, opacity: 1, duration: 0.8, ease: "expo.out", stagger: { amount: 0.7, from: "start" } }, 0)
          .to(links, { strokeDashoffset: 0, duration: 1.4, ease: "power1.inOut", stagger: 0.25 }, 0.2)
          .call(() => stage.classList.add("is-linked"), null, 1.4)
          .call(fire, null, 0.95)
          .to(mascot, { opacity: 1, yPercent: 0, scale: 1, rotate: 0, duration: 0.9, ease: "back.out(2.1)" }, 1.0)
          .to(mascot, { y: -36, duration: 0.3, ease: "power2.out" }, 1.9)
          .to(mascot, { y: 0, duration: 0.55, ease: "bounce.out" }, 2.2)
          .to(wave, { keyframes: waveKeys, duration: 1.8, ease: "sine.inOut" }, 2.6)
          .to(hint, { opacity: 1, duration: 0.5 }, 3.2);
        ScrollTrigger.create({ trigger: stage, start: "top 62%", once: true, onEnter: () => tl.play() });
        return () => { s.revert(); stage.classList.remove("is-linked"); };
      }
    );
  });
})();
