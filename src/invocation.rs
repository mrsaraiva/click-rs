// Structured invocation retains an explicit Arc for a deliberately
// invocation-thread-confined Context; it never transfers that Arc across threads.
#![allow(clippy::arc_with_non_send_sync)]

//! Process-independent Click invocation.

use std::any::Any;
use std::sync::Arc;
use std::{panic::catch_unwind, panic::AssertUnwindSafe};

use sha2::{Digest, Sha256};

use crate::context::{enter_context, finish_context, ContextBuilder};
pub use crate::error::SuppressedOutcome;
use crate::error::{
    CallbackFamily, CancellationStage, ClickError, ClickErrorKind, ErrorContext, ParamType,
};
use crate::group::{index_command_graph, CommandLike, CommandNodeId};
use crate::host::{
    ClickEnvironment, InvocationCancellation, InvocationHost, InvocationLimits, LogicalCwd,
    PathFlavor, TerminalProfile,
};
use crate::output::{OutputEvent, OutputRecorder, OutputStream};
use crate::snapshot::{
    RenderChannel, RenderContextView, RenderInsertion, RenderOperationRole, RenderParameterSource,
    SnapshotArtifact, SnapshotArtifactReceipt, SnapshotDocument, SnapshotKind, SnapshotLimits,
};
use crate::source::ParameterSource;
use crate::value::ClickValue;

/// Stable nonzero identity of the sole invocation represented by one result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InvocationId(u64);

impl InvocationId {
    /// Nonzero result-local wire value.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// Complete explicit inputs for one structured invocation.
#[derive(Debug, Clone)]
pub struct InvocationRequest {
    program_name: String,
    argv: Vec<String>,
    environment: ClickEnvironment,
    logical_cwd: LogicalCwd,
    path_flavor: PathFlavor,
    host: InvocationHost,
    terminal: TerminalProfile,
    limits: InvocationLimits,
    cancellation: InvocationCancellation,
    resilient: bool,
}

impl InvocationRequest {
    /// Create a request with a closed empty environment, `/` POSIX logical cwd,
    /// no effect capabilities, and finite default limits.
    pub fn new(program_name: impl Into<String>, argv: Vec<String>) -> Self {
        Self {
            program_name: program_name.into(),
            argv,
            environment: ClickEnvironment::empty(),
            logical_cwd: LogicalCwd::default(),
            path_flavor: PathFlavor::Posix,
            host: InvocationHost::none(),
            terminal: TerminalProfile::default(),
            limits: InvocationLimits::default(),
            cancellation: InvocationCancellation::default(),
            resilient: false,
        }
    }

    /// Supply the exact closed environment observed by parsing and callbacks.
    pub fn environment(mut self, environment: ClickEnvironment) -> Self {
        self.environment = environment;
        self
    }

    /// Supply the logical cwd and its host-independent syntax.
    pub fn logical_cwd(mut self, cwd: LogicalCwd, flavor: PathFlavor) -> Self {
        self.logical_cwd = cwd;
        self.path_flavor = flavor;
        self
    }

    /// Supply explicit optional effect capabilities.
    pub fn host(mut self, host: InvocationHost) -> Self {
        self.host = host;
        self
    }

    /// Supply immutable terminal facts.
    pub fn terminal(mut self, terminal: TerminalProfile) -> Self {
        self.terminal = terminal;
        self
    }

    /// Override finite invocation limits.
    pub fn limits(mut self, limits: InvocationLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Supply the invocation-owned cooperative cancellation signal.
    pub fn cancellation(mut self, cancellation: InvocationCancellation) -> Self {
        self.cancellation = cancellation;
        self
    }

    /// Enable parser resilience for completion-style calls.
    pub fn resilient(mut self, resilient: bool) -> Self {
        self.resilient = resilient;
        self
    }

    fn render_context_view(&self) -> RenderContextView {
        let mut capabilities = 0_u64;
        if self.terminal.stdin_interactive {
            capabilities |= 1 << 0;
        }
        if self.terminal.stdout_interactive {
            capabilities |= 1 << 1;
        }
        if self.terminal.stderr_interactive {
            capabilities |= 1 << 2;
        }
        if self.terminal.unicode {
            capabilities |= 1 << 3;
        }
        if self.terminal.cursor_control {
            capabilities |= 1 << 4;
        }
        if self.terminal.hyperlinks {
            capabilities |= 1 << 5;
        }
        RenderContextView {
            active_context_id: 1,
            command_path: self.program_name.clone(),
            terminal_width: self.terminal.width_columns,
            terminal_height: self.terminal.height_rows,
            maximum_content_width: None,
            terminal_capability_bits: capabilities,
            color_policy: self.terminal.color as u16 + 1,
            show_default_policy: 0,
            help_option_names: vec!["--help".to_string()],
            parameter_sources: Vec::new(),
        }
    }
}

/// Owned structured error information. It never borrows a live context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvocationFailure {
    kind: u32,
    family: InvocationErrorFamily,
    semantic_message: Option<String>,
    message: String,
    exit_code: i32,
    parameter: Option<InvocationErrorParameter>,
    option_name: Option<String>,
    suggestions: Vec<String>,
    path: Option<String>,
    context: Option<ErrorContext>,
    host: Option<InvocationHostFailure>,
    secondary: Vec<InvocationFailure>,
    suppressed_outcome: Option<SuppressedOutcome>,
    limit: Option<InvocationLimitFailure>,
    callback_family: Option<CallbackFamily>,
    cancellation_stage: Option<CancellationStage>,
}

/// Exact actual/maximum/name triple for one bounded failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvocationLimitFailure {
    name: &'static str,
    actual: u64,
    maximum: u64,
    kind_code: u32,
}

impl InvocationLimitFailure {
    pub fn name(&self) -> &'static str {
        self.name
    }
    pub fn actual(&self) -> u64 {
        self.actual
    }
    pub fn maximum(&self) -> u64 {
        self.maximum
    }
    pub fn kind_code(&self) -> u32 {
        self.kind_code
    }
}

/// Stable broad family for one structured invocation failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum InvocationErrorFamily {
    Usage = 1,
    RequestValue = 2,
    UserControl = 3,
    HostResource = 4,
    Callback = 5,
    Execution = 6,
}

/// Owned parameter details retained by a structured invocation failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvocationErrorParameter {
    id: Option<u64>,
    name: Option<String>,
    hints: Vec<String>,
    kind: ParamType,
}

impl InvocationErrorParameter {
    pub fn id(&self) -> Option<u64> {
        self.id
    }
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
    pub fn hints(&self) -> &[String] {
        &self.hints
    }
    pub fn kind(&self) -> ParamType {
        self.kind
    }
}

/// Owned host cause retained without borrowing an adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvocationHostFailure {
    family: String,
    operation: String,
    stable_code: Option<u32>,
    detail: String,
    operation_code: Option<u32>,
}

impl InvocationHostFailure {
    pub fn family(&self) -> &str {
        &self.family
    }
    pub fn operation(&self) -> &str {
        &self.operation
    }
    pub fn stable_code(&self) -> Option<u32> {
        self.stable_code
    }
    pub fn detail(&self) -> &str {
        &self.detail
    }
    pub fn operation_code(&self) -> Option<u32> {
        self.operation_code
    }
}

impl InvocationFailure {
    fn from_click_error(error: &ClickError) -> Self {
        if let ClickError::Structured {
            primary,
            secondary,
            suppressed_outcome,
        } = error
        {
            let mut failure = Self::from_click_error(primary);
            failure
                .secondary
                .extend(secondary.iter().map(Self::from_click_error));
            if suppressed_outcome.is_some() {
                failure.suppressed_outcome = *suppressed_outcome;
            }
            return failure;
        }
        let (
            semantic_message,
            parameter,
            option_name,
            suggestions,
            path,
            host,
            callback_family,
            cancellation_stage,
        ) = structured_error_fields(error);
        Self {
            kind: error.kind().unwrap_or(ClickErrorKind::InternalPanic) as u32,
            family: error_family(error),
            semantic_message,
            message: error.format_full(),
            exit_code: error.exit_code(),
            parameter,
            option_name,
            suggestions,
            path,
            context: error.context().cloned(),
            host,
            secondary: Vec::new(),
            suppressed_outcome: None,
            limit: structured_limit_fields(error),
            callback_family,
            cancellation_stage,
        }
    }

    fn execution(kind: ClickErrorKind, message: String) -> Self {
        Self {
            kind: kind as u32,
            family: InvocationErrorFamily::Execution,
            semantic_message: Some(message.clone()),
            message,
            exit_code: 1,
            parameter: None,
            option_name: None,
            suggestions: Vec::new(),
            path: None,
            context: None,
            host: None,
            secondary: Vec::new(),
            suppressed_outcome: None,
            limit: None,
            callback_family: None,
            cancellation_stage: None,
        }
    }

    fn execution_limit(
        kind: ClickErrorKind,
        name: &'static str,
        actual: u64,
        maximum: u64,
        message: String,
    ) -> Self {
        let mut failure = Self::execution(kind, message);
        failure.limit = Some(InvocationLimitFailure {
            name,
            actual,
            maximum,
            kind_code: limit_kind_code(name, kind),
        });
        failure
    }

    /// Stable semantic error kind.
    pub fn kind(&self) -> u32 {
        self.kind
    }

    pub fn family(&self) -> InvocationErrorFamily {
        self.family
    }
    pub fn semantic_message(&self) -> Option<&str> {
        self.semantic_message.as_deref()
    }
    pub fn parameter(&self) -> Option<&InvocationErrorParameter> {
        self.parameter.as_ref()
    }
    pub fn option_name(&self) -> Option<&str> {
        self.option_name.as_deref()
    }
    pub fn suggestions(&self) -> &[String] {
        &self.suggestions
    }
    pub fn path(&self) -> Option<&str> {
        self.path.as_deref()
    }
    pub fn context(&self) -> Option<&ErrorContext> {
        self.context.as_ref()
    }
    pub fn host(&self) -> Option<&InvocationHostFailure> {
        self.host.as_ref()
    }
    pub fn secondary(&self) -> &[InvocationFailure] {
        &self.secondary
    }
    pub fn suppressed_outcome(&self) -> Option<SuppressedOutcome> {
        self.suppressed_outcome
    }
    pub fn limit(&self) -> Option<&InvocationLimitFailure> {
        self.limit.as_ref()
    }
    pub fn callback_family(&self) -> Option<CallbackFamily> {
        self.callback_family
    }
    pub fn cancellation_stage(&self) -> Option<CancellationStage> {
        self.cancellation_stage
    }

