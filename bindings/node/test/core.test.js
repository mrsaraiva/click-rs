'use strict';

const assert = require('node:assert/strict');
const test = require('node:test');
const click = require('..');

function canonical(callback) {
  const leaf = new click.CommandBuilder('greet')
    .help('Greet somebody.')
    .boolOption('--loud', { help: 'Use uppercase output.' })
    .stringArgument('name', { help: 'Name to greet.', required: true })
    .callback(callback)
    .finish();
  const root = new click.GroupBuilder('demo')
    .help('Canonical Click Node demo.')
    .command(leaf)
    .finish();
  return { leaf, root };
}

test('canonical nested invocation returns value and authoritative ordered events', () => {
  const identities = [];
  const { leaf, root } = canonical((context) => {
    identities.push([context.adapterId, context.generation, context.contextId]);
    context.stdout('out-1');
    context.stderr('err-2');
    context.stdout('out-3');
    return 'complete';
  });
  leaf.close();
  const result = root.invoke({
    programName: 'demo', argv: ['greet', '--loud', 'Ada'], env: { LANG: 'C' }, cwd: '/work',
  });
  assert.equal(result.outcome, click.Outcome.Completed);
  assert.equal(result.exitCode, 0);
  assert.equal(result.stdout().toString(), 'out-1out-3');
  assert.equal(result.stderr().toString(), 'err-2');
  assert.equal(result.combined().toString(), 'out-1err-2out-3');
  assert.deepEqual(result.events().map(({ sequence, stream, origin, bytes }) => [sequence, stream, origin, bytes.toString()]), [
    [0n, click.OutputStream.Stdout, click.OutputOrigin.CommandCallback, 'out-1'],
    [1n, click.OutputStream.Stderr, click.OutputOrigin.CommandCallback, 'err-2'],
    [2n, click.OutputStream.Stdout, click.OutputOrigin.CommandCallback, 'out-3'],
  ]);
  assert.equal(identities.length, 1);
  assert.ok(identities[0].every((value) => typeof value === 'bigint' && value > 0n));
  const value = result.value();
  assert.equal(value.read(), 'complete');
  value.close(); result.close(); root.close();
});

test('command, help, and parse error expose copied opaque snapshots', () => {
  const { leaf, root } = canonical(() => null);
  const commandSnapshot = root.snapshot();
  const commandBytes = commandSnapshot.bytes();
  assert.ok(commandBytes.length > 0);
  const help = root.invoke({ argv: ['--help'] });
  assert.equal(help.outcome, click.Outcome.Help);
  const helpSnapshot = help.snapshot();
  const helpBytes = helpSnapshot.bytes();
  assert.ok(helpBytes.length > 0);
  const error = root.invoke({ argv: ['missing'] });
  assert.equal(error.outcome, click.Outcome.Error);
  assert.notEqual(error.exitCode, 0);
  const errorSnapshot = error.snapshot();
  const errorBytes = errorSnapshot.bytes();
  assert.ok(errorBytes.length > 0);
  assert.notDeepEqual(commandBytes, helpBytes);
  assert.notDeepEqual(helpBytes, errorBytes);
  help.close(); error.close(); root.close(); leaf.close();
  commandBytes.fill(0); helpBytes.fill(0); errorBytes.fill(0);
  assert.ok(commandSnapshot.bytes().some((byte) => byte !== 0));
  assert.ok(helpSnapshot.bytes().some((byte) => byte !== 0));
  assert.ok(errorSnapshot.bytes().some((byte) => byte !== 0));
});

test('explicit exit commits prior callback output', () => {
  const command = new click.CommandBuilder('stop').callback((context) => {
    context.stdout('before-exit');
    context.exit(23);
  }).finish();
  const result = command.invoke({ argv: [] });
  assert.equal(result.outcome, click.Outcome.ExplicitExit);
  assert.equal(result.exitCode, 23);
  assert.equal(result.stdout().toString(), 'before-exit');
  result.close(); command.close();
});

