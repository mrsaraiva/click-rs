use std::{collections::HashSet, ptr};

use click::{ClickDateTime, ClickValue};

use crate::{
    contain_panic, copy_bytes, ClickBuffer, ClickBytesView, ClickResult,
    CLICK_ERROR_INVALID_ARGUMENT, CLICK_ERROR_INVALID_STATE, CLICK_ERROR_INVALID_UTF8,
    CLICK_ERROR_LIMIT_EXCEEDED, CLICK_ERROR_NULL_ARGUMENT, CLICK_ERROR_UNSUPPORTED, CLICK_OK,
};

pub type ClickValueTag = u32;

pub const CLICK_VALUE_NULL: ClickValueTag = 1;
pub const CLICK_VALUE_BOOL: ClickValueTag = 2;
pub const CLICK_VALUE_I64: ClickValueTag = 3;
pub const CLICK_VALUE_F64: ClickValueTag = 4;
pub const CLICK_VALUE_STRING: ClickValueTag = 5;
pub const CLICK_VALUE_BYTES: ClickValueTag = 6;
pub const CLICK_VALUE_DATETIME: ClickValueTag = 7;
pub const CLICK_VALUE_UUID: ClickValueTag = 8;
pub const CLICK_VALUE_LIST: ClickValueTag = 9;
pub const CLICK_VALUE_TUPLE: ClickValueTag = 10;
pub const CLICK_VALUE_MAP: ClickValueTag = 11;

pub const CLICK_VALUE_MAX_DEPTH: u64 = 64;
pub const CLICK_VALUE_MAX_NODES: u64 = 1_000_000;
pub const CLICK_VALUE_MAX_CONTAINER_ITEMS: u64 = 65_536;
pub const CLICK_VALUE_MAX_SCALAR_BYTES: u64 = 16 * 1024 * 1024;
pub const CLICK_VALUE_MAX_MAP_KEY_BYTES: u64 = 64 * 1024;
pub const CLICK_VALUE_MAX_TOTAL_BYTES: u64 = 64 * 1024 * 1024;

/// One borrowed map entry. The key is copied as strict UTF-8 and `value` is
/// cloned into the new map. `reserved` must be zero.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ClickMapEntryInput {
    pub key: crate::ClickStr,
    pub value: *const ClickValueHandle,
    pub reserved: [u64; 2],
}

impl Default for ClickMapEntryInput {
    fn default() -> Self {
        Self {
            key: crate::ClickStr::default(),
            value: ptr::null(),
            reserved: [0; 2],
        }
    }
}

/// Fixed-width DateTime projection.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClickDateTimeValue {
    pub unix_seconds: i64,
    pub nanosecond: u32,
    pub reserved: u32,
}

/// Fixed-width borrowed scalar input. `reserved` must be zero.
///
/// Null requires `integer == 0` and an empty byte view. Bool uses integer 0/1.
/// I64 uses `integer`. String and Bytes use `bytes` and require integer zero;
/// String bytes must be strict UTF-8. Every input is copied synchronously.
/// Tags declared above but not accepted by `click_value_new` are reserved for
/// their matching core `ClickValueTag` and return `CLICK_ERROR_UNSUPPORTED`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ClickValueInput {
    pub tag: ClickValueTag,
    pub reserved: u32,
    pub integer: i64,
    pub bytes: ClickBytesView,
}

/// Opaque Click-owned semantic value.
pub struct ClickValueHandle {
    value: ClickValue,
}

