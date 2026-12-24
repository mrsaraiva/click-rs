// Context is deliberately !Send and invocation-thread-confined; Arc provides
// explicit retained identity without making the context cross-thread capable.
#![allow(clippy::arc_with_non_send_sync)]

//! Central execution context for click-rs.
//!
//! The [`Context`] struct holds state relevant for script execution at every level.
//! It manages parameter values, parent-child relationships, and provides access to
//! shared metadata and resources.
//!
//! # Thread-Local Context Stack
//!
//! Click uses a thread-local stack to provide implicit access to the current context.
//! Use [`push_context`], [`pop_context`], and [`get_current_context`] to manage this stack.
//!
//! # Example
//!
//! ```
//! use click::context::{Context, ContextBuilder, push_context, pop_context, get_current_context};
//! use std::sync::Arc;
//!
//! let ctx = ContextBuilder::new()
//!     .info_name("myapp")
//!     .build();
//! let ctx = Arc::new(ctx);
//!
//! push_context(Arc::clone(&ctx));
//! assert!(get_current_context().is_some());
//! pop_context();
//! assert!(get_current_context().is_none());
//! ```

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::{panic::catch_unwind, panic::AssertUnwindSafe};

use crate::error::{CancellationStage, ClickError, SuppressedOutcome};
use crate::host::{
    ClickEnvironment, InvocationHost, InvocationLimits, LogicalCwd, PathFlavor, TerminalProfile,
};
use crate::output::{
    InteractivePromptReservation, OutputLimitExceeded, OutputOrigin, OutputRecorder, OutputStream,
};
use crate::source::ParameterSource;
use crate::value::ClickValue;

/// A pluggable help renderer that can be installed into a context.
///
/// When present, `Group::invoke` calls this instead of `cmd.get_help()` whenever a
/// subcommand's `--help` is requested (i.e. `Exit{0}` during `make_context`).
///
/// The function receives the command-like object and a `Context` whose
/// `info_name` is set to the full command path (`"cli subcommand"`), matching
/// the context that `get_help` would receive in normal flow.
///
/// Installed by `ContextBuilder::help_renderer`; inherited through the parent
/// chain by `Context::help_renderer`.
pub type HelpRenderer =
    Arc<dyn Fn(&dyn crate::group::CommandLike, &Context) -> String + Send + Sync>;

// Thread-local context stack
thread_local! {
    static CONTEXT_STACK: RefCell<Vec<Arc<Context>>> = const { RefCell::new(Vec::new()) };
}

fn next_bounded_id(
    counter: &Cell<u64>,
    maximum: u64,
    message: &'static str,
) -> Result<u64, ClickError> {
    let value = counter.get();
    if value == 0 || value > maximum {
        return Err(ClickError::HostResponseLimitExceeded {
            family: "Invocation",
            operation: "AllocateIdentity",
            actual: value,
            maximum,
            message: message.to_string(),
        });
    }
    counter.set(value.saturating_add(1));
    Ok(value)
}

/// Push a context onto the thread-local context stack.
///
/// The pushed context becomes the current context accessible via [`get_current_context`].
///
/// # Example
///
/// ```
/// use click::context::{Context, ContextBuilder, push_context, get_current_context, pop_context};
/// use std::sync::Arc;
///
/// let ctx = Arc::new(ContextBuilder::new().info_name("myapp").build());
/// push_context(Arc::clone(&ctx));
///
/// let current = get_current_context().unwrap();
/// assert_eq!(current.info_name(), Some("myapp"));
///
/// pop_context();
/// ```
pub fn push_context(ctx: Arc<Context>) {
    CONTEXT_STACK.with(|stack| {
        stack.borrow_mut().push(ctx);
    });
}

/// Pop and return the top context from the thread-local context stack.
///
/// Returns `None` if the stack is empty.
///
/// # Example
///
/// ```
/// use click::context::{Context, ContextBuilder, push_context, pop_context};
/// use std::sync::Arc;
///
/// let ctx = Arc::new(ContextBuilder::new().build());
/// push_context(ctx);
///
/// let popped = pop_context();
/// assert!(popped.is_some());
/// assert!(pop_context().is_none());
/// ```
pub fn pop_context() -> Option<Arc<Context>> {
    CONTEXT_STACK.with(|stack| stack.borrow_mut().pop())
}

/// Get the current context from the thread-local stack.
///
/// Returns `None` if no context is currently active. Use [`push_context`] to
/// make a context current.
///
/// # Example
///
/// ```
/// use click::context::{Context, ContextBuilder, push_context, pop_context, get_current_context};
/// use std::sync::Arc;
///
/// assert!(get_current_context().is_none());
///
/// let ctx = Arc::new(ContextBuilder::new().info_name("cli").build());
/// push_context(ctx);
///
/// let current = get_current_context().expect("context should be available");
/// assert_eq!(current.info_name(), Some("cli"));
///
/// pop_context();
/// ```
pub fn get_current_context() -> Option<Arc<Context>> {
    CONTEXT_STACK.with(|stack| stack.borrow().last().cloned())
}

/// RAII scope for the Rust-only current-context convenience stack.
///
/// Core execution passes contexts explicitly; this guard exists only for
/// ergonomic Rust APIs and guarantees stack restoration and context cleanup on
/// every return path, including unwinding.
pub struct ContextScope {
    context: Arc<Context>,
    previous_stack: Option<Vec<Arc<Context>>>,
    active: bool,
}

/// Enter a context until the returned scope is dropped.
pub fn enter_context(context: Arc<Context>) -> ContextScope {
    let previous_stack = CONTEXT_STACK.with(|stack| {
        let mut stack = stack.borrow_mut();
        let previous = stack.clone();
        stack.push(Arc::clone(&context));
        previous
    });
    ContextScope {
        context,
        previous_stack: Some(previous_stack),
        active: true,
    }
}

impl ContextScope {
    fn exit(&mut self) -> std::result::Result<(), ContextCleanupError> {
        if !self.active {
            return Ok(());
        }
        self.active = false;
        let previous_stack = self.previous_stack.take().unwrap_or_default();
        CONTEXT_STACK.with(|stack| {
            *stack.borrow_mut() = previous_stack;
        });
        self.context.close()
    }

    /// Leave the context explicitly and report the first cleanup failure after
    /// every registered cleanup has run exactly once.
    pub fn finish(mut self) -> std::result::Result<(), ContextCleanupError> {
        self.exit()
    }
}

impl Drop for ContextScope {
    fn drop(&mut self) {
        // Destructors never unwind across user or foreign frames. Core
        // execution calls `finish` explicitly to observe cleanup failures.
        let _ = self.exit();
    }
}

/// Stable owned description of every failed cleanup in execution order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextCleanupError {
    failures: Vec<String>,
    entry_limit_exceeded: bool,
}

impl ContextCleanupError {
    pub fn message(&self) -> &str {
        if self.entry_limit_exceeded {
            "cleanup entry limit exceeded"
        } else {
            self.failures
                .first()
                .map(String::as_str)
                .unwrap_or("unknown cleanup failure")
        }
    }

    pub fn failures(&self) -> &[String] {
        &self.failures
    }

    fn into_click_error(self) -> ClickError {
        let mut failures = Vec::new();
        if self.entry_limit_exceeded {
            failures.push(ClickError::ExecutionLimitExceeded {
                name: "cleanup_entries",
                actual: 4_097,
                maximum: 4_096,
            });
        }
        failures.extend(
            self.failures
                .into_iter()
                .map(|message| ClickError::CleanupFailure {
                    message: format!("context cleanup callback panicked: {message}"),
                }),
        );
        let primary = failures.remove(0);
        if failures.is_empty() {
            primary
        } else {
            ClickError::Structured {
                primary: Box::new(primary),
                secondary: failures,
                suppressed_outcome: None,
            }
        }
    }
}

impl std::fmt::Display for ContextCleanupError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "context cleanup failed: {}", self.message())
    }
}

impl std::error::Error for ContextCleanupError {}

fn panic_payload_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

impl From<ContextCleanupError> for ClickError {
    fn from(error: ContextCleanupError) -> Self {
        error.into_click_error()
    }
}

fn cleanup_parts(error: ClickError) -> (ClickError, Vec<ClickError>) {
    match error {
        ClickError::Structured {
            primary,
            secondary,
            suppressed_outcome: None,
        } => (*primary, secondary),
        error => (error, Vec::new()),
    }
}

pub(crate) fn finish_context<T>(
    scope: ContextScope,
    command_result: std::result::Result<T, ClickError>,
) -> std::result::Result<T, ClickError> {
    let cleanup_result = scope.finish().map_err(ClickError::from);
    match (command_result, cleanup_result) {
        (Ok(value), Ok(())) => Ok(value),
        (Ok(_), Err(cleanup)) => {
            let (primary, secondary) = cleanup_parts(cleanup);
            Err(ClickError::Structured {
                primary: Box::new(primary),
                secondary,
                suppressed_outcome: Some(SuppressedOutcome::Completed),
            })
        }
        (Err(error), Ok(())) => Err(error),
        (Err(ClickError::HelpRequested { .. }), Err(cleanup)) => {
            let (primary, secondary) = cleanup_parts(cleanup);
            Err(ClickError::Structured {
                primary: Box::new(primary),
                secondary,
                suppressed_outcome: Some(SuppressedOutcome::HelpRequested),
            })
        }
        (Err(ClickError::Exit { code }), Err(cleanup)) => {
            let (primary, secondary) = cleanup_parts(cleanup);
            Err(ClickError::Structured {
                primary: Box::new(primary),
                secondary,
                suppressed_outcome: Some(SuppressedOutcome::ExplicitExit(code)),
            })
        }
        (Err(primary), Err(cleanup)) => {
            let (cleanup_primary, mut cleanup_secondary) = cleanup_parts(cleanup);
            let mut secondary = vec![cleanup_primary];
            secondary.append(&mut cleanup_secondary);
            Err(ClickError::Structured {
                primary: Box::new(primary),
                secondary,
                suppressed_outcome: None,
            })
        }
    }
}

/// A process-local application service kept outside Click semantics.
pub type ResourceValue = Arc<dyn Any + Send + Sync>;

#[derive(Debug, Clone)]
pub(crate) struct ContextRenderFacts {
    pub context_id: u64,
    pub command_path: String,
    pub terminal_width: Option<usize>,
    pub maximum_content_width: Option<usize>,
    pub color: Option<bool>,
    pub show_default: Option<bool>,
    pub help_option_names: Vec<String>,
    pub parameter_sources: Vec<(String, ParameterSource)>,
    pub target_definition_identity: Option<[u8; 16]>,
    pub registration_selector: Option<ContextRegistrationSelector>,
    pub usage: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) struct ContextRegistrationSelector {
    pub parent_definition_identity: [u8; 16],
    pub target_definition_identity: [u8; 16],
    pub registration_name: String,
}

/// Stable nonzero context identity within one invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContextId(u64);

