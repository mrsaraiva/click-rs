//! Error types for click-rs.
//!
//! This module provides a comprehensive error type hierarchy that mirrors Python Click's
//! exception system. All errors can be displayed to users with helpful context and hints.

use std::fmt;
use std::path::PathBuf;
use thiserror::Error;

/// The type of parameter that caused an error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamType {
    /// A positional argument
    Argument,
    /// A command-line option (flag)
    Option,
    /// A generic parameter (unspecified type)
    Parameter,
}

/// Prior non-error outcome replaced by a cleanup failure before publication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SuppressedOutcome {
    Completed,
    HelpRequested,
    ExplicitExit(i32),
}

/// Frozen callback-family identity shared by snapshots and foreign adapters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum CallbackFamily {
    Command = 1,
    Conversion = 2,
    Parameter = 3,
    Normalize = 4,
    Completion = 5,
    Result = 6,
    HostStat = 7,
    HostCanonicalize = 8,
    HostReadDir = 9,
    HostReadBytes = 10,
    HostReadLine = 11,
    HostReadHidden = 12,
    HostReadKey = 13,
}

/// Frozen safe point at which cooperative cancellation was observed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum CancellationStage {
    BeforeParse = 1,
    AdapterGateWait = 2,
    BeforeConverter = 3,
    AfterConverter = 4,
    BeforeHost = 5,
    AfterHost = 6,
    BeforeCallback = 7,
    BetweenChainCommands = 8,
    ScopedPoll = 9,
    AfterCallback = 10,
}

/// Stable semantic error identity used by snapshots and foreign projections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ClickErrorKind {
    UsageError = 1000,
    BadParameter = 1001,
    MissingParameter = 1002,
    NoSuchOption = 1003,
    BadOptionUsage = 1004,
    BadArgumentUsage = 1005,
    InvalidValue = 1101,
    InvalidLimit = 1102,
    InputLimitExceeded = 1103,
    Abort = 1200,
    Cancelled = 1201,
    UnsupportedHostOperation = 1300,
    HostFailure = 1301,
    ResourceUnsupported = 1302,
    OutputLimitExceeded = 1303,
    HostProtocolError = 1304,
    HostDenied = 1305,
    HostIoError = 1306,
    HostResponseLimitExceeded = 1307,
    ReentryDenied = 1403,
    InvalidCommandGraph = 1500,
    ContextDepthExceeded = 1501,
    CleanupFailure = 1502,
    InternalPanic = 1503,
    ExecutionLimitExceeded = 1504,
}

/// Stable identity for a rejected owned configuration value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum ConfigurationErrorCode {
    ContainsNul = 1,
    Conflict = 2,
}

/// Closed validation failure returned before a configuration is applied.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConfigurationError {
    #[error("configuration field '{field}' contains NUL")]
    ContainsNul { field: &'static str },
    #[error("configuration fields '{first}' and '{second}' conflict: {reason}")]
    Conflict {
        first: &'static str,
        second: &'static str,
        reason: &'static str,
    },
}

impl ConfigurationError {
    pub fn code(&self) -> ConfigurationErrorCode {
        match self {
            Self::ContainsNul { .. } => ConfigurationErrorCode::ContainsNul,
            Self::Conflict { .. } => ConfigurationErrorCode::Conflict,
        }
    }
}

impl fmt::Display for ParamType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParamType::Argument => write!(f, "argument"),
            ParamType::Option => write!(f, "option"),
            ParamType::Parameter => write!(f, "parameter"),
        }
    }
}

/// Context information for error formatting.
///
/// This struct holds contextual information that can be attached to errors
/// to provide better error messages and help hints.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ErrorContext {
    /// The command path (e.g., "myapp subcommand")
    pub command_path: Option<String>,
    /// The usage string for the command
    pub usage: Option<String>,
    /// Available help option names (e.g., ["--help", "-h"])
    pub help_option_names: Vec<String>,
    /// Whether color output is enabled
    pub color: Option<bool>,
}

