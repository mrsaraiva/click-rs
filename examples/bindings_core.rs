//! First process-independent Click invocation used by the binding parity suite.

use std::io::{self, Write};
use std::sync::Arc;

use click::{
    invoke_structured, Argument, ClickOption, ClickValue, Command, Context, Group,
    InvocationRequest, OutputStream,
};

fn build_cli() -> Group {
    Group::new("bindings-core")
        .help("Exercise the binding-safe Click execution path.")
        .command(
            Command::new("greet")
                .help("Emit a greeting and return it as a Click value.")
                .option(
                    ClickOption::new(&["--shout"])
                        .bool_flag()
                        .help("Uppercase the greeting.")
                        .build(),
                )
                .argument(Argument::new("name").help("Name to greet.").build())
                .callback(greet)
                .build(),
        )
        .build()
}

fn greet(ctx: &Arc<Context>) -> click::Result<ClickValue> {
    let name = ctx
        .get_param("name")
        .and_then(ClickValue::as_str)
        .expect("the required name argument was validated before callback entry");
    let shout = ctx
        .get_param("shout")
        .and_then(ClickValue::as_bool)
        .unwrap_or(false);

    let mut greeting = format!("Hello, {name}!");
    if shout {
        greeting.make_ascii_uppercase();
    }

    ctx.write_stdout(format!("{greeting}\n").into_bytes());
    ctx.write_stderr(b"greet callback complete\n".to_vec());
    Ok(greeting.into())
}

fn replay(result: &click::InvocationResult) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    for event in result.events() {
        match event.stream() {
            OutputStream::Stdout => stdout.write_all(event.bytes())?,
            OutputStream::Stderr => stderr.write_all(event.bytes())?,
        }
    }
    Ok(())
}

fn main() {
    let cli = build_cli();
    let request = InvocationRequest::new(
        "bindings-core",
        std::env::args().skip(1).collect::<Vec<_>>(),
    );
    let result = invoke_structured(&cli, request);

    replay(&result).expect("failed to replay structured output");
    std::process::exit(result.exit_code());
}