    /// Authoritative default Click display text.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Process-independent requested exit status.
    pub fn exit_code(&self) -> i32 {
        self.exit_code
    }
}

/// Closed result category for structured invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvocationOutcome {
    /// Successful callback or group result.
    Completed(ClickValue),
    /// Help was requested. Rendering packages may consume the owned help text.
    HelpRequested {
        /// Exact generated Click help text.
        help: String,
        /// Stable nonzero graph-local identity of the command whose help was requested.
        target_command_id: CommandNodeId,
    },
    /// Explicit non-help Click exit.
    ExplicitExit { code: i32 },
    /// Parsing, callback, host, limit, or cleanup failure.
    Error { error: Box<InvocationFailure> },
}

/// Result-owned identity and exact insertion point for one unresolved render.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvocationRenderSlot {
    slot_id: u64,
    render_request_id: u64,
    event_sequence: u64,
    stream: OutputStream,
}

impl InvocationRenderSlot {
    pub fn slot_id(self) -> u64 {
        self.slot_id
    }
    pub fn render_request_id(self) -> u64 {
        self.render_request_id
    }
    pub fn event_sequence(self) -> u64 {
        self.event_sequence
    }
    pub fn stream(self) -> OutputStream {
        self.stream
    }
}

/// Owned result of one structured invocation.
#[derive(Debug, PartialEq, Eq)]
pub struct InvocationResult {
    invocation_id: InvocationId,
    outcome: InvocationOutcome,
    events: Vec<OutputEvent>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    combined: Vec<u8>,
    render_slot: Option<InvocationRenderSlot>,
    render_member: Option<InvocationRenderMember>,
    maximum_output_events: u64,
    maximum_output_bytes: u64,
    render_context: RenderContextView,
    render_usage: Option<String>,
    render_target_command_id: Option<u64>,
    render_target_registration_id: Option<u64>,
}

/// Derived output is unavailable while an exact renderer insertion is pending.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedRenderSlots {
    slot_ids: Vec<u64>,
}

impl UnresolvedRenderSlots {
    pub fn slot_ids(&self) -> &[u64] {
        &self.slot_ids
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InvocationRenderMember {
    artifact_bytes: Vec<u8>,
    receipt: SnapshotArtifactReceipt,
    insertion: RenderInsertion,
    snapshot_limits: SnapshotLimits,
    resolved: bool,
}

/// Copied, pointer-free proof returned by a successful external renderer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RendererResultReceipt {
    pub render_request_id: u64,
    pub operation_role: RenderOperationRole,
    pub input_artifact_sha256: [u8; 32],
    pub output_byte_length: u64,
}

/// Stable failure identity for atomic render-slot installation and resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum RenderResolutionErrorCode {
    NoSuchSlot = 1,
    ArtifactAlreadyInstalled = 2,
    ReceiptMismatch = 3,
    InvalidArtifact = 4,
    RendererReceiptMismatch = 5,
    OutputLimitExceeded = 6,
    DuplicateResolution = 7,
}

/// A rejected render-slot operation. Failures never mutate invocation output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderResolutionError {
    code: RenderResolutionErrorCode,
    message: &'static str,
}

impl RenderResolutionError {
    fn new(code: RenderResolutionErrorCode, message: &'static str) -> Self {
        Self { code, message }
    }
    pub fn code(&self) -> RenderResolutionErrorCode {
        self.code
    }
    pub fn message(&self) -> &'static str {
        self.message
    }
}

impl InvocationResult {
    fn from_recorder(
        mut outcome: InvocationOutcome,
        recorder: &OutputRecorder,
        request: &InvocationRequest,
    ) -> Self {
        if request.limits.render_slots == 0
            && matches!(outcome, InvocationOutcome::HelpRequested { .. })
        {
            outcome = InvocationOutcome::Error {
                error: Box::new(InvocationFailure::execution(
                    ClickErrorKind::ExecutionLimitExceeded,
                    "render slot limit exceeded".to_string(),
                )),
            };
        }
        let event_sequence = recorder.events().len() as u64;
        let render_slot = match &outcome {
            InvocationOutcome::HelpRequested { .. } => Some(InvocationRenderSlot {
                slot_id: 1,
                render_request_id: 1,
                event_sequence,
                stream: OutputStream::Stdout,
            }),
            InvocationOutcome::Error { .. } if request.limits.render_slots > 0 => {
                Some(InvocationRenderSlot {
                    slot_id: 1,
                    render_request_id: 1,
                    event_sequence,
                    stream: OutputStream::Stderr,
                })
            }
            InvocationOutcome::Completed(_)
            | InvocationOutcome::ExplicitExit { .. }
            | InvocationOutcome::Error { .. } => None,
        };
        Self {
            invocation_id: InvocationId(1),
            outcome,
            events: recorder.events(),
            stdout: recorder.stream_bytes(OutputStream::Stdout),
            stderr: recorder.stream_bytes(OutputStream::Stderr),
            combined: recorder.combined_bytes(),
            render_slot,
            render_member: None,
            maximum_output_events: request.limits.output_events,
            maximum_output_bytes: request.limits.output_bytes,
            render_context: request.render_context_view(),
            render_usage: None,
            render_target_command_id: None,
            render_target_registration_id: None,
        }
    }

    /// Structured outcome.
    pub fn outcome(&self) -> &InvocationOutcome {
        &self.outcome
    }

    /// Stable nonzero identity within this owned invocation result.
    pub fn invocation_id(&self) -> InvocationId {
        self.invocation_id
    }

    /// Authoritative ordered output events.
    pub fn events(&self) -> &[OutputEvent] {
        &self.events
    }

    /// Derived stdout bytes.
    pub fn stdout(&self) -> Result<&[u8], UnresolvedRenderSlots> {
        self.ensure_resolved()?;
        Ok(&self.stdout)
    }

    /// Derived stderr bytes.
    pub fn stderr(&self) -> Result<&[u8], UnresolvedRenderSlots> {
        self.ensure_resolved()?;
        Ok(&self.stderr)
    }

    /// Derived interleaved bytes across both streams.
    pub fn combined(&self) -> Result<&[u8], UnresolvedRenderSlots> {
        self.ensure_resolved()?;
        Ok(&self.combined)
    }

    /// Result-owned unresolved render member, if this outcome requires one.
    pub fn render_slot(&self) -> Option<InvocationRenderSlot> {
        self.render_slot
    }

    /// Borrow the result-owned canonical artifact and copied receipts.
    pub fn render_artifact(&self) -> Option<(&[u8], &SnapshotArtifactReceipt, RenderInsertion)> {
        self.render_member.as_ref().map(|member| {
            (
                member.artifact_bytes.as_slice(),
                &member.receipt,
                member.insertion,
            )
        })
    }

    /// Renderer console facts copied from the explicit invocation request.
    pub fn render_context_view(&self) -> RenderContextView {
        self.render_context.clone()
    }

    pub fn render_usage(&self) -> Option<&str> {
        self.render_usage.as_deref()
    }

    pub fn render_target_command_id(&self) -> Option<u64> {
        self.render_target_command_id
    }

    pub fn render_target_registration_id(&self) -> Option<u64> {
        self.render_target_registration_id
    }

    fn ensure_resolved(&self) -> Result<(), UnresolvedRenderSlots> {
        if let Some(slot) = self.render_slot {
            Err(UnresolvedRenderSlots {
                slot_ids: vec![slot.slot_id()],
            })
        } else {
            Ok(())
        }
    }

    pub(crate) fn install_render_artifact(
        &mut self,
        artifact_bytes: Vec<u8>,
        receipt: SnapshotArtifactReceipt,
        insertion: RenderInsertion,
        snapshot_limits: SnapshotLimits,
    ) -> Result<(), RenderResolutionError> {
        let slot = self.render_slot.ok_or_else(|| {
            RenderResolutionError::new(RenderResolutionErrorCode::NoSuchSlot, "no render slot")
        })?;
        if self.render_member.is_some() {
            return Err(RenderResolutionError::new(
                RenderResolutionErrorCode::ArtifactAlreadyInstalled,
                "render artifact is already installed",
            ));
        }
        let artifact_sha256: [u8; 32] = Sha256::digest(&artifact_bytes).into();
        let expected_role = match &self.outcome {
            InvocationOutcome::HelpRequested { .. } => Some(receipt.required_operation_role),
            InvocationOutcome::Error { .. } => Some(RenderOperationRole::StructuredError),
            InvocationOutcome::Completed(_) | InvocationOutcome::ExplicitExit { .. } => None,
        };
        if insertion.slot_id != slot.slot_id()
            || insertion.event_sequence != slot.event_sequence()
            || insertion.event_sequence != self.events.len() as u64
            || receipt.render_request_id != slot.render_request_id()
            || receipt.artifact_length != artifact_bytes.len() as u64
            || receipt.artifact_sha256 != artifact_sha256
            || render_channel(slot.stream()) != insertion.channel
            || expected_role != Some(receipt.required_operation_role)
        {
            return Err(RenderResolutionError::new(
                RenderResolutionErrorCode::ReceiptMismatch,
                "artifact receipt or insertion does not match the result-owned slot",
            ));
        }
        validate_artifact_receipt(&artifact_bytes, &receipt, snapshot_limits)?;
        self.render_member = Some(InvocationRenderMember {
            artifact_bytes,
            receipt,
            insertion,
            snapshot_limits,
            resolved: false,
        });
        Ok(())
    }

