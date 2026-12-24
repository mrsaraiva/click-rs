/// <reference types="node" />

export declare class ClickError extends Error {
  constructor(message: string, code: number);
  readonly code: number;
}
export declare const ClickErrorCode: Readonly<Record<'Ok'|'NullArgument'|'InvalidArgument'|'InvalidUtf8'|'InvalidState'|'LimitExceeded'|'Unsupported'|'Callback'|'Host'|'Snapshot'|'AbiMismatch'|'Panic', number>>;
export declare const Outcome: Readonly<{ Completed: 1; Help: 2; Version: 3; ExplicitExit: 4; Error: 5 }>;
export declare const OutputStream: Readonly<{ Stdout: 1; Stderr: 2 }>;
export declare const OutputOrigin: Readonly<{ Click: 1; CommandCallback: 2; InteractiveEcho: 3; ExternalRenderer: 4 }>;
export declare const PathFlavor: Readonly<{ Posix: 1; Windows: 2 }>;
export type OutcomeCode = 1 | 2 | 3 | 4 | 5;
export type OutputStreamCode = 1 | 2;
export type OutputOriginCode = 1 | 2 | 3 | 4;
export type PathFlavorCode = 1 | 2;

export type ClickScalar = null | boolean | bigint | number | string | Buffer;
export type ClickValueInput = ClickScalar | ArrayBuffer | ArrayBufferView;
export type ClickCallbackReturn = null | boolean | bigint | number | string | undefined;
export interface CallbackContext {
  readonly adapterId: bigint;
  readonly generation: bigint;
  readonly contextId: bigint;
  stdout(text: string): void;
  stderr(text: string): void;
  exit(code: number): void;
}
export interface InvocationOptions {
  programName?: string;
  argv?: string[];
  env?: Record<string, string>;
  cwd?: string;
  pathFlavor?: PathFlavorCode;
  maxEvents?: bigint | number;
  maxBytes?: bigint | number;
}
export interface CommandConfig {
  help?: string | null;
  epilog?: string | null;
  shortHelp?: string | null;
  optionsMetavar?: string;
  deprecated?: string | null;
  addHelpOption?: boolean;
  noArgsIsHelp?: boolean;
  hidden?: boolean;
  allowExtraArgs?: boolean;
  allowInterspersedArgs?: boolean;
  ignoreUnknownOptions?: boolean;
}
export interface GroupConfig {
  help?: string | null;
  epilog?: string | null;
  shortHelp?: string | null;
  deprecated?: string | null;
  subcommandMetavar?: string | null;
  addHelpOption?: boolean;
  noArgsIsHelp?: boolean;
  hidden?: boolean;
  chain?: boolean;
  invokeWithoutCommand?: boolean;
  subcommandRequired?: boolean;
}
export interface CommandRegistration {
  name?: string;
  aliases?: string[];
}
export interface OutputEvent {
  readonly sequence: bigint;
  readonly stream: OutputStreamCode;
  readonly origin: OutputOriginCode;
  readonly flushAfter: boolean;
  readonly deliveredPrefixBytes: bigint;
  readonly bytes: Buffer;
}
declare class Closable { close(): void; }
export declare class CommandBuilder extends Closable {
  constructor(name: string);
  configure(options: CommandConfig): this;
  help(value: string | null): this;
  boolOption(name: string, options?: { help?: string; required?: boolean }): this;
  stringArgument(name: string, options?: { help?: string; required?: boolean }): this;
  callback(callback: CommandCallback | ((context: CallbackContext) => ClickCallbackReturn)): this;
  finish(): Command;
}
export declare class CommandCallback extends Closable {
  constructor(callback: (context: CallbackContext) => ClickCallbackReturn);
}
export declare class GroupBuilder extends Closable {
  constructor(name: string);
  configure(options: GroupConfig): this;
  help(value: string | null): this;
  command(command: Command, registration?: CommandRegistration): this;
  finish(): Command;
}
export declare class Command extends Closable {
  private constructor();
  readonly id: bigint;
  snapshot(): Snapshot;
  invoke(options?: InvocationOptions): InvocationResult;
}
export declare class ClickValue extends Closable {
  private constructor();
  static from(value: ClickValueInput): ClickValue;
  read(): ClickScalar;
}
export declare class InvocationResult extends Closable {
  private constructor();
  readonly id: bigint;
  readonly outcome: OutcomeCode;
  readonly exitCode: number;
  value(): ClickValue;
  events(): readonly OutputEvent[];
  stdout(): Buffer;
  stderr(): Buffer;
  combined(): Buffer;
  snapshot(): Snapshot;
}
export declare class Snapshot {
  constructor(input: Buffer | ArrayBuffer | ArrayBufferView);
  bytes(): Buffer;
}
export declare function ensureAbi(): void;
