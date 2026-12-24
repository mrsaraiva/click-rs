use std::ptr;
use std::sync::Arc;

use click::{
    invoke_structured, ClickEnvironment, InvocationLimits, InvocationOutcome, InvocationRequest,
    InvocationResult, LogicalCwd, OutputOrigin, OutputStream, PathFlavor, RenderChannel,
    RenderInsertion, RenderOperationRole, RenderResolutionErrorCode, RendererResultReceipt,
    SnapshotArtifact, SnapshotArtifactReceipt, SnapshotErrorCode, SnapshotKind, SnapshotLimits,
};

use crate::{
    contain_panic, ClickBuffer, ClickCommandHandle, ClickResult, ClickStr, ClickValueHandle,
    CLICK_ERROR_INVALID_ARGUMENT, CLICK_ERROR_INVALID_STATE, CLICK_ERROR_LIMIT_EXCEEDED,
    CLICK_ERROR_NULL_ARGUMENT, CLICK_ERROR_SNAPSHOT, CLICK_OK,
};

pub const CLICK_PATH_POSIX: u32 = 1;
pub const CLICK_PATH_WINDOWS: u32 = 2;

pub const CLICK_OUTCOME_COMPLETED: u32 = 1;
pub const CLICK_OUTCOME_HELP: u32 = 2;
pub const CLICK_OUTCOME_VERSION: u32 = 3;
pub const CLICK_OUTCOME_EXPLICIT_EXIT: u32 = 4;
pub const CLICK_OUTCOME_ERROR: u32 = 5;

pub const CLICK_OUTPUT_STDOUT: u32 = 1;
pub const CLICK_OUTPUT_STDERR: u32 = 2;

pub const CLICK_OUTPUT_ORIGIN_CLICK: u32 = 1;
pub const CLICK_OUTPUT_ORIGIN_COMMAND_CALLBACK: u32 = 2;
pub const CLICK_OUTPUT_ORIGIN_INTERACTIVE_ECHO: u32 = 3;
pub const CLICK_OUTPUT_ORIGIN_EXTERNAL_RENDERER: u32 = 4;

pub const CLICK_INVOCATION_MAX_ARGV_ITEMS: u64 = 65_536;
pub const CLICK_INVOCATION_MAX_ARGV_BYTES: u64 = 16 * 1024 * 1024;
pub const CLICK_INVOCATION_MAX_ARG_BYTES: u64 = CLICK_INVOCATION_MAX_ARGV_BYTES;
pub const CLICK_INVOCATION_MAX_ENVIRONMENT_ENTRIES: u64 = 65_536;
pub const CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES: u64 = 64 * 1024 * 1024;
pub const CLICK_INVOCATION_MAX_ENVIRONMENT_KEY_BYTES: u64 = 64 * 1024;
pub const CLICK_INVOCATION_MAX_ENVIRONMENT_VALUE_BYTES: u64 = 1024 * 1024;
pub const CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES: u64 = 64 * 1024;
pub const CLICK_INVOCATION_MAX_LOGICAL_CWD_BYTES: u64 = 1024 * 1024;
pub const CLICK_INVOCATION_MAX_COPIED_BYTES: u64 = CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES
    + CLICK_INVOCATION_MAX_LOGICAL_CWD_BYTES
    + CLICK_INVOCATION_MAX_ARGV_BYTES
    + CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES;
pub const CLICK_INVOCATION_MAX_OUTPUT_EVENTS: u64 = 4_194_304;
pub const CLICK_INVOCATION_MAX_OUTPUT_BYTES: u64 = 256 * 1024 * 1024;

pub const CLICK_RENDER_ROLE_COMMAND_HELP: u16 = 1;
pub const CLICK_RENDER_ROLE_GROUP_HELP: u16 = 2;
pub const CLICK_RENDER_ROLE_COLLECTION_HELP: u16 = 3;
pub const CLICK_RENDER_ROLE_STRUCTURED_ERROR: u16 = 4;

pub const CLICK_SNAPSHOT_KIND_COMMAND: u16 = 1;
pub const CLICK_SNAPSHOT_KIND_CONTEXT: u16 = 2;
pub const CLICK_SNAPSHOT_KIND_ERROR: u16 = 3;
pub const CLICK_SNAPSHOT_KIND_HELP_BUNDLE: u16 = 4;
pub const CLICK_SNAPSHOT_KIND_ERROR_BUNDLE: u16 = 5;

pub const CLICK_RENDER_CHANNEL_STDOUT: u16 = 1;
pub const CLICK_RENDER_CHANNEL_STDERR: u16 = 2;

pub const CLICK_RENDER_RESOLUTION_NO_SUCH_SLOT: u32 = 1;
pub const CLICK_RENDER_RESOLUTION_ARTIFACT_ALREADY_INSTALLED: u32 = 2;
pub const CLICK_RENDER_RESOLUTION_RECEIPT_MISMATCH: u32 = 3;
pub const CLICK_RENDER_RESOLUTION_INVALID_ARTIFACT: u32 = 4;
pub const CLICK_RENDER_RESOLUTION_RENDERER_RECEIPT_MISMATCH: u32 = 5;
pub const CLICK_RENDER_RESOLUTION_OUTPUT_LIMIT_EXCEEDED: u32 = 6;
pub const CLICK_RENDER_RESOLUTION_DUPLICATE: u32 = 7;

pub const CLICK_RENDERER_RECEIPT_INPUT_VERSION: u32 = 1;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ClickEnvironmentInput {
    pub key: ClickStr,
    pub value: ClickStr,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClickInvocationInput {
    pub program_name: ClickStr,
    pub argv: *const ClickStr,
    pub argv_len: u64,
    pub environment: *const ClickEnvironmentInput,
    pub environment_len: u64,
    pub logical_cwd: ClickStr,
    pub path_flavor: u32,
    pub reserved: u32,
    pub output_events: u64,
    pub output_bytes: u64,
}

impl Default for ClickInvocationInput {
    fn default() -> Self {
        Self {
            program_name: ClickStr::default(),
            argv: ptr::null(),
            argv_len: 0,
            environment: ptr::null(),
            environment_len: 0,
            logical_cwd: ClickStr::default(),
            path_flavor: 0,
            reserved: 0,
            output_events: 0,
            output_bytes: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Default)]
pub struct ClickOutputEvent {
    pub sequence: u64,
    pub stream: u32,
    pub origin: u32,
    pub flush_after: u8,
    pub reserved: [u8; 7],
    pub delivered_prefix_bytes: u64,
    pub bytes: ClickBuffer,
}

/// Exact result-local renderer insertion point.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClickRenderInsertion {
    pub slot_id: u64,
    pub event_sequence: u64,
    pub channel: u16,
    pub reserved: [u8; 6],
}

/// Copied pointer-free Click artifact receipt.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClickSnapshotArtifactReceipt {
    pub render_request_id: u64,
    pub required_operation_role: u16,
    pub snapshot_kind: u16,
    pub schema_major: u16,
    pub schema_minor: u16,
    pub feature_flags: u32,
    pub artifact_length: u64,
    pub artifact_sha256: [u8; 32],
    pub graph_fingerprint: [u8; 32],
    pub reserved: [u64; 2],
}

/// One owned bundle plus the exact receipt and insertion it represents.
#[repr(C)]
#[derive(Debug, Default)]
pub struct ClickRenderArtifact {
    pub bytes: ClickBuffer,
    pub receipt: ClickSnapshotArtifactReceipt,
    pub insertion: ClickRenderInsertion,
}