impl ClickValueHandle {
    /// Transfer one already-owned core value into a fresh ABI owner.
    pub(crate) fn from_native(value: ClickValue) -> *mut Self {
        Box::into_raw(Box::new(Self { value }))
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct ValueBudget {
    nodes: u64,
    bytes: u64,
    max_depth: u64,
}

fn add_budget_at(
    value: &ClickValue,
    initial_depth: u64,
    budget: &mut ValueBudget,
) -> Result<(), ClickResult> {
    let mut pending = vec![(value, initial_depth)];
    while let Some((value, depth)) = pending.pop() {
        if depth > CLICK_VALUE_MAX_DEPTH {
            return Err(CLICK_ERROR_LIMIT_EXCEEDED);
        }
        budget.max_depth = budget.max_depth.max(depth);
        budget.nodes = budget
            .nodes
            .checked_add(1)
            .ok_or(CLICK_ERROR_LIMIT_EXCEEDED)?;
        if budget.nodes > CLICK_VALUE_MAX_NODES {
            return Err(CLICK_ERROR_LIMIT_EXCEEDED);
        }
        budget.bytes = budget
            .bytes
            .checked_add(1)
            .ok_or(CLICK_ERROR_LIMIT_EXCEEDED)?;
        match value {
            ClickValue::String(value) => {
                let len = u64::try_from(value.len()).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?;
                if len > CLICK_VALUE_MAX_SCALAR_BYTES {
                    return Err(CLICK_ERROR_LIMIT_EXCEEDED);
                }
                budget.bytes = budget
                    .bytes
                    .checked_add(len)
                    .ok_or(CLICK_ERROR_LIMIT_EXCEEDED)?;
            }
            ClickValue::Bytes(value) => {
                let len = u64::try_from(value.len()).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?;
                if len > CLICK_VALUE_MAX_SCALAR_BYTES {
                    return Err(CLICK_ERROR_LIMIT_EXCEEDED);
                }
                budget.bytes = budget
                    .bytes
                    .checked_add(len)
                    .ok_or(CLICK_ERROR_LIMIT_EXCEEDED)?;
            }
            ClickValue::List(values) | ClickValue::Tuple(values) => {
                if values.len() as u64 > CLICK_VALUE_MAX_CONTAINER_ITEMS {
                    return Err(CLICK_ERROR_LIMIT_EXCEEDED);
                }
                pending.extend(values.iter().rev().map(|value| (value, depth + 1)));
            }
            ClickValue::Map(entries) => {
                if entries.len() as u64 > CLICK_VALUE_MAX_CONTAINER_ITEMS {
                    return Err(CLICK_ERROR_LIMIT_EXCEEDED);
                }
                for (key, value) in entries.iter().rev() {
                    let len = u64::try_from(key.len()).map_err(|_| CLICK_ERROR_LIMIT_EXCEEDED)?;
                    if len > CLICK_VALUE_MAX_MAP_KEY_BYTES {
                        return Err(CLICK_ERROR_LIMIT_EXCEEDED);
                    }
                    budget.bytes = budget
                        .bytes
                        .checked_add(len)
                        .ok_or(CLICK_ERROR_LIMIT_EXCEEDED)?;
                    pending.push((value, depth + 1));
                }
            }
            _ => {}
        }
        if budget.bytes > CLICK_VALUE_MAX_TOTAL_BYTES {
            return Err(CLICK_ERROR_LIMIT_EXCEEDED);
        }
    }
    Ok(())
}

unsafe fn publish_value(value: ClickValue, out_value: *mut *mut ClickValueHandle) -> ClickResult {
    let owner = ClickValueHandle::from_native(value);
    // SAFETY: The caller supplied a validated writable null owner slot.
    unsafe { out_value.write(owner) };
    CLICK_OK
}

fn bytes_are_empty(view: ClickBytesView) -> bool {
    view.len == 0 && view.data.is_null()
}

unsafe fn decode_input(input: ClickValueInput) -> Result<ClickValue, ClickResult> {
    if input.reserved != 0 {
        return Err(CLICK_ERROR_INVALID_ARGUMENT);
    }
    match input.tag {
        CLICK_VALUE_NULL if input.integer == 0 && bytes_are_empty(input.bytes) => {
            Ok(ClickValue::Null)
        }
        CLICK_VALUE_BOOL if bytes_are_empty(input.bytes) => match input.integer {
            0 => Ok(ClickValue::Bool(false)),
            1 => Ok(ClickValue::Bool(true)),
            _ => Err(CLICK_ERROR_INVALID_ARGUMENT),
        },
        CLICK_VALUE_I64 if bytes_are_empty(input.bytes) => Ok(ClickValue::I64(input.integer)),
        CLICK_VALUE_STRING if input.integer == 0 => {
            // SAFETY: The caller supplies the borrowed view under the public ABI contract.
            let bytes = unsafe { copy_bytes(input.bytes)? };
            let value = String::from_utf8(bytes).map_err(|_| CLICK_ERROR_INVALID_UTF8)?;
            Ok(ClickValue::String(value))
        }
        CLICK_VALUE_BYTES if input.integer == 0 => {
            // SAFETY: The caller supplies the borrowed view under the public ABI contract.
            Ok(ClickValue::Bytes(unsafe { copy_bytes(input.bytes)? }))
        }
        CLICK_VALUE_NULL | CLICK_VALUE_BOOL | CLICK_VALUE_I64 | CLICK_VALUE_STRING
        | CLICK_VALUE_BYTES => Err(CLICK_ERROR_INVALID_ARGUMENT),
        CLICK_VALUE_F64 | CLICK_VALUE_DATETIME | CLICK_VALUE_UUID | CLICK_VALUE_LIST
        | CLICK_VALUE_TUPLE | CLICK_VALUE_MAP => Err(CLICK_ERROR_UNSUPPORTED),
        _ => Err(CLICK_ERROR_INVALID_ARGUMENT),
    }
}

/// Copies one scalar into a Click-owned value.
///
/// # Safety
///
/// `out_value` must be null or point to writable, properly aligned storage for
/// one null `ClickValueHandle *`. A non-null input byte view must be readable
/// for the duration of the call. The bytes are copied before `out_value` is
/// published, so an input view may overlap the owner slot.
#[no_mangle]
pub unsafe extern "C" fn click_value_new(
    input: ClickValueInput,
    out_value: *mut *mut ClickValueHandle,
) -> ClickResult {
    if out_value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller promises one initialized, writable pointer slot.
    if unsafe { !(*out_value).is_null() } {
        return CLICK_ERROR_INVALID_STATE;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    contain_panic(|| {
        // SAFETY: The borrowed descriptor is valid for this synchronous call.
        let value = match unsafe { decode_input(input) } {
            Ok(value) => value,
            Err(error) => return error,
        };
        let owner = ClickValueHandle::from_native(value);
        // SAFETY: The caller supplied the validated writable null slot.
        unsafe { out_value.write(owner) };
        CLICK_OK
    })
}

unsafe fn prepare_value_output(out_value: *mut *mut ClickValueHandle) -> Result<(), ClickResult> {
    // SAFETY: This forwards the public value owner-slot contract.
    unsafe { crate::require_null_output(out_value)? };
    if crate::callback_entry_is_reentrant() {
        return Err(crate::CLICK_ERROR_CALLBACK);
    }
    Ok(())
}

/// Constructs a canonical IEEE-754 binary64 value from its wire bits.
/// Every NaN payload is canonicalized by Click semantics.
///
/// # Safety
///
/// `out_value` must point to one writable null owner slot.
#[no_mangle]
pub unsafe extern "C" fn click_value_new_f64_bits(
    bits: u64,
    out_value: *mut *mut ClickValueHandle,
) -> ClickResult {
    // SAFETY: This forwards the public value owner-slot contract.
    if let Err(error) = unsafe { prepare_value_output(out_value) } {
        return error;
    }
    contain_panic(|| {
        // SAFETY: The caller supplied the validated null owner slot.
        unsafe { publish_value(ClickValue::f64(f64::from_bits(bits)), out_value) }
    })
}

/// Constructs one validated UTC DateTime semantic value.
///
/// # Safety
///
/// `out_value` must point to one writable null owner slot.
#[no_mangle]
pub unsafe extern "C" fn click_value_new_datetime(
    input: ClickDateTimeValue,
    out_value: *mut *mut ClickValueHandle,
) -> ClickResult {
    // SAFETY: This forwards the public value owner-slot contract.
    if let Err(error) = unsafe { prepare_value_output(out_value) } {
        return error;
    }
    contain_panic(|| {
        if input.reserved != 0 {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        let value = match ClickDateTime::new(input.unix_seconds, input.nanosecond) {
            Ok(value) => ClickValue::DateTime(value),
            Err(_) => return CLICK_ERROR_INVALID_ARGUMENT,
        };
        // SAFETY: The caller supplied the validated null owner slot.
        unsafe { publish_value(value, out_value) }
    })
}

/// Copies exactly 16 RFC 4122/network-order bytes into one UUID value.
///
/// # Safety
///
/// `bytes` is borrowed for this call. `out_value` must point to one writable
/// null owner slot; publication occurs only after the input has been copied.
#[no_mangle]
pub unsafe extern "C" fn click_value_new_uuid(
    bytes: ClickBytesView,
    out_value: *mut *mut ClickValueHandle,
) -> ClickResult {
    // SAFETY: This forwards the public value owner-slot contract.
    if let Err(error) = unsafe { prepare_value_output(out_value) } {
        return error;
    }
    contain_panic(|| {
        if bytes.len != 16 {
            return CLICK_ERROR_INVALID_ARGUMENT;
        }
        // SAFETY: The caller supplies the bounded borrowed view for this call.
        let bytes = match unsafe { copy_bytes(bytes) } {
            Ok(bytes) => bytes,
            Err(error) => return error,
        };
        let mut uuid = [0_u8; 16];
        uuid.copy_from_slice(&bytes);
        // SAFETY: The caller supplied the validated null owner slot.
        unsafe { publish_value(ClickValue::Uuid(uuid), out_value) }
    })
}

/// Clones borrowed value owners into a bounded List or Tuple.
///
/// # Safety
///
/// `items` must be null when `items_len` is zero or point to `items_len` live
/// borrowed value pointers from this exact library. The pointer array and all
/// values remain borrowed for the call. `out_value` is one writable null owner
/// slot and must not overlap a value owner object.
#[no_mangle]
pub unsafe extern "C" fn click_value_new_sequence(
    tag: ClickValueTag,
    items: *const *const ClickValueHandle,
    items_len: u64,
    out_value: *mut *mut ClickValueHandle,
) -> ClickResult {
    // SAFETY: This forwards the public value owner-slot contract.
    if let Err(error) = unsafe { prepare_value_output(out_value) } {
        return error;
    }
    if tag != CLICK_VALUE_LIST && tag != CLICK_VALUE_TUPLE {
        return CLICK_ERROR_INVALID_ARGUMENT;
    }
    if items_len > CLICK_VALUE_MAX_CONTAINER_ITEMS || items_len > isize::MAX as u64 {
        return CLICK_ERROR_LIMIT_EXCEEDED;
    }
    if items.is_null() && items_len != 0 {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        let len = match usize::try_from(items_len) {
            Ok(len) => len,
            Err(_) => return CLICK_ERROR_LIMIT_EXCEEDED,
        };
        let borrowed = if len == 0 {
            &[]
        } else {
            // SAFETY: The public contract supplies the already-bounded array.
            unsafe { std::slice::from_raw_parts(items, len) }
        };
        let mut budget = ValueBudget {
            nodes: 1,
            bytes: 1,
            max_depth: 1,
        };
        for item in borrowed {
            if item.is_null() {
                return CLICK_ERROR_NULL_ARGUMENT;
            }
            // SAFETY: Every non-null item is a live borrowed library owner.
            if let Err(error) = add_budget_at(unsafe { &(**item).value }, 2, &mut budget) {
                return error;
            }
        }
        let values = borrowed
            .iter()
            .map(|item| {
                // SAFETY: Every item was validated above and stays borrowed.
                unsafe { (**item).value.clone() }
            })
            .collect();
        let value = if tag == CLICK_VALUE_LIST {
            ClickValue::List(values)
        } else {
            ClickValue::Tuple(values)
        };
        // SAFETY: The caller supplied the validated null owner slot.
        unsafe { publish_value(value, out_value) }
    })
}

/// Clones a bounded borrowed entry array into an insertion-ordered map.
/// Duplicate UTF-8 keys reject the whole construction transactionally.
///
/// # Safety
///
/// `entries` must be null when `entries_len` is zero or point to that many
/// readable `ClickMapEntryInput` values. Every value pointer must be a live
/// owner from this exact library. `out_value` is one writable null owner slot.
#[no_mangle]
pub unsafe extern "C" fn click_value_new_map(
    entries: *const ClickMapEntryInput,
    entries_len: u64,
    out_value: *mut *mut ClickValueHandle,
) -> ClickResult {
    // SAFETY: This forwards the public value owner-slot contract.
    if let Err(error) = unsafe { prepare_value_output(out_value) } {
        return error;
    }
    if entries_len > CLICK_VALUE_MAX_CONTAINER_ITEMS || entries_len > isize::MAX as u64 {
        return CLICK_ERROR_LIMIT_EXCEEDED;
    }
    if entries.is_null() && entries_len != 0 {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        let len = match usize::try_from(entries_len) {
            Ok(len) => len,
            Err(_) => return CLICK_ERROR_LIMIT_EXCEEDED,
        };
        let entries = if len == 0 {
            &[]
        } else {
            // SAFETY: The public contract supplies the already-bounded array.
            unsafe { std::slice::from_raw_parts(entries, len) }
        };
        let mut keys = HashSet::with_capacity(entries.len());
        let mut key_bytes = 0_u64;
        let mut budget = ValueBudget {
            nodes: 1,
            bytes: 1,
            max_depth: 1,
        };
        for entry in entries {
            if entry.reserved != [0; 2] {
                return CLICK_ERROR_INVALID_ARGUMENT;
            }
            if entry.key.len > CLICK_VALUE_MAX_MAP_KEY_BYTES || entry.key.len > isize::MAX as u64 {
                return CLICK_ERROR_LIMIT_EXCEEDED;
            }
            if entry.key.data.is_null() && entry.key.len != 0 {
                return CLICK_ERROR_NULL_ARGUMENT;
            }
            key_bytes = match key_bytes.checked_add(entry.key.len) {
                Some(value) if value <= CLICK_VALUE_MAX_TOTAL_BYTES => value,
                _ => return CLICK_ERROR_LIMIT_EXCEEDED,
            };
            let key = if entry.key.len == 0 {
                ""
            } else {
                let key_len = match usize::try_from(entry.key.len) {
                    Ok(value) => value,
                    Err(_) => return CLICK_ERROR_LIMIT_EXCEEDED,
                };
                // SAFETY: The entry key range is bounded and borrowed for this call.
                let bytes = unsafe { std::slice::from_raw_parts(entry.key.data, key_len) };
                match std::str::from_utf8(bytes) {
                    Ok(value) => value,
                    Err(_) => return CLICK_ERROR_INVALID_UTF8,
                }
            };
            if !keys.insert(key) {
                return CLICK_ERROR_INVALID_ARGUMENT;
            }
            if entry.value.is_null() {
                return CLICK_ERROR_NULL_ARGUMENT;
            }
            // SAFETY: The value is a live borrowed library owner.
            if let Err(error) = add_budget_at(unsafe { &(*entry.value).value }, 2, &mut budget) {
                return error;
            }
        }
        if !matches!(
            budget.bytes.checked_add(key_bytes),
            Some(value) if value <= CLICK_VALUE_MAX_TOTAL_BYTES
        ) {
            return CLICK_ERROR_LIMIT_EXCEEDED;
        }
        let mut owned = Vec::with_capacity(entries.len());
        for entry in entries {
            // SAFETY: Key and value were completely preflighted above.
            let key = match unsafe { crate::copy_str(entry.key) } {
                Ok(value) => value,
                Err(error) => return error,
            };
            // SAFETY: The value remains a live borrowed library owner.
            owned.push((key, unsafe { (*entry.value).value.clone() }));
        }
        let value = match ClickValue::map(owned) {
            Ok(value) => value,
            Err(_) => return CLICK_ERROR_INVALID_ARGUMENT,
        };
        // SAFETY: The caller supplied the validated null owner slot.
        unsafe { publish_value(value, out_value) }
    })
}

/// Returns the frozen scalar tag. `out_tag` is initialized to zero on failure.
///
/// # Safety
///
/// `value` must point to a live value from this exact library. `out_tag` must
/// be null or point to writable, properly aligned `ClickValueTag` storage.
#[no_mangle]
pub unsafe extern "C" fn click_value_tag(
    value: *const ClickValueHandle,
    out_tag: *mut ClickValueTag,
) -> ClickResult {
    if out_tag.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable output storage.
    unsafe { out_tag.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live library-owned handle.
        let tag = match unsafe { &(*value).value } {
            ClickValue::Null => CLICK_VALUE_NULL,
            ClickValue::Bool(_) => CLICK_VALUE_BOOL,
            ClickValue::I64(_) => CLICK_VALUE_I64,
            ClickValue::F64(_) => CLICK_VALUE_F64,
            ClickValue::String(_) => CLICK_VALUE_STRING,
            ClickValue::Bytes(_) => CLICK_VALUE_BYTES,
            ClickValue::DateTime(_) => CLICK_VALUE_DATETIME,
            ClickValue::Uuid(_) => CLICK_VALUE_UUID,
            ClickValue::List(_) => CLICK_VALUE_LIST,
            ClickValue::Tuple(_) => CLICK_VALUE_TUPLE,
            ClickValue::Map(_) => CLICK_VALUE_MAP,
            ClickValue::Unset => return CLICK_ERROR_INVALID_STATE,
        };
        // SAFETY: The caller supplied writable output storage.
        unsafe { out_tag.write(tag) };
        CLICK_OK
    })
}

/// Reads a Bool value as exact wire byte 0 or 1.
///
/// # Safety
///
/// `value` must point to a live value from this exact library. `out_value`
/// must be null or point to writable, properly aligned byte storage.
#[no_mangle]
pub unsafe extern "C" fn click_value_get_bool(
    value: *const ClickValueHandle,
    out_value: *mut u8,
) -> ClickResult {
    if out_value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable output storage.
    unsafe { out_value.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live library-owned handle.
        let ClickValue::Bool(value) = (unsafe { &(*value).value }) else {
            return CLICK_ERROR_INVALID_STATE;
        };
        // SAFETY: The caller supplied writable output storage.
        unsafe { out_value.write(u8::from(*value)) };
        CLICK_OK
    })
}

