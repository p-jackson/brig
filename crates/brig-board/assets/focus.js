{
  let focused = null;
  let scrolled = 0;

  const forget = ({ target }) => {
    setTimeout(() => {
      if (focused === target && document.activeElement !== target) focused = null;
    });
  };

  const isMoved = ({ removedNodes }) => [...removedNodes].some((node) => node.contains(focused));

  addEventListener("focusin", ({ target }) => (focused = target));
  addEventListener("focusout", forget);
  addEventListener(
    "scroll",
    ({ target }) => {
      if (target instanceof Element && target.matches("main")) scrolled = target.scrollTop;
    },
    true,
  );

  new MutationObserver((changes) => {
    const list = focused?.isConnected ? focused.closest("main") : null;
    if (list === null || !changes.some(isMoved)) return;
    if (document.activeElement === document.body) focused.focus({ preventScroll: true });
    if (document.activeElement === focused) list.scrollTop = scrolled;
  }).observe(document, { childList: true, subtree: true });
}
