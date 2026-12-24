import { setHTML } from './tt.ts';
import en, { type Dict, type Key, type Plural } from './i18n/en.ts';
import type { ShjLanguage } from '@speed-highlight/core';

// The JSON at the start of the envelope, see docs/api.md.
type Format = 'text' | 'markdown' | 'code' | 'file';
export type Meta = {
  v: 2;
  size: number;
  format: Format;
  title?: string;
  name?: string;
  mime?: string;
  note?: string;
  lang?: string;
};
// Replies of /api/config, POST /api/pastes and /api/pastes/{id}/meta.
export type Config = { max_size: number; allow_never: boolean; create_token_required: boolean };
type Created = { id: string; delete_token: string; expires_at: number | null };
type PasteMeta = { size: number; burn: boolean; protected: boolean; created_at: number; expires_at: number | null };
// The clear start of an upload: version and flags, salt, IV, then the ciphertext.
type Header = {
  pass: boolean;
  head: Uint8Array<ArrayBuffer>;
  salt: Uint8Array<ArrayBuffer>;
  iv: Uint8Array<ArrayBuffer>;
  ct: Uint8Array<ArrayBuffer>;
};
type Pending = {
  id: string;
  k: string;
  raw: Uint8Array<ArrayBuffer>;
  token: string;
  meta: PasteMeta;
  n: number;
  buf: ArrayBuffer | null;
  reading?: boolean;
};
export type Read = { id: string; k: string; meta: PasteMeta; m: Meta; body: Uint8Array<ArrayBuffer>; text: string };
type Made = { id: string; token: string; link?: string };
// The result of upload(): a confirmed paste, or why it failed.
export type Sent =
  | { id: string; delete_token: string; expires_at: number | null; key: string; link: string }
  | { fail: 'auth' | 'net' | 'rate' | 'full' | 'big' | 'refused' | 'confirm'; r?: Response; se?: string };
type Var = string | number | undefined | (() => string);
type Vars = Record<string, Var>;
// A fact is plain text, or [key, vars] to translate.
type Fact = string | [Key, Vars?];
type Label = string | [string, string];

// Elements used for more than text. Every other id is a plain HTMLElement.
type Els = {
  txt: HTMLTextAreaElement;
  note: HTMLTextAreaElement;
  title: HTMLInputElement;
  pass: HTMLInputElement;
  burn: HTMLInputElement;
  pick: HTMLInputElement;
  apw: HTMLInputElement;
  aremember: HTMLInputElement;
  ppw: HTMLInputElement;
  langsel: HTMLSelectElement;
  make: HTMLButtonElement;
  pgo: HTMLButtonElement;
  del: HTMLButtonElement;
};
const $ = <K extends string>(id: K) => document.getElementById(id) as K extends keyof Els ? Els[K] : HTMLElement;
const enc = new TextEncoder();
let file: File | null = null,
  lang = '',
  preview = false,
  busy = false,
  made: Made | null = null,
  cur: Read | null = null,
  pending: Pending | null = null,
  view = '';

const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

// The server picks the page language; the script follows <html lang>.
// English is the fallback and ships with the page. The build preloads the page's own dictionary.
const DICTS: Record<string, Dict | undefined> = { en },
  LOAD: Record<string, (() => Promise<{ default: Dict }>) | undefined> = {
    fr: () => import('./i18n/fr.ts'),
    es: () => import('./i18n/es.ts'),
  };
const loadLang = (l: string): Promise<Dict> =>
  DICTS[l] ? Promise.resolve(DICTS[l]) : LOAD[l] ? LOAD[l]().then((m) => (DICTS[l] = m.default)) : Promise.reject();
let LANG: string, D: Dict, PR: Intl.PluralRules;
function useLang(l: string) {
  LANG = DICTS[l] ? l : 'en';
  D = DICTS[LANG]!;
  PR = new Intl.PluralRules(LANG);
  document.documentElement.lang = LANG;
}
await loadLang(document.documentElement.lang).catch(() => {});
useLang(document.documentElement.lang);
// A var may be a function, so text built from it follows a language switch.
function t(k: Key, v: Vars = {}) {
  let s: string | Plural | undefined = D[k] ?? en[k];
  if (s && typeof s === 'object') s = s[PR.select(v.n as number)] ?? s.other;
  return String(s ?? k).replace(/\{(\w+)\}/g, (_, x: string) => {
    const y = typeof v[x] === 'function' ? v[x]() : v[x];
    return typeof y === 'number' ? y.toLocaleString(LANG) : (y ?? '');
  });
}
// Elements whose text comes from say() are redrawn when the language changes.
const said = new Set<HTMLElement>();
function say(el: HTMLElement, k: Key, v?: Vars) {
  el._t = [k, v];
  said.add(el);
  el.textContent = t(k, v);
}
function raw(el: HTMLElement, s: string) {
  el._t = null;
  el.textContent = s;
}
const sz = (n: number): [Key, Vars] =>
  n < 1024
    ? ['u.b', { n }]
    : [
        n < 1048576 ? 'u.kb' : 'u.mb',
        { x: () => (n / (n < 1048576 ? 1024 : 1048576)).toLocaleString(LANG, { maximumFractionDigits: 1 }) },
      ];
const size = (n: number) => t(...sz(n));
const rel = (v: number, u: Intl.RelativeTimeFormatUnit) => new Intl.RelativeTimeFormat(LANG).format(v, u);

// Third-party code loads only when a Markdown or code view needs it. The build splits each import() into its own file.
const loads: Record<string, Promise<unknown>> = {};
const once = <T>(k: string, f: () => Promise<T>) =>
  (loads[k] ||= f().catch((e) => {
    delete loads[k];
    throw e;
  })) as Promise<T>;