/// Reads an I64 value.
///
/// # Safety
///
/// `value` must point to a live value from this exact library. `out_value`
/// must be null or point to writable, properly aligned i64 storage.
#[no_mangle]
pub unsafe extern "C" fn click_value_get_i64(
    value: *const ClickValueHandle,
    out_value: *mut i64,
) -> ClickResult {
    if out_value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable output storage.
    unsafe { out_value.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live library-owned handle.
        let ClickValue::I64(value) = (unsafe { &(*value).value }) else {
            return CLICK_ERROR_INVALID_STATE;
        };
        // SAFETY: The caller supplied writable output storage.
        unsafe { out_value.write(*value) };
        CLICK_OK
    })
}

/// Reads canonical IEEE-754 binary64 bits.
///
/// # Safety
///
/// `value` must point to a live value; `out_bits` must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn click_value_get_f64_bits(
    value: *const ClickValueHandle,
    out_bits: *mut u64,
) -> ClickResult {
    if out_bits.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable scalar output storage.
    unsafe { out_bits.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live library-owned handle.
        let ClickValue::F64(value) = (unsafe { &(*value).value }) else {
            return CLICK_ERROR_INVALID_STATE;
        };
        // SAFETY: The caller supplied writable scalar output storage.
        unsafe { out_bits.write(value.bits()) };
        CLICK_OK
    })
}