impl ErrorContext {
    /// Create a new empty error context.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the command path.
    pub fn with_command_path(mut self, path: impl Into<String>) -> Self {
        self.command_path = Some(path.into());
        self
    }

    /// Set the usage string.
    pub fn with_usage(mut self, usage: impl Into<String>) -> Self {
        self.usage = Some(usage.into());
        self
    }

    /// Set the help option names.
    pub fn with_help_options(mut self, options: Vec<String>) -> Self {
        self.help_option_names = options;
        self
    }

    /// Generate the "Try 'COMMAND --help' for help" hint.
    pub fn help_hint(&self) -> Option<String> {
        if let (Some(cmd_path), Some(help_opt)) =
            (&self.command_path, self.help_option_names.first())
        {
            Some(format!("Try '{} {}' for help.", cmd_path, help_opt))
        } else {
            None
        }
    }
}

/// Join parameter hints into a display string.
///
/// Single hints are unquoted; multiple hints are quoted and joined with " / ".
fn join_param_hints(hints: &[String]) -> String {
    if hints.len() == 1 {
        hints[0].clone()
    } else {
        hints
            .iter()
            .map(|h| format!("'{}'", h))
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

/// The main error type for click-rs.
///
/// This enum represents all possible errors that can occur during CLI parsing
/// and execution. It is marked `#[non_exhaustive]` to allow adding new variants
/// in future versions without breaking compatibility.
#[non_exhaustive]
#[derive(Error, Debug)]
pub enum ClickError {
    /// Internal structured control signal carrying generated help.
    #[error("help requested")]
    HelpRequested {
        /// Exact generated help text before external Rich Click rendering.
        help: String,
    },

    /// One primary failure with ordered cleanup failures and prior outcome data.
    #[error("{primary}")]
    Structured {
        primary: Box<ClickError>,
        secondary: Vec<ClickError>,
        suppressed_outcome: Option<SuppressedOutcome>,
    },

    /// A request supplied a semantically invalid owned value.
    #[error("{message}")]
    InvalidValue { message: String },

    /// A configurable limit was above its stable hard ceiling.
    #[error("invalid limit {name}: {actual} exceeds hard ceiling {maximum}")]
    InvalidLimit {
        name: &'static str,
        actual: u64,
        maximum: u64,
    },

    /// Request input crossed one configured finite bound.
    #[error("input limit {name} exceeded: {actual} > {maximum}")]
    InputLimitExceeded {
        name: &'static str,
        actual: u64,
        maximum: u64,
    },

    /// Cooperative cancellation observed at a deterministic safe point.
    #[error("invocation cancelled at {stage:?}")]
    Cancelled { stage: CancellationStage },

    /// A callback attempted prohibited reentry through its active adapter.
    #[error("reentry denied for {callback_family:?} callback")]
    ReentryDenied { callback_family: CallbackFamily },

    /// A general usage error with the command.
    ///
    /// This is the base error type for command usage problems.
    /// Exit code: 2
    #[error("{message}")]
    UsageError {
        /// The error message
        message: String,
        /// Optional context for formatting
        ctx: Option<Box<ErrorContext>>,
    },

    /// A parameter received an invalid value.
    ///
    /// This error is raised when a callback or type conversion fails.
    /// Exit code: 2
    #[error("{message}")]
    BadParameter {
        /// The error message describing what went wrong
        message: String,
        /// The name of the parameter (e.g., "--count" or "FILENAME")
        param_name: Option<String>,
        /// A hint to display instead of param_name (can be multiple values)
        param_hint: Option<Vec<String>>,
        /// Optional context for formatting
        ctx: Option<Box<ErrorContext>>,
    },

    /// A required parameter was not provided.
    ///
    /// This error is raised when a required option or argument is missing.
    /// Exit code: 2
    #[error("{}", format_missing_param_message(.param_type, .param_name.as_deref(), .param_hint.as_deref(), .message.as_deref()))]
    MissingParameter {
        /// Optional additional message
        message: Option<String>,
        /// The name of the missing parameter
        param_name: Option<String>,
        /// A hint to display for the parameter
        param_hint: Option<Vec<String>>,
        /// The type of parameter (argument, option, or generic parameter)
        param_type: ParamType,
        /// Optional context for formatting
        ctx: Option<Box<ErrorContext>>,
    },

    /// An unknown option was provided.
    ///
    /// This error includes possible corrections if similar options exist.
    /// Exit code: 2
    #[error("{}", format_no_such_option(.option_name, .possibilities.as_deref()))]
    NoSuchOption {
        /// The option name that was not recognized
        option_name: String,
        /// Similar option names that might be what the user meant
        possibilities: Option<Vec<String>>,
        /// Optional context for formatting
        ctx: Option<Box<ErrorContext>>,
    },

    /// An option was used incorrectly.
    ///
    /// For example, wrong number of arguments for an option.
    /// Exit code: 2
    #[error("{message}")]
    BadOptionUsage {
        /// The option that was used incorrectly
        option_name: String,
        /// The error message
        message: String,
        /// Optional context for formatting
        ctx: Option<Box<ErrorContext>>,
    },

    /// An argument was used incorrectly.
    ///
    /// For example, wrong number of values for an argument.
    /// Exit code: 2
    #[error("{message}")]
    BadArgumentUsage {
        /// The error message
        message: String,
        /// Optional context for formatting
        ctx: Option<Box<ErrorContext>>,
    },

    /// A file operation failed.
    ///
    /// Exit code: 1
    #[error("Could not open file '{filename}': {hint}")]
    FileError {
        /// The path to the file that caused the error
        filename: PathBuf,
        /// A description of what went wrong
        hint: String,
    },

    /// A structured invocation requested a capability that was not supplied.
    #[error("Unsupported host operation: {family}.{operation}")]
    UnsupportedHostOperation {
        family: &'static str,
        operation: &'static str,
    },

    /// An explicit host capability reported an operation failure.
    #[error("Host operation {family}.{operation} failed: {message}")]
    HostFailure {
        family: &'static str,
        operation: &'static str,
        message: String,
    },

    /// A host returned a response that does not match the requested operation.
    #[error("Host protocol error for {family}.{operation}: {violation}")]
    HostProtocolError {
        family: &'static str,
        operation: &'static str,
        violation: &'static str,
    },

    /// A host denied one explicit operation.
    #[error("Host operation {family}.{operation} denied ({stable_code}): {message}")]
    HostDenied {
        family: &'static str,
        operation: &'static str,
        stable_code: u32,
        message: String,
    },

    /// A host reported one explicit I/O failure.
    #[error("Host operation {family}.{operation} I/O error ({stable_code}): {message}")]
    HostIoError {
        family: &'static str,
        operation: &'static str,
        stable_code: u32,
        message: String,
    },

    /// A bounded host response or host-operation count exceeded its limit.
    #[error(
        "Host operation {family}.{operation} exceeded its limit ({actual} > {maximum}): {message}"
    )]
    HostResponseLimitExceeded {
        family: &'static str,
        operation: &'static str,
        actual: u64,
        maximum: u64,
        message: String,
    },

    /// A Rust panic was contained before it crossed a public boundary.
    #[error("{message}")]
    InternalPanic { message: String },

    /// Invocation execution accounting crossed a finite bound.
    #[error("execution limit {name} exceeded: {actual} > {maximum}")]
    ExecutionLimitExceeded {
        name: &'static str,
        actual: u64,
        maximum: u64,
    },

    /// A context cleanup callback panicked after all cleanups were attempted.
    #[error("{message}")]
    CleanupFailure {
        /// Stable owned cleanup failure text.
        message: String,
    },

    /// The user aborted the operation.
    ///
    /// This is typically raised when the user presses Ctrl+C or answers "no"
    /// to a confirmation prompt.
    /// Exit code: 1
    #[error("Aborted!")]
    Abort,

    /// Exit with a specific code.
    ///
    /// This is used to signal that the application should exit with the given
    /// status code. A code of 0 indicates success.
    #[error("Exit with code {code}")]
    Exit {
        /// The exit code
        code: i32,
    },
}

