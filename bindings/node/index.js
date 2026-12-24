'use strict';

const path = require('node:path');
const { Buffer } = require('node:buffer');
const { types: { isArrayBuffer, isArrayBufferView, isSharedArrayBuffer } } = require('node:util');

const addonPath = path.join(__dirname, 'build', 'Release', 'click_native.node');
let native;
try {
  native = require(addonPath);
} catch (error) {
  throw new Error(
    `Unable to load @click-rs/native from ${addonPath}. Build the matching click-ffi archive, then run npm run build.`,
    { cause: error },
  );
}
const INTERNAL = Symbol('click-rs native construction');
const nativeOwners = new WeakMap();

class ClickError extends Error {
  constructor(message, code) {
    super(message);
    this.name = 'ClickError';
    this.code = code;
  }
}
native._configure(ClickError);
native.ensureAbi();

const ClickErrorCode = Object.freeze({
  Ok: 0,
  NullArgument: 1,
  InvalidArgument: 2,
  InvalidUtf8: 3,
  InvalidState: 4,
  LimitExceeded: 5,
  Unsupported: 6,
  Callback: 7,
  Host: 8,
  Snapshot: 9,
  AbiMismatch: 10,
  Panic: 0xffffffff,
});
const Outcome = Object.freeze({ Completed: 1, Help: 2, Version: 3, ExplicitExit: 4, Error: 5 });
const OutputStream = Object.freeze({ Stdout: 1, Stderr: 2 });
const OutputOrigin = Object.freeze({ Click: 1, CommandCallback: 2, InteractiveEcho: 3, ExternalRenderer: 4 });
const PathFlavor = Object.freeze({ Posix: 1, Windows: 2 });

class Owner {
  constructor(value) { nativeOwners.set(this, value); }
  close() {
    const value = nativeOwners.get(this);
    if (value !== null) {
      native.close(value);
      nativeOwners.set(this, null);
    }
  }
}

function owner(value) {
  const nativeOwner = nativeOwners.get(value);
  if (nativeOwner === undefined || nativeOwner === null)
    throw new ClickError('native owner is closed', ClickErrorCode.InvalidState);
  return nativeOwner;
}

function text(value, name) {
  if (typeof value !== 'string') throw new TypeError(`${name} must be a string`);
  return value;
}
function limit(value, name) {
  if (typeof value === 'number') {
    if (!Number.isSafeInteger(value) || value < 0) throw new RangeError(`${name} must be a non-negative safe integer`);
    return BigInt(value);
  }
  if (typeof value !== 'bigint' || value < 0n) throw new TypeError(`${name} must be a non-negative bigint or safe integer`);
  return value;
}

const commandConfigSchema = Object.freeze({
  help: 'optionalText', epilog: 'optionalText', shortHelp: 'optionalText',
  optionsMetavar: 'text', deprecated: 'optionalText', addHelpOption: 'boolean',
  noArgsIsHelp: 'boolean', hidden: 'boolean', allowExtraArgs: 'boolean',
  allowInterspersedArgs: 'boolean', ignoreUnknownOptions: 'boolean',
});
const groupConfigSchema = Object.freeze({
  help: 'optionalText', epilog: 'optionalText', shortHelp: 'optionalText',
  deprecated: 'optionalText', subcommandMetavar: 'optionalText',
  addHelpOption: 'boolean', noArgsIsHelp: 'boolean', hidden: 'boolean', chain: 'boolean',
  invokeWithoutCommand: 'boolean', subcommandRequired: 'boolean',
});

function configPatch(value, schema, name) {
  if (value === null || typeof value !== 'object' || Array.isArray(value))
    throw new TypeError(`${name} must be an object`);
  const copy = {};
  for (const key of Object.keys(value)) {
    const kind = schema[key];
    if (kind === undefined) throw new TypeError(`${name} has unknown key ${key}`);
    const field = value[key];
    if (kind === 'boolean') {
      if (typeof field !== 'boolean') throw new TypeError(`${name}.${key} must be a boolean`);
    } else if (kind === 'optionalText') {
      if (field !== null) text(field, `${name}.${key}`);
    } else {
      text(field, `${name}.${key}`);
    }
    copy[key] = field;
  }
  return copy;
}