    /// Atomically resolve the selected result-owned renderer insertion once.
    pub fn resolve_render_slot(
        &mut self,
        insertion: RenderInsertion,
        click_receipt: &SnapshotArtifactReceipt,
        renderer_receipt: &RendererResultReceipt,
        rendered_bytes: Vec<u8>,
    ) -> Result<(), RenderResolutionError> {
        let member = self.render_member.as_ref().ok_or_else(|| {
            RenderResolutionError::new(
                RenderResolutionErrorCode::NoSuchSlot,
                "no installed render artifact",
            )
        })?;
        if member.insertion != insertion {
            return Err(RenderResolutionError::new(
                RenderResolutionErrorCode::NoSuchSlot,
                "render insertion is not a member of this result",
            ));
        }
        if member.resolved {
            return Err(RenderResolutionError::new(
                RenderResolutionErrorCode::DuplicateResolution,
                "render slot was already resolved",
            ));
        }
        if &member.receipt != click_receipt {
            return Err(RenderResolutionError::new(
                RenderResolutionErrorCode::ReceiptMismatch,
                "copied Click receipt does not match the stored receipt",
            ));
        }
        validate_artifact_receipt(
            &member.artifact_bytes,
            click_receipt,
            member.snapshot_limits,
        )?;
        if renderer_receipt.render_request_id != click_receipt.render_request_id
            || renderer_receipt.operation_role != click_receipt.required_operation_role
            || renderer_receipt.input_artifact_sha256 != click_receipt.artifact_sha256
            || renderer_receipt.output_byte_length != rendered_bytes.len() as u64
        {
            return Err(RenderResolutionError::new(
                RenderResolutionErrorCode::RendererReceiptMismatch,
                "renderer receipt does not match the Click artifact or output",
            ));
        }
        let attempted_events = self.events.len() as u64 + 1;
        let attempted_bytes = self.combined.len() as u64 + rendered_bytes.len() as u64;
        // The configured maxima are captured in the result at publication.
        if attempted_events > self.maximum_output_events
            || attempted_bytes > self.maximum_output_bytes
        {
            return Err(RenderResolutionError::new(
                RenderResolutionErrorCode::OutputLimitExceeded,
                "renderer output exceeds invocation output limits",
            ));
        }

        let stream = output_stream(insertion.channel);
        let event =
            OutputEvent::external_renderer(insertion.event_sequence, stream, rendered_bytes);
        self.events.insert(insertion.event_sequence as usize, event);
        self.rebuild_derived_output();
        self.render_member
            .as_mut()
            .expect("validated member")
            .resolved = true;
        self.render_slot = None;
        Ok(())
    }

    fn rebuild_derived_output(&mut self) {
        self.stdout = self
            .events
            .iter()
            .filter(|event| event.stream() == OutputStream::Stdout)
            .flat_map(|event| event.bytes().iter().copied())
            .collect();
        self.stderr = self
            .events
            .iter()
            .filter(|event| event.stream() == OutputStream::Stderr)
            .flat_map(|event| event.bytes().iter().copied())
            .collect();
        self.combined = self
            .events
            .iter()
            .flat_map(|event| event.bytes().iter().copied())
            .collect();
    }

    /// Conventional process exit code without exiting the process.
    pub fn exit_code(&self) -> i32 {
        match &self.outcome {
            InvocationOutcome::Completed(_) | InvocationOutcome::HelpRequested { .. } => 0,
            InvocationOutcome::ExplicitExit { code } => *code,
            InvocationOutcome::Error { error } => error.exit_code(),
        }
    }
}

/// Invoke a finished command graph without reading or mutating ambient process
/// environment, cwd, streams, or terminal state.
pub fn invoke_structured(
    command: &dyn CommandLike,
    request: InvocationRequest,
) -> InvocationResult {
    let output =
        OutputRecorder::with_limits(request.limits.output_events, request.limits.output_bytes);

    if let Err(error) = validate_request(&request) {
        return InvocationResult::from_recorder(error_outcome(&error), &output, &request);
    }
    let invocation_host = request
        .host
        .begin_invocation(request.limits, request.cancellation.clone());
    if request.cancellation.is_cancelled() {
        return InvocationResult::from_recorder(
            error_outcome(&ClickError::Cancelled {
                stage: CancellationStage::BeforeParse,
            }),
            &output,
            &request,
        );
    }

    let graph_index = match catch_unwind(AssertUnwindSafe(|| index_command_graph(command))) {
        Ok(index) => index,
        Err(payload) => {
            return InvocationResult::from_recorder(
                InvocationOutcome::Error {
                    error: Box::new(contained_panic("command graph indexing", payload.as_ref())),
                },
                &output,
                &request,
            );
        }
    };
    if let Err(error) = validate_graph_limits(&graph_index) {
        return InvocationResult::from_recorder(error_outcome(&error), &output, &request);
    }

    // A nameless semantic parent carries invocation-scoped inputs into the root
    // parser. Because it has no info name, it does not alter the command path.
    let input_context = Arc::new(
        ContextBuilder::new()
            .invocation_inputs(
                request.environment.clone(),
                request.logical_cwd.clone(),
                request.path_flavor,
                invocation_host,
                request.terminal,
                output.clone(),
            )
            .invocation_limits(request.limits)
            .resilient_parsing(request.resilient)
            .build(),
    );

    let context_result = catch_unwind(AssertUnwindSafe(|| {
        command.make_context(
            &request.program_name,
            request.argv.clone(),
            Some(Arc::clone(&input_context)),
        )
    }));
    let root = match context_result {
        Ok(Ok(context)) => Arc::new(context),
        Ok(Err(ClickError::Exit { code: 0 })) => {
            let help_context = ContextBuilder::new()
                .info_name(&request.program_name)
                .build();
            let outcome = InvocationOutcome::HelpRequested {
                help: command.get_help(&help_context),
                target_command_id: graph_index.root_id(),
            };
            let mut result = InvocationResult::from_recorder(outcome, &output, &request);
            result.render_context = render_context_from_context(
                &input_context,
                &graph_index,
                Some(graph_index.root_id()),
                &request,
            );
            apply_render_selection(
                &mut result,
                &input_context,
                &graph_index,
                Some(graph_index.root_id()),
            );
            return result;
        }
        Ok(Err(error)) => {
            let outcome = classify_error(error, Some(graph_index.root_id()));
            let mut result = InvocationResult::from_recorder(outcome, &output, &request);
            result.render_context = render_context_from_context(
                &input_context,
                &graph_index,
                Some(graph_index.root_id()),
                &request,
            );
            apply_render_selection(
                &mut result,
                &input_context,
                &graph_index,
                Some(graph_index.root_id()),
            );
            return result;
        }
        Err(payload) => {
            let mut result = InvocationResult::from_recorder(
                InvocationOutcome::Error {
                    error: Box::new(contained_panic("invocation parsing", payload.as_ref())),
                },
                &output,
                &request,
            );
            result.render_context = render_context_from_context(
                &input_context,
                &graph_index,
                Some(graph_index.root_id()),
                &request,
            );
            apply_render_selection(
                &mut result,
                &input_context,
                &graph_index,
                Some(graph_index.root_id()),
            );
            return result;
        }
    };
    root.record_render_target(command.definition_identity(), command.get_usage(&root));

    let execution = catch_unwind(AssertUnwindSafe(|| {
        let scope = enter_context(Arc::clone(&root));
        let result = if request.cancellation.is_cancelled() {
            Err(ClickError::Cancelled {
                stage: CancellationStage::BeforeCallback,
            })
        } else {
            match catch_unwind(AssertUnwindSafe(|| command.invoke(&root))) {
                Ok(Ok(_)) if request.cancellation.is_cancelled() => Err(ClickError::Cancelled {
                    stage: CancellationStage::AfterCallback,
                }),
                Ok(result) => result,
                Err(payload) => Err(ClickError::InternalPanic {
                    message: contained_panic("invocation", payload.as_ref())
                        .message()
                        .to_string(),
                }),
            }
        };
        finish_context(scope, result)
    }));

    let help_target_id = match root.help_target_definition() {
        Some(definition_identity) => graph_index.node_id_for_definition(definition_identity),
        None => Some(graph_index.root_id()),
    };
    let mut outcome = match execution {
        Ok(Ok(value)) => InvocationOutcome::Completed(value),
        Ok(Err(error)) => classify_error(error, help_target_id),
        Err(payload) => InvocationOutcome::Error {
            error: Box::new(contained_panic("invocation", payload.as_ref())),
        },
    };
    if let Some(limit) = output.limit_exceeded() {
        let (limit_name, actual, maximum) = if limit.attempted_events > limit.maximum_events {
            (
                "output_events",
                limit.attempted_events,
                limit.maximum_events,
            )
        } else {
            ("output_bytes", limit.attempted_bytes, limit.maximum_bytes)
        };
        outcome = InvocationOutcome::Error {
            error: Box::new(InvocationFailure::execution_limit(
                ClickErrorKind::OutputLimitExceeded,
                limit_name,
                actual,
                maximum,
                format!(
                    "output limit exceeded: attempted {} events / {} bytes, maximum {} events / {} bytes",
                    limit.attempted_events,
                    limit.attempted_bytes,
                    limit.maximum_events,
                    limit.maximum_bytes
                ),
            )),
        };
    }
    if let InvocationOutcome::Completed(value) = &outcome {
        if let Err(error) = validate_result_value(value) {
            outcome = error_outcome(&error);
        }
    }
    let mut result = InvocationResult::from_recorder(outcome, &output, &request);
    result.render_context =
        render_context_from_context(&root, &graph_index, help_target_id, &request);
    apply_render_selection(&mut result, &root, &graph_index, help_target_id);
    result
}

