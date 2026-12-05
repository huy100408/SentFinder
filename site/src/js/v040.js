/* ===== v040: chart bars grow, budget meter fills (once, on scroll) ===== */
(() => {
  SF.register("v040", ({ gsap, ScrollTrigger, reduced, el }) => {
    if (!el || reduced) return;
    const bars = [...el.querySelectorAll(".v040-bars i")];
    const fill = el.querySelector(".v040-meter__bar i");
    if (bars.length) {
      gsap.set(bars, { scaleY: 0 });
      ScrollTrigger.create({ trigger: ".v040-bars", start: "top 85%", once: true,
        onEnter: () => gsap.to(bars, { scaleY: 1, duration: 1, ease: "power3.out", stagger: 0.06, clearProps: "transform" }) });
    }
    if (fill) {
      gsap.set(fill, { scaleX: 0 });
      ScrollTrigger.create({ trigger: ".v040-meter", start: "top 88%", once: true,
        onEnter: () => gsap.to(fill, { scaleX: 1, duration: 1.4, ease: "power3.out", delay: 0.2, clearProps: "transform" }) });
    }
  });
})();
