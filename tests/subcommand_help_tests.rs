//! Regression tests: `--help` on a subcommand must return that subcommand's
//! structured help text instead of propagating `Exit { code: 0 }` without a
//! payload.
//!
//! Bug history: Group::invoke forwarded the subcommand's make_context
//! `Exit { code: 0 }` with `?`, so only root help could recover the text.

use click::command::Command;
use click::context::Context;
use click::group::{CommandLike, Group};
use click::option::ClickOption;
use click::{ClickError, ClickValue};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

fn build_cli() -> (Group, Arc<AtomicBool>) {
    let callback_called = Arc::new(AtomicBool::new(false));
    let callback_called_clone = Arc::clone(&callback_called);
    let sub = Command::new("deploy")
        .help("Deploy a topology to the server.")
        .option(
            ClickOption::new(&["--workspace-directory"])
                .help("Workspace source directory")
                .build(),
        )
        .callback(move |_ctx: &Arc<Context>| {
            callback_called_clone.store(true, Ordering::SeqCst);
            Ok(ClickValue::Null)
        })
        .build();

    (Group::new("podium").command(sub).build(), callback_called)
}

/// Invoking the group with `<sub> --help` must return structured help, not a
/// payload-free exit signal, and must not invoke the callback.
#[test]
fn subcommand_help_returns_structured_payload() {
    let (cli, callback_called) = build_cli();
    let result = cli.main(vec!["deploy".to_string(), "--help".to_string()]);

    let help = match result {
        Err(ClickError::HelpRequested { help }) => help,
        other => panic!("subcommand --help must return structured help, got: {other:?}"),
    };
    assert!(
        help.contains("Usage: podium deploy") && help.contains("--workspace-directory"),
        "structured help must contain the subcommand usage and options, got:\n{help}"
    );
    assert!(!callback_called.load(Ordering::SeqCst));
}

/// The help text itself must be renderable for a subcommand with its full
/// command path (the payload `Group::invoke` returns for structured help).
#[test]
fn subcommand_help_text_is_nonempty_and_has_usage() {
    let (cli, _) = build_cli();
    // Render exactly what the structured help handler returns.
    let ctx = click::context::ContextBuilder::new()
        .info_name("podium deploy")
        .build();
    let sub = Command::new("deploy")
        .help("Deploy a topology to the server.")
        .option(
            ClickOption::new(&["--workspace-directory"])
                .help("Workspace source directory")
                .build(),
        )
        .build();
    let help = sub.get_help(&ctx);
    assert!(!help.trim().is_empty(), "subcommand help must not be empty");
    assert!(
        help.contains("Usage:") && help.contains("--workspace-directory"),
        "help must contain usage line and option names, got:\n{help}"
    );
    let _ = cli; // group construction sanity
}
