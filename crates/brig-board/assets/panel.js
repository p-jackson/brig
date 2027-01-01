{
  let of = "";
  let height = 0;
  let watched = null;

  const sizes = new ResizeObserver(([{ target, borderBoxSize: [box] }]) => {
    if (target.dataset.waits !== undefined) return;
    of = target.dataset.usageOf;
    height = box.blockSize;
  });

  new MutationObserver(() => {
    const used = document.getElementById("used");
    if (used !== watched) {
      sizes.disconnect();
      if (used !== null) sizes.observe(used);
      watched = used;
    }
    if (used === null) return;
    const isHeld = used.dataset.waits !== undefined && used.dataset.usageOf === of;
    const least = isHeld ? `${height}px` : "";
    if (used.style.minHeight !== least) used.style.minHeight = least;
  }).observe(document, {
    attributeFilter: ["data-waits", "data-usage-of", "style"],
    childList: true,
    subtree: true,
  });
}
new MutationObserver(() => {
  const panel = document.getElementById("panel");
  panel.scrollTop = 0;
  const named = document.getElementById(location.hash.slice(1));
  if (named !== panel && panel.contains(named)) named.scrollIntoView({ block: "nearest" });
}).observe(document, { attributeFilter: ["data-shown"], subtree: true });