/// Copied renderer proof supplied when resolving one result-owned slot.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClickRendererReceiptInput {
    pub struct_size: u32,
    pub struct_version: u32,
    pub render_request_id: u64,
    pub operation_role: u16,
    pub reserved0: [u8; 6],
    pub input_artifact_sha256: [u8; 32],
    pub output_byte_length: u64,
    pub reserved: [u64; 2],
}

impl Default for ClickRendererReceiptInput {
    fn default() -> Self {
        Self {
            struct_size: std::mem::size_of::<Self>() as u32,
            struct_version: CLICK_RENDERER_RECEIPT_INPUT_VERSION,
            render_request_id: 0,
            operation_role: 0,
            reserved0: [0; 6],
            input_artifact_sha256: [0; 32],
            output_byte_length: 0,
            reserved: [0; 2],
        }
    }
}

/// Optional unresolved slot descriptor. `present` is exact 0/1.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClickRenderSlot {
    pub present: u8,
    pub reserved0: [u8; 7],
    pub slot_id: u64,
    pub render_request_id: u64,
    pub event_sequence: u64,
    pub channel: u16,
    pub reserved: [u8; 6],
}

/// Layout metadata for renderer-slot wire structures.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClickRenderAbiLayout {
    pub struct_size: u32,
    pub struct_align: u32,
    pub insertion_size: u32,
    pub insertion_align: u32,
    pub artifact_receipt_size: u32,
    pub artifact_receipt_align: u32,
    pub render_artifact_size: u32,
    pub render_artifact_align: u32,
    pub renderer_receipt_input_size: u32,
    pub renderer_receipt_input_align: u32,
    pub render_slot_size: u32,
    pub render_slot_align: u32,
}

pub struct ClickInvocationResultHandle {
    command: Arc<dyn click::CommandLike>,
    result: InvocationResult,
    params: Option<click::ClickValue>,
}

unsafe fn copy_array<T: Copy>(
    data: *const T,
    len: u64,
    maximum: u64,
) -> Result<Vec<T>, ClickResult> {
    if data.is_null() {
        return if len == 0 {
            Ok(Vec::new())
        } else {
            Err(CLICK_ERROR_NULL_ARGUMENT)
        };
    }
    if len > maximum || len > isize::MAX as u64 {
        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
    }
    let len = usize::try_from(len).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?;
    let bytes = len
        .checked_mul(std::mem::size_of::<T>())
        .ok_or(CLICK_ERROR_LIMIT_EXCEEDED)?;
    if bytes > isize::MAX as usize {
        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
    }
    // SAFETY: The caller promises a readable typed array for this call. Count
    // and byte extent were bounded before constructing the slice.
    Ok(unsafe { std::slice::from_raw_parts(data, len) }.to_vec())
}

fn checked_view_len(view: ClickStr, maximum: u64) -> Result<u64, ClickResult> {
    if view.data.is_null() && view.len != 0 {
        return Err(CLICK_ERROR_NULL_ARGUMENT);
    }
    if view.len > maximum
        || view.len > crate::CLICK_MAX_BORROWED_BYTES
        || view.len > isize::MAX as u64
    {
        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
    }
    Ok(view.len)
}

fn checked_sum(lengths: impl IntoIterator<Item = u64>, maximum: u64) -> Result<u64, ClickResult> {
    let mut total = 0_u64;
    for length in lengths {
        total = total
            .checked_add(length)
            .ok_or(CLICK_ERROR_LIMIT_EXCEEDED)?;
        if total > maximum {
            return Err(CLICK_ERROR_LIMIT_EXCEEDED);
        }
    }
    Ok(total)
}

struct PreflightRequest {
    flavor: PathFlavor,
    argv_views: Vec<ClickStr>,
    environment_views: Vec<ClickEnvironmentInput>,
}

