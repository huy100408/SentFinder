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
