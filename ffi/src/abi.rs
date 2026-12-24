use std::mem::{align_of, size_of, MaybeUninit};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;

pub const CLICK_ABI_MAJOR: u32 = 1;
pub const CLICK_ABI_MINOR: u32 = 0;
pub const CLICK_SNAPSHOT_MAJOR: u32 = 1;
pub const CLICK_SNAPSHOT_MINOR: u32 = 0;

pub const CLICK_FEATURE_OWNED_BUFFERS: u64 = 1 << 0;
pub const CLICK_FEATURE_VALUES: u64 = 1 << 1;
pub const CLICK_FEATURE_COMMAND_GRAPHS: u64 = 1 << 2;
pub const CLICK_FEATURE_SNAPSHOTS: u64 = 1 << 3;
pub const CLICK_FEATURE_INVOCATION: u64 = 1 << 4;
pub const CLICK_FEATURE_COMMAND_CALLBACKS: u64 = 1 << 5;
pub const CLICK_FEATURE_PARAMETER_DESCRIPTORS: u64 = 1 << 6;
pub const CLICK_FEATURE_RENDER_SLOTS: u64 = 1 << 7;

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClickResult(pub u32);

pub const CLICK_OK: ClickResult = ClickResult(0);
pub const CLICK_ERROR_NULL_ARGUMENT: ClickResult = ClickResult(1);
pub const CLICK_ERROR_INVALID_ARGUMENT: ClickResult = ClickResult(2);
pub const CLICK_ERROR_INVALID_UTF8: ClickResult = ClickResult(3);
pub const CLICK_ERROR_INVALID_STATE: ClickResult = ClickResult(4);
pub const CLICK_ERROR_LIMIT_EXCEEDED: ClickResult = ClickResult(5);
pub const CLICK_ERROR_UNSUPPORTED: ClickResult = ClickResult(6);
pub const CLICK_ERROR_CALLBACK: ClickResult = ClickResult(7);
pub const CLICK_ERROR_HOST: ClickResult = ClickResult(8);
pub const CLICK_ERROR_SNAPSHOT: ClickResult = ClickResult(9);
pub const CLICK_ERROR_PANIC: ClickResult = ClickResult(u32::MAX);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClickAbiVersion {
    pub abi_major: u32,
    pub abi_minor: u32,
    pub snapshot_major: u32,
    pub snapshot_minor: u32,
    pub feature_flags: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ClickAbiLayout {
    pub struct_size: u32,
    pub struct_align: u32,
    pub result_size: u32,
    pub result_align: u32,
    pub abi_version_size: u32,
    pub abi_version_align: u32,
    pub abi_version_abi_major_offset: u32,
    pub abi_version_abi_minor_offset: u32,
    pub abi_version_snapshot_major_offset: u32,
    pub abi_version_snapshot_minor_offset: u32,
    pub abi_version_feature_flags_offset: u32,
    pub bytes_view_size: u32,
    pub bytes_view_align: u32,
    pub bytes_view_data_offset: u32,
    pub bytes_view_len_offset: u32,
    pub str_view_size: u32,
    pub str_view_align: u32,
    pub str_view_data_offset: u32,
    pub str_view_len_offset: u32,
    pub buffer_size: u32,
    pub buffer_align: u32,
    pub buffer_data_offset: u32,
    pub buffer_len_offset: u32,
    pub value_input_size: u32,
    pub value_input_align: u32,
    pub value_input_tag_offset: u32,
    pub value_input_reserved_offset: u32,
    pub value_input_integer_offset: u32,
    pub value_input_bytes_offset: u32,
    pub map_entry_input_size: u32,
    pub map_entry_input_align: u32,
    pub map_entry_input_key_offset: u32,
    pub map_entry_input_value_offset: u32,
    pub map_entry_input_reserved_offset: u32,
    pub datetime_value_size: u32,
    pub datetime_value_align: u32,
    pub datetime_value_unix_seconds_offset: u32,
    pub datetime_value_nanosecond_offset: u32,
    pub datetime_value_reserved_offset: u32,
    pub environment_input_size: u32,
    pub environment_input_align: u32,
    pub environment_input_key_offset: u32,
    pub environment_input_value_offset: u32,
    pub invocation_input_size: u32,
    pub invocation_input_align: u32,
    pub invocation_input_program_name_offset: u32,
    pub invocation_input_argv_offset: u32,
    pub invocation_input_argv_len_offset: u32,
    pub invocation_input_environment_offset: u32,
    pub invocation_input_environment_len_offset: u32,
    pub invocation_input_logical_cwd_offset: u32,
    pub invocation_input_path_flavor_offset: u32,
    pub invocation_input_reserved_offset: u32,
    pub invocation_input_output_events_offset: u32,
    pub invocation_input_output_bytes_offset: u32,
    pub output_event_size: u32,
    pub output_event_align: u32,
    pub output_event_sequence_offset: u32,
    pub output_event_stream_offset: u32,
    pub output_event_origin_offset: u32,
    pub output_event_flush_after_offset: u32,
    pub output_event_reserved_offset: u32,
    pub output_event_delivered_prefix_bytes_offset: u32,
    pub output_event_bytes_offset: u32,
    pub callback_context_size: u32,
    pub callback_context_align: u32,
    pub callback_context_adapter_id_offset: u32,
    pub callback_context_generation_offset: u32,
    pub callback_context_context_id_offset: u32,
    pub callback_context_reserved_offset: u32,
    pub command_callback_descriptor_size: u32,
    pub command_callback_descriptor_align: u32,
    pub command_callback_descriptor_struct_size_offset: u32,
    pub command_callback_descriptor_flags_offset: u32,
    pub command_callback_descriptor_userdata_offset: u32,
    pub command_callback_descriptor_invoke_offset: u32,
    pub command_callback_descriptor_drop_offset: u32,
    pub command_callback_descriptor_reserved_offset: u32,
}

macro_rules! field_offset {
    ($ty:ty, $field:ident) => {{
        let value = MaybeUninit::<$ty>::uninit();
        let base = value.as_ptr() as usize;
        // SAFETY: `addr_of!` forms a field address without reading or creating
        // a reference to the uninitialized value.
        let field = unsafe { ptr::addr_of!((*value.as_ptr()).$field) as usize };
        u32::try_from(field - base).expect("ABI field offset fits u32")
    }};
}

pub(crate) fn contain_panic(f: impl FnOnce() -> ClickResult) -> ClickResult {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(CLICK_ERROR_PANIC)
}

#[no_mangle]
/// Writes ABI version metadata.
///
/// # Safety
///
/// `out_version` must be null or point to writable, properly aligned storage
/// for one `ClickAbiVersion` for the duration of the call.
pub unsafe extern "C" fn click_abi_version(out_version: *mut ClickAbiVersion) -> ClickResult {
    if out_version.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }

    // SAFETY: The ABI requires a non-null writable output pointer. It is
    // initialized before any further validation or work.
    unsafe { out_version.write(ClickAbiVersion::default()) };
    if crate::callback_entry_is_reentrant() {
        return CLICK_ERROR_CALLBACK;
    }
    contain_panic(|| {
        let version = ClickAbiVersion {
            abi_major: CLICK_ABI_MAJOR,
            abi_minor: CLICK_ABI_MINOR,
            snapshot_major: CLICK_SNAPSHOT_MAJOR,
            snapshot_minor: CLICK_SNAPSHOT_MINOR,
            feature_flags: CLICK_FEATURE_OWNED_BUFFERS
                | CLICK_FEATURE_VALUES
                | CLICK_FEATURE_COMMAND_GRAPHS
                | CLICK_FEATURE_SNAPSHOTS
                | CLICK_FEATURE_INVOCATION
                | CLICK_FEATURE_COMMAND_CALLBACKS
                | CLICK_FEATURE_PARAMETER_DESCRIPTORS
                | CLICK_FEATURE_RENDER_SLOTS,
        };
        // SAFETY: The caller supplied the same validated writable pointer.
        unsafe { out_version.write(version) };
        CLICK_OK
    })
}