test('explicit exit rejects coercive and non-finite codes', () => {
  for (const code of [1.5, NaN, Infinity, -1, 256]) {
    const command = new click.CommandBuilder('bad-exit').callback((context) => {
      context.exit(code);
    }).finish();
    assert.throws(() => command.invoke(), /integer from 0 through 255/);
    command.close();
  }
});

test('callback exceptions preserve strict identity after native cleanup', () => {
  const marker = { exact: true };
  const command = new click.CommandBuilder('fail').callback(() => { throw marker; }).finish();
  assert.throws(() => command.invoke(), (error) => error === marker);
  command.close();
});

test('Promise callback results are rejected synchronously', () => {
  const command = new click.CommandBuilder('async').callback(async () => 'later').finish();
  assert.throws(() => command.invoke(), /synchronously/);
  command.close();
});

test('rejected Promise callbacks do not escape as process-level unhandled rejections', async () => {
  const command = new click.CommandBuilder('async-reject').callback(() => {
    const promise = Promise.reject(new Error('late'));
    Object.defineProperty(promise, 'catch', { value: null });
    Object.defineProperty(promise, 'then', { value: null });
    return promise;
  }).finish();
  assert.throws(() => command.invoke(), /synchronously/);
  await new Promise((resolve) => setImmediate(resolve));
  command.close();
});

test('callback scopes tombstone and close is rejected while active', () => {
  let captured;
  let detachedStdout;
  let command;
  command = new click.CommandBuilder('scope').callback((context) => {
    captured = context;
    detachedStdout = context.stdout;
    assert.throws(() => command.close(), /active command callback/);
    return null;
  }).finish();
  const result = command.invoke();
  assert.throws(() => captured.stdout('late'), /outside its synchronous scope/);
  captured = null;
  global.gc?.();
  assert.throws(() => detachedStdout('later'), /outside its synchronous scope/);
  result.close(); command.close();
});

test('same Function receives independent native adapter identities', () => {
  const adapters = [];
  const callback = (context) => { adapters.push(context.adapterId); return null; };
  const first = new click.CommandBuilder('first').callback(callback).finish();
  const second = new click.CommandBuilder('second').callback(callback).finish();
  const firstResult = first.invoke();
  const secondResult = second.invoke();
  assert.equal(adapters.length, 2);
  assert.notEqual(adapters[0], adapters[1]);
  firstResult.close(); secondResult.close(); first.close(); second.close();
});

test('one explicit CommandCallback retains one identity across command nodes', () => {
  const adapters = [];
  const adapter = new click.CommandCallback((context) => { adapters.push(context.adapterId); return null; });
  const first = new click.CommandBuilder('first').callback(adapter).finish();
  const second = new click.CommandBuilder('second').callback(adapter).finish();
  adapter.close();
  const firstResult = first.invoke();
  const secondResult = second.invoke();
  assert.deepEqual(adapters, [adapters[0], adapters[0]]);
  firstResult.close(); secondResult.close(); first.close(); second.close();
});

test('supported callback scalar values round-trip without JS Number precision loss', () => {
  const cases = [
    [null, null],
    [true, true],
    [-17, -17n],
    [9223372036854775807n, 9223372036854775807n],
    ['text', 'text'],
  ];
  for (const [input, expected] of cases) {
    const command = new click.CommandBuilder('value').callback(() => input).finish();
    const result = command.invoke();
    const value = result.value();
    assert.deepEqual(value.read(), expected);
    value.close(); result.close(); command.close();
  }
});

test('standalone ClickValue owns scalar and byte inputs', () => {
  const source = Buffer.from([0, 255, 4]);
  const value = click.ClickValue.from(source);
  source[0] = 9;
  assert.deepEqual(value.read(), Buffer.from([0, 255, 4]));
  value.close();
  const arrayBufferValue = click.ClickValue.from(Uint8Array.from([5, 6]).buffer);
  assert.deepEqual(arrayBufferValue.read(), Buffer.from([5, 6]));
  arrayBufferValue.close();
  assert.throws(() => new click.ClickValue(), /cannot be constructed directly/);
  if (typeof SharedArrayBuffer !== 'undefined') {
    assert.throws(
      () => click.ClickValue.from(Buffer.from(new SharedArrayBuffer(4))),
      /SharedArrayBuffer/,
    );
    assert.throws(() => click.ClickValue.from(new SharedArrayBuffer(4)), /SharedArrayBuffer/);
  }
});