impl ContextId {
    /// Nonzero invocation-local wire value.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// The central execution context for click-rs.
///
/// The context holds state relevant for script execution at every single level.
/// It's normally invisible to commands unless they opt-in to getting access to it.
///
/// A context manages:
/// - Parsed parameter values
/// - Parent context chain (for nested commands)
/// - Parameter source tracking (CLI, env, default, prompt)
/// - Resource cleanup via close callbacks
/// - Shared metadata between nested contexts
///
/// # Construction
///
/// Use [`ContextBuilder`] to create a new context with custom settings.
///
/// # Example
///
/// ```
/// use click::context::{Context, ContextBuilder};
/// use std::sync::Arc;
///
/// let parent = Arc::new(ContextBuilder::new()
///     .info_name("cli")
///     .auto_envvar_prefix("MYAPP")
///     .build());
///
/// let child = ContextBuilder::new()
///     .info_name("subcommand")
///     .parent(parent)
///     .build();
///
/// assert_eq!(child.command_path(), "cli subcommand");
/// ```
pub struct Context {
    context_id: Option<ContextId>,
    context_counter: Rc<Cell<u64>>,
    /// The parent context, if any.
    parent: Option<Arc<Context>>,

    /// The descriptive information name for this invocation.
    /// For the toplevel script it's usually the name of the script;
    /// for subcommands, it's the command name.
    info_name: Option<String>,

    /// Map of parameter names to their parsed values.
    params: HashMap<String, ClickValue>,

    /// Leftover arguments that were not consumed by parameters.
    args: Vec<String>,

    /// User data object that can be passed between commands.
    obj: Option<ClickValue>,

    /// Shared metadata dictionary accessible to all nested contexts.
    /// Keys should be unique dotted strings (e.g., module paths).
    meta: HashMap<String, ClickValue>,

    /// A dictionary with default overrides for parameters.
    default_map: Option<HashMap<String, ClickValue>>,

    /// Rust-only application services, never projected into snapshots or FFI.
    resources: HashMap<String, ResourceValue>,

    /// Closed environment for structured invocation.
    environment: ClickEnvironment,

    /// Immutable logical cwd for structured invocation.
    logical_cwd: LogicalCwd,

    /// Host-independent path syntax.
    path_flavor: PathFlavor,

    /// Explicit optional effect capabilities.
    host: InvocationHost,

    /// Immutable terminal facts.
    terminal: TerminalProfile,

    /// Invocation-local authoritative output tape.
    output: OutputRecorder,

    /// Exact finite limits supplied by the structured request.
    invocation_limits: InvocationLimits,

    /// Invocation-shared monotonically increasing host operation identity.
    operation_counter: Rc<Cell<u64>>,

    /// Invocation-shared monotonically increasing prompt delivery identity.
    prompt_delivery_counter: Rc<Cell<u64>>,

    /// Set when cleanup registration crossed its configured per-context limit.
    cleanup_limit_exceeded: Cell<bool>,

    /// Root-to-current semantic context depth; the input carrier is depth zero.
    context_depth: u64,

    /// Shared actual-dispatch receipt for the command that requested help.
    help_target_definition: Rc<Cell<Option<[u8; 16]>>>,
    help_render_facts: Rc<RefCell<Option<ContextRenderFacts>>>,
    render_context_facts: Rc<RefCell<Option<ContextRenderFacts>>>,

    /// This flag indicates if a subcommand is going to be executed.
    /// `None` means no subcommand; `Some("*")` for chained commands;
    /// otherwise the name of the subcommand to execute.
    invoked_subcommand: Option<String>,

    /// The width of the terminal (None for autodetection).
    terminal_width: Option<usize>,

    /// The maximum width for content rendered by Click (e.g., help pages).
    /// Defaults to 80 characters if not overridden.
    max_content_width: Option<usize>,

    /// If true, extra arguments at the end will not raise an error.
    allow_extra_args: bool,

    /// If false, options and arguments cannot be mixed.
    allow_interspersed_args: bool,

    /// If true, unknown options are ignored and kept for later processing.
    ignore_unknown_options: bool,

    /// The names for the help options. Default is `["--help"]`.
    help_option_names: Vec<String>,

    /// If true, Click will parse without interactivity or callback invocation.
    /// Default values will also be ignored. Useful for shell completion.
    resilient_parsing: bool,

    /// The prefix to use for automatic environment variables.
    /// If `None`, reading from environment variables is disabled.
    auto_envvar_prefix: Option<String>,

    /// Controls if styling output is wanted or not.
    color: Option<bool>,

    /// Show option default values when formatting help text.
    show_default: Option<bool>,

    /// Map of parameter names to their value sources.
    parameter_source: HashMap<String, ParameterSource>,

    /// Callbacks to run when the context is closed.
    /// These are stored in a RefCell to allow mutation even with shared references.
    close_callbacks: RefCell<Vec<Box<dyn FnOnce() + Send>>>,

    /// Optional pluggable help renderer.
    ///
    /// When set, `Group::invoke` delegates `Exit{0}` (subcommand `--help`) to this
    /// renderer instead of calling `cmd.get_help()` directly.  Inherited through the
    /// parent chain: if `None` on `self`, the lookup walks to the root.
    help_renderer: Option<HelpRenderer>,
}

// Manual Debug implementation since close_callbacks contains non-Debug closures
impl std::fmt::Debug for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field(
                "parent",
                &self.parent.as_ref().map(|p| p.info_name.as_deref()),
            )
            .field("info_name", &self.info_name)
            .field("params", &format!("<{} params>", self.params.len()))
            .field("args", &self.args)
            .field("obj", &self.obj.as_ref().map(|_| "<obj>"))
            .field("meta", &format!("<{} entries>", self.meta.len()))
            .field(
                "default_map",
                &self
                    .default_map
                    .as_ref()
                    .map(|m| format!("<{} entries>", m.len())),
            )
            .field("invoked_subcommand", &self.invoked_subcommand)
            .field("terminal_width", &self.terminal_width)
            .field("max_content_width", &self.max_content_width)
            .field("allow_extra_args", &self.allow_extra_args)
            .field("allow_interspersed_args", &self.allow_interspersed_args)
            .field("ignore_unknown_options", &self.ignore_unknown_options)
            .field("help_option_names", &self.help_option_names)
            .field("resilient_parsing", &self.resilient_parsing)
            .field("auto_envvar_prefix", &self.auto_envvar_prefix)
            .field("color", &self.color)
            .field("show_default", &self.show_default)
            .field("parameter_source", &self.parameter_source)
            .field(
                "close_callbacks",
                &format!("<{} callbacks>", self.close_callbacks.borrow().len()),
            )
            .field(
                "help_renderer",
                &self.help_renderer.as_ref().map(|_| "<help_renderer>"),
            )
            .finish()
    }
}

// Manual Default implementation since we can't derive it due to the close_callbacks field
impl Default for Context {
    fn default() -> Self {
        Self {
            context_id: Some(ContextId(1)),
            context_counter: Rc::new(Cell::new(2)),
            parent: None,
            info_name: None,
            params: HashMap::new(),
            args: Vec::new(),
            obj: None,
            meta: HashMap::new(),
            default_map: None,
            resources: HashMap::new(),
            environment: ClickEnvironment::empty(),
            logical_cwd: LogicalCwd::default(),
            path_flavor: PathFlavor::Posix,
            host: InvocationHost::none(),
            terminal: TerminalProfile::default(),
            output: OutputRecorder::new(),
            invocation_limits: InvocationLimits::default(),
            operation_counter: Rc::new(Cell::new(1)),
            prompt_delivery_counter: Rc::new(Cell::new(1)),
            cleanup_limit_exceeded: Cell::new(false),
            context_depth: 1,
            help_target_definition: Rc::new(Cell::new(None)),
            help_render_facts: Rc::new(RefCell::new(None)),
            render_context_facts: Rc::new(RefCell::new(None)),
            invoked_subcommand: None,
            terminal_width: None,
            max_content_width: None,
            allow_extra_args: false,
            allow_interspersed_args: true,
            ignore_unknown_options: false,
            help_option_names: vec!["--help".to_string()],
            resilient_parsing: false,
            auto_envvar_prefix: None,
            color: None,
            show_default: None,
            parameter_source: HashMap::new(),
            close_callbacks: RefCell::new(Vec::new()),
            help_renderer: None,
        }
    }
}

impl Context {
    /// Create a new context with default settings.
    ///
    /// For more control over the context's configuration, use [`ContextBuilder`].
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stable identity for a semantic invocation context. The nameless input
    /// carrier used during structured preflight intentionally has no ID.
    pub fn context_id(&self) -> Option<ContextId> {
        self.context_id
    }

    /// Get the parent context, if any.
    #[inline]
    pub fn parent(&self) -> Option<&Arc<Context>> {
        self.parent.as_ref()
    }

    /// Get the info name for this context.
    #[inline]
    pub fn info_name(&self) -> Option<&str> {
        self.info_name.as_deref()
    }

    /// Get the parsed parameter values.
    #[inline]
    pub fn params(&self) -> &HashMap<String, ClickValue> {
        &self.params
    }

    /// Get a mutable reference to the parsed parameter values.
    #[inline]
    pub fn params_mut(&mut self) -> &mut HashMap<String, ClickValue> {
        &mut self.params
    }

    /// Get a semantic parameter value by name.
    ///
    /// Returns `None` if the parameter doesn't exist. Use [`ClickValue`]
    /// accessors to inspect its closed semantic type.
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::ContextBuilder;
    /// use click::ClickValue;
    ///
    /// let mut ctx = ContextBuilder::new().build();
    /// ctx.params_mut()
    ///     .insert("count".to_string(), ClickValue::I64(42));
    ///
    /// let count = ctx.get_param("count").and_then(ClickValue::as_i64);
    /// assert_eq!(count, Some(42));
    /// ```
    pub fn get_param(&self, name: &str) -> Option<&ClickValue> {
        self.params.get(name)
    }

    /// Get the leftover arguments.
    #[inline]
    pub fn args(&self) -> &[String] {
        &self.args
    }

    /// Get a mutable reference to the leftover arguments.
    #[inline]
    pub fn args_mut(&mut self) -> &mut Vec<String> {
        &mut self.args
    }

    /// Get the semantic user object.
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::ContextBuilder;
    /// use click::ClickValue;
    ///
    /// let ctx = ContextBuilder::new()
    ///     .obj(ClickValue::String("profile-a".to_string()))
    ///     .build();
    ///
    /// assert_eq!(ctx.obj().and_then(ClickValue::as_str), Some("profile-a"));
    /// ```
    pub fn obj(&self) -> Option<&ClickValue> {
        self.obj.as_ref()
    }

    /// Find a user object of type `T` by walking up the parent chain.
    ///
    /// This is a convenience for decorator-style helpers that want to accept
    /// objects stored in a parent context.
    pub fn find_obj(&self) -> Option<&ClickValue> {
        let mut current: Option<&Context> = Some(self);
        while let Some(ctx) = current {
            if let Some(obj) = ctx.obj() {
                return Some(obj);
            }
            current = ctx.parent.as_ref().map(|p| p.as_ref());
        }
        None
    }

    /// Set the user object.
    pub fn set_obj(&mut self, obj: impl Into<ClickValue>) {
        self.obj = Some(obj.into());
    }

    /// Get the shared metadata map.
    #[inline]
    pub fn meta(&self) -> &HashMap<String, ClickValue> {
        &self.meta
    }

    /// Get a mutable reference to the shared metadata map.
    #[inline]
    pub fn meta_mut(&mut self) -> &mut HashMap<String, ClickValue> {
        &mut self.meta
    }

    /// Get a semantic metadata value by key.
    pub fn get_meta(&self, key: &str) -> Option<&ClickValue> {
        self.meta.get(key)
    }

    /// Insert a named process-local Rust service.
    ///
    /// Resources are deliberately separate from semantic values and are never
    /// included in snapshots or exposed to foreign callbacks.
    pub fn set_resource<T>(&mut self, name: impl Into<String>, resource: T)
    where
        T: Any + Send + Sync + 'static,
    {
        self.resources.insert(name.into(), Arc::new(resource));
    }

