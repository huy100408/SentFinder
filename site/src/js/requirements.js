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
