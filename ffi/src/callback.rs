use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use click::{ClickError, ClickValue, Context};

use crate::{
    contain_panic, copy_bytes, ClickBytesView, ClickResult, ClickValueInput,
    CLICK_ERROR_INVALID_ARGUMENT, CLICK_ERROR_INVALID_STATE, CLICK_ERROR_INVALID_UTF8,
    CLICK_ERROR_NULL_ARGUMENT, CLICK_ERROR_UNSUPPORTED, CLICK_OK, CLICK_OUTPUT_STDERR,
    CLICK_OUTPUT_STDOUT, CLICK_VALUE_BOOL, CLICK_VALUE_BYTES, CLICK_VALUE_DATETIME,
    CLICK_VALUE_F64, CLICK_VALUE_I64, CLICK_VALUE_LIST, CLICK_VALUE_MAP, CLICK_VALUE_NULL,
    CLICK_VALUE_STRING, CLICK_VALUE_TUPLE, CLICK_VALUE_UUID,
};

static NEXT_ADAPTER_ID: AtomicU64 = AtomicU64::new(1);

/// Copyable invocation-scoped token accepted only on the callback's caller thread.
///
/// A copied token is tombstoned when its callback returns. `reserved` must stay
/// zero. IDs are stable integers and never allocation addresses.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClickCallbackContext {
    pub adapter_id: u64,
    pub generation: u64,
    pub context_id: u64,
    pub reserved: u64,
}

pub type ClickCallbackStatus = u32;
pub const CLICK_CALLBACK_OK: ClickCallbackStatus = 0;
pub const CLICK_CALLBACK_ERROR: ClickCallbackStatus = 1;
pub const CLICK_CALLBACK_CONTROL: ClickCallbackStatus = 2;

/// Synchronous command callback. It must not unwind across the C ABI. During
/// its generation it may call only `click_callback_value_set`,
/// `click_callback_output_write`, and `click_callback_exit`. Ordinary Click
/// calls reject with `CLICK_ERROR_CALLBACK`; owner destructors are no-ops.
///
/// `context` is a copyable scoped token. Use `click_callback_value_set` to
/// synchronously copy exactly one result, including canonical Null, before
/// returning `CLICK_OK`.
pub type ClickCommandCallbackFn = unsafe extern "C" fn(
    userdata: *mut c_void,
    context: ClickCallbackContext,
) -> ClickCallbackStatus;

/// Optional final userdata release. It may run on the thread of last release,
/// must not call any Click ABI, and must not call runtime APIs unavailable on
/// that thread. Captured Click owners must be released outside this trampoline
/// or a guarded destructor attempt leaves them live for their actual owner.
pub type ClickCallbackDropFn = unsafe extern "C" fn(userdata: *mut c_void);

/// Frozen command callback descriptor copied by the adapter constructor.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClickCommandCallbackDescriptor {
    pub struct_size: u32,
    pub flags: u32,
    pub userdata: *mut c_void,
    pub invoke: Option<
        unsafe extern "C" fn(
            userdata: *mut c_void,
            context: ClickCallbackContext,
        ) -> ClickCallbackStatus,
    >,
    pub drop: Option<unsafe extern "C" fn(userdata: *mut c_void)>,
    pub reserved: [u64; 2],
}

struct ActiveCallback {
    token: ClickCallbackContext,
    context: *const Context,
    value: Option<ClickValue>,
    exit_code: Option<i32>,
    poison: Option<ClickResult>,
}

thread_local! {
    static ACTIVE_CALLBACK: RefCell<Option<ActiveCallback>> = const { RefCell::new(None) };
    static ACTIVE_DROP: Cell<bool> = const { Cell::new(false) };
    static LAST_INVOKED_PARAMS: RefCell<Option<ClickValue>> = const { RefCell::new(None) };
}

pub(crate) fn clear_last_invoked_params() {
    LAST_INVOKED_PARAMS.with(|slot| {
        slot.borrow_mut().take();
    });
}

pub(crate) fn take_last_invoked_params() -> Option<ClickValue> {
    LAST_INVOKED_PARAMS.with(|slot| slot.borrow_mut().take())
}

fn snapshot_context_params(context: &Context) -> ClickValue {
    let mut entries: Vec<(String, ClickValue)> = context
        .params()
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    ClickValue::map(entries).unwrap_or(ClickValue::Null)
}

fn format_param_utf8(value: &ClickValue) -> String {
    match value {
        ClickValue::Unset | ClickValue::Null => String::new(),
        ClickValue::Bool(b) => {
            if *b {
                "true".to_owned()
            } else {
                "false".to_owned()
            }
        }
        ClickValue::I64(i) => i.to_string(),
        ClickValue::F64(f) => f.get().to_string(),
        ClickValue::String(s) => s.clone(),
        ClickValue::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        other => format!("{other:?}"),
    }
}

struct DropScope;

impl DropScope {
    fn enter() -> Self {
        ACTIVE_DROP.with(|active| active.set(true));
        Self
    }
}

impl Drop for DropScope {
    fn drop(&mut self) {
        ACTIVE_DROP.with(|active| active.set(false));
    }
}

pub(crate) struct CallbackAdapter {
    id: u64,
    callback: ClickCommandCallbackFn,
    drop_userdata: Option<ClickCallbackDropFn>,
    userdata: *mut c_void,
    gate: Mutex<()>,
    next_generation: AtomicU64,
    owns_userdata: AtomicBool,
}

// SAFETY: The public contract permits the adapter and its opaque userdata to
// move between invocation threads. Calls are serialized by `gate`; the caller
// must make the final-drop trampoline safe on the last native-release thread.
unsafe impl Send for CallbackAdapter {}
// SAFETY: Same contract as the `Send` implementation. No two callbacks for one
// adapter access userdata concurrently.
unsafe impl Sync for CallbackAdapter {}

impl std::fmt::Debug for CallbackAdapter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CallbackAdapter")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Drop for CallbackAdapter {
    fn drop(&mut self) {
        let _quiescent = self.gate.lock().unwrap_or_else(|error| error.into_inner());
        if self.owns_userdata.swap(false, Ordering::AcqRel) {
            let drop_userdata = self.drop_userdata.take();
            let userdata = self.userdata;
            if let Some(drop_userdata) = drop_userdata {
                let _drop_scope = DropScope::enter();
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    // SAFETY: The caller installed this final-release trampoline.
                    unsafe { drop_userdata(userdata) };
                }));
            }
        }
    }
}

struct ActiveScope;

impl ActiveScope {
    fn take_state(&self) -> (Option<ClickValue>, Option<i32>, Option<ClickResult>) {
        ACTIVE_CALLBACK.with(|active| {
            let mut active = active.borrow_mut();
            let active = active.as_mut().expect("active callback scope");
            (active.value.take(), active.exit_code.take(), active.poison)
        })
    }
}

impl Drop for ActiveScope {
    fn drop(&mut self) {
        ACTIVE_CALLBACK.with(|active| {
            active.borrow_mut().take();
        });
    }
}

fn callback_error(message: impl Into<String>) -> ClickError {
    ClickError::usage(message)
}

unsafe fn decode_callback_value(input: ClickValueInput) -> Result<ClickValue, ClickResult> {
    if input.reserved != 0 {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    let empty = input.bytes.data.is_null() && input.bytes.len == 0;
    match input.tag {
        CLICK_VALUE_NULL if input.integer == 0 && empty => Ok(ClickValue::Null),
        CLICK_VALUE_BOOL if empty => match input.integer {
            0 => Ok(ClickValue::Bool(false)),
            1 => Ok(ClickValue::Bool(true)),
            _ => Err(CLICK_ERROR_INVALID_ARGUMENT),
        },
        CLICK_VALUE_I64 if empty => Ok(ClickValue::I64(input.integer)),
        CLICK_VALUE_STRING if input.integer == 0 => {
            // SAFETY: The callback promises the borrowed result view is live
            // until it returns; decoding happens synchronously before return.
            let bytes = unsafe { copy_bytes(input.bytes)? };
            String::from_utf8(bytes)
                .map(ClickValue::String)
                .map_err(|_| CLICK_ERROR_INVALID_UTF8)
        }
        CLICK_VALUE_NULL | CLICK_VALUE_BOOL | CLICK_VALUE_I64 | CLICK_VALUE_STRING => {
            Err(CLICK_ERROR_INVALID_ARGUMENT)
        }
        CLICK_VALUE_BYTES | CLICK_VALUE_F64 | CLICK_VALUE_DATETIME | CLICK_VALUE_UUID
        | CLICK_VALUE_LIST | CLICK_VALUE_TUPLE | CLICK_VALUE_MAP => Err(CLICK_ERROR_UNSUPPORTED),
        _ => Err(CLICK_ERROR_INVALID_ARGUMENT),
    }
}

impl CallbackAdapter {
    pub(crate) fn invoke(
        self: &Arc<Self>,
        context: &Arc<Context>,
    ) -> Result<ClickValue, ClickError> {
        let reentered = ACTIVE_CALLBACK.with(|active| active.borrow().is_some());
        if reentered {
            return Err(callback_error("foreign callback reentry is denied"));
        }

        let _gate = self
            .gate
            .lock()
            .map_err(|_| callback_error("foreign callback serialization gate is unavailable"))?;
        #[allow(deprecated)]
        let generation = self
            .next_generation
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| callback_error("foreign callback generation exhausted"))?;
        let token = ClickCallbackContext {
            adapter_id: self.id,
            generation,
            context_id: context.context_id().map_or(0, click::ContextId::get),
            reserved: 0,
        };
        LAST_INVOKED_PARAMS.with(|slot| {
            *slot.borrow_mut() = Some(snapshot_context_params(context));
        });
        ACTIVE_CALLBACK.with(|active| {
            *active.borrow_mut() = Some(ActiveCallback {
                token,
                context: Arc::as_ptr(context),
                value: None,
                exit_code: None,
                poison: None,
            });
        });
        let scope = ActiveScope;
        let receipt = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: The callback and userdata came from the validated adapter
            // descriptor; the scoped token is valid only for this call.
            unsafe { (self.callback)(self.userdata, token) }
        }));
        match receipt {
            Err(_) => Err(callback_error("foreign command callback panicked")),
            Ok(status) => {
                let (value, exit_code, poison) = scope.take_state();
                if let Some(error) = poison {
                    return Err(callback_error(format!(
                        "foreign callback sink was poisoned with ClickResult({})",
                        error.0
                    )));
                }
                match (status, value, exit_code) {
                    (CLICK_CALLBACK_OK, Some(value), None) => Ok(value),
                    (CLICK_CALLBACK_ERROR, None, None) => {
                        Err(callback_error("foreign command callback failed"))
                    }
                    (CLICK_CALLBACK_CONTROL, None, Some(code)) => Err(ClickError::exit(code)),
                    _ => Err(callback_error(
                        "foreign callback returned a malformed receipt",
                    )),
                }
            }
        }
    }
}