unsafe fn preflight_request(input: ClickInvocationInput) -> Result<PreflightRequest, ClickResult> {
    if input.reserved != 0 {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    if input.output_events > CLICK_INVOCATION_MAX_OUTPUT_EVENTS
        || input.output_bytes > CLICK_INVOCATION_MAX_OUTPUT_BYTES
    {
        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
    }
    let flavor = match input.path_flavor {
        CLICK_PATH_POSIX => PathFlavor::Posix,
        CLICK_PATH_WINDOWS => PathFlavor::Windows,
        _ => return Err(CLICK_ERROR_INVALID_ARGUMENT),
    };
    // SAFETY: The argv array is borrowed for this call and bounded here.
    let argv_views =
        unsafe { copy_array(input.argv, input.argv_len, CLICK_INVOCATION_MAX_ARGV_ITEMS)? };
    // SAFETY: The environment array is borrowed for this call and bounded.
    let environment_views = unsafe {
        copy_array(
            input.environment,
            input.environment_len,
            CLICK_INVOCATION_MAX_ENVIRONMENT_ENTRIES,
        )?
    };

    let program_bytes =
        checked_view_len(input.program_name, CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES)?;
    let cwd_bytes = checked_view_len(input.logical_cwd, CLICK_INVOCATION_MAX_LOGICAL_CWD_BYTES)?;
    let argv_bytes = checked_sum(
        argv_views
            .iter()
            .copied()
            .map(|view| checked_view_len(view, CLICK_INVOCATION_MAX_ARG_BYTES))
            .collect::<Result<Vec<_>, _>>()?,
        CLICK_INVOCATION_MAX_ARGV_BYTES,
    )?;
    let environment_lengths = environment_views
        .iter()
        .copied()
        .flat_map(|entry| {
            [
                checked_view_len(entry.key, CLICK_INVOCATION_MAX_ENVIRONMENT_KEY_BYTES),
                checked_view_len(entry.value, CLICK_INVOCATION_MAX_ENVIRONMENT_VALUE_BYTES),
            ]
        })
        .collect::<Result<Vec<_>, _>>()?;
    let environment_bytes =
        checked_sum(environment_lengths, CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES)?;
    checked_sum(
        [program_bytes, cwd_bytes, argv_bytes, environment_bytes],
        CLICK_INVOCATION_MAX_COPIED_BYTES,
    )?;

    Ok(PreflightRequest {
        flavor,
        argv_views,
        environment_views,
    })
}

unsafe fn decode_request(input: ClickInvocationInput) -> Result<InvocationRequest, ClickResult> {
    // SAFETY: The request descriptors are borrowed for this synchronous call.
    let preflight = unsafe { preflight_request(input)? };

    // SAFETY: Each descriptor view is borrowed for this call and all lengths
    // were preflighted before any nested payload allocation.
    let program_name = unsafe { crate::copy_str(input.program_name)? };
    let mut argv = Vec::with_capacity(preflight.argv_views.len());
    for value in preflight.argv_views {
        // SAFETY: Each nested view follows the request's borrowed lifetime.
        argv.push(unsafe { crate::copy_str(value)? });
    }
    let mut environment_pairs = Vec::with_capacity(preflight.environment_views.len());
    for value in preflight.environment_views {
        // SAFETY: Each nested view follows the request's borrowed lifetime.
        let key = unsafe { crate::copy_str(value.key)? };
        let entry = unsafe { crate::copy_str(value.value)? };
        environment_pairs.push((key, entry));
    }
    let environment = ClickEnvironment::from_pairs(environment_pairs)
        .map_err(|_| CLICK_ERROR_INVALID_ARGUMENT)?;
    // SAFETY: The cwd view is borrowed for this call.
    let cwd = unsafe { crate::copy_str(input.logical_cwd)? };
    let cwd = LogicalCwd::new(cwd, preflight.flavor).map_err(|_| CLICK_ERROR_INVALID_ARGUMENT)?;
    let limits = InvocationLimits {
        output_events: input.output_events,
        output_bytes: input.output_bytes,
        ..InvocationLimits::default()
    };
    Ok(InvocationRequest::new(program_name, argv)
        .environment(environment)
        .logical_cwd(cwd, preflight.flavor)
        .limits(limits))
}

#[no_mangle]
/// Invokes one immutable graph with copied, closed process-independent inputs.
///
/// # Safety
///
/// `command` must be live. Every request pointer/view is borrowed for this
/// call. `out_result` must point to a null owner slot. Request bytes are fully
/// copied before the result owner is published, so they may overlap that slot.
pub unsafe extern "C" fn click_command_invoke(
    command: *const ClickCommandHandle,
    input: ClickInvocationInput,
    out_result: *mut *mut ClickInvocationResultHandle,
) -> ClickResult {
    if command.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: This forwards the public result owner-slot contract.
    if let Err(error) = unsafe { crate::require_null_output(out_result) } {
        return error;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    // Retain the immutable graph before inspecting any request bytes. Once
    // this clone exists, the caller may release its public command owner from
    // another thread without invalidating an active callback or result.
    // SAFETY: The caller promises a live command owner on entry.
    let retained_command = Arc::clone(unsafe { &(*command).command });
    // SAFETY: Request pointers/views are borrowed for this synchronous call.
    let request = match unsafe { decode_request(input) } {
        Ok(request) => request,
        Err(error) => return error,
    };
    contain_panic(|| {
        crate::clear_last_invoked_params();
        let result = invoke_structured(retained_command.as_ref(), request);
        let params = crate::take_last_invoked_params();
        let owner = Box::into_raw(Box::new(ClickInvocationResultHandle {
            command: retained_command,
            result,
            params,
        }));
        // SAFETY: The caller supplied a validated null owner slot.
        unsafe { out_result.write(owner) };
        CLICK_OK
    })
}

fn outcome_tag(outcome: &InvocationOutcome) -> u32 {
    match outcome {
        InvocationOutcome::Completed(_) => CLICK_OUTCOME_COMPLETED,
        InvocationOutcome::HelpRequested { .. } => CLICK_OUTCOME_HELP,
        InvocationOutcome::ExplicitExit { .. } => CLICK_OUTCOME_EXPLICIT_EXIT,
        InvocationOutcome::Error { .. } => CLICK_OUTCOME_ERROR,
    }
}

#[no_mangle]
/// Returns the stable nonzero identity of this owned invocation result.
///
/// # Safety
///
/// `result` must be live; `out_invocation_id` must be writable when non-null.
pub unsafe extern "C" fn click_invocation_result_id(
    result: *const ClickInvocationResultHandle,
    out_invocation_id: *mut u64,
) -> ClickResult {
    if out_invocation_id.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable scalar output storage.
    unsafe { out_invocation_id.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if result.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live result owner.
        let value = unsafe { (*result).result.invocation_id().get() };
        // SAFETY: The caller supplied writable scalar output storage.
        unsafe { out_invocation_id.write(value) };
        CLICK_OK
    })
}

#[no_mangle]
/// Returns one result's closed outcome tag.
///
/// # Safety
///
/// `result` must be live; `out_outcome` must be writable when non-null.
pub unsafe extern "C" fn click_invocation_result_outcome(
    result: *const ClickInvocationResultHandle,
    out_outcome: *mut u32,
) -> ClickResult {
    if out_outcome.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable scalar output storage.
    unsafe { out_outcome.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if result.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live result owner.
        let value = outcome_tag(unsafe { (*result).result.outcome() });
        // SAFETY: The caller supplied writable scalar output storage.
        unsafe { out_outcome.write(value) };
        CLICK_OK
    })
}

#[no_mangle]
/// Returns the process-independent exit code.
///
/// # Safety
///
/// `result` must be live; `out_exit_code` must be writable when non-null.
pub unsafe extern "C" fn click_invocation_result_exit_code(
    result: *const ClickInvocationResultHandle,
    out_exit_code: *mut i32,
) -> ClickResult {
    if out_exit_code.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable scalar output storage.
    unsafe { out_exit_code.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if result.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live result owner.
        let value = unsafe { (*result).result.exit_code() };
        // SAFETY: The caller supplied writable scalar output storage.
        unsafe { out_exit_code.write(value) };
        CLICK_OK
    })
}

#[no_mangle]
/// Copies a completed callback/group result into a fresh value owner.
///
/// # Safety
///
/// `result` must be live; `out_value` must point to a null owner slot.
pub unsafe extern "C" fn click_invocation_result_copy_value(
    result: *const ClickInvocationResultHandle,
    out_value: *mut *mut ClickValueHandle,
) -> ClickResult {
    if result.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: This forwards the public value owner-slot contract.
    if let Err(error) = unsafe { crate::require_null_output(out_value) } {
        return error;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live result owner.
        let InvocationOutcome::Completed(value) = (unsafe { (*result).result.outcome() }) else {
            return CLICK_ERROR_INVALID_STATE;
        };
        let owner = ClickValueHandle::from_native(value.clone());
        // SAFETY: The caller supplied the validated null owner slot.
        unsafe { out_value.write(owner) };
        CLICK_OK
    })
}

#[no_mangle]
/// Copies the parsed callback parameters map captured during invocation into a
/// fresh value owner.
///
/// Keys are parameter names sorted in ascending lexicographic order. Returns
/// `CLICK_ERROR_INVALID_STATE` when no callback executed for this invocation
/// (for example, help output or a parse error).
///
/// # Safety
///
/// `result` must be live; `out_params` must point to a null owner slot.
pub unsafe extern "C" fn click_invocation_result_copy_params(
    result: *const ClickInvocationResultHandle,
    out_params: *mut *mut ClickValueHandle,
) -> ClickResult {
    if result.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: This forwards the public value owner-slot contract.
    if let Err(error) = unsafe { crate::require_null_output(out_params) } {
        return error;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live result owner.
        let Some(params) = (unsafe { (*result).params.as_ref() }) else {
            return CLICK_ERROR_INVALID_STATE;
        };
        let owner = ClickValueHandle::from_native(params.clone());
        // SAFETY: The caller supplied the validated null owner slot.
        unsafe { out_params.write(owner) };
        CLICK_OK
    })
}

#[no_mangle]
/// Returns the authoritative committed output-event count.
///
/// # Safety
///
/// `result` must be live; `out_count` must be writable when non-null.
pub unsafe extern "C" fn click_invocation_result_event_count(
    result: *const ClickInvocationResultHandle,
    out_count: *mut u64,
) -> ClickResult {
    if out_count.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable scalar output storage.
    unsafe { out_count.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if result.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live result owner.
        let count = unsafe { (*result).result.events().len() as u64 };
        // SAFETY: The caller supplied writable scalar output storage.
        unsafe { out_count.write(count) };
        CLICK_OK
    })
}

fn output_stream(value: OutputStream) -> u32 {
    match value {
        OutputStream::Stdout => CLICK_OUTPUT_STDOUT,
        OutputStream::Stderr => CLICK_OUTPUT_STDERR,
    }
}

