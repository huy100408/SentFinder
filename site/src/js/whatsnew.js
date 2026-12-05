/* ===== whatsnew: keep ScrollTrigger positions right when a release is opened/closed ===== */
(() => {
  SF.register("whatsnew", ({ ScrollTrigger, el }) => {
    if (!el) return;
    el.querySelectorAll("details.wn-rel").forEach((d) => d.addEventListener("toggle", () => ScrollTrigger.refresh()));
    // deep link: /#v0.3.0 opens that release
    const open = () => {
      const note = document.getElementById(location.hash.slice(1));
      if (note?.matches("details.wn-rel") && el.contains(note)) note.open = true;
    };
    open(); addEventListener("hashchange", open);
  });
})();
