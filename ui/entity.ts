// Replaces decode-named-character-reference's browser build, which writes innerHTML
// without a Trusted Types policy. micromark only passes ASCII letters and digits here.
import { setHTML } from './tt.ts';

const el = document.createElement('i');

export function decodeNamedCharacterReference(value: string): string | false {
  if (!/^[A-Za-z0-9]{1,31}$/.test(value)) return false;
  const ref = '&' + value + ';';
  setHTML(el, ref);
  const c = el.textContent;
  // A trailing ";" means the reference matched only partly, as with "&notit;".
  if (c.charCodeAt(c.length - 1) === 59 && value !== 'semi') return false;
  return c === ref ? false : c;
}