fn apply_render_selection(
    result: &mut InvocationResult,
    context: &crate::context::Context,
    graph: &crate::group::CommandGraphIndex,
    fallback_target: Option<CommandNodeId>,
) {
    let facts = context
        .recorded_render_facts()
        .unwrap_or_else(|| context.current_render_facts());
    result.render_usage = facts.usage;
    result.render_target_command_id = facts
        .target_definition_identity
        .and_then(|identity| graph.node_id_for_definition(identity))
        .or(fallback_target)
        .map(CommandNodeId::get);
    result.render_target_registration_id = facts.registration_selector.and_then(|selector| {
        let parent_id = graph.node_id_for_definition(selector.parent_definition_identity)?;
        let target_id = graph.node_id_for_definition(selector.target_definition_identity)?;
        graph
            .registrations()
            .iter()
            .find(|registration| {
                registration.parent_id == parent_id
                    && registration.target_id == target_id
                    && registration.name == selector.registration_name
            })
            .map(|registration| registration.id.get())
    });
    if let InvocationOutcome::Error { error } = &mut result.outcome {
        attach_parameter_ids(error, graph, result.render_target_command_id);
    }
}

fn attach_parameter_ids(
    failure: &mut InvocationFailure,
    graph: &crate::group::CommandGraphIndex,
    command_id: Option<u64>,
) {
    if let Some(parameter) = &mut failure.parameter {
        parameter.id = parameter.name.as_deref().and_then(|name| {
            graph
                .parameters()
                .iter()
                .find(|candidate| {
                    candidate.name == name
                        && command_id.map_or(true, |id| candidate.command_id.get() == id)
                })
                .map(|candidate| candidate.id.get())
        });
    }
    for secondary in &mut failure.secondary {
        attach_parameter_ids(secondary, graph, command_id);
    }
}