fn output_origin(value: OutputOrigin) -> u32 {
    match value {
        OutputOrigin::Click => CLICK_OUTPUT_ORIGIN_CLICK,
        OutputOrigin::CommandCallback => CLICK_OUTPUT_ORIGIN_COMMAND_CALLBACK,
        OutputOrigin::InteractiveEcho => CLICK_OUTPUT_ORIGIN_INTERACTIVE_ECHO,
        OutputOrigin::ExternalRenderer => CLICK_OUTPUT_ORIGIN_EXTERNAL_RENDERER,
    }
}

fn event_is_neutral(event: &ClickOutputEvent) -> bool {
    event.sequence == 0
        && event.stream == 0
        && event.origin == 0
        && event.flush_after == 0
        && event.reserved == [0; 7]
        && event.delivered_prefix_bytes == 0
        && event.bytes.data.is_null()
        && event.bytes.len == 0
}

#[no_mangle]
/// Copies one authoritative output event and its bytes.
///
/// # Safety
///
/// `result` must be live. `out_event` must point to a fully neutral event.
pub unsafe extern "C" fn click_invocation_result_event(
    result: *const ClickInvocationResultHandle,
    index: u64,
    out_event: *mut ClickOutputEvent,
) -> ClickResult {
    if out_event.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller promises initialized readable output storage.
    if !unsafe { event_is_neutral(&*out_event) } {
        return CLICK_ERROR_INVALID_STATE;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if result.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        let Ok(index) = usize::try_from(index) else {
            return CLICK_ERROR_LIMIT_EXCEEDED;
        };
        // SAFETY: The caller promises a live result owner.
        let Some(event) = (unsafe { (*result).result.events().get(index) }) else {
            return CLICK_ERROR_INVALID_ARGUMENT;
        };
        let output = ClickOutputEvent {
            sequence: event.sequence(),
            stream: output_stream(event.stream()),
            origin: output_origin(event.origin()),
            flush_after: u8::from(event.flush_after()),
            reserved: [0; 7],
            delivered_prefix_bytes: event.delivered_prefix_bytes(),
            bytes: ClickBuffer::from_vec(event.bytes().to_vec()),
        };
        // SAFETY: The caller supplied a validated neutral output event.
        unsafe { out_event.write(output) };
        CLICK_OK
    })
}

unsafe fn copy_result_bytes(
    result: *const ClickInvocationResultHandle,
    output: *mut ClickBuffer,
    select: for<'a> fn(
        &'a InvocationResult,
    ) -> Result<&'a [u8], click::invocation::UnresolvedRenderSlots>,
) -> ClickResult {
    if output.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller promises initialized readable output storage.
    if unsafe { !(*output).data.is_null() || (*output).len != 0 } {
        return CLICK_ERROR_INVALID_STATE;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if result.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live result owner.
        let bytes = match select(unsafe { &(*result).result }) {
            Ok(bytes) => bytes.to_vec(),
            Err(_) => return CLICK_ERROR_INVALID_STATE,
        };
        // SAFETY: The caller supplied a validated neutral output buffer.
        unsafe { output.write(ClickBuffer::from_vec(bytes)) };
        CLICK_OK
    })
}

#[no_mangle]
/// Copies derived stdout bytes into a fresh Click buffer. Returns
/// `CLICK_ERROR_INVALID_STATE` while a renderer slot is unresolved.
///
/// # Safety
///
/// `result` must be live and `output` must point to a neutral buffer.
pub unsafe extern "C" fn click_invocation_result_copy_stdout(
    result: *const ClickInvocationResultHandle,
    output: *mut ClickBuffer,
) -> ClickResult {
    // SAFETY: This forwards the public result/buffer contract.
    unsafe { copy_result_bytes(result, output, InvocationResult::stdout) }
}

#[no_mangle]
/// Copies derived stderr bytes into a fresh Click buffer. Returns
/// `CLICK_ERROR_INVALID_STATE` while a renderer slot is unresolved.
///
/// # Safety
///
/// `result` must be live and `output` must point to a neutral buffer.
pub unsafe extern "C" fn click_invocation_result_copy_stderr(
    result: *const ClickInvocationResultHandle,
    output: *mut ClickBuffer,
) -> ClickResult {
    // SAFETY: This forwards the public result/buffer contract.
    unsafe { copy_result_bytes(result, output, InvocationResult::stderr) }
}

#[no_mangle]
/// Copies derived interleaved bytes into a fresh Click buffer. Returns
/// `CLICK_ERROR_INVALID_STATE` while a renderer slot is unresolved.
///
/// # Safety
///
/// `result` must be live and `output` must point to a neutral buffer.
pub unsafe extern "C" fn click_invocation_result_copy_combined(
    result: *const ClickInvocationResultHandle,
    output: *mut ClickBuffer,
) -> ClickResult {
    // SAFETY: This forwards the public result/buffer contract.
    unsafe { copy_result_bytes(result, output, InvocationResult::combined) }
}

fn wire_render_role(role: RenderOperationRole) -> u16 {
    role as u16
}

fn decode_render_role(role: u16) -> Option<RenderOperationRole> {
    match role {
        CLICK_RENDER_ROLE_COMMAND_HELP => Some(RenderOperationRole::CommandHelp),
        CLICK_RENDER_ROLE_GROUP_HELP => Some(RenderOperationRole::GroupHelp),
        CLICK_RENDER_ROLE_COLLECTION_HELP => Some(RenderOperationRole::CollectionHelp),
        CLICK_RENDER_ROLE_STRUCTURED_ERROR => Some(RenderOperationRole::StructuredError),
        _ => None,
    }
}

fn wire_snapshot_kind(kind: SnapshotKind) -> u16 {
    kind as u16
}

fn decode_snapshot_kind(kind: u16) -> Option<SnapshotKind> {
    match kind {
        CLICK_SNAPSHOT_KIND_COMMAND => Some(SnapshotKind::Command),
        CLICK_SNAPSHOT_KIND_CONTEXT => Some(SnapshotKind::Context),
        CLICK_SNAPSHOT_KIND_ERROR => Some(SnapshotKind::Error),
        CLICK_SNAPSHOT_KIND_HELP_BUNDLE => Some(SnapshotKind::HelpBundle),
        CLICK_SNAPSHOT_KIND_ERROR_BUNDLE => Some(SnapshotKind::ErrorBundle),
        _ => None,
    }
}

fn wire_render_channel(channel: RenderChannel) -> u16 {
    channel as u16
}

fn decode_render_channel(channel: u16) -> Option<RenderChannel> {
    match channel {
        CLICK_RENDER_CHANNEL_STDOUT => Some(RenderChannel::Stdout),
        CLICK_RENDER_CHANNEL_STDERR => Some(RenderChannel::Stderr),
        _ => None,
    }
}

fn wire_artifact_receipt(receipt: &SnapshotArtifactReceipt) -> ClickSnapshotArtifactReceipt {
    ClickSnapshotArtifactReceipt {
        render_request_id: receipt.render_request_id,
        required_operation_role: wire_render_role(receipt.required_operation_role),
        snapshot_kind: wire_snapshot_kind(receipt.snapshot_kind),
        schema_major: receipt.schema_major,
        schema_minor: receipt.schema_minor,
        feature_flags: receipt.feature_flags,
        artifact_length: receipt.artifact_length,
        artifact_sha256: receipt.artifact_sha256,
        graph_fingerprint: receipt.graph_fingerprint,
        reserved: [0; 2],
    }
}

