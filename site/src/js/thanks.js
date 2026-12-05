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
