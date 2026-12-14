// Runs before first paint so a saved theme does not flash.
try {
  const t = localStorage.getItem('theme');
  if (t === 'light' || t === 'dark') document.documentElement.dataset.theme = t;
} catch (e) {}
// The first paint shows the editor on "/" and an empty page elsewhere, until app.ts routes.
document.documentElement.dataset.boot = location.pathname === '/' ? 'create' : 'paste';
