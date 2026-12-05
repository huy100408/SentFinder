/* ===== v030: live-log mock plays once when it scrolls into view ===== */
(() => {
  SF.register("v030", ({ gsap, ScrollTrigger, reduced, el }) => {
    if (!el || reduced) return;
    const log = el.querySelector("[data-log]");
    if (!log) return;
    const steps = [...log.querySelectorAll("[data-step]")];
    const extras = [...log.querySelectorAll(".v030-ctl span, .v030-ends li")];
    gsap.set(steps, { opacity: 0, x: -14 });
    const tl = gsap.timeline({ paused: true, defaults: { ease: "power3.out" } });
    tl.to(steps, { opacity: 1, x: 0, duration: 0.55, stagger: 0.55, clearProps: "transform" }, 0.3)
      .fromTo(extras, { opacity: 0, y: 8 }, { opacity: 1, y: 0, duration: 0.5, stagger: 0.06, clearProps: "transform" }, 2.4);
    ScrollTrigger.create({ trigger: log, start: "top 78%", once: true, onEnter: () => tl.play() });
  });
})();