/// Reads a DateTime value into a fixed-width projection.
///
/// # Safety
///
/// `value` must point to a live value; `out_datetime` must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn click_value_get_datetime(
    value: *const ClickValueHandle,
    out_datetime: *mut ClickDateTimeValue,
) -> ClickResult {
    if out_datetime.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable output storage.
    unsafe { out_datetime.write(ClickDateTimeValue::default()) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live library-owned handle.
        let ClickValue::DateTime(value) = (unsafe { &(*value).value }) else {
            return CLICK_ERROR_INVALID_STATE;
        };
        let output = ClickDateTimeValue {
            unix_seconds: value.unix_seconds(),
            nanosecond: value.nanosecond(),
            reserved: 0,
        };
        // SAFETY: The caller supplied writable output storage.
        unsafe { out_datetime.write(output) };
        CLICK_OK
    })
}

unsafe fn copy_payload(
    value: *const ClickValueHandle,
    expected_tag: ClickValueTag,
    out_buffer: *mut ClickBuffer,
) -> ClickResult {
    if out_buffer.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplies initialized writable storage.
    if unsafe { !(*out_buffer).data.is_null() || (*out_buffer).len != 0 } {
        return CLICK_ERROR_INVALID_STATE;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live library-owned handle.
        let bytes = match (expected_tag, unsafe { &(*value).value }) {
            (CLICK_VALUE_STRING, ClickValue::String(value)) => value.as_bytes().to_vec(),
            (CLICK_VALUE_BYTES, ClickValue::Bytes(value)) => value.clone(),
            (CLICK_VALUE_UUID, ClickValue::Uuid(value)) => value.to_vec(),
            _ => return CLICK_ERROR_INVALID_STATE,
        };
        // SAFETY: The caller supplied a validated writable neutral owner.
        unsafe { out_buffer.write(ClickBuffer::from_vec(bytes)) };
        CLICK_OK
    })
}