#[no_mangle]
/// Writes ABI layout metadata.
///
/// # Safety
///
/// `out_layout` must be null or point to writable, properly aligned storage
/// for one `ClickAbiLayout` for the duration of the call.
pub unsafe extern "C" fn click_abi_layout(out_layout: *mut ClickAbiLayout) -> ClickResult {
    if out_layout.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }

    // SAFETY: The ABI requires a non-null writable output pointer.
    unsafe { out_layout.write(ClickAbiLayout::default()) };
    if crate::callback_entry_is_reentrant() {
        return CLICK_ERROR_CALLBACK;
    }
    contain_panic(|| {
        let layout = ClickAbiLayout {
            struct_size: size_of::<ClickAbiLayout>() as u32,
            struct_align: align_of::<ClickAbiLayout>() as u32,
            result_size: size_of::<ClickResult>() as u32,
            result_align: align_of::<ClickResult>() as u32,
            abi_version_size: size_of::<ClickAbiVersion>() as u32,
            abi_version_align: align_of::<ClickAbiVersion>() as u32,
            abi_version_abi_major_offset: field_offset!(ClickAbiVersion, abi_major),
            abi_version_abi_minor_offset: field_offset!(ClickAbiVersion, abi_minor),
            abi_version_snapshot_major_offset: field_offset!(ClickAbiVersion, snapshot_major),
            abi_version_snapshot_minor_offset: field_offset!(ClickAbiVersion, snapshot_minor),
            abi_version_feature_flags_offset: field_offset!(ClickAbiVersion, feature_flags),
            bytes_view_size: size_of::<crate::ClickBytesView>() as u32,
            bytes_view_align: align_of::<crate::ClickBytesView>() as u32,
            bytes_view_data_offset: field_offset!(crate::ClickBytesView, data),
            bytes_view_len_offset: field_offset!(crate::ClickBytesView, len),
            str_view_size: size_of::<crate::ClickStr>() as u32,
            str_view_align: align_of::<crate::ClickStr>() as u32,
            str_view_data_offset: field_offset!(crate::ClickStr, data),
            str_view_len_offset: field_offset!(crate::ClickStr, len),
            buffer_size: size_of::<crate::ClickBuffer>() as u32,
            buffer_align: align_of::<crate::ClickBuffer>() as u32,
            buffer_data_offset: field_offset!(crate::ClickBuffer, data),
            buffer_len_offset: field_offset!(crate::ClickBuffer, len),
            value_input_size: size_of::<crate::ClickValueInput>() as u32,
            value_input_align: align_of::<crate::ClickValueInput>() as u32,
            value_input_tag_offset: field_offset!(crate::ClickValueInput, tag),
            value_input_reserved_offset: field_offset!(crate::ClickValueInput, reserved),
            value_input_integer_offset: field_offset!(crate::ClickValueInput, integer),
            value_input_bytes_offset: field_offset!(crate::ClickValueInput, bytes),
            map_entry_input_size: size_of::<crate::ClickMapEntryInput>() as u32,
            map_entry_input_align: align_of::<crate::ClickMapEntryInput>() as u32,
            map_entry_input_key_offset: field_offset!(crate::ClickMapEntryInput, key),
            map_entry_input_value_offset: field_offset!(crate::ClickMapEntryInput, value),
            map_entry_input_reserved_offset: field_offset!(crate::ClickMapEntryInput, reserved),
            datetime_value_size: size_of::<crate::ClickDateTimeValue>() as u32,
            datetime_value_align: align_of::<crate::ClickDateTimeValue>() as u32,
            datetime_value_unix_seconds_offset: field_offset!(
                crate::ClickDateTimeValue,
                unix_seconds
            ),
            datetime_value_nanosecond_offset: field_offset!(crate::ClickDateTimeValue, nanosecond),
            datetime_value_reserved_offset: field_offset!(crate::ClickDateTimeValue, reserved),
            environment_input_size: size_of::<crate::ClickEnvironmentInput>() as u32,
            environment_input_align: align_of::<crate::ClickEnvironmentInput>() as u32,
            environment_input_key_offset: field_offset!(crate::ClickEnvironmentInput, key),
            environment_input_value_offset: field_offset!(crate::ClickEnvironmentInput, value),
            invocation_input_size: size_of::<crate::ClickInvocationInput>() as u32,
            invocation_input_align: align_of::<crate::ClickInvocationInput>() as u32,
            invocation_input_program_name_offset: field_offset!(
                crate::ClickInvocationInput,
                program_name
            ),
            invocation_input_argv_offset: field_offset!(crate::ClickInvocationInput, argv),
            invocation_input_argv_len_offset: field_offset!(crate::ClickInvocationInput, argv_len),
            invocation_input_environment_offset: field_offset!(
                crate::ClickInvocationInput,
                environment
            ),
            invocation_input_environment_len_offset: field_offset!(
                crate::ClickInvocationInput,
                environment_len
            ),
            invocation_input_logical_cwd_offset: field_offset!(
                crate::ClickInvocationInput,
                logical_cwd
            ),
            invocation_input_path_flavor_offset: field_offset!(
                crate::ClickInvocationInput,
                path_flavor
            ),
            invocation_input_reserved_offset: field_offset!(crate::ClickInvocationInput, reserved),
            invocation_input_output_events_offset: field_offset!(
                crate::ClickInvocationInput,
                output_events
            ),
            invocation_input_output_bytes_offset: field_offset!(
                crate::ClickInvocationInput,
                output_bytes
            ),
            output_event_size: size_of::<crate::ClickOutputEvent>() as u32,
            output_event_align: align_of::<crate::ClickOutputEvent>() as u32,
            output_event_sequence_offset: field_offset!(crate::ClickOutputEvent, sequence),
            output_event_stream_offset: field_offset!(crate::ClickOutputEvent, stream),
            output_event_origin_offset: field_offset!(crate::ClickOutputEvent, origin),
            output_event_flush_after_offset: field_offset!(crate::ClickOutputEvent, flush_after),
            output_event_reserved_offset: field_offset!(crate::ClickOutputEvent, reserved),
            output_event_delivered_prefix_bytes_offset: field_offset!(
                crate::ClickOutputEvent,
                delivered_prefix_bytes
            ),
            output_event_bytes_offset: field_offset!(crate::ClickOutputEvent, bytes),
            callback_context_size: size_of::<crate::ClickCallbackContext>() as u32,
            callback_context_align: align_of::<crate::ClickCallbackContext>() as u32,
            callback_context_adapter_id_offset: field_offset!(
                crate::ClickCallbackContext,
                adapter_id
            ),
            callback_context_generation_offset: field_offset!(
                crate::ClickCallbackContext,
                generation
            ),
            callback_context_context_id_offset: field_offset!(
                crate::ClickCallbackContext,
                context_id
            ),
            callback_context_reserved_offset: field_offset!(crate::ClickCallbackContext, reserved),
            command_callback_descriptor_size: size_of::<crate::ClickCommandCallbackDescriptor>()
                as u32,
            command_callback_descriptor_align: align_of::<crate::ClickCommandCallbackDescriptor>()
                as u32,
            command_callback_descriptor_struct_size_offset: field_offset!(
                crate::ClickCommandCallbackDescriptor,
                struct_size
            ),
            command_callback_descriptor_flags_offset: field_offset!(
                crate::ClickCommandCallbackDescriptor,
                flags
            ),
            command_callback_descriptor_userdata_offset: field_offset!(
                crate::ClickCommandCallbackDescriptor,
                userdata
            ),
            command_callback_descriptor_invoke_offset: field_offset!(
                crate::ClickCommandCallbackDescriptor,
                invoke
            ),
            command_callback_descriptor_drop_offset: field_offset!(
                crate::ClickCommandCallbackDescriptor,
                drop
            ),
            command_callback_descriptor_reserved_offset: field_offset!(
                crate::ClickCommandCallbackDescriptor,
                reserved
            ),
        };
        // SAFETY: The caller supplied the same validated writable pointer.
        unsafe { out_layout.write(layout) };
        CLICK_OK
    })
}