/// Format the message for a missing parameter error.
fn format_missing_param_message(
    param_type: &ParamType,
    param_name: Option<&str>,
    param_hint: Option<&[String]>,
    message: Option<&str>,
) -> String {
    let type_str = match param_type {
        ParamType::Argument => "Missing argument",
        ParamType::Option => "Missing option",
        ParamType::Parameter => "Missing parameter",
    };

    // Single hint/name is unquoted; multiple hints are quoted
    let hint_str = if let Some(hints) = param_hint {
        format!(" {}", join_param_hints(hints))
    } else if let Some(name) = param_name {
        format!(" {}", name)
    } else {
        String::new()
    };

    let msg_str = if let Some(msg) = message {
        format!(" {}", msg)
    } else {
        String::new()
    };

    format!("{}{}.{}", type_str, hint_str, msg_str)
}

/// Format the message for a "no such option" error.
fn format_no_such_option(option_name: &str, possibilities: Option<&[String]>) -> String {
    let base = format!("No such option: {}", option_name);

    match possibilities {
        Some(opts) if opts.len() == 1 => {
            // Single suggestion: unquoted
            format!("{} Did you mean {}?", base, opts[0])
        }
        Some(opts) if !opts.is_empty() => {
            // Multiple suggestions: unquoted, comma-separated
            format!("{} (Possible options: {})", base, opts.join(", "))
        }
        _ => base,
    }
}