test('non-finite, fractional, and unsafe Number values are rejected before integer conversion', () => {
  for (const input of [NaN, Infinity, -Infinity, 1.5, Number.MAX_VALUE]) {
    assert.throws(() => click.ClickValue.from(input), /safe integer/);
    const command = new click.CommandBuilder('number').callback(() => input).finish();
    assert.throws(() => command.invoke(), /safe integer/);
    command.close();
  }
});

test('native errors use the public ClickError class', () => {
  assert.throws(
    () => new click.CommandBuilder(''),
    (error) => error instanceof click.ClickError && error.code === click.ClickErrorCode.InvalidArgument,
  );
  assert.throws(
    () => click._testing.result(12345),
    (error) => error instanceof click.ClickError && error.code === click.ClickErrorCode.AbiMismatch,
  );
  assert.throws(
    () => click._testing.malformedBuffer(),
    (error) => error instanceof click.ClickError && error.code === click.ClickErrorCode.AbiMismatch,
  );
  for (let variant = 0; variant < 7; variant += 1) {
    assert.throws(
      () => click._testing.malformedEvent(variant),
      (error) => error instanceof click.ClickError && error.code === click.ClickErrorCode.AbiMismatch,
    );
  }
});

test('builder and invocation inputs reject JavaScript coercions', () => {
  assert.throws(() => new click.CommandBuilder('x').boolOption('--flag', { required: 1 }), /boolean/);
  assert.throws(() => new click.CommandBuilder('x').stringArgument('name', { required: 'yes' }), /boolean/);
  const command = new click.CommandBuilder('x').callback(() => null).finish();
  for (const pathFlavor of [1.5, '1', true, 3]) {
    assert.throws(() => command.invoke({ pathFlavor }), /pathFlavor/);
  }
  for (const maxEvents of [-1, 1.5, '2']) {
    assert.throws(() => command.invoke({ maxEvents }), /maxEvents/);
  }
  command.close();
});

test('atomic command configuration preserves explicit false and nullable text semantics', () => {
  const builder = new click.CommandBuilder('configured')
    .configure({
      help: 'before', epilog: '', shortHelp: 'short', optionsMetavar: 'FLAGS',
      deprecated: 'use configured-v2', addHelpOption: false, noArgsIsHelp: false,
      hidden: true, allowExtraArgs: true, allowInterspersedArgs: false,
      ignoreUnknownOptions: true,
    })
    .configure({ help: null, deprecated: null });
  const command = builder.callback(() => null).finish();
  const help = command.invoke({ argv: ['--help'] });
  assert.notEqual(help.outcome, click.Outcome.Help);
  assert.throws(() => builder.configure({ help: 'late' }), /closed/);
  help.close(); command.close();
});

test('empty help and cleared help remain distinct native configuration states', () => {
  const empty = new click.CommandBuilder('same').help('').finish();
  const cleared = new click.CommandBuilder('same').help(null).finish();
  assert.notDeepEqual(empty.snapshot().bytes(), cleared.snapshot().bytes());
  empty.close(); cleared.close();
});

test('atomic configuration rejects unknown keys, coercions, null metavars, and embedded NUL', () => {
  const command = new click.CommandBuilder('config-errors');
  assert.throws(() => command.configure({ mystery: true }), /unknown key mystery/);
  assert.throws(() => command.configure({ hidden: 1 }), /must be a boolean/);
  assert.throws(() => command.configure({ optionsMetavar: null }), /must be a string/);
  assert.throws(
    () => command.configure({ epilog: 'bad\0epilog' }),
    (error) => error instanceof click.ClickError && error.code === click.ClickErrorCode.InvalidArgument,
  );
  command.configure({ help: 'still usable' }).close();
});

