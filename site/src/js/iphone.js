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
