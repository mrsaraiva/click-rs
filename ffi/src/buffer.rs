use std::ptr;

use crate::{
    contain_panic, ClickResult, CLICK_ERROR_INVALID_ARGUMENT, CLICK_ERROR_INVALID_STATE,
    CLICK_ERROR_LIMIT_EXCEEDED, CLICK_ERROR_NULL_ARGUMENT, CLICK_OK,
};

/// Maximum byte length accepted from one borrowed ABI view.
pub const CLICK_MAX_BORROWED_BYTES: u64 = 64 * 1024 * 1024;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClickBytesView {
    pub data: *const u8,
    pub len: u64,
}

impl Default for ClickBytesView {
    fn default() -> Self {
        Self {
            data: ptr::null(),
            len: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClickStr {
    pub data: *const u8,
    pub len: u64,
}

impl Default for ClickStr {
    fn default() -> Self {
        Self {
            data: ptr::null(),
            len: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug)]
pub struct ClickBuffer {
    pub data: *mut u8,
    pub len: u64,
}

impl Default for ClickBuffer {
    fn default() -> Self {
        Self {
            data: ptr::null_mut(),
            len: 0,
        }
    }
}

impl ClickBuffer {
    pub(crate) fn from_vec(bytes: Vec<u8>) -> Self {
        if bytes.is_empty() {
            return Self::default();
        }
        let mut bytes = bytes.into_boxed_slice();
        let result = Self {
            data: bytes.as_mut_ptr(),
            len: bytes.len() as u64,
        };
        std::mem::forget(bytes);
        result
    }
}

pub(crate) unsafe fn copy_bytes(view: ClickBytesView) -> Result<Vec<u8>, ClickResult> {
    if view.data.is_null() {
        return if view.len == 0 {
            Ok(Vec::new())
        } else {
            Err(CLICK_ERROR_NULL_ARGUMENT)
        };
    }
    if view.len > CLICK_MAX_BORROWED_BYTES || view.len > isize::MAX as u64 {
        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
    }
    let len = usize::try_from(view.len).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?;
    // SAFETY: A non-null view denotes a readable range for this call by ABI
    // contract. The length conversion above prevents truncation.
    Ok(unsafe { std::slice::from_raw_parts(view.data, len) }.to_vec())
}

fn view_overlaps_output(
    view: ClickBytesView,
    out_buffer: *mut ClickBuffer,
) -> Result<bool, ClickResult> {
    if view.data.is_null() || view.len == 0 {
        return Ok(false);
    }
    if view.len > CLICK_MAX_BORROWED_BYTES || view.len > isize::MAX as u64 {
        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
    }
    let len = usize::try_from(view.len).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?;
    let input_start = view.data as usize;
    let input_end = input_start
        .checked_add(len)
        .ok_or(CLICK_ERROR_INVALID_ARGUMENT)?;
    let output_start = out_buffer as usize;
    let output_end = output_start
        .checked_add(std::mem::size_of::<ClickBuffer>())
        .ok_or(CLICK_ERROR_INVALID_ARGUMENT)?;
    Ok(input_start < output_end && output_start < input_end)
}

#[no_mangle]
/// Copies borrowed bytes into a Click-owned buffer.
///
/// # Safety
///
/// A non-null `bytes.data` must designate `bytes.len` readable bytes for this
/// call. `out_buffer` must be null or point to writable, properly aligned
/// storage for one neutral `ClickBuffer`. The input range must not overlap the
/// output struct.
pub unsafe extern "C" fn click_buffer_copy(
    bytes: ClickBytesView,
    out_buffer: *mut ClickBuffer,
) -> ClickResult {
    if out_buffer.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The ABI requires a non-null, aligned, readable output struct.
    // Rejecting a live owner before mutation prevents leaks on reuse.
    let output_is_neutral = unsafe { (*out_buffer).data.is_null() && (*out_buffer).len == 0 };
    if !output_is_neutral {
        return CLICK_ERROR_INVALID_STATE;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    contain_panic(|| {
        match view_overlaps_output(bytes, out_buffer) {
            Ok(true) => return CLICK_ERROR_INVALID_ARGUMENT,
            Ok(false) => {}
            Err(error) => return error,
        }
        // SAFETY: `bytes` is borrowed for this call under the ABI contract.
        let bytes = match unsafe { copy_bytes(bytes) } {
            Ok(bytes) => bytes,
            Err(error) => return error,
        };
        // SAFETY: The caller supplied the same validated writable pointer.
        unsafe { out_buffer.write(ClickBuffer::from_vec(bytes)) };
        CLICK_OK
    })
}

#[no_mangle]
/// Releases one Click-owned buffer and replaces it with the neutral value.
///
/// # Safety
///
/// `buffer` must be null or point to writable, properly aligned storage that
/// is neutral or contains one live owner returned by this exact library.
/// Aliased copies of a live owner must not be freed.
pub unsafe extern "C" fn click_buffer_free(buffer: *mut ClickBuffer) {
    if crate::callback_entry_is_reentrant() {
        return;
    }
    if buffer.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: The ABI requires `buffer` to be writable and either neutral
        // or an owner produced by this library. Replacing first makes repeated
        // calls through the same struct harmless.
        let owned = unsafe { buffer.replace(ClickBuffer::default()) };
        if owned.data.is_null() {
            return;
        }
        let Ok(len) = usize::try_from(owned.len) else {
            return;
        };
        // SAFETY: Non-empty Click buffers originate from a boxed slice with
        // exactly this pointer and length in `ClickBuffer::from_vec`.
        unsafe {
            drop(Box::from_raw(std::ptr::slice_from_raw_parts_mut(
                owned.data, len,
            )))
        };
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_copy_round_trips_and_free_zeroes_owner() {
        let input = b"a\0b";
        let mut output = ClickBuffer::default();
        assert_eq!(
            unsafe {
                click_buffer_copy(
                    ClickBytesView {
                        data: input.as_ptr(),
                        len: input.len() as u64,
                    },
                    &mut output,
                )
            },
            CLICK_OK
        );
        assert_eq!(
            unsafe { std::slice::from_raw_parts(output.data, output.len as usize) },
            input
        );
        unsafe { click_buffer_free(&mut output) };
        assert!(output.data.is_null());
        assert_eq!(output.len, 0);
        unsafe { click_buffer_free(&mut output) };
    }

    #[test]
    fn neutral_outputs_remain_neutral_on_invalid_input() {
        let mut output = ClickBuffer::default();
        let result = unsafe {
            click_buffer_copy(
                ClickBytesView {
                    data: ptr::null(),
                    len: 1,
                },
                &mut output,
            )
        };
        assert_eq!(result, CLICK_ERROR_NULL_ARGUMENT);
        assert!(output.data.is_null());
        assert_eq!(output.len, 0);
    }

    #[test]
    fn oversized_views_are_rejected_before_pointer_access() {
        let mut output = ClickBuffer::default();
        let result = unsafe {
            click_buffer_copy(
                ClickBytesView {
                    data: ptr::dangling(),
                    len: CLICK_MAX_BORROWED_BYTES + 1,
                },
                &mut output,
            )
        };
        assert_eq!(result, CLICK_ERROR_LIMIT_EXCEEDED);
        assert!(output.data.is_null());
        assert_eq!(output.len, 0);
    }

    #[test]
    fn live_output_owner_is_preserved_on_reuse() {
        let input = b"owned";
        let mut output = ClickBuffer::default();
        assert_eq!(
            unsafe {
                click_buffer_copy(
                    ClickBytesView {
                        data: input.as_ptr(),
                        len: input.len() as u64,
                    },
                    &mut output,
                )
            },
            CLICK_OK
        );
        let original_data = output.data;
        let original_len = output.len;
        assert_eq!(
            unsafe {
                click_buffer_copy(
                    ClickBytesView {
                        data: input.as_ptr(),
                        len: input.len() as u64,
                    },
                    &mut output,
                )
            },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(output.data, original_data);
        assert_eq!(output.len, original_len);
        unsafe { click_buffer_free(&mut output) };
    }

    #[test]
    fn input_output_overlap_is_rejected_without_mutation() {
        let mut output = ClickBuffer::default();
        let result = unsafe {
            click_buffer_copy(
                ClickBytesView {
                    data: ptr::from_ref(&output).cast(),
                    len: std::mem::size_of::<ClickBuffer>() as u64,
                },
                &mut output,
            )
        };
        assert_eq!(result, CLICK_ERROR_INVALID_ARGUMENT);
        assert!(output.data.is_null());
        assert_eq!(output.len, 0);
    }
}