    /// Borrow a named Rust-only service with an exact type match.
    pub fn get_resource<T: Any + Send + Sync + 'static>(&self, name: &str) -> Option<&T> {
        self.resources
            .get(name)
            .and_then(|resource| resource.downcast_ref::<T>())
    }

    /// Get the invoked subcommand name, if any.
    #[inline]
    pub fn invoked_subcommand(&self) -> Option<&str> {
        self.invoked_subcommand.as_deref()
    }

    /// Set the invoked subcommand name.
    #[inline]
    pub fn set_invoked_subcommand(&mut self, name: Option<String>) {
        self.invoked_subcommand = name;
    }

    /// Get the terminal width.
    #[inline]
    pub fn terminal_width(&self) -> Option<usize> {
        self.terminal_width
    }

    /// Get the maximum content width.
    #[inline]
    pub fn max_content_width(&self) -> Option<usize> {
        self.max_content_width
    }

    /// Check if extra arguments are allowed.
    #[inline]
    pub fn allow_extra_args(&self) -> bool {
        self.allow_extra_args
    }

    /// Check if interspersed arguments are allowed.
    #[inline]
    pub fn allow_interspersed_args(&self) -> bool {
        self.allow_interspersed_args
    }

    /// Check if unknown options should be ignored.
    #[inline]
    pub fn ignore_unknown_options(&self) -> bool {
        self.ignore_unknown_options
    }

    /// Get the help option names.
    #[inline]
    pub fn help_option_names(&self) -> &[String] {
        &self.help_option_names
    }

    /// Check if resilient parsing is enabled.
    #[inline]
    pub fn resilient_parsing(&self) -> bool {
        self.resilient_parsing
    }

    /// Get the auto envvar prefix.
    #[inline]
    pub fn auto_envvar_prefix(&self) -> Option<&str> {
        self.auto_envvar_prefix.as_deref()
    }

    /// Get the color setting.
    #[inline]
    pub fn color(&self) -> Option<bool> {
        self.color
    }

    /// Get the show_default setting.
    #[inline]
    pub fn show_default(&self) -> Option<bool> {
        self.show_default
    }

    /// Closed environment for this invocation.
    pub fn environment(&self) -> &ClickEnvironment {
        &self.environment
    }

    /// Immutable logical cwd for this invocation.
    pub fn logical_cwd(&self) -> &LogicalCwd {
        &self.logical_cwd
    }

    /// Host-independent path syntax for this invocation.
    pub fn path_flavor(&self) -> PathFlavor {
        self.path_flavor
    }

    /// Explicit host capabilities for this invocation.
    pub fn host(&self) -> &InvocationHost {
        &self.host
    }

    /// Immutable terminal facts for this invocation.
    pub fn terminal(&self) -> TerminalProfile {
        self.terminal
    }

    /// Exact finite limits inherited from the structured invocation request.
    pub fn invocation_limits(&self) -> InvocationLimits {
        self.invocation_limits
    }

    /// Observe cooperative cancellation at one specified deterministic safe point.
    pub(crate) fn check_cancellation(&self, stage: CancellationStage) -> Result<(), ClickError> {
        if self.host.cancellation().is_cancelled() {
            Err(ClickError::Cancelled { stage })
        } else {
            Ok(())
        }
    }

    /// Reject a child context that crossed the request's context-depth budget.
    pub fn validate_execution_limits(&self) -> Result<(), ClickError> {
        if self.context_depth > self.invocation_limits.context_depth {
            Err(ClickError::ExecutionLimitExceeded {
                name: "context_depth",
                actual: self.context_depth,
                maximum: self.invocation_limits.context_depth,
            })
        } else {
            Ok(())
        }
    }

    /// Maximum accepted bytes in one canonical logical path.
    pub fn path_byte_limit(&self) -> u64 {
        self.invocation_limits.path_bytes
    }

    /// Stable nonzero generation identity for scoped host operations.
    pub fn context_generation_id(&self) -> u64 {
        self.context_id.map_or(1, ContextId::get)
    }

    /// Allocate the next nonzero invocation-local host operation identity.
    pub fn next_host_operation_id(&self) -> Result<u64, ClickError> {
        next_bounded_id(
            &self.operation_counter,
            self.invocation_limits.host_calls,
            "host call limit exceeded",
        )
    }

    /// Allocate the next nonzero invocation-local prompt delivery identity.
    pub fn next_prompt_delivery_id(&self) -> Result<u64, ClickError> {
        next_bounded_id(
            &self.prompt_delivery_counter,
            self.invocation_limits.host_calls,
            "prompt delivery identity limit exceeded",
        )
    }

    /// Write exact bytes to the invocation's stdout event stream.
    pub fn write_stdout(&self, bytes: impl Into<Vec<u8>>) {
        let _ = self.try_write_stdout(bytes);
    }

    /// Fallibly write exact bytes to the invocation's stdout event stream.
    pub fn try_write_stdout(&self, bytes: impl Into<Vec<u8>>) -> Result<(), OutputLimitExceeded> {
        self.output
            .try_write(OutputStream::Stdout, bytes, OutputOrigin::CommandCallback)
    }

    /// Write exact bytes to the invocation's stderr event stream.
    pub fn write_stderr(&self, bytes: impl Into<Vec<u8>>) {
        let _ = self.try_write_stderr(bytes);
    }

    /// Fallibly write exact bytes to the invocation's stderr event stream.
    pub fn try_write_stderr(&self, bytes: impl Into<Vec<u8>>) -> Result<(), OutputLimitExceeded> {
        self.output
            .try_write(OutputStream::Stderr, bytes, OutputOrigin::CommandCallback)
    }

    pub(crate) fn write_click_stderr(&self, bytes: impl Into<Vec<u8>>) {
        self.output
            .write(OutputStream::Stderr, bytes, OutputOrigin::Click);
    }

    pub(crate) fn reserve_interactive_prompt(
        &self,
        bytes: impl Into<Vec<u8>>,
    ) -> Result<InteractivePromptReservation, OutputLimitExceeded> {
        self.output.reserve_interactive_prompt(bytes.into())
    }

    /// Invocation-local authoritative output recorder.
    pub(crate) fn output(&self) -> &OutputRecorder {
        &self.output
    }

    pub(crate) fn record_help_target_context(
        &self,
        definition_identity: [u8; 16],
        rendered_context: &Context,
    ) {
        let existing = self.help_target_definition.get();
        if existing.is_none() {
            self.help_target_definition.set(Some(definition_identity));
        }
        let selected_identity = existing.unwrap_or(definition_identity);
        let previous = rendered_context.recorded_render_facts();
        let mut facts = rendered_context.current_render_facts();
        facts.target_definition_identity = Some(selected_identity);
        if let Some(previous) = previous {
            facts.registration_selector = previous.registration_selector;
            facts.usage = previous.usage;
        }
        let mut accumulated = self.help_render_facts.borrow_mut();
        if let Some(earlier) = accumulated.as_ref() {
            if facts.usage.is_none() {
                facts.usage = earlier.usage.clone();
            }
            if facts.registration_selector.is_none() {
                facts.registration_selector = earlier.registration_selector.clone();
            }
        }
        *accumulated = Some(facts.clone());
        *self.render_context_facts.borrow_mut() = Some(facts);
    }

    pub(crate) fn record_render_target(&self, definition_identity: [u8; 16], usage: String) {
        let previous = self.render_context_facts.borrow().clone();
        let mut facts = self.current_render_facts();
        facts.target_definition_identity = Some(definition_identity);
        facts.usage = Some(usage);
        if let Some(previous) = previous {
            facts.registration_selector = previous.registration_selector;
        }
        *self.render_context_facts.borrow_mut() = Some(facts);
    }

    pub(crate) fn record_render_registration(
        &self,
        parent_definition_identity: [u8; 16],
        target_definition_identity: [u8; 16],
        registration_name: String,
    ) {
        let mut stored = self.render_context_facts.borrow_mut();
        let mut facts = stored.take().unwrap_or_else(|| self.current_render_facts());
        if facts.target_definition_identity != Some(target_definition_identity) {
            facts.usage = None;
        }
        facts.target_definition_identity = Some(target_definition_identity);
        facts.registration_selector = Some(ContextRegistrationSelector {
            parent_definition_identity,
            target_definition_identity,
            registration_name,
        });
        *stored = Some(facts);
    }

    pub(crate) fn current_render_facts(&self) -> ContextRenderFacts {
        ContextRenderFacts {
            context_id: self.context_id.map_or(1, ContextId::get),
            command_path: self.command_path(),
            terminal_width: self.terminal_width,
            maximum_content_width: self.max_content_width,
            color: self.color,
            show_default: self.show_default,
            help_option_names: self.help_option_names.clone(),
            parameter_sources: self
                .parameter_sources()
                .map(|(name, source)| (name.to_string(), source))
                .collect(),
            target_definition_identity: None,
            registration_selector: None,
            usage: None,
        }
    }

    pub(crate) fn recorded_render_facts(&self) -> Option<ContextRenderFacts> {
        self.render_context_facts.borrow().clone()
    }

    pub(crate) fn help_target_definition(&self) -> Option<[u8; 16]> {
        self.help_target_definition.get()
    }

    /// Get the pluggable help renderer, walking up the parent chain.
    ///
    /// Returns a reference to the first renderer found while walking from
    /// `self` toward the root context.  Returns `None` if none was installed.
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::{Context, ContextBuilder, HelpRenderer};
    /// use click::group::CommandLike;
    /// use std::sync::Arc;
    ///
    /// let renderer: HelpRenderer = Arc::new(|cmd, ctx| {
    ///     format!("custom help for {}", ctx.info_name().unwrap_or(""))
    /// });
    ///
    /// let ctx = ContextBuilder::new()
    ///     .info_name("root")
    ///     .help_renderer(renderer)
    ///     .build();
    ///
    /// assert!(ctx.help_renderer().is_some());
    /// ```
    pub fn help_renderer(&self) -> Option<&HelpRenderer> {
        let mut current: Option<&Context> = Some(self);
        while let Some(ctx) = current {
            if ctx.help_renderer.is_some() {
                return ctx.help_renderer.as_ref();
            }
            current = ctx.parent.as_ref().map(|p| p.as_ref());
        }
        None
    }

    /// Install the renderer on an already constructed root context without
    /// replacing custom `CommandLike::make_context` semantics.
    pub fn set_help_renderer(&mut self, renderer: HelpRenderer) {
        self.help_renderer = Some(renderer);
    }

    /// Get the computed command path.
    ///
    /// This is used for the `usage` information on the help page.
    /// It's automatically created by combining the info names of the
    /// chain of contexts to the root.
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::ContextBuilder;
    /// use std::sync::Arc;
    ///
    /// let root = Arc::new(ContextBuilder::new().info_name("cli").build());
    /// let sub = ContextBuilder::new()
    ///     .info_name("subcommand")
    ///     .parent(root)
    ///     .build();
    ///
    /// assert_eq!(sub.command_path(), "cli subcommand");
    /// ```
    pub fn command_path(&self) -> String {
        let mut parts = Vec::new();

        // Walk up the parent chain to collect all info names
        let mut current: Option<&Context> = Some(self);
        while let Some(ctx) = current {
            if let Some(name) = &ctx.info_name {
                parts.push(name.as_str());
            }
            current = ctx.parent.as_ref().map(|p| p.as_ref());
        }

        // Reverse to get root-to-leaf order
        parts.reverse();
        parts.join(" ")
    }

    /// Find the root context.
    ///
    /// Walks up the parent chain to find the outermost context.
    pub fn find_root(&self) -> &Context {
        let mut current: &Context = self;
        while let Some(parent) = &current.parent {
            if parent.context_id.is_none() {
                break;
            }
            current = parent.as_ref();
        }
        current
    }

    /// Get the source of a parameter's value.
    ///
    /// Returns `None` if the parameter was not provided from any source.
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::ContextBuilder;
    /// use click::ParameterSource;
    ///
    /// let mut ctx = ContextBuilder::new().build();
    /// ctx.set_parameter_source("name", ParameterSource::CommandLine);
    ///
    /// assert_eq!(ctx.get_parameter_source("name"), Some(ParameterSource::CommandLine));
    /// assert_eq!(ctx.get_parameter_source("other"), None);
    /// ```
    #[inline]
    pub fn get_parameter_source(&self, name: &str) -> Option<ParameterSource> {
        self.parameter_source.get(name).copied()
    }

    /// Iterate copied parameter-source facts; callers impose their semantic order.
    pub(crate) fn parameter_sources(&self) -> impl Iterator<Item = (&str, ParameterSource)> {
        self.parameter_source
            .iter()
            .map(|(name, source)| (name.as_str(), *source))
    }

    /// Set the source of a parameter's value.
    ///
    /// This indicates the location from which the value of the parameter was obtained.
    #[inline]
    pub fn set_parameter_source(&mut self, name: &str, source: ParameterSource) {
        self.parameter_source.insert(name.to_string(), source);
        let previous = self.render_context_facts.borrow().clone();
        let mut refreshed = self.current_render_facts();
        if let Some(previous) = previous {
            refreshed.target_definition_identity = previous.target_definition_identity;
            refreshed.registration_selector = previous.registration_selector;
            refreshed.usage = previous.usage;
        }
        *self.render_context_facts.borrow_mut() = Some(refreshed);
    }

    /// Create a usage error for this context.
    ///
    /// Returns a [`ClickError::UsageError`] with the given message.
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::ContextBuilder;
    /// use click::error::ClickError;
    ///
    /// let ctx = ContextBuilder::new().info_name("myapp").build();
    /// let err = ctx.fail("invalid input");
    ///
    /// assert!(matches!(err, ClickError::UsageError { .. }));
    /// ```
    pub fn fail(&self, message: &str) -> ClickError {
        ClickError::usage(message)
    }

    /// Create an abort error.
    ///
    /// Returns a [`ClickError::Abort`].
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::ContextBuilder;
    /// use click::error::ClickError;
    ///
    /// let ctx = ContextBuilder::new().build();
    /// let err = ctx.abort();
    ///
    /// assert!(matches!(err, ClickError::Abort));
    /// ```
    #[inline]
    pub fn abort(&self) -> ClickError {
        ClickError::abort()
    }

    /// Create an exit error with the given code.
    ///
    /// Returns a [`ClickError::Exit`] with the specified exit code.
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::ContextBuilder;
    /// use click::error::ClickError;
    ///
    /// let ctx = ContextBuilder::new().build();
    /// let err = ctx.exit(1);
    ///
    /// assert!(matches!(err, ClickError::Exit { code: 1 }));
    /// ```
    #[inline]
    pub fn exit(&self, code: i32) -> ClickError {
        ClickError::exit(code)
    }

    /// Register a callback to be called when the context is closed.
    ///
    /// This can be used to close resources opened during script execution.
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::ContextBuilder;
    /// use std::sync::atomic::{AtomicBool, Ordering};
    /// use std::sync::Arc;
    ///
    /// let closed = Arc::new(AtomicBool::new(false));
    /// let closed_clone = Arc::clone(&closed);
    ///
    /// let mut ctx = ContextBuilder::new().build();
    /// ctx.call_on_close(move || {
    ///     closed_clone.store(true, Ordering::SeqCst);
    /// });
    ///
    /// assert!(!closed.load(Ordering::SeqCst));
    /// ctx.close().unwrap();
    /// assert!(closed.load(Ordering::SeqCst));
    /// ```
    pub fn call_on_close(&self, f: impl FnOnce() + Send + 'static) {
        let mut callbacks = self.close_callbacks.borrow_mut();
        if callbacks.len() as u64 >= 4_096 {
            self.cleanup_limit_exceeded.set(true);
            return;
        }
        callbacks.push(Box::new(f));
    }

    /// Invoke all close callbacks.
    ///
    /// This runs all functions registered with [`call_on_close`](Self::call_on_close)
    /// in reverse order (last registered, first called).
    pub fn close(&self) -> std::result::Result<(), ContextCleanupError> {
        let callbacks: Vec<_> = self.close_callbacks.borrow_mut().drain(..).collect();
        let mut failures = Vec::new();
        for callback in callbacks.into_iter().rev() {
            if let Err(payload) = catch_unwind(AssertUnwindSafe(callback)) {
                failures.push(panic_payload_message(payload.as_ref()));
            }
        }
        let entry_limit_exceeded = self.cleanup_limit_exceeded.replace(false);
        if entry_limit_exceeded || !failures.is_empty() {
            Err(ContextCleanupError {
                failures,
                entry_limit_exceeded,
            })
        } else {
            Ok(())
        }
    }

    /// Look up a default value for a parameter from the default_map.
    ///
    /// Returns `None` if no default_map is set or the parameter is not in the map.
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::ContextBuilder;
    /// use click::ClickValue;
    /// use std::collections::HashMap;
    ///
    /// let mut defaults = HashMap::new();
    /// defaults.insert("count".to_string(), ClickValue::I64(10));
    ///
    /// let ctx = ContextBuilder::new()
    ///     .default_map(defaults)
    ///     .build();
    ///
    /// let default = ctx.lookup_default("count");
    /// assert_eq!(default.and_then(ClickValue::as_i64), Some(10));
    /// ```
    pub fn lookup_default(&self, name: &str) -> Option<&ClickValue> {
        self.default_map.as_ref().and_then(|map| map.get(name))
    }

    /// Look up and clone a value from the default map.
    pub fn lookup_default_value(&self, name: &str) -> Option<ClickValue> {
        self.default_map
            .as_ref()
            .and_then(|map| map.get(name))
            .cloned()
    }

    /// Programmatically invoke another command with the given arguments.
    ///
    /// This creates a child context for the invoked command and runs it.
    /// The invoked command will have this context as its parent.
    ///
    /// This is useful for calling other commands from within a command callback,
    /// similar to Python Click's `ctx.invoke()`.
    ///
    /// # Arguments
    ///
    /// * `cmd` - The command to invoke
    /// * `args` - The arguments to pass to the command
    ///
    /// # Example
    ///
    /// ```
    /// use click::command::Command;
    /// use click::context::ContextBuilder;
    /// use click::ClickValue;
    /// use std::sync::Arc;
    /// use std::sync::atomic::{AtomicBool, Ordering};
    ///
    /// let invoked = Arc::new(AtomicBool::new(false));
    /// let invoked_clone = Arc::clone(&invoked);
    ///
    /// let other_cmd = Command::new("other")
    ///     .callback(move |_ctx| {
    ///         invoked_clone.store(true, Ordering::SeqCst);
    ///         Ok(ClickValue::Null)
    ///     })
    ///     .build();
    ///
    /// let ctx = Arc::new(ContextBuilder::new().info_name("main").build());
    /// let result = ctx.invoke(&other_cmd, &[]);
    /// assert!(result.is_ok());
    /// assert!(invoked.load(Ordering::SeqCst));
    /// ```
    pub fn invoke(
        self: &Arc<Self>,
        cmd: &dyn crate::group::CommandLike,
        args: &[String],
    ) -> Result<ClickValue, ClickError> {
        // Get the command name for the child context
        let cmd_name = cmd.name().unwrap_or("invoked");

        // Create child context with this context as parent
        let child_ctx = cmd.make_context(cmd_name, args.to_vec(), Some(Arc::clone(self)))?;
        let child_ctx = Arc::new(child_ctx);

        let scope = enter_context(Arc::clone(&child_ctx));
        let result = cmd.invoke(&child_ctx);
        finish_context(scope, result)
    }

    /// Forward the current context's parameters to another command.
    ///
    /// This is similar to [`invoke`](Self::invoke), but reuses the current context's
    /// parameter values instead of parsing new arguments. The invoked command will
    /// see the same parameter values as this context.
    ///
    /// This is useful for delegating to another command while preserving the
    /// current context's state, similar to Python Click's `ctx.forward()`.
    ///
    /// # Arguments
    ///
    /// * `cmd` - The command to forward to
    ///
    /// # Example
    ///
    /// ```
    /// use click::command::Command;
    /// use click::context::ContextBuilder;
    /// use click::group::CommandLike;
    /// use click::ClickValue;
    /// use std::sync::Arc;
    ///
    /// let other_cmd = Command::new("other")
    ///     .callback(|ctx| {
    ///         // This command will see the forwarded params
    ///         if let Some(name) = ctx.get_param("name").and_then(ClickValue::as_str) {
    ///             println!("Forwarded name: {}", name);
    ///         }
    ///         Ok(ClickValue::Null)
    ///     })
    ///     .build();
    ///
    /// let mut ctx = ContextBuilder::new().info_name("main").build();
    /// ctx.params_mut()
    ///     .insert("name".to_string(), ClickValue::String("Alice".to_string()));
    /// let ctx = Arc::new(ctx);
    ///
    /// let result = ctx.forward(&other_cmd);
    /// assert!(result.is_ok());
    /// ```
    pub fn forward(
        self: &Arc<Self>,
        cmd: &dyn crate::group::CommandLike,
    ) -> Result<ClickValue, ClickError> {
        // Get the command name for the child context
        let cmd_name = cmd.name().unwrap_or("forwarded");

        // Create a child context builder with this context as parent
        let child_builder = ContextBuilder::new()
            .info_name(cmd_name)
            .parent(Arc::clone(self));

        // If the parent has an obj, it will be inherited via ContextBuilder.
        // Build the child context
        let mut child_ctx = child_builder.build();

        // Copy all parameters from this context to the child
        for (key, value) in self.params.iter() {
            child_ctx.params.insert(key.clone(), value.clone());
        }

        // Copy parameter sources
        for (key, source) in self.parameter_source.iter() {
            child_ctx.parameter_source.insert(key.clone(), *source);
        }

        let child_ctx = Arc::new(child_ctx);

        let scope = enter_context(Arc::clone(&child_ctx));
        let result = cmd.invoke(&child_ctx);
        finish_context(scope, result)
    }

    /// Execute a function with a resource, ensuring cleanup on close.
    ///
    /// This is a convenience method that combines resource registration with
    /// immediate use. The resource is passed to the provided function, and
    /// a cleanup callback is registered via [`call_on_close`](Self::call_on_close).
    ///
    /// This pattern is useful for managing resources like file handles,
    /// database connections, or other cleanup-requiring objects within
    /// command execution.
    ///
    /// # Type Parameters
    ///
    /// * `T` - The resource type (must be `Send + 'static`)
    /// * `F` - The function to execute with the resource
    /// * `C` - The cleanup function
    /// * `R` - The return type of the function
    ///
    /// # Arguments
    ///
    /// * `resource` - The resource to manage
    /// * `f` - The function to execute with the resource
    /// * `cleanup` - The cleanup function to run when the context closes
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::ContextBuilder;
    /// use std::sync::Arc;
    /// use std::sync::atomic::{AtomicBool, Ordering};
    ///
    /// struct Resource {
    ///     value: i32,
    /// }
    ///
    /// let cleaned_up = Arc::new(AtomicBool::new(false));
    /// let cleaned_up_clone = Arc::clone(&cleaned_up);
    ///
    /// let ctx = ContextBuilder::new().build();
    ///
    /// let result = ctx.with_resource(
    ///     Resource { value: 42 },
    ///     |res| res.value * 2,
    ///     move || {
    ///         cleaned_up_clone.store(true, Ordering::SeqCst);
    ///     },
    /// );
    ///
    /// assert_eq!(result, 84);
    /// assert!(!cleaned_up.load(Ordering::SeqCst)); // Not yet cleaned up
    ///
    /// ctx.close().unwrap();
    /// assert!(cleaned_up.load(Ordering::SeqCst)); // Now cleaned up
    /// ```
    pub fn with_resource<T, F, C, R>(&self, resource: T, f: F, cleanup: C) -> R
    where
        T: Send + 'static,
        F: FnOnce(&T) -> R,
        C: FnOnce() + Send + 'static,
    {
        // Register the cleanup callback
        self.call_on_close(cleanup);

        // Execute the function with the resource
        f(&resource)
    }
}

