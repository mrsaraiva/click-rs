# ClickRs.Native

Safe .NET 10 bindings for the frozen click-rs ABI v1 command-graph and
structured-invocation slice.

Set `CLICK_RS_NATIVE_LIBRARY` to an absolute path to the matching
`libclick_ffi` shared library. Restore, build, and module load never invoke
Cargo or download a native artifact. The managed package validates ABI version,
features, and every published layout before use.

Repository verification and packaging also require `CLICK_RS_FROZEN_HEADER`
to name the immutable A1 `click.h`; the binding rejects a different header hash
even when an in-progress later header happens to retain the same symbols.

```csharp
using ClickRs;

ClickAbi.Validate();
using ClickCommandBuilder builder = ClickCommandBuilder.Create("hello")
    .Configure(new ClickCommandConfig
    {
        Help = ClickOptionalText.From("Say hello."),
        AddHelpOption = true,
    })
    .StringArgument("name")
    .Callback(context =>
    {
        context.WriteStdout("hello\n");
        return ClickCallbackResult.String("done");
    });
using ClickCommand command = builder.Finish();
using ClickInvocationResult result = command.Invoke(new ClickInvocation
{
    Arguments = ["Ada"],
    Environment = new Dictionary<string, string> { ["MODE"] = "demo" },
    LogicalCwd = "/workspace",
});
```

`ClickCommandConfig` and `ClickGroupConfig` are immutable atomic updates.
Nullable booleans mean “leave unchanged”; `ClickOptionalText.Unspecified`,
`.Clear`, and `.From(value)` preserve the native distinction between omission,
clearing, and an explicitly empty string. `ClickGroupBuilder.Register` copies a
primary name and aliases while retaining the child graph.

This package projects the frozen A1 surface only. Dedicated collection
construction, general option/argument descriptors, built-in type descriptors,
parameter callbacks, completion, and interactive hosts are not in A1.
Although the A1 header reserves all core `ClickValue` tags, its native accessors
can inspect only Null, Bool, I64, String, and Bytes. The managed A1 package
therefore rejects `Chain = true` instead of returning an opaque List that it
cannot safely inspect. That restriction is removed only with the later native
container-accessor slice.

The local evidence is Linux x86-64 JIT only. NativeAOT and other platforms are
not claimed by this package yet.