#[cfg(feature = "fault-injection")]
#[no_mangle]
/// Injects a contained panic for ABI fault testing.
///
/// # Safety
///
/// `out_buffer` must be null or point to writable, properly aligned storage
/// for one neutral `ClickBuffer` for the duration of the call.
pub unsafe extern "C" fn click_test_force_panic(
    out_buffer: *mut crate::ClickBuffer,
) -> ClickResult {
    if out_buffer.is_null() {
        return CLICK_ERROR_NULL_ARGUMENT;
    }
    // SAFETY: The ABI requires a non-null, aligned, readable output struct.
    // Reject a live owner without mutation so fault injection cannot leak it.
    let output_is_neutral = unsafe { (*out_buffer).data.is_null() && (*out_buffer).len == 0 };
    if !output_is_neutral {
        return CLICK_ERROR_INVALID_STATE;
    }
    if crate::callback_entry_is_reentrant() {
        return CLICK_ERROR_CALLBACK;
    }
    contain_panic(|| panic!("injected FFI boundary panic"))
}

#[cfg(all(test, feature = "fault-injection"))]
mod fault_tests {
    use super::*;

    #[test]
    fn panic_seam_requires_neutral_output_and_preserves_live_owner() {
        let mut neutral = crate::ClickBuffer::default();
        assert_eq!(
            unsafe { click_test_force_panic(&mut neutral) },
            CLICK_ERROR_PANIC
        );
        assert!(neutral.data.is_null());
        assert_eq!(neutral.len, 0);

        let input = b"live";
        assert_eq!(
            unsafe {
                crate::click_buffer_copy(
                    crate::ClickBytesView {
                        data: input.as_ptr(),
                        len: input.len() as u64,
                    },
                    &mut neutral,
                )
            },
            CLICK_OK
        );
        let live_data = neutral.data;
        let live_len = neutral.len;
        assert_eq!(
            unsafe { click_test_force_panic(&mut neutral) },
            CLICK_ERROR_INVALID_STATE
        );
        assert_eq!(neutral.data, live_data);
        assert_eq!(neutral.len, live_len);
        unsafe { crate::click_buffer_free(&mut neutral) };
    }
}