/// Copies a String value's UTF-8 bytes to a Click-owned buffer.
///
/// # Safety
///
/// `value` must point to a live value from this exact library. `out_buffer`
/// must point to one neutral `ClickBuffer` and must not alias `value`.
#[no_mangle]
pub unsafe extern "C" fn click_value_copy_string(
    value: *const ClickValueHandle,
    out_buffer: *mut ClickBuffer,
) -> ClickResult {
    // SAFETY: This forwards the same public handle/output contract.
    unsafe { copy_payload(value, CLICK_VALUE_STRING, out_buffer) }
}

/// Copies a Bytes value to a Click-owned buffer.
///
/// # Safety
///
/// `value` must point to a live value from this exact library. `out_buffer`
/// must point to one neutral `ClickBuffer` and must not alias `value`.
#[no_mangle]
pub unsafe extern "C" fn click_value_copy_bytes(
    value: *const ClickValueHandle,
    out_buffer: *mut ClickBuffer,
) -> ClickResult {
    // SAFETY: This forwards the same public handle/output contract.
    unsafe { copy_payload(value, CLICK_VALUE_BYTES, out_buffer) }
}

/// Copies a UUID value's 16 RFC 4122/network-order bytes.
///
/// # Safety
///
/// `value` must point to a live value. `out_buffer` must point to one neutral
/// `ClickBuffer` and must not alias `value`.
#[no_mangle]
pub unsafe extern "C" fn click_value_copy_uuid(
    value: *const ClickValueHandle,
    out_buffer: *mut ClickBuffer,
) -> ClickResult {
    // SAFETY: This forwards the same public handle/output contract.
    unsafe { copy_payload(value, CLICK_VALUE_UUID, out_buffer) }
}

/// Returns the number of entries in a List, Tuple, or Map.
///
/// # Safety
///
/// `value` must point to a live value; `out_len` must be writable when non-null.
#[no_mangle]
pub unsafe extern "C" fn click_value_container_len(
    value: *const ClickValueHandle,
    out_len: *mut u64,
) -> ClickResult {
    if out_len.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplied writable scalar output storage.
    unsafe { out_len.write(0) };
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        // SAFETY: The caller promises a live library-owned handle.
        let len = match unsafe { &(*value).value } {
            ClickValue::List(values) | ClickValue::Tuple(values) => values.len(),
            ClickValue::Map(entries) => entries.len(),
            _ => return CLICK_ERROR_INVALID_STATE,
        };
        // SAFETY: The caller supplied writable scalar output storage.
        unsafe { out_len.write(len as u64) };
        CLICK_OK
    })
}

unsafe fn copy_nested_value(
    value: *const ClickValueHandle,
    index: u64,
    map_only: bool,
    out_value: *mut *mut ClickValueHandle,
) -> ClickResult {
    // SAFETY: This forwards the public value owner-slot contract.
    if let Err(error) = unsafe { prepare_value_output(out_value) } {
        return error;
    }
    if value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        let index = match usize::try_from(index) {
            Ok(index) => index,
            Err(_) => return CLICK_ERROR_LIMIT_EXCEEDED,
        };
        // SAFETY: The caller promises a live library-owned handle.
        let nested = match (map_only, unsafe { &(*value).value }) {
            (false, ClickValue::List(values) | ClickValue::Tuple(values)) => values.get(index),
            (true, ClickValue::Map(entries)) => entries.get(index).map(|entry| &entry.1),
            _ => return CLICK_ERROR_INVALID_STATE,
        };
        let Some(nested) = nested else {
            return CLICK_ERROR_INVALID_ARGUMENT;
        };
        // SAFETY: The caller supplied the validated null owner slot.
        unsafe { publish_value(nested.clone(), out_value) }
    })
}

