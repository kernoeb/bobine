// The page CSP requires Trusted Types. Every HTML string written into the page passes here,
// and callers only hand it escaped text or the output of a sanitiser or highlighter.
export const policy = globalThis.trustedTypes?.createPolicy('bobine', {createHTML: s => s}) || {createHTML: s => s};
export const setHTML = (el, s) => { el.innerHTML = policy.createHTML(s); };
