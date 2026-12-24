# click-rs for Zig

Safe Zig 0.15.2 bindings for click-ffi ABI 1. The package checks the generated
header at compile time, validates strict UTF-8 inputs, and projects command
graphs, invocation results, snapshots, values, ordered output, and synchronous
command callbacks. The frozen A1 surface also includes atomic command/group
configuration and explicit child registrations with aliases. It contains no
parser or fake-output implementation.

Build click-ffi separately, then run:

```sh
cargo build -p click-ffi --release
/home/msaraiva/.cache/conman/zig-x86_64-linux-0.15.2/zig build \
  --build-file bindings/zig/build.zig test \
  -Dclick-ffi-include-dir=include \
  -Dclick-ffi-static=../../target/release/libclick_ffi.a
```

The build never runs Cargo, downloads Zig, or fetches a native artifact. Paths
are resolved from the package root. Cross-target builds require an explicit
target-matching static library.

`zig build package` creates a deterministic `zig-out/click-zig-a1.tar.gz`
source archive. Extracted consumers receive the wrapper, demo, tests, license,
and frozen header but must supply a target-matching native archive explicitly.

The package vendors the exact frozen A1 header with SHA-256
`0d1573d15426de95682b0b0206b9453f3cac5c73f450781feeb309f223dfb187`.
The latest locally executed Linux x86_64 release archive had SHA-256
`b429d5bd26ee585d1dd4fc125338b927c64ac57e09b56fe893af28dbe823b325`;
native artifact hashes are build evidence, not package compatibility metadata.

`CommandBuilder.configure` and `GroupBuilder.configure` apply complete atomic
patches. Optional text uses `TextPatch`: `.unchanged` omits a field, `.clear`
removes it, and `.set` preserves an explicit empty string. Optional booleans
distinguish an omitted setting from explicit `false`. Use
`GroupBuilder.addCommandRegistration` with a caller allocator to copy one
registration name and all aliases before the native call. The older
`addCommand` convenience retains the command under its declared name.

This package intentionally stops at A1. Generic option/argument descriptors,
additional built-in parameter types, parameter callbacks, completion, and host
adapters are not exposed until their later ABI slices freeze.

The Linux package gate also runs `zig build verify-native` against the supplied
archive. It compares the archive's normalized global `click_*` symbols with the
vendored 48-entry `expected_symbols.txt`; other object formats require an
equivalent target-specific export audit before gaining a platform claim.

Handle-owning structs (`Buffer`, `Value`, `CallbackAdapter`, builders,
`Command`, and `InvocationResult`) are move-only by contract. Keep each live
owner in one `var`, pass it by pointer, and call its idempotent `deinit` exactly
through that variable. Successful `finish` consumes a builder. Returned slices
belong to the allocator passed by the caller; native buffers and events are
copied immediately and released by the wrapper.

Callbacks are synchronous and serialized by their native adapter. Callback
outputs and returned String/Bytes values are copied during the callback. Do not
retain `CallbackContext`, panic, re-enter ordinary Click APIs, or destroy Click
owners inside a callback. Userdata may drop on the thread performing the final
native release. `CallbackAdapter.initOwned` moves a typed userdata value plus
its invoke/drop functions into one native-retained C-allocated box; the safe
API exposes no independently borrowed raw userdata descriptor. The owned value
and its drop function must remain safe to access on that final-release thread.