/// Copies one List or Tuple item into a fresh value owner.
///
/// # Safety
///
/// `value` must point to a live List/Tuple. `out_value` must point to one null
/// owner slot and must not overlap the input owner object.
#[no_mangle]
pub unsafe extern "C" fn click_value_copy_item(
    value: *const ClickValueHandle,
    index: u64,
    out_value: *mut *mut ClickValueHandle,
) -> ClickResult {
    // SAFETY: This forwards the same public borrowed/owned contract.
    unsafe { copy_nested_value(value, index, false, out_value) }
}

/// Copies one Map entry's value into a fresh value owner.
///
/// # Safety
///
/// `value` must point to a live Map. `out_value` must point to one null owner
/// slot and must not overlap the input owner object.
#[no_mangle]
pub unsafe extern "C" fn click_value_copy_map_value(
    value: *const ClickValueHandle,
    index: u64,
    out_value: *mut *mut ClickValueHandle,
) -> ClickResult {
    // SAFETY: This forwards the same public borrowed/owned contract.
    unsafe { copy_nested_value(value, index, true, out_value) }
}

/// Copies one Map entry's UTF-8 key into a Click-owned buffer.
///
/// # Safety
///
/// `value` must point to a live Map. `out_buffer` must point to one neutral
/// buffer owner and must not alias the input owner object.
#[no_mangle]
pub unsafe extern "C" fn click_value_copy_map_key(
    value: *const ClickValueHandle,
    index: u64,
    out_buffer: *mut ClickBuffer,
) -> ClickResult {
    if out_buffer.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The caller supplies initialized writable output storage.
    if unsafe { !(*out_buffer).data.is_null() || (*out_buffer).len != 0 } {
        return CLICK_ERROR_INVALID_STATE;
    }
    if crate::callback_entry_is_reentrant() {
        return crate::CLICK_ERROR_CALLBACK;
    }
    if value.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    contain_panic(|| {
        let index = match usize::try_from(index) {
            Ok(index) => index,
            Err(_) => return CLICK_ERROR_LIMIT_EXCEEDED,
        };
        // SAFETY: The caller promises a live library-owned handle.
        let ClickValue::Map(entries) = (unsafe { &(*value).value }) else {
            return CLICK_ERROR_INVALID_STATE;
        };
        let Some((key, _)) = entries.get(index) else {
            return CLICK_ERROR_INVALID_ARGUMENT;
        };
        // SAFETY: The caller supplied the validated neutral owner.
        unsafe { out_buffer.write(ClickBuffer::from_vec(key.as_bytes().to_vec())) };
        CLICK_OK
    })
}

