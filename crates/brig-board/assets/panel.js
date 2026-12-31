new MutationObserver(() => {
  document.getElementById("panel").scrollTop = 0;
}).observe(document, { attributeFilter: ["data-task"], subtree: true });
