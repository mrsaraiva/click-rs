# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [2.0.4] - 2026-12-23

### Fixed
- Allow deprecated `AtomicU64::fetch_update` in `ffi/src/callback.rs` for
  MSRV 1.85 compatibility while keeping `clippy -D warnings` green on newer
  Rust toolchains.
- Build `click-ffi --features fault-injection` before running its native smoke
  test in `.github/workflows/release.yml`.

## [2.0.3] - 2026-12-23

### Fixed
- Walk executable ancestors (and check `CARGO_TARGET_DIR` / workspace
  `target/debug`) in `ffi/tests/native_smoke.rs` to support Cargo's new
  per-crate `build/<pkg>/<hash>/out/` layout on GitHub Actions.

## [2.0.2] - 2026-12-23

### Fixed
- Look in the Cargo profile directory (`target/debug/`) as well as `deps/` for
  `libclick_ffi.so` in `ffi/tests/native_smoke.rs` so fresh CI runners pass.

## [2.0.1] - 2026-12-23

### Fixed
- Build `click-ffi` before `native_smoke` tests in CI, bump parity Python to
  3.12, normalize CRLF line endings in `ffi/header_generation.rs` for Windows
  builds, fix `tools/canonical_combined/run.sh` library path lookup, and update
  `tests/canonical_combined/c/driver.c` to `ClickRenderArtifact`.

## [2.0.0] - 2026-12-23

