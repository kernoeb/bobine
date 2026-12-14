// Browser APIs the page uses that TypeScript's DOM library does not describe yet.
interface TrustedHTML {
  readonly trusted: unique symbol;
}
interface TrustedTypePolicy {
  createHTML(input: string): TrustedHTML;
}
declare var trustedTypes:
  { createPolicy(name: string, rules: { createHTML(input: string): string }): TrustedTypePolicy } | undefined;

// The HTML Sanitizer API. The constructor and Sanitizer type are already in the DOM library.
interface Element {
  setHTML(html: string, options?: { sanitizer?: Sanitizer }): void;
}

// State that app.ts keeps on elements: the text key for a language switch, and the paint generation.
interface HTMLElement {
  _t?:
    | [key: import('./i18n/en.ts').Key, vars: Record<string, string | number | undefined | (() => string)> | undefined]
    | null;
  gen?: number;
}

// Browsers turn any value into a string here, and app.ts passes booleans for aria-pressed.
interface Element {
  setAttribute(qualifiedName: string, value: string | boolean): void;
}