/// Builder for creating [`Context`] instances with custom settings.
///
/// # Example
///
/// ```
/// use click::context::ContextBuilder;
///
/// let ctx = ContextBuilder::new()
///     .info_name("myapp")
///     .allow_extra_args(true)
///     .terminal_width(100)
///     .color(true)
///     .build();
///
/// assert_eq!(ctx.info_name(), Some("myapp"));
/// assert!(ctx.allow_extra_args());
/// assert_eq!(ctx.terminal_width(), Some(100));
/// assert_eq!(ctx.color(), Some(true));
/// ```
#[derive(Default)]
pub struct ContextBuilder {
    parent: Option<Arc<Context>>,
    info_name: Option<String>,
    obj: Option<ClickValue>,
    auto_envvar_prefix: Option<String>,
    default_map: Option<HashMap<String, ClickValue>>,
    resources: HashMap<String, ResourceValue>,
    environment: Option<ClickEnvironment>,
    logical_cwd: Option<LogicalCwd>,
    path_flavor: Option<PathFlavor>,
    host: Option<InvocationHost>,
    terminal: Option<TerminalProfile>,
    output: Option<OutputRecorder>,
    invocation_limits: Option<InvocationLimits>,
    input_carrier: bool,
    terminal_width: Option<usize>,
    max_content_width: Option<usize>,
    resilient_parsing: bool,
    allow_extra_args: Option<bool>,
    allow_interspersed_args: Option<bool>,
    ignore_unknown_options: Option<bool>,
    help_option_names: Option<Vec<String>>,
    color: Option<bool>,
    show_default: Option<bool>,
    help_renderer: Option<HelpRenderer>,
}