### Added
- Structured invocation, snapshot codec (CSB 1.0), typed `ClickValue`, and
  complete `click-ffi` C/C++ ABI with `click.h` / `click.hpp` and multi-language
  bindings (C, C++, C#, Go, Node, Zig).
- Parsed parameter getters in `click-ffi`:
  - `click_callback_copy_param_utf8(context, name, out_buf, out_cap, out_len)`
    to read parsed parameters synchronously inside an active callback without
    reentering `click_value_*`.
  - `click_invocation_result_copy_params(result, out_params)` returning a
    sorted `ClickValue::Map` of the invoked callback's parsed parameters.
  - `click::invocation_result::params()` C++ helper.
- Optional `program_name` parameter on `click::command::invoke(argv, program_name = nullptr)`
  in `ffi/include/click.hpp` (removing hardcoded `"click-cpp"`).
- Prebuilt C/C++ FFI release tarballs (`click-ffi-<version>-<target>.tar.gz`)
  and `SHA256SUMS` in `.github/workflows/release.yml`.

### Changed
- Command and group callbacks return `Result<ClickValue>` (breaking API change
  across `click-rs` and `click-derive`; bumped both to `2.0.0`).
- Removed stray debug `eprintln!("SNAPSHOT_ERR: ...")` in
  `click_invocation_result_snapshot`.
- Fixed `clippy::field_reassign_with_default` in `ffi/src/value.rs`.

## [1.0.2] - 2026-06-12

### Added
- Pluggable help renderer: `context::HelpRenderer` type,
  `ContextBuilder::help_renderer()`, and `Context::help_renderer()` (inherited
  through the parent context chain). `Group::invoke` uses the renderer for
  subcommand `--help` when present, falling back to the built-in plain
  formatter. Enables rich-click-rs (and other frontends) to style help at
  every command level.

## [1.0.1] - 2026-06-12

### Fixed
- Subcommand `--help` printed nothing and exited 0: `Group::invoke` propagated
  the subcommand's `Exit { code: 0 }` instead of rendering that subcommand's
  help (non-chain and chain dispatch paths).
- `--version` printed the root help instead of the version string:
  `get_version_output_from_args` aborted its option scan at the first option
  without a version metavar (`?` inside the loop) instead of continuing.

### Added
- Initial project scaffolding
- `CLAUDE.md` - Claude Code guidance document
- `docs/devel/ROADMAP.md` - Development roadmap with phased task list
- Project planning documentation covering:
  - Architecture overview (Context, Command, Group, Parameter, ParamType)
  - Python → Rust mapping strategies
  - Milestones (M1-M4 + 1.0 Release)
  - Parity testing strategy
  - Platform compatibility targets (MSRV 1.70+, Linux/macOS/Windows)
  - Open design questions for Phase 1-2 resolution
- **Phase 1: Foundation** (complete)
  - `ClickError` enum with 10 variants mirroring Python Click's exception hierarchy
  - `ErrorContext` for attaching command path and "Try --help" hints
  - `TypeConverter` trait with `convert()`, `get_metavar()`, `split_envvar_value()`, `shell_complete()`
  - Built-in types: `STRING`, `INT`, `FLOAT`, `BOOL`, `UUID`
  - Range types: `IntRange`, `FloatRange` with min/max bounds and clamp support
  - `DateTime` type for ISO8601 parsing via chrono
  - `Choice` type with case-insensitive matching option
  - `PathType` with exists/readable/writable/executable validation
  - `FileType` with lazy opening and stdin/stdout ("-") support
  - `TupleType` for composite multi-value parameters
  - `UNPROCESSED` type for raw passthrough
  - `ParameterSource` enum for tracking value origin (CommandLine, Environment, Default, DefaultMap, Prompt)
  - `CompletionItem` struct for shell completion support
  - 37 unit tests + 2 doc tests
- **Phase 2: Context & Parameters** (complete)
  - `Context` struct with thread-local stack (`push_context`, `pop_context`, `get_current_context`)
  - `ContextBuilder` with parent inheritance for nested commands
  - Parameter source tracking and close callbacks
  - `Parameter` trait with `Nargs` enum (Count, Variadic, Optional)
  - `ParameterConfig` with builder pattern and deprecation support
  - `ClickOption` for named parameters (--flag, -f) with flag/bool/count modes
  - `OptionBuilder` with prompt, confirmation, and hidden input support
  - `Argument` for positional parameters with variadic support
  - `ArgumentBuilder` with automatic required/optional detection
  - 113 unit tests + 21 doc tests
- **Phase 3: Parser, Command & Group** (complete)
  - `OptionParser` for command-line argument parsing with Click-compatible behavior
  - Support for short (`-v`), long (`--verbose`), grouped (`-abc`), and equals (`--opt=val`) option syntax
  - `--` terminator for end-of-options handling
  - Levenshtein distance-based option suggestions for typos
  - `Command` struct with callback execution, help generation, and `main()` entry point
  - `CommandBuilder` for fluent command construction
  - `Group` struct for subcommand dispatch with `CommandLike` trait
  - Chain mode for executing multiple subcommands in sequence
  - Eager option processing (`--help` works before validating required params)
  - Optional positional argument handling with lookahead for required args
  - `FlagNeedsValue` support for optional option values
  - 229 unit tests + 36 doc tests
- **Phase 4: Derive Macros & Help Formatting** (complete)
  - `click-derive` proc-macro crate for declarative CLI definition
  - `#[derive(Command)]` macro for generating `Command` from structs
    - `#[command(name, help, hidden, no_args_is_help)]` container attributes
    - Automatic help text extraction from doc comments
    - `command()` and `command_with_run()` methods generated
    - `from_context()` for extracting typed values from Context
  - `#[derive(Group)]` macro for generating `Group` from structs
    - `#[group(name, chain, invoke_without_command)]` container attributes
    - Same field attributes as Command
  - Field attributes:
    - `#[option(short, long, default, required, hidden, flag, count, multiple, envvar)]`
    - `#[argument(required, hidden, multiple, default)]`
    - `#[subcommand]` (structure defined, implementation pending)
  - Rust type inference: `String`→STRING, `i32`→INT, `bool`→flag, `Vec<T>`→multiple, `Option<T>`→optional
  - `HelpFormatter` struct for terminal-aware help output
    - `write_usage()`, `write_heading()`, `write_paragraph()` methods
    - `write_definition_list()` for options/arguments formatting
    - Text wrapping with `wrap_text()` function
    - Terminal width detection via `detect_terminal_width()`
    - `truncate_text()` and `split_into_lines()` utilities
  - 244 unit tests + 37 doc tests
- **Phase 5: Terminal UI** (complete)
  - `echo()` function for styled output with optional newline control
  - `secho()` for styled echo with ANSI color/attribute support
  - `style()` function for applying ANSI escape codes to text
  - `Color` enum with 17 colors (black, red, green, yellow, blue, magenta, cyan, white, bright variants, reset)
  - Text attributes: bold, dim, underline, overline, italic, blink, strikethrough, reverse
  - `prompt()` for user input with type conversion and validation
  - `confirm()` for yes/no prompts with abort support
  - `getchar()` for single character input
  - `pause()` to wait for user keypress
  - `clear()` to clear terminal screen
  - `ProgressBar` struct for CLI progress indicators
    - Configurable width, label, fill/empty characters
    - `update()` and `finish()` methods
  - `get_terminal_size()` for terminal dimensions
  - `isatty()` for TTY detection
  - ANSI code stripping for non-terminal output
  - 42 integration tests
- **Phase 6: Shell Completion, Testing & Utilities** (complete)
  - Shell completion system with `ShellComplete` trait
  - `BashComplete`, `ZshComplete`, `FishComplete` implementations
  - `shell_complete()` entry point for completion scripts
  - `get_completions()` for programmatic completion generation
  - Completion support for options, subcommands, and nested groups
  - `CliRunner` for CLI application testing
    - `invoke()`, `invoke_with_input()`, `invoke_isolated()` methods
    - Environment variable overrides and clearing
    - `InvokeResult` with exit code, output capture, and helper methods
  - `IsolatedFilesystem` for temporary directory testing
    - Automatic cleanup on drop
    - File/directory creation and listing helpers
  - Utility functions:
    - `get_app_dir()` for application config directories
    - `expand_path()` with tilde and environment variable expansion
    - `format_filename()` for path shortening with tilde
    - `get_text_stdout()`, `get_text_stderr()`, `get_binary_stdout()` for stream access
- `get_os_args()` for CLI arguments
- `safecall()` for exception-safe function calls
- `should_strip_ansi()` for ANSI output detection

### Fixed
- Option metavar fallback now uses type name when no explicit metavar is provided.
- Choice metavar rendering for help/usage (brace-wrapped in usage when appropriate).
  - 302 unit tests + 239 integration/doc tests (541 total)

### Known Limitations (v1.0)
- Mixed flag/value append ordering (`--opt --opt val`) may not preserve order
- Repeated flag-as-optional (`--opt --opt`) collapses to single value in append mode
- Environment variable reading in derive macros requires parser enhancement
- `CliRunner` does not capture actual stdout/stderr (limitation of Rust's `println!`)

### Dependencies
- `thiserror` 2.0 - Error type derivation
- `uuid` 1.0 - UUID parsing
- `chrono` 0.4 - DateTime parsing
- `syn` 2.0 - Rust AST parsing (click-derive)
- `quote` 1.0 - Code generation (click-derive)
- `proc-macro2` 1.0 - Procedural macro utilities (click-derive)
