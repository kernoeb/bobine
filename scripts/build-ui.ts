// Builds ui/ into dist/: dist/index.html is the page, dist/X is served at /assets/X,
// with X.br and X.gz next to every text file. Run: bun install && bun scripts/build-ui.ts
import { cpSync, existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { brotliCompressSync, constants, gzipSync } from 'node:zlib';

const root = join(import.meta.dir, '..');
const ui = join(root, 'ui');
const dist = join(root, 'dist');
const THEME_TAG = '<script src="/assets/theme.ts"></script>';
const MARKER = '<!--bobine:public-->';
// Served at the site root by fixed name (see docs/api.md). Bun cannot resolve them, so they skip the bundler.
const ROOT_FILES = ['favicon.ico', 'apple-touch-icon.png', 'manifest.webmanifest', 'robots.txt', 'llms.txt'];
// Served under /assets/ by fixed name: the preview image and the manifest icons.
const FIXED_ASSETS = ['og.png', 'icon-192.png', 'icon-512.png'];
const ROOT_LINK = new RegExp(
  `<link [^>]*href="/(?:${ROOT_FILES.map((f) => f.replace('.', '\\.')).join('|')})"[^>]*>\\n?`,
  'g',
);

function fail(msg: string): never {
  console.error('build-ui: ' + msg);
  process.exit(1);
}

if (!existsSync(join(root, 'node_modules'))) fail('run bun install first');
rmSync(dist, { recursive: true, force: true });

// Bun cannot resolve the absolute /assets/ URLs the page uses, so it builds a copy with relative ones.
// theme.ts leaves the bundle: Bun would merge it into the deferred module and the saved theme would flash.
// The copy sits inside the project so npm imports resolve from node_modules.
const stage = mkdtempSync(join(root, '.ui-stage-'));
// decode-named-character-reference's browser build writes innerHTML outside any Trusted Types policy.
// The copy in the stage shares tt.ts with app.ts, so the page creates its policy only once.
const noRawHtml: Bun.BunPlugin = {
  name: 'trusted-types-entities',
  setup(b) {
    b.onResolve({ filter: /^decode-named-character-reference$/ }, () => ({ path: join(stage, 'entity.ts') }));
  },
};
let rootLinks = '';
let inputs: string[] = [];
const dictChunk: Record<string, string> = {};
try {
  let html = readFileSync(join(ui, 'index.html'), 'utf8');
  if (!html.includes(THEME_TAG)) fail('ui/index.html no longer has ' + THEME_TAG);
  if (!html.includes(MARKER)) fail('ui/index.html no longer has ' + MARKER);
  rootLinks = (html.match(ROOT_LINK) ?? []).join('').replace(/\n/g, '');
  html = html.replace(ROOT_LINK, '').replace(THEME_TAG, '').replaceAll('"/assets/', '"./');
  writeFileSync(join(stage, 'index.html'), html);
  for (const f of readdirSync(ui)) if (/\.(ts|css|svg)$/.test(f)) cpSync(join(ui, f), join(stage, f));
  cpSync(join(ui, 'i18n'), join(stage, 'i18n'), { recursive: true });
  const page = await Bun.build({
    entrypoints: [join(stage, 'index.html')],
    outdir: dist,
    minify: true,
    splitting: true,
    naming: { entry: '[name].[ext]', chunk: '[name]-[hash].[ext]', asset: '[name]-[hash].[ext]' },
    publicPath: '/assets/',
    metafile: true,
    // micromark ships a development build with extra checks; this picks the production one.
    define: { 'process.env.NODE_ENV': '"production"' },
    plugins: [noRawHtml],
  });
  if (!page.success) fail(page.logs.map(String).join('\n'));
  inputs = Object.keys(page.metafile?.inputs ?? {});
  // The page's own dictionary is a lazy chunk; each page preloads its own so the script never waits for it.
  for (const o of page.outputs) {
    const m = /^(fr|es)-[a-z0-9]+\.js$/.exec(relative(dist, o.path));
    if (m) dictChunk[m[1]] = relative(dist, o.path);
  }
} finally {
  rmSync(stage, { recursive: true, force: true });
}

const theme = await Bun.build({
  entrypoints: [join(ui, 'theme.ts')],
  outdir: dist,
  minify: true,
  naming: '[name]-[hash].[ext]',
});
if (!theme.success) fail(theme.logs.map(String).join('\n'));
const themeFile = relative(dist, theme.outputs[0].path);

// The theme script must run before the stylesheet applies, so it goes first in <head>.
const indexPath = join(dist, 'index.html');
let out = readFileSync(indexPath, 'utf8');
const css = out.indexOf('<link rel="stylesheet"');
if (css < 0) fail('no stylesheet link in the built page');
out = out.slice(0, css) + rootLinks + `<script src="/assets/${themeFile}"></script>` + out.slice(css);
out = out.replace(/\n\s*/g, '');
if (!out.includes(MARKER)) fail('the build dropped ' + MARKER);

// One page per language, with the static text already translated, so nothing changes after first paint.
const LANGS = ['en', 'fr', 'es'];
const dicts: Record<string, Record<string, unknown>> = {};
for (const l of LANGS) dicts[l] = (await import(join(ui, 'i18n', l + '.ts'))).default;
for (const l of LANGS) {
  for (const k of Object.keys(dicts.en)) if (!(k in dicts[l])) fail(`ui/i18n/${l}.ts has no key ${k}`);
  for (const k of Object.keys(dicts[l])) if (!(k in dicts.en)) fail(`ui/i18n/${l}.ts has an unknown key ${k}`);
}
const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
for (const l of LANGS) {
  const d = dicts[l];
  const t = (k: string) => {
    if (typeof d[k] !== 'string') fail(`static key ${k} is missing or not plain text in ${l}.ts`);
    return d[k] as string;
  };
  const page = await new HTMLRewriter()
    .on('html', { element: (e) => void e.setAttribute('lang', l) })
    .on('[data-k]', { element: (e) => void e.setInnerContent(t(e.getAttribute('data-k')!)) })
    .on('[data-ka]', {
      element: (e) => {
        for (const pair of e.getAttribute('data-ka')!.split(';')) {
          const [a, k] = pair.split(':');
          e.setAttribute(a, t(k));
        }
      },
    })
    .on('[data-auto]', {
      element: (e) => void e.setInnerContent(`${esc(t('fmt.auto'))} <i>(${esc(t('fmt.text'))})</i>`, { html: true }),
    })
    .on('#langs button', {
      element: (e) => void e.setAttribute('aria-pressed', String(e.getAttribute('data-l') === l)),
    })
    .on('#langsel option', {
      element: (e) =>
        void (e.getAttribute('value') === l ? e.setAttribute('selected', '') : e.removeAttribute('selected')),
    })
    .on('head', {
      element: (e) => {
        if (l === 'en') return;
        if (!dictChunk[l]) fail('no dictionary chunk for ' + l);
        e.append(`<link rel="modulepreload" crossorigin href="/assets/${dictChunk[l]}">`, { html: true });
      },
    })
    .transform(new Response(out))
    .text();
  if (!page.includes(MARKER)) fail('the translation dropped ' + MARKER);
  // Pages live at /{id}, so a relative URL would break. Only "/" (the New links) and the root files may sit outside /assets/.
  for (const [, url] of page.matchAll(/\s(?:src|href)="([^"]*)"/g)) {
    if (url !== '/' && !ROOT_FILES.includes(url.slice(1)) && !url.startsWith('/assets/'))
      fail('URL outside /assets/ in the built page: ' + url);
  }
  writeFileSync(l === 'en' ? indexPath : join(dist, `index.${l}.html`), page);
}

