#include "click.h"

#include <assert.h>
#include <stddef.h>
#include <stdalign.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static void assert_layout(void) {
    assert(CLICK_PARAMETER_MAX_ARRAY_ITEMS == UINT64_C(4096));
    assert(CLICK_PARAMETER_TYPE_MAX_DEPTH == UINT64_C(32));
    assert(CLICK_PARAMETER_TYPE_MAX_DESCRIPTORS == UINT64_C(65536));
    assert(CLICK_PARAMETER_TYPE_MAX_COLLECTION_ITEMS == UINT64_C(16384));
    assert(CLICK_PARAMETER_TYPE_MAX_STRING_BYTES == UINT64_C(1048576));
    assert(CLICK_PARAMETER_TYPE_MAX_TOTAL_STRING_BYTES == UINT64_C(16777216));
    ClickAbiLayout layout = {0};
    assert(click_abi_layout(&layout) == CLICK_OK);
    assert(layout.struct_size == sizeof(ClickAbiLayout));
    assert(layout.struct_align == alignof(ClickAbiLayout));
    assert(layout.result_size == sizeof(ClickResult));
    assert(layout.result_align == alignof(ClickResult));
    assert(layout.abi_version_size == sizeof(ClickAbiVersion));
    assert(layout.abi_version_align == alignof(ClickAbiVersion));
    assert(layout.abi_version_abi_major_offset == offsetof(ClickAbiVersion, abi_major));
    assert(layout.abi_version_abi_minor_offset == offsetof(ClickAbiVersion, abi_minor));
    assert(layout.abi_version_snapshot_major_offset == offsetof(ClickAbiVersion, snapshot_major));
    assert(layout.abi_version_snapshot_minor_offset == offsetof(ClickAbiVersion, snapshot_minor));
    assert(layout.abi_version_feature_flags_offset == offsetof(ClickAbiVersion, feature_flags));
    assert(layout.bytes_view_size == sizeof(ClickBytesView));
    assert(layout.bytes_view_align == alignof(ClickBytesView));
    assert(layout.bytes_view_data_offset == offsetof(ClickBytesView, data));
    assert(layout.bytes_view_len_offset == offsetof(ClickBytesView, len));
    assert(layout.str_view_size == sizeof(ClickStr));
    assert(layout.str_view_align == alignof(ClickStr));
    assert(layout.str_view_data_offset == offsetof(ClickStr, data));
    assert(layout.str_view_len_offset == offsetof(ClickStr, len));
    assert(layout.buffer_size == sizeof(ClickBuffer));
    assert(layout.buffer_align == alignof(ClickBuffer));
    assert(layout.buffer_data_offset == offsetof(ClickBuffer, data));
    assert(layout.buffer_len_offset == offsetof(ClickBuffer, len));
    assert(layout.value_input_size == sizeof(ClickValueInput));
    assert(layout.value_input_align == alignof(ClickValueInput));
    assert(layout.value_input_tag_offset == offsetof(ClickValueInput, tag));
    assert(layout.value_input_reserved_offset == offsetof(ClickValueInput, reserved));
    assert(layout.value_input_integer_offset == offsetof(ClickValueInput, integer));
    assert(layout.value_input_bytes_offset == offsetof(ClickValueInput, bytes));
    assert(layout.map_entry_input_size == sizeof(ClickMapEntryInput));
    assert(layout.map_entry_input_align == alignof(ClickMapEntryInput));
    assert(layout.map_entry_input_key_offset == offsetof(ClickMapEntryInput, key));
    assert(layout.map_entry_input_value_offset == offsetof(ClickMapEntryInput, value));
    assert(layout.map_entry_input_reserved_offset == offsetof(ClickMapEntryInput, reserved));
    assert(layout.datetime_value_size == sizeof(ClickDateTimeValue));
    assert(layout.datetime_value_align == alignof(ClickDateTimeValue));
    assert(layout.datetime_value_unix_seconds_offset == offsetof(ClickDateTimeValue, unix_seconds));
    assert(layout.datetime_value_nanosecond_offset == offsetof(ClickDateTimeValue, nanosecond));
    assert(layout.datetime_value_reserved_offset == offsetof(ClickDateTimeValue, reserved));
    ClickRenderAbiLayout render_layout = {0};
    assert(click_render_abi_layout(&render_layout) == CLICK_OK);
    assert(render_layout.struct_size == sizeof(ClickRenderAbiLayout));
    assert(render_layout.struct_align == alignof(ClickRenderAbiLayout));
    assert(render_layout.insertion_size == sizeof(ClickRenderInsertion));
    assert(render_layout.insertion_align == alignof(ClickRenderInsertion));
    assert(render_layout.artifact_receipt_size == sizeof(ClickSnapshotArtifactReceipt));
    assert(render_layout.artifact_receipt_align == alignof(ClickSnapshotArtifactReceipt));
    assert(render_layout.render_artifact_size == sizeof(ClickRenderArtifact));
    assert(render_layout.render_artifact_align == alignof(ClickRenderArtifact));
    assert(render_layout.renderer_receipt_input_size == sizeof(ClickRendererReceiptInput));
    assert(render_layout.renderer_receipt_input_align == alignof(ClickRendererReceiptInput));
    assert(render_layout.render_slot_size == sizeof(ClickRenderSlot));
    assert(render_layout.render_slot_align == alignof(ClickRenderSlot));
    assert(layout.environment_input_size == sizeof(ClickEnvironmentInput));
    assert(layout.environment_input_align == alignof(ClickEnvironmentInput));
    assert(layout.environment_input_key_offset == offsetof(ClickEnvironmentInput, key));
    assert(layout.environment_input_value_offset == offsetof(ClickEnvironmentInput, value));
    assert(layout.invocation_input_size == sizeof(ClickInvocationInput));
    assert(layout.invocation_input_align == alignof(ClickInvocationInput));
    assert(layout.invocation_input_program_name_offset == offsetof(ClickInvocationInput, program_name));
    assert(layout.invocation_input_argv_offset == offsetof(ClickInvocationInput, argv));
    assert(layout.invocation_input_argv_len_offset == offsetof(ClickInvocationInput, argv_len));
    assert(layout.invocation_input_environment_offset == offsetof(ClickInvocationInput, environment));
    assert(layout.invocation_input_environment_len_offset == offsetof(ClickInvocationInput, environment_len));
    assert(layout.invocation_input_logical_cwd_offset == offsetof(ClickInvocationInput, logical_cwd));
    assert(layout.invocation_input_path_flavor_offset == offsetof(ClickInvocationInput, path_flavor));
    assert(layout.invocation_input_reserved_offset == offsetof(ClickInvocationInput, reserved));
    assert(layout.invocation_input_output_events_offset == offsetof(ClickInvocationInput, output_events));
    assert(layout.invocation_input_output_bytes_offset == offsetof(ClickInvocationInput, output_bytes));
    assert(layout.output_event_size == sizeof(ClickOutputEvent));
    assert(layout.output_event_align == alignof(ClickOutputEvent));
    assert(layout.output_event_sequence_offset == offsetof(ClickOutputEvent, sequence));
    assert(layout.output_event_stream_offset == offsetof(ClickOutputEvent, stream));
    assert(layout.output_event_origin_offset == offsetof(ClickOutputEvent, origin));
    assert(layout.output_event_flush_after_offset == offsetof(ClickOutputEvent, flush_after));
    assert(layout.output_event_reserved_offset == offsetof(ClickOutputEvent, reserved));
    assert(layout.output_event_delivered_prefix_bytes_offset == offsetof(ClickOutputEvent, delivered_prefix_bytes));
    assert(layout.output_event_bytes_offset == offsetof(ClickOutputEvent, bytes));
    assert(layout.callback_context_size == sizeof(ClickCallbackContext));
    assert(layout.callback_context_align == alignof(ClickCallbackContext));
    assert(layout.callback_context_adapter_id_offset == offsetof(ClickCallbackContext, adapter_id));
    assert(layout.callback_context_generation_offset == offsetof(ClickCallbackContext, generation));
    assert(layout.callback_context_context_id_offset == offsetof(ClickCallbackContext, context_id));
    assert(layout.callback_context_reserved_offset == offsetof(ClickCallbackContext, reserved));
    assert(layout.command_callback_descriptor_size == sizeof(ClickCommandCallbackDescriptor));
    assert(layout.command_callback_descriptor_align == alignof(ClickCommandCallbackDescriptor));
    assert(layout.command_callback_descriptor_struct_size_offset == offsetof(ClickCommandCallbackDescriptor, struct_size));
    assert(layout.command_callback_descriptor_flags_offset == offsetof(ClickCommandCallbackDescriptor, flags));
    assert(layout.command_callback_descriptor_userdata_offset == offsetof(ClickCommandCallbackDescriptor, userdata));
    assert(layout.command_callback_descriptor_invoke_offset == offsetof(ClickCommandCallbackDescriptor, invoke));
    assert(layout.command_callback_descriptor_drop_offset == offsetof(ClickCommandCallbackDescriptor, drop));
    assert(layout.command_callback_descriptor_reserved_offset == offsetof(ClickCommandCallbackDescriptor, reserved));

    ClickParameterAbiLayout parameter = {0};
    assert(click_parameter_abi_layout(&parameter) == CLICK_OK);
    assert(parameter.struct_size == sizeof(ClickParameterAbiLayout));
    assert(parameter.struct_align == alignof(ClickParameterAbiLayout));
    assert(parameter.optional_str_size == sizeof(ClickOptionalStr));
    assert(parameter.optional_str_align == alignof(ClickOptionalStr));
    assert(parameter.optional_str_present_offset == offsetof(ClickOptionalStr, present));
    assert(parameter.optional_str_reserved_offset == offsetof(ClickOptionalStr, reserved));
    assert(parameter.optional_str_value_offset == offsetof(ClickOptionalStr, value));
    assert(parameter.optional_str_array_size == sizeof(ClickOptionalStrArray));
    assert(parameter.optional_str_array_align == alignof(ClickOptionalStrArray));
    assert(parameter.optional_str_array_present_offset == offsetof(ClickOptionalStrArray, present));
    assert(parameter.optional_str_array_reserved_offset == offsetof(ClickOptionalStrArray, reserved));
    assert(parameter.optional_str_array_values_offset == offsetof(ClickOptionalStrArray, values));
    assert(parameter.optional_str_array_values_len_offset == offsetof(ClickOptionalStrArray, values_len));
    assert(parameter.type_input_size == sizeof(ClickParameterTypeInput));
    assert(parameter.type_input_align == alignof(ClickParameterTypeInput));