impl ClickError {
    /// Stable error kind. Help and explicit exit are control outcomes and have
    /// no error identity.
    pub fn kind(&self) -> Option<ClickErrorKind> {
        match self {
            ClickError::Structured { primary, .. } => primary.kind(),
            ClickError::HelpRequested { .. } | ClickError::Exit { .. } => None,
            ClickError::UsageError { .. } => Some(ClickErrorKind::UsageError),
            ClickError::InvalidValue { .. } => Some(ClickErrorKind::InvalidValue),
            ClickError::InvalidLimit { .. } => Some(ClickErrorKind::InvalidLimit),
            ClickError::InputLimitExceeded { .. } => Some(ClickErrorKind::InputLimitExceeded),
            ClickError::Cancelled { .. } => Some(ClickErrorKind::Cancelled),
            ClickError::BadParameter { .. } => Some(ClickErrorKind::BadParameter),
            ClickError::MissingParameter { .. } => Some(ClickErrorKind::MissingParameter),
            ClickError::NoSuchOption { .. } => Some(ClickErrorKind::NoSuchOption),
            ClickError::BadOptionUsage { .. } => Some(ClickErrorKind::BadOptionUsage),
            ClickError::BadArgumentUsage { .. } => Some(ClickErrorKind::BadArgumentUsage),
            ClickError::FileError { .. } => Some(ClickErrorKind::ResourceUnsupported),
            ClickError::UnsupportedHostOperation { .. } => {
                Some(ClickErrorKind::UnsupportedHostOperation)
            }
            ClickError::HostFailure { .. } => Some(ClickErrorKind::HostFailure),
            ClickError::HostProtocolError { .. } => Some(ClickErrorKind::HostProtocolError),
            ClickError::HostDenied { .. } => Some(ClickErrorKind::HostDenied),
            ClickError::HostIoError { .. } => Some(ClickErrorKind::HostIoError),
            ClickError::HostResponseLimitExceeded { .. } => {
                Some(ClickErrorKind::HostResponseLimitExceeded)
            }
            ClickError::ReentryDenied { .. } => Some(ClickErrorKind::ReentryDenied),
            ClickError::InternalPanic { .. } => Some(ClickErrorKind::InternalPanic),
            ClickError::ExecutionLimitExceeded { .. } => {
                Some(ClickErrorKind::ExecutionLimitExceeded)
            }
            ClickError::CleanupFailure { .. } => Some(ClickErrorKind::CleanupFailure),
            ClickError::Abort => Some(ClickErrorKind::Abort),
        }
    }

