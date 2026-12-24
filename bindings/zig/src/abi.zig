//! Low-level import of the generated click-ffi C ABI.

pub const raw = @cImport({
    @cInclude("click.h");
});

comptime {
    if (raw.CLICK_ABI_MAJOR != 1 or raw.CLICK_ABI_MINOR != 0)
        @compileError("click-ffi header has an unsupported ABI version");
    if (raw.CLICK_SNAPSHOT_MAJOR != 1 or raw.CLICK_SNAPSHOT_MINOR != 0)
        @compileError("click-ffi header has an unsupported snapshot version");
    if (@sizeOf(raw.ClickResult) != 4)
        @compileError("ClickResult must be exactly 32 bits");
    if (@sizeOf(raw.ClickBuffer) != 16 or @offsetOf(raw.ClickBuffer, "len") != 8)
        @compileError("ClickBuffer layout does not match ABI v1");
    if (@sizeOf(raw.ClickStr) != 16 or @offsetOf(raw.ClickStr, "len") != 8)
        @compileError("ClickStr layout does not match ABI v1");
    if (@sizeOf(raw.ClickBytesView) != 16 or @offsetOf(raw.ClickBytesView, "len") != 8)
        @compileError("ClickBytesView layout does not match ABI v1");
    if (@sizeOf(raw.ClickCallbackContext) != 32)
        @compileError("ClickCallbackContext layout does not match ABI v1");
    if (@sizeOf(raw.ClickCommandCallbackDescriptor) != 48)
        @compileError("ClickCommandCallbackDescriptor layout does not match ABI v1");
    if (@sizeOf(raw.ClickCommandConfigInput) != 128)
        @compileError("ClickCommandConfigInput layout does not match ABI v1");
    if (@sizeOf(raw.ClickGroupConfigInput) != 128)
        @compileError("ClickGroupConfigInput layout does not match ABI v1");
    if (@sizeOf(raw.ClickCommandRegistrationInput) != 64)
        @compileError("ClickCommandRegistrationInput layout does not match ABI v1");
    if (@sizeOf(raw.ClickGraphAbiLayout) != 112)
        @compileError("ClickGraphAbiLayout layout does not match ABI v1");

    const functions = .{
        raw.click_abi_layout,
        raw.click_abi_version,
        raw.click_buffer_copy,
        raw.click_buffer_free,
        raw.click_callback_adapter_destroy,
        raw.click_callback_adapter_new,
        raw.click_callback_exit,
        raw.click_callback_output_write,
        raw.click_callback_value_set,
        raw.click_command_builder_add_bool_option,
        raw.click_command_builder_add_string_argument,
        raw.click_command_builder_configure,
        raw.click_command_builder_destroy,
        raw.click_command_builder_finish,
        raw.click_command_builder_new,
        raw.click_command_builder_set_help,
        raw.click_command_builder_set_callback,
        raw.click_command_destroy,
        raw.click_command_invoke,
        raw.click_command_root_id,
        raw.click_command_snapshot,
        raw.click_group_builder_add_command,
        raw.click_group_builder_add_command_registration,
        raw.click_graph_abi_layout,
        raw.click_group_builder_destroy,
        raw.click_group_builder_finish,
        raw.click_group_builder_new,
        raw.click_group_builder_set_help,
        raw.click_group_builder_configure,
        raw.click_invocation_result_copy_combined,
        raw.click_invocation_result_copy_stderr,
        raw.click_invocation_result_copy_stdout,
        raw.click_invocation_result_copy_value,
        raw.click_invocation_result_destroy,
        raw.click_invocation_result_event,
        raw.click_invocation_result_event_count,
        raw.click_invocation_result_exit_code,
        raw.click_invocation_result_id,
        raw.click_invocation_result_outcome,
        raw.click_invocation_result_snapshot,
        raw.click_output_event_destroy,
        raw.click_value_copy_bytes,
        raw.click_value_copy_string,
        raw.click_value_destroy,
        raw.click_value_get_bool,
        raw.click_value_get_i64,
        raw.click_value_new,
        raw.click_value_tag,
    };
    if (functions.len != 48)
        @compileError("click-ffi ABI v1 A1 must expose exactly 48 functions");
}