fn poison_active(context: ClickCallbackContext, error: ClickResult) -> ClickResult {
    ACTIVE_CALLBACK.with(|active| {
        let mut active = active.borrow_mut();
        let Some(active) = active.as_mut() else {
            return CLICK_ERROR_INVALID_STATE;
        };
        if let Some(first) = active.poison {
            return first;
        }
        if active.token != context {
            active.poison = Some(CLICK_ERROR_INVALID_STATE);
            return CLICK_ERROR_INVALID_STATE;
        }
        active.poison = Some(error);
        error
    })
}

#[no_mangle]
/// Copies and publishes the callback's semantic return value synchronously.
///
/// The operation is valid once per callback generation on its caller thread.
/// A successful command callback must call this exactly once, including to
/// publish canonical Null. String bytes are copied before this function
/// returns, so they need not outlive the callback frame.
///
/// # Safety
///
/// Borrowed payload bytes in `value` must be readable for this call.
pub unsafe extern "C" fn click_callback_value_set(
    context: ClickCallbackContext,
    value: ClickValueInput,
) -> ClickResult {
    if context.reserved != 0 {
        return poison_active(context, CLICK_ERROR_INVALID_ARGUMENT);
    }
    let preflight = ACTIVE_CALLBACK.with(|active| {
        let active = active.borrow();
        let Some(active) = active.as_ref() else {
            return Err(CLICK_ERROR_INVALID_STATE);
        };
        if let Some(first) = active.poison {
            return Err(first);
        }
        if active.token != context || active.value.is_some() || active.exit_code.is_some() {
            return Err(CLICK_ERROR_INVALID_STATE);
        }
        Ok(())
    });
    if let Err(error) = preflight {
        return poison_active(context, error);
    }
    // SAFETY: The borrowed result view is live for this synchronous setter;
    // decoding owns all payload before returning.
    let value = match unsafe { decode_callback_value(value) } {
        Ok(value) => value,
        Err(error) => return poison_active(context, error),
    };
    ACTIVE_CALLBACK.with(|active| {
        let mut active = active.borrow_mut();
        let Some(active) = active.as_mut() else {
            return CLICK_ERROR_INVALID_STATE;
        };
        if let Some(first) = active.poison {
            return first;
        }
        if active.token != context || active.value.is_some() || active.exit_code.is_some() {
            active.poison = Some(CLICK_ERROR_INVALID_STATE);
            return CLICK_ERROR_INVALID_STATE;
        }
        active.value = Some(value);
        CLICK_OK
    })
}

#[no_mangle]
/// Publishes one explicit process-independent exit outcome for this callback.
///
/// Value and exit publication are mutually exclusive and may occur at most
/// once in a callback generation. ABI v1 accepts exact codes 0 through 255.
pub extern "C" fn click_callback_exit(context: ClickCallbackContext, code: i32) -> ClickResult {
    if context.reserved != 0 || !(0..=255).contains(&code) {
        return poison_active(context, CLICK_ERROR_INVALID_ARGUMENT);
    }
    ACTIVE_CALLBACK.with(|active| {
        let mut active = active.borrow_mut();
        let Some(active) = active.as_mut() else {
            return CLICK_ERROR_INVALID_STATE;
        };
        if let Some(first) = active.poison {
            return first;
        }
        if active.token != context || active.value.is_some() || active.exit_code.is_some() {
            active.poison = Some(CLICK_ERROR_INVALID_STATE);
            return CLICK_ERROR_INVALID_STATE;
        }
        active.exit_code = Some(code);
        CLICK_OK
    })
}

/// Explicit native owner retaining one callback identity.
pub struct ClickCallbackAdapterHandle {
    adapter: Arc<CallbackAdapter>,
}

pub(crate) unsafe fn retain_callback_adapter(
    handle: *const ClickCallbackAdapterHandle,
) -> Result<Arc<CallbackAdapter>, ClickResult> {
    if handle.is_null() {
        return Err(CLICK_ERROR_NULL_ARGUMENT);
    }
    // SAFETY: The caller promises a live owner from this exact library.
    Ok(Arc::clone(unsafe { &(*handle).adapter }))
}

pub(crate) fn callback_entry_is_reentrant() -> bool {
    ACTIVE_CALLBACK.with(|active| active.borrow().is_some()) || ACTIVE_DROP.with(Cell::get)
}

#[no_mangle]
/// Creates one serialized callback adapter identity.
///
/// # Safety
///
/// `out_adapter` must point to a null owner slot. The callback and optional
/// drop trampoline must remain callable until the adapter's last retained
/// graph is released. `userdata` is opaque and is never dereferenced by Click.
/// Userdata ownership transfers only when this function returns `CLICK_OK`; on
/// every error the caller retains it and the drop trampoline is not called.
pub unsafe extern "C" fn click_callback_adapter_new(
    descriptor: ClickCommandCallbackDescriptor,
    out_adapter: *mut *mut ClickCallbackAdapterHandle,
) -> ClickResult {
    // SAFETY: This forwards the public owner-slot contract before inspecting
    // any callback descriptor fields.
    if let Err(error) = unsafe { crate::require_null_output(out_adapter) } {
        return error;
    }
    if callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if descriptor.struct_size != std::mem::size_of::<ClickCommandCallbackDescriptor>() as u32
        || descriptor.flags != 0
        || descriptor.reserved != [0; 2]
    {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }
    let Some(callback) = descriptor.invoke else {
        return CLICK_ERROR_NULL_ARGUMENT;
    };
    if !descriptor.userdata.is_null() && descriptor.drop.is_none() {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }
    contain_panic(|| {
        #[allow(deprecated)]
        let id = match NEXT_ADAPTER_ID.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        }) {
            Ok(id) => id,
            Err(_) => return crate::CLICK_ERROR_LIMIT_EXCEEDED,
        };
        let adapter = Arc::new(CallbackAdapter {
            id,
            callback,
            drop_userdata: descriptor.drop,
            userdata: descriptor.userdata,
            gate: Mutex::new(()),
            next_generation: AtomicU64::new(1),
            owns_userdata: AtomicBool::new(false),
        });
        let owner = Box::new(ClickCallbackAdapterHandle { adapter });
        // Ownership transfers only after every fallible allocation succeeds.
        owner.adapter.owns_userdata.store(true, Ordering::Release);
        let owner = Box::into_raw(owner);
        // SAFETY: The caller supplied the validated null owner slot.
        unsafe { out_adapter.write(owner) };
        CLICK_OK
    })
}

#[no_mangle]
/// Writes one callback-local output event through the current scoped token.
///
/// The operation is valid only synchronously on the callback caller thread.
/// Tokens are tombstoned immediately when the callback returns. Output is
/// committed by core only if the enclosing callback succeeds.
///
/// # Safety
///
/// `bytes` must be readable for this call. It is copied synchronously.
pub unsafe extern "C" fn click_callback_output_write(
    context: ClickCallbackContext,
    stream: u32,
    bytes: ClickBytesView,
) -> ClickResult {
    if context.reserved != 0 {
        return poison_active(context, CLICK_ERROR_INVALID_ARGUMENT);
    }
    let active_context = ACTIVE_CALLBACK.with(|active| {
        let active = active.borrow();
        let active = active.as_ref()?;
        if active.poison.is_some() || active.token != context {
            None
        } else {
            Some(active.context)
        }
    });
    let Some(active_context) = active_context else {
        return poison_active(context, CLICK_ERROR_INVALID_STATE);
    };
    if stream != CLICK_OUTPUT_STDOUT && stream != CLICK_OUTPUT_STDERR {
        return poison_active(context, CLICK_ERROR_INVALID_ARGUMENT);
    }
    // SAFETY: The caller promises a borrowed view for this synchronous call.
    let bytes = match unsafe { copy_bytes(bytes) } {
        Ok(bytes) => bytes,
        Err(error) => return poison_active(context, error),
    };
    let receipt = contain_panic(|| {
        // SAFETY: The active TLS record exists only during the callback and
        // points into the explicitly retained caller-thread context Arc.
        let context = unsafe { &*active_context };
        let written = match stream {
            CLICK_OUTPUT_STDOUT => context.try_write_stdout(bytes),
            CLICK_OUTPUT_STDERR => context.try_write_stderr(bytes),
            _ => unreachable!(),
        };
        match written {
            Ok(()) => CLICK_OK,
            Err(_) => crate::CLICK_ERROR_LIMIT_EXCEEDED,
        }
    });
    if receipt == CLICK_OK {
        CLICK_OK
    } else {
        poison_active(context, receipt)
    }
}