    /// Get the exit code for this error.
    ///
    /// Returns the appropriate exit code based on the error type:
    /// - `Exit`: returns the specified code
    /// - `UsageError` variants: returns 2
    /// - Other errors: returns 1
    pub fn exit_code(&self) -> i32 {
        match self {
            ClickError::Structured { primary, .. } => primary.exit_code(),
            ClickError::HelpRequested { .. } => 0,
            ClickError::Exit { code } => *code,
            ClickError::InvalidValue { .. }
            | ClickError::InvalidLimit { .. }
            | ClickError::InputLimitExceeded { .. }
            | ClickError::UsageError { .. }
            | ClickError::BadParameter { .. }
            | ClickError::MissingParameter { .. }
            | ClickError::NoSuchOption { .. }
            | ClickError::BadOptionUsage { .. }
            | ClickError::BadArgumentUsage { .. } => 2,
            ClickError::FileError { .. }
            | ClickError::Cancelled { .. }
            | ClickError::UnsupportedHostOperation { .. }
            | ClickError::HostFailure { .. }
            | ClickError::HostProtocolError { .. }
            | ClickError::HostDenied { .. }
            | ClickError::HostIoError { .. }
            | ClickError::HostResponseLimitExceeded { .. }
            | ClickError::ReentryDenied { .. }
            | ClickError::InternalPanic { .. }
            | ClickError::ExecutionLimitExceeded { .. }
            | ClickError::CleanupFailure { .. }
            | ClickError::Abort => 1,
        }
    }

    /// Format the error message for display to the user.
    ///
    /// This method returns a user-friendly error message, potentially including
    /// usage information and help hints based on the error context.
    pub fn format_message(&self) -> String {
        match self {
            ClickError::BadParameter {
                message,
                param_name,
                param_hint,
                ..
            } => {
                // Single hint/name is unquoted; multiple hints are quoted
                let hint_str = if let Some(hints) = param_hint {
                    Some(join_param_hints(hints))
                } else {
                    param_name.clone()
                };

                match hint_str {
                    Some(h) => format!("Invalid value for {}: {}", h, message),
                    None => format!("Invalid value: {}", message),
                }
            }
            _ => self.to_string(),
        }
    }

    /// Format the complete error output including usage and help hints.
    ///
    /// This method returns the full error output that should be shown to the user,
    /// including any usage information and "Try --help" hints.
    pub fn format_full(&self) -> String {
        let ctx = self.context();
        let mut parts = Vec::new();

        // Add usage information if available (for usage errors)
        if let Some(ctx) = ctx {
            if let Some(usage) = &ctx.usage {
                parts.push(usage.clone());
            }

            // Add help hint for usage errors
            if self.is_usage_error() {
                if let Some(hint) = ctx.help_hint() {
                    parts.push(hint);
                }
            }
        }

        // Add the error message (no trailing space if message is empty)
        let msg = self.format_message();
        if msg.is_empty() {
            parts.push("Error:".to_string());
        } else {
            parts.push(format!("Error: {}", msg));
        }

        parts.join("\n")
    }

    /// Check if this is a usage error (exit code 2).
    pub fn is_usage_error(&self) -> bool {
        if let ClickError::Structured { primary, .. } = self {
            return primary.is_usage_error();
        }
        matches!(
            self,
            ClickError::InvalidValue { .. }
                | ClickError::InvalidLimit { .. }
                | ClickError::InputLimitExceeded { .. }
                | ClickError::UsageError { .. }
                | ClickError::BadParameter { .. }
                | ClickError::MissingParameter { .. }
                | ClickError::NoSuchOption { .. }
                | ClickError::BadOptionUsage { .. }
                | ClickError::BadArgumentUsage { .. }
        )
    }