#define ASSERT_PARAMETER_OFFSET(prefix, type, field) \
    assert(parameter.prefix##_offset == offsetof(type, field))
    ASSERT_PARAMETER_OFFSET(type_input_tag, ClickParameterTypeInput, tag);
    ASSERT_PARAMETER_OFFSET(type_input_flags, ClickParameterTypeInput, flags);
    ASSERT_PARAMETER_OFFSET(type_input_reserved0, ClickParameterTypeInput, reserved0);
    ASSERT_PARAMETER_OFFSET(type_input_integer_min, ClickParameterTypeInput, integer_min);
    ASSERT_PARAMETER_OFFSET(type_input_integer_max, ClickParameterTypeInput, integer_max);
    ASSERT_PARAMETER_OFFSET(type_input_float_min_bits, ClickParameterTypeInput, float_min_bits);
    ASSERT_PARAMETER_OFFSET(type_input_float_max_bits, ClickParameterTypeInput, float_max_bits);
    ASSERT_PARAMETER_OFFSET(type_input_strings, ClickParameterTypeInput, strings);
    ASSERT_PARAMETER_OFFSET(type_input_strings_len, ClickParameterTypeInput, strings_len);
    ASSERT_PARAMETER_OFFSET(type_input_tuple_elements, ClickParameterTypeInput, tuple_elements);
    ASSERT_PARAMETER_OFFSET(type_input_tuple_elements_len, ClickParameterTypeInput, tuple_elements_len);
    ASSERT_PARAMETER_OFFSET(type_input_reserved, ClickParameterTypeInput, reserved);
    assert(parameter.option_input_size == sizeof(ClickOptionInput));
    assert(parameter.option_input_align == alignof(ClickOptionInput));
    ASSERT_PARAMETER_OFFSET(option_input_struct_size, ClickOptionInput, struct_size);
    ASSERT_PARAMETER_OFFSET(option_input_struct_version, ClickOptionInput, struct_version);
    ASSERT_PARAMETER_OFFSET(option_input_names, ClickOptionInput, names);
    ASSERT_PARAMETER_OFFSET(option_input_names_len, ClickOptionInput, names_len);
    ASSERT_PARAMETER_OFFSET(option_input_dest, ClickOptionInput, dest);
    ASSERT_PARAMETER_OFFSET(option_input_help, ClickOptionInput, help);
    ASSERT_PARAMETER_OFFSET(option_input_default_value, ClickOptionInput, default_value);
    ASSERT_PARAMETER_OFFSET(option_input_envvars, ClickOptionInput, envvars);
    ASSERT_PARAMETER_OFFSET(option_input_prompt, ClickOptionInput, prompt);
    ASSERT_PARAMETER_OFFSET(option_input_metavar, ClickOptionInput, metavar);
    ASSERT_PARAMETER_OFFSET(option_input_flag_value, ClickOptionInput, flag_value);
    ASSERT_PARAMETER_OFFSET(option_input_type, ClickOptionInput, type_);
    ASSERT_PARAMETER_OFFSET(option_input_action, ClickOptionInput, action);
    ASSERT_PARAMETER_OFFSET(option_input_nargs_kind, ClickOptionInput, nargs_kind);
    ASSERT_PARAMETER_OFFSET(option_input_required, ClickOptionInput, required);
    ASSERT_PARAMETER_OFFSET(option_input_multiple, ClickOptionInput, multiple);
    ASSERT_PARAMETER_OFFSET(option_input_hidden, ClickOptionInput, hidden);
    ASSERT_PARAMETER_OFFSET(option_input_eager, ClickOptionInput, eager);
    ASSERT_PARAMETER_OFFSET(option_input_show_default, ClickOptionInput, show_default);
    ASSERT_PARAMETER_OFFSET(option_input_show_envvar, ClickOptionInput, show_envvar);
    ASSERT_PARAMETER_OFFSET(option_input_confirmation_prompt, ClickOptionInput, confirmation_prompt);
    ASSERT_PARAMETER_OFFSET(option_input_hide_input, ClickOptionInput, hide_input);
    ASSERT_PARAMETER_OFFSET(option_input_reserved0, ClickOptionInput, reserved0);
    ASSERT_PARAMETER_OFFSET(option_input_nargs_count, ClickOptionInput, nargs_count);
    ASSERT_PARAMETER_OFFSET(option_input_reserved, ClickOptionInput, reserved);
    assert(parameter.argument_input_size == sizeof(ClickArgumentInput));
    assert(parameter.argument_input_align == alignof(ClickArgumentInput));
    ASSERT_PARAMETER_OFFSET(argument_input_struct_size, ClickArgumentInput, struct_size);
    ASSERT_PARAMETER_OFFSET(argument_input_struct_version, ClickArgumentInput, struct_version);
    ASSERT_PARAMETER_OFFSET(argument_input_name, ClickArgumentInput, name);
    ASSERT_PARAMETER_OFFSET(argument_input_help, ClickArgumentInput, help);
    ASSERT_PARAMETER_OFFSET(argument_input_default_value, ClickArgumentInput, default_value);
    ASSERT_PARAMETER_OFFSET(argument_input_envvars, ClickArgumentInput, envvars);
    ASSERT_PARAMETER_OFFSET(argument_input_metavar, ClickArgumentInput, metavar);
    ASSERT_PARAMETER_OFFSET(argument_input_deprecated, ClickArgumentInput, deprecated);
    ASSERT_PARAMETER_OFFSET(argument_input_type, ClickArgumentInput, type_);
    ASSERT_PARAMETER_OFFSET(argument_input_nargs_kind, ClickArgumentInput, nargs_kind);
    ASSERT_PARAMETER_OFFSET(argument_input_reserved0, ClickArgumentInput, reserved0);
    ASSERT_PARAMETER_OFFSET(argument_input_required, ClickArgumentInput, required);
    ASSERT_PARAMETER_OFFSET(argument_input_multiple, ClickArgumentInput, multiple);
    ASSERT_PARAMETER_OFFSET(argument_input_hidden, ClickArgumentInput, hidden);
    ASSERT_PARAMETER_OFFSET(argument_input_eager, ClickArgumentInput, eager);
    ASSERT_PARAMETER_OFFSET(argument_input_expose_value, ClickArgumentInput, expose_value);
    ASSERT_PARAMETER_OFFSET(argument_input_reserved1, ClickArgumentInput, reserved1);
    ASSERT_PARAMETER_OFFSET(argument_input_nargs_count, ClickArgumentInput, nargs_count);
    ASSERT_PARAMETER_OFFSET(argument_input_reserved, ClickArgumentInput, reserved);
#undef ASSERT_PARAMETER_OFFSET
}

static void assert_graph_layout(void) {
    ClickGraphAbiLayout layout = {0};
    assert(click_graph_abi_layout(&layout) == CLICK_OK);
    assert(layout.struct_size == sizeof(ClickGraphAbiLayout));
    assert(layout.struct_align == alignof(ClickGraphAbiLayout));
    assert(layout.command_config_size == sizeof(ClickCommandConfigInput));
    assert(layout.command_config_align == alignof(ClickCommandConfigInput));
    assert(layout.command_config_present_offset == offsetof(ClickCommandConfigInput, present));
    assert(layout.command_config_flags_offset == offsetof(ClickCommandConfigInput, flags));
    assert(layout.command_config_help_offset == offsetof(ClickCommandConfigInput, help));
    assert(layout.command_config_epilog_offset == offsetof(ClickCommandConfigInput, epilog));
    assert(layout.command_config_short_help_offset == offsetof(ClickCommandConfigInput, short_help));
    assert(layout.command_config_options_metavar_offset == offsetof(ClickCommandConfigInput, options_metavar));
    assert(layout.command_config_deprecated_offset == offsetof(ClickCommandConfigInput, deprecated));
    assert(layout.command_config_reserved_offset == offsetof(ClickCommandConfigInput, reserved));
    assert(layout.group_config_size == sizeof(ClickGroupConfigInput));
    assert(layout.group_config_align == alignof(ClickGroupConfigInput));
    assert(layout.group_config_present_offset == offsetof(ClickGroupConfigInput, present));
    assert(layout.group_config_flags_offset == offsetof(ClickGroupConfigInput, flags));
    assert(layout.group_config_help_offset == offsetof(ClickGroupConfigInput, help));
    assert(layout.group_config_epilog_offset == offsetof(ClickGroupConfigInput, epilog));
    assert(layout.group_config_short_help_offset == offsetof(ClickGroupConfigInput, short_help));
    assert(layout.group_config_deprecated_offset == offsetof(ClickGroupConfigInput, deprecated));
    assert(layout.group_config_subcommand_metavar_offset == offsetof(ClickGroupConfigInput, subcommand_metavar));
    assert(layout.group_config_reserved_offset == offsetof(ClickGroupConfigInput, reserved));
    assert(layout.registration_input_size == sizeof(ClickCommandRegistrationInput));
    assert(layout.registration_input_align == alignof(ClickCommandRegistrationInput));
    assert(layout.registration_input_name_offset == offsetof(ClickCommandRegistrationInput, name));
    assert(layout.registration_input_aliases_offset == offsetof(ClickCommandRegistrationInput, aliases));
    assert(layout.registration_input_aliases_len_offset == offsetof(ClickCommandRegistrationInput, aliases_len));
    assert(layout.registration_input_reserved_offset == offsetof(ClickCommandRegistrationInput, reserved));
    assert(click_graph_abi_layout(NULL) == CLICK_ERROR_NULL_ARGUMENT);
}

