'use strict';

const assert = require('node:assert/strict');
const path = require('node:path');
const test = require('node:test');
const { Worker } = require('node:worker_threads');

test('Worker environments build and invoke isolated callback graphs concurrently', async () => {
  const packagePath = path.resolve(__dirname, '..');
  const source = `
    const { parentPort, workerData } = require('node:worker_threads');
    const click = require(workerData);
    const command = new click.CommandBuilder('worker').callback((context) => {
      context.stdout('worker-out');
      return context.adapterId;
    }).finish();
    const result = command.invoke({ env: { WORKER: '1' }, cwd: '/worker' });
    const value = result.value();
    parentPort.postMessage({ output: result.stdout().toString(), value: value.read().toString() });
    value.close(); result.close(); command.close();
  `;
  const run = () => new Promise((resolve, reject) => {
    const worker = new Worker(source, { eval: true, workerData: packagePath });
    worker.once('message', resolve);
    worker.once('error', reject);
    worker.once('exit', (code) => { if (code !== 0) reject(new Error(`Worker exited with ${code}`)); });
  });
  const results = await Promise.all([run(), run(), run(), run()]);
  assert.equal(results.length, 4);
  assert.ok(results.every(({ output, value }) => output === 'worker-out' && BigInt(value) > 0n));
});

test('Worker environment teardown drains unclosed callback graphs and native references', async () => {
  const packagePath = path.resolve(__dirname, '..');
  const source = `
    const { parentPort, workerData } = require('node:worker_threads');
    const click = require(workerData);
    const callback = new click.CommandCallback(() => 'teardown');
    const leaf = new click.CommandBuilder('leaf').callback(callback).finish();
    const root = new click.GroupBuilder('root')
      .command(leaf, { name: 'run', aliases: ['r'] })
      .finish();
    const result = root.invoke({ argv: ['r'] });
    parentPort.postMessage(result.value().read());
  `;
  await new Promise((resolve, reject) => {
    const worker = new Worker(source, { eval: true, workerData: packagePath });
    worker.once('message', (value) => assert.equal(value, 'teardown'));
    worker.once('error', reject);
    worker.once('exit', (code) => code === 0 ? resolve() : reject(new Error(`Worker exited with ${code}`)));
  });
});
