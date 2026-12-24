//! Integration tests for the derive macros.
//!
//! Invocation contexts are intentionally thread-confined, while the public
//! callback contract retains them in `Arc` for stable identity and lifetimes.
#![allow(clippy::arc_with_non_send_sync)]

use click::CommandLike;
use click_derive::{Command, Group};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A simple greeter command
#[derive(Command)]
#[command(name = "greet")]
struct Greet {
    /// Name to greet
    #[argument]
    name: String,

    /// Number of times to greet
    #[option(short, long, default = 1, type = click::INT)]
    count: i32,

    /// Be verbose
    #[option(short, long)]
    verbose: bool,
}

#[test]
fn test_command_generation() {
    let cmd = Greet::command();

    // Verify command name
    assert_eq!(cmd.name.as_deref(), Some("greet"));

    // Verify we have arguments and options
    assert!(!cmd.arguments.is_empty());
    assert!(!cmd.options.is_empty());
}

#[test]
fn test_command_help() {
    let cmd = Greet::command();
    let ctx = click::ContextBuilder::new().info_name("greet").build();
    let help = cmd.get_help(&ctx);

    // Help should contain relevant information
    assert!(help.contains("greet"), "Help should contain command name");
    assert!(
        help.contains("NAME") || help.contains("name"),
        "Help should contain argument"
    );
    assert!(
        help.contains("--count") || help.contains("-c"),
        "Help should contain count option"
    );
    assert!(
        help.contains("--verbose") || help.contains("-v"),
        "Help should contain verbose option"
    );
}

#[test]
fn test_command_with_callback() {
    use std::sync::{Arc, Mutex};

    let output = Arc::new(Mutex::new(Vec::new()));
    let output_clone = output.clone();

    let cmd = Greet::command_with_run(move |greet, _ctx| {
        for _ in 0..greet.count {
            output_clone
                .lock()
                .unwrap()
                .push(format!("Hello, {}!", greet.name));
        }
        if greet.verbose {
            output_clone
                .lock()
                .unwrap()
                .push("(verbose mode)".to_string());
        }
        Ok(click::ClickValue::Null)
    });

    // Test with default count
    cmd.main(vec!["World".to_string()]).unwrap();
    let lines = output.lock().unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0], "Hello, World!");
    drop(lines);

    // Reset and test with count
    output.lock().unwrap().clear();
    let output_clone = output.clone();
    let cmd = Greet::command_with_run(move |greet, _ctx| {
        for _ in 0..greet.count {
            output_clone
                .lock()
                .unwrap()
                .push(format!("Hello, {}!", greet.name));
        }
        Ok(click::ClickValue::Null)
    });

    cmd.main(vec![
        "--count".to_string(),
        "3".to_string(),
        "Alice".to_string(),
    ])
    .unwrap();
    let lines = output.lock().unwrap();
    assert_eq!(lines.len(), 3);
    for line in lines.iter() {
        assert_eq!(line, "Hello, Alice!");
    }
}

#[test]
fn test_command_callback_preserves_click_value_result() {
    let cmd = Greet::command_with_run(|greet, _ctx| {
        Ok(click::ClickValue::String(format!(
            "{}:{}",
            greet.name, greet.count
        )))
    });
    let ctx = Arc::new(
        cmd.make_context("greet", vec!["Ada".to_string()], None)
            .unwrap(),
    );

    assert_eq!(
        cmd.invoke(&ctx).unwrap(),
        click::ClickValue::String("Ada:1".to_string())
    );
}

#[test]
fn test_command_from_context() {
    let cmd = Greet::command();
    let ctx = Arc::new(
        cmd.make_context(
            "greet",
            vec!["--count".to_string(), "2".to_string(), "Bob".to_string()],
            None,
        )
        .unwrap(),
    );

    let greet = Greet::from_context(&ctx).unwrap();
    assert_eq!(ctx.get_param("count"), Some(&click::ClickValue::I64(2)));
    assert_eq!(greet.name, "Bob");
    assert_eq!(greet.count, 2);
    assert!(!greet.verbose);
}

