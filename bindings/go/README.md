# click-rs Go binding

This module is the cgo projection of the frozen `click-ffi` ABI. Rust remains
the parser and execution engine; Go owns only copied inputs, copied result data,
and shared wrappers around native owners.

The frozen A1 slice covers ABI/layout negotiation, owned buffers and scalar
values, atomic command/group configuration, explicit command registrations and
aliases, bool options, string arguments, immutable graph snapshots, structured
invocation, ordered output events, result values and snapshots, and serialized
command callbacks. Parameter-type descriptors and later ABI families are not
part of A1.

## Build

Go 1.27 and cgo are required. Build `click-ffi` separately and provide an exact
target-matching library and canonical header. Importing this module never runs
Cargo and never downloads a native artifact.

From this repository on Linux x86-64:

```sh
cargo build --release -p click-ffi
cd bindings/go
export CGO_ENABLED=1
export CGO_CFLAGS="-I$(cd ../.. && pwd)/ffi/include"
export CGO_LDFLAGS="$(cd ../.. && pwd)/target/release/libclick_ffi.a"
go test ./...
go run ./cmd/demo
```

The cgo bridge supplies the Linux system libraries needed by the static Rust
artifact. Other targets need their own target-matching native artifact and
system linker inputs; no support is inferred without execution evidence.

Verified Linux x86-64 candidate:

- frozen A1 `click.h`: `0d1573d15426de95682b0b0206b9453f3cac5c73f450781feeb309f223dfb187`

`CommandConfig` and `GroupConfig` are atomic partial updates. Optional text is
tri-state: the zero `OptionalText` leaves a field unchanged, `SomeText` stores
a value (including `""`), and `ClearText` clears it. Boolean pointers likewise
distinguish unchanged from explicit true or false. `AddCommandRegistration`
copies its registration name and aliases and retains the child command.

## Ownership and callbacks

`Value`, builders, `Command`, `InvocationResult`, and `CallbackAdapter` have an
explicit idempotent `Close` method. Copies share one synchronized close state,
and a finalizer is only a leak fallback. Returned buffers, events, snapshots,
and strings are copied into Go memory before their native allocation is freed.

Native code never retains a Go pointer. A callback adapter stores the numeric
value of a `runtime/cgo.Handle` inside a C-allocated token box. The box and
handle transfer only after successful native construction and are released
exactly once by the native last-owner drop. Callback contexts are scoped and
reject use after return. Go panics are contained in the trampoline. An
invocation-scoped native thread-local cookie restores the original Go callback
error when available and clears every pending failure record on outer return.

`InvocationInput` is closed and explicit: program name, argv, environment,
logical cwd, path flavor, and finite output budgets are all copied for one
call. Zero output budgets mean zero. `NewInvocation` supplies modest finite
defaults; callers can replace them deliberately.

## Verification

```sh
gofmt -l .
go vet ./...
go test ./...
go test -race ./...
GOEXPERIMENT=cgocheck2 go test ./...
```

`package-release.sh VERSION OUTPUT_DIR` creates a deterministic source archive
containing the module, demo, tests, canonical header, and license. Set
`CLICK_RS_HEADER` to the frozen A1 header and `CLICK_RS_NATIVE_LIBRARY` to its
target-matching native artifact. The archive contains no host native library
and must be paired with that artifact.
