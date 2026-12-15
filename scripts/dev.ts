// Builds ui/, starts the server, and rebuilds ui/ after each save. Run: bun dev [--open]
import { readdirSync, statSync, watch } from 'node:fs';
import { join } from 'node:path';
import { parseArgs } from 'node:util';

const { open } = parseArgs({ options: { open: { type: 'boolean' } } }).values;

const root = join(import.meta.dir, '..');
const ui = join(root, 'ui');

// On macOS the build's own copy of ui/ sends change events, so compare sizes and save times.
function state() {
  return readdirSync(ui, { recursive: true, encoding: 'utf8' })
    .sort()
    .map((f) => {
      const s = statSync(join(ui, f), { throwIfNoEntry: false });
      return s?.isFile() ? `${f}:${s.size}:${s.mtimeMs}` : '';
    })
    .join('\n');
}
let built = state();

async function build() {
  built = state();
  const p = Bun.spawn(['bun', 'scripts/build-ui.ts'], { cwd: root, stdout: 'ignore', stderr: 'inherit' });
  const ok = (await p.exited) === 0;
  console.log(ok ? 'dev: ui/ built, reload the page' : 'dev: build failed, waiting for the next change');
  return ok;
}

// The server needs dist/ to compile, so the first build must pass.
if (!(await build())) process.exit(1);

const server = Bun.spawn(['cargo', 'run'], {
  cwd: root,
  // Cargo drops its colours when its output is piped.
  env: { ...process.env, ...(process.stderr.isTTY && { CARGO_TERM_COLOR: 'always' }) },
  stdout: 'inherit',
  stderr: 'pipe',
});
for (const s of ['SIGINT', 'SIGTERM'] as const) process.on(s, () => server.kill('SIGTERM'));

function ready(addr: string) {
  const url = 'http://' + addr.replace(/^(0\.0\.0\.0|\[::\])(?=:)/, 'localhost');
  console.log(`\ndev: ${url}\n`);
  if (!open) return;
  const cmd = { darwin: ['open'], win32: ['cmd', '/c', 'start'] }[process.platform as string] ?? ['xdg-open'];
  try {
    Bun.spawn([...cmd, url], { stdio: ['ignore', 'ignore', 'ignore'] });
  } catch {
    console.error('dev: cannot open a browser, use the link above');
  }
}

// Passes the server's output through, and finds the address it listens on.
async function relay() {
  const text = new TextDecoder();
  let seen: string | null = '';
  for await (const chunk of server.stderr) {
    process.stderr.write(chunk);
    if (seen === null) continue;
    seen += text.decode(chunk, { stream: true });
    const addr = /^bobine \S+ listening on (\S+) .*\n/m.exec(seen)?.[1];
    if (!addr) continue;
    seen = null;
    ready(addr);
  }
}
const output = relay();

let timer: Timer | undefined;
let queue: Promise<unknown> = Promise.resolve();
watch(ui, { recursive: true }, () => {
  // One save can send several events. Builds run one at a time because each one empties dist/.
  clearTimeout(timer);
  timer = setTimeout(() => {
    queue = queue.then(() => state() !== built && build());
  }, 100);
});

const code = await server.exited;
await output;
process.exit(code);
