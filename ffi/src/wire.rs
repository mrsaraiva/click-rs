use crate::{
    copy_bytes, ClickBytesView, ClickResult, ClickStr, CLICK_ERROR_INVALID_ARGUMENT,
    CLICK_ERROR_INVALID_STATE, CLICK_ERROR_INVALID_UTF8, CLICK_ERROR_NULL_ARGUMENT,
};

pub(crate) unsafe fn copy_str(view: ClickStr) -> Result<String, ClickResult> {
    // SAFETY: `ClickStr` and `ClickBytesView` have identical field semantics;
    // the caller guarantees this borrowed range for the current call.
    let bytes = unsafe {
        copy_bytes(ClickBytesView {
            data: view.data,
            len: view.len,
        })?
    };
    String::from_utf8(bytes).map_err(|_| CLICK_ERROR_INVALID_UTF8)
}

pub(crate) unsafe fn require_null_output<T>(output: *mut *mut T) -> Result<(), ClickResult> {
    if output.is_null() {
        return Err(CLICK_ERROR_NULL_ARGUMENT);
    }
    // SAFETY: The caller promises one readable, writable owner slot.
    if unsafe { !(*output).is_null() } {
        return Err(CLICK_ERROR_INVALID_STATE);
    }
    Ok(())
}

pub(crate) fn wire_bool(value: u8) -> Result<bool, ClickResult> {
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(CLICK_ERROR_INVALID_ARGUMENT),
    }
}