static ClickStr click_str(const char *value) {
    ClickStr result = {(const uint8_t *)value, (uint64_t)strlen(value)};
    return result;
}

static ClickOptionalStr optional_str(const char *value) {
    ClickOptionalStr output = {0};
    output.present = 1;
    output.value = click_str(value);
    return output;
}

static ClickParameterTypeInput parameter_type(uint16_t tag) {
    ClickParameterTypeInput output = {0};
    output.tag = tag;
    return output;
}

static ClickOptionInput bool_option(
    const ClickStr *names, uint64_t names_len, const char *help) {
    ClickOptionInput output = {0};
    output.struct_size = sizeof(ClickOptionInput);
    output.struct_version = CLICK_OPTION_INPUT_VERSION;
    output.names = names;
    output.names_len = names_len;
    output.help = optional_str(help);
    output.type_ = parameter_type(CLICK_PARAMETER_TYPE_BOOL);
    output.action = CLICK_OPTION_ACTION_BOOL_FLAG;
    output.nargs_kind = CLICK_NARGS_COUNT;
    output.nargs_count = 1;
    return output;
}

static ClickArgumentInput string_argument(
    ClickStr name, const char *help, uint8_t required) {
    ClickArgumentInput output = {0};
    output.struct_size = sizeof(ClickArgumentInput);
    output.struct_version = CLICK_ARGUMENT_INPUT_VERSION;
    output.name = name;
    output.help = optional_str(help);
    output.type_ = parameter_type(CLICK_PARAMETER_TYPE_STRING);
    output.nargs_kind = CLICK_NARGS_COUNT;
    output.nargs_count = 1;
    output.required = required;
    output.expose_value = 1;
    return output;
}

static ClickOptionInput custom_help_option(
    const ClickStr *names, uint64_t names_len) {
    ClickOptionInput output = {0};
    output.struct_size = sizeof(ClickOptionInput);
    output.struct_version = CLICK_OPTION_INPUT_VERSION;
    output.names = names;
    output.names_len = names_len;
    output.help = optional_str("Show this message and exit.");
    output.flag_value = optional_str("true");
    output.type_.tag = CLICK_PARAMETER_TYPE_STRING;
    output.action = CLICK_OPTION_ACTION_FLAG;
    output.nargs_kind = CLICK_NARGS_COUNT;
    output.nargs_count = 1;
    output.eager = 1;
    return output;
}

static ClickOptionInput value_option(const char *name, uint16_t tag) {
    static ClickStr borrowed_name;
    borrowed_name = click_str(name);
    ClickOptionInput output = {0};
    output.struct_size = sizeof(ClickOptionInput);
    output.struct_version = CLICK_OPTION_INPUT_VERSION;
    output.names = &borrowed_name;
    output.names_len = 1;
    output.type_ = parameter_type(tag);
    output.action = CLICK_OPTION_ACTION_VALUE;
    output.nargs_kind = CLICK_NARGS_COUNT;
    output.nargs_count = 1;
    return output;
}

