// The page CSP requires Trusted Types. Every HTML string written into the page passes here,
// and callers only hand it escaped text or the output of a sanitiser or highlighter.
export const policy: { createHTML(s: string): TrustedHTML | string } = globalThis.trustedTypes?.createPolicy('bobine', {
  createHTML: (s) => s,
}) || { createHTML: (s) => s };
// The DOM library types innerHTML as a string, but browsers with Trusted Types require a TrustedHTML here.
export const setHTML = (el: Element, s: string) => {
  el.innerHTML = policy.createHTML(s) as string;
};
