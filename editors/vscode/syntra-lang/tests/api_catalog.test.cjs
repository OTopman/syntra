const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const extensionRoot = path.resolve(__dirname, '..');
const completion = fs.readFileSync(path.join(extensionRoot, 'src', 'completion.ts'), 'utf8');
const hover = fs.readFileSync(path.join(extensionRoot, 'src', 'hover.ts'), 'utf8');
const docs = [
  fs.readFileSync(path.join(extensionRoot, '..', '..', '..', 'docs', 'stdlib', 'math-and-file.md'), 'utf8'),
  fs.readFileSync(path.join(extensionRoot, '..', '..', '..', 'docs', 'stdlib', 'system-and-io.md'), 'utf8'),
  fs.readFileSync(path.join(extensionRoot, '..', '..', '..', 'docs', 'stdlib', 'concurrency-primitives.md'), 'utf8'),
].join('\n');

for (const api of ['readText', 'writeText', 'timeMs', 'monotonicMs', 'getEnv', 'sleep(ms)', 'isDone']) {
  assert.ok(completion.includes(api) || hover.includes(api) || docs.includes(api), `supported API ${api} should be documented or completed`);
}

for (const unsupported of ['read_to_string', 'write_string', 'time_now_ms', 'sleep_ms', 'wait_idle', 'cancel()']) {
  assert.ok(!completion.includes(unsupported), `completion catalog must not offer unsupported API ${unsupported}`);
  assert.ok(!hover.includes(unsupported), `hover catalog must not document unsupported API ${unsupported}`);
  assert.ok(!docs.includes(unsupported), `standard library guides must not document unsupported API ${unsupported}`);
}

assert.match(docs, /Task\.spawn` starts a separate OS thread per task/);
assert.match(docs, /bounded worker and queue limits/);
process.stdout.write('Standard-library documentation and editor catalogs match the current API names.\n');
