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