    /// Get the error context, if any.
    pub fn context(&self) -> Option<&ErrorContext> {
        match self {
            ClickError::Structured { primary, .. } => primary.context(),
            ClickError::UsageError { ctx, .. } => ctx.as_ref().map(|b| b.as_ref()),
            ClickError::BadParameter { ctx, .. } => ctx.as_ref().map(|b| b.as_ref()),
            ClickError::MissingParameter { ctx, .. } => ctx.as_ref().map(|b| b.as_ref()),
            ClickError::NoSuchOption { ctx, .. } => ctx.as_ref().map(|b| b.as_ref()),
            ClickError::BadOptionUsage { ctx, .. } => ctx.as_ref().map(|b| b.as_ref()),
            ClickError::BadArgumentUsage { ctx, .. } => ctx.as_ref().map(|b| b.as_ref()),
            _ => None,
        }
    }

    /// Attach context to this error.
    ///
    /// This method consumes the error and returns a new error with the given context.
    pub fn with_context(self, ctx: ErrorContext) -> Self {
        if let ClickError::Structured {
            primary,
            secondary,
            suppressed_outcome,
        } = self
        {
            return ClickError::Structured {
                primary: Box::new(primary.with_context(ctx)),
                secondary,
                suppressed_outcome,
            };
        }
        let boxed = Some(Box::new(ctx));
        match self {
            ClickError::Structured { .. } => unreachable!(),
            ClickError::UsageError { message, .. } => ClickError::UsageError {
                message,
                ctx: boxed,
            },
            ClickError::BadParameter {
                message,
                param_name,
                param_hint,
                ..
            } => ClickError::BadParameter {
                message,
                param_name,
                param_hint,
                ctx: boxed,
            },
            ClickError::MissingParameter {
                message,
                param_name,
                param_hint,
                param_type,
                ..
            } => ClickError::MissingParameter {
                message,
                param_name,
                param_hint,
                param_type,
                ctx: boxed,
            },
            ClickError::NoSuchOption {
                option_name,
                possibilities,
                ..
            } => ClickError::NoSuchOption {
                option_name,
                possibilities,
                ctx: boxed,
            },
            ClickError::BadOptionUsage {
                option_name,
                message,
                ..
            } => ClickError::BadOptionUsage {
                option_name,
                message,
                ctx: boxed,
            },
            ClickError::BadArgumentUsage { message, .. } => ClickError::BadArgumentUsage {
                message,
                ctx: boxed,
            },
            // These errors don't have context
            other => other,
        }
    }
}

// Convenience constructors
impl ClickError {
    /// Create a new usage error.
    pub fn usage(message: impl Into<String>) -> Self {
        ClickError::UsageError {
            message: message.into(),
            ctx: None,
        }
    }

    /// Create a new bad parameter error.
    pub fn bad_parameter(message: impl Into<String>) -> Self {
        ClickError::BadParameter {
            message: message.into(),
            param_name: None,
            param_hint: None,
            ctx: None,
        }
    }

    /// Create a new bad parameter error with a parameter name.
    pub fn bad_parameter_named(message: impl Into<String>, param_name: impl Into<String>) -> Self {
        ClickError::BadParameter {
            message: message.into(),
            param_name: Some(param_name.into()),
            param_hint: None,
            ctx: None,
        }
    }

    /// Create a new missing parameter error.
    pub fn missing_option(name: impl Into<String>) -> Self {
        ClickError::MissingParameter {
            message: None,
            param_name: Some(name.into()),
            param_hint: None,
            param_type: ParamType::Option,
            ctx: None,
        }
    }

    /// Create a new missing argument error.
    pub fn missing_argument(name: impl Into<String>) -> Self {
        ClickError::MissingParameter {
            message: None,
            param_name: Some(name.into()),
            param_hint: None,
            param_type: ParamType::Argument,
            ctx: None,
        }
    }