impl ContextBuilder {
    /// Create a new context builder with default settings.
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the parent context.
    ///
    /// Settings like `terminal_width`, `color`, and `show_default` will be
    /// inherited from the parent if not explicitly set.
    pub fn parent(mut self, parent: Arc<Context>) -> Self {
        self.parent = Some(parent);
        self
    }

    /// Set the info name for this context.
    ///
    /// This is typically the command name.
    pub fn info_name(mut self, name: impl Into<String>) -> Self {
        self.info_name = Some(name.into());
        self
    }

    /// Set the user object.
    ///
    /// If not set and there's a parent context, the parent's obj will be inherited.
    pub fn obj(mut self, obj: impl Into<ClickValue>) -> Self {
        self.obj = Some(obj.into());
        self
    }

    /// Set the auto envvar prefix.
    ///
    /// If set, parameters can automatically read from environment variables
    /// with the format `{PREFIX}_{PARAM_NAME}`.
    pub fn auto_envvar_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.auto_envvar_prefix = Some(prefix.into());
        self
    }

    /// Set the default map.
    ///
    /// This provides default values for parameters that override the parameter's
    /// own default.
    pub fn default_map(mut self, map: HashMap<String, ClickValue>) -> Self {
        self.default_map = Some(map);
        self
    }

    /// Add a Rust-only application service to the invocation context.
    pub fn resource<T>(mut self, name: impl Into<String>, resource: T) -> Self
    where
        T: Any + Send + Sync + 'static,
    {
        self.resources.insert(name.into(), Arc::new(resource));
        self
    }

    /// Supply the closed, process-independent invocation inputs.
    pub fn invocation_inputs(
        mut self,
        environment: ClickEnvironment,
        logical_cwd: LogicalCwd,
        path_flavor: PathFlavor,
        host: InvocationHost,
        terminal: TerminalProfile,
        output: OutputRecorder,
    ) -> Self {
        self.environment = Some(environment);
        self.logical_cwd = Some(logical_cwd);
        self.path_flavor = Some(path_flavor);
        self.host = Some(host);
        self.terminal = Some(terminal);
        self.output = Some(output);
        self.input_carrier = true;
        self
    }

    /// Supply the exact finite limits for this invocation and all child contexts.
    pub fn invocation_limits(mut self, limits: InvocationLimits) -> Self {
        self.invocation_limits = Some(limits);
        self
    }

    /// Supply a closed environment without changing other invocation inputs.
    pub fn environment(mut self, environment: ClickEnvironment) -> Self {
        self.environment = Some(environment);
        self
    }

    /// Set the terminal width.
    pub fn terminal_width(mut self, width: usize) -> Self {
        self.terminal_width = Some(width);
        self
    }

    /// Set the maximum content width for help text.
    pub fn max_content_width(mut self, width: usize) -> Self {
        self.max_content_width = Some(width);
        self
    }

    /// Enable or disable resilient parsing mode.
    ///
    /// In resilient parsing mode, Click will parse without interactivity or
    /// callback invocation. This is useful for shell completion.
    pub fn resilient_parsing(mut self, enabled: bool) -> Self {
        self.resilient_parsing = enabled;
        self
    }

    /// Set whether extra arguments are allowed.
    pub fn allow_extra_args(mut self, allow: bool) -> Self {
        self.allow_extra_args = Some(allow);
        self
    }

    /// Set whether interspersed arguments are allowed.
    pub fn allow_interspersed_args(mut self, allow: bool) -> Self {
        self.allow_interspersed_args = Some(allow);
        self
    }

    /// Set whether unknown options should be ignored.
    pub fn ignore_unknown_options(mut self, ignore: bool) -> Self {
        self.ignore_unknown_options = Some(ignore);
        self
    }

    /// Set the help option names.
    ///
    /// Default is `["--help"]`.
    pub fn help_option_names(mut self, names: Vec<String>) -> Self {
        self.help_option_names = Some(names);
        self
    }

    /// Set the color setting.
    pub fn color(mut self, color: bool) -> Self {
        self.color = Some(color);
        self
    }

    /// Set the show_default setting.
    pub fn show_default(mut self, show: bool) -> Self {
        self.show_default = Some(show);
        self
    }

    /// Install a pluggable help renderer.
    ///
    /// When installed on the root context, `Group::invoke` will call this
    /// renderer for any subcommand's `--help` request (`Exit{0}` from
    /// `make_context`) instead of falling back to `cmd.get_help()`.
    ///
    /// The renderer is inherited by child contexts through the parent chain;
    /// you only need to install it once on the root.
    ///
    /// # Example
    ///
    /// ```
    /// use click::context::{ContextBuilder, HelpRenderer};
    /// use std::sync::Arc;
    ///
    /// let renderer: HelpRenderer = Arc::new(|cmd, ctx| {
    ///     format!("CUSTOM HELP: {}", ctx.info_name().unwrap_or(""))
    /// });
    ///
    /// let ctx = ContextBuilder::new()
    ///     .info_name("myapp")
    ///     .help_renderer(renderer)
    ///     .build();
    ///
    /// assert!(ctx.help_renderer().is_some());
    /// ```
    pub fn help_renderer(mut self, renderer: HelpRenderer) -> Self {
        self.help_renderer = Some(renderer);
        self
    }

    /// Build the context.
    pub fn build(self) -> Context {
        // Inherit values from parent if not explicitly set
        let (terminal_width, max_content_width, color, show_default, help_option_names, obj, meta) =
            if let Some(ref parent) = self.parent {
                (
                    self.terminal_width.or(parent.terminal_width),
                    self.max_content_width.or(parent.max_content_width),
                    self.color.or(parent.color),
                    self.show_default.or(parent.show_default),
                    self.help_option_names
                        .unwrap_or_else(|| parent.help_option_names.clone()),
                    // Inherit obj from parent if not explicitly set
                    self.obj.or_else(|| parent.obj.clone()),
                    // Clone meta from parent (child starts with parent's metadata)
                    parent.meta.clone(),
                )
            } else {
                (
                    self.terminal_width,
                    self.max_content_width,
                    self.color,
                    self.show_default,
                    self.help_option_names
                        .unwrap_or_else(|| vec!["--help".to_string()]),
                    self.obj,
                    HashMap::new(),
                )
            };

        // Compute auto_envvar_prefix
        let auto_envvar_prefix = if let Some(prefix) = self.auto_envvar_prefix {
            // Normalize: uppercase and replace dashes with underscores
            Some(prefix.to_uppercase().replace('-', "_"))
        } else if let (Some(ref parent), Some(ref info_name)) = (&self.parent, &self.info_name) {
            // Expand from parent's prefix
            parent.auto_envvar_prefix.as_ref().map(|parent_prefix| {
                format!(
                    "{}_{}",
                    parent_prefix,
                    info_name.to_uppercase().replace('-', "_")
                )
            })
        } else {
            None
        };

        // Inherit default_map from parent, with child overrides.
        let parent_default_map = self
            .parent
            .as_ref()
            .and_then(|parent| parent.default_map.clone());
        let default_map = match (parent_default_map, self.default_map) {
            (Some(mut inherited), Some(child)) => {
                for (key, value) in child {
                    inherited.insert(key, value);
                }
                Some(inherited)
            }
            (Some(inherited), None) => Some(inherited),
            (None, Some(child)) => Some(child),
            (None, None) => None,
        };

        let mut resources = self
            .parent
            .as_ref()
            .map(|parent| parent.resources.clone())
            .unwrap_or_default();
        resources.extend(self.resources);

        let environment = self
            .environment
            .or_else(|| {
                self.parent
                    .as_ref()
                    .map(|parent| parent.environment.clone())
            })
            .unwrap_or_default();
        let logical_cwd = self
            .logical_cwd
            .or_else(|| {
                self.parent
                    .as_ref()
                    .map(|parent| parent.logical_cwd.clone())
            })
            .unwrap_or_default();
        let path_flavor = self
            .path_flavor
            .or_else(|| self.parent.as_ref().map(|parent| parent.path_flavor))
            .unwrap_or_default();
        let host = self
            .host
            .or_else(|| self.parent.as_ref().map(|parent| parent.host.clone()))
            .unwrap_or_default();
        let terminal = self
            .terminal
            .or_else(|| self.parent.as_ref().map(|parent| parent.terminal))
            .unwrap_or_default();
        let output = self
            .output
            .or_else(|| self.parent.as_ref().map(|parent| parent.output.clone()))
            .unwrap_or_default();
        let invocation_limits = self
            .invocation_limits
            .or_else(|| self.parent.as_ref().map(|parent| parent.invocation_limits))
            .unwrap_or_default();
        let operation_counter = self
            .parent
            .as_ref()
            .map(|parent| Rc::clone(&parent.operation_counter))
            .unwrap_or_else(|| Rc::new(Cell::new(1)));
        let prompt_delivery_counter = self
            .parent
            .as_ref()
            .map(|parent| Rc::clone(&parent.prompt_delivery_counter))
            .unwrap_or_else(|| Rc::new(Cell::new(1)));
        let help_target_definition = self
            .parent
            .as_ref()
            .map(|parent| Rc::clone(&parent.help_target_definition))
            .unwrap_or_else(|| Rc::new(Cell::new(None)));
        let help_render_facts = self
            .parent
            .as_ref()
            .map(|parent| Rc::clone(&parent.help_render_facts))
            .unwrap_or_else(|| Rc::new(RefCell::new(None)));
        let render_context_facts = self
            .parent
            .as_ref()
            .map(|parent| Rc::clone(&parent.render_context_facts))
            .unwrap_or_else(|| Rc::new(RefCell::new(None)));

        let context_counter = self
            .parent
            .as_ref()
            .map(|parent| Rc::clone(&parent.context_counter))
            .unwrap_or_else(|| Rc::new(Cell::new(1)));
        let context_id = if self.input_carrier {
            None
        } else {
            let value = context_counter.get();
            let next = value
                .checked_add(1)
                .expect("invocation context identity space exhausted");
            context_counter.set(next);
            Some(ContextId(value))
        };
        let context_depth = if self.input_carrier {
            0
        } else {
            self.parent
                .as_ref()
                .map_or(1, |parent| parent.context_depth.saturating_add(1))
        };

        let context = Context {
            context_id,
            context_counter,
            parent: self.parent,
            info_name: self.info_name,
            params: HashMap::new(),
            args: Vec::new(),
            obj,
            meta,
            default_map,
            resources,
            environment,
            logical_cwd,
            path_flavor,
            host,
            terminal,
            output,
            invocation_limits,
            operation_counter,
            prompt_delivery_counter,
            cleanup_limit_exceeded: Cell::new(false),
            context_depth,
            help_target_definition,
            help_render_facts,
            render_context_facts,
            invoked_subcommand: None,
            terminal_width,
            max_content_width,
            allow_extra_args: self.allow_extra_args.unwrap_or(false),
            allow_interspersed_args: self.allow_interspersed_args.unwrap_or(true),
            ignore_unknown_options: self.ignore_unknown_options.unwrap_or(false),
            help_option_names,
            resilient_parsing: self.resilient_parsing,
            auto_envvar_prefix,
            color,
            show_default,
            parameter_source: HashMap::new(),
            close_callbacks: RefCell::new(Vec::new()),
            help_renderer: self.help_renderer,
        };
        if context.context_id.is_some() {
            let previous = context.render_context_facts.borrow().clone();
            let mut facts = context.current_render_facts();
            if let Some(previous) = previous {
                if let Some(selector) = previous.registration_selector {
                    facts.target_definition_identity = Some(selector.target_definition_identity);
                    if previous.target_definition_identity
                        == Some(selector.target_definition_identity)
                    {
                        facts.usage = previous.usage;
                    }
                    facts.registration_selector = Some(selector);
                }
            }
            *context.render_context_facts.borrow_mut() = Some(facts);
        }
        context
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn test_context_default_values() {
        let ctx = Context::new();

        assert!(ctx.parent().is_none());
        assert!(ctx.info_name().is_none());
        assert!(ctx.params().is_empty());
        assert!(ctx.args().is_empty());
        assert!(!ctx.allow_extra_args());
        assert!(ctx.allow_interspersed_args());
        assert!(!ctx.ignore_unknown_options());
        assert_eq!(ctx.help_option_names(), &["--help".to_string()]);
        assert!(!ctx.resilient_parsing());
        assert!(ctx.auto_envvar_prefix().is_none());
        assert!(ctx.color().is_none());
        assert!(ctx.show_default().is_none());
    }

    #[test]
    fn fallible_context_writers_return_the_stable_output_limit_receipt() {
        let output = OutputRecorder::with_limits(1, 3);
        let ctx = ContextBuilder::new()
            .invocation_inputs(
                ClickEnvironment::default(),
                LogicalCwd::default(),
                PathFlavor::default(),
                InvocationHost::default(),
                TerminalProfile::default(),
                output.clone(),
            )
            .build();

        assert_eq!(ctx.try_write_stdout(b"abc"), Ok(()));
        let first = ctx.try_write_stderr(Vec::new()).unwrap_err();
        assert_eq!(first.attempted_events, 2);
        assert_eq!(first.attempted_bytes, 3);
        assert_eq!(ctx.try_write_stdout(Vec::new()).unwrap_err(), first);
        assert_eq!(output.combined_bytes(), b"abc");
    }

    #[test]
    fn test_context_builder() {
        let ctx = ContextBuilder::new()
            .info_name("myapp")
            .allow_extra_args(true)
            .allow_interspersed_args(false)
            .ignore_unknown_options(true)
            .terminal_width(120)
            .max_content_width(100)
            .resilient_parsing(true)
            .auto_envvar_prefix("MYAPP")
            .color(true)
            .show_default(false)
            .help_option_names(vec!["--help".to_string(), "-h".to_string()])
            .build();

        assert_eq!(ctx.info_name(), Some("myapp"));
        assert!(ctx.allow_extra_args());
        assert!(!ctx.allow_interspersed_args());
        assert!(ctx.ignore_unknown_options());
        assert_eq!(ctx.terminal_width(), Some(120));
        assert_eq!(ctx.max_content_width(), Some(100));
        assert!(ctx.resilient_parsing());
        assert_eq!(ctx.auto_envvar_prefix(), Some("MYAPP"));
        assert_eq!(ctx.color(), Some(true));
        assert_eq!(ctx.show_default(), Some(false));
        assert_eq!(
            ctx.help_option_names(),
            &["--help".to_string(), "-h".to_string()]
        );
    }

    #[test]
    fn test_parent_child_context_chain() {
        let parent = Arc::new(
            ContextBuilder::new()
                .info_name("cli")
                .terminal_width(100)
                .color(true)
                .build(),
        );

        let child = ContextBuilder::new()
            .info_name("subcommand")
            .parent(Arc::clone(&parent))
            .build();

        // Child inherits from parent
        assert_eq!(child.terminal_width(), Some(100));
        assert_eq!(child.color(), Some(true));

        // Parent reference is correct
        assert!(child.parent().is_some());
        assert_eq!(child.parent().unwrap().info_name(), Some("cli"));
    }

    #[test]
    fn test_command_path() {
        let root = Arc::new(ContextBuilder::new().info_name("cli").build());
        let sub = Arc::new(
            ContextBuilder::new()
                .info_name("group")
                .parent(Arc::clone(&root))
                .build(),
        );
        let leaf = ContextBuilder::new()
            .info_name("command")
            .parent(sub)
            .build();

        assert_eq!(root.command_path(), "cli");
        assert_eq!(leaf.command_path(), "cli group command");
    }

    #[test]
    fn test_find_root() {
        let root = Arc::new(ContextBuilder::new().info_name("cli").build());
        let child = Arc::new(
            ContextBuilder::new()
                .info_name("sub")
                .parent(Arc::clone(&root))
                .build(),
        );
        let grandchild = ContextBuilder::new()
            .info_name("leaf")
            .parent(child)
            .build();

        assert_eq!(grandchild.find_root().info_name(), Some("cli"));
    }

    #[test]
    fn test_thread_local_stack() {
        // Ensure stack is empty initially
        assert!(get_current_context().is_none());

        let ctx1 = Arc::new(ContextBuilder::new().info_name("ctx1").build());
        let ctx2 = Arc::new(ContextBuilder::new().info_name("ctx2").build());

        // Push first context
        push_context(Arc::clone(&ctx1));
        assert_eq!(get_current_context().unwrap().info_name(), Some("ctx1"));

        // Push second context
        push_context(Arc::clone(&ctx2));
        assert_eq!(get_current_context().unwrap().info_name(), Some("ctx2"));

        // Pop returns the top context
        let popped = pop_context();
        assert_eq!(popped.unwrap().info_name(), Some("ctx2"));
        assert_eq!(get_current_context().unwrap().info_name(), Some("ctx1"));

        // Clean up
        pop_context();
        assert!(get_current_context().is_none());
    }

    #[test]
    fn test_parameter_source_tracking() {
        let mut ctx = Context::new();

        // Initially no source
        assert!(ctx.get_parameter_source("name").is_none());

        // Set source
        ctx.set_parameter_source("name", ParameterSource::CommandLine);
        assert_eq!(
            ctx.get_parameter_source("name"),
            Some(ParameterSource::CommandLine)
        );

        // Update source
        ctx.set_parameter_source("name", ParameterSource::Environment);
        assert_eq!(
            ctx.get_parameter_source("name"),
            Some(ParameterSource::Environment)
        );
    }

    #[test]
    fn render_facts_refresh_parameter_sources_without_losing_target_metadata() {
        let mut context = ContextBuilder::new().info_name("root").build();
        let definition = [7; 16];
        context.record_render_target(definition, "Usage: root".to_string());
        context.set_parameter_source("name", ParameterSource::CommandLine);
        let facts = context.recorded_render_facts().unwrap();
        assert_eq!(facts.target_definition_identity, Some(definition));
        assert_eq!(facts.usage.as_deref(), Some("Usage: root"));
        assert_eq!(
            facts.parameter_sources,
            vec![("name".to_string(), ParameterSource::CommandLine)]
        );
    }

    #[test]
    fn test_close_callbacks() {
        let counter = Arc::new(AtomicUsize::new(0));
        let c1 = Arc::clone(&counter);
        let c2 = Arc::clone(&counter);
        let c3 = Arc::clone(&counter);

        let ctx = Context::new();

        // Register callbacks - they record the order they were called
        ctx.call_on_close(move || {
            c1.fetch_add(1, Ordering::SeqCst);
        });
        ctx.call_on_close(move || {
            c2.fetch_add(10, Ordering::SeqCst);
        });
        ctx.call_on_close(move || {
            c3.fetch_add(100, Ordering::SeqCst);
        });

        assert_eq!(counter.load(Ordering::SeqCst), 0);

        ctx.close().unwrap();

        // All callbacks should have run
        assert_eq!(counter.load(Ordering::SeqCst), 111);

        // Calling close again should do nothing (callbacks are drained)
        ctx.close().unwrap();
        assert_eq!(counter.load(Ordering::SeqCst), 111);
    }

    #[test]
    fn implicit_scope_drop_never_panics_but_explicit_finish_reports_cleanup_failure() {
        let implicit = Arc::new(ContextBuilder::new().info_name("implicit").build());
        implicit.call_on_close(|| panic!("implicit cleanup"));
        let scope = enter_context(implicit);

        let dropped = catch_unwind(AssertUnwindSafe(|| drop(scope)));

        assert!(dropped.is_ok());
        assert!(get_current_context().is_none());

        let explicit = Arc::new(ContextBuilder::new().info_name("explicit").build());
        explicit.call_on_close(|| panic!("explicit cleanup"));
        let error = enter_context(explicit).finish().unwrap_err();

        assert!(error.message().contains("explicit cleanup"));
        assert!(get_current_context().is_none());
    }

    #[test]
    fn explicit_finish_retains_every_cleanup_failure_in_execution_order() {
        let context = Arc::new(ContextBuilder::new().info_name("cleanup-order").build());
        context.call_on_close(|| panic!("registered-first"));
        context.call_on_close(|| panic!("registered-second"));
        let result = finish_context::<()>(
            enter_context(context),
            Err(ClickError::usage("primary failure")),
        );
        let Err(ClickError::Structured {
            primary,
            secondary,
            suppressed_outcome: None,
        }) = result
        else {
            panic!("primary plus cleanup failures must be structured")
        };
        assert!(matches!(*primary, ClickError::UsageError { .. }));
        assert_eq!(secondary.len(), 2);
        assert!(secondary[0].to_string().contains("registered-second"));
        assert!(secondary[1].to_string().contains("registered-first"));
    }

    #[test]
    fn cleanup_registration_limit_is_exact_and_suppresses_success() {
        let context = Arc::new(ContextBuilder::new().info_name("cleanup-limit").build());
        for _ in 0..=4_096 {
            context.call_on_close(|| {});
        }
        let result = finish_context(enter_context(context), Ok(()));
        let Err(ClickError::Structured {
            primary,
            secondary,
            suppressed_outcome: Some(SuppressedOutcome::Completed),
        }) = result
        else {
            panic!("cleanup limit must replace success with a structured failure")
        };
        assert!(secondary.is_empty());
        assert!(matches!(
            *primary,
            ClickError::ExecutionLimitExceeded {
                name: "cleanup_entries",
                actual: 4_097,
                maximum: 4_096,
            }
        ));
    }

    #[test]
    fn test_error_creation() {
        let ctx = ContextBuilder::new().info_name("myapp").build();

        let usage_err = ctx.fail("something went wrong");
        assert!(matches!(usage_err, ClickError::UsageError { .. }));
        assert_eq!(usage_err.exit_code(), 2);

        let abort_err = ctx.abort();
        assert!(matches!(abort_err, ClickError::Abort));
        assert_eq!(abort_err.exit_code(), 1);

        let exit_err = ctx.exit(42);
        assert!(matches!(exit_err, ClickError::Exit { code: 42 }));
        assert_eq!(exit_err.exit_code(), 42);
    }

    #[test]
    fn test_params_access() {
        let mut ctx = Context::new();

        ctx.params_mut()
            .insert("count".to_string(), ClickValue::I64(42));
        ctx.params_mut()
            .insert("name".to_string(), ClickValue::String("Alice".to_string()));

        assert_eq!(
            ctx.get_param("count").and_then(ClickValue::as_i64),
            Some(42)
        );
        assert_eq!(
            ctx.get_param("name").and_then(ClickValue::as_str),
            Some("Alice")
        );
        assert_eq!(ctx.get_param("name").and_then(ClickValue::as_i64), None);
        assert!(ctx.get_param("missing").is_none());
    }

    #[test]
    fn test_obj_access() {
        #[derive(Debug, PartialEq)]
        struct AppState {
            value: i32,
        }

        let ctx = ContextBuilder::new()
            .obj(ClickValue::String("profile-a".to_string()))
            .resource("app_state", AppState { value: 123 })
            .build();

        assert_eq!(ctx.obj().and_then(ClickValue::as_str), Some("profile-a"));

        let state = ctx.get_resource::<AppState>("app_state").unwrap();
        assert_eq!(state.value, 123);
        assert!(ctx.get_resource::<String>("app_state").is_none());
    }

    #[test]
    fn test_lookup_default() {
        let mut defaults = HashMap::new();
        defaults.insert("count".to_string(), ClickValue::I64(42));
        defaults.insert(
            "name".to_string(),
            ClickValue::String("default".to_string()),
        );

        let ctx = ContextBuilder::new().default_map(defaults).build();

        let count_default = ctx.lookup_default("count").unwrap();
        assert_eq!(count_default.as_i64(), Some(42));

        let name_default = ctx.lookup_default("name").unwrap();
        assert_eq!(name_default.as_str(), Some("default"));

        assert!(ctx.lookup_default("missing").is_none());
    }

    #[test]
    fn test_default_map_inheritance() {
        let mut parent_defaults = HashMap::new();
        parent_defaults.insert("count".to_string(), ClickValue::I64(5));

        let parent = Arc::new(ContextBuilder::new().default_map(parent_defaults).build());

        let mut child_defaults = HashMap::new();
        child_defaults.insert("count".to_string(), ClickValue::I64(10));
        child_defaults.insert("name".to_string(), ClickValue::String("Bob".to_string()));

        let child = ContextBuilder::new()
            .parent(Arc::clone(&parent))
            .default_map(child_defaults)
            .build();

        let count_default = child.lookup_default("count").unwrap();
        assert_eq!(count_default.as_i64(), Some(10));

        let name_default = child.lookup_default("name").unwrap();
        assert_eq!(name_default.as_str(), Some("Bob"));
    }

    #[test]
    fn test_auto_envvar_prefix_normalization() {
        // Direct prefix is normalized
        let ctx = ContextBuilder::new().auto_envvar_prefix("my-app").build();
        assert_eq!(ctx.auto_envvar_prefix(), Some("MY_APP"));

        // Inherited prefix is expanded
        let parent = Arc::new(ContextBuilder::new().auto_envvar_prefix("MY_APP").build());
        let child = ContextBuilder::new()
            .info_name("sub-cmd")
            .parent(parent)
            .build();
        assert_eq!(child.auto_envvar_prefix(), Some("MY_APP_SUB_CMD"));
    }

    #[test]
    fn test_args_access() {
        let mut ctx = Context::new();

        assert!(ctx.args().is_empty());

        ctx.args_mut().push("extra1".to_string());
        ctx.args_mut().push("extra2".to_string());

        assert_eq!(ctx.args(), &["extra1", "extra2"]);
    }

    #[test]
    fn test_meta_access() {
        let mut ctx = Context::new();

        ctx.meta_mut()
            .insert("mymodule.key".to_string(), ClickValue::I64(42));

        assert_eq!(
            ctx.get_meta("mymodule.key").and_then(ClickValue::as_i64),
            Some(42)
        );
        assert_eq!(
            ctx.get_meta("mymodule.key").and_then(ClickValue::as_str),
            None
        );
        assert!(ctx.get_meta("other.key").is_none());
    }

    #[test]
    fn test_invoked_subcommand() {
        let mut ctx = Context::new();

        assert!(ctx.invoked_subcommand().is_none());

        ctx.set_invoked_subcommand(Some("subcommand".to_string()));
        assert_eq!(ctx.invoked_subcommand(), Some("subcommand"));

        ctx.set_invoked_subcommand(Some("*".to_string()));
        assert_eq!(ctx.invoked_subcommand(), Some("*"));

        ctx.set_invoked_subcommand(None);
        assert!(ctx.invoked_subcommand().is_none());
    }

    // =========================================================================
    // Tests for Context helper methods: invoke, forward, with_resource
    // =========================================================================

    #[test]
    fn test_context_invoke_command() {
        use crate::command::Command;
        use std::sync::atomic::{AtomicBool, Ordering};

        let invoked = Arc::new(AtomicBool::new(false));
        let invoked_clone = Arc::clone(&invoked);

        let other_cmd = Command::new("other")
            .callback(move |_ctx| {
                invoked_clone.store(true, Ordering::SeqCst);
                Ok(ClickValue::Null)
            })
            .build();

        let ctx = Arc::new(ContextBuilder::new().info_name("main").build());
        let result = ctx.invoke(&other_cmd, &[]);

        assert!(result.is_ok());
        assert!(invoked.load(Ordering::SeqCst));
    }

    #[test]
    fn test_context_invoke_with_args() {
        use crate::argument::Argument;
        use crate::command::Command;
        use std::sync::Mutex;

        let captured_name = Arc::new(Mutex::new(String::new()));
        let captured_clone = Arc::clone(&captured_name);

        let other_cmd = Command::new("greet")
            .argument(Argument::new("name").build())
            .callback(move |ctx| {
                if let Some(name) = ctx.get_param("name").and_then(ClickValue::as_str) {
                    let mut lock = captured_clone.lock().unwrap();
                    *lock = name.to_string();
                }
                Ok(ClickValue::Null)
            })
            .build();

        let ctx = Arc::new(ContextBuilder::new().info_name("main").build());
        let result = ctx.invoke(&other_cmd, &["Alice".to_string()]);

        assert!(result.is_ok());
        let name = captured_name.lock().unwrap();
        assert_eq!(*name, "Alice");
    }

    #[test]
    fn test_context_invoke_creates_child_context() {
        use crate::command::Command;
        use std::sync::Mutex;

        let parent_name = Arc::new(Mutex::new(None::<String>));
        let parent_clone = Arc::clone(&parent_name);

        let other_cmd = Command::new("child")
            .callback(move |ctx| {
                if let Some(parent) = ctx.parent() {
                    let mut lock = parent_clone.lock().unwrap();
                    *lock = parent.info_name().map(|s| s.to_string());
                }
                Ok(ClickValue::Null)
            })
            .build();

        let ctx = Arc::new(ContextBuilder::new().info_name("main").build());
        let result = ctx.invoke(&other_cmd, &[]);

        assert!(result.is_ok());
        let captured = parent_name.lock().unwrap();
        assert_eq!(*captured, Some("main".to_string()));
    }

    #[test]
    fn test_context_forward_copies_params() {
        use crate::command::Command;
        use std::sync::Mutex;

        let forwarded_name = Arc::new(Mutex::new(None::<String>));
        let forwarded_clone = Arc::clone(&forwarded_name);

        let other_cmd = Command::new("receiver")
            .callback(move |ctx| {
                let mut lock = forwarded_clone.lock().unwrap();
                *lock = ctx
                    .get_param("name")
                    .and_then(ClickValue::as_str)
                    .map(str::to_string);
                Ok(ClickValue::Null)
            })
            .build();

        let mut ctx = ContextBuilder::new().info_name("sender").build();
        ctx.params_mut().insert(
            "name".to_string(),
            ClickValue::String("Forwarded".to_string()),
        );
        let ctx = Arc::new(ctx);

        let result = ctx.forward(&other_cmd);

        assert!(result.is_ok());
        let captured = forwarded_name.lock().unwrap();
        assert_eq!(*captured, Some("Forwarded".to_string()));
    }

    #[test]
    fn test_context_forward_copies_multiple_params() {
        use crate::command::Command;
        use std::sync::Mutex;

        let forwarded_params = Arc::new(Mutex::new((None::<String>, None::<i64>)));
        let params_clone = Arc::clone(&forwarded_params);

        let other_cmd = Command::new("receiver")
            .callback(move |ctx| {
                let mut lock = params_clone.lock().unwrap();
                lock.0 = ctx
                    .get_param("name")
                    .and_then(ClickValue::as_str)
                    .map(str::to_string);
                lock.1 = ctx.get_param("count").and_then(ClickValue::as_i64);
                Ok(ClickValue::Null)
            })
            .build();

        let mut ctx = ContextBuilder::new().info_name("sender").build();
        ctx.params_mut()
            .insert("name".to_string(), ClickValue::String("Test".to_string()));
        ctx.params_mut()
            .insert("count".to_string(), ClickValue::I64(42));
        let ctx = Arc::new(ctx);

        let result = ctx.forward(&other_cmd);

        assert!(result.is_ok());
        let captured = forwarded_params.lock().unwrap();
        assert_eq!(captured.0, Some("Test".to_string()));
        assert_eq!(captured.1, Some(42));
    }

    #[test]
    fn test_context_forward_copies_parameter_sources() {
        use crate::command::Command;
        use std::sync::Mutex;

        let forwarded_source = Arc::new(Mutex::new(None::<ParameterSource>));
        let source_clone = Arc::clone(&forwarded_source);

        let other_cmd = Command::new("receiver")
            .callback(move |ctx| {
                let mut lock = source_clone.lock().unwrap();
                *lock = ctx.get_parameter_source("name");
                Ok(ClickValue::Null)
            })
            .build();

        let mut ctx = ContextBuilder::new().info_name("sender").build();
        ctx.params_mut()
            .insert("name".to_string(), ClickValue::String("Test".to_string()));
        ctx.set_parameter_source("name", ParameterSource::CommandLine);
        let ctx = Arc::new(ctx);

        let result = ctx.forward(&other_cmd);

        assert!(result.is_ok());
        let captured = forwarded_source.lock().unwrap();
        assert_eq!(*captured, Some(ParameterSource::CommandLine));
    }

    #[test]
    fn test_context_forward_creates_child_context() {
        use crate::command::Command;
        use std::sync::Mutex;

        let parent_name = Arc::new(Mutex::new(None::<String>));
        let parent_clone = Arc::clone(&parent_name);

        let other_cmd = Command::new("receiver")
            .callback(move |ctx| {
                if let Some(parent) = ctx.parent() {
                    let mut lock = parent_clone.lock().unwrap();
                    *lock = parent.info_name().map(|s| s.to_string());
                }
                Ok(ClickValue::Null)
            })
            .build();

        let ctx = Arc::new(ContextBuilder::new().info_name("sender").build());
        let result = ctx.forward(&other_cmd);

        assert!(result.is_ok());
        let captured = parent_name.lock().unwrap();
        assert_eq!(*captured, Some("sender".to_string()));
    }

    #[test]
    fn test_with_resource_basic() {
        use std::sync::atomic::{AtomicBool, Ordering};

        struct Resource {
            value: i32,
        }

        let cleaned_up = Arc::new(AtomicBool::new(false));
        let cleaned_up_clone = Arc::clone(&cleaned_up);

        let ctx = ContextBuilder::new().build();

        let result = ctx.with_resource(
            Resource { value: 42 },
            |res| res.value * 2,
            move || {
                cleaned_up_clone.store(true, Ordering::SeqCst);
            },
        );

        assert_eq!(result, 84);
        assert!(!cleaned_up.load(Ordering::SeqCst)); // Not yet cleaned up

        ctx.close().unwrap();
        assert!(cleaned_up.load(Ordering::SeqCst)); // Now cleaned up
    }

    #[test]
    fn test_with_resource_multiple() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let cleanup_count = Arc::new(AtomicUsize::new(0));
        let count1 = Arc::clone(&cleanup_count);
        let count2 = Arc::clone(&cleanup_count);

        let ctx = ContextBuilder::new().build();

        let result1 = ctx.with_resource(
            10,
            |res| *res + 5,
            move || {
                count1.fetch_add(1, Ordering::SeqCst);
            },
        );

        let result2 = ctx.with_resource(
            20,
            |res| *res * 2,
            move || {
                count2.fetch_add(1, Ordering::SeqCst);
            },
        );

        assert_eq!(result1, 15);
        assert_eq!(result2, 40);
        assert_eq!(cleanup_count.load(Ordering::SeqCst), 0);

        ctx.close().unwrap();
        assert_eq!(cleanup_count.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn test_with_resource_string_resource() {
        use std::sync::atomic::{AtomicBool, Ordering};

        let cleaned_up = Arc::new(AtomicBool::new(false));
        let cleaned_up_clone = Arc::clone(&cleaned_up);

        let ctx = ContextBuilder::new().build();

        let result = ctx.with_resource(
            String::from("hello"),
            |s| s.len(),
            move || {
                cleaned_up_clone.store(true, Ordering::SeqCst);
            },
        );

        assert_eq!(result, 5);

        ctx.close().unwrap();
        assert!(cleaned_up.load(Ordering::SeqCst));
    }

    #[test]
    fn test_invoke_error_propagation() {
        use crate::command::Command;
        use crate::error::ClickError;

        let other_cmd = Command::new("failing")
            .callback(|_ctx| Err(ClickError::usage("intentional failure")))
            .build();

        let ctx = Arc::new(ContextBuilder::new().info_name("main").build());
        let result = ctx.invoke(&other_cmd, &[]);

        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(matches!(err, ClickError::UsageError { .. }));
    }

    #[test]
    fn test_forward_error_propagation() {
        use crate::command::Command;
        use crate::error::ClickError;

        let other_cmd = Command::new("failing")
            .callback(|_ctx| Err(ClickError::usage("intentional failure")))
            .build();

        let ctx = Arc::new(ContextBuilder::new().info_name("main").build());
        let result = ctx.forward(&other_cmd);

        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(matches!(err, ClickError::UsageError { .. }));
    }

    #[test]
    fn test_invoke_runs_child_close_callbacks() {
        use crate::command::Command;
        use std::sync::atomic::{AtomicBool, Ordering};

        let child_closed = Arc::new(AtomicBool::new(false));
        let closed_clone = Arc::clone(&child_closed);

        let other_cmd = Command::new("child")
            .callback(move |ctx| {
                let closed_clone = Arc::clone(&closed_clone);
                ctx.call_on_close(move || {
                    closed_clone.store(true, Ordering::SeqCst);
                });
                Ok(ClickValue::Null)
            })
            .build();

        let ctx = Arc::new(ContextBuilder::new().info_name("main").build());
        let result = ctx.invoke(&other_cmd, &[]);

        assert!(result.is_ok());
        // Child context should have been closed after invoke
        assert!(child_closed.load(Ordering::SeqCst));
    }

    #[test]
    fn test_forward_runs_child_close_callbacks() {
        use crate::command::Command;
        use std::sync::atomic::{AtomicBool, Ordering};

        let child_closed = Arc::new(AtomicBool::new(false));
        let closed_clone = Arc::clone(&child_closed);

        let other_cmd = Command::new("child")
            .callback(move |ctx| {
                let closed_clone = Arc::clone(&closed_clone);
                ctx.call_on_close(move || {
                    closed_clone.store(true, Ordering::SeqCst);
                });
                Ok(ClickValue::Null)
            })
            .build();

        let ctx = Arc::new(ContextBuilder::new().info_name("main").build());
        let result = ctx.forward(&other_cmd);

        assert!(result.is_ok());
        // Child context should have been closed after forward
        assert!(child_closed.load(Ordering::SeqCst));
    }

    #[test]
    fn invocation_limits_are_inherited_and_bound_protocol_id_allocation() {
        let limits = InvocationLimits {
            host_calls: 1,
            prompt_attempts: 1,
            path_bytes: 17,
            ..InvocationLimits::default()
        };
        let parent = Arc::new(
            ContextBuilder::new()
                .invocation_limits(limits)
                .info_name("root")
                .build(),
        );
        let child = ContextBuilder::new()
            .parent(Arc::clone(&parent))
            .info_name("child")
            .build();
        assert_eq!(child.invocation_limits(), limits);
        assert_eq!(child.path_byte_limit(), 17);
        assert_eq!(child.next_host_operation_id().unwrap(), 1);
        assert!(child.next_host_operation_id().is_err());
        assert_eq!(parent.next_prompt_delivery_id().unwrap(), 1);
        assert_eq!(
            child.next_prompt_delivery_id().unwrap_err().kind(),
            Some(crate::error::ClickErrorKind::HostResponseLimitExceeded)
        );

        let shared = Arc::new(
            ContextBuilder::new()
                .invocation_limits(InvocationLimits {
                    host_calls: 4,
                    ..InvocationLimits::default()
                })
                .info_name("shared")
                .build(),
        );
        let left = ContextBuilder::new().parent(Arc::clone(&shared)).build();
        let right = ContextBuilder::new().parent(shared).build();
        assert_eq!(left.next_host_operation_id().unwrap(), 1);
        assert_eq!(right.next_host_operation_id().unwrap(), 2);
        assert_eq!(left.next_prompt_delivery_id().unwrap(), 1);
        assert_eq!(right.next_prompt_delivery_id().unwrap(), 2);
    }

    // =========================================================================
    // Tests for HelpRenderer / pluggable renderer
    // =========================================================================

    #[test]
    fn test_help_renderer_set_and_get() {
        let renderer: HelpRenderer =
            Arc::new(|_cmd, ctx| format!("CUSTOM:{}", ctx.info_name().unwrap_or("")));
        let ctx = ContextBuilder::new()
            .info_name("myapp")
            .help_renderer(renderer)
            .build();

        assert!(ctx.help_renderer().is_some());
        let out = ctx.help_renderer().unwrap()(&crate::command::Command::new("fake").build(), &ctx);
        assert_eq!(out, "CUSTOM:myapp");
    }

    #[test]
    fn test_help_renderer_not_set_returns_none() {
        let ctx = ContextBuilder::new().info_name("myapp").build();
        assert!(ctx.help_renderer().is_none());
    }

    #[test]
    fn test_help_renderer_inherited_through_parent() {
        let renderer: HelpRenderer =
            Arc::new(|_cmd, ctx| format!("INHERITED:{}", ctx.info_name().unwrap_or("")));
        let parent = Arc::new(
            ContextBuilder::new()
                .info_name("root")
                .help_renderer(renderer)
                .build(),
        );
        let child = ContextBuilder::new()
            .info_name("child")
            .parent(Arc::clone(&parent))
            .build();
        // Child has no renderer of its own, but inherits from parent.
        assert!(child.help_renderer.is_none()); // not on child directly
        assert!(child.help_renderer().is_some()); // but found via walk
    }

    #[test]
    fn test_help_renderer_child_overrides_parent() {
        let parent_renderer: HelpRenderer = Arc::new(|_cmd, _ctx| "PARENT".to_string());
        let child_renderer: HelpRenderer = Arc::new(|_cmd, _ctx| "CHILD".to_string());
        let parent = Arc::new(
            ContextBuilder::new()
                .info_name("root")
                .help_renderer(parent_renderer)
                .build(),
        );
        let child = ContextBuilder::new()
            .info_name("sub")
            .parent(Arc::clone(&parent))
            .help_renderer(child_renderer)
            .build();
        let fake_cmd = crate::command::Command::new("fake").build();
        let fake_ctx = ContextBuilder::new().build();
        let out = child.help_renderer().unwrap()(&fake_cmd, &fake_ctx);
        assert_eq!(out, "CHILD");
    }

    #[test]
    fn structured_context_ids_are_nonzero_and_follow_creation_order() {
        let carrier = Arc::new(
            ContextBuilder::new()
                .invocation_inputs(
                    ClickEnvironment::empty(),
                    LogicalCwd::default(),
                    PathFlavor::Posix,
                    InvocationHost::none(),
                    TerminalProfile::default(),
                    OutputRecorder::new(),
                )
                .build(),
        );
        assert!(carrier.context_id().is_none());
        let root = Arc::new(
            ContextBuilder::new()
                .info_name("root")
                .parent(Arc::clone(&carrier))
                .build(),
        );
        let child = ContextBuilder::new()
            .info_name("child")
            .parent(Arc::clone(&root))
            .build();
        assert_eq!(root.context_id().map(ContextId::get), Some(1));
        assert_eq!(child.context_id().map(ContextId::get), Some(2));
        assert_eq!(child.find_root().info_name(), Some("root"));
    }
}