fn decode_artifact_receipt(
    receipt: ClickSnapshotArtifactReceipt,
) -> Result<SnapshotArtifactReceipt, ClickResult> {
    if receipt.reserved != [0; 2] {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    Ok(SnapshotArtifactReceipt {
        render_request_id: receipt.render_request_id,
        required_operation_role: decode_render_role(receipt.required_operation_role)
            .ok_or(CLICK_ERROR_INVALID_ARGUMENT)?,
        snapshot_kind: decode_snapshot_kind(receipt.snapshot_kind)
            .ok_or(CLICK_ERROR_INVALID_ARGUMENT)?,
        schema_major: receipt.schema_major,
        schema_minor: receipt.schema_minor,
        feature_flags: receipt.feature_flags,
        artifact_length: receipt.artifact_length,
        artifact_sha256: receipt.artifact_sha256,
        graph_fingerprint: receipt.graph_fingerprint,
    })
}

fn wire_insertion(insertion: RenderInsertion) -> ClickRenderInsertion {
    ClickRenderInsertion {
        slot_id: insertion.slot_id,
        event_sequence: insertion.event_sequence,
        channel: wire_render_channel(insertion.channel),
        reserved: [0; 6],
    }
}

fn decode_insertion(input: ClickRenderInsertion) -> Result<RenderInsertion, ClickResult> {
    if input.reserved != [0; 6] {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    Ok(RenderInsertion {
        slot_id: input.slot_id,
        event_sequence: input.event_sequence,
        channel: decode_render_channel(input.channel).ok_or(CLICK_ERROR_INVALID_ARGUMENT)?,
    })
}

fn render_resolution_code(code: RenderResolutionErrorCode) -> u32 {
    code as u32
}

/// Returns fixed-width renderer-slot ABI layouts.
///
/// # Safety
///
/// `out_layout` must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn click_render_abi_layout(
    out_layout: *mut ClickRenderAbiLayout,
) -> ClickResult {
    if out_layout.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable output storage.
    unsafe { out_layout.write(ClickRenderAbiLayout::default()) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    contain_panic(|| {
        let layout = ClickRenderAbiLayout {
            struct_size: std::mem::size_of::<ClickRenderAbiLayout>() as u32,
            struct_align: std::mem::align_of::<ClickRenderAbiLayout>() as u32,
            insertion_size: std::mem::size_of::<ClickRenderInsertion>() as u32,
            insertion_align: std::mem::align_of::<ClickRenderInsertion>() as u32,
            artifact_receipt_size: std::mem::size_of::<ClickSnapshotArtifactReceipt>() as u32,
            artifact_receipt_align: std::mem::align_of::<ClickSnapshotArtifactReceipt>() as u32,
            render_artifact_size: std::mem::size_of::<ClickRenderArtifact>() as u32,
            render_artifact_align: std::mem::align_of::<ClickRenderArtifact>() as u32,
            renderer_receipt_input_size: std::mem::size_of::<ClickRendererReceiptInput>() as u32,
            renderer_receipt_input_align: std::mem::align_of::<ClickRendererReceiptInput>() as u32,
            render_slot_size: std::mem::size_of::<ClickRenderSlot>() as u32,
            render_slot_align: std::mem::align_of::<ClickRenderSlot>() as u32,
        };
        // SAFETY: The caller supplied writable output storage.
        unsafe { out_layout.write(layout) };
        CLICK_OK
    })
}

/// Copies the optional unresolved render-slot identity.
///
/// # Safety
///
/// `result` must be live; `out_slot` must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn click_invocation_result_render_slot(
    result: *const ClickInvocationResultHandle,
    out_slot: *mut ClickRenderSlot,
) -> ClickResult {
    if out_slot.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable output storage.
    unsafe { out_slot.write(ClickRenderSlot::default()) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if result.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live result owner.
        let Some(slot) = (unsafe { (*result).result.render_slot() }) else {
            return CLICK_OK;
        };
        let output = ClickRenderSlot {
            present: 1,
            reserved0: [0; 7],
            slot_id: slot.slot_id(),
            render_request_id: slot.render_request_id(),
            event_sequence: slot.event_sequence(),
            channel: match slot.stream() {
                OutputStream::Stdout => CLICK_RENDER_CHANNEL_STDOUT,
                OutputStream::Stderr => CLICK_RENDER_CHANNEL_STDERR,
            },
            reserved: [0; 6],
        };
        // SAFETY: The caller supplied writable output storage.
        unsafe { out_slot.write(output) };
        CLICK_OK
    })
}

#[no_mangle]
/// Copies the canonical help/error artifact and exact receipts owned by this result.
///
/// # Safety
///
/// `result` must be live and uniquely accessed because successful production
/// installs the exact render receipt in it. `out_artifact` must point to a
/// completely neutral artifact owner.
pub unsafe extern "C" fn click_invocation_result_snapshot(
    result: *mut ClickInvocationResultHandle,
    out_artifact: *mut ClickRenderArtifact,
) -> ClickResult {
    if out_artifact.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller promises initialized readable output storage. A live
    // owner or nonzero metadata must be preserved rather than overwritten.
    let output_is_neutral = unsafe {
        (*out_artifact).bytes.data.is_null()
            && (*out_artifact).bytes.len == 0
            && (*out_artifact).receipt == ClickSnapshotArtifactReceipt::default()
            && (*out_artifact).insertion == ClickRenderInsertion::default()
    };
    if !output_is_neutral {
        return CLICK_ERROR_INVALID_STATE;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if result.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live unique result owner. Snapshot
        // production installs the exact artifact receipt and insertion point
        // into that result before bytes are copied out.
        let result = unsafe { &mut *result };
        if let Some((bytes, receipt, insertion)) = result.result.render_artifact() {
            let output = ClickRenderArtifact {
                bytes: ClickBuffer::from_vec(bytes.to_vec()),
                receipt: wire_artifact_receipt(receipt),
                insertion: wire_insertion(insertion),
            };
            // SAFETY: The caller supplied a validated neutral artifact owner.
            unsafe { out_artifact.write(output) };
            return CLICK_OK;
        }
        let artifact = match SnapshotArtifact::from_invocation(
            result.command.as_ref(),
            &mut result.result,
            SnapshotLimits::default(),
        ) {
            Ok(Some(artifact)) => artifact,
            Ok(None) => return CLICK_ERROR_INVALID_STATE,
            Err(error) if error.code() == SnapshotErrorCode::LimitExceeded => {
                return CLICK_ERROR_LIMIT_EXCEEDED;
            }
            Err(_) => {
                return CLICK_ERROR_SNAPSHOT;
            }
        };
        let output = ClickRenderArtifact {
            bytes: ClickBuffer::from_vec(artifact.artifact.as_bytes().to_vec()),
            receipt: wire_artifact_receipt(&artifact.receipt),
            insertion: wire_insertion(artifact.insertion),
        };
        // SAFETY: The caller supplied a validated neutral artifact owner.
        unsafe { out_artifact.write(output) };
        CLICK_OK
    })
}

