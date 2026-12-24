import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const root = path.resolve(import.meta.dirname, '..');
const archive = path.resolve(root, '../../target/release/libclick_ffi.a');
if (!fs.existsSync(archive)) throw new Error(`missing release archive ${archive}`);
const expectedArchiveSha256 = 'b429d5bd26ee585d1dd4fc125338b927c64ac57e09b56fe893af28dbe823b325';
const archiveSha256 = createHash('sha256').update(fs.readFileSync(archive)).digest('hex');
if (archiveSha256 !== expectedArchiveSha256) {
  throw new Error(`release archive SHA-256 ${archiveSha256} does not match ${expectedArchiveSha256}`);
}
const temporary = fs.mkdtempSync(path.join(os.tmpdir(), 'click-node-consumer-'));
let tarball;
try {
  const pack = JSON.parse(execFileSync('npm', ['pack', '--json', '--ignore-scripts'], {
    cwd: root, encoding: 'utf8',
  }))[0];
  tarball = path.join(root, pack.filename);
  const packageJson = {
    private: true,
    scripts: { test: 'node consumer.js' },
    dependencies: { '@click-rs/native': `file:${tarball}` },
  };
  fs.writeFileSync(path.join(temporary, 'package.json'), `${JSON.stringify(packageJson, null, 2)}\n`);
  fs.writeFileSync(path.join(temporary, 'consumer.js'), `
    'use strict';
    const assert = require('node:assert/strict');
    const click = require('@click-rs/native');
    const callback = new click.CommandCallback((context) => {
      context.stdout('consumer');
      return 42n;
    });
    const command = new click.CommandBuilder('consumer')
      .configure({ help: 'Consumer command.', addHelpOption: true })
      .callback(callback)
      .finish();
    callback.close();
    const root = new click.GroupBuilder('root')
      .configure({ help: 'Consumer root.', subcommandMetavar: 'ACTION' })
      .command(command, { name: 'run', aliases: ['r'] })
      .finish();
    command.close();
    const result = root.invoke({ argv: ['r'], env: {}, cwd: '/' });
    const value = result.value();
    assert.equal(result.stdout().toString(), 'consumer');
    assert.equal(value.read(), 42n);
    value.close(); result.close(); root.close();
  `);
  execFileSync('npm', ['install', '--ignore-scripts'], { cwd: temporary, stdio: 'inherit' });
  const installed = path.join(temporary, 'node_modules/@click-rs/native');
  execFileSync('npm', ['run', 'build', '--', `--click_ffi_static=${archive}`], {
    cwd: installed, stdio: 'inherit',
  });
  execFileSync('npm', ['test'], { cwd: temporary, stdio: 'inherit' });
  process.stdout.write('Extracted package consumer passed\n');
} finally {
  if (tarball) fs.rmSync(tarball, { force: true });
  fs.rmSync(temporary, { recursive: true, force: true });
}