function aliases(value) {
  if (!Array.isArray(value) || !value.every((item) => typeof item === 'string'))
    throw new TypeError('aliases must be an array of strings');
  return [...value];
}

class CommandBuilder extends Owner {
  constructor(name) { super(native.commandBuilderNew(text(name, 'name'))); }
  configure(options) {
    native.configureCommand(owner(this), configPatch(options, commandConfigSchema, 'command config'));
    return this;
  }
  help(value) { return this.configure({ help: value === null ? null : text(value, 'help') }); }
  boolOption(name, { help = '', required = false } = {}) {
    if (typeof required !== 'boolean') throw new TypeError('option required must be a boolean');
    native.addBoolOption(owner(this), text(name, 'option name'), text(help, 'option help'), required);
    return this;
  }
  stringArgument(name, { help = '', required = false } = {}) {
    if (typeof required !== 'boolean') throw new TypeError('argument required must be a boolean');
    native.addStringArgument(owner(this), text(name, 'argument name'), text(help, 'argument help'), required);
    return this;
  }
  callback(callback) {
    const temporary = typeof callback === 'function' ? new CommandCallback(callback) : null;
    const adapter = temporary ?? callback;
    if (!(adapter instanceof CommandCallback))
      throw new TypeError('callback must be a function or CommandCallback');
    try {
      native.setCallback(owner(this), owner(adapter));
    } finally {
      temporary?.close();
    }
    return this;
  }
  finish() { const value = native.finish(owner(this)); this.close(); return new Command(value, INTERNAL); }
}

class CommandCallback extends Owner {
  constructor(callback) {
    if (typeof callback !== 'function') throw new TypeError('callback must be a function');
    super(native.callbackAdapterNew(callback));
  }
}

class GroupBuilder extends Owner {
  constructor(name) { super(native.groupBuilderNew(text(name, 'name'))); }
  configure(options) {
    native.configureGroup(owner(this), configPatch(options, groupConfigSchema, 'group config'));
    return this;
  }
  help(value) { return this.configure({ help: value === null ? null : text(value, 'help') }); }
  command(command, options = {}) {
    if (!(command instanceof Command)) throw new TypeError('command must be a Command');
    if (options === null || typeof options !== 'object' || Array.isArray(options))
      throw new TypeError('command registration options must be an object');
    for (const key of Object.keys(options)) {
      if (key !== 'name' && key !== 'aliases')
        throw new TypeError(`command registration has unknown key ${key}`);
    }
    const registrationAliases = aliases(options.aliases ?? []);
    if (options.name === undefined) {
      if (registrationAliases.length !== 0)
        throw new TypeError('command registration name is required when aliases are provided');
      native.addCommand(owner(this), owner(command));
    } else {
      native.addCommandRegistration(
        owner(this), owner(command), text(options.name, 'registration name'), registrationAliases,
      );
    }
    return this;
  }
  finish() { const value = native.finish(owner(this)); this.close(); return new Command(value, INTERNAL); }
}

class Command extends Owner {
  constructor(owner, token) {
    if (token !== INTERNAL) throw new TypeError('Command cannot be constructed directly');
    super(owner);
  }
  get id() { return native.rootId(owner(this)); }
  snapshot() { return Snapshot._from(native.commandSnapshot(owner(this))); }
  invoke({ programName = 'cli', argv = [], env = {}, cwd = '/', pathFlavor = PathFlavor.Posix,
    maxEvents = 4194304n, maxBytes = 268435456n } = {}) {
    if (!Array.isArray(argv) || !argv.every((item) => typeof item === 'string'))
      throw new TypeError('argv must be an array of strings');
    if (env === null || typeof env !== 'object' || Array.isArray(env)) throw new TypeError('env must be an object');
    for (const [key, value] of Object.entries(env)) {
      text(key, 'environment key'); text(value, `environment value for ${key}`);
    }
    if (pathFlavor !== PathFlavor.Posix && pathFlavor !== PathFlavor.Windows)
      throw new RangeError('pathFlavor must be PathFlavor.Posix or PathFlavor.Windows');
    return new InvocationResult(native.invoke(owner(this), {
      programName: text(programName, 'programName'), argv: [...argv], env: { ...env },
      cwd: text(cwd, 'cwd'), pathFlavor,
      maxEvents: limit(maxEvents, 'maxEvents'), maxBytes: limit(maxBytes, 'maxBytes'),
    }), INTERNAL);
  }
}

