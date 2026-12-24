'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');
const click = require('..');

test('GC during callback and retained graph/result ownership remain safe', () => {
  assert.equal(typeof global.gc, 'function');
  let calls = 0;
  const before = click._testing.stats();
  click._testing.prepareDeferred(32);
  let garbage = Array.from({ length: 32 }, (_, index) => new click.CommandBuilder(`garbage-${index}`));
  let leaf = new click.CommandBuilder('leaf').callback(() => {
    garbage = null;
    global.gc();
    click._testing.finalizePrepared();
    calls += 1;
    return 7n;
  }).finish();
  const root = new click.GroupBuilder('root').command(leaf).finish();
  leaf.close(); leaf = null;
  global.gc();
  const result = root.invoke({ argv: ['leaf'] });
  const afterInvoke = click._testing.stats();
  assert.equal(afterInvoke.deferredFinalizers - before.deferredFinalizers, 32n);
  assert.equal(afterInvoke.drainedFinalizers - before.drainedFinalizers, 32n);
  root.close();
  global.gc();
  const value = result.value();
  assert.equal(value.read(), 7n);
  assert.equal(calls, 1);
  value.close(); result.close();
  global.gc();
});

test('callback userdata native drop is exact after retained graph and result release', () => {
  const before = click._testing.stats().callbackDrops;
  const adapter = new click.CommandCallback(() => null);
  const command = new click.CommandBuilder('drop').callback(adapter).finish();
  adapter.close();
  assert.equal(click._testing.stats().callbackDrops, before);
  const result = command.invoke();
  command.close();
  assert.equal(click._testing.stats().callbackDrops, before);
  result.close();
  assert.equal(click._testing.stats().callbackDrops, before + 1n);
});