#[no_mangle]
/// Copies a parsed parameter's UTF-8 representation into caller-owned storage
/// during an active callback generation without allocating a Click-owned handle.
///
/// If the parameter is missing, returns `CLICK_ERROR_INVALID_ARGUMENT`.
/// If `out_cap` is smaller than the required byte length, writes the required
/// length to `out_len` and returns `CLICK_ERROR_LIMIT_EXCEEDED`.
///
/// # Safety
///
/// `name` must be readable for this call. `out_len` must be writable. When
/// `out_cap > 0`, `out_buf` must point to `out_cap` writable bytes.
pub unsafe extern "C" fn click_callback_copy_param_utf8(
    context: ClickCallbackContext,
    name: crate::ClickStr,
    out_buf: *mut u8,
    out_cap: u64,
    out_len: *mut u64,
) -> ClickResult {
    if out_len.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: Caller supplied writable scalar output storage.
    unsafe { out_len.write(0) };
    if context.reserved != 0 {
        return poison_active(context, CLICK_ERROR_INVALID_ARGUMENT);
    }
    let active_context = ACTIVE_CALLBACK.with(|active| {
        let active = active.borrow();
        let active = active.as_ref()?;
        if active.poison.is_some() || active.token != context {
            None
        } else {
            Some(active.context)
        }
    });
    let Some(active_context) = active_context else {
        return CLICK_ERROR_INVALID_STATE;
    };
    // SAFETY: `name` is borrowed for this synchronous call.
    let param_name = match unsafe { crate::copy_str(name) } {
        Ok(value) => value,
        Err(error) => return error,
    };
    if out_cap > 0 && out_buf.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: Active TLS record points to the retained caller-thread context Arc.
        let ctx = unsafe { &*active_context };
        let Some(value) = ctx.get_param(&param_name) else {
            return CLICK_ERROR_INVALID_ARGUMENT;
        };
        let encoded = format_param_utf8(value);
        let bytes = encoded.as_bytes();
        let needed = bytes.len() as u64;
        // SAFETY: Caller supplied writable scalar output storage.
        unsafe { out_len.write(needed) };
        if needed > out_cap {
            return crate::CLICK_ERROR_LIMIT_EXCEEDED;
        }
        if !bytes.is_empty() {
            // SAFETY: Caller supplied `out_cap >= bytes.len()` writable bytes.
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf, bytes.len()) };
        }
        CLICK_OK
    })
}

