import { execFileSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const root = path.resolve(import.meta.dirname, '..');
const headerPath = path.join(root, 'include/click.h');
const expectedHeader = '0d1573d15426de95682b0b0206b9453f3cac5c73f450781feeb309f223dfb187';
const actualHeader = crypto.createHash('sha256').update(fs.readFileSync(headerPath)).digest('hex');
if (actualHeader !== expectedHeader) {
  throw new Error(`frozen click.h drift: expected ${expectedHeader}, found ${actualHeader}`);
}
const header = fs.readFileSync(headerPath, 'utf8');
const symbols = [...header.matchAll(/^(?:ClickResult|void) (click_[a-z0-9_]+)\s*\(/gm)]
  .map((match) => match[1])
  .filter((name) => name !== 'click_test_force_panic');
if (symbols.length !== 48 || new Set(symbols).size !== symbols.length) {
  throw new Error(`expected 48 unique frozen Click symbols, found ${symbols.length}`);
}
const addon = fs.readFileSync(path.join(root, 'src/addon.cc'), 'utf8');
const nativeOnlySymbols = new Set([
  // JavaScript never needs a public arbitrary-copy operation: every returned
  // native buffer is copied privately by BufferGuard before native free.
  'click_buffer_copy',
]);
const unaccounted = symbols.filter((name) => !nativeOnlySymbols.has(name) && !addon.includes(name));
if (unaccounted.length !== 0)
  throw new Error(`unaccounted frozen Click symbols: ${unaccounted.join(', ')}`);
const dryRun = JSON.parse(execFileSync('npm', ['pack', '--dry-run', '--json', '--ignore-scripts'], {
  cwd: root, encoding: 'utf8',
}))[0];
const files = dryRun.files.map((file) => file.path);
for (const forbidden of ['node_modules/', 'build/', 'coverage/', 'test/']) {
  if (files.some((file) => file.startsWith(forbidden)))
    throw new Error(`package includes forbidden path ${forbidden}`);
}
for (const required of [
  'binding.gyp', 'index.js', 'index.d.ts', 'include/click.h', 'src/addon.cc',
  'examples/demo.js', 'scripts/install.js',
]) {
  if (!files.includes(required)) throw new Error(`package is missing ${required}`);
}
process.stdout.write(`Package, frozen-header, and ${symbols.length}-symbol checks passed\n`);