/// Consumes one Click-owned value and nulls the caller's owner slot.
///
/// # Safety
///
/// `value` must be null or point to writable, properly aligned storage holding
/// null or exactly one live owner returned by this exact library.
#[no_mangle]
pub unsafe extern "C" fn click_value_destroy(value: *mut *mut ClickValueHandle) {
    if crate::callback_entry_is_reentrant() {
        return;
    }
    if value.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: The caller promises one writable owner slot.
        let owned = unsafe { value.replace(ptr::null_mut()) };
        if !owned.is_null() {
            // SAFETY: The pointer is the unique live owner from `click_value_new`.
            unsafe { drop(Box::from_raw(owned)) };
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CLICK_ERROR_LIMIT_EXCEEDED;

    #[test]
    fn wire_tags_match_every_core_click_value_tag() {
        use click::ClickValueTag as CoreTag;

        assert_eq!(CLICK_VALUE_NULL, CoreTag::Null as u32);
        assert_eq!(CLICK_VALUE_BOOL, CoreTag::Bool as u32);
        assert_eq!(CLICK_VALUE_I64, CoreTag::I64 as u32);
        assert_eq!(CLICK_VALUE_F64, CoreTag::F64 as u32);
        assert_eq!(CLICK_VALUE_STRING, CoreTag::String as u32);
        assert_eq!(CLICK_VALUE_BYTES, CoreTag::Bytes as u32);
        assert_eq!(CLICK_VALUE_DATETIME, CoreTag::DateTime as u32);
        assert_eq!(CLICK_VALUE_UUID, CoreTag::Uuid as u32);
        assert_eq!(CLICK_VALUE_LIST, CoreTag::List as u32);
        assert_eq!(CLICK_VALUE_TUPLE, CoreTag::Tuple as u32);
        assert_eq!(CLICK_VALUE_MAP, CoreTag::Map as u32);
    }

    fn input(tag: ClickValueTag, integer: i64, bytes: &[u8]) -> ClickValueInput {
        ClickValueInput {
            tag,
            reserved: 0,
            integer,
            bytes: ClickBytesView {
                data: if bytes.is_empty() {
                    ptr::null()
                } else {
                    bytes.as_ptr()
                },
                len: bytes.len() as u64,
            },
        }
    }

    #[test]
    fn scalars_round_trip_and_destroy_is_idempotent() {
        let cases = [
            input(CLICK_VALUE_NULL, 0, &[]),
            input(CLICK_VALUE_BOOL, 1, &[]),
            input(CLICK_VALUE_I64, -42, &[]),
            input(CLICK_VALUE_STRING, 0, "hé\0".as_bytes()),
            input(CLICK_VALUE_BYTES, 0, b"a\0b"),
        ];
        for case in cases {
            let mut value = ptr::null_mut();
            assert_eq!(unsafe { click_value_new(case, &mut value) }, CLICK_OK);
            assert!(!value.is_null());
            let mut tag = 0;
            assert_eq!(unsafe { click_value_tag(value, &mut tag) }, CLICK_OK);
            assert_eq!(tag, case.tag);
            unsafe { click_value_destroy(&mut value) };
            assert!(value.is_null());
            unsafe { click_value_destroy(&mut value) };
        }
    }

    #[test]
    fn malformed_unknown_and_wrong_tag_receipts_are_transactional() {
        let mut value = ptr::null_mut();
        assert_eq!(
            unsafe { click_value_new(input(999, 0, &[]), &mut value) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert!(value.is_null());
        assert_eq!(
            unsafe { click_value_new(input(CLICK_VALUE_BOOL, 2, &[]), &mut value) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let mut reserved = input(CLICK_VALUE_NULL, 0, &[]);
        reserved.reserved = 1;
        assert_eq!(
            unsafe { click_value_new(reserved, &mut value) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert_eq!(
            unsafe { click_value_new(input(CLICK_VALUE_NULL, 1, &[]), &mut value) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert_eq!(
            unsafe { click_value_new(input(CLICK_VALUE_BOOL, 0, b"inactive"), &mut value) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert_eq!(
            unsafe { click_value_new(input(CLICK_VALUE_F64, 0, &[]), &mut value) },
            CLICK_ERROR_UNSUPPORTED
        );
        let invalid_utf8 = [0xff];
        assert_eq!(
            unsafe { click_value_new(input(CLICK_VALUE_STRING, 0, &invalid_utf8), &mut value,) },
            CLICK_ERROR_INVALID_UTF8
        );
        assert_eq!(
            unsafe { click_value_new(input(CLICK_VALUE_I64, 7, &[]), &mut value) },
            CLICK_OK
        );
        let mut tag = 99;
        assert_eq!(
            unsafe { click_value_tag(ptr::null(), &mut tag) },
            CLICK_ERROR_NULL_ARGUMENT
        );
        assert_eq!(tag, 0);
        assert_eq!(
            unsafe { click_value_tag(value, ptr::null_mut()) },
            CLICK_ERROR_NULL_ARGUMENT
        );
        let mut boolean = 9;
        assert_eq!(
            unsafe { click_value_get_bool(value, &mut boolean) },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(boolean, 0);
        assert_eq!(
            unsafe { click_value_get_i64(value, ptr::null_mut()) },
            CLICK_ERROR_NULL_ARGUMENT
        );
        let mut copied = ClickBuffer::default();
        assert_eq!(
            unsafe { click_value_copy_string(value, &mut copied) },
            CLICK_ERROR_INVALID_STATE
        );
        assert!(copied.data.is_null());
        assert_eq!(copied.len, 0);
        copied = ClickBuffer::from_vec(vec![1]);
        let live_data = copied.data;
        assert_eq!(
            unsafe { click_value_copy_bytes(value, &mut copied) },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(copied.data, live_data);
        unsafe { crate::click_buffer_free(&mut copied) };
        let original = value;
        assert_eq!(
            unsafe { click_value_new(input(CLICK_VALUE_NULL, 0, &[]), &mut value) },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(value, original);
        unsafe { click_value_destroy(&mut value) };

        let mut null_nonzero = input(CLICK_VALUE_BYTES, 0, &[]);
        null_nonzero.bytes.len = 1;
        assert_eq!(
            unsafe { click_value_new(null_nonzero, &mut value) },
            CLICK_ERROR_NULL_ARGUMENT
        );
        let mut oversized = input(CLICK_VALUE_BYTES, 0, &[]);
        oversized.bytes.data = ptr::dangling();
        oversized.bytes.len = crate::CLICK_MAX_BORROWED_BYTES + 1;
        assert_eq!(
            unsafe { click_value_new(oversized, &mut value) },
            CLICK_ERROR_LIMIT_EXCEEDED
        );
        assert!(value.is_null());
    }

    #[test]
    fn input_bytes_may_overlap_owner_slot_because_publication_is_last() {
        let mut value: *mut ClickValueHandle = ptr::null_mut();
        let input = ClickValueInput {
            tag: CLICK_VALUE_BYTES,
            reserved: 0,
            integer: 0,
            bytes: ClickBytesView {
                data: ptr::addr_of!(value).cast(),
                len: std::mem::size_of_val(&value) as u64,
            },
        };
        assert_eq!(unsafe { click_value_new(input, &mut value) }, CLICK_OK);
        let mut copied = ClickBuffer::default();
        assert_eq!(
            unsafe { click_value_copy_bytes(value, &mut copied) },
            CLICK_OK
        );
        assert_eq!(copied.len, std::mem::size_of_val(&value) as u64);
        assert!(
            unsafe { std::slice::from_raw_parts(copied.data, copied.len as usize) }
                .iter()
                .all(|byte| *byte == 0)
        );
        unsafe {
            crate::click_buffer_free(&mut copied);
            click_value_destroy(&mut value);
        }
    }

    #[test]
    fn extended_scalars_and_composites_round_trip_with_owned_copies() {
        let mut float = ptr::null_mut();
        assert_eq!(
            unsafe { click_value_new_f64_bits(f64::NAN.to_bits(), &mut float) },
            CLICK_OK
        );
        let mut float_bits = 0;
        assert_eq!(
            unsafe { click_value_get_f64_bits(float, &mut float_bits) },
            CLICK_OK
        );
        assert_eq!(float_bits, click::value::CANONICAL_NAN_BITS);

        let datetime_input = ClickDateTimeValue {
            unix_seconds: 1_700_000_000,
            nanosecond: 123_456_789,
            reserved: 0,
        };
        let mut datetime = ptr::null_mut();
        assert_eq!(
            unsafe { click_value_new_datetime(datetime_input, &mut datetime) },
            CLICK_OK
        );
        let mut datetime_output = ClickDateTimeValue::default();
        assert_eq!(
            unsafe { click_value_get_datetime(datetime, &mut datetime_output) },
            CLICK_OK
        );
        assert_eq!(datetime_output, datetime_input);

        let uuid_bytes = [
            0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 1, 2, 3, 4, 5, 6, 7, 8,
        ];
        let mut uuid = ptr::null_mut();
        assert_eq!(
            unsafe {
                click_value_new_uuid(
                    ClickBytesView {
                        data: uuid_bytes.as_ptr(),
                        len: uuid_bytes.len() as u64,
                    },
                    &mut uuid,
                )
            },
            CLICK_OK
        );
        let mut uuid_output = ClickBuffer::default();
        assert_eq!(
            unsafe { click_value_copy_uuid(uuid, &mut uuid_output) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { std::slice::from_raw_parts(uuid_output.data, uuid_output.len as usize) },
            uuid_bytes
        );

        let sequence_items = [float.cast_const(), datetime.cast_const(), uuid.cast_const()];
        let mut tuple = ptr::null_mut();
        assert_eq!(
            unsafe {
                click_value_new_sequence(
                    CLICK_VALUE_TUPLE,
                    sequence_items.as_ptr(),
                    sequence_items.len() as u64,
                    &mut tuple,
                )
            },
            CLICK_OK
        );
        let mut count = 0;
        assert_eq!(
            unsafe { click_value_container_len(tuple, &mut count) },
            CLICK_OK
        );
        assert_eq!(count, 3);
        let mut copied_datetime = ptr::null_mut();
        assert_eq!(
            unsafe { click_value_copy_item(tuple, 1, &mut copied_datetime) },
            CLICK_OK
        );
        let mut copied_tag = 0;
        assert_eq!(
            unsafe { click_value_tag(copied_datetime, &mut copied_tag) },
            CLICK_OK
        );
        assert_eq!(copied_tag, CLICK_VALUE_DATETIME);

        let key_a = b"first";
        let key_b = "second-\u{00e9}".as_bytes();
        let entries = [
            ClickMapEntryInput {
                key: crate::ClickStr {
                    data: key_a.as_ptr(),
                    len: key_a.len() as u64,
                },
                value: tuple,
                reserved: [0; 2],
            },
            ClickMapEntryInput {
                key: crate::ClickStr {
                    data: key_b.as_ptr(),
                    len: key_b.len() as u64,
                },
                value: uuid,
                reserved: [0; 2],
            },
        ];
        let mut map = ptr::null_mut();
        assert_eq!(
            unsafe { click_value_new_map(entries.as_ptr(), entries.len() as u64, &mut map) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_value_container_len(map, &mut count) },
            CLICK_OK
        );
        assert_eq!(count, 2);
        let mut key_output = ClickBuffer::default();
        assert_eq!(
            unsafe { click_value_copy_map_key(map, 1, &mut key_output) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { std::slice::from_raw_parts(key_output.data, key_output.len as usize) },
            key_b
        );
        let mut copied_tuple = ptr::null_mut();
        assert_eq!(
            unsafe { click_value_copy_map_value(map, 0, &mut copied_tuple) },
            CLICK_OK
        );
        assert_eq!(
            unsafe { click_value_container_len(copied_tuple, &mut count) },
            CLICK_OK
        );
        assert_eq!(count, 3);

        unsafe {
            crate::click_buffer_free(&mut uuid_output);
            crate::click_buffer_free(&mut key_output);
            click_value_destroy(&mut copied_tuple);
            click_value_destroy(&mut map);
            click_value_destroy(&mut copied_datetime);
            click_value_destroy(&mut tuple);
            click_value_destroy(&mut uuid);
            click_value_destroy(&mut datetime);
            click_value_destroy(&mut float);
        }
    }

    #[test]
    fn composite_constructors_reject_malformed_inputs_transactionally() {
        let mut scalar = ptr::null_mut();
        assert_eq!(
            unsafe { click_value_new(input(CLICK_VALUE_I64, 7, &[]), &mut scalar) },
            CLICK_OK
        );
        let mut output = ptr::null_mut();
        assert_eq!(
            unsafe { click_value_new_sequence(CLICK_VALUE_MAP, ptr::null(), 0, &mut output,) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert!(output.is_null());
        assert_eq!(
            unsafe {
                click_value_new_sequence(
                    CLICK_VALUE_LIST,
                    ptr::dangling(),
                    CLICK_VALUE_MAX_CONTAINER_ITEMS + 1,
                    &mut output,
                )
            },
            CLICK_ERROR_LIMIT_EXCEEDED
        );
        assert!(output.is_null());
        let duplicate = b"same";
        let entries = [
            ClickMapEntryInput {
                key: crate::ClickStr {
                    data: duplicate.as_ptr(),
                    len: duplicate.len() as u64,
                },
                value: scalar,
                reserved: [0; 2],
            },
            ClickMapEntryInput {
                key: crate::ClickStr {
                    data: duplicate.as_ptr(),
                    len: duplicate.len() as u64,
                },
                value: scalar,
                reserved: [0; 2],
            },
        ];
        assert_eq!(
            unsafe { click_value_new_map(entries.as_ptr(), entries.len() as u64, &mut output) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        assert!(output.is_null());
        let mut reserved = entries[0];
        reserved.reserved[0] = 1;
        assert_eq!(
            unsafe { click_value_new_map(&reserved, 1, &mut output) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let invalid_utf8 = [0xff];
        let invalid = ClickMapEntryInput {
            key: crate::ClickStr {
                data: invalid_utf8.as_ptr(),
                len: 1,
            },
            value: scalar,
            reserved: [0; 2],
        };
        assert_eq!(
            unsafe { click_value_new_map(&invalid, 1, &mut output) },
            CLICK_ERROR_INVALID_UTF8
        );
        let invalid_datetime = ClickDateTimeValue {
            nanosecond: 1_000_000_000,
            ..ClickDateTimeValue::default()
        };
        assert_eq!(
            unsafe { click_value_new_datetime(invalid_datetime, &mut output) },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let short_uuid = [0_u8; 15];
        assert_eq!(
            unsafe {
                click_value_new_uuid(
                    ClickBytesView {
                        data: short_uuid.as_ptr(),
                        len: short_uuid.len() as u64,
                    },
                    &mut output,
                )
            },
            CLICK_ERROR_INVALID_ARGUMENT
        );
        let live = scalar;
        output = scalar;
        assert_eq!(
            unsafe { click_value_new_f64_bits(0, &mut output) },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(output, live);
        unsafe { click_value_destroy(&mut scalar) };
    }
}