    /// Create a new "no such option" error.
    pub fn no_such_option(option_name: impl Into<String>) -> Self {
        ClickError::NoSuchOption {
            option_name: option_name.into(),
            possibilities: None,
            ctx: None,
        }
    }

    /// Create a new "no such option" error with suggestions.
    pub fn no_such_option_with_suggestions(
        option_name: impl Into<String>,
        possibilities: Vec<String>,
    ) -> Self {
        ClickError::NoSuchOption {
            option_name: option_name.into(),
            possibilities: Some(possibilities),
            ctx: None,
        }
    }

    /// Create a new bad option usage error.
    pub fn bad_option_usage(option_name: impl Into<String>, message: impl Into<String>) -> Self {
        ClickError::BadOptionUsage {
            option_name: option_name.into(),
            message: message.into(),
            ctx: None,
        }
    }

    /// Create a new bad argument usage error.
    pub fn bad_argument_usage(message: impl Into<String>) -> Self {
        ClickError::BadArgumentUsage {
            message: message.into(),
            ctx: None,
        }
    }

    /// Create a new file error.
    pub fn file_error(filename: impl Into<PathBuf>, hint: impl Into<String>) -> Self {
        let hint_str = hint.into();
        ClickError::FileError {
            filename: filename.into(),
            hint: if hint_str.is_empty() {
                "unknown error".to_string()
            } else {
                hint_str
            },
        }
    }

    /// Create an abort error.
    pub fn abort() -> Self {
        ClickError::Abort
    }

    /// Create an exit error with the given code.
    pub fn exit(code: i32) -> Self {
        ClickError::Exit { code }
    }
}