fn render_context_from_context(
    context: &crate::context::Context,
    graph: &crate::group::CommandGraphIndex,
    target_node_id: Option<CommandNodeId>,
    request: &InvocationRequest,
) -> RenderContextView {
    let facts = context
        .recorded_render_facts()
        .unwrap_or_else(|| context.current_render_facts());
    let mut parameter_sources: Vec<_> = facts
        .parameter_sources
        .into_iter()
        .map(|(name, source)| RenderParameterSource {
            parameter_id: graph
                .parameters()
                .iter()
                .find(|parameter| {
                    parameter.name == name
                        && target_node_id.map_or(true, |target| parameter.command_id == target)
                })
                .map(|parameter| parameter.id.get()),
            parameter_name: name,
            source: match source {
                ParameterSource::CommandLine => 1,
                ParameterSource::Environment => 2,
                ParameterSource::DefaultMap => 3,
                ParameterSource::Prompt => 4,
                ParameterSource::Default => 5,
            },
        })
        .collect();
    parameter_sources.sort_by(|left, right| left.parameter_name.cmp(&right.parameter_name));
    let mut view = request.render_context_view();
    view.active_context_id = facts.context_id;
    view.command_path = facts.command_path;
    view.terminal_width = facts
        .terminal_width
        .and_then(|width| u32::try_from(width).ok())
        .unwrap_or(request.terminal.width_columns);
    view.maximum_content_width = facts
        .maximum_content_width
        .and_then(|width| u32::try_from(width).ok());
    view.color_policy = match facts.color {
        None => request.terminal.color as u16 + 1,
        Some(true) => (request.terminal.color as u16 + 1).max(2),
        Some(false) => 1,
    };
    view.show_default_policy = match facts.show_default {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    view.help_option_names = facts.help_option_names;
    view.parameter_sources = parameter_sources;
    view
}

fn contained_panic(phase: &str, payload: &(dyn Any + Send)) -> InvocationFailure {
    let detail = if let Some(message) = payload.downcast_ref::<&str>() {
        *message
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.as_str()
    } else {
        "non-string panic payload"
    };
    InvocationFailure::execution(
        ClickErrorKind::InternalPanic,
        format!("internal panic contained during {phase}: {detail}"),
    )
}

fn classify_error(error: ClickError, help_target_id: Option<CommandNodeId>) -> InvocationOutcome {
    match error {
        ClickError::HelpRequested { help } => match help_target_id {
            Some(target_command_id) => InvocationOutcome::HelpRequested {
                help,
                target_command_id,
            },
            None => InvocationOutcome::Error {
                error: Box::new(InvocationFailure::execution(
                    ClickErrorKind::InvalidCommandGraph,
                    "help target did not belong to the invoked command graph".to_string(),
                )),
            },
        },
        ClickError::Exit { code } => InvocationOutcome::ExplicitExit { code },
        error => error_outcome(&error),
    }
}

fn error_outcome(error: &ClickError) -> InvocationOutcome {
    InvocationOutcome::Error {
        error: Box::new(InvocationFailure::from_click_error(error)),
    }
}

fn error_family(error: &ClickError) -> InvocationErrorFamily {
    match error {
        ClickError::Structured { primary, .. } => error_family(primary),
        ClickError::InvalidValue { .. }
        | ClickError::InvalidLimit { .. }
        | ClickError::InputLimitExceeded { .. } => InvocationErrorFamily::RequestValue,
        ClickError::UsageError { .. }
        | ClickError::BadParameter { .. }
        | ClickError::MissingParameter { .. }
        | ClickError::NoSuchOption { .. }
        | ClickError::BadOptionUsage { .. }
        | ClickError::BadArgumentUsage { .. } => InvocationErrorFamily::Usage,
        ClickError::Abort | ClickError::Cancelled { .. } => InvocationErrorFamily::UserControl,
        ClickError::FileError { .. }
        | ClickError::UnsupportedHostOperation { .. }
        | ClickError::HostFailure { .. }
        | ClickError::HostProtocolError { .. }
        | ClickError::HostDenied { .. }
        | ClickError::HostIoError { .. }
        | ClickError::HostResponseLimitExceeded { .. } => InvocationErrorFamily::HostResource,
        ClickError::ReentryDenied { .. } => InvocationErrorFamily::Callback,
        ClickError::CleanupFailure { .. } | ClickError::InternalPanic { .. } => {
            InvocationErrorFamily::Execution
        }
        ClickError::ExecutionLimitExceeded { .. } => InvocationErrorFamily::Execution,
        ClickError::HelpRequested { .. } | ClickError::Exit { .. } => {
            InvocationErrorFamily::Execution
        }
    }
}

type StructuredErrorFields = (
    Option<String>,
    Option<InvocationErrorParameter>,
    Option<String>,
    Vec<String>,
    Option<String>,
    Option<InvocationHostFailure>,
    Option<CallbackFamily>,
    Option<CancellationStage>,
);

fn host_operation_code(operation: &str) -> Option<u32> {
    match operation {
        "stat" | "Stat" => Some(1),
        "canonicalize" | "Canonicalize" => Some(2),
        "read_dir" | "ReadDir" => Some(3),
        "ReadBytes" => Some(4),
        "ReadLine" => Some(5),
        "ReadHidden" => Some(6),
        "ReadKey" => Some(7),
        _ => None,
    }
}

fn limit_kind_code(name: &str, error_kind: ClickErrorKind) -> u32 {
    match name {
        "value_depth" => 1,
        "value_nodes" => 2,
        "value_scalar_bytes" => 3,
        "map_key_bytes" => 4,
        "value_container_items" => 5,
        "value_aggregate_bytes" => 6,
        "context_depth" => 7,
        "command_nodes" => 8,
        "parameters_per_node" => 9,
        "registrations" => 10,
        "cleanup_entries" => 11,
        "snapshot_bytes" => 12,
        "snapshot_records" => 13,
        _ => match error_kind {
            ClickErrorKind::OutputLimitExceeded => 15,
            ClickErrorKind::HostResponseLimitExceeded => 16,
            _ => 14,
        },
    }
}

fn structured_limit_fields(error: &ClickError) -> Option<InvocationLimitFailure> {
    match error {
        ClickError::InvalidLimit {
            name,
            actual,
            maximum,
        }
        | ClickError::InputLimitExceeded {
            name,
            actual,
            maximum,
        }
        | ClickError::ExecutionLimitExceeded {
            name,
            actual,
            maximum,
        } => Some(InvocationLimitFailure {
            name,
            actual: *actual,
            maximum: *maximum,
            kind_code: limit_kind_code(name, error.kind().unwrap_or(ClickErrorKind::InternalPanic)),
        }),
        ClickError::HostResponseLimitExceeded {
            operation,
            actual,
            maximum,
            ..
        } => Some(InvocationLimitFailure {
            name: operation,
            actual: *actual,
            maximum: *maximum,
            kind_code: 16,
        }),
        ClickError::Structured { primary, .. } => structured_limit_fields(primary),
        _ => None,
    }
}

fn structured_error_fields(error: &ClickError) -> StructuredErrorFields {
    let semantic = Some(error.to_string());
    match error {
        ClickError::Structured { primary, .. } => structured_error_fields(primary),
        ClickError::BadParameter {
            message,
            param_name,
            param_hint,
            ..
        } => (
            Some(message.clone()),
            Some(InvocationErrorParameter {
                id: None,
                name: param_name.clone(),
                hints: param_hint.clone().unwrap_or_default(),
                kind: ParamType::Parameter,
            }),
            None,
            Vec::new(),
            None,
            None,
            None,
            None,
        ),
        ClickError::MissingParameter {
            message,
            param_name,
            param_hint,
            param_type,
            ..
        } => (
            message.clone(),
            Some(InvocationErrorParameter {
                id: None,
                name: param_name.clone(),
                hints: param_hint.clone().unwrap_or_default(),
                kind: *param_type,
            }),
            None,
            Vec::new(),
            None,
            None,
            None,
            None,
        ),
        ClickError::NoSuchOption {
            option_name,
            possibilities,
            ..
        } => (
            semantic,
            None,
            Some(option_name.clone()),
            possibilities.clone().unwrap_or_default(),
            None,
            None,
            None,
            None,
        ),
        ClickError::BadOptionUsage {
            option_name,
            message,
            ..
        } => (
            Some(message.clone()),
            None,
            Some(option_name.clone()),
            Vec::new(),
            None,
            None,
            None,
            None,
        ),
        ClickError::FileError { filename, hint } => (
            Some(hint.clone()),
            None,
            None,
            Vec::new(),
            Some(filename.to_string_lossy().into_owned()),
            None,
            None,
            None,
        ),
        ClickError::UnsupportedHostOperation { family, operation } => (
            semantic,
            None,
            None,
            Vec::new(),
            None,
            Some(InvocationHostFailure {
                family: (*family).to_string(),
                operation: (*operation).to_string(),
                stable_code: None,
                detail: "operation was not supplied".to_string(),
                operation_code: host_operation_code(operation),
            }),
            None,
            None,
        ),
        ClickError::HostFailure {
            family,
            operation,
            message,
        }
        | ClickError::HostDenied {
            family,
            operation,
            message,
            ..
        }
        | ClickError::HostIoError {
            family,
            operation,
            message,
            ..
        } => {
            let stable_code = match error {
                ClickError::HostDenied { stable_code, .. }
                | ClickError::HostIoError { stable_code, .. } => Some(*stable_code),
                _ => None,
            };
            (
                Some(message.clone()),
                None,
                None,
                Vec::new(),
                None,
                Some(InvocationHostFailure {
                    family: (*family).to_string(),
                    operation: (*operation).to_string(),
                    stable_code,
                    detail: message.clone(),
                    operation_code: host_operation_code(operation),
                }),
                None,
                None,
            )
        }
        ClickError::HostProtocolError {
            family,
            operation,
            violation,
        } => (
            Some((*violation).to_string()),
            None,
            None,
            Vec::new(),
            None,
            Some(InvocationHostFailure {
                family: (*family).to_string(),
                operation: (*operation).to_string(),
                stable_code: None,
                detail: (*violation).to_string(),
                operation_code: host_operation_code(operation),
            }),
            None,
            None,
        ),
        ClickError::HostResponseLimitExceeded {
            family,
            operation,
            actual,
            maximum,
            message,
        } => (
            Some(message.clone()),
            None,
            None,
            Vec::new(),
            None,
            Some(InvocationHostFailure {
                family: (*family).to_string(),
                operation: (*operation).to_string(),
                stable_code: Some(ClickErrorKind::HostResponseLimitExceeded as u32),
                detail: format!("{message} ({actual} > {maximum})"),
                operation_code: host_operation_code(operation),
            }),
            None,
            None,
        ),
        ClickError::ReentryDenied { callback_family } => (
            semantic,
            None,
            None,
            Vec::new(),
            None,
            None,
            Some(*callback_family),
            None,
        ),
        ClickError::Cancelled { stage } => (
            semantic,
            None,
            None,
            Vec::new(),
            None,
            None,
            None,
            Some(*stage),
        ),
        _ => (semantic, None, None, Vec::new(), None, None, None, None),
    }
}

fn render_channel(stream: OutputStream) -> RenderChannel {
    match stream {
        OutputStream::Stdout => RenderChannel::Stdout,
        OutputStream::Stderr => RenderChannel::Stderr,
    }
}

fn output_stream(channel: RenderChannel) -> OutputStream {
    match channel {
        RenderChannel::Stdout => OutputStream::Stdout,
        RenderChannel::Stderr => OutputStream::Stderr,
    }
}

fn validate_artifact_receipt(
    bytes: &[u8],
    receipt: &SnapshotArtifactReceipt,
    limits: SnapshotLimits,
) -> Result<(), RenderResolutionError> {
    let artifact = SnapshotArtifact::from_bytes(bytes.to_vec(), limits).map_err(|_| {
        RenderResolutionError::new(
            RenderResolutionErrorCode::InvalidArtifact,
            "invalid canonical snapshot artifact",
        )
    })?;
    let artifact_sha256: [u8; 32] = Sha256::digest(bytes).into();
    if artifact.kind() != receipt.snapshot_kind
        || receipt.schema_major != crate::snapshot::SCHEMA_MAJOR
        || receipt.schema_minor != crate::snapshot::SCHEMA_MINOR
        || receipt.feature_flags != 0
        || receipt.artifact_length != bytes.len() as u64
        || receipt.artifact_sha256 != artifact_sha256
    {
        return Err(RenderResolutionError::new(
            RenderResolutionErrorCode::ReceiptMismatch,
            "snapshot header, length, hash, or receipt metadata disagree",
        ));
    }
    let document = artifact.decode(limits).map_err(|_| {
        RenderResolutionError::new(
            RenderResolutionErrorCode::InvalidArtifact,
            "snapshot artifact did not decode",
        )
    })?;
    let (request_id, role, fingerprint, kind) = match document {
        SnapshotDocument::HelpBundle(bundle) => (
            bundle.render_request_id,
            bundle.operation_role,
            bundle.graph_fingerprint,
            SnapshotKind::HelpBundle,
        ),
        SnapshotDocument::ErrorBundle(bundle) => (
            bundle.render_request_id,
            bundle.operation_role,
            bundle.graph_fingerprint,
            SnapshotKind::ErrorBundle,
        ),
        _ => {
            return Err(RenderResolutionError::new(
                RenderResolutionErrorCode::InvalidArtifact,
                "render slot requires a help or error bundle",
            ))
        }
    };
    if request_id != receipt.render_request_id
        || role != receipt.required_operation_role
        || fingerprint != receipt.graph_fingerprint
        || kind != receipt.snapshot_kind
    {
        return Err(RenderResolutionError::new(
            RenderResolutionErrorCode::ReceiptMismatch,
            "snapshot bundle fields disagree with its receipt",
        ));
    }
    Ok(())
}

fn validate_graph_limits(index: &crate::group::CommandGraphIndex) -> Result<(), ClickError> {
    const MAX_NODES: usize = 65_536;
    const MAX_PARAMETERS_PER_NODE: usize = 65_536;
    const MAX_REGISTRATIONS: usize = 1_000_000;
    if index.nodes().len() > MAX_NODES {
        return Err(execution_limit(
            "command_nodes",
            index.nodes().len() as u64,
            MAX_NODES as u64,
        ));
    }
    if index.registrations().len() > MAX_REGISTRATIONS {
        return Err(execution_limit(
            "registrations",
            index.registrations().len() as u64,
            MAX_REGISTRATIONS as u64,
        ));
    }
    for node in index.nodes() {
        if index
            .parameters()
            .iter()
            .filter(|parameter| parameter.command_id == node.id)
            .count()
            > MAX_PARAMETERS_PER_NODE
        {
            return Err(execution_limit(
                "parameters_per_node",
                index
                    .parameters()
                    .iter()
                    .filter(|parameter| parameter.command_id == node.id)
                    .count() as u64,
                MAX_PARAMETERS_PER_NODE as u64,
            ));
        }
    }
    Ok(())
}

fn validate_result_value(value: &ClickValue) -> Result<(), ClickError> {
    struct Budget {
        nodes: u64,
        encoded_bytes: u64,
    }
    fn visit(value: &ClickValue, depth: u64, budget: &mut Budget) -> Result<(), ClickError> {
        const MAX_DEPTH: u64 = 64;
        const MAX_NODES: u64 = 1_000_000;
        const MAX_SCALAR_BYTES: usize = 16 * 1024 * 1024;
        const MAX_KEY_BYTES: usize = 64 * 1024;
        const MAX_ITEMS: usize = 65_536;
        const MAX_ENCODED_BYTES: u64 = 64 * 1024 * 1024;
        if depth > MAX_DEPTH {
            return Err(input_limit("value_depth", depth, MAX_DEPTH));
        }
        budget.nodes = budget
            .nodes
            .checked_add(1)
            .ok_or_else(|| input_limit("value_nodes", u64::MAX, MAX_NODES))?;
        if budget.nodes > MAX_NODES {
            return Err(input_limit("value_nodes", budget.nodes, MAX_NODES));
        }
        budget.encoded_bytes = budget
            .encoded_bytes
            .checked_add(1)
            .ok_or_else(|| input_limit("value_aggregate_bytes", u64::MAX, MAX_ENCODED_BYTES))?;
        match value {
            ClickValue::String(value) if value.len() > MAX_SCALAR_BYTES => {
                return Err(input_limit(
                    "value_scalar_bytes",
                    value.len() as u64,
                    MAX_SCALAR_BYTES as u64,
                ));
            }
            ClickValue::Bytes(value) if value.len() > MAX_SCALAR_BYTES => {
                return Err(input_limit(
                    "value_scalar_bytes",
                    value.len() as u64,
                    MAX_SCALAR_BYTES as u64,
                ));
            }
            ClickValue::String(value) => {
                budget.encoded_bytes = budget
                    .encoded_bytes
                    .checked_add(value.len() as u64)
                    .ok_or_else(|| {
                        input_limit("value_aggregate_bytes", u64::MAX, MAX_ENCODED_BYTES)
                    })?
            }
            ClickValue::Bytes(value) => {
                budget.encoded_bytes = budget
                    .encoded_bytes
                    .checked_add(value.len() as u64)
                    .ok_or_else(|| {
                        input_limit("value_aggregate_bytes", u64::MAX, MAX_ENCODED_BYTES)
                    })?
            }
            ClickValue::List(items) | ClickValue::Tuple(items) => {
                if items.len() > MAX_ITEMS {
                    return Err(input_limit(
                        "value_container_items",
                        items.len() as u64,
                        MAX_ITEMS as u64,
                    ));
                }
                for item in items {
                    visit(item, depth + 1, budget)?;
                }
            }
            ClickValue::Map(entries) => {
                if entries.len() > MAX_ITEMS {
                    return Err(input_limit(
                        "value_container_items",
                        entries.len() as u64,
                        MAX_ITEMS as u64,
                    ));
                }
                for (key, item) in entries {
                    if key.len() > MAX_KEY_BYTES {
                        return Err(input_limit(
                            "map_key_bytes",
                            key.len() as u64,
                            MAX_KEY_BYTES as u64,
                        ));
                    }
                    budget.encoded_bytes = budget
                        .encoded_bytes
                        .checked_add(key.len() as u64)
                        .ok_or_else(|| {
                            input_limit("value_aggregate_bytes", u64::MAX, MAX_ENCODED_BYTES)
                        })?;
                    visit(item, depth + 1, budget)?;
                }
            }
            _ => {}
        }
        if budget.encoded_bytes > MAX_ENCODED_BYTES {
            return Err(input_limit(
                "value_aggregate_bytes",
                budget.encoded_bytes,
                MAX_ENCODED_BYTES,
            ));
        }
        Ok(())
    }
    visit(
        value,
        1,
        &mut Budget {
            nodes: 0,
            encoded_bytes: 0,
        },
    )
}

fn validate_request(request: &InvocationRequest) -> Result<(), ClickError> {
    validate_limit_overrides(request.limits)?;
    if request.program_name.is_empty() || request.program_name.contains('\0') {
        return Err(ClickError::InvalidValue {
            message: "program name must be non-empty UTF-8 without NUL".to_string(),
        });
    }
    if request.program_name.len() as u64 > request.limits.program_name_bytes {
        return Err(input_limit(
            "program_name_bytes",
            request.program_name.len() as u64,
            request.limits.program_name_bytes,
        ));
    }
    if request.logical_cwd.as_str().len() as u64 > request.limits.path_bytes {
        return Err(input_limit(
            "path_bytes",
            request.logical_cwd.as_str().len() as u64,
            request.limits.path_bytes,
        ));
    }
    if request.limits.context_depth == 0 {
        return Err(input_limit("context_depth", 1, 0));
    }
    if u64::from(request.terminal.width_columns) > request.limits.terminal_dimension
        || u64::from(request.terminal.height_rows) > request.limits.terminal_dimension
    {
        return Err(input_limit(
            "terminal_dimension",
            u64::from(
                request
                    .terminal
                    .width_columns
                    .max(request.terminal.height_rows),
            ),
            request.limits.terminal_dimension,
        ));
    }
    if request.terminal.width_columns == 0 || request.terminal.height_rows == 0 {
        return Err(ClickError::InvalidValue {
            message: "terminal width and height must be nonzero".to_string(),
        });
    }
    if request.argv.len() as u64 > request.limits.argv_items {
        return Err(input_limit(
            "argv_items",
            request.argv.len() as u64,
            request.limits.argv_items,
        ));
    }
    let argv_bytes = request
        .argv
        .iter()
        .try_fold(0_u64, |total, argument| {
            if argument.contains('\0') {
                return None;
            }
            total.checked_add(argument.len() as u64)
        })
        .ok_or_else(|| ClickError::InvalidValue {
            message: "argv contains NUL or its byte count overflowed".to_string(),
        })?;
    if argv_bytes > request.limits.argv_bytes {
        return Err(input_limit(
            "argv_bytes",
            argv_bytes,
            request.limits.argv_bytes,
        ));
    }
    if request.environment.len() as u64 > request.limits.environment_entries {
        return Err(input_limit(
            "environment_entries",
            request.environment.len() as u64,
            request.limits.environment_entries,
        ));
    }
    let mut environment_bytes = 0_u64;
    for (key, value) in request.environment.iter() {
        if key.len() as u64 > request.limits.environment_key_bytes {
            return Err(input_limit(
                "environment_key_bytes",
                key.len() as u64,
                request.limits.environment_key_bytes,
            ));
        }
        if value.len() as u64 > request.limits.environment_value_bytes {
            return Err(input_limit(
                "environment_value_bytes",
                value.len() as u64,
                request.limits.environment_value_bytes,
            ));
        }
        environment_bytes = environment_bytes
            .checked_add(key.len() as u64)
            .and_then(|total| total.checked_add(value.len() as u64))
            .ok_or_else(|| ClickError::InvalidValue {
                message: "environment byte count overflowed".to_string(),
            })?;
    }
    if environment_bytes > request.limits.environment_bytes {
        return Err(input_limit(
            "environment_bytes",
            environment_bytes,
            request.limits.environment_bytes,
        ));
    }
    Ok(())
}

fn input_limit(name: &'static str, actual: u64, maximum: u64) -> ClickError {
    ClickError::InputLimitExceeded {
        name,
        actual,
        maximum,
    }
}

fn execution_limit(name: &'static str, actual: u64, maximum: u64) -> ClickError {
    ClickError::ExecutionLimitExceeded {
        name,
        actual,
        maximum,
    }
}

fn validate_limit_overrides(limits: InvocationLimits) -> Result<(), ClickError> {
    let hard = InvocationLimits::HARD;
    for (name, actual, maximum) in [
        ("argv_items", limits.argv_items, hard.argv_items),
        ("argv_bytes", limits.argv_bytes, hard.argv_bytes),
        (
            "environment_entries",
            limits.environment_entries,
            hard.environment_entries,
        ),
        (
            "environment_key_bytes",
            limits.environment_key_bytes,
            hard.environment_key_bytes,
        ),
        (
            "environment_value_bytes",
            limits.environment_value_bytes,
            hard.environment_value_bytes,
        ),
        (
            "environment_bytes",
            limits.environment_bytes,
            hard.environment_bytes,
        ),
        (
            "program_name_bytes",
            limits.program_name_bytes,
            hard.program_name_bytes,
        ),
        ("path_bytes", limits.path_bytes, hard.path_bytes),
        (
            "buffered_input_bytes",
            limits.buffered_input_bytes,
            hard.buffered_input_bytes,
        ),
        (
            "line_response_bytes",
            limits.line_response_bytes,
            hard.line_response_bytes,
        ),
        ("raw_read_bytes", limits.raw_read_bytes, hard.raw_read_bytes),
        ("output_events", limits.output_events, hard.output_events),
        ("output_bytes", limits.output_bytes, hard.output_bytes),
        ("host_calls", limits.host_calls, hard.host_calls),
        (
            "prompt_attempts",
            limits.prompt_attempts,
            hard.prompt_attempts,
        ),
        (
            "directory_entries",
            limits.directory_entries,
            hard.directory_entries,
        ),
        (
            "directory_bytes",
            limits.directory_bytes,
            hard.directory_bytes,
        ),
        ("render_slots", limits.render_slots, hard.render_slots),
        (
            "terminal_dimension",
            limits.terminal_dimension,
            hard.terminal_dimension,
        ),
        ("context_depth", limits.context_depth, hard.context_depth),
    ] {
        if actual > maximum {
            return Err(ClickError::InvalidLimit {
                name,
                actual,
                maximum,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::group::{CommandCollection, Group};
    use crate::option::ClickOption;
    use crate::types::INT;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    #[test]
    fn invalid_request_calls_no_command_callback() {
        let command = Command::new("test")
            .callback(|_| panic!("invalid request reached callback"))
            .build();
        let result = invoke_structured(&command, InvocationRequest::new("", Vec::new()));
        assert!(matches!(result.outcome(), InvocationOutcome::Error { .. }));
        assert!(result.events().is_empty());
    }

    #[test]
    fn pre_cancelled_invocation_is_structured_and_never_calls_callback() {
        let cancellation = InvocationCancellation::default();
        cancellation.cancel();
        let command = Command::new("test")
            .callback(|_| panic!("cancelled request reached callback"))
            .build();
        let result = invoke_structured(
            &command,
            InvocationRequest::new("test", Vec::new()).cancellation(cancellation),
        );
        let InvocationOutcome::Error { error } = result.outcome() else {
            panic!("cancelled invocation must be a structured error")
        };
        assert_eq!(error.kind(), ClickErrorKind::Cancelled as u32);
        assert_eq!(error.family(), InvocationErrorFamily::UserControl);
        assert_eq!(
            error.cancellation_stage(),
            Some(CancellationStage::BeforeParse)
        );
        assert!(result.events().is_empty());
    }

    #[test]
    fn help_outcomes_identify_the_actual_dispatched_graph_node() {
        let command = Group::new("root")
            .command(
                Group::new("admin")
                    .command(Command::new("greet").help("Nested greeting.").build())
                    .build(),
            )
            .build();

        let root_help = invoke_structured(
            &command,
            InvocationRequest::new("root", vec!["--help".to_string()]),
        );
        assert!(matches!(
            root_help.outcome(),
            InvocationOutcome::HelpRequested {
                target_command_id,
                ..
            } if target_command_id.get() == 1
        ));
        assert_eq!(root_help.render_target_command_id(), Some(1));
        assert_eq!(root_help.render_target_registration_id(), None);
        assert!(root_help.render_usage().unwrap().contains("root"));

        let nested_help = invoke_structured(
            &command,
            InvocationRequest::new(
                "root",
                vec![
                    "admin".to_string(),
                    "greet".to_string(),
                    "--help".to_string(),
                ],
            ),
        );
        assert!(matches!(
            nested_help.outcome(),
            InvocationOutcome::HelpRequested {
                target_command_id,
                ..
            } if target_command_id.get() == 3
        ));
        assert_eq!(nested_help.render_target_command_id(), Some(3));
        assert_eq!(nested_help.render_target_registration_id(), Some(2));
        assert!(nested_help.render_usage().unwrap().contains("greet"));

        let collection = CommandCollection::new("collection")
            .command(Command::new("greet").help("Collected greeting.").build())
            .build();
        let collected_help = invoke_structured(
            &collection,
            InvocationRequest::new(
                "collection",
                vec!["greet".to_string(), "--help".to_string()],
            ),
        );
        assert!(matches!(
            collected_help.outcome(),
            InvocationOutcome::HelpRequested {
                target_command_id,
                ..
            } if target_command_id.get() == 2
        ));
    }

    #[test]
    fn callback_panic_is_contained_rolls_back_output_and_closes_context() {
        let closed = Arc::new(AtomicBool::new(false));
        let closed_in_callback = Arc::clone(&closed);
        let command = Command::new("test")
            .callback(move |context| {
                let closed = Arc::clone(&closed_in_callback);
                context.call_on_close(move || closed.store(true, Ordering::SeqCst));
                context.write_stdout("discarded");
                panic!("contained canary")
            })
            .build();
        let result = invoke_structured(&command, InvocationRequest::new("test", Vec::new()));
        let InvocationOutcome::Error { error } = result.outcome() else {
            panic!("panic must become a structured error")
        };
        assert_eq!(error.kind(), ClickErrorKind::InternalPanic as u32);
        assert!(result.events().is_empty());
        assert!(closed.load(Ordering::SeqCst));
        assert!(crate::context::get_current_context().is_none());
    }

    #[test]
    fn callback_and_cleanup_panics_do_not_double_panic_abort() {
        const CHILD_ENV: &str = "CLICK_RS_DOUBLE_PANIC_CHILD";
        if std::env::var_os(CHILD_ENV).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("--exact")
                .arg("invocation::tests::callback_and_cleanup_panics_do_not_double_panic_abort")
                .arg("--nocapture")
                .env(CHILD_ENV, "1")
                .status()
                .unwrap();
            assert!(status.success(), "double-panic seam aborted: {status}");
            return;
        }
        std::panic::set_hook(Box::new(|_| {}));

        let cleanup_count = Arc::new(AtomicUsize::new(0));
        let count_in_callback = Arc::clone(&cleanup_count);
        let command = Command::new("test")
            .callback(move |context| {
                crate::context::push_context(Arc::new(
                    ContextBuilder::new().info_name("intruder").build(),
                ));
                let normal_count = Arc::clone(&count_in_callback);
                context.call_on_close(move || {
                    normal_count.fetch_add(1, Ordering::SeqCst);
                });
                let panicking_count = Arc::clone(&count_in_callback);
                context.call_on_close(move || {
                    panicking_count.fetch_add(1, Ordering::SeqCst);
                    panic!("cleanup-second");
                });
                context.write_stdout("discarded");
                panic!("callback-first");
            })
            .build();
        let baseline = Arc::new(ContextBuilder::new().info_name("baseline").build());
        crate::context::push_context(Arc::clone(&baseline));

        let result = invoke_structured(&command, InvocationRequest::new("test", Vec::new()));
        let InvocationOutcome::Error { error } = result.outcome() else {
            panic!("callback panic must remain the selected structured failure")
        };
        assert_eq!(error.kind(), ClickErrorKind::InternalPanic as u32);
        assert!(error.message().contains("callback-first"));
        assert!(!error.message().contains("cleanup-second"));
        assert_eq!(error.secondary().len(), 1);
        assert_eq!(
            error.secondary()[0].kind(),
            ClickErrorKind::CleanupFailure as u32
        );
        assert!(error.secondary()[0].message().contains("cleanup-second"));
        assert_eq!(cleanup_count.load(Ordering::SeqCst), 2);
        assert!(result.events().is_empty());
        let restored =
            crate::context::get_current_context().expect("TLS baseline must be restored");
        assert!(Arc::ptr_eq(&restored, &baseline));
        let popped = crate::context::pop_context().expect("baseline remains present");
        assert!(Arc::ptr_eq(&popped, &baseline));
        assert!(crate::context::get_current_context().is_none());
    }

    #[test]
    fn cleanup_panic_after_success_is_a_structured_cleanup_failure() {
        let command = Command::new("test")
            .callback(|context| {
                context.call_on_close(|| panic!("cleanup-only"));
                Ok(ClickValue::Null)
            })
            .build();

        let result = invoke_structured(&command, InvocationRequest::new("test", Vec::new()));
        let InvocationOutcome::Error { error } = result.outcome() else {
            panic!("cleanup panic must select a structured failure")
        };
        assert_eq!(error.kind(), ClickErrorKind::CleanupFailure as u32);
        assert!(error.message().contains("cleanup-only"));
        assert!(crate::context::get_current_context().is_none());
    }

    #[test]
    fn structured_environment_is_the_only_envvar_source() {
        let command = Command::new("test")
            .option(
                ClickOption::new(&["--count"])
                    .envvar("COUNT")
                    .type_(INT)
                    .build(),
            )
            .callback(|context| {
                Ok(context
                    .get_param("count")
                    .cloned()
                    .unwrap_or(ClickValue::Null))
            })
            .build();
        let environment = ClickEnvironment::from_pairs([("COUNT", "7")]).unwrap();
        let result = invoke_structured(
            &command,
            InvocationRequest::new("test", Vec::new()).environment(environment),
        );
        assert_eq!(
            result.outcome(),
            &InvocationOutcome::Completed(ClickValue::I64(7))
        );
    }

    struct PromptHost;

    impl crate::host::InteractiveHost for PromptHost {
        fn request(
            &self,
            request: &crate::host::InteractiveRequest,
            delivery_audit: Option<&crate::host::PromptDeliveryAudit>,
        ) -> Result<crate::host::InteractiveResponse, crate::host::InteractiveHostError> {
            use crate::host::{InteractiveRequest, InteractiveResponse};
            if let Some(audit) = delivery_audit {
                audit
                    .report_prefix(audit.token(), audit.prompt_bytes())
                    .unwrap();
            }
            Ok(match request {
                InteractiveRequest::ReadLine { .. } => InteractiveResponse::Line("Ada".to_string()),
                InteractiveRequest::ReadHidden { .. } => {
                    InteractiveResponse::Hidden("secret".to_string())
                }
                InteractiveRequest::ReadBytes { .. } => InteractiveResponse::Bytes(Vec::new()),
                InteractiveRequest::ReadKey { .. } => {
                    InteractiveResponse::Key(crate::host::KeyEvent::Enter)
                }
            })
        }
    }

    #[test]
    fn prompts_require_and_use_only_the_explicit_interactive_host() {
        let command = Command::new("test")
            .option(ClickOption::new(&["--name"]).prompt("Name").build())
            .callback(|context| {
                Ok(context
                    .get_param("name")
                    .cloned()
                    .unwrap_or(ClickValue::Null))
            })
            .build();

        let unsupported = invoke_structured(&command, InvocationRequest::new("test", Vec::new()));
        let InvocationOutcome::Error { error } = unsupported.outcome() else {
            panic!("missing host must be an error")
        };
        assert_eq!(
            error.kind(),
            ClickErrorKind::UnsupportedHostOperation as u32
        );
        assert!(unsupported.events().is_empty());

        let host = InvocationHost::none().with_interactive(Arc::new(PromptHost));
        let completed = invoke_structured(
            &command,
            InvocationRequest::new("test", Vec::new()).host(host),
        );
        assert_eq!(
            completed.outcome(),
            &InvocationOutcome::Completed(ClickValue::String("Ada".to_string()))
        );
        assert_eq!(completed.events().len(), 1);
        assert_eq!(
            completed.events()[0].origin(),
            crate::output::OutputOrigin::InteractiveEcho
        );
    }

    struct DeniedPromptHost;

    impl crate::host::InteractiveHost for DeniedPromptHost {
        fn request(
            &self,
            _request: &crate::host::InteractiveRequest,
            _delivery_audit: Option<&crate::host::PromptDeliveryAudit>,
        ) -> Result<crate::host::InteractiveResponse, crate::host::InteractiveHostError> {
            Err(crate::host::InteractiveHostError::Denied {
                stable_code: 77,
                message: "policy denied terminal input".to_string(),
            })
        }
    }

    struct MalformedPromptHost;

    impl crate::host::InteractiveHost for MalformedPromptHost {
        fn request(
            &self,
            _request: &crate::host::InteractiveRequest,
            _delivery_audit: Option<&crate::host::PromptDeliveryAudit>,
        ) -> Result<crate::host::InteractiveResponse, crate::host::InteractiveHostError> {
            Ok(crate::host::InteractiveResponse::Hidden(
                "must-not-leak".to_string(),
            ))
        }
    }

    struct PanickingPromptHost;

    impl crate::host::InteractiveHost for PanickingPromptHost {
        fn request(
            &self,
            _request: &crate::host::InteractiveRequest,
            _delivery_audit: Option<&crate::host::PromptDeliveryAudit>,
        ) -> Result<crate::host::InteractiveResponse, crate::host::InteractiveHostError> {
            panic!("interactive adapter panic")
        }
    }

    #[test]
    fn prompt_denial_malformed_response_and_panic_rollback_staged_output() {
        let command = Command::new("test")
            .option(ClickOption::new(&["--name"]).prompt("Name").build())
            .build();
        for (host, expected_kind) in [
            (
                Arc::new(DeniedPromptHost) as Arc<dyn crate::host::InteractiveHost>,
                ClickErrorKind::HostDenied,
            ),
            (
                Arc::new(MalformedPromptHost) as Arc<dyn crate::host::InteractiveHost>,
                ClickErrorKind::HostProtocolError,
            ),
            (
                Arc::new(PanickingPromptHost) as Arc<dyn crate::host::InteractiveHost>,
                ClickErrorKind::InternalPanic,
            ),
        ] {
            let result = invoke_structured(
                &command,
                InvocationRequest::new("test", Vec::new())
                    .host(InvocationHost::none().with_interactive(host)),
            );
            let InvocationOutcome::Error { error } = result.outcome() else {
                panic!("host failure must be structured")
            };
            assert_eq!(error.kind(), expected_kind as u32);
            assert!(result.events().is_empty());
            assert!(!error.message().contains("must-not-leak"));
        }
    }

    struct RecordingHiddenHost {
        requests: Arc<Mutex<Vec<crate::host::InteractiveRequest>>>,
    }

    impl crate::host::InteractiveHost for RecordingHiddenHost {
        fn request(
            &self,
            request: &crate::host::InteractiveRequest,
            delivery_audit: Option<&crate::host::PromptDeliveryAudit>,
        ) -> Result<crate::host::InteractiveResponse, crate::host::InteractiveHostError> {
            self.requests.lock().unwrap().push(request.clone());
            if let Some(audit) = delivery_audit {
                audit
                    .report_prefix(audit.token(), audit.prompt_bytes())
                    .unwrap();
            }
            Ok(crate::host::InteractiveResponse::Hidden(
                "private-value".to_string(),
            ))
        }
    }

    #[test]
    fn hidden_prompt_receives_exact_terminal_profile_without_echoing_response() {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let host = InvocationHost::none().with_interactive(Arc::new(RecordingHiddenHost {
            requests: Arc::clone(&requests),
        }));
        let terminal = TerminalProfile {
            stdin_interactive: true,
            stdout_interactive: true,
            stderr_interactive: false,
            width_columns: 132,
            height_rows: 43,
            ..TerminalProfile::default()
        };
        let command = Command::new("test")
            .option(
                ClickOption::new(&["--password"])
                    .prompt("Password")
                    .hide_input(true)
                    .build(),
            )
            .callback(|context| {
                Ok(context
                    .get_param("password")
                    .cloned()
                    .unwrap_or(ClickValue::Null))
            })
            .build();
        let result = invoke_structured(
            &command,
            InvocationRequest::new("test", Vec::new())
                .terminal(terminal)
                .host(host),
        );
        assert_eq!(
            result.outcome(),
            &InvocationOutcome::Completed(ClickValue::String("private-value".to_string()))
        );
        assert!(!String::from_utf8_lossy(result.combined().unwrap()).contains("private-value"));
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let crate::host::InteractiveRequest::ReadHidden {
            prompt,
            maximum_response_bytes,
            terminal: observed_terminal,
            ..
        } = &requests[0]
        else {
            panic!("expected hidden request")
        };
        assert_eq!(prompt, "Password: ");
        assert_eq!(
            *maximum_response_bytes,
            InvocationLimits::default().line_response_bytes
        );
        assert_eq!(*observed_terminal, terminal);
    }

    struct InvalidHiddenValueHost;

    impl crate::host::InteractiveHost for InvalidHiddenValueHost {
        fn request(
            &self,
            request: &crate::host::InteractiveRequest,
            _delivery_audit: Option<&crate::host::PromptDeliveryAudit>,
        ) -> Result<crate::host::InteractiveResponse, crate::host::InteractiveHostError> {
            assert!(matches!(
                request,
                crate::host::InteractiveRequest::ReadHidden { .. }
            ));
            Ok(crate::host::InteractiveResponse::Hidden(
                "private-value".to_string(),
            ))
        }
    }

    #[test]
    fn hidden_prompt_retry_limit_retains_prompts_and_redacts_responses() {
        let command = Command::new("test")
            .option(
                ClickOption::new(&["--pin"])
                    .prompt("PIN")
                    .hide_input(true)
                    .type_(INT)
                    .build(),
            )
            .build();
        let result = invoke_structured(
            &command,
            InvocationRequest::new("test", Vec::new())
                .host(InvocationHost::none().with_interactive(Arc::new(InvalidHiddenValueHost))),
        );
        let InvocationOutcome::Error { error } = result.outcome() else {
            panic!("invalid hidden response must be a structured error")
        };
        assert_eq!(
            error.kind(),
            ClickErrorKind::HostResponseLimitExceeded as u32,
            "{}",
            error.message()
        );
        assert!(!result.events().is_empty());
        assert!(result.events().iter().all(|event| {
            event.origin() != crate::output::OutputOrigin::InteractiveEcho
                && !event
                    .bytes()
                    .windows("private-value".len())
                    .any(|bytes| bytes == b"private-value")
        }));
        assert!(result.combined().is_err());
        assert!(!error.message().contains("private-value"));
        assert!(error.message().contains("prompt attempt limit exceeded"));
        let limit = error.limit().expect("prompt failure retains exact bound");
        assert_eq!(limit.name(), "Prompt");
        assert_eq!(
            limit.actual(),
            InvocationLimits::default().prompt_attempts + 1
        );
        assert_eq!(limit.maximum(), InvocationLimits::default().prompt_attempts);
    }

    #[test]
    fn structured_failure_preserves_parameter_suggestions_context_and_host_cause() {
        let context = ErrorContext::new()
            .with_command_path("tool")
            .with_usage("Usage: tool [OPTIONS]")
            .with_help_options(vec!["--help".to_string()]);
        let option = ClickError::no_such_option_with_suggestions(
            "--hlep",
            vec!["--help".to_string(), "--hello".to_string()],
        )
        .with_context(context.clone());
        let failure = InvocationFailure::from_click_error(&option);
        assert_eq!(failure.family(), InvocationErrorFamily::Usage);
        assert_eq!(failure.option_name(), Some("--hlep"));
        assert_eq!(failure.suggestions(), &["--help", "--hello"]);
        assert_eq!(failure.context(), Some(&context));

        let host = InvocationFailure::from_click_error(&ClickError::HostDenied {
            family: "Interactive",
            operation: "ReadLine",
            stable_code: 77,
            message: "policy".to_string(),
        });
        assert_eq!(host.family(), InvocationErrorFamily::HostResource);
        let cause = host.host().expect("host cause retained");
        assert_eq!(cause.family(), "Interactive");
        assert_eq!(cause.operation(), "ReadLine");
        assert_eq!(cause.stable_code(), Some(77));
        assert_eq!(cause.detail(), "policy");
        assert_eq!(cause.operation_code(), Some(5));
    }

    #[test]
    fn nested_structured_failure_preserves_inner_and_outer_secondary_receipts() {
        let inner = ClickError::Structured {
            primary: Box::new(ClickError::usage("primary")),
            secondary: vec![ClickError::CleanupFailure {
                message: "inner cleanup".to_string(),
            }],
            suppressed_outcome: Some(SuppressedOutcome::Completed),
        };
        let outer = ClickError::Structured {
            primary: Box::new(inner),
            secondary: vec![ClickError::CleanupFailure {
                message: "outer cleanup".to_string(),
            }],
            suppressed_outcome: None,
        };
        let failure = InvocationFailure::from_click_error(&outer);
        assert_eq!(failure.secondary().len(), 2);
        assert!(failure.secondary()[0].message().contains("inner cleanup"));
        assert!(failure.secondary()[1].message().contains("outer cleanup"));
        assert_eq!(
            failure.suppressed_outcome(),
            Some(SuppressedOutcome::Completed)
        );
    }

    #[test]
    fn invalid_hard_and_zero_context_limits_fail_before_callback() {
        let called = Arc::new(AtomicBool::new(false));
        let called_in_callback = Arc::clone(&called);
        let command = Command::new("test")
            .callback(move |_| {
                called_in_callback.store(true, Ordering::SeqCst);
                Ok(ClickValue::Null)
            })
            .build();

        let above_hard = InvocationLimits {
            argv_items: InvocationLimits::HARD.argv_items + 1,
            ..InvocationLimits::default()
        };
        let result = invoke_structured(
            &command,
            InvocationRequest::new("test", Vec::new()).limits(above_hard),
        );
        let InvocationOutcome::Error { error } = result.outcome() else {
            panic!("above-hard limit must fail")
        };
        assert_eq!(error.kind(), ClickErrorKind::InvalidLimit as u32);
        assert_eq!(error.limit().unwrap().name(), "argv_items");
        assert_eq!(
            error.limit().unwrap().maximum(),
            InvocationLimits::HARD.argv_items
        );
        assert!(!called.load(Ordering::SeqCst));

        let zero_context = InvocationLimits {
            context_depth: 0,
            ..InvocationLimits::default()
        };
        let result = invoke_structured(
            &command,
            InvocationRequest::new("test", Vec::new()).limits(zero_context),
        );
        let InvocationOutcome::Error { error } = result.outcome() else {
            panic!("zero context depth must fail")
        };
        assert_eq!(error.kind(), ClickErrorKind::InputLimitExceeded as u32);
        assert_eq!(error.limit().unwrap().actual(), 1);
        assert_eq!(error.limit().unwrap().maximum(), 0);
        assert!(!called.load(Ordering::SeqCst));
    }

    #[test]
    fn result_owned_render_slot_validates_receipts_and_resolves_once_atomically() {
        let command = Command::new("test").help("Test help.").build();
        let mut result = invoke_structured(
            &command,
            InvocationRequest::new("test", vec!["--help".to_string()]),
        );
        assert_eq!(result.stdout().unwrap_err().slot_ids(), &[1]);
        let published =
            SnapshotArtifact::from_invocation(&command, &mut result, SnapshotLimits::default())
                .unwrap()
                .unwrap();
        let rendered = b"rendered help\n".to_vec();
        let renderer_receipt = RendererResultReceipt {
            render_request_id: published.receipt.render_request_id,
            operation_role: published.receipt.required_operation_role,
            input_artifact_sha256: published.receipt.artifact_sha256,
            output_byte_length: rendered.len() as u64,
        };

        let mut wrong = published.receipt.clone();
        wrong.artifact_length += 1;
        let before = result.events().to_vec();
        assert_eq!(
            result
                .resolve_render_slot(
                    published.insertion,
                    &wrong,
                    &renderer_receipt,
                    rendered.clone(),
                )
                .unwrap_err()
                .code(),
            RenderResolutionErrorCode::ReceiptMismatch
        );
        assert_eq!(result.events(), before);

        result
            .resolve_render_slot(
                published.insertion,
                &published.receipt,
                &renderer_receipt,
                rendered.clone(),
            )
            .unwrap();
        assert_eq!(result.stdout().unwrap(), rendered);
        assert_eq!(
            result.events()[0].origin(),
            crate::output::OutputOrigin::ExternalRenderer
        );
        assert_eq!(
            result.events()[0].sequence(),
            published.insertion.event_sequence
        );
        assert_eq!(
            result
                .resolve_render_slot(
                    published.insertion,
                    &published.receipt,
                    &renderer_receipt,
                    rendered,
                )
                .unwrap_err()
                .code(),
            RenderResolutionErrorCode::DuplicateResolution
        );
    }
}