// DOMPurify is only a fallback for browsers without the native Sanitizer API.
const native = 'setHTML' in Element.prototype;
// The default safe config drops <input>, which task lists need.
let boxes: Sanitizer | null = null;
const taskBoxes = () => {
  if (!boxes) {
    boxes = new Sanitizer();
    boxes.allowElement({ name: 'input', attributes: ['type', 'checked', 'disabled'] });
  }
  return boxes;
};
const mdLib = () => once('md', () => Promise.all([import('./md.ts'), native ? null : import('dompurify')]));
function putMd(el: HTMLElement, src: string, [{ markdown }, purify]: Awaited<ReturnType<typeof mdLib>>) {
  // micromark escapes raw HTML. Images become their alt text: remote ones would break the CSP.
  const html = markdown(src).replace(/<img src="[^"]*" alt="([^"]*)"(?: title="[^"]*")? \/>/g, '$1');
  if (native) el.setHTML(html, { sanitizer: taskBoxes() });
  // RETURN_TRUSTED_TYPE makes DOMPurify sign its output with its own "dompurify" policy.
  else
    el.innerHTML = purify!.default.sanitize(html, {
      USE_PROFILES: { html: true },
      FORBID_TAGS: ['style', 'img'],
      FORBID_ATTR: ['style', 'src'],
      RETURN_TRUSTED_TYPE: true,
    }) as unknown as string;
  for (const a of el.querySelectorAll<HTMLAnchorElement>('[href]')) {
    if (a.tagName === 'A' && /^(https?:|mailto:)/i.test(a.getAttribute('href')!.trim())) {
      a.target = '_blank';
      a.rel = 'noopener noreferrer';
    } else a.removeAttribute('href');
  }
  for (const i of el.querySelectorAll('img')) i.replaceWith(i.alt);
  for (const i of el.querySelectorAll('input')) i.disabled = true;
}

// Splits highlighted HTML into one span per line, reopening spans that cross a line break.
function numbered(html: string) {
  const open: string[] = [];
  return html
    .split('\n')
    .map((line) => {
      const pre = open.join('');
      for (const m of line.matchAll(/<span[^>]*>|<\/span>/g)) m[0][1] === '/' ? open.pop() : open.push(m[0]);
      const blank = !line.replace(/<[^>]*>/g, '');
      return '<span class="l">' + pre + line + (blank ? ' ' : '') + '</span>'.repeat(open.length) + '</span>';
    })
    .join('');
}
const NAMES: Record<string, string | undefined> = {
  asm: 'Assembly',
  bash: 'Shell',
  c: 'C',
  css: 'CSS',
  diff: 'Diff',
  docker: 'Dockerfile',
  go: 'Go',
  html: 'HTML',
  http: 'HTTP',
  ini: 'INI',
  java: 'Java',
  js: 'JavaScript',
  json: 'JSON',
  lua: 'Lua',
  make: 'Makefile',
  md: 'Markdown',
  pl: 'Perl',
  py: 'Python',
  rs: 'Rust',
  sql: 'SQL',
  toml: 'TOML',
  ts: 'TypeScript',
  xml: 'XML',
  yaml: 'YAML',
};
const ALIAS: Record<string, string | undefined> = {
  rust: 'rs',
  python: 'py',
  javascript: 'js',
  typescript: 'ts',
  jsx: 'js',
  mjs: 'js',
  cjs: 'js',
  tsx: 'ts',
  h: 'c',
  cpp: 'c',
  cc: 'c',
  hpp: 'c',
  cs: 'c',
  kt: 'java',
  swift: 'c',
  php: 'c',
  rb: 'py',
  sh: 'bash',
  zsh: 'bash',
  fish: 'bash',
  shell: 'bash',
  yml: 'yaml',
  htm: 'html',
  vue: 'html',
  svg: 'xml',
  markdown: 'md',
  patch: 'diff',
  conf: 'ini',
  dockerfile: 'docker',
};
const LONG: Record<string, string | undefined> = { rs: 'rust', py: 'python', js: 'javascript', ts: 'typescript' };
// Strong signals first: the library's detector misses unindented Rust and scores Rust's await as TypeScript.
const HINTS: [string, RegExp][] = [
  ['rs', /^\s*(pub\s+)?(async\s+)?fn\s+\w+|\blet\s+mut\b|#\[derive|^use\s+\w+::/m],
  ['go', /^package\s+\w+\s*$|^func\s+(\(\w+\s+\*?\w+\)\s*)?\w+\(/m],
  ['py', /^\s*def\s+\w+\(.*\)\s*(->.*)?:\s*$|^from\s+[\w.]+\s+import\s/m],
  ['bash', /^#!.*\b(ba|z)?sh\b/],
  ['sql', /^\s*(SELECT|INSERT INTO|CREATE TABLE|UPDATE)\b/i],
];
function hint(src: string) {
  if (/^\s*[[{]/.test(src))
    try {
      JSON.parse(src);
      return 'json';
    } catch (e) {}
  return HINTS.find(([, r]) => r.test(src))?.[0];
}
// The highlighter imports each grammar on demand, and the build keeps one file per grammar.
const shj = () =>
  once('shj', () => Promise.all([import('@speed-highlight/core'), import('@speed-highlight/core/detect')]));
// Very long pastes stay plain: highlighting them would freeze the tab.
// el.gen drops a late result when the element was repainted meanwhile.
function paintCode(el: HTMLElement, src: string, lng: string | undefined) {
  const g = (el.gen = (el.gen || 0) + 1);
  setHTML(el, numbered(esc(src)));
  if (src.length > 300000) return Promise.resolve('');
  return shj().then(
    async ([h, d]) => {
      // An unknown or missing name is looked up like any other and fails, as in plain JavaScript.
      let l = ALIAS[lng as string] || (lng as string),
        auto = false;
      if (!NAMES[l]) {
        l = hint(src) || d.detectLanguage(src);
        auto = true;
      }
      if (!NAMES[l]) l = 'plain';
      const html = numbered(await h.highlightHTML(src, l as ShjLanguage, { block: false }));
      if (el.gen !== g) return '';
      setHTML(el, html);
      // The detector has no JavaScript entry: plain JavaScript scores as TypeScript.
      return auto && l === 'ts' ? 'JavaScript' : NAMES[l] || '';
    },
    () => '',
  );
}
function paintMd(el: HTMLElement, src: string) {
  const g = (el.gen = (el.gen || 0) + 1);
  el.textContent = '';
  return mdLib()
    .then((libs) => {
      if (el.gen === g) putMd(el, src, libs);
      return true;
    })
    .catch(() => false);
}

// Segmented control. labels may be a function so a button can show live state.
function seg(el: HTMLElement, labels: Label[] | (() => Label[]), cur: number, on?: (i: number) => void) {
  // A label is text, or [text, dim hint]. Buttons already in the HTML are updated in place.
  const draw = () => {
    const l = typeof labels === 'function' ? labels() : labels;
    if (el.children.length !== l.length)
      el.replaceChildren(
        ...l.map((_, i) => {
          const b = document.createElement('button');
          b.type = 'button';
          b.dataset.i = String(i);
          return b;
        }),
      );
    l.forEach((t, i) => {
      const b = el.children[i]!,
        [a, h] = Array.isArray(t) ? t : [t];
      b.setAttribute('aria-pressed', i === cur);
      if (h === undefined) {
        if (b.childElementCount || b.textContent !== a) b.textContent = a;
      } else if (b.firstChild?.nodeValue !== a + ' ' || b.querySelector('i')?.textContent !== h) {
        const x = document.createElement('i');
        x.textContent = h;
        b.replaceChildren(a + ' ', x);
      }
    });
  };
  el.addEventListener('click', (e) => {
    const b = (e.target as Element).closest('button');
    if (b) {
      cur = +b.dataset.i!;
      draw();
      on && on(cur);
    }
  });
  draw();
  return (v?: number) => {
    if (v !== undefined) {
      cur = v;
      draw();
    }
    return cur;
  };
}
const fmts = ['Auto', 'Text', 'Markdown', 'Code'] as const;
const fmtName = (f: string) => t(('fmt.' + f.toLowerCase()) as Key);
const exps = ['hour', 'day', 'week', 'never'] as const;
const secs = [3600, 86400, 604800, 0];
function detect(s: string) {
  const code = /[{};]\s*$|^\s*(fn|def|function|import|use|const|let|class|package)\b|^#!/m.test(s);
  // "# " starts a comment in shell, Python and YAML, so a heading alone does not make code Markdown.
  if (
    /(^|\n)```|\n- \[[ x]\]|\]\([^)\s]*[/.#:][^)\s]*\)|\*\*\S([^*\n]*\S)?\*\*/.test(s) ||
    (!code && /(^|\n)#{1,6} /.test(s))
  )
    return 'Markdown';
  return code ? 'Code' : 'Text';
}
const getFmt = seg(
  $('fmt'),
  () =>
    fmts.map((f, i): Label => (i === 0 ? [t('fmt.auto'), '(' + fmtName(detect($('txt').value)) + ')'] : fmtName(f))),
  0,
  () => refresh(),
);
const getExp = seg($('exp'), () => exps.map((x) => t(('exp.' + x) as Key)), 1);
const getMode = seg(
  $('mode'),
  () => [t('mode.write'), t('mode.preview')],
  0,
  (m) => {
    preview = m === 1;
    refresh();
  },
);
const getMdv = seg(
  $('mdv'),
  () => [t('read.rendered'), t('read.source')],
  0,
  (m) => {
    $('r-md').hidden = m === 1;
    $('r-src').hidden = m === 0;
  },
);
const segs = [getFmt, getExp, getMode, getMdv];

const fmtNow = () => (file ? 'File' : getFmt() === 0 ? detect($('txt').value) : fmts[getFmt()]!);
const autoTitle = () =>
  file ? file.name : (fmtNow() === 'Markdown' && (/^#\s+(.+)$/m.exec($('txt').value) || [])[1]) || '';
function refresh() {
  $('title').placeholder = autoTitle() || t('title.ph');
  if (getFmt() === 0) getFmt(0);
  const f = fmtNow(),
    can = f === 'Markdown' || f === 'Code';
  $('mode').hidden = !can;
  if (!can && preview) {
    preview = false;
    getMode(0);
  }
  $('fmt').closest<HTMLElement>('.fld')!.hidden = !!file;
  $('txt').hidden = preview || !!file;
  $('file').hidden = $('notebox').hidden = !file;
  $('pv-md').hidden = !(preview && f === 'Markdown');
  $('pv-code').hidden = !(preview && f === 'Code');
  if (preview && f === 'Markdown') paintMd($('pv-md'), $('txt').value);
  if (preview && f === 'Code') paintCode($('pv-code'), $('txt').value, lang);
}
// New content replacing the whole text no longer comes from the dropped file, so its language goes.
$('txt').addEventListener('beforeinput', (e) => {
  const t = e.target as HTMLTextAreaElement;
  if (t.selectionStart === 0 && t.selectionEnd === t.value.length) lang = '';
});
$('txt').addEventListener('input', () => {
  err('');
  refresh();
});
$('pass').addEventListener('input', checkFile);
$('burn').addEventListener('change', (e) =>
  say($('burnTxt'), (e.target as HTMLInputElement).checked ? 'burn.on' : 'burn.off'),
);

// Files: text-like ones open in the editor, anything else is sent as an encrypted file.
const codeExt =
  /\.(rs|py|js|ts|tsx|jsx|go|java|kt|swift|c|h|cpp|cs|rb|php|sh|zsh|fish|sql|json|yaml|yml|toml|html|css|vue|lua)$/i;
// Text typed before a file is attached becomes the file's note, and comes back when the file goes.
function setFile(f: File | null) {
  if (f && !file) {
    $('note').value = $('txt').value;
    $('txt').value = '';
  }
  if (!f && file) {
    $('txt').value = $('note').value;
    $('note').value = '';
  }
  file = f;
  if (f) {
    raw($('fname'), f.name);
    say($('fsize'), f.type ? 'file.info' : 'file.infoNoType', { size: () => size(f.size), type: f.type });
  }
  refresh();
  checkFile();
  if (!f) $('txt').focus();
}
// Inserts at the cursor through the browser's own editing, so Cmd/Ctrl+Z removes it.
function insertText(s: string) {
  const t = $('txt');
  t.focus();
  if (!document.execCommand('insertText', false, s)) {
    t.setRangeText(s, t.selectionStart, t.selectionEnd, 'end');
    t.dispatchEvent(new Event('input', { bubbles: true }));
  }
}
async function take(f: File | null | undefined) {
  if (!f) return;
  if (view !== 'create') goNew();
  const isMd = /\.(md|markdown)$/i.test(f.name),
    isCode = codeExt.test(f.name);
  if ((isMd || isCode || /\.(txt|log|csv)$/i.test(f.name) || f.type.startsWith('text/')) && f.size < 2e6) {
    const s = await f.text();
    setFile(null);
    // Into an empty editor the file sets the format; into typed text it keeps the user's choice.
    if ($('txt').value) {
      insertText(s);
    } else {
      lang = isCode ? f.name.split('.').pop()!.toLowerCase() : '';
      $('txt').value = s;
      getFmt(isMd ? 2 : isCode ? 3 : 1);
      refresh();
    }
    checkText($('txt').value);
  } else setFile(f);
}
$('note').addEventListener('input', checkFile);
$('fdrop').addEventListener('click', () => setFile(null));
$('pick').addEventListener('change', (e) => {
  take((e.target as HTMLInputElement).files![0]);
  (e.target as HTMLInputElement).value = '';
});
let depth = 0;
addEventListener('dragenter', (e) => {
  if (e.dataTransfer?.types.includes('Files')) {
    depth++;
    $('over').classList.add('on');
  }
});
addEventListener('dragleave', () => {
  if (--depth <= 0) {
    depth = 0;
    $('over').classList.remove('on');
  }
});
// Only file drags are ours: dragged text keeps its default drop into the editor.
const hasFiles = (e: DragEvent) => !!e.dataTransfer?.types.includes('Files');
addEventListener('dragover', (e) => {
  if (hasFiles(e)) e.preventDefault();
});
addEventListener('drop', (e) => {
  depth = 0;
  $('over').classList.remove('on');
  if (hasFiles(e)) {
    e.preventDefault();
    take(e.dataTransfer!.files[0]);
  }
});
// Office apps put a picture next to the copied text. The text is what the user meant.
addEventListener('paste', (e) => {
  const d = e.clipboardData,
    f = d?.files[0];
  if (f && !d!.getData('text/plain')) {
    e.preventDefault();
    take(f);
  }
});

const b64 = (a: Uint8Array) =>
  btoa(String.fromCharCode(...a))
    .replace(/\+/g, '-')
    .replace(/\//g, '_')
    .replace(/=+$/, '');
function unb64(s: string) {
  if (!/^[A-Za-z0-9_-]{43}$/.test(s)) return null;
  const b = atob(s.replace(/-/g, '+').replace(/_/g, '/') + '=');
  return Uint8Array.from(b, (c) => c.charCodeAt(0));
}

// Payload v2, see docs/api.md. Upload: 0x02, flags, [salt], IV, AES-GCM ciphertext.
// The envelope inside is a 4-byte JSON length, the JSON, the content, then zero padding.
const VERSION = 2,
  F_PASS = 1;
const overhead = (pass: string | boolean) => 2 + (pass ? 16 : 0) + 12 + 16;
// Buckets hide the exact size and add at most 12.5%. Never pad past what the server accepts.
function padded(x: number, room: number) {
  const B = Math.max(1024, 2 ** (Math.ceil(Math.log2(x)) - 3));
  return Math.max(x, Math.min(Math.ceil(x / B) * B, room));
}
// With a passphrase, K = HKDF(L || PBKDF2(passphrase)). Without one, K = L.
async function aesKey(L: Uint8Array<ArrayBuffer>, pass: string, salt: Uint8Array<ArrayBuffer>, use: KeyUsage) {
  if (!pass) return crypto.subtle.importKey('raw', L, 'AES-GCM', false, [use]);
  const pk = await crypto.subtle.importKey('raw', enc.encode(pass.normalize('NFC')), 'PBKDF2', false, ['deriveBits']);
  const P = new Uint8Array(
    await crypto.subtle.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt, iterations: 600000 }, pk, 256),
  );
  const ikm = new Uint8Array(64);
  ikm.set(L);
  ikm.set(P, 32);
  const hk = await crypto.subtle.importKey('raw', ikm, 'HKDF', false, ['deriveKey']);
  return crypto.subtle.deriveKey(
    { name: 'HKDF', hash: 'SHA-256', salt, info: enc.encode('bobine-enc-v2') },
    hk,
    { name: 'AES-GCM', length: 256 },
    false,
    [use],
  );
}
async function seal(meta: Meta, bytes: Uint8Array, pass: string) {
  const j = enc.encode(JSON.stringify(meta));
  const plain = new Uint8Array(padded(4 + j.length + bytes.length, cfg.max_size - overhead(pass)));
  new DataView(plain.buffer).setUint32(0, j.length);
  plain.set(j, 4);
  plain.set(bytes, 4 + j.length);
  const L = crypto.getRandomValues(new Uint8Array(32)),
    iv = crypto.getRandomValues(new Uint8Array(12));
  const salt = pass ? crypto.getRandomValues(new Uint8Array(16)) : new Uint8Array(0);
  const head = new Uint8Array([VERSION, pass ? F_PASS : 0]);
  const k = await aesKey(L, pass, salt, 'encrypt');
  const ct = new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv, additionalData: head }, k, plain));
  const body = new Uint8Array(2 + salt.length + 12 + ct.length);
  body.set(head);
  body.set(salt, 2);
  body.set(iv, 2 + salt.length);
  body.set(ct, 14 + salt.length);
  return { body, key: b64(L), token: await readToken(L) };
}
// The server stores a hash of this token. It proves the reader has the key without revealing it.
async function readToken(raw: Uint8Array) {
  const p = enc.encode('bobine-read-v1'),
    b = new Uint8Array(p.length + raw.length);
  b.set(p);
  b.set(raw, p.length);
  return b64(new Uint8Array(await crypto.subtle.digest('SHA-256', b)));
}
// Reads the clear header. Throws 'version' or 'damaged'.
function header(buf: ArrayBuffer): Header {
  const b = new Uint8Array(buf);
  if (b.length < 1 || b[0] !== VERSION) throw 'version';
  // A 1-byte upload has no flags byte: undefined & 1 is 0, and the length check below rejects it.
  const pass = (b[1]! & F_PASS) !== 0,
    s = pass ? 16 : 0;
  if (b.length < 2 + s + 12 + 16 || b[1]! & ~F_PASS) throw 'damaged';
  return {
    pass,
    head: b.subarray(0, 2),
    salt: b.subarray(2, 2 + s),
    iv: b.subarray(2 + s, 14 + s),
    ct: b.subarray(14 + s),
  };
}
// Throws 'key' when decryption fails, 'damaged' when the envelope is unreadable.
async function unseal(L: Uint8Array<ArrayBuffer>, h: Header, pass: string) {
  let p: Uint8Array<ArrayBuffer>;
  try {
    const k = await aesKey(L, pass, h.salt, 'decrypt');
    p = new Uint8Array(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: h.iv, additionalData: h.head }, k, h.ct));
  } catch (e) {
    throw 'key';
  }
  try {
    const n = new DataView(p.buffer).getUint32(0);
    if (4 + n > p.length) throw 0;
    const m: Meta = JSON.parse(new TextDecoder('utf-8', { fatal: true }).decode(p.subarray(4, 4 + n)));
    if (
      m.v !== 2 ||
      !['text', 'markdown', 'code', 'file'].includes(m.format) ||
      !Number.isSafeInteger(m.size) ||
      m.size < 0 ||
      4 + n + m.size > p.length
    )
      throw 0;
    return { m, body: p.subarray(4 + n, 4 + n + m.size) };
  } catch (e) {
    throw 'damaged';
  }
}

function err(k?: Key | '', v?: Vars) {
  if (k) say($('err'), k, v);
  else raw($('err'), '');
  $('err').hidden = !k;
}
// Limits come from the server. The defaults match its own, and its 413 has the last word.
let cfg: Config = { max_size: 10485760, allow_never: true, create_token_required: false },
  tooBig = false;
const loadCfg = (): Promise<void> =>
  fetch('/api/config')
    .then((r) => (r.ok ? r.json() : null))
    .then((c: Partial<Config> | null) => {
      if (!c) return;
      if (c.max_size! > 0) cfg.max_size = c.max_size!;
      if (c.allow_never === false) {
        cfg.allow_never = false;
        $('exp').classList.add('nonever');
        if (getExp() === 3) getExp(2);
      }
      cfg.create_token_required = c.create_token_required === true;
      checkFile();
    })
    .catch(() => {});
const cfgReady = loadCfg();
// The upload password stays in memory, and on this device only when the user asks.
let ctoken = '';
try {
  ctoken = localStorage.getItem('createToken') || '';
} catch (e) {}
// fetch refuses a header with other characters, and the server only accepts printable ASCII.
const okToken = (t: string) => /^[\x20-\x7e]+$/.test(t);
function forgetToken() {
  ctoken = '';
  try {
    localStorage.removeItem('createToken');
  } catch (e) {}
}
if (ctoken && !okToken(ctoken)) forgetToken();
function askAuth(e?: Key) {
  show('auth');
  if (e) say($('aerr'), e);
  else raw($('aerr'), '');
  $('aerr').hidden = !e;
  $('apw').value = '';
  $('apw').focus();
}
function saveAuth() {
  const v = $('apw').value;
  if (!v) {
    say($('aerr'), 'auth.empty');
    $('aerr').hidden = false;
    $('apw').focus();
    return;
  }
  if (!okToken(v)) {
    say($('aerr'), 'auth.wrong');
    $('aerr').hidden = false;
    $('apw').select();
    return;
  }
  ctoken = v;
  try {
    $('aremember').checked ? localStorage.setItem('createToken', v) : localStorage.removeItem('createToken');
  } catch (e) {}
  show('create');
  make();
}
$('ago').addEventListener('click', saveAuth);
$('apw').addEventListener('keydown', (e) => {
  if (e.key === 'Enter') {
    e.preventDefault();
    saveAuth();
  }
});
$('aback').addEventListener('click', () => show('create'));
// Retry-After is in seconds. Returns a function, so the phrase follows a language switch.
function later(r: Response) {
  // Without the header, parseInt gives NaN and the vague phrase is used.
  const s = parseInt(r.headers.get('Retry-After')!, 10);
  if (!(s > 0)) return () => t('when.moment');
  return s < 90 ? () => rel(s, 'second') : () => rel(Math.ceil(s / 60), 'minute');
}

function buildMeta(n: number) {
  const f = fmtNow(),
    m: Meta = { v: 2, size: n, format: f.toLowerCase() as Format };
  const t = $('title').value.trim() || autoTitle();
  if (t) m.title = t;
  if (file) {
    m.name = file.name;
    m.mime = file.type || 'application/octet-stream';
    if ($('note').value.trim()) m.note = $('note').value;
  }
  if (f === 'Code' && lang) {
    const l = ALIAS[lang] || lang;
    m.lang = LONG[l] || l;
  }
  return m;
}
// Upload size before padding. Padding never pushes it over the limit.
const sealedSize = (m: Meta, n: number, pass: string | boolean) =>
  4 + enc.encode(JSON.stringify(m)).length + n + overhead(pass);
const sealed = (n: number) => sealedSize(buildMeta(n), n, !!$('pass').value);
// Exact bytes when rounding would print the same number twice.
const tooLarge = (n: number): [Key, Vars] => {
  const s = (x: number) => (size(n) === size(cfg.max_size) ? t('bytes', { n: x }) : size(x));
  return [file ? 'err.bigFile' : 'err.bigText', { size: () => s(n), max: () => s(cfg.max_size) }];
};
const NOTE_MAX = 100000;
function checkFile() {
  tooBig = !!file && sealed(file.size) > cfg.max_size;
  if (tooBig) err(...tooLarge(file!.size));
  else err('');
  $('make').disabled = tooBig;
}
function checkText(text: string) {
  const n = enc.encode(text).length,
    over = sealed(n) > cfg.max_size;
  if (over) err(...tooLarge(n));
  return !over;
}
async function make() {
  if (busy) return;
  const text = $('txt').value;
  if (!file && !text.trim()) {
    err('err.empty');
    $('txt').focus();
    return;
  }
  if (!crypto.subtle) return err('err.https');
  if (file ? tooBig : !checkText(text)) return;
  if (file && $('note').value.length > NOTE_MAX) return err('err.noteLong', { max: NOTE_MAX });
  if (cfg.create_token_required && !ctoken) return askAuth();
  busy = true;
  err('');
  const pass = $('pass').value;
  const btn = $('make');
  btn.disabled = true;
  say(btn, pass ? 'make.derive' : 'make.encrypt');
  try {
    const bytes = file ? new Uint8Array(await file.arrayBuffer()) : enc.encode(text);
    const f = fmtNow(),
      m = buildMeta(bytes.length),
      ttl = m.title;
    const burn = $('burn').checked,
      e = getExp();
    const j = await upload(m, bytes, pass, burn, e);
    if ('fail' in j) {
      if (j.fail === 'auth') return askAuth('auth.wrong');
      if (j.fail === 'rate') return err('err.rate', { when: later(j.r!) });
      if (j.fail === 'full') return err('err.full');
      if (j.fail === 'big') return err(...tooLarge(bytes.length));
      if (j.fail === 'net') return err('err.net');
      if (j.fail === 'confirm') return err('err.confirm');
      // The server explains in English only.
      if (j.se && LANG === 'en') {
        raw($('err'), j.se);
        $('err').hidden = false;
        return;
      }
      return err('err.refused');
    }
    made = { id: j.id, token: j.delete_token, link: j.link };
    const w = () => t(('dur.' + exps[e]) as Key);
    const u = $('url');
    u.textContent = location.origin + '/' + j.id;
    const k = document.createElement('span');
    k.textContent = '#' + j.key;
    u.append(k);
    if (ttl) raw($('sum'), ttl);
    else say($('sum'), 'made.untitled');
    say($('sum2'), burn ? (e === 3 ? 'made.burn' : 'made.burnAfter') : e === 3 ? 'made.kept' : 'made.after', { w });
    const n = file?.size;
    facts($('sum3'), [
      [('fmt.' + f.toLowerCase()) as Key],
      file ? sz(n!) : ['chars', { n: text.length }],
      ...(pass ? [['fact.pass'] as Fact] : []),
    ]);
    $('linkrow').hidden = $('keynote').hidden = false;
    $('passnote').hidden = !pass;
    askDel(0);
    resetEditor();
    if (location.pathname !== '/' || location.hash) history.replaceState(null, '', '/');
    show('created');
  } catch (x) {
    err('err.create');
  } finally {
    busy = false;
    btn.disabled = tooBig;
    say(btn, 'make');
  }
}
// The one create path, shared by the editor and the WebMCP tool. It never touches the screen.
async function upload(m: Meta, bytes: Uint8Array, pass: string, burn: boolean, e: number): Promise<Sent> {
  const { body, key, token } = await seal(m, bytes, pass);
  const h: Record<string, string> = { 'Content-Type': 'application/octet-stream', 'X-Read-Token': token };
  if (ctoken) h['X-Create-Token'] = ctoken;
  let r: Response;
  try {
    r = await fetch(`/api/pastes?expires=${secs[e]}&burn=${burn ? 1 : 0}&protected=${pass ? 1 : 0}`, {
      method: 'POST',
      headers: h,
      body,
    });
  } catch (x) {
    return { fail: 'net' };
  }
  if (r.status === 401) {
    forgetToken();
    cfg.create_token_required = true;
    return { fail: 'auth' };
  }
  if (r.status === 429) return { fail: 'rate', r };
  if (r.status === 507) return { fail: 'full' };
  // Our limit was wrong, so read the server's again before saying what it is.
  if (r.status === 413) {
    await loadCfg();
    return { fail: 'big' };
  }
  if (!r.ok) return { fail: 'refused', se: (await r.json().catch(() => null))?.error };
  const j: Created = await r.json();
  // A new paste stays pending, and unreadable, until confirmed. No confirm, no link.
  if (!(await confirmPaste(j.id, j.delete_token))) return { fail: 'confirm' };
  return { ...j, key, link: location.origin + '/' + j.id + '#' + key };
}
// Confirming twice is harmless, so network errors, 429 and 5xx are retried. 404 means the paste is gone.
async function confirmPaste(id: string, token: string) {
  for (let i = 0; i < 4; i++) {
    if (i) await new Promise((r) => setTimeout(r, [0, 300, 800, 1500][i]));
    try {
      const r = await fetch('/api/pastes/' + id + '/confirm', { method: 'POST', headers: { 'X-Delete-Token': token } });
      if (r.ok) return true;
      if (r.status === 404) return false;
    } catch (e) {}
  }
  return false;
}
function resetEditor() {
  $('title').value = '';
  $('txt').value = '';
  $('note').value = '';
  lang = '';
  file = null;
  $('burn').checked = false;
  say($('burnTxt'), 'burn.off');
  $('pass').value = '';
  getFmt(0);
  preview = false;
  getMode(0);
  refresh();
  checkFile();
}
$('make').addEventListener('click', make);
addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && view === 'create') {
    e.preventDefault();
    make();
  }
});

// Delete asks once in the footer, then calls the API.
function askDel(step: number, msg?: Key) {
  $('ask').hidden = step !== 1 && !msg;
  if (msg || step === 1) say($('ask'), msg || 'del.ask');
  else raw($('ask'), '');
  say($('del'), step === 1 ? 'del.yes' : 'del.now');
  $('del').hidden = step === 2;
  $('delno').hidden = step !== 1;
}
$('delno').addEventListener('click', () => askDel(0));
$('del').addEventListener('click', async () => {
  if ($('delno').hidden) return askDel(1);
  $('del').disabled = true;
  try {
    const r = await fetch('/api/pastes/' + made!.id, { method: 'DELETE', headers: { 'X-Delete-Token': made!.token } });
    if (r.status !== 204 && r.status !== 404) throw 0;
    $('linkrow').hidden = $('keynote').hidden = true;
    say($('sum2'), r.status === 204 ? 'made.deleted' : 'made.gone');
    askDel(2);
  } catch (e) {
    askDel(1, 'del.fail');
  } finally {
    $('del').disabled = false;
  }
});

function copy(btn: HTMLElement, s: string) {
  // Keep the width while the label changes, so the button does not jump.
  btn.style.minWidth ||= `${btn.getBoundingClientRect().width}px`;
  const back = () =>
    setTimeout(() => {
      say(btn, btn.dataset.k as Key);
      btn.style.minWidth = '';
    }, 1500);
  navigator.clipboard.writeText(s).then(
    () => {
      say(btn, 'copied');
      back();
    },
    () => {
      say(btn, 'copy.fail');
      back();
    },
  );
}
$('copy').addEventListener('click', (e) => copy(e.currentTarget as HTMLElement, made!.link!));
$('rcopy').addEventListener('click', (e) => copy(e.currentTarget as HTMLElement, cur!.text));
$('dl').addEventListener('click', () => {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([cur!.body], { type: cur!.m.mime || 'application/octet-stream' }));
  a.download = cur!.m.name || 'download';
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(a.href), 10000);
});

function facts(el: HTMLElement, list: Fact[]) {
  for (const s of el.children as HTMLCollectionOf<HTMLElement>) said.delete(s);
  el.textContent = '';
  for (const x of list) {
    const s = document.createElement('span');
    Array.isArray(x) ? say(s, ...x) : raw(s, x);
    el.append(s);
  }
}
function left(at: number | null): Fact {
  if (at == null) return ['exp.none'];
  const s = at - Date.now() / 1000;
  const [v, u]: [number, Intl.RelativeTimeFormatUnit] =
    s < 3600
      ? [Math.max(1, Math.floor(s / 60)), 'minute']
      : s < 86400
        ? [Math.floor(s / 3600), 'hour']
        : [Math.floor(s / 86400), 'day'];
  return ['exp.in', { rel: () => rel(v, u) }];
}

function msg(k: string, v?: Vars) {
  say($('mtitle'), ('msg.' + k) as Key);
  say($('mtext'), ('msg.' + k + '.x') as Key, { when: () => t('when.moment'), ...v });
  show('msg');
}
const busyMsg = (r: Response) => msg('busy', { when: later(r) });

// nav counts routes, so an answer for a page the user already left is ignored.
let nav = 0;
async function route() {
  const n = ++nav;
  const p = location.pathname;
  if (p === '/') return show('create');
  const m = /^\/([0-9A-Za-z]{10})$/.exec(p);
  if (!m) return msg('gone');
  const id = m[1]!,
    k = location.hash.slice(1);
  // An opened burn paste has no key in the address bar any more, so its id is enough.
  if (cur && cur.id === id && (cur.k === k || (cur.meta.burn && !k))) return showRead(cur);
  // Bytes already fetched for a passphrase retry: the server may have deleted them.
  if (pending?.buf && pending.id === id && pending.k === k) {
    pending.n = n;
    return askPass();
  }
  if (!k) return msg('nokey');
  const raw = unb64(k);
  if (!raw) return msg('badkey');
  if (!crypto.subtle) return msg('insecure');
  const token = await readToken(raw);
  if (n !== nav) return;
  show('');
  let meta: PasteMeta;
  try {
    const r = await fetch('/api/pastes/' + id + '/meta', { headers: { 'X-Read-Token': token } });
    if (n !== nav) return;
    if (r.status === 404) return msg('gone');
    if (r.status === 429) return busyMsg(r);
    if (!r.ok) throw 0;
    meta = await r.json();
  } catch (e) {
    return n === nav && msg('net');
  }
  if (n !== nav) return;
  pending = { id, k, raw, token, meta, n, buf: null };
  // Asking first means a typo cannot cost the only read of a burn paste.
  if (meta.protected) askPass();
  else if (meta.burn) show('burn');
  else openPaste('');
}
// Only called while a paste is pending: after route() sets it, or from its own form.
function askPass(e?: Key) {
  const { meta, buf } = pending!;
  say($('ptitle'), meta.burn ? 'burn.title' : 'pp.title');
  say($('ptext'), !meta.burn ? 'pp.text' : buf ? 'pp.burnFetched' : 'pp.burnText');
  if (e) say($('perr'), e);
  else raw($('perr'), '');
  $('perr').hidden = !e;
  $('pgo').disabled = $('ppw').disabled = false;
  say($('pgo'), 'pp.open');
  show('pass');
  $('ppw').select();
  $('ppw').focus();
}
function submitPass() {
  const v = $('ppw').value;
  if (!v) {
    say($('perr'), 'pp.empty');
    $('perr').hidden = false;
    return $('ppw').focus();
  }
  $('pgo').disabled = $('ppw').disabled = true;
  say($('pgo'), 'make.derive');
  openPaste(v);
}
$('pgo').addEventListener('click', submitPass);
$('ppw').addEventListener('keydown', (e) => {
  if (e.key === 'Enter') {
    e.preventDefault();
    submitPass();
  }
});
async function openPaste(pass: string) {
  const p = pending!,
    { id, k, raw, token, meta } = p;
  // A burn paste is gone from the server once read, so it is shown even if the user moved on.
  const stale = () => !meta.burn && p.n !== nav;
  if (!p.buf) {
    // A second click must not send a second read: the first one burns the paste, and the second gets 404.
    if (p.reading) return;
    p.reading = true;
    try {
      const r = await fetch('/api/pastes/' + id, { headers: { 'X-Read-Token': token } });
      if (stale()) return;
      if (r.status === 404) return msg('gone');
      if (r.status === 429) return busyMsg(r);
      if (!r.ok) throw 0;
      p.buf = await r.arrayBuffer();
    } catch (e) {
      return stale() || msg('net');
    } finally {
      p.reading = false;
    }
  }
  let h: Header;
  try {
    h = header(p.buf);
  } catch (e) {
    return stale() || msg(e as string);
  }
  // The meta flag only lets the page ask early. The payload's own flag decides.
  if (h.pass && !pass) return stale() || askPass();
  try {
    const { m, body } = await unseal(raw, h, h.pass ? pass : '');
    const text = m.format === 'file' ? '' : new TextDecoder().decode(body);
    if (stale()) return;
    if (pending === p) pending = null;
    showRead({ id, k, meta, m, body, text });
  } catch (e) {
    if (stale()) return;
    if (e === 'key' && h.pass) return askPass('pp.wrong');
    msg(e === 'key' ? 'key' : 'damaged');
  }
}
$('openit').addEventListener('click', () => {
  if (pending) openPaste('');
});

function showRead(p: Read) {
  cur = p;
  const { m, meta, body, text } = p,
    f = m.format;
  const ttl = m.title || (f === 'file' ? m.name || '' : '');
  raw($('rtitle'), ttl);
  $('rtitle').hidden = !ttl;
  for (const x of ['r-md', 'r-src', 'r-code', 'r-file', 'r-notebox']) $(x).hidden = true;
  $('mdv').hidden = f !== 'markdown';
  $('rcopy').hidden = f === 'file';
  const exp: Fact = meta.burn ? ['read.burned'] : left(meta.expires_at);
  const name: Fact = [('fmt.' + f) as Key];
  facts($('rmeta'), [name, exp, sz(body.length)]);
  show('read');
  // The key is useless once a burn paste is read, so keep it out of the history.
  if (meta.burn && location.hash) history.replaceState(null, '', location.pathname);
  if (f === 'text') {
    $('r-src').textContent = text;
    $('r-src').hidden = false;
  } else if (f === 'markdown') {
    getMdv(0);
    $('r-src').textContent = text;
    $('r-md').hidden = false;
    paintMd($('r-md'), text).then((ok) => {
      if (!ok && cur === p) {
        getMdv(1);
        $('r-md').hidden = true;
        $('r-src').hidden = false;
      }
    });
  } else if (f === 'code') {
    $('r-code').hidden = false;
    const lines: Fact = ['lines', { n: text.split('\n').length }];
    facts($('rmeta'), [name, exp, lines, sz(body.length)]);
    paintCode($('r-code'), text, m.lang).then((l) => {
      if (l && cur === p) facts($('rmeta'), [l, exp, lines, sz(body.length)]);
    });
  } else {
    if (m.name) raw($('r-fname'), m.name);
    else say($('r-fname'), 'read.unnamed');
    say($('r-finfo'), 'read.fileInfo', { size: () => size(body.length), type: m.mime || (() => t('read.noType')) });
    $('r-file').hidden = false;
    // Plain text only: links in a note stay inert.
    const note = typeof m.note === 'string' ? m.note : '';
    raw($('r-note'), note);
    $('r-notebox').hidden = !note.trim();
  }
}

function show(v: string) {
  view = v;
  delete document.documentElement.dataset.boot;
  for (const x of document.querySelectorAll<HTMLElement>('section[data-v]'))
    x.classList.toggle('on', x.dataset.v === v);
  let any = false;
  for (const x of document.querySelectorAll<HTMLElement>('footer [data-v]')) {
    x.hidden = x.dataset.v !== v;
    any ||= x.dataset.v === v;
  }
  document.querySelector('footer')!.hidden = !any;
  if (v === 'create') $('txt').focus();
}
function goNew(e?: Event) {
  e?.preventDefault();
  if (location.pathname !== '/' || location.hash) history.pushState(null, '', '/');
  show('create');
}
document.addEventListener('click', (e) => {
  const a = (e.target as Element).closest('a[data-new]');
  if (a && !e.metaKey && !e.ctrlKey && !e.shiftKey) goNew(e);
});
addEventListener('popstate', route);

function setTheme(t: string) {
  const r = document.documentElement;
  if (t === 'system') delete r.dataset.theme;
  else r.dataset.theme = t;
  for (const b of $('theme').children as HTMLCollectionOf<HTMLElement>)
    b.setAttribute('aria-pressed', b.dataset.t === t);
  try {
    t === 'system' ? localStorage.removeItem('theme') : localStorage.setItem('theme', t);
  } catch (e) {}
}
$('theme').addEventListener('click', (e) => {
  const b = (e.target as Element).closest('button');
  if (b) setTheme(b.dataset.t!);
});
{
  let t: string | null = null;
  try {
    t = localStorage.getItem('theme');
  } catch (e) {}
  setTheme(t === 'light' || t === 'dark' ? t : 'system');
}

// Switching language redraws the text in place, so nothing typed, created or opened is lost.
function applyStatic() {
  for (const el of document.querySelectorAll<HTMLElement>('[data-k]'))
    if (!el._t) el.textContent = t(el.dataset.k as Key);
  for (const el of document.querySelectorAll<HTMLElement>('[data-ka]'))
    for (const p of el.dataset.ka!.split(';')) {
      const [a, k] = p.split(':');
      el.setAttribute(a!, t(k as Key));
    }
}
async function setLang(l: string) {
  if (l === LANG || !(await loadLang(l).catch(() => null))) return;
  document.cookie =
    'bobine_lang=' +
    l +
    '; Path=/; Max-Age=31536000; SameSite=Lax' +
    (location.protocol === 'https:' ? '; Secure' : '');
  useLang(l);
  applyStatic();
  for (const el of said) if (el._t && el.isConnected) el.textContent = t(...el._t);
  for (const g of segs) g(g());
  for (const b of $('langs').children as HTMLCollectionOf<HTMLElement>)
    b.setAttribute('aria-pressed', b.dataset.l === l);
  $('langsel').value = l;
  refresh();
}
$('langs').addEventListener('click', (e) => {
  const b = (e.target as Element).closest('button');
  if (b) setLang(b.dataset.l!);
});
$('langsel').addEventListener('change', (e) => setLang((e.target as HTMLSelectElement).value));

refresh();
route();
// WebMCP lets an AI agent in the browser call tools on this page. It is experimental,
// so browsers without it never fetch the tool code.
if ('modelContext' in document)
  cfgReady
    .then(() => import('./webmcp.ts'))
    .then((w) =>
      w.register({
        cfg: () => cfg,
        hasToken: () => !!ctoken,
        sealedSize,
        detect,
        upload,
        shown: () => (view === 'read' ? cur : null),
      }),
    )
    .catch(() => {});
