// Writes public/<language>/index.html for each language of texts.ts.
import { copyFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { seal, show } from './public/seal.js';
import { texts, type Texts } from './texts.ts';

const here = (file: string) => new URL(file, import.meta.url);
const site = 'https://getbobine.pages.dev';
const repo = 'https://github.com/kernoeb/bobine';
const command = 'docker run -d --name bobine -p 8080:8080 -v bobine-data:/data ghcr.io/kernoeb/bobine:latest';
const languages = Object.keys(texts) as (keyof typeof texts)[];
const locales = { en: 'en_GB', fr: 'fr_FR', es: 'es_ES' };

// The logo, with its thread carried on past the edge of the page.
const waves = 'c5 1.3 10 1.3 15 0s10-1.3 15 0'.repeat(16);
const spool = `<svg class="spool" viewBox="0 0 24 24" aria-hidden="true"><path class="thread" pathLength="1" d="M15.5 8.6c3.4 0 4.9 2.4 3.5 4.8s-1.9 7.2 4.5 8.9${waves}"/><rect x="3.5" y="3" width="14" height="3.2" rx="1.6"/><rect x="3.5" y="17.8" width="14" height="3.2" rx="1.6"/><rect x="5.5" y="6.2" width="10" height="11.6"/><path class="cut" d="M5.5 9.6h10M5.5 12h10M5.5 14.4h10"/></svg>`;

const app = (lang: string, t: Texts) => ({
  '@context': 'https://schema.org',
  '@type': 'SoftwareApplication',
  name: 'Bobine',
  description: t.description,
  applicationCategory: 'UtilitiesApplication',
  operatingSystem: 'Linux, Docker',
  url: `${site}/${lang}/`,
  image: `${site}/social-${lang}.png`,
  downloadUrl: `${repo}/releases/latest`,
  license: `${repo}/blob/main/LICENSE`,
  inLanguage: lang,
  offers: { '@type': 'Offer', price: 0, priceCurrency: 'EUR' },
});

async function page(lang: keyof typeof texts, t: Texts) {
  const key = crypto.getRandomValues(new Uint8Array(32));
  const bytes = await seal(t.sample, key);
  const size = new Intl.NumberFormat(lang).format(bytes.length);
  return `<!doctype html>
<html lang="${lang}">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${t.title}</title>
<meta name="description" content="${t.description}">
<link rel="canonical" href="${site}/${lang}/">
${languages.map((l) => `<link rel="alternate" hreflang="${l}" href="${site}/${l}/">`).join('\n')}
<link rel="alternate" hreflang="x-default" href="${site}/">
<meta property="og:type" content="website">
<meta property="og:site_name" content="Bobine">
<meta property="og:locale" content="${locales[lang]}">
${languages
  .filter((l) => l !== lang)
  .map((l) => `<meta property="og:locale:alternate" content="${locales[l]}">`)
  .join('\n')}
<meta property="og:title" content="${t.title}">
<meta property="og:description" content="${t.description}">
<meta property="og:image" content="${site}/social-${lang}.png">
<meta property="og:image:width" content="2560">
<meta property="og:image:height" content="1280">
<meta property="og:image:alt" content="${t.editorAlt}">
<meta property="og:url" content="${site}/${lang}/">
<meta name="twitter:card" content="summary_large_image">
<meta name="theme-color" content="#ffffff" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="#0e0e0f" media="(prefers-color-scheme: dark)">
<link rel="icon" href="/favicon.ico" sizes="32x32">
<link rel="icon" href="/logo.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="/apple-touch-icon.png">
<script type="application/ld+json">${JSON.stringify(app(lang, t))}</script>
<link rel="preload" href="/schibsted.woff2" as="font" type="font/woff2" crossorigin>
<link rel="stylesheet" href="/style.css">
<script src="/queue.js" defer></script>
<script async src="/s/main.js"></script>
<script src="/demo.js" type="module"></script>
</head>
<body>
<header>
  <h1 class="wrap">${spool}<span>bobine</span></h1>
  <div class="intro wrap">
    <p class="lead">${t.lead}</p>
    <p class="go"><a class="button" href="#install">${t.install}</a><a href="${repo}">${t.source}</a></p>
  </div>
</header>

<main>
  <section class="wrap demo">
    <div>
      <label for="text">${t.write}</label>
      <textarea id="text" maxlength="600" spellcheck="false" autocomplete="off">${t.sample}</textarea>
      <p>${t.local}</p>
    </div>
    <div>
      <h2>${t.stored}</h2>
      <div class="bytes" id="stored" aria-hidden="true">${Bun.escapeHTML(show(bytes))}</div>
      <p>${t.size[0]}<span id="size">${size}</span>${t.size[1]}</p>
    </div>
    <div class="link">
      <h2>${t.link}</h2>
      <code>https://bin.example.com/a1B2c3D4e5#<b id="key">${Buffer.from(key).toString('base64url')}</b></code>
      <p>${t.key}</p>
    </div>
  </section>

  <section class="wrap screens">
    <h2>${t.screens[0]}</h2>
    <p>${t.screens[1]}</p>
    <div class="stage">
      <img src="/editor-${lang}.webp" width="2280" height="1480" loading="lazy" alt="${t.editorAlt}">
      <img src="/reader-${lang}.webp" width="2280" height="1480" loading="lazy" alt="${t.readerAlt}">
    </div>
  </section>

  <section class="wrap facts">
${t.facts.map(([title, text]) => `    <div><h3>${title}</h3><p>${text}</p></div>`).join('\n')}
  </section>

  <section class="wrap install" id="install">
    <h2>${t.install}</h2>
    <p>${t.image}</p>
    <div class="run"><pre><code id="command">${command}</code></pre><button class="button" id="copy" type="button" data-done="${t.copied}">${t.copy}</button></div>
    <p>${t.proxy}</p>
    <p class="more"><a href="${repo}/blob/main/compose.yaml">${t.compose}</a> <a href="${repo}#configuration">${t.settings}</a></p>
  </section>
</main>

<footer class="wrap">
${t.origin ? `  <p>${t.origin}</p>\n` : ''}  <div>
    <p><a href="${repo}">GitHub</a> <a href="${repo}/releases">${t.versions}</a> <a href="${repo}/issues">${t.report}</a></p>
    <nav aria-label="${t.language}">${languages.map((l) => (l === lang ? `<span aria-current="page">${t.name}</span>` : `<a href="/${l}/" lang="${l}" hreflang="${l}">${texts[l].name}</a>`)).join(' ')}</nav>
  </div>
</footer>
</body>
</html>
`;
}

for (const lang of languages) {
  mkdirSync(here(`public/${lang}/`), { recursive: true });
  writeFileSync(here(`public/${lang}/index.html`), await page(lang, texts[lang]));
}
for (const file of ['static/favicon.ico', 'static/apple-touch-icon.png', 'logo.svg'])
  copyFileSync(here(`../ui/${file}`), here(`public/${file.replace('static/', '')}`));

const alternates = [...languages.map((l) => [l, `${site}/${l}/`]), ['x-default', `${site}/`]]
  .map(([l, url]) => `    <xhtml:link rel="alternate" hreflang="${l}" href="${url}"/>`)
  .join('\n');
writeFileSync(
  here('public/sitemap.xml'),
  `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">
${languages.map((l) => `  <url>\n    <loc>${site}/${l}/</loc>\n${alternates}\n  </url>`).join('\n')}
</urlset>
`,
);
writeFileSync(here('public/robots.txt'), `User-agent: *\nAllow: /\n\nSitemap: ${site}/sitemap.xml\n`);
