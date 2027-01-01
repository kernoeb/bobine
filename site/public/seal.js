// Encrypts as the app does (docs/api.md, no passphrase), so the demo shows real bytes.
export async function seal(text, key) {
  const enc = new TextEncoder();
  const content = enc.encode(text);
  const facts = enc.encode(JSON.stringify({ v: 2, size: content.length, format: 'text' }));
  const length = 4 + facts.length + content.length;
  const bucket = Math.max(1024, 2 ** (Math.ceil(Math.log2(length)) - 3));
  const plain = new Uint8Array(Math.ceil(length / bucket) * bucket);
  new DataView(plain.buffer).setUint32(0, facts.length);
  plain.set(facts, 4);
  plain.set(content, 4 + facts.length);

  const head = new Uint8Array([2, 0]);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const aes = await crypto.subtle.importKey('raw', key, 'AES-GCM', false, ['encrypt']);
  const sealed = await crypto.subtle.encrypt({ name: 'AES-GCM', iv, additionalData: head }, aes, plain);
  return new Uint8Array([...head, ...iv, ...new Uint8Array(sealed)]);
}

// The raw bytes as Latin-1 text, with a dot for those that have no visible character.
// Only the start: the box shows a few lines and hides the rest.
export const show = (bytes) => String.fromCharCode(...bytes.subarray(0, 640)).replace(/[\x00-\x20\x7f-\xa0\xad]/g, '·');
