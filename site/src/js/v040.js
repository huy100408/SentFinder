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
