# @click-rs/native

Synchronous Node-API bindings for the click-rs owned C ABI. Build with a
target-matching `click-ffi` static archive:

```sh
npm ci --ignore-scripts
npm run build -- --click_ffi_static=/absolute/path/to/libclick_ffi.a
npm test
```

Commands and results are explicit native owners; call `close()` when their
lifetime is known. Finalizers are a fallback. Invocation never reads ambient
environment or cwd. JavaScript command callbacks are synchronous and may write
ordered output through their scoped context.

Command and group configuration is applied atomically with `configure()`. Text
fields accept strings, optional text accepts `null` to clear the field, and
boolean fields preserve explicit `false`. Unknown keys and coercive values are
rejected. Register a child under owned names and aliases with
`group.command(child, { name: 'run', aliases: ['r'] })`; the child wrapper may
be closed after registration because the finished native graph retains it.

This package projects the frozen 48-symbol Click ABI A1 surface only. Parameter
families beyond the bool-option/string-argument slice and later completion or
host additions are not part of this package revision.