static void assert_complete_parameter_types(void) {
    ClickCommandBuilder *builder = NULL;
    assert(click_command_builder_new(click_str("types"), &builder) == CLICK_OK);

    ClickOptionInput float_value = value_option("--float", CLICK_PARAMETER_TYPE_FLOAT);
    assert(click_command_builder_add_option(builder, float_value) == CLICK_OK);

    ClickOptionInput bounded = value_option("--bounded", CLICK_PARAMETER_TYPE_FLOAT_RANGE);
    bounded.type_.flags = CLICK_PARAMETER_TYPE_BOUND_MIN | CLICK_PARAMETER_TYPE_BOUND_MAX;
    bounded.type_.float_min_bits = UINT64_C(0);
    double maximum = 1.0;
    memcpy(&bounded.type_.float_max_bits, &maximum, sizeof(maximum));
    assert(click_command_builder_add_option(builder, bounded) == CLICK_OK);

    ClickStr formats[] = {click_str("%Y-%m-%d")};
    ClickOptionInput when = value_option("--when", CLICK_PARAMETER_TYPE_DATETIME);
    when.type_.strings = formats;
    when.type_.strings_len = 1;
    assert(click_command_builder_add_option(builder, when) == CLICK_OK);

    ClickOptionInput uuid = value_option("--uuid", CLICK_PARAMETER_TYPE_UUID);
    assert(click_command_builder_add_option(builder, uuid) == CLICK_OK);

    ClickOptionInput path = value_option("--path", CLICK_PARAMETER_TYPE_PATH);
    path.type_.flags = CLICK_PARAMETER_TYPE_PATH_FILE_OKAY |
                       CLICK_PARAMETER_TYPE_PATH_DIR_OKAY;
    assert(click_command_builder_add_option(builder, path) == CLICK_OK);

    ClickOptionInput raw = value_option("--raw", CLICK_PARAMETER_TYPE_UNPROCESSED);
    assert(click_command_builder_add_option(builder, raw) == CLICK_OK);

    uint16_t pair_elements[] = {
        CLICK_PARAMETER_TYPE_STRING, CLICK_PARAMETER_TYPE_INT};
    ClickArgumentInput pair = string_argument(click_str("pair"), "Pair.", 1);
    pair.type_.tag = CLICK_PARAMETER_TYPE_TUPLE;
    pair.type_.tuple_elements = pair_elements;
    pair.type_.tuple_elements_len = 2;
    pair.nargs_count = 2;
    assert(click_command_builder_add_argument(builder, pair) == CLICK_OK);

    ClickArgumentInput bad_pair = pair;
    bad_pair.name = click_str("bad-pair");
    bad_pair.nargs_count = 1;
    assert(click_command_builder_add_argument(builder, bad_pair) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    ClickOptionInput unsupported = value_option("--custom", CLICK_PARAMETER_TYPE_CUSTOM);
    assert(click_command_builder_add_option(builder, unsupported) ==
           CLICK_ERROR_UNSUPPORTED);
    unsupported.type_.tag = CLICK_PARAMETER_TYPE_EXCLUDED_RESOURCE;
    assert(click_command_builder_add_option(builder, unsupported) ==
           CLICK_ERROR_UNSUPPORTED);
    ClickOptionInput hosted = value_option("--hosted", CLICK_PARAMETER_TYPE_PATH);
    hosted.type_.flags = CLICK_PARAMETER_TYPE_PATH_FILE_OKAY |
                         CLICK_PARAMETER_TYPE_PATH_DIR_OKAY |
                         CLICK_PARAMETER_TYPE_PATH_EXISTS;
    assert(click_command_builder_add_option(builder, hosted) ==
           CLICK_ERROR_UNSUPPORTED);

    ClickCommandHandle *command = NULL;
    assert(click_command_builder_finish(&builder, &command) == CLICK_OK);
    ClickStr argv[] = {
        click_str("--float"), click_str("1.25"),
        click_str("--bounded"), click_str("0.5"),
        click_str("--when"), click_str("2026-09-12"),
        click_str("--uuid"), click_str("550e8400-e29b-41d4-a716-446655440000"),
        click_str("--path"), click_str("relative.txt"),
        click_str("--raw"), click_str("opaque"),
        click_str("name"), click_str("7")};
    ClickInvocationInput request = {
        click_str("types"), argv, sizeof(argv) / sizeof(argv[0]),
        NULL, 0, click_str("/workspace"), CLICK_PATH_POSIX, 0,
        UINT64_C(32), UINT64_C(4096)};
    ClickInvocationResultHandle *result = NULL;
    assert(click_command_invoke(command, request, &result) == CLICK_OK);
    uint32_t outcome = 0;
    assert(click_invocation_result_outcome(result, &outcome) == CLICK_OK);
    assert(outcome == CLICK_OUTCOME_COMPLETED);
    click_invocation_result_destroy(&result);
    click_command_destroy(&command);
}

static unsigned callback_drop_count = 0;
static ClickCallbackContext stale_callback_context = {0};
static ClickBuffer guarded_reentry_buffer = {NULL, 0};
static uint8_t *guarded_reentry_data = NULL;

static void canonical_callback_drop(void *userdata) {
    assert(userdata == NULL);
    click_buffer_free(&guarded_reentry_buffer);
    assert(guarded_reentry_buffer.data == guarded_reentry_data);
    ++callback_drop_count;
}

static ClickCallbackStatus canonical_callback(void *userdata, ClickCallbackContext context) {
    assert(userdata == NULL);
    assert(context.adapter_id != 0);
    assert(context.generation != 0);
    assert(context.context_id != 0);
    assert(context.reserved == 0);
    ClickAbiVersion rejected_version = {UINT32_MAX, UINT32_MAX, UINT32_MAX,
                                        UINT32_MAX, UINT64_MAX};
    assert(click_abi_version(&rejected_version) == CLICK_ERROR_CALLBACK);
    assert(rejected_version.abi_major == 0);
    assert(rejected_version.feature_flags == 0);
    click_buffer_free(&guarded_reentry_buffer);
    assert(guarded_reentry_buffer.data == guarded_reentry_data);
    stale_callback_context = context;
    static const uint8_t stdout_bytes[] = "hello\n";
    static const uint8_t stderr_bytes[] = "note\n";
    assert(click_callback_output_write(
               context, CLICK_OUTPUT_STDOUT,
               (ClickBytesView){stdout_bytes, sizeof(stdout_bytes) - 1}) == CLICK_OK);
    assert(click_callback_output_write(
               context, CLICK_OUTPUT_STDERR,
               (ClickBytesView){stderr_bytes, sizeof(stderr_bytes) - 1}) == CLICK_OK);
    static const uint8_t value_bytes[] = "callback-value";
    ClickValueInput value = {
        CLICK_VALUE_STRING, 0, 0,
        {value_bytes, sizeof(value_bytes) - 1}};
    assert(click_callback_value_set(context, value) == CLICK_OK);
    return CLICK_CALLBACK_OK;
}

static ClickCallbackStatus null_callback(void *userdata, ClickCallbackContext context) {
    assert(userdata == NULL);
    assert(context.context_id != 0);
    ClickValueInput value = {CLICK_VALUE_NULL, 0, 0, {NULL, 0}};
    assert(click_callback_value_set(context, value) == CLICK_OK);
    return CLICK_CALLBACK_OK;
}

static ClickCallbackStatus exit_callback(void *userdata, ClickCallbackContext context) {
    assert(userdata == NULL);
    static const uint8_t bytes[] = "exit\n";
    assert(click_callback_output_write(
               context, CLICK_OUTPUT_STDOUT,
               (ClickBytesView){bytes, sizeof(bytes) - 1}) == CLICK_OK);
    assert(click_callback_exit(context, 17) == CLICK_OK);
    return CLICK_CALLBACK_CONTROL;
}

static void assert_callback_outcomes(void) {
    ClickCallbackStatus (*callbacks[])(void *, ClickCallbackContext) = {
        null_callback, exit_callback};
    const uint32_t outcomes[] = {
        CLICK_OUTCOME_COMPLETED, CLICK_OUTCOME_EXPLICIT_EXIT};
    for (size_t index = 0; index < 2; ++index) {
        ClickCallbackAdapterHandle *adapter = NULL;
        ClickCommandCallbackDescriptor callback_input = {
            sizeof(ClickCommandCallbackDescriptor), 0, NULL,
            callbacks[index], NULL, {0, 0}};
        assert(click_callback_adapter_new(callback_input, &adapter) == CLICK_OK);
        ClickCommandBuilder *builder = NULL;
        assert(click_command_builder_new(click_str("callback"), &builder) == CLICK_OK);
        assert(click_command_builder_set_callback(builder, adapter) == CLICK_OK);
        click_callback_adapter_destroy(&adapter);
        ClickCommandHandle *command = NULL;
        assert(click_command_builder_finish(&builder, &command) == CLICK_OK);
        ClickInvocationInput request = {
            click_str("callback"), NULL, 0, NULL, 0, click_str("/"),
            CLICK_PATH_POSIX, 0, UINT64_C(8), UINT64_C(1024)};
        ClickInvocationResultHandle *result = NULL;
        assert(click_command_invoke(command, request, &result) == CLICK_OK);
        uint32_t outcome = 0;
        assert(click_invocation_result_outcome(result, &outcome) == CLICK_OK);
        assert(outcome == outcomes[index]);
        if (outcome == CLICK_OUTCOME_COMPLETED) {
            ClickValueHandle *value = NULL;
            ClickValueTag tag = 0;
            assert(click_invocation_result_copy_value(result, &value) == CLICK_OK);
            assert(click_value_tag(value, &tag) == CLICK_OK);
            assert(tag == CLICK_VALUE_NULL);
            click_value_destroy(&value);
        } else {
            int32_t code = 0;
            uint64_t event_count = 0;
            assert(click_invocation_result_exit_code(result, &code) == CLICK_OK);
            assert(code == 17);
            assert(click_invocation_result_event_count(result, &event_count) == CLICK_OK);
            assert(event_count == 1);
        }
        click_command_destroy(&command);
        click_invocation_result_destroy(&result);
    }
}

static void assert_graph_contract(void) {
    ClickStr invalid_borrow = {(const uint8_t *)(uintptr_t)1, UINT64_C(1)};
    assert(click_command_builder_new(invalid_borrow, NULL) == CLICK_ERROR_NULL_ARGUMENT);

    ClickCommandBuilder *leaf = NULL;
    assert(click_command_builder_new(click_str("greet"), &leaf) == CLICK_OK);
    ClickCommandBuilder *original_leaf = leaf;
    assert(click_command_builder_new(invalid_borrow, &leaf) == CLICK_ERROR_INVALID_STATE);
    assert(leaf == original_leaf);
    static const uint8_t set_help_nul[] = {'b', 'a', 'd', 0, 'h'};
    assert(click_command_builder_set_help(
               leaf, (ClickStr){set_help_nul, sizeof(set_help_nul)}) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    static const uint8_t explicit_empty[] = {0};
    assert(click_command_builder_set_help(
               leaf, (ClickStr){explicit_empty, 0}) == CLICK_OK);
    assert(click_command_builder_set_help(leaf, click_str("Emit a greeting.")) == CLICK_OK);
    ClickCommandConfigInput command_config = {0};
    command_config.present = CLICK_COMMAND_CONFIG_EPILOG |
                             CLICK_COMMAND_CONFIG_SHORT_HELP |
                             CLICK_COMMAND_CONFIG_OPTIONS_METAVAR |
                             CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS |
                             CLICK_COMMAND_CONFIG_ALLOW_INTERSPERSED_ARGS;
    command_config.flags = CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS;
    command_config.epilog = click_str("Command epilog.");
    command_config.short_help = click_str("Greets one name.");
    command_config.options_metavar = click_str("[FLAGS]");
    assert(click_command_builder_configure(leaf, command_config) == CLICK_OK);
    ClickCommandConfigInput malformed_config = {0};
    malformed_config.help = click_str("omitted");
    assert(click_command_builder_configure(leaf, malformed_config) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    malformed_config = (ClickCommandConfigInput){0};
    malformed_config.present = UINT64_C(1) << 63;
    assert(click_command_builder_configure(leaf, malformed_config) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    malformed_config = (ClickCommandConfigInput){0};
    malformed_config.flags = CLICK_COMMAND_CONFIG_HIDDEN;
    assert(click_command_builder_configure(leaf, malformed_config) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    malformed_config = (ClickCommandConfigInput){0};
    malformed_config.reserved[0] = 1;
    assert(click_command_builder_configure(leaf, malformed_config) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    malformed_config = (ClickCommandConfigInput){0};
    malformed_config.present = CLICK_COMMAND_CONFIG_HELP;
    malformed_config.help = (ClickStr){NULL, 1};
    assert(click_command_builder_configure(leaf, malformed_config) ==
           CLICK_ERROR_NULL_ARGUMENT);
    static const uint8_t nul_help[] = {'b', 'a', 'd', 0, 'h'};
    malformed_config.help = (ClickStr){nul_help, sizeof(nul_help)};
    assert(click_command_builder_configure(leaf, malformed_config) ==
           CLICK_ERROR_INVALID_ARGUMENT);

    const char *invalid_options[] = {"--", "---x", "-ab"};
    for (size_t index = 0; index < sizeof(invalid_options) / sizeof(invalid_options[0]); ++index) {
        ClickStr invalid_name = click_str(invalid_options[index]);
        ClickOptionInput invalid = bool_option(&invalid_name, 1, "");
        assert(click_command_builder_add_option(leaf, invalid) ==
               CLICK_ERROR_INVALID_ARGUMENT);
    }
    ClickStr malformed_name = click_str("--malformed");
    ClickOptionInput malformed = bool_option(&malformed_name, 1, "");
    malformed.reserved[0] = 1;
    assert(click_command_builder_add_option(leaf, malformed) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    malformed.reserved[0] = 0;
    malformed.required = 2;
    assert(click_command_builder_add_option(leaf, malformed) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    static const uint8_t invalid_utf8_name[] = {0xff};
    malformed.required = 0;
    ClickStr invalid_name = {invalid_utf8_name, sizeof(invalid_utf8_name)};
    malformed.names = &invalid_name;
    assert(click_command_builder_add_option(leaf, malformed) ==
           CLICK_ERROR_INVALID_UTF8);

    ClickStr option_name = click_str("--shout");
    ClickOptionInput option = bool_option(&option_name, 1, "Uppercase the greeting.");
    assert(click_command_builder_add_option(leaf, option) == CLICK_OK);
    assert(click_command_builder_add_option(leaf, option) == CLICK_ERROR_INVALID_ARGUMENT);
    ClickStr shared_dest_name = click_str("--uppercase");
    ClickOptionInput shared_dest = bool_option(&shared_dest_name, 1, "Same destination.");
    shared_dest.dest = optional_str("shout");
    assert(click_command_builder_add_option(leaf, shared_dest) == CLICK_OK);

    ClickStr count_names[] = {click_str("--count"), click_str("-c")};
    ClickOptionInput count = {0};
    count.struct_size = sizeof(ClickOptionInput);
    count.struct_version = CLICK_OPTION_INPUT_VERSION;
    count.names = count_names;
    count.names_len = 2;
    count.help = optional_str("Number of greetings.");
    count.type_.tag = CLICK_PARAMETER_TYPE_INT_RANGE;
    count.type_.flags = CLICK_PARAMETER_TYPE_BOUND_MIN |
                        CLICK_PARAMETER_TYPE_BOUND_MAX;
    count.type_.integer_min = 1;
    count.type_.integer_max = 3;
    count.action = CLICK_OPTION_ACTION_VALUE;
    count.nargs_kind = CLICK_NARGS_COUNT;
    count.nargs_count = 1;
    assert(click_command_builder_add_option(leaf, count) == CLICK_OK);

    ClickStr help_names[] = {click_str("--assist"), click_str("-h")};
    ClickOptionInput help_option = custom_help_option(help_names, 2);
    ClickStr colliding_help_name = click_str("--shout");
    ClickOptionInput colliding_help = custom_help_option(&colliding_help_name, 1);
    assert(click_command_builder_set_help_option(leaf, colliding_help) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    assert(click_command_builder_set_help_option(leaf, help_option) == CLICK_OK);
    ClickOptionInput invalid_help = help_option;
    invalid_help.eager = 0;
    assert(click_command_builder_set_help_option(leaf, invalid_help) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    ClickArgumentInput argument = string_argument(click_str("name"), "Name to greet.", 1);
    assert(click_command_builder_add_argument(leaf, argument) == CLICK_OK);
    ClickStr colliding_destination_name = click_str("--person");
    ClickOptionInput colliding_destination =
        bool_option(&colliding_destination_name, 1, "Conflicts with argument.");
    colliding_destination.dest = optional_str("name");
    assert(click_command_builder_add_option(leaf, colliding_destination) ==
           CLICK_ERROR_INVALID_ARGUMENT);

    ClickCommandCallbackDescriptor callback_input = {
        sizeof(ClickCommandCallbackDescriptor), 0, NULL,
        canonical_callback, canonical_callback_drop, {0, 0}};
    static const uint8_t reentry_seed[] = {'g', 'u', 'a', 'r', 'd'};
    assert(click_buffer_copy(
               (ClickBytesView){reentry_seed, sizeof(reentry_seed)},
               &guarded_reentry_buffer) == CLICK_OK);
    guarded_reentry_data = guarded_reentry_buffer.data;
    ClickCallbackAdapterHandle *adapter = NULL;
    assert(click_callback_adapter_new(callback_input, &adapter) == CLICK_OK);
    assert(click_command_builder_set_callback(leaf, adapter) == CLICK_OK);
    click_callback_adapter_destroy(&adapter);
    assert(adapter == NULL);
    assert(callback_drop_count == 0);

    uint8_t *oversized_help = malloc((size_t)CLICK_GRAPH_MAX_COPIED_BYTES + 1);
    assert(oversized_help != NULL);
    memset(oversized_help, 'x', (size_t)CLICK_GRAPH_MAX_COPIED_BYTES + 1);
    ClickStr oversized_help_view = {
        oversized_help, CLICK_GRAPH_MAX_COPIED_BYTES + UINT64_C(1)};
    assert(click_command_builder_set_help(leaf, oversized_help_view) ==
           CLICK_ERROR_LIMIT_EXCEEDED);
    free(oversized_help);
    assert(click_command_builder_set_help(leaf, click_str("Emit a greeting.")) == CLICK_OK);

    ClickCommandBuilder **alias_slot = &leaf;
    assert(click_command_builder_finish(alias_slot, (ClickCommandHandle **)alias_slot) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    assert(leaf == original_leaf);

    ClickCommandHandle *child = NULL;
    assert(click_command_builder_finish(&leaf, &child) == CLICK_OK);
    assert(leaf == NULL);

    ClickGroupBuilder *group = NULL;
    assert(click_group_builder_new(click_str("bindings-core"), &group) == CLICK_OK);
    ClickStr root_verbose_name = click_str("--verbose");
    ClickOptionInput root_verbose =
        bool_option(&root_verbose_name, 1, "Verbose root output.");
    assert(click_group_builder_add_option(group, root_verbose) == CLICK_OK);
    ClickStr root_help_names[] = {click_str("--root-help"), click_str("-H")};
    assert(click_group_builder_set_help(
               group, (ClickStr){set_help_nul, sizeof(set_help_nul)}) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    assert(click_group_builder_set_help(
               group, (ClickStr){explicit_empty, 0}) == CLICK_OK);
    assert(click_group_builder_set_help(group, click_str("Binding-safe graph.")) == CLICK_OK);
    ClickGroupConfigInput group_config = {0};
    group_config.present = CLICK_GROUP_CONFIG_EPILOG |
                           CLICK_GROUP_CONFIG_SHORT_HELP |
                           CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR |
                           CLICK_GROUP_CONFIG_ADD_HELP_OPTION;
    group_config.epilog = click_str("Group epilog.");
    group_config.short_help = click_str("Binding-safe root.");
    group_config.subcommand_metavar = click_str("ACTION [ARGS]...");
    assert(click_group_builder_configure(group, group_config) == CLICK_OK);
    assert(click_group_builder_set_help_option(
               group, custom_help_option(root_help_names, 2)) == CLICK_OK);
    ClickGroupConfigInput contradictory_group = {0};
    contradictory_group.present = CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND |
                                  CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED;
    contradictory_group.flags = contradictory_group.present;
    assert(click_group_builder_configure(group, contradictory_group) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    ClickGroupConfigInput malformed_group = {0};
    malformed_group.present = CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR;
    static const uint8_t nul_metavar[] = {'B', 'A', 'D', 0, 'M'};
    malformed_group.subcommand_metavar =
        (ClickStr){nul_metavar, sizeof(nul_metavar)};
    assert(click_group_builder_configure(group, malformed_group) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    ClickCommandRegistrationInput missing_aliases = {
        click_str("missing"), NULL, 1, {0}};
    assert(click_group_builder_add_command_registration(
               group, child, missing_aliases) == CLICK_ERROR_NULL_ARGUMENT);
    ClickCommandRegistrationInput oversized_aliases = {
        click_str("oversized"), (const ClickStr *)(uintptr_t)1,
        CLICK_GRAPH_MAX_CHILDREN + UINT64_C(1), {0}};
    assert(click_group_builder_add_command_registration(
               group, child, oversized_aliases) == CLICK_ERROR_LIMIT_EXCEEDED);
    ClickCommandRegistrationInput reserved_registration = {
        click_str("reserved"), NULL, 0, {1, 0, 0, 0}};
    assert(click_group_builder_add_command_registration(
               group, child, reserved_registration) == CLICK_ERROR_INVALID_ARGUMENT);
    static const uint8_t invalid_alias_bytes[] = {0xff};
    ClickStr invalid_aliases[] = {
        {invalid_alias_bytes, sizeof(invalid_alias_bytes)}};
    ClickCommandRegistrationInput invalid_registration = {
        click_str("invalid"), invalid_aliases, 1, {0}};
    assert(click_group_builder_add_command_registration(
               group, child, invalid_registration) == CLICK_ERROR_INVALID_UTF8);
    ClickStr aliases[] = {click_str("hi"), click_str("hello")};
    ClickCommandRegistrationInput registration = {
        click_str("greet"), aliases, 2, {0}};
    assert(click_group_builder_add_command_registration(group, child, registration) == CLICK_OK);
    assert(click_group_builder_add_command_registration(group, child, registration) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    click_command_destroy(&child);
    assert(child == NULL);

    ClickCommandHandle *root = NULL;
    assert(click_group_builder_finish(&group, &root) == CLICK_OK);
    assert(group == NULL);
    uint64_t root_id = 0;
    assert(click_command_root_id(root, &root_id) == CLICK_OK);
    assert(root_id == UINT64_C(1));

    ClickBuffer snapshot = {NULL, 0};
    static const uint8_t live_seed[] = {'x'};
    assert(click_buffer_copy((ClickBytesView){live_seed, sizeof(live_seed)}, &snapshot) == CLICK_OK);
    uint8_t *snapshot_live_data = snapshot.data;
    assert(click_command_snapshot(root, &snapshot) == CLICK_ERROR_INVALID_STATE);
    assert(snapshot.data == snapshot_live_data);
    click_buffer_free(&snapshot);
    assert(click_command_snapshot(root, &snapshot) == CLICK_OK);
    assert(snapshot.data != NULL);
    assert(snapshot.len > UINT64_C(40));
    ClickBuffer repeated_snapshot = {NULL, 0};
    assert(click_command_snapshot(root, &repeated_snapshot) == CLICK_OK);
    assert(repeated_snapshot.len == snapshot.len);
    assert(memcmp(repeated_snapshot.data, snapshot.data, (size_t)snapshot.len) == 0);
    click_buffer_free(&repeated_snapshot);
    click_buffer_free(&snapshot);

    ClickStr success_argv[] = {
        click_str("--verbose"), click_str("hi"), click_str("--count"),
        click_str("3"), click_str("Ada")};
    ClickEnvironmentInput environment[] = {
        {click_str("CLICK_CANONICAL"), click_str("explicit")}};
    ClickInvocationInput request = {
        click_str("bindings-core"), success_argv, 5,
        environment, 1, click_str("/workspace"), CLICK_PATH_POSIX, 0,
        UINT64_C(32), UINT64_C(4096)};
    ClickInvocationResultHandle *result = NULL;
    ClickInvocationInput malformed_request = request;
    malformed_request.reserved = 1;
    assert(click_command_invoke(root, malformed_request, &result) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    assert(result == NULL);
    malformed_request = request;
    malformed_request.path_flavor = UINT32_C(99);
    assert(click_command_invoke(root, malformed_request, &result) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    malformed_request = request;
    malformed_request.output_events = CLICK_INVOCATION_MAX_OUTPUT_EVENTS + UINT64_C(1);
    assert(click_command_invoke(root, malformed_request, &result) ==
           CLICK_ERROR_LIMIT_EXCEEDED);
    ClickStr oversized_argv[] = {{
        (const uint8_t *)(uintptr_t)1,
        CLICK_INVOCATION_MAX_ARG_BYTES + UINT64_C(1)}};
    malformed_request = request;
    malformed_request.argv = oversized_argv;
    malformed_request.argv_len = 1;
    assert(click_command_invoke(root, malformed_request, &result) ==
           CLICK_ERROR_LIMIT_EXCEEDED);
    assert(result == NULL);
    ClickStr aggregate_argv[] = {
        {(const uint8_t *)(uintptr_t)1, UINT64_C(9) * UINT64_C(1024) * UINT64_C(1024)},
        {(const uint8_t *)(uintptr_t)1, UINT64_C(9) * UINT64_C(1024) * UINT64_C(1024)},
    };
    malformed_request = request;
    malformed_request.argv = aggregate_argv;
    malformed_request.argv_len = 2;
    assert(click_command_invoke(root, malformed_request, &result) ==
           CLICK_ERROR_LIMIT_EXCEEDED);
    assert(result == NULL);
    ClickInvocationInput zero_limits = request;
    zero_limits.argv_len = 1;
    zero_limits.output_events = 0;
    zero_limits.output_bytes = 0;
    assert(click_command_invoke(root, zero_limits, &result) == CLICK_OK);
    click_invocation_result_destroy(&result);
    assert(click_command_invoke(root, request, &result) == CLICK_OK);
    ClickInvocationResultHandle *original_result = result;
    assert(click_command_invoke(root, malformed_request, &result) ==
           CLICK_ERROR_INVALID_STATE);
    assert(result == original_result);
    uint32_t outcome = 0;
    int32_t exit_code = -1;
    uint64_t event_count = UINT64_C(99);
    uint64_t invocation_id = 0;
    assert(click_invocation_result_id(result, &invocation_id) == CLICK_OK);
    assert(invocation_id == UINT64_C(1));
    assert(click_invocation_result_outcome(result, &outcome) == CLICK_OK);
    assert(outcome == CLICK_OUTCOME_COMPLETED);
    assert(click_invocation_result_exit_code(result, &exit_code) == CLICK_OK);
    assert(exit_code == 0);
    assert(click_invocation_result_event_count(result, &event_count) == CLICK_OK);
    assert(event_count == 2);
    assert(click_invocation_result_outcome(result, NULL) == CLICK_ERROR_NULL_ARGUMENT);
    assert(click_invocation_result_exit_code(result, NULL) == CLICK_ERROR_NULL_ARGUMENT);
    ClickBuffer stdout_bytes = {NULL, 0};
    assert(click_invocation_result_copy_stdout(result, &stdout_bytes) == CLICK_OK);
    assert(stdout_bytes.len == 6);
    assert(memcmp(stdout_bytes.data, "hello\n", 6) == 0);
    click_buffer_free(&stdout_bytes);
    ClickOutputEvent first_event = {0};
    assert(click_invocation_result_event(result, 0, &first_event) == CLICK_OK);
    assert(first_event.sequence == 0);
    assert(first_event.stream == CLICK_OUTPUT_STDOUT);
    assert(first_event.origin == CLICK_OUTPUT_ORIGIN_COMMAND_CALLBACK);
    assert(first_event.flush_after == 0);
    assert(first_event.delivered_prefix_bytes == 0);
    assert(first_event.bytes.len == 6);
    assert(memcmp(first_event.bytes.data, "hello\n", 6) == 0);
    click_output_event_destroy(&first_event);
    assert(click_callback_output_write(
               stale_callback_context, CLICK_OUTPUT_STDOUT,
               (ClickBytesView){(const uint8_t *)(uintptr_t)1, 1}) ==
           CLICK_ERROR_INVALID_STATE);
    assert(click_buffer_copy((ClickBytesView){live_seed, sizeof(live_seed)}, &stdout_bytes) ==
           CLICK_OK);
    uint8_t *stdout_live_data = stdout_bytes.data;
    assert(click_invocation_result_copy_stdout(result, &stdout_bytes) ==
           CLICK_ERROR_INVALID_STATE);
    assert(stdout_bytes.data == stdout_live_data);
    click_buffer_free(&stdout_bytes);
    assert(click_invocation_result_copy_stderr(result, &stdout_bytes) == CLICK_OK);
    assert(stdout_bytes.len == 5);
    assert(memcmp(stdout_bytes.data, "note\n", 5) == 0);
    click_buffer_free(&stdout_bytes);
    assert(click_invocation_result_copy_combined(result, &stdout_bytes) == CLICK_OK);
    assert(stdout_bytes.len == 11);
    assert(memcmp(stdout_bytes.data, "hello\nnote\n", 11) == 0);
    click_buffer_free(&stdout_bytes);
    ClickValueHandle *completed = NULL;
    assert(click_invocation_result_copy_value(result, &completed) == CLICK_OK);
    ClickValueTag completed_tag = 0;
    assert(click_value_tag(completed, &completed_tag) == CLICK_OK);
    assert(completed_tag == CLICK_VALUE_STRING);
    assert(click_value_copy_string(completed, &stdout_bytes) == CLICK_OK);
    assert(stdout_bytes.len == 14);
    assert(memcmp(stdout_bytes.data, "callback-value", 14) == 0);
    click_buffer_free(&stdout_bytes);
    click_value_destroy(&completed);
    ClickRenderArtifact render_artifact = {0};
    assert(click_invocation_result_snapshot(result, &render_artifact) ==
           CLICK_ERROR_INVALID_STATE);
    ClickOutputEvent absent_event = {0};
    assert(click_invocation_result_event(result, 2, &absent_event) == CLICK_ERROR_INVALID_ARGUMENT);
    click_output_event_destroy(&absent_event);
    click_invocation_result_destroy(&result);
    assert(callback_drop_count == 0);

    ClickStr invalid_count_argv[] = {
        click_str("greet"), click_str("--count"), click_str("9"), click_str("Ada")};
    request.argv = invalid_count_argv;
    request.argv_len = 4;
    assert(click_command_invoke(root, request, &result) == CLICK_OK);
    assert(click_invocation_result_outcome(result, &outcome) == CLICK_OK);
    assert(outcome == CLICK_OUTCOME_ERROR);
    click_invocation_result_destroy(&result);

    ClickStr help_argv[] = {click_str("greet"), click_str("-h")};
    request.argv = help_argv;
    request.argv_len = 2;
    assert(click_command_invoke(root, request, &result) == CLICK_OK);
    assert(click_invocation_result_outcome(result, &outcome) == CLICK_OK);
    assert(outcome == CLICK_OUTCOME_HELP);
    ClickRenderSlot render_slot = {0};
    assert(click_invocation_result_render_slot(result, &render_slot) == CLICK_OK);
    assert(render_slot.present == 1);
    assert(render_slot.channel == CLICK_RENDER_CHANNEL_STDOUT);
    assert(click_invocation_result_snapshot(result, &render_artifact) == CLICK_OK);
    assert(render_artifact.bytes.len > UINT64_C(40));
    assert(render_artifact.receipt.snapshot_kind == CLICK_SNAPSHOT_KIND_HELP_BUNDLE);
    assert(render_artifact.receipt.required_operation_role == CLICK_RENDER_ROLE_COMMAND_HELP);
    assert(render_artifact.insertion.slot_id == render_slot.slot_id);
    ClickRenderArtifact repeated_result_snapshot = {0};
    assert(click_invocation_result_snapshot(result, &repeated_result_snapshot) == CLICK_OK);
    assert(repeated_result_snapshot.bytes.len == render_artifact.bytes.len);
    assert(memcmp(repeated_result_snapshot.bytes.data, render_artifact.bytes.data,
                  (size_t)render_artifact.bytes.len) == 0);
    static const uint8_t rendered_help[] = {'r', 'e', 'n', 'd', 'e', 'r', 'e', 'd', '\n'};
    ClickRendererReceiptInput renderer_receipt = {0};
    renderer_receipt.struct_size = sizeof(ClickRendererReceiptInput);
    renderer_receipt.struct_version = CLICK_RENDERER_RECEIPT_INPUT_VERSION;
    renderer_receipt.render_request_id = render_artifact.receipt.render_request_id;
    renderer_receipt.operation_role = render_artifact.receipt.required_operation_role;
    memcpy(renderer_receipt.input_artifact_sha256,
           render_artifact.receipt.artifact_sha256,
           sizeof(renderer_receipt.input_artifact_sha256));
    renderer_receipt.output_byte_length = sizeof(rendered_help);
    uint32_t resolution_error = UINT32_MAX;
    assert(click_invocation_result_resolve_render_slot(
               result, &render_artifact, renderer_receipt,
               (ClickBytesView){rendered_help, sizeof(rendered_help)},
               &resolution_error) == CLICK_OK);
    assert(resolution_error == 0);
    assert(click_invocation_result_copy_stdout(result, &stdout_bytes) == CLICK_OK);
    assert(stdout_bytes.len == sizeof(rendered_help));
    assert(memcmp(stdout_bytes.data, rendered_help, sizeof(rendered_help)) == 0);
    click_buffer_free(&stdout_bytes);
    assert(click_invocation_result_resolve_render_slot(
               result, &render_artifact, renderer_receipt,
               (ClickBytesView){rendered_help, sizeof(rendered_help)},
               &resolution_error) == CLICK_ERROR_INVALID_STATE);
    assert(resolution_error == CLICK_RENDER_RESOLUTION_DUPLICATE);
    click_render_artifact_destroy(&repeated_result_snapshot);
    click_render_artifact_destroy(&render_artifact);
    click_invocation_result_destroy(&result);

    ClickStr root_help_argv[] = {click_str("-H")};
    request.argv = root_help_argv;
    request.argv_len = 1;
    assert(click_command_invoke(root, request, &result) == CLICK_OK);
    assert(click_invocation_result_outcome(result, &outcome) == CLICK_OK);
    assert(outcome == CLICK_OUTCOME_HELP);
    click_invocation_result_destroy(&result);

    ClickStr error_argv[] = {click_str("greet")};
    request.argv = error_argv;
    request.argv_len = 1;
    assert(click_command_invoke(root, request, &result) == CLICK_OK);
    click_command_destroy(&root);
    assert(root == NULL);
    assert(click_invocation_result_outcome(result, &outcome) == CLICK_OK);
    assert(outcome == CLICK_OUTCOME_ERROR);
    assert(click_invocation_result_exit_code(result, &exit_code) == CLICK_OK);
    assert(exit_code == 2);
    assert(click_invocation_result_snapshot(result, &render_artifact) == CLICK_OK);
    assert(render_artifact.bytes.len > UINT64_C(40));
    assert(render_artifact.receipt.snapshot_kind == CLICK_SNAPSHOT_KIND_ERROR_BUNDLE);
    assert(render_artifact.insertion.channel == CLICK_RENDER_CHANNEL_STDERR);
    click_render_artifact_destroy(&render_artifact);
    click_invocation_result_destroy(&result);
    assert(callback_drop_count == 1);
    assert(guarded_reentry_buffer.data == guarded_reentry_data);
    click_buffer_free(&guarded_reentry_buffer);
    guarded_reentry_data = NULL;

    click_command_builder_destroy(&leaf);
    click_group_builder_destroy(&group);

    ClickGroupBuilder *argument_group = NULL;
    assert(click_group_builder_new(click_str("argument-root"), &argument_group) == CLICK_OK);
    ClickArgumentInput root_argument =
        string_argument(click_str("root-value"), "Optional root value.", 0);
    assert(click_group_builder_add_argument(argument_group, root_argument) == CLICK_OK);
    ClickCommandHandle *argument_root = NULL;
    assert(click_group_builder_finish(&argument_group, &argument_root) == CLICK_OK);
    click_command_destroy(&argument_root);
}

static void assert_snapshot_limit_contract(void) {
    ClickGroupBuilder *group = NULL;
    assert(click_group_builder_new(click_str("large-root"), &group) == CLICK_OK);
    const size_t help_len = (size_t)CLICK_GRAPH_MAX_COPIED_BYTES - 32;
    uint8_t *large_help = malloc(help_len);
    assert(large_help != NULL);
    memset(large_help, 'x', help_len);
    const char *names[] = {"large-0", "large-1", "large-2", "large-3", "large-4"};
    for (size_t index = 0; index < sizeof(names) / sizeof(names[0]); ++index) {
        ClickCommandBuilder *builder = NULL;
        assert(click_command_builder_new(click_str(names[index]), &builder) == CLICK_OK);
        assert(click_command_builder_set_help(
                   builder, (ClickStr){large_help, (uint64_t)help_len}) == CLICK_OK);
        ClickCommandHandle *child = NULL;
        assert(click_command_builder_finish(&builder, &child) == CLICK_OK);
        assert(click_group_builder_add_command(group, child) == CLICK_OK);
        click_command_destroy(&child);
    }
    free(large_help);
    ClickCommandHandle *root = NULL;
    assert(click_group_builder_finish(&group, &root) == CLICK_OK);
    ClickBuffer snapshot = {NULL, 0};
    assert(click_command_snapshot(root, &snapshot) == CLICK_ERROR_LIMIT_EXCEEDED);
    assert(snapshot.data == NULL);
    assert(snapshot.len == 0);
    click_command_destroy(&root);
}

static void assert_buffer_contract(void) {
    static const uint8_t expected[] = {'a', 0, 'b'};
    ClickBytesView input = {expected, sizeof(expected)};
    ClickBuffer output = {0};
    assert(click_buffer_copy(input, &output) == CLICK_OK);
    assert(output.len == sizeof(expected));
    assert(memcmp(output.data, expected, sizeof(expected)) == 0);
    /* A struct copy aliases the one allocation; only `output` is freed. */
    ClickBuffer alias = output;
    assert(alias.data == output.data);
    assert(alias.len == output.len);
    click_buffer_free(&output);
    assert(output.data == NULL);
    assert(output.len == 0);
    click_buffer_free(&output);
    click_buffer_free(NULL);
    alias.data = NULL;
    alias.len = 0;

    ClickBuffer neutral_with_bad_len = {NULL, UINT64_C(99)};
    click_buffer_free(&neutral_with_bad_len);
    assert(neutral_with_bad_len.data == NULL);
    assert(neutral_with_bad_len.len == 0);

    ClickBytesView empty = {NULL, 0};
    assert(click_buffer_copy(empty, &output) == CLICK_OK);
    assert(output.data == NULL);
    assert(output.len == 0);

    ClickBuffer poisoned = {NULL, 0};
    ClickBytesView missing = {NULL, UINT64_C(1)};
    assert(click_buffer_copy(missing, &poisoned) == CLICK_ERROR_NULL_ARGUMENT);
    assert(poisoned.data == NULL);
    assert(poisoned.len == 0);

    ClickBytesView oversized = {
        (const uint8_t *)(uintptr_t)1,
        CLICK_MAX_BORROWED_BYTES + UINT64_C(1),
    };
    assert(click_buffer_copy(oversized, &poisoned) == CLICK_ERROR_LIMIT_EXCEEDED);
    assert(poisoned.data == NULL);
    assert(poisoned.len == 0);

    assert(click_buffer_copy(input, &poisoned) == CLICK_OK);
    uint8_t *live_data = poisoned.data;
    uint64_t live_len = poisoned.len;
    assert(click_buffer_copy(input, &poisoned) == CLICK_ERROR_INVALID_STATE);
    assert(poisoned.data == live_data);
    assert(poisoned.len == live_len);
    click_buffer_free(&poisoned);

    ClickBuffer overlapped_output = {NULL, 0};
    ClickBytesView overlapped_input = {
        (const uint8_t *)&overlapped_output,
        sizeof(overlapped_output),
    };
    assert(click_buffer_copy(overlapped_input, &overlapped_output) == CLICK_ERROR_INVALID_ARGUMENT);
    assert(overlapped_output.data == NULL);
    assert(overlapped_output.len == 0);

    assert(click_buffer_copy(input, NULL) == CLICK_ERROR_NULL_ARGUMENT);
}

static void assert_value_contract(void) {
    ClickValueHandle *value = NULL;
    ClickValueTag tag = 0;
    ClickValueInput input = {CLICK_VALUE_NULL, 0, 0, {NULL, 0}};
    assert(click_value_new(input, &value) == CLICK_OK);
    assert(click_value_tag(value, &tag) == CLICK_OK);
    assert(tag == CLICK_VALUE_NULL);
    click_value_destroy(&value);
    assert(value == NULL);
    click_value_destroy(&value);

    input.tag = CLICK_VALUE_BOOL;
    input.integer = 1;
    assert(click_value_new(input, &value) == CLICK_OK);
    uint8_t boolean = 0;
    assert(click_value_get_bool(value, &boolean) == CLICK_OK);
    assert(boolean == 1);
    int64_t integer = 99;
    assert(click_value_get_i64(value, &integer) == CLICK_ERROR_INVALID_STATE);
    assert(integer == 0);
    click_value_destroy(&value);

    input.tag = CLICK_VALUE_I64;
    input.integer = -42;
    assert(click_value_new(input, &value) == CLICK_OK);
    assert(click_value_get_i64(value, &integer) == CLICK_OK);
    assert(integer == -42);
    click_value_destroy(&value);

    static const uint8_t string_bytes[] = {'h', 0, 'i'};
    input.tag = CLICK_VALUE_STRING;
    input.integer = 0;
    input.bytes.data = string_bytes;
    input.bytes.len = sizeof(string_bytes);
    assert(click_value_new(input, &value) == CLICK_OK);
    ClickBuffer copied = {NULL, 0};
    assert(click_value_copy_string(value, &copied) == CLICK_OK);
    assert(copied.len == sizeof(string_bytes));
    assert(memcmp(copied.data, string_bytes, sizeof(string_bytes)) == 0);
    click_buffer_free(&copied);
    click_value_destroy(&value);

    static const uint8_t raw_bytes[] = {0xff, 0, 1};
    input.tag = CLICK_VALUE_BYTES;
    input.bytes.data = raw_bytes;
    input.bytes.len = sizeof(raw_bytes);
    assert(click_value_new(input, &value) == CLICK_OK);
    assert(click_value_copy_bytes(value, &copied) == CLICK_OK);
    assert(copied.len == sizeof(raw_bytes));
    assert(memcmp(copied.data, raw_bytes, sizeof(raw_bytes)) == 0);
    click_buffer_free(&copied);

    ClickValueHandle *live = value;
    input.tag = CLICK_VALUE_NULL;
    input.bytes.data = NULL;
    input.bytes.len = 0;
    assert(click_value_new(input, &value) == CLICK_ERROR_INVALID_STATE);
    assert(value == live);
    click_value_destroy(&value);

    input.tag = UINT32_C(999);
    assert(click_value_new(input, &value) == CLICK_ERROR_INVALID_ARGUMENT);
    assert(value == NULL);
    input.tag = CLICK_VALUE_F64;
    assert(click_value_new(input, &value) == CLICK_ERROR_UNSUPPORTED);
    assert(value == NULL);
    input.tag = CLICK_VALUE_NULL;
    input.reserved = 1;
    assert(click_value_new(input, &value) == CLICK_ERROR_INVALID_ARGUMENT);
    assert(value == NULL);
    input.reserved = 0;
    input.integer = 1;
    assert(click_value_new(input, &value) == CLICK_ERROR_INVALID_ARGUMENT);
    assert(value == NULL);
    input.integer = 0;
    input.tag = CLICK_VALUE_BYTES;
    input.bytes.data = NULL;
    input.bytes.len = UINT64_C(1);
    assert(click_value_new(input, &value) == CLICK_ERROR_NULL_ARGUMENT);
    assert(value == NULL);
    input.bytes.data = (const uint8_t *)(uintptr_t)1;
    input.bytes.len = CLICK_MAX_BORROWED_BYTES + UINT64_C(1);
    assert(click_value_new(input, &value) == CLICK_ERROR_LIMIT_EXCEEDED);
    assert(value == NULL);
    static const uint8_t invalid_utf8[] = {0xff};
    input.tag = CLICK_VALUE_STRING;
    input.bytes.data = invalid_utf8;
    input.bytes.len = sizeof(invalid_utf8);
    assert(click_value_new(input, &value) == CLICK_ERROR_INVALID_UTF8);
    assert(value == NULL);

    tag = UINT32_C(99);
    assert(click_value_tag(NULL, &tag) == CLICK_ERROR_NULL_ARGUMENT);
    assert(tag == 0);
    assert(click_value_tag(NULL, NULL) == CLICK_ERROR_NULL_ARGUMENT);

    ClickValueHandle *floating = NULL;
    assert(click_value_new_f64_bits(UINT64_C(0x7ff0000000000001), &floating) == CLICK_OK);
    uint64_t float_bits = 0;
    assert(click_value_get_f64_bits(floating, &float_bits) == CLICK_OK);
    assert(float_bits == UINT64_C(0x7ff8000000000000));

    ClickValueHandle *datetime = NULL;
    ClickDateTimeValue datetime_input = {INT64_C(1700000000), UINT32_C(123456789), 0};
    assert(click_value_new_datetime(datetime_input, &datetime) == CLICK_OK);
    ClickDateTimeValue datetime_output = {0};
    assert(click_value_get_datetime(datetime, &datetime_output) == CLICK_OK);
    assert(datetime_output.unix_seconds == datetime_input.unix_seconds);
    assert(datetime_output.nanosecond == datetime_input.nanosecond);

    static const uint8_t uuid_bytes[16] = {
        0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0,
        1, 2, 3, 4, 5, 6, 7, 8,
    };
    ClickValueHandle *uuid = NULL;
    assert(click_value_new_uuid((ClickBytesView){uuid_bytes, sizeof(uuid_bytes)}, &uuid) ==
           CLICK_OK);
    assert(click_value_copy_uuid(uuid, &copied) == CLICK_OK);
    assert(copied.len == sizeof(uuid_bytes));
    assert(memcmp(copied.data, uuid_bytes, sizeof(uuid_bytes)) == 0);
    click_buffer_free(&copied);

    const ClickValueHandle *items[] = {floating, datetime, uuid};
    ClickValueHandle *tuple = NULL;
    assert(click_value_new_sequence(CLICK_VALUE_TUPLE, items, 3, &tuple) == CLICK_OK);
    uint64_t item_count = 0;
    assert(click_value_container_len(tuple, &item_count) == CLICK_OK);
    assert(item_count == 3);
    ClickValueHandle *copied_item = NULL;
    assert(click_value_copy_item(tuple, 1, &copied_item) == CLICK_OK);
    assert(click_value_tag(copied_item, &tag) == CLICK_OK);
    assert(tag == CLICK_VALUE_DATETIME);

    static const uint8_t first_key[] = {'f', 'i', 'r', 's', 't'};
    static const uint8_t second_key[] = {'s', 'e', 'c', 'o', 'n', 'd'};
    ClickMapEntryInput entries[] = {
        {{first_key, sizeof(first_key)}, tuple, {0, 0}},
        {{second_key, sizeof(second_key)}, uuid, {0, 0}},
    };
    ClickValueHandle *map = NULL;
    assert(click_value_new_map(entries, 2, &map) == CLICK_OK);
    assert(click_value_container_len(map, &item_count) == CLICK_OK);
    assert(item_count == 2);
    assert(click_value_copy_map_key(map, 1, &copied) == CLICK_OK);
    assert(copied.len == sizeof(second_key));
    assert(memcmp(copied.data, second_key, sizeof(second_key)) == 0);
    click_buffer_free(&copied);
    ClickValueHandle *copied_map_value = NULL;
    assert(click_value_copy_map_value(map, 0, &copied_map_value) == CLICK_OK);
    assert(click_value_container_len(copied_map_value, &item_count) == CLICK_OK);
    assert(item_count == 3);

    ClickValueHandle *malformed_output = NULL;
    assert(click_value_new_sequence(CLICK_VALUE_MAP, NULL, 0, &malformed_output) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    assert(malformed_output == NULL);
    assert(click_value_new_sequence(CLICK_VALUE_LIST, (const ClickValueHandle *const *)(uintptr_t)1,
                                    CLICK_VALUE_MAX_CONTAINER_ITEMS + UINT64_C(1),
                                    &malformed_output) == CLICK_ERROR_LIMIT_EXCEEDED);
    assert(malformed_output == NULL);
    ClickMapEntryInput duplicate_entries[] = {entries[0], entries[0]};
    assert(click_value_new_map(duplicate_entries, 2, &malformed_output) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    assert(malformed_output == NULL);
    ClickDateTimeValue invalid_datetime = {0, UINT32_C(1000000000), 0};
    assert(click_value_new_datetime(invalid_datetime, &malformed_output) ==
           CLICK_ERROR_INVALID_ARGUMENT);
    assert(malformed_output == NULL);

    click_value_destroy(&copied_map_value);
    click_value_destroy(&map);
    click_value_destroy(&copied_item);
    click_value_destroy(&tuple);
    click_value_destroy(&uuid);
    click_value_destroy(&datetime);
    click_value_destroy(&floating);

    input.tag = CLICK_VALUE_I64;
    input.integer = 7;
    input.bytes.data = NULL;
    input.bytes.len = 0;
    assert(click_value_new(input, &value) == CLICK_OK);
    ClickBuffer wrong_payload = {NULL, 0};
    assert(click_value_copy_string(value, &wrong_payload) == CLICK_ERROR_INVALID_STATE);
    assert(wrong_payload.data == NULL);
    assert(wrong_payload.len == 0);
    static const uint8_t owner_seed[] = {'x'};
    assert(click_buffer_copy((ClickBytesView){owner_seed, sizeof(owner_seed)},
                             &wrong_payload) == CLICK_OK);
    uint8_t *owner_data = wrong_payload.data;
    uint64_t owner_len = wrong_payload.len;
    assert(click_value_copy_bytes(value, &wrong_payload) == CLICK_ERROR_INVALID_STATE);
    assert(wrong_payload.data == owner_data);
    assert(wrong_payload.len == owner_len);
    click_buffer_free(&wrong_payload);
    click_value_destroy(&value);
}

int main(void) {
    ClickAbiVersion version = {0};
    assert(click_abi_version(&version) == CLICK_OK);
    assert(version.abi_major == 1);
    assert(version.snapshot_major == 1);
    assert(version.feature_flags == (CLICK_FEATURE_OWNED_BUFFERS | CLICK_FEATURE_VALUES |
                                     CLICK_FEATURE_COMMAND_GRAPHS | CLICK_FEATURE_SNAPSHOTS |
                                     CLICK_FEATURE_INVOCATION |
                                     CLICK_FEATURE_COMMAND_CALLBACKS |
                                     CLICK_FEATURE_PARAMETER_DESCRIPTORS |
                                     CLICK_FEATURE_RENDER_SLOTS));
    assert(click_abi_version(NULL) == CLICK_ERROR_NULL_ARGUMENT);
    assert(click_abi_layout(NULL) == CLICK_ERROR_NULL_ARGUMENT);
    assert_layout();
    assert_graph_layout();
    assert_buffer_contract();
    assert_value_contract();
    assert_complete_parameter_types();
    assert_graph_contract();
    assert_callback_outcomes();
    assert_snapshot_limit_contract();

#if defined(CLICK_FFI_FAULT_INJECTION)
    ClickBuffer panic_output = {NULL, 0};
    assert(click_test_force_panic(&panic_output) == CLICK_ERROR_PANIC);
    assert(panic_output.data == NULL);
    assert(panic_output.len == 0);

    static const uint8_t live_input[] = {'l', 'i', 'v', 'e'};
    ClickBytesView live_view = {live_input, sizeof(live_input)};
    assert(click_buffer_copy(live_view, &panic_output) == CLICK_OK);
    uint8_t *panic_live_data = panic_output.data;
    uint64_t panic_live_len = panic_output.len;
    assert(click_test_force_panic(&panic_output) == CLICK_ERROR_INVALID_STATE);
    assert(panic_output.data == panic_live_data);
    assert(panic_output.len == panic_live_len);
    click_buffer_free(&panic_output);
    assert(click_test_force_panic(NULL) == CLICK_ERROR_NULL_ARGUMENT);
#endif
    return 0;
}