class ClickValue extends Owner {
  constructor(owner, token) {
    if (token !== INTERNAL) throw new TypeError('ClickValue cannot be constructed directly');
    super(owner);
  }
  static from(value) {
    if (isSharedArrayBuffer(value) ||
        isArrayBufferView(value) && isSharedArrayBuffer(value.buffer)) {
      throw new TypeError('SharedArrayBuffer-backed ClickValue input is not accepted');
    }
    if (isArrayBuffer(value) || isArrayBufferView(value)) {
      const backing = isArrayBuffer(value) ? value : value.buffer;
      const offset = isArrayBuffer(value) ? 0 : value.byteOffset;
      value = Buffer.from(Buffer.from(backing, offset, value.byteLength));
    }
    return new ClickValue(native.valueNew(value), INTERNAL);
  }
  read() { return native.valueRead(owner(this)); }
}

class InvocationResult extends Owner {
  constructor(owner, token) {
    if (token !== INTERNAL) throw new TypeError('InvocationResult cannot be constructed directly');
    super(owner);
  }
  get id() { return native.resultId(owner(this)); }
  get outcome() { return native.resultOutcome(owner(this)); }
  get exitCode() { return native.resultExitCode(owner(this)); }
  value() { return new ClickValue(native.resultValue(owner(this)), INTERNAL); }
  events() { return native.resultEvents(owner(this)).map((event) => Object.freeze(event)); }
  stdout() { return Buffer.from(native.resultStdout(owner(this))); }
  stderr() { return Buffer.from(native.resultStderr(owner(this))); }
  combined() { return Buffer.from(native.resultCombined(owner(this))); }
  snapshot() { return Snapshot._from(native.resultSnapshot(owner(this))); }
}

class Snapshot {
  #bytes;
  constructor(input) {
    if (isSharedArrayBuffer(input) || isArrayBufferView(input) && isSharedArrayBuffer(input.buffer)) {
      throw new TypeError('SharedArrayBuffer-backed snapshot input is not accepted');
    }
    if (isArrayBuffer(input)) this.#bytes = Buffer.from(Buffer.from(input));
    else if (isArrayBufferView(input))
      this.#bytes = Buffer.from(new Uint8Array(input.buffer, input.byteOffset, input.byteLength));
    else throw new TypeError('snapshot must be Buffer, ArrayBuffer, or an ArrayBuffer view');
  }
  static _from(bytes) { return new Snapshot(bytes); }
  bytes() { return Buffer.from(this.#bytes); }
}

const api = {
  ClickError, ClickErrorCode, Outcome, OutputStream, OutputOrigin, PathFlavor,
  CommandBuilder, GroupBuilder, CommandCallback, Command, InvocationResult, ClickValue, Snapshot,
  ensureAbi: native.ensureAbi,
};
if (process.env.CLICK_RS_NATIVE_TEST === '1') {
  Object.defineProperty(api, '_testing', {
    enumerable: false,
    value: Object.freeze({
      stats: native._testStats,
      prepareDeferred: native._testPrepareDeferred,
      finalizePrepared: native._testFinalizePrepared,
      result: native._testResult,
      malformedBuffer: native._testMalformedBuffer,
      malformedEvent: native._testMalformedEvent,
    }),
  });
}
module.exports = Object.freeze(api);