/// Resolves one installed result-owned render slot atomically.
///
/// `out_error_code` receives a stable `CLICK_RENDER_RESOLUTION_*` code when
/// the returned receipt reports a core render-resolution failure.
///
/// # Safety
///
/// `result` must be live and uniquely accessed. `artifact` must point to the
/// live copied artifact receipt returned for this result. `rendered_bytes` is
/// copied before mutation. `out_error_code` must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn click_invocation_result_resolve_render_slot(
    result: *mut ClickInvocationResultHandle,
    artifact: *const ClickRenderArtifact,
    renderer_receipt: ClickRendererReceiptInput,
    rendered_bytes: crate::ClickBytesView,
    out_error_code: *mut u32,
) -> ClickResult {
    if out_error_code.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable scalar output storage.
    unsafe { out_error_code.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if result.is_null() || artifact.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        if renderer_receipt.struct_size != std::mem::size_of::<ClickRendererReceiptInput>() as u32
            || renderer_receipt.struct_version != CLICK_RENDERER_RECEIPT_INPUT_VERSION
            || renderer_receipt.reserved0 != [0; 6]
            || renderer_receipt.reserved != [0; 2]
        {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        // SAFETY: The caller promises a live borrowed artifact receipt.
        let artifact = unsafe { &*artifact };
        let insertion = match decode_insertion(artifact.insertion) {
            Ok(value) => value,
            Err(error) => return error,
        };
        let click_receipt = match decode_artifact_receipt(artifact.receipt) {
            Ok(value) => value,
            Err(error) => return error,
        };
        let operation_role = match decode_render_role(renderer_receipt.operation_role) {
            Some(value) => value,
            None => return CLICK_ERROR_INVALID_ARGUMENT,
        };
        // SAFETY: The caller supplies the bounded borrowed bytes for this call.
        let rendered = match unsafe { crate::copy_bytes(rendered_bytes) } {
            Ok(bytes) => bytes,
            Err(error) => return error,
        };
        let renderer_receipt = RendererResultReceipt {
            render_request_id: renderer_receipt.render_request_id,
            operation_role,
            input_artifact_sha256: renderer_receipt.input_artifact_sha256,
            output_byte_length: renderer_receipt.output_byte_length,
        };
        // SAFETY: The caller promises unique result access for the mutation.
        match unsafe { &mut (*result).result }.resolve_render_slot(
            insertion,
            &click_receipt,
            &renderer_receipt,
            rendered,
        ) {
            Ok(()) => CLICK_OK,
            Err(error) => {
                let code = render_resolution_code(error.code());
                // SAFETY: The caller supplied writable scalar output storage.
                unsafe { out_error_code.write(code) };
                match error.code() {
                    RenderResolutionErrorCode::OutputLimitExceeded => CLICK_ERROR_LIMIT_EXCEEDED,
                    RenderResolutionErrorCode::NoSuchSlot
                    | RenderResolutionErrorCode::ArtifactAlreadyInstalled
                    | RenderResolutionErrorCode::DuplicateResolution => CLICK_ERROR_INVALID_STATE,
                    RenderResolutionErrorCode::ReceiptMismatch
                    | RenderResolutionErrorCode::InvalidArtifact
                    | RenderResolutionErrorCode::RendererReceiptMismatch => {
                        CLICK_ERROR_INVALID_ARGUMENT
                    }
                }
            }
        }
    })
}

/// Releases one Click-owned render artifact and restores its complete neutral value.
///
/// # Safety
///
/// `artifact` must be null or point to a neutral value or one unique live owner
/// returned by this exact library. Aliased copies must not both be destroyed.
#[no_mangle]
pub unsafe extern "C" fn click_render_artifact_destroy(artifact: *mut ClickRenderArtifact) {
    if crate::callback_entry_is_reentrant() || artifact.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: The caller promises one writable neutral-or-owned artifact.
        let mut owned = unsafe { artifact.replace(ClickRenderArtifact::default()) };
        // SAFETY: Bytes are neutral or one owner from this family.
        unsafe { crate::click_buffer_free(&mut owned.bytes) };
    }));
}

#[no_mangle]
/// Frees event bytes and restores the complete neutral event value.
///
/// # Safety
///
/// `event` must be null or point to a neutral event or one returned by this
/// library. Aliased copies must not both be destroyed.
pub unsafe extern "C" fn click_output_event_destroy(event: *mut ClickOutputEvent) {
    if crate::callback_entry_is_reentrant() {
        return;
    }
    if event.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: The caller promises a writable event owner.
        let mut owned = unsafe { event.replace(ClickOutputEvent::default()) };
        // SAFETY: Event bytes are neutral or one owner produced by this family.
        unsafe { crate::click_buffer_free(&mut owned.bytes) };
    }));
}