test('group registrations own aliases and execute every spelling', () => {
  let calls = 0;
  const leaf = new click.CommandBuilder('original').callback(() => { calls += 1; return null; }).finish();
  const root = new click.GroupBuilder('root')
    .configure({ help: 'root help', epilog: '', shortHelp: 'root', subcommandMetavar: 'ACTION', hidden: false })
    .command(leaf, { name: 'run', aliases: ['r', 'execute'] })
    .finish();
  leaf.close();
  for (const name of ['run', 'r', 'execute']) {
    const result = root.invoke({ argv: [name] });
    assert.equal(result.outcome, click.Outcome.Completed);
    result.close();
  }
  assert.equal(calls, 3);
  root.close();
});

test('failed group patches and duplicate registrations are transactional', () => {
  const leaf = new click.CommandBuilder('leaf').callback(() => null).finish();
  const group = new click.GroupBuilder('root').configure({ help: 'before' });
  assert.throws(
    () => group.configure({ invokeWithoutCommand: true, subcommandRequired: true }),
    (error) => error instanceof click.ClickError && error.code === click.ClickErrorCode.InvalidArgument,
  );
  group.command(leaf, { name: 'run', aliases: ['r'] });
  assert.throws(
    () => group.command(leaf, { name: 'other', aliases: ['r'] }),
    (error) => error instanceof click.ClickError && error.code === click.ClickErrorCode.InvalidArgument,
  );
  const root = group.finish();
  const result = root.invoke({ argv: ['r'] });
  assert.equal(result.outcome, click.Outcome.Completed);
  result.close(); root.close(); leaf.close();
});

test('registration inputs reject missing names, non-string aliases, and unknown keys', () => {
  const leaf = new click.CommandBuilder('leaf').finish();
  const group = new click.GroupBuilder('root');
  assert.throws(() => group.command(leaf, { aliases: ['r'] }), /name is required/);
  assert.throws(() => group.command(leaf, { name: 'run', aliases: [1] }), /array of strings/);
  assert.throws(() => group.command(leaf, { name: 'run', extra: true }), /unknown key extra/);
  group.close(); leaf.close();
});

test('Bytes are rejected as command callback results by ABI v1', () => {
  const command = new click.CommandBuilder('bytes').callback(() => Buffer.from('no')).finish();
  assert.throws(() => command.invoke(), /unsupported command callback return value/);
  command.close();
});

test('callback output limit failures surface synchronously', () => {
  const command = new click.CommandBuilder('limited').callback((context) => {
    context.stdout('four');
    return null;
  }).finish();
  assert.throws(() => command.invoke({ maxBytes: 3n }), /stdout write failed/);
  command.close();
});

test('Snapshot owns private copies and rejects SharedArrayBuffer backing', () => {
  const source = Buffer.from([1, 2, 3]);
  const snapshot = new click.Snapshot(source);
  source[0] = 9;
  const first = snapshot.bytes();
  assert.deepEqual([...first], [1, 2, 3]);
  first[1] = 9;
  assert.deepEqual([...snapshot.bytes()], [1, 2, 3]);
  if (typeof SharedArrayBuffer !== 'undefined') {
    assert.throws(() => new click.Snapshot(new Uint8Array(new SharedArrayBuffer(4))), /SharedArrayBuffer/);
  }
});

test('SharedArrayBuffer rejection survives global constructor replacement', () => {
  if (typeof SharedArrayBuffer === 'undefined') return;
  const IntrinsicSharedArrayBuffer = SharedArrayBuffer;
  const shared = new Uint8Array(new IntrinsicSharedArrayBuffer(4));
  const sharedBuffer = Buffer.from(shared.buffer);
  const original = globalThis.SharedArrayBuffer;
  const originalBuffer = globalThis.Buffer;
  try {
    globalThis.SharedArrayBuffer = class FakeSharedArrayBuffer {};
    globalThis.Buffer = class FakeBuffer {};
    assert.throws(() => new click.Snapshot(shared), /SharedArrayBuffer/);
    assert.throws(() => click.ClickValue.from(sharedBuffer), /SharedArrayBuffer/);
  } finally {
    globalThis.SharedArrayBuffer = original;
    globalThis.Buffer = originalBuffer;
  }
});