for (const f of [...ROOT_FILES, ...FIXED_ASSETS]) {
  if (!existsSync(join(ui, 'static', f))) fail('missing ui/static/' + f);
  cpSync(join(ui, 'static', f), join(dist, f));
}

// One licence text per bundled package, read from node_modules.
const pkgs = new Set<string>();
for (const i of inputs) {
  const m = /node_modules\/((?:@[^/]+\/)?[^/]+)\//.exec(i);
  if (m) pkgs.add(m[1]);
}
if (!pkgs.has('micromark') || !pkgs.has('dompurify') || !pkgs.has('@speed-highlight/core'))
  fail('bundled package list looks wrong: ' + [...pkgs].join(', '));
let licences = "Third-party code bundled in this site's scripts, loaded only when a paste needs it.\n";
for (const p of [...pkgs].sort()) {
  const dir = join(root, 'node_modules', p);
  const meta = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
  const files = readdirSync(dir)
    .filter((f) => /^(licen[sc]e|copying)/i.test(f))
    .sort();
  if (!files.length) fail('no licence file in node_modules/' + p);
  licences += `\n${'='.repeat(72)}\n${p} ${meta.version} (${meta.license})\n${'='.repeat(72)}\n`;
  for (const f of files) licences += '\n' + readFileSync(join(dir, f), 'utf8').trim() + '\n';
}
writeFileSync(join(dist, 'LICENSES.txt'), licences);

const files = (dir: string): string[] =>
  readdirSync(dir).flatMap((n) => (statSync(join(dir, n)).isDirectory() ? files(join(dir, n)) : [join(dir, n)]));

const rows: [string, number, number | null, number | null][] = [];
for (const file of files(dist).sort()) {
  if (!/\.(html|js|css|svg|json|txt|webmanifest|ico)$/.test(file)) {
    rows.push([relative(dist, file), statSync(file).size, null, null]);
    continue;
  }
  const raw = readFileSync(file);
  const gz = gzipSync(raw, { level: 9 });
  const br = brotliCompressSync(raw, {
    params: {
      [constants.BROTLI_PARAM_QUALITY]: constants.BROTLI_MAX_QUALITY,
      [constants.BROTLI_PARAM_SIZE_HINT]: raw.length,
    },
  });
  if (gz.length < raw.length) writeFileSync(file + '.gz', gz);
  if (br.length < raw.length) writeFileSync(file + '.br', br);
  rows.push([
    relative(dist, file),
    raw.length,
    gz.length < raw.length ? gz.length : null,
    br.length < raw.length ? br.length : null,
  ]);
}

const w = Math.max(4, ...rows.map((r) => r[0].length));
const cell = (n: number | null) => (n === null ? '-' : String(n)).padStart(9);
console.log('file'.padEnd(w), '      raw', '     gzip', '   brotli');
for (const [name, raw, gz, br] of rows) console.log(name.padEnd(w), cell(raw), cell(gz), cell(br));
const sum = (i: 1 | 2 | 3) => rows.reduce((t, r) => t + ((r[i] as number | null) ?? r[1]), 0);
console.log('total'.padEnd(w), cell(sum(1)), cell(sum(2)), cell(sum(3)));
