// Control: a same-origin script that tries what the strict policy forbids.
window.__control = {};
try {
  window.__control.newFunction = "allowed, returned " + new Function("return 1")();
} catch (e) {
  window.__control.newFunction = "threw " + e.name;
}
