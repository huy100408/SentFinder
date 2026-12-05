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
