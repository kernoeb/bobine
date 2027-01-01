import { seal, show } from './seal.js';

const text = document.querySelector('#text');
const stored = document.querySelector('#stored');
const size = document.querySelector('#size');
const base64 = document.querySelector('#key').textContent.replace(/-/g, '+').replace(/_/g, '/');
const key = Uint8Array.from(atob(base64), (c) => c.charCodeAt(0));
const number = new Intl.NumberFormat(document.documentElement.lang);

let last = 0;
async function update() {
  const turn = ++last;
  const bytes = await seal(text.value, key);
  if (turn !== last) return;
  stored.textContent = show(bytes);
  size.textContent = number.format(bytes.length);
}
text.addEventListener('input', update);
// A reload can keep the visitor's own text in the box.
if (text.value !== text.defaultValue) update();

const copy = document.querySelector('#copy');
copy.hidden = !navigator.clipboard;
copy.addEventListener('click', async () => {
  await navigator.clipboard.writeText(document.querySelector('#command').textContent);
  const label = copy.textContent;
  if (label === copy.dataset.done) return;
  copy.textContent = copy.dataset.done;
  setTimeout(() => (copy.textContent = label), 1500);
});