#[test]
fn test_from_context_rejects_parseable_string_for_integer() {
    let mut ctx = click::ContextBuilder::new().build();
    ctx.params_mut().insert(
        "name".to_string(),
        click::ClickValue::String("Ada".to_string()),
    );
    ctx.params_mut().insert(
        "count".to_string(),
        click::ClickValue::String("17".to_string()),
    );

    let ctx = Arc::new(ctx);
    let error = match Greet::from_context(&ctx) {
        Ok(_) => panic!("mismatched semantic value should fail extraction"),
        Err(error) => error,
    };
    assert!(error
        .to_string()
        .contains("semantic value does not match the derived Rust field type"));
}

#[test]
fn test_from_context_rejects_parseable_string_for_bool() {
    let mut ctx = click::ContextBuilder::new().build();
    ctx.params_mut().insert(
        "name".to_string(),
        click::ClickValue::String("Ada".to_string()),
    );
    ctx.params_mut()
        .insert("count".to_string(), click::ClickValue::I64(1));
    ctx.params_mut().insert(
        "verbose".to_string(),
        click::ClickValue::String("true".to_string()),
    );

    let error = match Greet::from_context(&Arc::new(ctx)) {
        Ok(_) => panic!("parseable string must not populate a bool field"),
        Err(error) => error,
    };
    assert!(error
        .to_string()
        .contains("semantic value does not match the derived Rust field type"));
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DeriveResource {
    value: i32,
}

#[derive(Command)]
#[command(name = "resource")]
struct ResourceCmd {
    #[pass_obj]
    resource: DeriveResource,
}

#[test]
fn test_pass_obj_uses_rust_only_resource_store() {
    let ctx = Arc::new(
        click::ContextBuilder::new()
            .resource(
                std::any::type_name::<DeriveResource>(),
                DeriveResource { value: 42 },
            )
            .build(),
    );

    let parsed = ResourceCmd::from_context(&ctx).unwrap();
    assert_eq!(parsed.resource, DeriveResource { value: 42 });
}

#[derive(Command)]
#[command(name = "explicit-context")]
struct ExplicitContextCmd {
    #[pass_context]
    context: Arc<click::Context>,
}

#[derive(Group)]
#[group(name = "explicit-context-group", invoke_without_command)]
struct ExplicitContextGroup {
    #[pass_context]
    context: Option<Arc<click::Context>>,
}

#[test]
fn test_pass_context_uses_explicit_arc_outside_tls() {
    assert!(click::get_current_context().is_none());
    let explicit = Arc::new(click::ContextBuilder::new().info_name("explicit").build());

    let command = ExplicitContextCmd::from_context(&explicit).unwrap();
    let group = ExplicitContextGroup::from_context(&explicit).unwrap();

    assert!(Arc::ptr_eq(&command.context, &explicit));
    assert!(Arc::ptr_eq(group.context.as_ref().unwrap(), &explicit));
    assert!(click::get_current_context().is_none());
}

#[test]
fn test_pass_context_explicit_arc_wins_over_different_tls_context() {
    let ambient = Arc::new(click::ContextBuilder::new().info_name("ambient").build());
    let explicit = Arc::new(click::ContextBuilder::new().info_name("explicit").build());
    let scope = click::context::enter_context(Arc::clone(&ambient));

    let command = ExplicitContextCmd::from_context(&explicit).unwrap();
    let group = ExplicitContextGroup::from_context(&explicit).unwrap();

    assert!(Arc::ptr_eq(&command.context, &explicit));
    assert!(Arc::ptr_eq(group.context.as_ref().unwrap(), &explicit));
    assert!(!Arc::ptr_eq(&command.context, &ambient));
    assert!(Arc::ptr_eq(
        &click::get_current_context().unwrap(),
        &ambient
    ));
    drop(scope);
}

/// Test command with optional argument
#[derive(Command)]
#[command(name = "optional")]
struct OptionalArgs {
    /// Optional filename
    #[argument(required = false)]
    filename: Option<String>,

    /// Optional output
    #[option(short, long)]
    output: Option<String>,
}

#[test]
fn test_optional_argument() {
    let cmd = OptionalArgs::command();

    // Without argument
    let ctx = Arc::new(cmd.make_context("optional", vec![], None).unwrap());
    let args = OptionalArgs::from_context(&ctx).unwrap();
    assert!(args.filename.is_none());
    assert!(args.output.is_none());

    // With argument
    let ctx = Arc::new(
        cmd.make_context("optional", vec!["test.txt".to_string()], None)
            .unwrap(),
    );
    let args = OptionalArgs::from_context(&ctx).unwrap();
    assert_eq!(args.filename, Some("test.txt".to_string()));
}

/// Test command with multiple values
#[derive(Command)]
#[command(name = "multi")]
struct MultiValues {
    /// Input files
    #[argument(multiple)]
    files: Vec<String>,

    /// Tags
    #[option(short, long, multiple)]
    tags: Vec<String>,
}

#[test]
fn test_multiple_values() {
    let cmd = MultiValues::command();

    let ctx = Arc::new(
        cmd.make_context(
            "multi",
            vec![
                "-t".to_string(),
                "tag1".to_string(),
                "-t".to_string(),
                "tag2".to_string(),
                "file1.txt".to_string(),
                "file2.txt".to_string(),
            ],
            None,
        )
        .unwrap(),
    );

    let args = MultiValues::from_context(&ctx).unwrap();
    assert_eq!(args.files, vec!["file1.txt", "file2.txt"]);
    assert_eq!(args.tags, vec!["tag1", "tag2"]);
}

/// Test command with count option
#[derive(Command)]
#[command(name = "verbose")]
struct VerboseCmd {
    /// Verbosity level
    #[option(short, long, count)]
    verbose: usize,
}

#[test]
fn test_count_option() {
    let cmd = VerboseCmd::command();

    // No -v flags
    let ctx = Arc::new(cmd.make_context("verbose", vec![], None).unwrap());
    let args = VerboseCmd::from_context(&ctx).unwrap();
    assert_eq!(args.verbose, 0);

    // Multiple -v flags
    let ctx = Arc::new(
        cmd.make_context(
            "verbose",
            vec!["-v".to_string(), "-v".to_string(), "-v".to_string()],
            None,
        )
        .unwrap(),
    );
    let args = VerboseCmd::from_context(&ctx).unwrap();
    assert_eq!(args.verbose, 3);
}

/// Test command with doc comment as help
#[derive(Command)]
#[command(name = "documented")]
/// This is a documented command.
///
/// It has multiple lines of documentation.
struct DocumentedCmd {
    /// This argument has help from doc comment
    #[argument]
    #[allow(dead_code)]
    input: String,
}

#[test]
fn test_doc_comment_help() {
    let cmd = DocumentedCmd::command();
    let ctx = click::ContextBuilder::new().info_name("documented").build();
    let help = cmd.get_help(&ctx);

    assert!(
        help.contains("documented"),
        "Help should contain command name"
    );
}

/// Test command with hidden option
#[derive(Command)]
#[command(name = "hidden")]
struct HiddenCmd {
    /// A visible option
    #[option(long)]
    #[allow(dead_code)]
    visible: String,

    /// A hidden option
    #[option(long, hidden)]
    #[allow(dead_code)]
    secret: String,
}

#[test]
fn test_hidden_option() {
    let cmd = HiddenCmd::command();
    let ctx = click::ContextBuilder::new().info_name("hidden").build();
    let help = cmd.get_help(&ctx);

    assert!(
        help.contains("--visible"),
        "Help should contain visible option"
    );
    assert!(
        !help.contains("--secret"),
        "Help should not contain hidden option"
    );
}

static AUTO_RUN_CALLED: AtomicBool = AtomicBool::new(false);

#[derive(Command)]
#[command(name = "auto-run", run)]
struct AutoRunCmd {
    #[argument(required = false)]
    #[allow(dead_code)]
    input: Option<String>,
}

impl AutoRunCmd {
    fn run(&self, _ctx: &click::Context) -> click::Result<click::ClickValue> {
        AUTO_RUN_CALLED.store(true, Ordering::SeqCst);
        Ok(click::ClickValue::Null)
    }
}

#[test]
fn test_command_run_attribute_wires_callback() {
    AUTO_RUN_CALLED.store(false, Ordering::SeqCst);
    let cmd = AutoRunCmd::command();
    assert!(cmd.callback.is_some());
    cmd.main(vec![]).unwrap();
    assert!(AUTO_RUN_CALLED.load(Ordering::SeqCst));
}

#[click::command(name = "fn-greet", help = "Function macro test command")]
fn fn_greet(
    #[argument] name: String,
    #[option(short, long, default = 1, type = click::INT)] count: i32,
) -> click::Result<click::ClickValue> {
    for _ in 0..count {
        let _ = &name;
    }
    Ok(click::ClickValue::Null)
}

#[test]
fn test_function_command_attribute_macro() {
    let cmd = fn_greet_command();
    assert_eq!(cmd.name.as_deref(), Some("fn-greet"));
    assert!(cmd.main(vec![]).is_err());
    assert!(cmd
        .main(vec![
            "--count".to_string(),
            "2".to_string(),
            "Bob".to_string()
        ])
        .is_ok());
}

#[click::command(name = "leaf-one")]
fn leaf_one() -> click::Result<click::ClickValue> {
    Ok(click::ClickValue::Null)
}

#[click::command(name = "leaf-two")]
fn leaf_two() -> click::Result<click::ClickValue> {
    Ok(click::ClickValue::Null)
}

#[click::command(name = "nested-leaf")]
fn nested_leaf() -> click::Result<click::ClickValue> {
    Ok(click::ClickValue::Null)
}

#[click::group(name = "nested", commands = [nested_leaf])]
fn nested() -> click::Result<click::ClickValue> {
    Ok(click::ClickValue::Null)
}

#[click::group(name = "root", commands = [leaf_one, leaf_two], groups = [nested])]
fn root(#[option(short, long)] verbose: bool) -> click::Result<click::ClickValue> {
    let _ = verbose;
    Ok(click::ClickValue::Null)
}

#[test]
fn test_function_group_attribute_macro_with_attachments() {
    let group = root_group();
    assert_eq!(group.command.name.as_deref(), Some("root"));
    let names = group.list_commands();
    assert_eq!(names, vec!["leaf-one", "leaf-two", "nested"]);
    assert!(CommandLike::main(&group, vec!["leaf-one".to_string()]).is_ok());
    assert!(group
        .main(vec!["nested".to_string(), "nested-leaf".to_string()])
        .is_ok());
}

// Note: Environment variable support in options is defined at the struct level
// but full envvar parsing integration requires additional work in the parser.
// The derive macro sets up the envvar attribute correctly; the parser needs
// to be enhanced to read from environment variables when CLI args are missing.

fn complete_names(
    _ctx: &click::Context,
    incomplete: &str,
) -> Result<Vec<click::CompletionItem>, click::CompletionProviderError> {
    Ok(["alice", "bob", "charlie"]
        .into_iter()
        .filter(|name| name.starts_with(incomplete))
        .map(click::CompletionItem::new)
        .collect())
}

fn complete_envs(
    _ctx: &click::Context,
    incomplete: &str,
) -> Result<Vec<click::CompletionItem>, click::CompletionProviderError> {
    Ok(["HOME", "HOSTNAME", "PATH"]
        .into_iter()
        .filter(|name| name.starts_with(incomplete))
        .map(click::CompletionItem::new)
        .collect())
}

#[derive(Command)]
#[command(name = "complete-me")]
struct DerivedShellComplete {
    #[argument(shell_complete = complete_names)]
    #[allow(dead_code)]
    name: String,

    #[option(long, shell_complete = complete_envs)]
    #[allow(dead_code)]
    env: Option<String>,
}

#[test]
fn test_derive_shell_complete_attributes() {
    let cmd = DerivedShellComplete::command();

    let arg_completions = click::completion::get_completions(&cmd, "complete-me", &[], "a");
    assert!(arg_completions.iter().any(|c| c.value == "alice"));

    let opt_value_completions =
        click::completion::get_completions(&cmd, "complete-me", &["--env".to_string()], "HO");
    assert!(opt_value_completions.iter().any(|c| c.value == "HOME"));
    assert!(opt_value_completions.iter().any(|c| c.value == "HOSTNAME"));
}

#[derive(Command)]
#[command(name = "dest-opt")]
struct DestOptionCmd {
    #[option(long = "actual-name", dest = "alias_name")]
    alias_name: String,
}

#[derive(Debug, Clone, Copy)]
struct UpperType;

impl click::TypeConverter for UpperType {
    type Value = String;

    fn name(&self) -> &str {
        "UPPER"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        Ok(value.to_uppercase())
    }
}

#[derive(Command)]
#[command(name = "custom-types")]
struct CustomTypesCmd {
    #[option(long, custom_type = UpperType)]
    label: String,

    #[argument(custom_type = UpperType)]
    value: String,
}

#[test]
fn test_explicit_custom_type_for_option_and_argument() {
    let cmd = CustomTypesCmd::command();
    let ctx = Arc::new(
        cmd.make_context(
            "custom-types",
            vec![
                "--label".to_string(),
                "alpha".to_string(),
                "beta".to_string(),
            ],
            None,
        )
        .unwrap(),
    );

    let parsed = CustomTypesCmd::from_context(&ctx).unwrap();
    assert_eq!(parsed.label, "ALPHA");
    assert_eq!(parsed.value, "BETA");
    assert_eq!(
        cmd.options[0].type_converter().descriptor().unwrap().tag(),
        click::ParameterTypeTag::Custom
    );
    assert_eq!(
        cmd.arguments[0]
            .type_converter()
            .descriptor()
            .unwrap()
            .tag(),
        click::ParameterTypeTag::Custom
    );
}

#[test]
fn test_derive_option_dest_attribute() {
    let cmd = DestOptionCmd::command();
    let ctx = Arc::new(
        cmd.make_context(
            "dest-opt",
            vec!["--actual-name".to_string(), "value".to_string()],
            None,
        )
        .unwrap(),
    );

    let parsed = DestOptionCmd::from_context(&ctx).unwrap();
    assert_eq!(parsed.alias_name, "value");
}

#[derive(Command)]
#[command(name = "typed-adapters")]
struct TypedAdaptersCmd {
    #[argument(nargs = -1, type = click::INT)]
    nums: Vec<i64>,

    #[option(long, type = click::INT)]
    limit: i64,
}

#[test]
fn test_derive_type_and_nargs_adapters() {
    let cmd = TypedAdaptersCmd::command();
    let ctx = Arc::new(
        cmd.make_context(
            "typed-adapters",
            vec![
                "--limit".to_string(),
                "5".to_string(),
                "10".to_string(),
                "20".to_string(),
                "30".to_string(),
            ],
            None,
        )
        .unwrap(),
    );

    let parsed = TypedAdaptersCmd::from_context(&ctx).unwrap();
    assert_eq!(parsed.limit, 5);
    assert_eq!(parsed.nums, vec![10, 20, 30]);
}

fn validate_even_count(value: &i64) -> std::result::Result<(), String> {
    if *value > 0 && *value % 2 == 0 {
        Ok(())
    } else {
        Err("Should be a positive, even integer.".to_string())
    }
}

// The derive validator contract is exactly `fn(&T)`, and this field's `T` is String.
#[allow(clippy::ptr_arg)]
fn validate_nonempty_name(value: &String) -> std::result::Result<(), String> {
    if value.trim().is_empty() {
        Err("Name cannot be empty".to_string())
    } else {
        Ok(())
    }
}

#[derive(Command)]
#[command(name = "validated")]
struct ValidatedCmd {
    #[option(long, type = click::INT, validate = validate_even_count)]
    count: i64,

    #[argument(validate = validate_nonempty_name)]
    name: String,
}

#[test]
fn test_declarative_validators_success() {
    let cmd = ValidatedCmd::command();
    let ctx = Arc::new(
        cmd.make_context(
            "validated",
            vec!["--count".to_string(), "4".to_string(), "alice".to_string()],
            None,
        )
        .unwrap(),
    );
    let parsed = ValidatedCmd::from_context(&ctx).unwrap();
    assert_eq!(parsed.count, 4);
    assert_eq!(parsed.name, "alice");
}

#[test]
fn test_declarative_validators_failure() {
    let cmd = ValidatedCmd::command();
    let err = cmd
        .make_context(
            "validated",
            vec!["--count".to_string(), "3".to_string(), "alice".to_string()],
            None,
        )
        .unwrap_err();
    assert!(err.to_string().contains("positive, even integer"));
}