#[no_mangle]
/// Consumes and nulls one callback-adapter owner slot. Retained graphs keep the
/// adapter alive; userdata drops exactly once after the last retained release.
///
/// # Safety
///
/// `adapter` must be null or a writable owner slot containing null or one live
/// adapter returned by this exact library.
pub unsafe extern "C" fn click_callback_adapter_destroy(
    adapter: *mut *mut ClickCallbackAdapterHandle,
) {
    if callback_entry_is_reentrant() {
        return;
    }
    if adapter.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: The caller promises one writable family owner slot.
        let owner = unsafe { adapter.replace(ptr::null_mut()) };
        if !owner.is_null() {
            // SAFETY: This is the unique handle returned by this family.
            unsafe { drop(Box::from_raw(owner)) };
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        click_command_builder_add_argument, click_command_builder_add_option,
        click_command_builder_configure, click_command_builder_finish, click_command_builder_new,
        click_command_builder_set_callback, click_command_builder_set_help_option,
        click_command_destroy, click_command_invoke, click_graph_abi_layout,
        click_group_builder_add_argument, click_group_builder_add_command_registration,
        click_group_builder_add_option, click_group_builder_configure, click_group_builder_destroy,
        click_group_builder_finish, click_group_builder_new, click_group_builder_set_help_option,
        click_invocation_result_copy_combined, click_invocation_result_copy_stderr,
        click_invocation_result_copy_stdout, click_invocation_result_copy_value,
        click_invocation_result_destroy, click_invocation_result_event,
        click_invocation_result_event_count, click_invocation_result_exit_code,
        click_invocation_result_outcome, click_output_event_destroy, click_value_container_len,
        click_value_copy_item, click_value_copy_string, click_value_destroy, click_value_get_i64,
        click_value_tag, ClickArgumentInput, ClickBuffer, ClickCommandConfigInput,
        ClickCommandHandle, ClickCommandRegistrationInput, ClickGraphAbiLayout, ClickGroupBuilder,
        ClickGroupConfigInput, ClickInvocationInput, ClickInvocationResultHandle, ClickOptionInput,
        ClickOutputEvent, ClickParameterAbiLayout, ClickStr, CLICK_ERROR_CALLBACK,
        CLICK_GROUP_CONFIG_CHAIN, CLICK_OUTCOME_COMPLETED, CLICK_OUTCOME_ERROR,
        CLICK_OUTCOME_EXPLICIT_EXIT, CLICK_OUTPUT_ORIGIN_COMMAND_CALLBACK, CLICK_VALUE_I64,
        CLICK_VALUE_LIST, CLICK_VALUE_STRING,
    };
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Barrier, Condvar};

    static DROP_COUNT: AtomicUsize = AtomicUsize::new(0);
    static CONSTRUCTOR_DROP_COUNT: AtomicUsize = AtomicUsize::new(0);
    static SAVED_CONTEXT: Mutex<Option<ClickCallbackContext>> = Mutex::new(None);
    static ACTIVE_COUNT: AtomicUsize = AtomicUsize::new(0);
    static MAX_ACTIVE: AtomicUsize = AtomicUsize::new(0);
    static SERIAL_CALLBACK_COUNT: AtomicUsize = AtomicUsize::new(0);
    static REENTRY_COMMAND: AtomicUsize = AtomicUsize::new(0);
    static REENTRY_OUTCOME: AtomicUsize = AtomicUsize::new(0);

    struct GuardTargets {
        command: *mut *mut ClickCommandHandle,
        buffer: *mut ClickBuffer,
        value: *mut *mut crate::ClickValueHandle,
        adapter: *mut *mut ClickCallbackAdapterHandle,
        result: *mut *mut ClickInvocationResultHandle,
        event: *mut ClickOutputEvent,
        command_builder: *mut crate::ClickCommandBuilder,
        group_builder: *mut ClickGroupBuilder,
        registration_child: *const ClickCommandHandle,
        graph_receipts: *mut [ClickResult; 22],
        graph_layouts: *mut [ClickGraphAbiLayout; 2],
        parameter_layouts: *mut [ClickParameterAbiLayout; 2],
        graph_attempt: *mut usize,
        drop_count: *mut usize,
        drop_thread: *mut Option<std::thread::ThreadId>,
    }

    #[derive(Default)]
    struct ReleaseStateData {
        entered: bool,
        release: bool,
        callback_returned: bool,
        drop_count: usize,
        drop_thread: Option<std::thread::ThreadId>,
    }

    #[derive(Default)]
    struct ReleaseState {
        data: Mutex<ReleaseStateData>,
        changed: Condvar,
    }

    fn view(value: &str) -> ClickStr {
        ClickStr {
            data: value.as_ptr(),
            len: value.len() as u64,
        }
    }

    unsafe fn buffer_slice(buffer: &ClickBuffer) -> &[u8] {
        if buffer.len == 0 {
            return &[];
        }
        // SAFETY: Test callers pass one live library-owned buffer.
        unsafe { std::slice::from_raw_parts(buffer.data, buffer.len as usize) }
    }

    fn descriptor(
        invoke: ClickCommandCallbackFn,
        drop: Option<ClickCallbackDropFn>,
        userdata: *mut c_void,
    ) -> ClickCommandCallbackDescriptor {
        ClickCommandCallbackDescriptor {
            struct_size: std::mem::size_of::<ClickCommandCallbackDescriptor>() as u32,
            flags: 0,
            userdata,
            invoke: Some(invoke),
            drop,
            reserved: [0; 2],
        }
    }

    unsafe extern "C" fn drop_counter(_userdata: *mut c_void) {
        DROP_COUNT.fetch_add(1, Ordering::SeqCst);
    }

    unsafe extern "C" fn constructor_drop_counter(_userdata: *mut c_void) {
        CONSTRUCTOR_DROP_COUNT.fetch_add(1, Ordering::SeqCst);
    }

    unsafe extern "C" fn inert_userdata_drop(_userdata: *mut c_void) {}

    unsafe extern "C" fn userdata_i64_callback(
        userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        let value = userdata.addr() as i64;
        let receipt = unsafe {
            click_callback_value_set(
                context,
                ClickValueInput {
                    tag: CLICK_VALUE_I64,
                    integer: value,
                    ..ClickValueInput::default()
                },
            )
        };
        if receipt == CLICK_OK {
            CLICK_CALLBACK_OK
        } else {
            CLICK_CALLBACK_ERROR
        }
    }

    unsafe extern "C" fn blocking_callback(
        userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        let state = unsafe { &*userdata.cast::<ReleaseState>() };
        {
            let mut data = state.data.lock().unwrap();
            data.entered = true;
            state.changed.notify_all();
            while !data.release {
                data = state.changed.wait(data).unwrap();
            }
        }
        let receipt = unsafe {
            click_callback_value_set(
                context,
                ClickValueInput {
                    tag: CLICK_VALUE_NULL,
                    ..ClickValueInput::default()
                },
            )
        };
        let mut data = state.data.lock().unwrap();
        data.callback_returned = true;
        state.changed.notify_all();
        if receipt == CLICK_OK {
            CLICK_CALLBACK_OK
        } else {
            CLICK_CALLBACK_ERROR
        }
    }

    unsafe extern "C" fn release_state_drop(userdata: *mut c_void) {
        // SAFETY: The adapter owns exactly one Arc strong count created with
        // Arc::into_raw in the test below.
        let state = unsafe { Arc::from_raw(userdata.cast::<ReleaseState>()) };
        let mut data = state.data.lock().unwrap();
        assert!(data.callback_returned);
        data.drop_count += 1;
        data.drop_thread = Some(std::thread::current().id());
        state.changed.notify_all();
        drop(data);
        drop(state);
    }

    unsafe fn attempt_guarded_destroys(targets: &mut GuardTargets) {
        unsafe { click_command_destroy(targets.command) };
        unsafe { crate::click_buffer_free(targets.buffer) };
        unsafe { click_value_destroy(targets.value) };
        unsafe { click_callback_adapter_destroy(targets.adapter) };
        unsafe { click_invocation_result_destroy(targets.result) };
        unsafe { click_output_event_destroy(targets.event) };
        let attempt = unsafe { *targets.graph_attempt };
        if attempt >= 2 {
            return;
        }
        let offset = attempt * 11;
        let receipts = unsafe { &mut *targets.graph_receipts };
        let layouts = unsafe { &mut *targets.graph_layouts };
        let parameter_layouts = unsafe { &mut *targets.parameter_layouts };
        receipts[offset] = unsafe { click_graph_abi_layout(&mut layouts[attempt]) };
        receipts[offset + 1] =
            unsafe { crate::click_parameter_abi_layout(&mut parameter_layouts[attempt]) };
        receipts[offset + 2] = unsafe {
            click_command_builder_configure(
                targets.command_builder,
                ClickCommandConfigInput::default(),
            )
        };
        receipts[offset + 3] = unsafe {
            click_group_builder_configure(targets.group_builder, ClickGroupConfigInput::default())
        };
        receipts[offset + 4] = unsafe {
            click_group_builder_add_command_registration(
                targets.group_builder,
                targets.registration_child,
                ClickCommandRegistrationInput {
                    name: view("guarded-registration"),
                    ..ClickCommandRegistrationInput::default()
                },
            )
        };
        receipts[offset + 5] = unsafe {
            click_command_builder_add_option(targets.command_builder, ClickOptionInput::default())
        };
        receipts[offset + 6] = unsafe {
            click_command_builder_add_argument(
                targets.command_builder,
                ClickArgumentInput::default(),
            )
        };
        receipts[offset + 7] = unsafe {
            click_command_builder_set_help_option(
                targets.command_builder,
                ClickOptionInput::default(),
            )
        };
        receipts[offset + 8] = unsafe {
            click_group_builder_add_option(targets.group_builder, ClickOptionInput::default())
        };
        receipts[offset + 9] = unsafe {
            click_group_builder_add_argument(targets.group_builder, ClickArgumentInput::default())
        };
        receipts[offset + 10] = unsafe {
            click_group_builder_set_help_option(targets.group_builder, ClickOptionInput::default())
        };
        unsafe { *targets.graph_attempt = attempt + 1 };
    }

    unsafe extern "C" fn guarded_destroy_callback(
        userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        let targets = unsafe { &mut *userdata.cast::<GuardTargets>() };
        unsafe { attempt_guarded_destroys(targets) };
        let receipt = unsafe {
            click_callback_value_set(
                context,
                ClickValueInput {
                    tag: CLICK_VALUE_NULL,
                    ..ClickValueInput::default()
                },
            )
        };
        if receipt == CLICK_OK {
            CLICK_CALLBACK_OK
        } else {
            CLICK_CALLBACK_ERROR
        }
    }

    unsafe extern "C" fn guarded_drop(userdata: *mut c_void) {
        let targets = unsafe { &mut *userdata.cast::<GuardTargets>() };
        unsafe { attempt_guarded_destroys(targets) };
        unsafe { *targets.drop_count += 1 };
        unsafe { *targets.drop_thread = Some(std::thread::current().id()) };
    }

    unsafe extern "C" fn output_string_callback(
        _userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        *SAVED_CONTEXT.lock().unwrap() = Some(context);
        let stdout = b"hello\n";
        let stderr = b"note\n";
        // SAFETY: Static byte ranges outlive these synchronous sink calls.
        if unsafe {
            click_callback_output_write(
                context,
                CLICK_OUTPUT_STDOUT,
                ClickBytesView {
                    data: stdout.as_ptr(),
                    len: stdout.len() as u64,
                },
            )
        } != CLICK_OK
        {
            return CLICK_CALLBACK_ERROR;
        }
        // SAFETY: Static byte ranges outlive these synchronous sink calls.
        if unsafe {
            click_callback_output_write(
                context,
                CLICK_OUTPUT_STDERR,
                ClickBytesView {
                    data: stderr.as_ptr(),
                    len: stderr.len() as u64,
                },
            )
        } != CLICK_OK
        {
            return CLICK_CALLBACK_ERROR;
        }
        static VALUE: &[u8] = b"callback-value";
        // SAFETY: Static bytes remain readable for this synchronous setter.
        let receipt = unsafe {
            click_callback_value_set(
                context,
                ClickValueInput {
                    tag: CLICK_VALUE_STRING,
                    reserved: 0,
                    integer: 0,
                    bytes: ClickBytesView {
                        data: VALUE.as_ptr(),
                        len: VALUE.len() as u64,
                    },
                },
            )
        };
        if receipt == CLICK_OK {
            CLICK_CALLBACK_OK
        } else {
            CLICK_CALLBACK_ERROR
        }
    }

    fn invocation_input() -> ClickInvocationInput {
        ClickInvocationInput {
            program_name: view("callback-test"),
            argv: ptr::null(),
            argv_len: 0,
            environment: ptr::null(),
            environment_len: 0,
            logical_cwd: view("/"),
            path_flavor: crate::CLICK_PATH_POSIX,
            reserved: 0,
            output_events: 16,
            output_bytes: 1024,
        }
    }

    unsafe extern "C" fn null_callback(
        _userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        let receipt = unsafe {
            click_callback_value_set(
                context,
                ClickValueInput {
                    tag: CLICK_VALUE_NULL,
                    ..ClickValueInput::default()
                },
            )
        };
        if receipt == CLICK_OK {
            CLICK_CALLBACK_OK
        } else {
            CLICK_CALLBACK_ERROR
        }
    }

    unsafe extern "C" fn exit_callback(
        _userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        static BYTES: &[u8] = b"before-exit\n";
        // SAFETY: Static bytes remain live for the synchronous sink call.
        let written = unsafe {
            click_callback_output_write(
                context,
                CLICK_OUTPUT_STDOUT,
                ClickBytesView {
                    data: BYTES.as_ptr(),
                    len: BYTES.len() as u64,
                },
            )
        };
        if written != CLICK_OK {
            return CLICK_CALLBACK_ERROR;
        }
        if click_callback_exit(context, 23) == CLICK_OK {
            CLICK_CALLBACK_CONTROL
        } else {
            CLICK_CALLBACK_ERROR
        }
    }

    unsafe extern "C" fn failing_callback(
        _userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        static BYTES: &[u8] = b"rollback";
        // SAFETY: Static bytes remain live for the synchronous sink call.
        let _ = unsafe {
            click_callback_output_write(
                context,
                CLICK_OUTPUT_STDOUT,
                ClickBytesView {
                    data: BYTES.as_ptr(),
                    len: BYTES.len() as u64,
                },
            )
        };
        CLICK_CALLBACK_ERROR
    }

    unsafe extern "C" fn malformed_then_valid_callback(
        _userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        let wrong_generation = ClickCallbackContext {
            generation: context.generation.saturating_add(1),
            ..context
        };
        // SAFETY: Token validation must precede borrowed pointer access.
        if unsafe {
            click_callback_output_write(
                wrong_generation,
                CLICK_OUTPUT_STDOUT,
                ClickBytesView {
                    data: ptr::dangling(),
                    len: 1,
                },
            )
        } != CLICK_ERROR_INVALID_STATE
        {
            return CLICK_CALLBACK_ERROR;
        }
        let valid = ClickValueInput {
            tag: CLICK_VALUE_I64,
            reserved: 0,
            integer: 7,
            bytes: ClickBytesView::default(),
        };
        // First-error poison cannot be repaired by a later valid operation.
        if unsafe { click_callback_value_set(context, valid) } != CLICK_ERROR_INVALID_STATE {
            return CLICK_CALLBACK_ERROR;
        }
        CLICK_CALLBACK_OK
    }

    unsafe extern "C" fn output_limit_then_value_callback(
        _userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        static TOO_LARGE: &[u8] = b"too-large";
        let receipt = unsafe {
            click_callback_output_write(
                context,
                CLICK_OUTPUT_STDOUT,
                ClickBytesView {
                    data: TOO_LARGE.as_ptr(),
                    len: TOO_LARGE.len() as u64,
                },
            )
        };
        if receipt != crate::CLICK_ERROR_LIMIT_EXCEEDED {
            return CLICK_CALLBACK_ERROR;
        }
        let receipt = unsafe {
            click_callback_value_set(
                context,
                ClickValueInput {
                    tag: CLICK_VALUE_NULL,
                    ..ClickValueInput::default()
                },
            )
        };
        if receipt == crate::CLICK_ERROR_LIMIT_EXCEEDED {
            CLICK_CALLBACK_OK
        } else {
            CLICK_CALLBACK_ERROR
        }
    }

    unsafe extern "C" fn missing_result_callback(
        _userdata: *mut c_void,
        _context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        CLICK_CALLBACK_OK
    }

    unsafe extern "C" fn unknown_status_callback(
        _userdata: *mut c_void,
        _context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        99
    }

    unsafe extern "C" fn duplicate_result_callback(
        _userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        let value = ClickValueInput {
            tag: CLICK_VALUE_NULL,
            ..ClickValueInput::default()
        };
        if unsafe { click_callback_value_set(context, value) } != CLICK_OK {
            return CLICK_CALLBACK_ERROR;
        }
        if unsafe { click_callback_value_set(context, value) } != CLICK_ERROR_INVALID_STATE {
            return CLICK_CALLBACK_ERROR;
        }
        CLICK_CALLBACK_OK
    }

    unsafe extern "C" fn invalid_exit_then_valid_callback(
        _userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        if click_callback_exit(context, -1) != CLICK_ERROR_INVALID_ARGUMENT {
            return CLICK_CALLBACK_ERROR;
        }
        if click_callback_exit(context, 0) != CLICK_ERROR_INVALID_ARGUMENT {
            return CLICK_CALLBACK_ERROR;
        }
        CLICK_CALLBACK_CONTROL
    }

    unsafe extern "C" fn boundary_exit_callback(
        userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        let code = userdata.addr() as i32;
        if click_callback_exit(context, code) == CLICK_OK {
            CLICK_CALLBACK_CONTROL
        } else {
            CLICK_CALLBACK_ERROR
        }
    }

    unsafe extern "C" fn serialized_callback(
        _userdata: *mut c_void,
        context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        let active = ACTIVE_COUNT.fetch_add(1, Ordering::SeqCst) + 1;
        MAX_ACTIVE.fetch_max(active, Ordering::SeqCst);
        let ordinal = SERIAL_CALLBACK_COUNT.fetch_add(1, Ordering::SeqCst) as i64 + 1;
        std::thread::sleep(std::time::Duration::from_millis(2));
        ACTIVE_COUNT.fetch_sub(1, Ordering::SeqCst);
        // SAFETY: The scoped token is active and the input has no borrowed payload.
        let receipt = unsafe {
            click_callback_value_set(
                context,
                ClickValueInput {
                    tag: CLICK_VALUE_I64,
                    reserved: 0,
                    integer: ordinal,
                    bytes: ClickBytesView::default(),
                },
            )
        };
        if receipt == CLICK_OK {
            CLICK_CALLBACK_OK
        } else {
            CLICK_CALLBACK_ERROR
        }
    }

    unsafe extern "C" fn reentering_callback(
        _userdata: *mut c_void,
        _context: ClickCallbackContext,
    ) -> ClickCallbackStatus {
        let command = REENTRY_COMMAND.load(Ordering::SeqCst) as *const ClickCommandHandle;
        if command.is_null() {
            return CLICK_CALLBACK_ERROR;
        }
        let mut nested = ptr::null_mut();
        // SAFETY: The test publishes a live command before invoking this callback.
        let receipt = unsafe { click_command_invoke(command, invocation_input(), &mut nested) };
        REENTRY_OUTCOME.store(receipt.0 as usize, Ordering::SeqCst);
        if receipt == CLICK_ERROR_CALLBACK && nested.is_null() {
            let receipt = unsafe {
                click_callback_value_set(
                    _context,
                    ClickValueInput {
                        tag: CLICK_VALUE_NULL,
                        ..ClickValueInput::default()
                    },
                )
            };
            if receipt == CLICK_OK {
                CLICK_CALLBACK_OK
            } else {
                CLICK_CALLBACK_ERROR
            }
        } else {
            if !nested.is_null() {
                // SAFETY: Consume any unexpected fresh nested result.
                unsafe { click_invocation_result_destroy(&mut nested) };
            }
            CLICK_CALLBACK_ERROR
        }
    }

    unsafe fn command_with_callback(
        callback: ClickCommandCallbackFn,
    ) -> (*mut ClickCommandHandle, *mut ClickCallbackAdapterHandle) {
        let input = descriptor(callback, None, ptr::null_mut());
        let mut adapter = ptr::null_mut();
        assert_eq!(
            unsafe { click_callback_adapter_new(input, &mut adapter) },
            CLICK_OK
        );
        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("callback"), &mut builder) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_command_builder_set_callback(builder, adapter) },
            CLICK_OK
        );
        let mut command = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut builder, &mut command) },
            CLICK_OK
        );
        (command, adapter)
    }

    #[test]
    fn adapter_constructor_receipts_are_neutral_and_repeat_destroy_is_safe() {
        CONSTRUCTOR_DROP_COUNT.store(0, Ordering::SeqCst);
        let input = descriptor(
            null_callback,
            Some(constructor_drop_counter),
            ptr::null_mut(),
        );
        let mut adapter = ptr::null_mut();
        assert_eq!(
            unsafe { click_callback_adapter_new(input, &mut adapter) },
            CLICK_OK
        );
        assert!(!adapter.is_null());
        assert_eq!(
            unsafe { click_callback_adapter_new(input, &mut adapter) },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(CONSTRUCTOR_DROP_COUNT.load(Ordering::SeqCst), 0);
        let mut malformed = input;
        malformed.reserved[0] = 1;
        let mut failed = ptr::null_mut();
        assert_eq!(
            unsafe { click_callback_adapter_new(malformed, &mut failed) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert!(failed.is_null());
        assert_eq!(CONSTRUCTOR_DROP_COUNT.load(Ordering::SeqCst), 0);
        malformed.reserved = [0; 2];
        malformed.invoke = None;
        assert_eq!(
            unsafe { click_callback_adapter_new(malformed, &mut failed) },
            CLICK_ERROR_NULL_ARGUMENT
        );
        assert!(failed.is_null());
        assert_eq!(CONSTRUCTOR_DROP_COUNT.load(Ordering::SeqCst), 0);
        malformed.invoke = Some(null_callback);
        malformed.userdata = ptr::dangling_mut::<u8>().cast();
        malformed.drop = None;
        assert_eq!(
            unsafe { click_callback_adapter_new(malformed, &mut failed) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert!(failed.is_null());
        assert_eq!(CONSTRUCTOR_DROP_COUNT.load(Ordering::SeqCst), 0);
        unsafe { click_callback_adapter_destroy(&mut adapter) };
        assert!(adapter.is_null());
        assert_eq!(CONSTRUCTOR_DROP_COUNT.load(Ordering::SeqCst), 1);
        unsafe { click_callback_adapter_destroy(&mut adapter) };
        assert_eq!(CONSTRUCTOR_DROP_COUNT.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn inactive_and_mismatched_scopes_are_rejected_before_borrowed_bytes() {
        let dangling = ClickBytesView {
            data: ptr::dangling(),
            len: 1,
        };
        assert_eq!(
            unsafe {
                click_callback_output_write(
                    ClickCallbackContext::default(),
                    CLICK_OUTPUT_STDOUT,
                    dangling,
                )
            },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(
            unsafe {
                click_callback_value_set(
                    ClickCallbackContext::default(),
                    ClickValueInput {
                        tag: CLICK_VALUE_STRING,
                        reserved: 0,
                        integer: 0,
                        bytes: dangling,
                    },
                )
            },
            CLICK_ERROR_INVALID_STATE
        );
    }

    #[test]
    fn retained_adapter_invokes_with_events_value_tombstone_and_exact_last_drop() {
        DROP_COUNT.store(0, Ordering::SeqCst);
        *SAVED_CONTEXT.lock().unwrap() = None;
        let input = descriptor(output_string_callback, Some(drop_counter), ptr::null_mut());
        let mut adapter = ptr::null_mut();
        assert_eq!(
            unsafe { click_callback_adapter_new(input, &mut adapter) },
            CLICK_OK
        );
        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("callback"), &mut builder) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_command_builder_set_callback(builder, adapter) },
            CLICK_OK
        );
        unsafe { click_callback_adapter_destroy(&mut adapter) };
        assert_eq!(DROP_COUNT.load(Ordering::SeqCst), 0);

        let mut command: *mut ClickCommandHandle = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut builder, &mut command) },
            CLICK_OK
        );
        let mut result: *mut ClickInvocationResultHandle = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_invoke(command, invocation_input(), &mut result) },
            CLICK_OK
        );
        let mut outcome = 0;
        assert_eq!(
            unsafe { click_invocation_result_outcome(result, &mut outcome) },
            CLICK_OK
        );
        assert_eq!(outcome, CLICK_OUTCOME_COMPLETED);
        let mut event_count = 0;
        assert_eq!(
            unsafe { click_invocation_result_event_count(result, &mut event_count) },
            CLICK_OK
        );
        assert_eq!(event_count, 2);
        let mut first = ClickOutputEvent::default();
        assert_eq!(
            unsafe { click_invocation_result_event(result, 0, &mut first) },
            CLICK_OK
        );
        assert_eq!(first.stream, CLICK_OUTPUT_STDOUT);
        assert_eq!(first.origin, CLICK_OUTPUT_ORIGIN_COMMAND_CALLBACK);
        assert_eq!(unsafe { buffer_slice(&first.bytes) }, b"hello\n");
        unsafe { click_output_event_destroy(&mut first) };

        type CopyResultBytes = unsafe extern "C" fn(
            *const ClickInvocationResultHandle,
            *mut ClickBuffer,
        ) -> ClickResult;
        let copies: [(CopyResultBytes, &[u8]); 3] = [
            (click_invocation_result_copy_stdout, b"hello\n".as_slice()),
            (click_invocation_result_copy_stderr, b"note\n".as_slice()),
            (
                click_invocation_result_copy_combined,
                b"hello\nnote\n".as_slice(),
            ),
        ];
        for (copy, expected) in copies {
            let mut bytes = ClickBuffer::default();
            assert_eq!(unsafe { copy(result, &mut bytes) }, CLICK_OK);
            assert_eq!(unsafe { buffer_slice(&bytes) }, expected);
            unsafe { crate::click_buffer_free(&mut bytes) };
        }

        let mut value = ptr::null_mut();
        assert_eq!(
            unsafe { click_invocation_result_copy_value(result, &mut value) },
            CLICK_OK
        );
        let mut tag = 0;
        assert_eq!(unsafe { click_value_tag(value, &mut tag) }, CLICK_OK);
        assert_eq!(tag, CLICK_VALUE_STRING);
        let mut string = ClickBuffer::default();
        assert_eq!(
            unsafe { click_value_copy_string(value, &mut string) },
            CLICK_OK
        );
        assert_eq!(unsafe { buffer_slice(&string) }, b"callback-value");
        unsafe { crate::click_buffer_free(&mut string) };
        unsafe { click_value_destroy(&mut value) };

        let stale = SAVED_CONTEXT.lock().unwrap().expect("callback token");
        assert_eq!(
            unsafe {
                click_callback_output_write(
                    stale,
                    CLICK_OUTPUT_STDOUT,
                    ClickBytesView {
                        data: ptr::dangling(),
                        len: 1,
                    },
                )
            },
            CLICK_ERROR_INVALID_STATE
        );

        unsafe { click_invocation_result_destroy(&mut result) };
        assert_eq!(DROP_COUNT.load(Ordering::SeqCst), 0);
        unsafe { click_command_destroy(&mut command) };
        assert_eq!(DROP_COUNT.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn explicit_exit_commits_output_while_callback_failure_rolls_back() {
        for (callback, expected_outcome, expected_events) in [
            (
                exit_callback as ClickCommandCallbackFn,
                CLICK_OUTCOME_EXPLICIT_EXIT,
                1,
            ),
            (
                failing_callback as ClickCommandCallbackFn,
                CLICK_OUTCOME_ERROR,
                0,
            ),
        ] {
            // SAFETY: Test helper builds fresh family owners.
            let (mut command, mut adapter) = unsafe { command_with_callback(callback) };
            let mut result = ptr::null_mut();
            assert_eq!(
                unsafe { click_command_invoke(command, invocation_input(), &mut result) },
                CLICK_OK
            );
            let mut outcome = 0;
            assert_eq!(
                unsafe { click_invocation_result_outcome(result, &mut outcome) },
                CLICK_OK
            );
            assert_eq!(outcome, expected_outcome);
            let mut count = u64::MAX;
            assert_eq!(
                unsafe { click_invocation_result_event_count(result, &mut count) },
                CLICK_OK
            );
            assert_eq!(count, expected_events);
            if outcome == CLICK_OUTCOME_EXPLICIT_EXIT {
                let mut code = 0;
                assert_eq!(
                    unsafe { click_invocation_result_exit_code(result, &mut code) },
                    CLICK_OK
                );
                assert_eq!(code, 23);
                let mut stdout = ClickBuffer::default();
                assert_eq!(
                    unsafe { click_invocation_result_copy_stdout(result, &mut stdout) },
                    CLICK_OK
                );
                assert_eq!(unsafe { buffer_slice(&stdout) }, b"before-exit\n");
                unsafe { crate::click_buffer_free(&mut stdout) };
            } else {
                let mut value = ptr::null_mut();
                assert_eq!(
                    unsafe { click_invocation_result_copy_value(result, &mut value) },
                    CLICK_ERROR_INVALID_STATE
                );
                assert!(value.is_null());
            }
            unsafe { click_invocation_result_destroy(&mut result) };
            unsafe { click_command_destroy(&mut command) };
            unsafe { click_callback_adapter_destroy(&mut adapter) };
        }
    }

    #[test]
    fn poisoned_scoped_values_cannot_be_repaired() {
        // SAFETY: Test helper builds fresh family owners.
        let (mut command, mut adapter) =
            unsafe { command_with_callback(malformed_then_valid_callback) };
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_invoke(command, invocation_input(), &mut result) },
            CLICK_OK
        );
        let mut outcome = 0;
        assert_eq!(
            unsafe { click_invocation_result_outcome(result, &mut outcome) },
            CLICK_OK
        );
        assert_eq!(outcome, CLICK_OUTCOME_ERROR);
        let mut value = ptr::null_mut();
        assert_eq!(
            unsafe { click_invocation_result_copy_value(result, &mut value) },
            CLICK_ERROR_INVALID_STATE
        );
        assert!(value.is_null());
        unsafe { click_invocation_result_destroy(&mut result) };
        unsafe { click_command_destroy(&mut command) };
        unsafe { click_callback_adapter_destroy(&mut adapter) };
    }

    #[test]
    fn output_limit_poison_is_synchronous_and_cannot_be_repaired() {
        let (mut command, mut adapter) =
            unsafe { command_with_callback(output_limit_then_value_callback) };
        let mut input = invocation_input();
        input.output_bytes = 3;
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_invoke(command, input, &mut result) },
            CLICK_OK
        );
        let mut outcome = 0;
        assert_eq!(
            unsafe { click_invocation_result_outcome(result, &mut outcome) },
            CLICK_OK
        );
        assert_eq!(outcome, CLICK_OUTCOME_ERROR);
        let mut event_count = u64::MAX;
        assert_eq!(
            unsafe { click_invocation_result_event_count(result, &mut event_count) },
            CLICK_OK
        );
        assert_eq!(event_count, 0);
        unsafe { click_invocation_result_destroy(&mut result) };
        unsafe { click_command_destroy(&mut command) };
        unsafe { click_callback_adapter_destroy(&mut adapter) };
    }

    #[test]
    fn callback_receipt_protocol_rejects_missing_unknown_duplicate_and_invalid_exit() {
        for callback in [
            missing_result_callback as ClickCommandCallbackFn,
            unknown_status_callback as ClickCommandCallbackFn,
            duplicate_result_callback as ClickCommandCallbackFn,
            invalid_exit_then_valid_callback as ClickCommandCallbackFn,
        ] {
            let (mut command, mut adapter) = unsafe { command_with_callback(callback) };
            let mut result = ptr::null_mut();
            assert_eq!(
                unsafe { click_command_invoke(command, invocation_input(), &mut result) },
                CLICK_OK
            );
            let mut outcome = 0;
            assert_eq!(
                unsafe { click_invocation_result_outcome(result, &mut outcome) },
                CLICK_OK
            );
            assert_eq!(outcome, CLICK_OUTCOME_ERROR);
            unsafe { click_invocation_result_destroy(&mut result) };
            unsafe { click_command_destroy(&mut command) };
            unsafe { click_callback_adapter_destroy(&mut adapter) };
        }
    }

    #[test]
    fn callback_exit_accepts_exact_zero_and_255_boundaries() {
        for code in [0_i32, 255] {
            let userdata = std::ptr::without_provenance_mut(code as usize);
            let mut adapter = ptr::null_mut();
            // Use an inert trampoline because the integer is encoded in the
            // address only and has no allocation to release.
            unsafe extern "C" fn inert_drop(_userdata: *mut c_void) {}
            assert_eq!(
                unsafe {
                    click_callback_adapter_new(
                        descriptor(boundary_exit_callback, Some(inert_drop), userdata),
                        &mut adapter,
                    )
                },
                CLICK_OK
            );
            let mut builder = ptr::null_mut();
            assert_eq!(
                unsafe { click_command_builder_new(view("boundary-exit"), &mut builder) },
                CLICK_OK
            );
            assert_eq!(
                unsafe { click_command_builder_set_callback(builder, adapter) },
                CLICK_OK
            );
            unsafe { click_callback_adapter_destroy(&mut adapter) };
            let mut command = ptr::null_mut();
            assert_eq!(
                unsafe { click_command_builder_finish(&mut builder, &mut command) },
                CLICK_OK
            );
            let mut result = ptr::null_mut();
            assert_eq!(
                unsafe { click_command_invoke(command, invocation_input(), &mut result) },
                CLICK_OK
            );
            let mut outcome = 0;
            let mut returned_code = -1;
            assert_eq!(
                unsafe { click_invocation_result_outcome(result, &mut outcome) },
                CLICK_OK
            );
            assert_eq!(outcome, CLICK_OUTCOME_EXPLICIT_EXIT);
            assert_eq!(
                unsafe { click_invocation_result_exit_code(result, &mut returned_code) },
                CLICK_OK
            );
            assert_eq!(returned_code, code);
            unsafe { click_invocation_result_destroy(&mut result) };
            unsafe { click_command_destroy(&mut command) };
        }
    }

    #[test]
    fn reentry_is_rejected_before_adapter_gate_without_deadlock() {
        REENTRY_COMMAND.store(0, Ordering::SeqCst);
        REENTRY_OUTCOME.store(0, Ordering::SeqCst);
        // SAFETY: Test helper builds fresh family owners.
        let (mut command, mut adapter) = unsafe { command_with_callback(reentering_callback) };
        REENTRY_COMMAND.store(command as usize, Ordering::SeqCst);
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_invoke(command, invocation_input(), &mut result) },
            CLICK_OK
        );
        let mut outcome = 0;
        assert_eq!(
            unsafe { click_invocation_result_outcome(result, &mut outcome) },
            CLICK_OK
        );
        assert_eq!(outcome, CLICK_OUTCOME_COMPLETED);
        assert_eq!(
            REENTRY_OUTCOME.load(Ordering::SeqCst) as u32,
            CLICK_ERROR_CALLBACK.0
        );
        REENTRY_COMMAND.store(0, Ordering::SeqCst);
        unsafe { click_invocation_result_destroy(&mut result) };
        unsafe { click_command_destroy(&mut command) };
        unsafe { click_callback_adapter_destroy(&mut adapter) };
    }

    #[test]
    fn callback_and_drop_scopes_guard_every_live_owner_family() {
        let seed = b"live";
        let mut buffer = ClickBuffer::default();
        assert_eq!(
            unsafe {
                crate::click_buffer_copy(
                    ClickBytesView {
                        data: seed.as_ptr(),
                        len: seed.len() as u64,
                    },
                    &mut buffer,
                )
            },
            CLICK_OK
        );
        let buffer_data = buffer.data;

        let mut value = ptr::null_mut();
        assert_eq!(
            unsafe {
                crate::click_value_new(
                    ClickValueInput {
                        tag: CLICK_VALUE_I64,
                        reserved: 0,
                        integer: 5,
                        bytes: ClickBytesView::default(),
                    },
                    &mut value,
                )
            },
            CLICK_OK
        );

        let mut extra_adapter = ptr::null_mut();
        assert_eq!(
            unsafe {
                click_callback_adapter_new(
                    descriptor(null_callback, None, ptr::null_mut()),
                    &mut extra_adapter,
                )
            },
            CLICK_OK
        );

        let (mut prior_command, mut prior_adapter) =
            unsafe { command_with_callback(null_callback) };
        let mut prior_result = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_invoke(prior_command, invocation_input(), &mut prior_result) },
            CLICK_OK
        );

        let mut event = ClickOutputEvent {
            bytes: ClickBuffer::from_vec(b"event".to_vec()),
            ..ClickOutputEvent::default()
        };
        let event_data = event.bytes.data;
        let mut drop_count = 0usize;
        let mut drop_thread = None;
        let mut command_builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("guard-command"), &mut command_builder) },
            CLICK_OK
        );
        let mut group_builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_new(view("guard-group"), &mut group_builder) },
            CLICK_OK
        );
        let mut graph_receipts = [CLICK_OK; 22];
        let mut graph_layouts = [ClickGraphAbiLayout::default(); 2];
        let mut parameter_layouts = [ClickParameterAbiLayout::default(); 2];
        let mut graph_attempt = 0usize;
        let mut command = ptr::null_mut();
        let mut targets = GuardTargets {
            command: &mut command,
            buffer: &mut buffer,
            value: &mut value,
            adapter: &mut extra_adapter,
            result: &mut prior_result,
            event: &mut event,
            command_builder,
            group_builder,
            registration_child: prior_command,
            graph_receipts: &mut graph_receipts,
            graph_layouts: &mut graph_layouts,
            parameter_layouts: &mut parameter_layouts,
            graph_attempt: &mut graph_attempt,
            drop_count: &mut drop_count,
            drop_thread: &mut drop_thread,
        };
        let mut adapter = ptr::null_mut();
        assert_eq!(
            unsafe {
                click_callback_adapter_new(
                    descriptor(
                        guarded_destroy_callback,
                        Some(guarded_drop),
                        ptr::from_mut(&mut targets).cast(),
                    ),
                    &mut adapter,
                )
            },
            CLICK_OK
        );
        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("guarded"), &mut builder) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_command_builder_set_callback(builder, adapter) },
            CLICK_OK
        );
        unsafe { click_callback_adapter_destroy(&mut adapter) };
        assert_eq!(
            unsafe { click_command_builder_finish(&mut builder, &mut command) },
            CLICK_OK
        );

        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_invoke(command, invocation_input(), &mut result) },
            CLICK_OK
        );
        assert!(!command.is_null());
        assert_eq!(buffer.data, buffer_data);
        assert!(!value.is_null());
        assert!(!extra_adapter.is_null());
        assert!(!prior_result.is_null());
        assert_eq!(event.bytes.data, event_data);
        unsafe { click_invocation_result_destroy(&mut result) };
        unsafe { click_command_destroy(&mut command) };
        assert_eq!(drop_count, 1);
        assert_eq!(drop_thread, Some(std::thread::current().id()));
        assert_eq!(graph_attempt, 2);
        assert_eq!(graph_receipts, [CLICK_ERROR_CALLBACK; 22]);
        assert_eq!(graph_layouts, [ClickGraphAbiLayout::default(); 2]);
        assert_eq!(parameter_layouts, [ClickParameterAbiLayout::default(); 2]);
        assert_eq!(buffer.data, buffer_data);
        assert!(!value.is_null());
        assert!(!extra_adapter.is_null());
        assert!(!prior_result.is_null());
        assert_eq!(event.bytes.data, event_data);

        unsafe { crate::click_buffer_free(&mut buffer) };
        unsafe { click_value_destroy(&mut value) };
        unsafe { click_callback_adapter_destroy(&mut extra_adapter) };
        unsafe { click_invocation_result_destroy(&mut prior_result) };
        unsafe { click_output_event_destroy(&mut event) };
        unsafe { crate::click_command_builder_destroy(&mut command_builder) };
        unsafe { click_group_builder_destroy(&mut group_builder) };
        unsafe { click_command_destroy(&mut prior_command) };
        unsafe { click_callback_adapter_destroy(&mut prior_adapter) };
    }

    #[test]
    fn active_callback_retains_graph_and_last_release_drops_on_releasing_thread() {
        let state = Arc::new(ReleaseState::default());
        let userdata = Arc::into_raw(Arc::clone(&state)).cast_mut().cast();
        let mut adapter = ptr::null_mut();
        assert_eq!(
            unsafe {
                click_callback_adapter_new(
                    descriptor(blocking_callback, Some(release_state_drop), userdata),
                    &mut adapter,
                )
            },
            CLICK_OK
        );
        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("release-race"), &mut builder) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_command_builder_set_callback(builder, adapter) },
            CLICK_OK
        );
        unsafe { click_callback_adapter_destroy(&mut adapter) };
        let mut command = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut builder, &mut command) },
            CLICK_OK
        );

        let command_address = command as usize;
        let invocation = std::thread::Builder::new()
            .name("ffi-callback-invocation".into())
            .spawn(move || {
                let mut result = ptr::null_mut();
                assert_eq!(
                    unsafe {
                        click_command_invoke(
                            command_address as *const ClickCommandHandle,
                            invocation_input(),
                            &mut result,
                        )
                    },
                    CLICK_OK
                );
                result as usize
            })
            .unwrap();

        {
            let mut data = state.data.lock().unwrap();
            while !data.entered {
                data = state.changed.wait(data).unwrap();
            }
            assert_eq!(data.drop_count, 0);
        }
        // The invoking thread has retained the graph before entering the
        // callback, so releasing the public owner cannot invalidate it.
        unsafe { click_command_destroy(&mut command) };
        assert!(command.is_null());
        {
            let mut data = state.data.lock().unwrap();
            assert_eq!(data.drop_count, 0);
            data.release = true;
            state.changed.notify_all();
        }

        let result_address = invocation.join().unwrap();
        {
            let data = state.data.lock().unwrap();
            assert!(data.callback_returned);
            assert_eq!(data.drop_count, 0);
        }
        let releaser = std::thread::Builder::new()
            .name("ffi-final-releaser".into())
            .spawn(move || {
                let release_thread = std::thread::current().id();
                let mut result = result_address as *mut ClickInvocationResultHandle;
                unsafe { click_invocation_result_destroy(&mut result) };
                assert!(result.is_null());
                release_thread
            })
            .unwrap();
        let release_thread = releaser.join().unwrap();
        let data = state.data.lock().unwrap();
        assert_eq!(data.drop_count, 1);
        assert_eq!(data.drop_thread, Some(release_thread));
    }

    #[test]
    fn same_adapter_serializes_concurrent_invocations_and_publishes_visibility() {
        ACTIVE_COUNT.store(0, Ordering::SeqCst);
        MAX_ACTIVE.store(0, Ordering::SeqCst);
        SERIAL_CALLBACK_COUNT.store(0, Ordering::SeqCst);
        // SAFETY: Test helper builds fresh family owners.
        let (mut command, mut adapter) = unsafe { command_with_callback(serialized_callback) };
        let address = command as usize;
        let barrier = Arc::new(Barrier::new(8));
        let mut threads = Vec::new();
        for _ in 0..8 {
            let barrier = Arc::clone(&barrier);
            threads.push(std::thread::spawn(move || {
                barrier.wait();
                let command = address as *const ClickCommandHandle;
                let mut result = ptr::null_mut();
                assert_eq!(
                    unsafe { click_command_invoke(command, invocation_input(), &mut result) },
                    CLICK_OK
                );
                let mut value = ptr::null_mut();
                assert_eq!(
                    unsafe { click_invocation_result_copy_value(result, &mut value) },
                    CLICK_OK
                );
                let mut integer = 0;
                assert_eq!(
                    unsafe { crate::click_value_get_i64(value, &mut integer) },
                    CLICK_OK
                );
                unsafe { click_value_destroy(&mut value) };
                unsafe { click_invocation_result_destroy(&mut result) };
                integer
            }));
        }
        let mut ordinals = threads
            .into_iter()
            .map(|thread| thread.join().expect("callback invocation thread"))
            .collect::<Vec<_>>();
        ordinals.sort_unstable();
        assert_eq!(ordinals, (1..=8).collect::<Vec<_>>());
        assert_eq!(MAX_ACTIVE.load(Ordering::SeqCst), 1);
        assert_eq!(SERIAL_CALLBACK_COUNT.load(Ordering::SeqCst), 8);
        unsafe { click_command_destroy(&mut command) };
        unsafe { click_callback_adapter_destroy(&mut adapter) };
    }

    #[test]
    fn chained_group_returns_an_inspectable_list_of_callback_values() {
        let mut commands = Vec::new();
        for (name, value) in [("one", 11_usize), ("two", 22_usize)] {
            let mut adapter = ptr::null_mut();
            assert_eq!(
                unsafe {
                    click_callback_adapter_new(
                        descriptor(
                            userdata_i64_callback,
                            Some(inert_userdata_drop),
                            ptr::without_provenance_mut(value),
                        ),
                        &mut adapter,
                    )
                },
                CLICK_OK
            );
            let mut builder = ptr::null_mut();
            assert_eq!(
                unsafe { click_command_builder_new(view(name), &mut builder) },
                CLICK_OK
            );
            assert_eq!(
                unsafe { click_command_builder_set_callback(builder, adapter) },
                CLICK_OK
            );
            unsafe { click_callback_adapter_destroy(&mut adapter) };
            let mut command = ptr::null_mut();
            assert_eq!(
                unsafe { click_command_builder_finish(&mut builder, &mut command) },
                CLICK_OK
            );
            commands.push((name, command));
        }

        let mut group = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_new(view("root"), &mut group) },
            CLICK_OK
        );
        assert_eq!(
            unsafe {
                click_group_builder_configure(
                    group,
                    ClickGroupConfigInput {
                        present: CLICK_GROUP_CONFIG_CHAIN,
                        flags: CLICK_GROUP_CONFIG_CHAIN,
                        ..ClickGroupConfigInput::default()
                    },
                )
            },
            CLICK_OK
        );
        for (name, command) in &commands {
            assert_eq!(
                unsafe {
                    click_group_builder_add_command_registration(
                        group,
                        *command,
                        ClickCommandRegistrationInput {
                            name: view(name),
                            ..ClickCommandRegistrationInput::default()
                        },
                    )
                },
                CLICK_OK
            );
        }
        for (_, command) in &mut commands {
            unsafe { click_command_destroy(command) };
        }
        let mut root = ptr::null_mut();
        assert_eq!(
            unsafe { click_group_builder_finish(&mut group, &mut root) },
            CLICK_OK
        );
        let argv = [view("one"), view("two")];
        let mut request = invocation_input();
        request.argv = argv.as_ptr();
        request.argv_len = argv.len() as u64;
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_invoke(root, request, &mut result) },
            CLICK_OK
        );
        let mut value = ptr::null_mut();
        assert_eq!(
            unsafe { click_invocation_result_copy_value(result, &mut value) },
            CLICK_OK
        );
        let mut tag = 0;
        assert_eq!(unsafe { click_value_tag(value, &mut tag) }, CLICK_OK);
        assert_eq!(tag, CLICK_VALUE_LIST);
        let mut len = 0;
        assert_eq!(
            unsafe { click_value_container_len(value, &mut len) },
            CLICK_OK
        );
        assert_eq!(len, 2);
        for (index, expected) in [11_i64, 22].into_iter().enumerate() {
            let mut item = ptr::null_mut();
            assert_eq!(
                unsafe { click_value_copy_item(value, index as u64, &mut item) },
                CLICK_OK
            );
            let mut actual = 0;
            assert_eq!(unsafe { click_value_get_i64(item, &mut actual) }, CLICK_OK);
            assert_eq!(actual, expected);
            unsafe { click_value_destroy(&mut item) };
        }
        unsafe { click_value_destroy(&mut value) };
        unsafe { click_invocation_result_destroy(&mut result) };
        unsafe { click_command_destroy(&mut root) };
    }

    #[test]
    fn callback_error_constants_remain_distinct() {
        assert_ne!(crate::CLICK_ERROR_CALLBACK, crate::CLICK_ERROR_PANIC);
    }

    #[test]
    fn callback_and_result_expose_parsed_parameters() {
        unsafe extern "C" fn read_param_callback(
            _userdata: *mut c_void,
            context: ClickCallbackContext,
        ) -> ClickCallbackStatus {
            let mut buf = [0u8; 32];
            let mut len = 0u64;
            let rc = unsafe {
                click_callback_copy_param_utf8(
                    context,
                    view("name"),
                    buf.as_mut_ptr(),
                    buf.len() as u64,
                    &mut len,
                )
            };
            if rc != CLICK_OK || &buf[..len as usize] != b"Ada" {
                return CLICK_CALLBACK_ERROR;
            }
            // Buffer too small reports required length without poisoning callback.
            let mut needed = 0u64;
            let rc_small = unsafe {
                click_callback_copy_param_utf8(
                    context,
                    view("name"),
                    buf.as_mut_ptr(),
                    2,
                    &mut needed,
                )
            };
            if rc_small != crate::CLICK_ERROR_LIMIT_EXCEEDED || needed != 3 {
                return CLICK_CALLBACK_ERROR;
            }
            // Missing param returns invalid argument without poisoning callback.
            let mut missing_len = 0u64;
            let rc_missing = unsafe {
                click_callback_copy_param_utf8(
                    context,
                    view("nope"),
                    buf.as_mut_ptr(),
                    buf.len() as u64,
                    &mut missing_len,
                )
            };
            if rc_missing != CLICK_ERROR_INVALID_ARGUMENT {
                return CLICK_CALLBACK_ERROR;
            }
            let receipt = unsafe {
                click_callback_value_set(
                    context,
                    ClickValueInput {
                        tag: CLICK_VALUE_NULL,
                        ..ClickValueInput::default()
                    },
                )
            };
            if receipt == CLICK_OK {
                CLICK_CALLBACK_OK
            } else {
                CLICK_CALLBACK_ERROR
            }
        }

        let input_desc = descriptor(read_param_callback, None, ptr::null_mut());
        let mut adapter = ptr::null_mut();
        assert_eq!(
            unsafe { click_callback_adapter_new(input_desc, &mut adapter) },
            CLICK_OK
        );
        let mut builder = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_new(view("greet"), &mut builder) },
            CLICK_OK
        );
        assert_eq!(
            unsafe {
                click_command_builder_add_argument(
                    builder,
                    ClickArgumentInput {
                        name: view("name"),
                        required: 1,
                        expose_value: 1,
                        ..ClickArgumentInput::default()
                    },
                )
            },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_command_builder_set_callback(builder, adapter) },
            CLICK_OK
        );
        unsafe { click_callback_adapter_destroy(&mut adapter) };
        let mut command = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_builder_finish(&mut builder, &mut command) },
            CLICK_OK
        );
        let argv = [view("Ada")];
        let mut req = invocation_input();
        req.argv = argv.as_ptr();
        req.argv_len = argv.len() as u64;
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { click_command_invoke(command, req, &mut result) },
            CLICK_OK
        );
        let mut outcome = 0;
        assert_eq!(
            unsafe { click_invocation_result_outcome(result, &mut outcome) },
            CLICK_OK
        );
        assert_eq!(outcome, CLICK_OUTCOME_COMPLETED);

        let mut params = ptr::null_mut();
        assert_eq!(
            unsafe { crate::click_invocation_result_copy_params(result, &mut params) },
            CLICK_OK
        );
        let mut tag = 0;
        assert_eq!(unsafe { click_value_tag(params, &mut tag) }, CLICK_OK);
        assert_eq!(tag, CLICK_VALUE_MAP);
        let mut len = 0;
        assert_eq!(
            unsafe { click_value_container_len(params, &mut len) },
            CLICK_OK
        );
        assert_eq!(len, 1);
        let mut key_buf = ClickBuffer::default();
        assert_eq!(
            unsafe { crate::click_value_copy_map_key(params, 0, &mut key_buf) },
            CLICK_OK
        );
        assert_eq!(unsafe { buffer_slice(&key_buf) }, b"name");
        unsafe { crate::click_buffer_free(&mut key_buf) };
        let mut val_handle = ptr::null_mut();
        assert_eq!(
            unsafe { crate::click_value_copy_map_value(params, 0, &mut val_handle) },
            CLICK_OK
        );
        let mut val_buf = ClickBuffer::default();
        assert_eq!(
            unsafe { click_value_copy_string(val_handle, &mut val_buf) },
            CLICK_OK
        );
        assert_eq!(unsafe { buffer_slice(&val_buf) }, b"Ada");
        unsafe { crate::click_buffer_free(&mut val_buf) };
        unsafe { click_value_destroy(&mut val_handle) };
        unsafe { click_value_destroy(&mut params) };
        unsafe { click_invocation_result_destroy(&mut result) };
        unsafe { click_command_destroy(&mut command) };
    }
}
