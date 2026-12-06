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