/// A specialized Result type for click-rs operations.
pub type Result<T> = std::result::Result<T, ClickError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_exit_codes() {
        assert_eq!(ClickError::usage("test").exit_code(), 2);
        assert_eq!(ClickError::bad_parameter("test").exit_code(), 2);
        assert_eq!(ClickError::missing_option("--foo").exit_code(), 2);
        assert_eq!(ClickError::missing_argument("FILE").exit_code(), 2);
        assert_eq!(ClickError::no_such_option("--bar").exit_code(), 2);
        assert_eq!(ClickError::bad_option_usage("--x", "msg").exit_code(), 2);
        assert_eq!(ClickError::bad_argument_usage("msg").exit_code(), 2);
        assert_eq!(
            ClickError::file_error("test.txt", "not found").exit_code(),
            1
        );
        assert_eq!(ClickError::abort().exit_code(), 1);
        assert_eq!(ClickError::exit(0).exit_code(), 0);
        assert_eq!(ClickError::exit(42).exit_code(), 42);
    }

    #[test]
    fn test_usage_error_display() {
        let err = ClickError::usage("invalid command");
        assert_eq!(err.to_string(), "invalid command");
    }

    #[test]
    fn test_bad_parameter_format() {
        // Single param hint is unquoted
        let err = ClickError::bad_parameter_named("must be positive", "--count");
        assert_eq!(
            err.format_message(),
            "Invalid value for --count: must be positive"
        );

        let err = ClickError::bad_parameter("must be positive");
        assert_eq!(err.format_message(), "Invalid value: must be positive");
    }

    #[test]
    fn test_missing_parameter_display() {
        // Single param is unquoted
        let err = ClickError::missing_option("--name");
        assert_eq!(err.to_string(), "Missing option --name.");

        let err = ClickError::missing_argument("FILE");
        assert_eq!(err.to_string(), "Missing argument FILE.");
    }

    #[test]
    fn test_no_such_option_display() {
        let err = ClickError::no_such_option("--hlep");
        assert_eq!(err.to_string(), "No such option: --hlep");

        // Single suggestion: unquoted
        let err = ClickError::no_such_option_with_suggestions("--hlep", vec!["--help".to_string()]);
        assert_eq!(
            err.to_string(),
            "No such option: --hlep Did you mean --help?"
        );

        // Multiple suggestions: unquoted, comma-separated
        let err = ClickError::no_such_option_with_suggestions(
            "--hlep",
            vec!["--help".to_string(), "--hello".to_string()],
        );
        assert_eq!(
            err.to_string(),
            "No such option: --hlep (Possible options: --help, --hello)"
        );
    }

    #[test]
    fn test_file_error_display() {
        let err = ClickError::file_error("/path/to/file.txt", "permission denied");
        assert_eq!(
            err.to_string(),
            "Could not open file '/path/to/file.txt': permission denied"
        );
    }

    #[test]
    fn test_abort_display() {
        let err = ClickError::abort();
        assert_eq!(err.to_string(), "Aborted!");
    }

    #[test]
    fn cancellation_and_reentry_have_frozen_structured_kinds() {
        let cancelled = ClickError::Cancelled {
            stage: CancellationStage::BeforeCallback,
        };
        assert_eq!(cancelled.kind(), Some(ClickErrorKind::Cancelled));
        assert_eq!(cancelled.exit_code(), 1);
        assert!(cancelled.to_string().contains("BeforeCallback"));

        let reentry = ClickError::ReentryDenied {
            callback_family: CallbackFamily::HostReadDir,
        };
        assert_eq!(reentry.kind(), Some(ClickErrorKind::ReentryDenied));
        assert_eq!(reentry.exit_code(), 1);
        assert!(reentry.to_string().contains("HostReadDir"));
        assert_eq!(ClickErrorKind::Cancelled as u32, 1201);
        assert_eq!(ClickErrorKind::ReentryDenied as u32, 1403);
        assert_eq!(CancellationStage::AdapterGateWait as u16, 2);
        assert_eq!(CallbackFamily::HostReadDir as u32, 9);
    }

    #[test]
    fn test_exit_display() {
        let err = ClickError::exit(0);
        assert_eq!(err.to_string(), "Exit with code 0");

        let err = ClickError::exit(1);
        assert_eq!(err.to_string(), "Exit with code 1");
    }

    #[test]
    fn test_context_help_hint() {
        let ctx = ErrorContext::new()
            .with_command_path("myapp")
            .with_help_options(vec!["--help".to_string(), "-h".to_string()]);

        assert_eq!(
            ctx.help_hint(),
            Some("Try 'myapp --help' for help.".to_string())
        );
    }

    #[test]
    fn test_format_full_with_context() {
        let ctx = ErrorContext::new()
            .with_command_path("myapp")
            .with_usage("Usage: myapp [OPTIONS] FILE")
            .with_help_options(vec!["--help".to_string()]);

        let err = ClickError::missing_argument("FILE").with_context(ctx);
        let output = err.format_full();

        assert!(output.contains("Usage: myapp [OPTIONS] FILE"));
        assert!(output.contains("Try 'myapp --help' for help."));
        assert!(output.contains("Error: Missing argument FILE."));
    }

    #[test]
    fn test_is_usage_error() {
        assert!(ClickError::usage("test").is_usage_error());
        assert!(ClickError::bad_parameter("test").is_usage_error());
        assert!(ClickError::missing_option("--foo").is_usage_error());
        assert!(ClickError::no_such_option("--bar").is_usage_error());
        assert!(ClickError::bad_option_usage("--x", "msg").is_usage_error());
        assert!(ClickError::bad_argument_usage("msg").is_usage_error());

        assert!(!ClickError::file_error("f", "h").is_usage_error());
        assert!(!ClickError::abort().is_usage_error());
        assert!(!ClickError::exit(0).is_usage_error());
    }

    #[test]
    fn test_param_type_display() {
        assert_eq!(ParamType::Argument.to_string(), "argument");
        assert_eq!(ParamType::Option.to_string(), "option");
        assert_eq!(ParamType::Parameter.to_string(), "parameter");
    }
}