#[no_mangle]
/// Consumes and nulls one invocation-result owner slot.
///
/// # Safety
///
/// `result` must be null or a writable owner slot containing null or one live
/// result returned by `click_command_invoke`.
pub unsafe extern "C" fn click_invocation_result_destroy(
    result: *mut *mut ClickInvocationResultHandle,
) {
    if crate::callback_entry_is_reentrant() {
        return;
    }
    if result.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: The caller promises one writable owner slot.
        let owned = unsafe { result.replace(ptr::null_mut()) };
        if !owned.is_null() {
            // SAFETY: This is one unique result owner from this library.
            unsafe { drop(Box::from_raw(owned)) };
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        click_command_builder_add_argument, click_command_builder_finish,
        click_command_builder_new, click_command_destroy, ClickArgumentInput, ClickOptionalStr,
    };

    fn view(value: &str) -> ClickStr {
        ClickStr {
            data: value.as_ptr(),
            len: value.len() as u64,
        }
    }

    fn input(argv: &[ClickStr]) -> ClickInvocationInput {
        ClickInvocationInput {
            program_name: view("greet"),
            argv: argv.as_ptr(),
            argv_len: argv.len() as u64,
            environment: ptr::null(),
            environment_len: 0,
            logical_cwd: view("/workspace"),
            path_flavor: CLICK_PATH_POSIX,
            reserved: 0,
            output_events: 32,
            output_bytes: 4096,
        }
    }

    unsafe fn command_without_parameters() -> *mut ClickCommandHandle {
        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("greet"), &mut builder) },
            CLICK_OK
        );
        let mut command = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut builder, &mut command) },
            CLICK_OK
        );
        command
    }

    fn unchecked_view(len: u64) -> ClickStr {
        ClickStr {
            data: ptr::dangling(),
            len,
        }
    }

    #[test]
    fn invocation_hard_ceiling_constants_match_the_host_contract() {
        assert_eq!(CLICK_INVOCATION_MAX_ARGV_ITEMS, 65_536);
        assert_eq!(CLICK_INVOCATION_MAX_ARGV_BYTES, 16 * 1024 * 1024);
        assert_eq!(
            CLICK_INVOCATION_MAX_ARG_BYTES,
            CLICK_INVOCATION_MAX_ARGV_BYTES
        );
        assert_eq!(CLICK_INVOCATION_MAX_ENVIRONMENT_ENTRIES, 65_536);
        assert_eq!(CLICK_INVOCATION_MAX_ENVIRONMENT_KEY_BYTES, 64 * 1024);
        assert_eq!(CLICK_INVOCATION_MAX_ENVIRONMENT_VALUE_BYTES, 1024 * 1024);
        assert_eq!(CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES, 64 * 1024 * 1024);
        assert_eq!(CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES, 64 * 1024);
        assert_eq!(CLICK_INVOCATION_MAX_LOGICAL_CWD_BYTES, 1024 * 1024);
        assert_eq!(CLICK_INVOCATION_MAX_OUTPUT_EVENTS, 4_194_304);
        assert_eq!(CLICK_INVOCATION_MAX_OUTPUT_BYTES, 256 * 1024 * 1024);
        assert_eq!(
            CLICK_INVOCATION_MAX_COPIED_BYTES,
            CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES
                + CLICK_INVOCATION_MAX_LOGICAL_CWD_BYTES
                + CLICK_INVOCATION_MAX_ARGV_BYTES
                + CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES
        );
    }

    #[test]
    fn request_preflight_accepts_exact_hard_ceilings() {
        for maximum in [
            CLICK_INVOCATION_MAX_ARG_BYTES,
            CLICK_INVOCATION_MAX_ENVIRONMENT_KEY_BYTES,
            CLICK_INVOCATION_MAX_ENVIRONMENT_VALUE_BYTES,
            CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES,
            CLICK_INVOCATION_MAX_LOGICAL_CWD_BYTES,
        ] {
            assert_eq!(
                checked_view_len(unchecked_view(maximum), maximum),
                Ok(maximum)
            );
        }
        assert_eq!(
            checked_sum(
                [CLICK_INVOCATION_MAX_ARGV_BYTES],
                CLICK_INVOCATION_MAX_ARGV_BYTES,
            ),
            Ok(CLICK_INVOCATION_MAX_ARGV_BYTES)
        );
        assert_eq!(
            checked_sum(
                [CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES],
                CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES,
            ),
            Ok(CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES)
        );

        let argv_count = vec![ClickStr::default(); CLICK_INVOCATION_MAX_ARGV_ITEMS as usize];
        assert_eq!(
            unsafe {
                copy_array(
                    argv_count.as_ptr(),
                    argv_count.len() as u64,
                    CLICK_INVOCATION_MAX_ARGV_ITEMS,
                )
            }
            .unwrap()
            .len(),
            CLICK_INVOCATION_MAX_ARGV_ITEMS as usize
        );
        let environment_count = vec![
            ClickEnvironmentInput::default();
            CLICK_INVOCATION_MAX_ENVIRONMENT_ENTRIES as usize
        ];
        assert_eq!(
            unsafe {
                copy_array(
                    environment_count.as_ptr(),
                    environment_count.len() as u64,
                    CLICK_INVOCATION_MAX_ENVIRONMENT_ENTRIES,
                )
            }
            .unwrap()
            .len(),
            CLICK_INVOCATION_MAX_ENVIRONMENT_ENTRIES as usize
        );

        let argv = [unchecked_view(CLICK_INVOCATION_MAX_ARGV_BYTES)];
        let environment = vec![
            ClickEnvironmentInput {
                key: unchecked_view(1),
                value: unchecked_view(1024 * 1024 - 1),
            };
            64
        ];
        let mut exact = input(&argv);
        exact.program_name = unchecked_view(CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES);
        exact.logical_cwd = unchecked_view(CLICK_INVOCATION_MAX_LOGICAL_CWD_BYTES);
        exact.environment = environment.as_ptr();
        exact.environment_len = environment.len() as u64;
        exact.output_events = CLICK_INVOCATION_MAX_OUTPUT_EVENTS;
        exact.output_bytes = CLICK_INVOCATION_MAX_OUTPUT_BYTES;

        assert!(unsafe { preflight_request(exact) }.is_ok());

        let mut zero = input(&[]);
        zero.output_events = 0;
        zero.output_bytes = 0;
        assert!(unsafe { preflight_request(zero) }.is_ok());
    }

    #[test]
    fn request_preflight_rejects_every_hard_ceiling_plus_one() {
        let mut result = ptr::null_mut();
        // SAFETY: Test helper creates a fresh live family owner.
        let mut command = unsafe { command_without_parameters() };

        let argv_count = ptr::NonNull::<ClickStr>::dangling().as_ptr();
        let environment_count = ptr::NonNull::<ClickEnvironmentInput>::dangling().as_ptr();
        let argv_total = [
            unchecked_view(CLICK_INVOCATION_MAX_ARGV_BYTES),
            unchecked_view(1),
        ];
        let environment_total = vec![
            ClickEnvironmentInput {
                key: ClickStr::default(),
                value: unchecked_view(CLICK_INVOCATION_MAX_ENVIRONMENT_VALUE_BYTES),
            };
            65
        ];

        let mut cases = Vec::new();

        let mut value = input(&[]);
        value.argv = argv_count;
        value.argv_len = CLICK_INVOCATION_MAX_ARGV_ITEMS + 1;
        cases.push(value);

        value = input(&argv_total);
        cases.push(value);

        value = input(&[]);
        value.environment = environment_count;
        value.environment_len = CLICK_INVOCATION_MAX_ENVIRONMENT_ENTRIES + 1;
        cases.push(value);

        let oversized_key = [ClickEnvironmentInput {
            key: unchecked_view(CLICK_INVOCATION_MAX_ENVIRONMENT_KEY_BYTES + 1),
            value: ClickStr::default(),
        }];
        value = input(&[]);
        value.environment = oversized_key.as_ptr();
        value.environment_len = 1;
        cases.push(value);

        let oversized_environment_value = [ClickEnvironmentInput {
            key: ClickStr::default(),
            value: unchecked_view(CLICK_INVOCATION_MAX_ENVIRONMENT_VALUE_BYTES + 1),
        }];
        value = input(&[]);
        value.environment = oversized_environment_value.as_ptr();
        value.environment_len = 1;
        cases.push(value);

        value = input(&[]);
        value.environment = environment_total.as_ptr();
        value.environment_len = environment_total.len() as u64;
        cases.push(value);

        value = input(&[]);
        value.program_name = unchecked_view(CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES + 1);
        cases.push(value);

        value = input(&[]);
        value.logical_cwd = unchecked_view(CLICK_INVOCATION_MAX_LOGICAL_CWD_BYTES + 1);
        cases.push(value);

        value = input(&[]);
        value.output_events = CLICK_INVOCATION_MAX_OUTPUT_EVENTS + 1;
        cases.push(value);

        value = input(&[]);
        value.output_bytes = CLICK_INVOCATION_MAX_OUTPUT_BYTES + 1;
        cases.push(value);

        for malformed in cases {
            assert_eq!(
                unsafe { click_command_invoke(command, malformed, &mut result) },
                CLICK_ERROR_LIMIT_EXCEEDED
            );
            assert!(result.is_null());
        }

        unsafe { click_command_destroy(&mut command) };
    }

    #[test]
    fn invokes_success_help_and_error_with_owned_snapshots() {
        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("greet"), &mut builder) },
            CLICK_OK
        );
        let argument = ClickArgumentInput {
            name: view("name"),
            help: ClickOptionalStr {
                present: 1,
                value: view("Name"),
                ..ClickOptionalStr::default()
            },
            required: 1,
            ..ClickArgumentInput::default()
        };
        assert_eq!(
            unsafe { click_command_builder_add_argument(builder, argument) },
            CLICK_OK
        );
        let mut command = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut builder, &mut command) },
            CLICK_OK
        );

        let success_argv = [view("Ada")];
        let mut success = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_invoke(command, input(&success_argv), &mut success) },
            CLICK_OK
        );
        let mut outcome = 0;
        assert_eq!(
            unsafe { click_invocation_result_outcome(success, &mut outcome) },
            CLICK_OK
        );
        assert_eq!(outcome, CLICK_OUTCOME_COMPLETED);
        let mut invocation_id = 0;
        assert_eq!(
            unsafe { click_invocation_result_id(success, &mut invocation_id) },
            CLICK_OK
        );
        assert_eq!(invocation_id, 1);
        let mut value = ptr::null_mut();
        assert_eq!(
            unsafe { click_invocation_result_copy_value(success, &mut value) },
            CLICK_OK
        );
        unsafe { crate::click_value_destroy(&mut value) };
        unsafe { click_invocation_result_destroy(&mut success) };

        for (argv, expected) in [
            (vec![view("--help")], CLICK_OUTCOME_HELP),
            (Vec::new(), CLICK_OUTCOME_ERROR),
        ] {
            let mut result = ptr::null_mut();
            assert_eq!(
                unsafe { click_command_invoke(command, input(&argv), &mut result) },
                CLICK_OK
            );
            assert_eq!(
                unsafe { click_invocation_result_outcome(result, &mut outcome) },
                CLICK_OK
            );
            assert_eq!(outcome, expected);
            let mut unresolved = ClickBuffer::default();
            assert_eq!(
                unsafe { click_invocation_result_copy_combined(result, &mut unresolved) },
                CLICK_ERROR_INVALID_STATE
            );
            assert!(unresolved.data.is_null());
            assert_eq!(unresolved.len, 0);
            let mut slot = ClickRenderSlot::default();
            assert_eq!(
                unsafe { click_invocation_result_render_slot(result, &mut slot) },
                CLICK_OK
            );
            assert_eq!(slot.present, 1);
            let mut snapshot = ClickRenderArtifact::default();
            assert_eq!(
                unsafe { click_invocation_result_snapshot(result, &mut snapshot) },
                CLICK_OK
            );
            assert!(snapshot.bytes.len > 40);
            let mut repeated = ClickRenderArtifact::default();
            assert_eq!(
                unsafe { click_invocation_result_snapshot(result, &mut repeated) },
                CLICK_OK
            );
            assert_eq!(snapshot.bytes.len, repeated.bytes.len);
            assert_eq!(snapshot.receipt, repeated.receipt);
            assert_eq!(snapshot.insertion, repeated.insertion);
            // SAFETY: Both buffers are live owners with readable byte ranges.
            let first = unsafe {
                std::slice::from_raw_parts(snapshot.bytes.data, snapshot.bytes.len as usize)
            };
            let second = unsafe {
                std::slice::from_raw_parts(repeated.bytes.data, repeated.bytes.len as usize)
            };
            assert_eq!(first, second);
            assert_eq!(snapshot.insertion.slot_id, slot.slot_id);
            assert_eq!(snapshot.receipt.artifact_length, snapshot.bytes.len);
            let rendered = b"rendered\n";
            let mut renderer_receipt = ClickRendererReceiptInput {
                render_request_id: snapshot.receipt.render_request_id,
                operation_role: snapshot.receipt.required_operation_role,
                input_artifact_sha256: snapshot.receipt.artifact_sha256,
                output_byte_length: rendered.len() as u64,
                ..ClickRendererReceiptInput::default()
            };
            let mut resolution_error = u32::MAX;
            assert_eq!(
                unsafe {
                    click_invocation_result_resolve_render_slot(
                        result,
                        &snapshot,
                        renderer_receipt,
                        crate::ClickBytesView {
                            data: rendered.as_ptr(),
                            len: rendered.len() as u64,
                        },
                        &mut resolution_error,
                    )
                },
                CLICK_OK
            );
            assert_eq!(resolution_error, 0);
            assert_eq!(
                unsafe { click_invocation_result_copy_combined(result, &mut unresolved) },
                CLICK_OK
            );
            assert_eq!(
                unsafe { std::slice::from_raw_parts(unresolved.data, unresolved.len as usize) },
                rendered
            );
            unsafe { crate::click_buffer_free(&mut unresolved) };
            renderer_receipt.output_byte_length += 1;
            assert_eq!(
                unsafe {
                    click_invocation_result_resolve_render_slot(
                        result,
                        &snapshot,
                        renderer_receipt,
                        crate::ClickBytesView {
                            data: rendered.as_ptr(),
                            len: rendered.len() as u64,
                        },
                        &mut resolution_error,
                    )
                },
                CLICK_ERROR_INVALID_STATE
            );
            assert_eq!(resolution_error, CLICK_RENDER_RESOLUTION_DUPLICATE);
            unsafe { click_render_artifact_destroy(&mut repeated) };
            unsafe { click_render_artifact_destroy(&mut snapshot) };
            unsafe { click_invocation_result_destroy(&mut result) };
        }
        unsafe { click_command_destroy(&mut command) };
    }

    #[test]
    fn request_preflight_preserves_results_and_supports_publication_last_overlap() {
        // SAFETY: Test helper creates a fresh live family owner.
        let mut command = unsafe { command_without_parameters() };
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_invoke(command, input(&[]), &mut result) },
            CLICK_OK
        );
        let original = result;

        let oversized_views = [
            ClickStr {
                data: ptr::dangling(),
                len: 9 * 1024 * 1024,
            },
            ClickStr {
                data: ptr::dangling(),
                len: 9 * 1024 * 1024,
            },
        ];
        assert_eq!(
            unsafe { click_command_invoke(command, input(&oversized_views), &mut result) },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(result, original);
        unsafe { click_invocation_result_destroy(&mut result) };

        assert_eq!(
            unsafe { click_command_invoke(command, input(&oversized_views), &mut result) },
            CLICK_ERROR_LIMIT_EXCEEDED
        );
        assert!(result.is_null());

        let mut zero_limits = input(&[]);
        zero_limits.output_events = 0;
        zero_limits.output_bytes = 0;
        assert_eq!(
            unsafe { click_command_invoke(command, zero_limits, &mut result) },
            CLICK_OK
        );
        unsafe { click_invocation_result_destroy(&mut result) };

        let mut over_limit = input(&[]);
        over_limit.output_events = CLICK_INVOCATION_MAX_OUTPUT_EVENTS + 1;
        assert_eq!(
            unsafe { click_command_invoke(command, over_limit, &mut result) },
            CLICK_ERROR_LIMIT_EXCEEDED
        );
        over_limit = input(&[]);
        over_limit.program_name = ClickStr {
            data: ptr::dangling(),
            len: CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES + 1,
        };
        assert_eq!(
            unsafe { click_command_invoke(command, over_limit, &mut result) },
            CLICK_ERROR_LIMIT_EXCEEDED
        );

        let mut overlapping = input(&[]);
        overlapping.program_name = ClickStr {
            data: ptr::addr_of!(result).cast(),
            len: std::mem::size_of_val(&result) as u64,
        };
        assert_eq!(
            unsafe { click_command_invoke(command, overlapping, &mut result) },
            CLICK_OK
        );
        let mut outcome = 0;
        assert_eq!(
            unsafe { click_invocation_result_outcome(result, &mut outcome) },
            CLICK_OK
        );
        assert_eq!(outcome, CLICK_OUTCOME_ERROR);

        unsafe {
            click_invocation_result_destroy(&mut result);
            click_command_destroy(&mut command);
        }
    }

    #[test]
    fn immutable_graph_is_concurrently_invocable_with_owned_results() {
        // SAFETY: Test helper creates a fresh live immutable owner retained
        // through the complete scoped-thread interval below.
        let mut command = unsafe { command_without_parameters() };
        let address = command as usize;
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(move || {
                    let command = address as *const ClickCommandHandle;
                    let mut result = ptr::null_mut();
                    assert_eq!(
                        unsafe { click_command_invoke(command, input(&[]), &mut result) },
                        CLICK_OK
                    );
                    let mut outcome = 0;
                    assert_eq!(
                        unsafe { click_invocation_result_outcome(result, &mut outcome) },
                        CLICK_OK
                    );
                    assert_eq!(outcome, CLICK_OUTCOME_COMPLETED);
                    unsafe { click_invocation_result_destroy(&mut result) };
                });
            }
        });
        unsafe { click_command_destroy(&mut command) };
    }
}
