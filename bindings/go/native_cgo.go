//go:build cgo

package click

/*
#cgo linux LDFLAGS: -lgcc_s -lutil -lrt -lpthread -lm -ldl -lc
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <click.h>

extern ClickCallbackStatus goClickCommandInvoke(uintptr_t token, ClickCallbackContext context, uint64_t invocation_cookie);
extern void goClickCommandDrop(uintptr_t token);
extern void go_click_callback_scope_enter(void);
extern void go_click_callback_scope_leave(void);
extern uint8_t go_click_in_callback_scope(void);

typedef struct {
    uintptr_t handle;
} GoClickTokenBox;

typedef struct {
    ClickResult result;
    void *pointer;
    uint8_t transferred;
} GoClickOwnerReceipt;

typedef struct {
    ClickResult result;
    void *remaining;
    void *finished;
} GoClickFinishReceipt;

typedef struct {
    ClickResult result;
    ClickBuffer buffer;
} GoClickBufferReceipt;

typedef struct {
    ClickResult result;
    ClickOutputEvent event;
} GoClickEventReceipt;

typedef struct {
    ClickResult result;
    ClickAbiVersion version;
} GoClickVersionReceipt;

typedef struct {
    ClickResult result;
    ClickAbiLayout layout;
} GoClickLayoutReceipt;

typedef struct {
    ClickResult result;
    ClickGraphAbiLayout layout;
} GoClickGraphLayoutReceipt;

#if defined(_MSC_VER)
#define GO_CLICK_THREAD_LOCAL __declspec(thread)
#else
#define GO_CLICK_THREAD_LOCAL _Thread_local
#endif

static GO_CLICK_THREAD_LOCAL uint64_t go_click_invocation_cookie = 0;

static ClickCallbackStatus go_click_callback_invoke(void *userdata, ClickCallbackContext context) {
    GoClickTokenBox *box = (GoClickTokenBox *)userdata;
    if (box == NULL) {
        return CLICK_CALLBACK_ERROR;
    }
    go_click_callback_scope_enter();
    ClickCallbackStatus status = goClickCommandInvoke(box->handle, context, go_click_invocation_cookie);
    go_click_callback_scope_leave();
    return status;
}

static void go_click_callback_drop(void *userdata) {
    GoClickTokenBox *box = (GoClickTokenBox *)userdata;
    if (box == NULL) {
        return;
    }
    go_click_callback_scope_enter();
    goClickCommandDrop(box->handle);
    go_click_callback_scope_leave();
    free(box);
}

static GoClickOwnerReceipt go_click_callback_adapter_new(uintptr_t token) {
    GoClickOwnerReceipt receipt = {CLICK_ERROR_LIMIT_EXCEEDED, NULL, 0};
    GoClickTokenBox *box = (GoClickTokenBox *)malloc(sizeof(GoClickTokenBox));
    if (box == NULL) {
        return receipt;
    }
    box->handle = token;
    ClickCallbackAdapterHandle *adapter = NULL;
    ClickCommandCallbackDescriptor descriptor = {
        sizeof(ClickCommandCallbackDescriptor), 0, box,
        go_click_callback_invoke, go_click_callback_drop, {0, 0}
    };
    receipt.result = click_callback_adapter_new(descriptor, &adapter);
    receipt.pointer = adapter;
    if (adapter != NULL) {
        receipt.transferred = 1;
        if (receipt.result != CLICK_OK) {
            click_callback_adapter_destroy(&adapter);
            receipt.pointer = NULL;
        }
    } else {
        free(box);
    }
    return receipt;
}

static GoClickOwnerReceipt go_click_command_builder_new(ClickStr name) {
    ClickCommandBuilder *owner = NULL;
    ClickResult result = click_command_builder_new(name, &owner);
    GoClickOwnerReceipt receipt = {result, owner, 0};
    return receipt;
}

static GoClickOwnerReceipt go_click_group_builder_new(ClickStr name) {
    ClickGroupBuilder *owner = NULL;
    ClickResult result = click_group_builder_new(name, &owner);
    GoClickOwnerReceipt receipt = {result, owner, 0};
    return receipt;
}

static GoClickOwnerReceipt go_click_value_new(ClickValueInput input) {
    ClickValueHandle *owner = NULL;
    ClickResult result = click_value_new(input, &owner);
    GoClickOwnerReceipt receipt = {result, owner, 0};
    return receipt;
}

static GoClickFinishReceipt go_click_command_finish(void *pointer) {
    ClickCommandBuilder *remaining = (ClickCommandBuilder *)pointer;
    ClickCommandHandle *finished = NULL;
    ClickResult result = click_command_builder_finish(&remaining, &finished);
    GoClickFinishReceipt receipt = {result, remaining, finished};
    return receipt;
}

static GoClickFinishReceipt go_click_group_finish(void *pointer) {
    ClickGroupBuilder *remaining = (ClickGroupBuilder *)pointer;
    ClickCommandHandle *finished = NULL;
    ClickResult result = click_group_builder_finish(&remaining, &finished);
    GoClickFinishReceipt receipt = {result, remaining, finished};
    return receipt;
}

static GoClickOwnerReceipt go_click_command_invoke_bridge(const ClickCommandHandle *command, ClickInvocationInput input, uint64_t cookie) {
    ClickInvocationResultHandle *result_owner = NULL;
    uint64_t previous = go_click_invocation_cookie;
    go_click_invocation_cookie = cookie;
    ClickResult result = click_command_invoke(command, input, &result_owner);
    go_click_invocation_cookie = previous;
    GoClickOwnerReceipt receipt = {result, result_owner, 0};
    return receipt;
}

static GoClickBufferReceipt go_click_command_snapshot(const ClickCommandHandle *command) {
    ClickBuffer buffer = {NULL, 0};
    ClickResult result = click_command_snapshot(command, &buffer);
    GoClickBufferReceipt receipt = {result, buffer};
    return receipt;
}

static GoClickBufferReceipt go_click_buffer_copy(ClickBytesView input) {
    ClickBuffer buffer = {NULL, 0};
    ClickResult result = click_buffer_copy(input, &buffer);
    GoClickBufferReceipt receipt = {result, buffer};
    return receipt;
}

static GoClickBufferReceipt go_click_result_stdout(const ClickInvocationResultHandle *owner) {
    ClickBuffer buffer = {NULL, 0};
    ClickResult result = click_invocation_result_copy_stdout(owner, &buffer);
    GoClickBufferReceipt receipt = {result, buffer};
    return receipt;
}

static GoClickBufferReceipt go_click_result_stderr(const ClickInvocationResultHandle *owner) {
    ClickBuffer buffer = {NULL, 0};
    ClickResult result = click_invocation_result_copy_stderr(owner, &buffer);
    GoClickBufferReceipt receipt = {result, buffer};
    return receipt;
}

static GoClickBufferReceipt go_click_result_combined(const ClickInvocationResultHandle *owner) {
    ClickBuffer buffer = {NULL, 0};
    ClickResult result = click_invocation_result_copy_combined(owner, &buffer);
    GoClickBufferReceipt receipt = {result, buffer};
    return receipt;
}

static GoClickBufferReceipt go_click_result_snapshot(const ClickInvocationResultHandle *owner) {
    ClickBuffer buffer = {NULL, 0};
    ClickResult result = click_invocation_result_snapshot(owner, &buffer);
    GoClickBufferReceipt receipt = {result, buffer};
    return receipt;
}

static GoClickBufferReceipt go_click_value_string(const ClickValueHandle *owner) {
    ClickBuffer buffer = {NULL, 0};
    ClickResult result = click_value_copy_string(owner, &buffer);
    GoClickBufferReceipt receipt = {result, buffer};
    return receipt;
}

static GoClickBufferReceipt go_click_value_bytes(const ClickValueHandle *owner) {
    ClickBuffer buffer = {NULL, 0};
    ClickResult result = click_value_copy_bytes(owner, &buffer);
    GoClickBufferReceipt receipt = {result, buffer};
    return receipt;
}

static GoClickOwnerReceipt go_click_result_value(const ClickInvocationResultHandle *owner) {
    ClickValueHandle *value = NULL;
    ClickResult result = click_invocation_result_copy_value(owner, &value);
    GoClickOwnerReceipt receipt = {result, value, 0};
    return receipt;
}

static GoClickEventReceipt go_click_result_event(const ClickInvocationResultHandle *owner, uint64_t index) {
    ClickOutputEvent event = {0};
    ClickResult result = click_invocation_result_event(owner, index, &event);
    GoClickEventReceipt receipt = {result, event};
    return receipt;
}

static GoClickVersionReceipt go_click_abi_version(void) {
    ClickAbiVersion version = {0};
    ClickResult result = click_abi_version(&version);
    GoClickVersionReceipt receipt = {result, version};
    return receipt;
}

static GoClickLayoutReceipt go_click_abi_layout(void) {
    ClickAbiLayout layout = {0};
    ClickResult result = click_abi_layout(&layout);
    GoClickLayoutReceipt receipt = {result, layout};
    return receipt;
}

static GoClickGraphLayoutReceipt go_click_graph_abi_layout(void) {
    ClickGraphAbiLayout layout = {0};
    ClickResult result = click_graph_abi_layout(&layout);
    GoClickGraphLayoutReceipt receipt = {result, layout};
    return receipt;
}

static void go_click_buffer_free(ClickBuffer buffer) { click_buffer_free(&buffer); }
static void go_click_output_event_destroy(ClickOutputEvent event) { click_output_event_destroy(&event); }
static void go_click_command_builder_destroy(void *pointer) { ClickCommandBuilder *p = pointer; click_command_builder_destroy(&p); }
static void go_click_group_builder_destroy(void *pointer) { ClickGroupBuilder *p = pointer; click_group_builder_destroy(&p); }
static void go_click_command_destroy(void *pointer) { ClickCommandHandle *p = pointer; click_command_destroy(&p); }
static void go_click_result_destroy(void *pointer) { ClickInvocationResultHandle *p = pointer; click_invocation_result_destroy(&p); }
static void go_click_value_destroy(void *pointer) { ClickValueHandle *p = pointer; click_value_destroy(&p); }
static void go_click_callback_adapter_destroy(void *pointer) { ClickCallbackAdapterHandle *p = pointer; click_callback_adapter_destroy(&p); }
*/
import "C"

import (
	"errors"
	"fmt"
	"math"
	"runtime/cgo"
	"sync"
	"sync/atomic"
	"unsafe"
)

const (
	ABIMajor      = 1
	ABIMinor      = 0
	SnapshotMajor = 1
	SnapshotMinor = 0
)

var expectedFeatures = uint64(C.CLICK_FEATURE_OWNED_BUFFERS | C.CLICK_FEATURE_VALUES |
	C.CLICK_FEATURE_COMMAND_GRAPHS | C.CLICK_FEATURE_SNAPSHOTS |
	C.CLICK_FEATURE_INVOCATION | C.CLICK_FEATURE_COMMAND_CALLBACKS)

func EnsureABI() error {
	version := C.go_click_abi_version()
	if err := checkResult(uint32(version.result)); err != nil {
		return err
	}
	v := version.version
	if uint32(v.abi_major) != ABIMajor || uint32(v.abi_minor) != ABIMinor ||
		uint32(v.snapshot_major) != SnapshotMajor || uint32(v.snapshot_minor) != SnapshotMinor ||
		uint64(v.feature_flags) != expectedFeatures {
		return ErrABIMismatch
	}
	layout := C.go_click_abi_layout()
	if err := checkResult(uint32(layout.result)); err != nil {
		return err
	}
	l := layout.layout
	if uintptr(l.struct_size) != unsafe.Sizeof(C.ClickAbiLayout{}) ||
		uintptr(l.struct_align) != unsafe.Alignof(C.ClickAbiLayout{}) ||
		uintptr(l.result_size) != unsafe.Sizeof(C.ClickResult(0)) ||
		uintptr(l.result_align) != unsafe.Alignof(C.ClickResult(0)) ||
		uintptr(l.abi_version_size) != unsafe.Sizeof(C.ClickAbiVersion{}) ||
		uintptr(l.abi_version_align) != unsafe.Alignof(C.ClickAbiVersion{}) ||
		uintptr(l.abi_version_abi_major_offset) != unsafe.Offsetof(C.ClickAbiVersion{}.abi_major) ||
		uintptr(l.abi_version_abi_minor_offset) != unsafe.Offsetof(C.ClickAbiVersion{}.abi_minor) ||
		uintptr(l.abi_version_snapshot_major_offset) != unsafe.Offsetof(C.ClickAbiVersion{}.snapshot_major) ||
		uintptr(l.abi_version_snapshot_minor_offset) != unsafe.Offsetof(C.ClickAbiVersion{}.snapshot_minor) ||
		uintptr(l.abi_version_feature_flags_offset) != unsafe.Offsetof(C.ClickAbiVersion{}.feature_flags) ||
		uintptr(l.bytes_view_size) != unsafe.Sizeof(C.ClickBytesView{}) ||
		uintptr(l.bytes_view_align) != unsafe.Alignof(C.ClickBytesView{}) ||
		uintptr(l.bytes_view_data_offset) != unsafe.Offsetof(C.ClickBytesView{}.data) ||
		uintptr(l.bytes_view_len_offset) != unsafe.Offsetof(C.ClickBytesView{}.len) ||
		uintptr(l.str_view_size) != unsafe.Sizeof(C.ClickStr{}) ||
		uintptr(l.str_view_align) != unsafe.Alignof(C.ClickStr{}) ||
		uintptr(l.str_view_data_offset) != unsafe.Offsetof(C.ClickStr{}.data) ||
		uintptr(l.str_view_len_offset) != unsafe.Offsetof(C.ClickStr{}.len) ||
		uintptr(l.buffer_size) != unsafe.Sizeof(C.ClickBuffer{}) ||
		uintptr(l.buffer_align) != unsafe.Alignof(C.ClickBuffer{}) ||
		uintptr(l.buffer_data_offset) != unsafe.Offsetof(C.ClickBuffer{}.data) ||
		uintptr(l.buffer_len_offset) != unsafe.Offsetof(C.ClickBuffer{}.len) ||
		uintptr(l.value_input_size) != unsafe.Sizeof(C.ClickValueInput{}) ||
		uintptr(l.value_input_align) != unsafe.Alignof(C.ClickValueInput{}) ||
		uintptr(l.value_input_tag_offset) != unsafe.Offsetof(C.ClickValueInput{}.tag) ||
		uintptr(l.value_input_reserved_offset) != unsafe.Offsetof(C.ClickValueInput{}.reserved) ||
		uintptr(l.value_input_integer_offset) != unsafe.Offsetof(C.ClickValueInput{}.integer) ||
		uintptr(l.value_input_bytes_offset) != unsafe.Offsetof(C.ClickValueInput{}.bytes) ||
		uintptr(l.bool_option_input_size) != unsafe.Sizeof(C.ClickBoolOptionInput{}) ||
		uintptr(l.bool_option_input_align) != unsafe.Alignof(C.ClickBoolOptionInput{}) ||
		uintptr(l.bool_option_input_name_offset) != unsafe.Offsetof(C.ClickBoolOptionInput{}.name) ||
		uintptr(l.bool_option_input_help_offset) != unsafe.Offsetof(C.ClickBoolOptionInput{}.help) ||
		uintptr(l.bool_option_input_required_offset) != unsafe.Offsetof(C.ClickBoolOptionInput{}.required) ||
		uintptr(l.bool_option_input_reserved_offset) != unsafe.Offsetof(C.ClickBoolOptionInput{}.reserved) ||
		uintptr(l.string_argument_input_size) != unsafe.Sizeof(C.ClickStringArgumentInput{}) ||
		uintptr(l.string_argument_input_align) != unsafe.Alignof(C.ClickStringArgumentInput{}) ||
		uintptr(l.string_argument_input_name_offset) != unsafe.Offsetof(C.ClickStringArgumentInput{}.name) ||
		uintptr(l.string_argument_input_help_offset) != unsafe.Offsetof(C.ClickStringArgumentInput{}.help) ||
		uintptr(l.string_argument_input_required_offset) != unsafe.Offsetof(C.ClickStringArgumentInput{}.required) ||
		uintptr(l.string_argument_input_reserved_offset) != unsafe.Offsetof(C.ClickStringArgumentInput{}.reserved) ||
		uintptr(l.environment_input_size) != unsafe.Sizeof(C.ClickEnvironmentInput{}) ||
		uintptr(l.environment_input_align) != unsafe.Alignof(C.ClickEnvironmentInput{}) ||
		uintptr(l.environment_input_key_offset) != unsafe.Offsetof(C.ClickEnvironmentInput{}.key) ||
		uintptr(l.environment_input_value_offset) != unsafe.Offsetof(C.ClickEnvironmentInput{}.value) ||
		uintptr(l.invocation_input_size) != unsafe.Sizeof(C.ClickInvocationInput{}) ||
		uintptr(l.invocation_input_align) != unsafe.Alignof(C.ClickInvocationInput{}) ||
		uintptr(l.invocation_input_program_name_offset) != unsafe.Offsetof(C.ClickInvocationInput{}.program_name) ||
		uintptr(l.invocation_input_argv_offset) != unsafe.Offsetof(C.ClickInvocationInput{}.argv) ||
		uintptr(l.invocation_input_argv_len_offset) != unsafe.Offsetof(C.ClickInvocationInput{}.argv_len) ||
		uintptr(l.invocation_input_environment_offset) != unsafe.Offsetof(C.ClickInvocationInput{}.environment) ||
		uintptr(l.invocation_input_environment_len_offset) != unsafe.Offsetof(C.ClickInvocationInput{}.environment_len) ||
		uintptr(l.invocation_input_logical_cwd_offset) != unsafe.Offsetof(C.ClickInvocationInput{}.logical_cwd) ||
		uintptr(l.invocation_input_path_flavor_offset) != unsafe.Offsetof(C.ClickInvocationInput{}.path_flavor) ||
		uintptr(l.invocation_input_reserved_offset) != unsafe.Offsetof(C.ClickInvocationInput{}.reserved) ||
		uintptr(l.invocation_input_output_events_offset) != unsafe.Offsetof(C.ClickInvocationInput{}.output_events) ||
		uintptr(l.invocation_input_output_bytes_offset) != unsafe.Offsetof(C.ClickInvocationInput{}.output_bytes) ||
		uintptr(l.output_event_size) != unsafe.Sizeof(C.ClickOutputEvent{}) ||
		uintptr(l.output_event_align) != unsafe.Alignof(C.ClickOutputEvent{}) ||
		uintptr(l.output_event_sequence_offset) != unsafe.Offsetof(C.ClickOutputEvent{}.sequence) ||
		uintptr(l.output_event_stream_offset) != unsafe.Offsetof(C.ClickOutputEvent{}.stream) ||
		uintptr(l.output_event_origin_offset) != unsafe.Offsetof(C.ClickOutputEvent{}.origin) ||
		uintptr(l.output_event_flush_after_offset) != unsafe.Offsetof(C.ClickOutputEvent{}.flush_after) ||
		uintptr(l.output_event_reserved_offset) != unsafe.Offsetof(C.ClickOutputEvent{}.reserved) ||
		uintptr(l.output_event_delivered_prefix_bytes_offset) != unsafe.Offsetof(C.ClickOutputEvent{}.delivered_prefix_bytes) ||
		uintptr(l.output_event_bytes_offset) != unsafe.Offsetof(C.ClickOutputEvent{}.bytes) ||
		uintptr(l.callback_context_size) != unsafe.Sizeof(C.ClickCallbackContext{}) ||
		uintptr(l.callback_context_align) != unsafe.Alignof(C.ClickCallbackContext{}) ||
		uintptr(l.callback_context_adapter_id_offset) != unsafe.Offsetof(C.ClickCallbackContext{}.adapter_id) ||
		uintptr(l.callback_context_generation_offset) != unsafe.Offsetof(C.ClickCallbackContext{}.generation) ||
		uintptr(l.callback_context_context_id_offset) != unsafe.Offsetof(C.ClickCallbackContext{}.context_id) ||
		uintptr(l.callback_context_reserved_offset) != unsafe.Offsetof(C.ClickCallbackContext{}.reserved) ||
		uintptr(l.command_callback_descriptor_size) != unsafe.Sizeof(C.ClickCommandCallbackDescriptor{}) ||
		uintptr(l.command_callback_descriptor_align) != unsafe.Alignof(C.ClickCommandCallbackDescriptor{}) ||
		uintptr(l.command_callback_descriptor_struct_size_offset) != unsafe.Offsetof(C.ClickCommandCallbackDescriptor{}.struct_size) ||
		uintptr(l.command_callback_descriptor_flags_offset) != unsafe.Offsetof(C.ClickCommandCallbackDescriptor{}.flags) ||
		uintptr(l.command_callback_descriptor_userdata_offset) != unsafe.Offsetof(C.ClickCommandCallbackDescriptor{}.userdata) ||
		uintptr(l.command_callback_descriptor_invoke_offset) != unsafe.Offsetof(C.ClickCommandCallbackDescriptor{}.invoke) ||
		uintptr(l.command_callback_descriptor_drop_offset) != unsafe.Offsetof(C.ClickCommandCallbackDescriptor{}.drop) ||
		uintptr(l.command_callback_descriptor_reserved_offset) != unsafe.Offsetof(C.ClickCommandCallbackDescriptor{}.reserved) {
		return ErrABIMismatch
	}
	if err := ensureGraphABI(); err != nil {
		return err
	}
	if uint32(C.CLICK_OK) != 0 ||
		uint32(C.CLICK_ERROR_NULL_ARGUMENT) != uint32(ErrorNullArgument) ||
		uint32(C.CLICK_ERROR_INVALID_ARGUMENT) != uint32(ErrorInvalidArgument) ||
		uint32(C.CLICK_ERROR_INVALID_UTF8) != uint32(ErrorInvalidUTF8) ||
		uint32(C.CLICK_ERROR_INVALID_STATE) != uint32(ErrorInvalidState) ||
		uint32(C.CLICK_ERROR_LIMIT_EXCEEDED) != uint32(ErrorLimitExceeded) ||
		uint32(C.CLICK_ERROR_UNSUPPORTED) != uint32(ErrorUnsupported) ||
		uint32(C.CLICK_ERROR_CALLBACK) != uint32(ErrorCallback) ||
		uint32(C.CLICK_ERROR_HOST) != uint32(ErrorHost) ||
		uint32(C.CLICK_ERROR_SNAPSHOT) != uint32(ErrorSnapshot) ||
		uint32(C.CLICK_ERROR_PANIC) != uint32(ErrorNativePanic) ||
		uint32(C.CLICK_PATH_POSIX) != uint32(PathPOSIX) ||
		uint32(C.CLICK_PATH_WINDOWS) != uint32(PathWindows) ||
		uint32(C.CLICK_OUTCOME_COMPLETED) != uint32(OutcomeCompleted) ||
		uint32(C.CLICK_OUTCOME_HELP) != uint32(OutcomeHelp) ||
		uint32(C.CLICK_OUTCOME_VERSION) != uint32(OutcomeVersion) ||
		uint32(C.CLICK_OUTCOME_EXPLICIT_EXIT) != uint32(OutcomeExplicitExit) ||
		uint32(C.CLICK_OUTCOME_ERROR) != uint32(OutcomeError) ||
		uint32(C.CLICK_OUTPUT_STDOUT) != uint32(Stdout) ||
		uint32(C.CLICK_OUTPUT_STDERR) != uint32(Stderr) ||
		uint32(C.CLICK_OUTPUT_ORIGIN_CLICK) != uint32(OriginClick) ||
		uint32(C.CLICK_OUTPUT_ORIGIN_COMMAND_CALLBACK) != uint32(OriginCommandCallback) ||
		uint32(C.CLICK_OUTPUT_ORIGIN_INTERACTIVE_ECHO) != uint32(OriginInteractiveEcho) ||
		uint32(C.CLICK_OUTPUT_ORIGIN_EXTERNAL_RENDERER) != uint32(OriginExternalRenderer) ||
		uint32(C.CLICK_VALUE_NULL) != uint32(ValueNull) ||
		uint32(C.CLICK_VALUE_BOOL) != uint32(ValueBool) ||
		uint32(C.CLICK_VALUE_I64) != uint32(ValueI64) ||
		uint32(C.CLICK_VALUE_F64) != uint32(ValueF64) ||
		uint32(C.CLICK_VALUE_STRING) != uint32(ValueString) ||
		uint32(C.CLICK_VALUE_BYTES) != uint32(ValueBytes) ||
		uint32(C.CLICK_VALUE_DATETIME) != uint32(ValueDateTime) ||
		uint32(C.CLICK_VALUE_UUID) != uint32(ValueUUID) ||
		uint32(C.CLICK_VALUE_LIST) != uint32(ValueList) ||
		uint32(C.CLICK_VALUE_TUPLE) != uint32(ValueTuple) ||
		uint32(C.CLICK_VALUE_MAP) != uint32(ValueMap) {
		return ErrABIMismatch
	}
	return nil
}

func ensureGraphABI() error {
	receipt := C.go_click_graph_abi_layout()
	result := uint32(receipt.result)
	valid := graphLayoutMatches(receipt.layout)
	if nativeGraphLayoutReceiptFaultHook != nil {
		result, valid = nativeGraphLayoutReceiptFaultHook(result, valid)
	}
	if err := checkResult(result); err != nil {
		return err
	}
	if !valid {
		return ErrABIMismatch
	}
	return nil
}

type graphLayoutReceiptHook func(uint32, bool) (uint32, bool)

var nativeGraphLayoutReceiptFaultHook graphLayoutReceiptHook

func graphLayoutMatches(l C.ClickGraphAbiLayout) bool {
	return uintptr(l.struct_size) == unsafe.Sizeof(C.ClickGraphAbiLayout{}) &&
		uintptr(l.struct_align) == unsafe.Alignof(C.ClickGraphAbiLayout{}) &&
		uintptr(l.command_config_size) == unsafe.Sizeof(C.ClickCommandConfigInput{}) &&
		uintptr(l.command_config_align) == unsafe.Alignof(C.ClickCommandConfigInput{}) &&
		uintptr(l.command_config_present_offset) == unsafe.Offsetof(C.ClickCommandConfigInput{}.present) &&
		uintptr(l.command_config_flags_offset) == unsafe.Offsetof(C.ClickCommandConfigInput{}.flags) &&
		uintptr(l.command_config_help_offset) == unsafe.Offsetof(C.ClickCommandConfigInput{}.help) &&
		uintptr(l.command_config_epilog_offset) == unsafe.Offsetof(C.ClickCommandConfigInput{}.epilog) &&
		uintptr(l.command_config_short_help_offset) == unsafe.Offsetof(C.ClickCommandConfigInput{}.short_help) &&
		uintptr(l.command_config_options_metavar_offset) == unsafe.Offsetof(C.ClickCommandConfigInput{}.options_metavar) &&
		uintptr(l.command_config_deprecated_offset) == unsafe.Offsetof(C.ClickCommandConfigInput{}.deprecated) &&
		uintptr(l.command_config_reserved_offset) == unsafe.Offsetof(C.ClickCommandConfigInput{}.reserved) &&
		uintptr(l.group_config_size) == unsafe.Sizeof(C.ClickGroupConfigInput{}) &&
		uintptr(l.group_config_align) == unsafe.Alignof(C.ClickGroupConfigInput{}) &&
		uintptr(l.group_config_present_offset) == unsafe.Offsetof(C.ClickGroupConfigInput{}.present) &&
		uintptr(l.group_config_flags_offset) == unsafe.Offsetof(C.ClickGroupConfigInput{}.flags) &&
		uintptr(l.group_config_help_offset) == unsafe.Offsetof(C.ClickGroupConfigInput{}.help) &&
		uintptr(l.group_config_epilog_offset) == unsafe.Offsetof(C.ClickGroupConfigInput{}.epilog) &&
		uintptr(l.group_config_short_help_offset) == unsafe.Offsetof(C.ClickGroupConfigInput{}.short_help) &&
		uintptr(l.group_config_deprecated_offset) == unsafe.Offsetof(C.ClickGroupConfigInput{}.deprecated) &&
		uintptr(l.group_config_subcommand_metavar_offset) == unsafe.Offsetof(C.ClickGroupConfigInput{}.subcommand_metavar) &&
		uintptr(l.group_config_reserved_offset) == unsafe.Offsetof(C.ClickGroupConfigInput{}.reserved) &&
		uintptr(l.registration_input_size) == unsafe.Sizeof(C.ClickCommandRegistrationInput{}) &&
		uintptr(l.registration_input_align) == unsafe.Alignof(C.ClickCommandRegistrationInput{}) &&
		uintptr(l.registration_input_name_offset) == unsafe.Offsetof(C.ClickCommandRegistrationInput{}.name) &&
		uintptr(l.registration_input_aliases_offset) == unsafe.Offsetof(C.ClickCommandRegistrationInput{}.aliases) &&
		uintptr(l.registration_input_aliases_len_offset) == unsafe.Offsetof(C.ClickCommandRegistrationInput{}.aliases_len) &&
		uintptr(l.registration_input_reserved_offset) == unsafe.Offsetof(C.ClickCommandRegistrationInput{}.reserved)
}

func nativeInCallbackScope() bool { return C.go_click_in_callback_scope() != 0 }

// CopyBytes exercises the owned-buffer family and returns a Go-owned copy.
func CopyBytes(value []byte) ([]byte, error) {
	if err := EnsureABI(); err != nil {
		return nil, err
	}
	bytes, err := allocNativeBytes(value)
	if err != nil {
		return nil, err
	}
	defer bytes.free()
	return copyBuffer(C.go_click_buffer_copy(bytes.v))
}

type nativeString struct {
	v   C.ClickStr
	mem unsafe.Pointer
}

func allocNativeString(value string) (nativeString, error) {
	if len(value) == 0 {
		return nativeString{}, nil
	}
	mem := C.CBytes([]byte(value))
	if mem == nil {
		return nativeString{}, errors.New("click: native input allocation failed")
	}
	return nativeString{v: C.ClickStr{data: (*C.uint8_t)(mem), len: C.uint64_t(len(value))}, mem: mem}, nil
}

func allocNativePresentString(value string) (nativeString, error) {
	if len(value) != 0 {
		return allocNativeString(value)
	}
	mem := C.malloc(1)
	if mem == nil {
		return nativeString{}, errors.New("click: native input allocation failed")
	}
	return nativeString{v: C.ClickStr{data: (*C.uint8_t)(mem)}, mem: mem}, nil
}

func (s *nativeString) free() {
	if s.mem != nil {
		C.free(s.mem)
		s.mem = nil
	}
}

type nativeBytes struct {
	v   C.ClickBytesView
	mem unsafe.Pointer
}

func allocNativeBytes(value []byte) (nativeBytes, error) {
	if len(value) == 0 {
		return nativeBytes{}, nil
	}
	mem := C.CBytes(value)
	if mem == nil {
		return nativeBytes{}, errors.New("click: native input allocation failed")
	}
	return nativeBytes{v: C.ClickBytesView{data: (*C.uint8_t)(mem), len: C.uint64_t(len(value))}, mem: mem}, nil
}

func (b *nativeBytes) free() {
	if b.mem != nil {
		C.free(b.mem)
		b.mem = nil
	}
}

func copyBuffer(receipt C.GoClickBufferReceipt) ([]byte, error) {
	buffer := receipt.buffer
	defer C.go_click_buffer_free(buffer)
	result := uint32(receipt.result)
	if nativeBufferReceiptResultFaultHook != nil {
		result = nativeBufferReceiptResultFaultHook(result)
	}
	if err := checkResult(result); err != nil {
		if buffer.data != nil || buffer.len != 0 {
			return nil, ErrABIMismatch
		}
		return nil, err
	}
	length := uint64(buffer.len)
	if length == 0 {
		if buffer.data != nil {
			return nil, ErrABIMismatch
		}
		return []byte{}, nil
	}
	if buffer.data == nil || length > math.MaxInt32 {
		return nil, ErrABIMismatch
	}
	return C.GoBytes(unsafe.Pointer(buffer.data), C.int(length)), nil
}

var nativeBufferReceiptResultFaultHook func(uint32) uint32

func nativeDestroy(kind nativeOwnerKind, pointer unsafe.Pointer) {
	switch kind {
	case ownerCommandBuilder:
		C.go_click_command_builder_destroy(pointer)
	case ownerGroupBuilder:
		C.go_click_group_builder_destroy(pointer)
	case ownerCommand:
		C.go_click_command_destroy(pointer)
	case ownerInvocationResult:
		C.go_click_result_destroy(pointer)
	case ownerValue:
		C.go_click_value_destroy(pointer)
	case ownerCallbackAdapter:
		C.go_click_callback_adapter_destroy(pointer)
	}
	if nativeDestroyObserver != nil {
		nativeDestroyObserver(kind)
	}
}

type nativeOwnerReceiptHook func(nativeOwnerKind, uint32, unsafe.Pointer) (uint32, unsafe.Pointer)

var nativeOwnerReceiptFaultHook nativeOwnerReceiptHook
var nativeDestroyObserver func(nativeOwnerKind)

func reconcileOwnerReceipt(kind nativeOwnerKind, result uint32, pointer unsafe.Pointer) (unsafe.Pointer, error) {
	if nativeOwnerReceiptFaultHook != nil {
		result, pointer = nativeOwnerReceiptFaultHook(kind, result, pointer)
	}
	if err := checkResult(result); err != nil {
		if pointer != nil {
			nativeDestroy(kind, pointer)
			return nil, ErrABIMismatch
		}
		return nil, err
	}
	if pointer == nil {
		return nil, ErrABIMismatch
	}
	return pointer, nil
}

func nativeValueNew(input ValueInput) (unsafe.Pointer, error) {
	var native C.ClickValueInput
	native.tag = C.ClickValueTag(input.Tag)
	switch input.Tag {
	case ValueNull:
	case ValueBool:
		if input.boolean {
			native.integer = 1
		}
	case ValueI64:
		native.integer = C.int64_t(input.integer)
	case ValueString, ValueBytes:
		bytes, err := allocNativeBytes(input.bytes)
		if err != nil {
			return nil, err
		}
		defer bytes.free()
		native.bytes = bytes.v
	default:
		return nil, ErrUnsupported
	}
	receipt := C.go_click_value_new(native)
	return reconcileOwnerReceipt(ownerValue, uint32(receipt.result), receipt.pointer)
}

func nativeValueTag(pointer unsafe.Pointer) (ValueTag, error) {
	var tag C.ClickValueTag
	result := C.click_value_tag((*C.ClickValueHandle)(pointer), &tag)
	if err := checkResult(uint32(result)); err != nil {
		return 0, err
	}
	value := ValueTag(tag)
	if value < ValueNull || value > ValueMap {
		return 0, ErrABIMismatch
	}
	return value, nil
}

func nativeValueBool(pointer unsafe.Pointer) (bool, error) {
	var value C.uint8_t
	result := C.click_value_get_bool((*C.ClickValueHandle)(pointer), &value)
	if err := checkResult(uint32(result)); err != nil {
		return false, err
	}
	if value > 1 {
		return false, ErrABIMismatch
	}
	return value != 0, nil
}

func nativeValueI64(pointer unsafe.Pointer) (int64, error) {
	var value C.int64_t
	result := C.click_value_get_i64((*C.ClickValueHandle)(pointer), &value)
	return int64(value), checkResult(uint32(result))
}

func nativeValueString(pointer unsafe.Pointer) ([]byte, error) {
	return copyBuffer(C.go_click_value_string((*C.ClickValueHandle)(pointer)))
}

func nativeValueBytes(pointer unsafe.Pointer) ([]byte, error) {
	return copyBuffer(C.go_click_value_bytes((*C.ClickValueHandle)(pointer)))
}

func nativeCommandBuilderNew(name string) (unsafe.Pointer, error) {
	native, err := allocNativeString(name)
	if err != nil {
		return nil, err
	}
	defer native.free()
	receipt := C.go_click_command_builder_new(native.v)
	return reconcileOwnerReceipt(ownerCommandBuilder, uint32(receipt.result), receipt.pointer)
}

func nativeGroupBuilderNew(name string) (unsafe.Pointer, error) {
	native, err := allocNativeString(name)
	if err != nil {
		return nil, err
	}
	defer native.free()
	receipt := C.go_click_group_builder_new(native.v)
	return reconcileOwnerReceipt(ownerGroupBuilder, uint32(receipt.result), receipt.pointer)
}

func nativeCommandSetHelp(pointer unsafe.Pointer, help string) error {
	native, err := allocNativeString(help)
	if err != nil {
		return err
	}
	defer native.free()
	return checkResult(uint32(C.click_command_builder_set_help((*C.ClickCommandBuilder)(pointer), native.v)))
}

func appendOptionalText(target *C.ClickStr, setting OptionalText, bit uint64, present *uint64, allocations *[]nativeString) error {
	if !setting.present {
		return nil
	}
	*present |= bit
	if setting.value == nil {
		return nil
	}
	native, err := allocNativePresentString(*setting.value)
	if err != nil {
		return err
	}
	*allocations = append(*allocations, native)
	*target = native.v
	return nil
}

func appendRequiredText(target *C.ClickStr, value *string, bit uint64, present *uint64, allocations *[]nativeString) error {
	if value == nil {
		return nil
	}
	*present |= bit
	native, err := allocNativePresentString(*value)
	if err != nil {
		return err
	}
	*allocations = append(*allocations, native)
	*target = native.v
	return nil
}

func appendBool(value *bool, bit uint64, present, flags *uint64) {
	if value == nil {
		return
	}
	*present |= bit
	if *value {
		*flags |= bit
	}
}

func freeNativeStrings(values []nativeString) {
	for index := range values {
		values[index].free()
	}
}

func nativeCommandConfigure(pointer unsafe.Pointer, config CommandConfig) error {
	var input C.ClickCommandConfigInput
	var present, flags uint64
	allocations := make([]nativeString, 0, 5)
	defer freeNativeStrings(allocations)
	if err := appendOptionalText(&input.help, config.Help, uint64(C.CLICK_COMMAND_CONFIG_HELP), &present, &allocations); err != nil {
		return err
	}
	if err := appendOptionalText(&input.epilog, config.Epilog, uint64(C.CLICK_COMMAND_CONFIG_EPILOG), &present, &allocations); err != nil {
		return err
	}
	if err := appendOptionalText(&input.short_help, config.ShortHelp, uint64(C.CLICK_COMMAND_CONFIG_SHORT_HELP), &present, &allocations); err != nil {
		return err
	}
	if err := appendRequiredText(&input.options_metavar, config.OptionsMetavar, uint64(C.CLICK_COMMAND_CONFIG_OPTIONS_METAVAR), &present, &allocations); err != nil {
		return err
	}
	if err := appendOptionalText(&input.deprecated, config.Deprecated, uint64(C.CLICK_COMMAND_CONFIG_DEPRECATED), &present, &allocations); err != nil {
		return err
	}
	appendBool(config.AddHelpOption, uint64(C.CLICK_COMMAND_CONFIG_ADD_HELP_OPTION), &present, &flags)
	appendBool(config.NoArgsIsHelp, uint64(C.CLICK_COMMAND_CONFIG_NO_ARGS_IS_HELP), &present, &flags)
	appendBool(config.Hidden, uint64(C.CLICK_COMMAND_CONFIG_HIDDEN), &present, &flags)
	appendBool(config.AllowExtraArgs, uint64(C.CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS), &present, &flags)
	appendBool(config.AllowInterspersedArgs, uint64(C.CLICK_COMMAND_CONFIG_ALLOW_INTERSPERSED_ARGS), &present, &flags)
	appendBool(config.IgnoreUnknownOptions, uint64(C.CLICK_COMMAND_CONFIG_IGNORE_UNKNOWN_OPTIONS), &present, &flags)
	input.present = C.uint64_t(present)
	input.flags = C.uint64_t(flags)
	return checkResult(uint32(C.click_command_builder_configure((*C.ClickCommandBuilder)(pointer), input)))
}

func nativeGroupSetHelp(pointer unsafe.Pointer, help string) error {
	native, err := allocNativeString(help)
	if err != nil {
		return err
	}
	defer native.free()
	return checkResult(uint32(C.click_group_builder_set_help((*C.ClickGroupBuilder)(pointer), native.v)))
}

func nativeGroupConfigure(pointer unsafe.Pointer, config GroupConfig) error {
	var input C.ClickGroupConfigInput
	var present, flags uint64
	allocations := make([]nativeString, 0, 5)
	defer freeNativeStrings(allocations)
	if err := appendOptionalText(&input.help, config.Help, uint64(C.CLICK_GROUP_CONFIG_HELP), &present, &allocations); err != nil {
		return err
	}
	if err := appendOptionalText(&input.epilog, config.Epilog, uint64(C.CLICK_GROUP_CONFIG_EPILOG), &present, &allocations); err != nil {
		return err
	}
	if err := appendOptionalText(&input.short_help, config.ShortHelp, uint64(C.CLICK_GROUP_CONFIG_SHORT_HELP), &present, &allocations); err != nil {
		return err
	}
	if err := appendOptionalText(&input.deprecated, config.Deprecated, uint64(C.CLICK_GROUP_CONFIG_DEPRECATED), &present, &allocations); err != nil {
		return err
	}
	if err := appendOptionalText(&input.subcommand_metavar, config.SubcommandMetavar, uint64(C.CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR), &present, &allocations); err != nil {
		return err
	}
	appendBool(config.AddHelpOption, uint64(C.CLICK_GROUP_CONFIG_ADD_HELP_OPTION), &present, &flags)
	appendBool(config.NoArgsIsHelp, uint64(C.CLICK_GROUP_CONFIG_NO_ARGS_IS_HELP), &present, &flags)
	appendBool(config.Hidden, uint64(C.CLICK_GROUP_CONFIG_HIDDEN), &present, &flags)
	appendBool(config.Chain, uint64(C.CLICK_GROUP_CONFIG_CHAIN), &present, &flags)
	appendBool(config.InvokeWithoutCommand, uint64(C.CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND), &present, &flags)
	appendBool(config.SubcommandRequired, uint64(C.CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED), &present, &flags)
	input.present = C.uint64_t(present)
	input.flags = C.uint64_t(flags)
	return checkResult(uint32(C.click_group_builder_configure((*C.ClickGroupBuilder)(pointer), input)))
}

func nativeAddBoolOption(pointer unsafe.Pointer, option BoolOption) error {
	name, err := allocNativeString(option.Name)
	if err != nil {
		return err
	}
	defer name.free()
	help, err := allocNativeString(option.Help)
	if err != nil {
		return err
	}
	defer help.free()
	var required C.uint8_t
	if option.Required {
		required = 1
	}
	input := C.ClickBoolOptionInput{name: name.v, help: help.v, required: required}
	return checkResult(uint32(C.click_command_builder_add_bool_option((*C.ClickCommandBuilder)(pointer), input)))
}

func nativeAddStringArgument(pointer unsafe.Pointer, argument StringArgument) error {
	name, err := allocNativeString(argument.Name)
	if err != nil {
		return err
	}
	defer name.free()
	help, err := allocNativeString(argument.Help)
	if err != nil {
		return err
	}
	defer help.free()
	var required C.uint8_t
	if argument.Required {
		required = 1
	}
	input := C.ClickStringArgumentInput{name: name.v, help: help.v, required: required}
	return checkResult(uint32(C.click_command_builder_add_string_argument((*C.ClickCommandBuilder)(pointer), input)))
}

func nativeCommandSetCallback(builder, adapter unsafe.Pointer) error {
	return checkResult(uint32(C.click_command_builder_set_callback((*C.ClickCommandBuilder)(builder), (*C.ClickCallbackAdapterHandle)(adapter))))
}

func nativeGroupAddCommand(group, command unsafe.Pointer) error {
	return checkResult(uint32(C.click_group_builder_add_command((*C.ClickGroupBuilder)(group), (*C.ClickCommandHandle)(command))))
}

func nativeGroupAddCommandRegistration(group, command unsafe.Pointer, registration CommandRegistration) error {
	if uint64(len(registration.Aliases)) > uint64(C.CLICK_GRAPH_MAX_CHILDREN) {
		return ErrLimitExceeded
	}
	name, err := allocNativeString(registration.Name)
	if err != nil {
		return err
	}
	defer name.free()
	aliases := make([]nativeString, len(registration.Aliases))
	defer freeNativeStrings(aliases)
	var memory unsafe.Pointer
	if len(aliases) != 0 {
		size := C.size_t(len(aliases)) * C.size_t(unsafe.Sizeof(C.ClickStr{}))
		memory = C.malloc(size)
		if memory == nil {
			return errors.New("click: native alias allocation failed")
		}
		defer C.free(memory)
		views := unsafe.Slice((*C.ClickStr)(memory), len(aliases))
		for index, alias := range registration.Aliases {
			aliases[index], err = allocNativeString(alias)
			if err != nil {
				return err
			}
			views[index] = aliases[index].v
		}
	}
	input := C.ClickCommandRegistrationInput{
		name:        name.v,
		aliases:     (*C.ClickStr)(memory),
		aliases_len: C.uint64_t(len(aliases)),
	}
	return checkResult(uint32(C.click_group_builder_add_command_registration(
		(*C.ClickGroupBuilder)(group), (*C.ClickCommandHandle)(command), input)))
}

func nativeCommandFinish(pointer unsafe.Pointer) (unsafe.Pointer, unsafe.Pointer, error) {
	receipt := C.go_click_command_finish(pointer)
	remaining, finished, err := receipt.remaining, receipt.finished, checkResult(uint32(receipt.result))
	if nativeCommandFinishReceiptHook != nil {
		return nativeCommandFinishReceiptHook(remaining, finished, err)
	}
	return remaining, finished, err
}

func nativeGroupFinish(pointer unsafe.Pointer) (unsafe.Pointer, unsafe.Pointer, error) {
	receipt := C.go_click_group_finish(pointer)
	remaining, finished, err := receipt.remaining, receipt.finished, checkResult(uint32(receipt.result))
	if nativeGroupFinishReceiptHook != nil {
		return nativeGroupFinishReceiptHook(remaining, finished, err)
	}
	return remaining, finished, err
}

type nativeFinishReceiptHook func(unsafe.Pointer, unsafe.Pointer, error) (unsafe.Pointer, unsafe.Pointer, error)

var nativeCommandFinishReceiptHook nativeFinishReceiptHook
var nativeGroupFinishReceiptHook nativeFinishReceiptHook

func nativeCommandRootID(pointer unsafe.Pointer) (uint64, error) {
	var id C.uint64_t
	result := C.click_command_root_id((*C.ClickCommandHandle)(pointer), &id)
	if err := checkResult(uint32(result)); err != nil {
		return 0, err
	}
	if id == 0 {
		return 0, ErrABIMismatch
	}
	return uint64(id), nil
}

func nativeCommandSnapshot(pointer unsafe.Pointer) ([]byte, error) {
	return copyBuffer(C.go_click_command_snapshot((*C.ClickCommandHandle)(pointer)))
}

func nativeCallbackAdapterNew(fn CommandCallback) (unsafe.Pointer, error) {
	handle := cgo.NewHandle(&callbackState{fn: fn})
	receipt := C.go_click_callback_adapter_new(C.uintptr_t(handle))
	if receipt.transferred == 0 {
		handle.Delete()
	}
	if err := checkResult(uint32(receipt.result)); err != nil {
		return nil, err
	}
	if receipt.transferred == 0 || receipt.pointer == nil {
		return nil, ErrABIMismatch
	}
	return receipt.pointer, nil
}

func nativeCallbackOutput(context callbackToken, stream OutputStream, value []byte) error {
	bytes, err := allocNativeBytes(value)
	if err != nil {
		return err
	}
	defer bytes.free()
	return checkResult(uint32(C.click_callback_output_write(context.native(), C.uint32_t(stream), bytes.v)))
}

func nativeCallbackValue(context callbackToken, input ValueInput) error {
	var native C.ClickValueInput
	native.tag = C.ClickValueTag(input.Tag)
	switch input.Tag {
	case ValueNull:
	case ValueBool:
		if input.boolean {
			native.integer = 1
		}
	case ValueI64:
		native.integer = C.int64_t(input.integer)
	case ValueString, ValueBytes:
		bytes, err := allocNativeBytes(input.bytes)
		if err != nil {
			return err
		}
		defer bytes.free()
		native.bytes = bytes.v
	default:
		return ErrUnsupported
	}
	return checkResult(uint32(C.click_callback_value_set(context.native(), native)))
}

func nativeCallbackExit(context callbackToken, code int32) error {
	return checkResult(uint32(C.click_callback_exit(context.native(), C.int32_t(code))))
}

type nativeInvocationInput struct {
	value             C.ClickInvocationInput
	program           nativeString
	cwd               nativeString
	argv              []nativeString
	environmentKeys   []nativeString
	environmentValues []nativeString
	argvMem           unsafe.Pointer
	environmentMem    unsafe.Pointer
}

func makeNativeInvocation(input InvocationInput) (*nativeInvocationInput, error) {
	if err := validateInvocationInput(input); err != nil {
		return nil, err
	}
	n := &nativeInvocationInput{}
	cleanup := true
	defer func() {
		if cleanup {
			n.free()
		}
	}()
	var err error
	n.program, err = allocNativeString(input.ProgramName)
	if err != nil {
		return nil, err
	}
	n.cwd, err = allocNativeString(input.LogicalCWD)
	if err != nil {
		return nil, err
	}
	if len(input.Args) > 0 {
		if uint64(len(input.Args)) > uint64(C.CLICK_INVOCATION_MAX_ARGV_ITEMS) {
			return nil, ErrLimitExceeded
		}
		size := C.size_t(len(input.Args)) * C.size_t(unsafe.Sizeof(C.ClickStr{}))
		n.argvMem = C.malloc(size)
		if n.argvMem == nil {
			return nil, errors.New("click: native argv allocation failed")
		}
		n.argv = make([]nativeString, len(input.Args))
		views := unsafe.Slice((*C.ClickStr)(n.argvMem), len(input.Args))
		for index, value := range input.Args {
			n.argv[index], err = allocNativeString(value)
			if err != nil {
				return nil, err
			}
			views[index] = n.argv[index].v
		}
		n.value.argv = (*C.ClickStr)(n.argvMem)
		n.value.argv_len = C.uint64_t(len(input.Args))
	}
	if len(input.Environment) > 0 {
		if uint64(len(input.Environment)) > uint64(C.CLICK_INVOCATION_MAX_ENVIRONMENT_ENTRIES) {
			return nil, ErrLimitExceeded
		}
		size := C.size_t(len(input.Environment)) * C.size_t(unsafe.Sizeof(C.ClickEnvironmentInput{}))
		n.environmentMem = C.malloc(size)
		if n.environmentMem == nil {
			return nil, errors.New("click: native environment allocation failed")
		}
		n.environmentKeys = make([]nativeString, len(input.Environment))
		n.environmentValues = make([]nativeString, len(input.Environment))
		views := unsafe.Slice((*C.ClickEnvironmentInput)(n.environmentMem), len(input.Environment))
		for index, item := range input.Environment {
			n.environmentKeys[index], err = allocNativeString(item.Key)
			if err != nil {
				return nil, err
			}
			n.environmentValues[index], err = allocNativeString(item.Value)
			if err != nil {
				return nil, err
			}
			views[index] = C.ClickEnvironmentInput{key: n.environmentKeys[index].v, value: n.environmentValues[index].v}
		}
		n.value.environment = (*C.ClickEnvironmentInput)(n.environmentMem)
		n.value.environment_len = C.uint64_t(len(input.Environment))
	}
	n.value.program_name = n.program.v
	n.value.logical_cwd = n.cwd.v
	n.value.path_flavor = C.uint32_t(input.PathFlavor)
	n.value.output_events = C.uint64_t(input.OutputEvents)
	n.value.output_bytes = C.uint64_t(input.OutputBytes)
	cleanup = false
	return n, nil
}

func validateInvocationInput(input InvocationInput) error {
	if uint64(len(input.Args)) > uint64(C.CLICK_INVOCATION_MAX_ARGV_ITEMS) ||
		uint64(len(input.Environment)) > uint64(C.CLICK_INVOCATION_MAX_ENVIRONMENT_ENTRIES) ||
		uint64(len(input.ProgramName)) > uint64(C.CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES) ||
		uint64(len(input.LogicalCWD)) > uint64(C.CLICK_INVOCATION_MAX_LOGICAL_CWD_BYTES) ||
		input.OutputEvents > uint64(C.CLICK_INVOCATION_MAX_OUTPUT_EVENTS) ||
		input.OutputBytes > uint64(C.CLICK_INVOCATION_MAX_OUTPUT_BYTES) {
		return ErrLimitExceeded
	}
	var argvBytes uint64
	for _, argument := range input.Args {
		length := uint64(len(argument))
		if length > uint64(C.CLICK_INVOCATION_MAX_ARG_BYTES) ||
			argvBytes > uint64(C.CLICK_INVOCATION_MAX_ARGV_BYTES)-length {
			return ErrLimitExceeded
		}
		argvBytes += length
	}
	var environmentBytes uint64
	for _, item := range input.Environment {
		keyBytes := uint64(len(item.Key))
		valueBytes := uint64(len(item.Value))
		if keyBytes > uint64(C.CLICK_INVOCATION_MAX_ENVIRONMENT_KEY_BYTES) ||
			valueBytes > uint64(C.CLICK_INVOCATION_MAX_ENVIRONMENT_VALUE_BYTES) ||
			environmentBytes > uint64(C.CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES)-keyBytes ||
			environmentBytes+keyBytes > uint64(C.CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES)-valueBytes {
			return ErrLimitExceeded
		}
		environmentBytes += keyBytes + valueBytes
	}
	total := uint64(len(input.ProgramName)) + uint64(len(input.LogicalCWD))
	if total > uint64(C.CLICK_INVOCATION_MAX_COPIED_BYTES)-argvBytes ||
		total+argvBytes > uint64(C.CLICK_INVOCATION_MAX_COPIED_BYTES)-environmentBytes {
		return ErrLimitExceeded
	}
	return nil
}

func (n *nativeInvocationInput) free() {
	if n == nil {
		return
	}
	n.program.free()
	n.cwd.free()
	for index := range n.argv {
		n.argv[index].free()
	}
	for index := range n.environmentKeys {
		n.environmentKeys[index].free()
	}
	for index := range n.environmentValues {
		n.environmentValues[index].free()
	}
	if n.argvMem != nil {
		C.free(n.argvMem)
		n.argvMem = nil
	}
	if n.environmentMem != nil {
		C.free(n.environmentMem)
		n.environmentMem = nil
	}
}

func nativeCommandInvoke(pointer unsafe.Pointer, input InvocationInput, cookie uint64) (unsafe.Pointer, error) {
	native, err := makeNativeInvocation(input)
	if err != nil {
		return nil, err
	}
	defer native.free()
	receipt := C.go_click_command_invoke_bridge((*C.ClickCommandHandle)(pointer), native.value, C.uint64_t(cookie))
	return reconcileOwnerReceipt(ownerInvocationResult, uint32(receipt.result), receipt.pointer)
}

func nativeResultID(pointer unsafe.Pointer) (uint64, error) {
	var value C.uint64_t
	result := C.click_invocation_result_id((*C.ClickInvocationResultHandle)(pointer), &value)
	if err := checkResult(uint32(result)); err != nil {
		return 0, err
	}
	if value == 0 {
		return 0, ErrABIMismatch
	}
	return uint64(value), nil
}

func nativeResultOutcome(pointer unsafe.Pointer) (Outcome, error) {
	var value C.uint32_t
	result := C.click_invocation_result_outcome((*C.ClickInvocationResultHandle)(pointer), &value)
	if err := checkResult(uint32(result)); err != nil {
		return 0, err
	}
	outcome := Outcome(value)
	if outcome < OutcomeCompleted || outcome > OutcomeError {
		return 0, ErrABIMismatch
	}
	return outcome, nil
}

func nativeResultExitCode(pointer unsafe.Pointer) (int32, error) {
	var value C.int32_t
	result := C.click_invocation_result_exit_code((*C.ClickInvocationResultHandle)(pointer), &value)
	return int32(value), checkResult(uint32(result))
}

func nativeResultEventCount(pointer unsafe.Pointer) (uint64, error) {
	var value C.uint64_t
	result := C.click_invocation_result_event_count((*C.ClickInvocationResultHandle)(pointer), &value)
	return uint64(value), checkResult(uint32(result))
}

func nativeResultEvent(pointer unsafe.Pointer, index uint64) (OutputEvent, error) {
	receipt := C.go_click_result_event((*C.ClickInvocationResultHandle)(pointer), C.uint64_t(index))
	event := receipt.event
	defer C.go_click_output_event_destroy(event)
	result := uint32(receipt.result)
	if nativeEventReceiptResultFaultHook != nil {
		result = nativeEventReceiptResultFaultHook(result)
	}
	if err := checkResult(result); err != nil {
		if !nativeEventIsNeutral(event) {
			return OutputEvent{}, ErrABIMismatch
		}
		return OutputEvent{}, err
	}
	length := uint64(event.bytes.len)
	if length > math.MaxInt32 || (length > 0 && event.bytes.data == nil) || (length == 0 && event.bytes.data != nil) {
		return OutputEvent{}, ErrABIMismatch
	}
	if event.stream != C.CLICK_OUTPUT_STDOUT && event.stream != C.CLICK_OUTPUT_STDERR {
		return OutputEvent{}, ErrABIMismatch
	}
	if event.origin < C.CLICK_OUTPUT_ORIGIN_CLICK || event.origin > C.CLICK_OUTPUT_ORIGIN_EXTERNAL_RENDERER ||
		event.flush_after > 1 || uint64(event.delivered_prefix_bytes) > length {
		return OutputEvent{}, ErrABIMismatch
	}
	for _, reserved := range event.reserved {
		if reserved != 0 {
			return OutputEvent{}, ErrABIMismatch
		}
	}
	bytes := []byte{}
	if length > 0 {
		bytes = C.GoBytes(unsafe.Pointer(event.bytes.data), C.int(length))
	}
	return OutputEvent{
		Sequence: uint64(event.sequence), Stream: OutputStream(event.stream), Origin: OutputOrigin(event.origin),
		FlushAfter: event.flush_after != 0, DeliveredPrefixBytes: uint64(event.delivered_prefix_bytes), Bytes: bytes,
	}, nil
}

var nativeEventReceiptResultFaultHook func(uint32) uint32

func nativeEventIsNeutral(event C.ClickOutputEvent) bool {
	if event.sequence != 0 || event.stream != 0 || event.origin != 0 || event.flush_after != 0 ||
		event.delivered_prefix_bytes != 0 || event.bytes.data != nil || event.bytes.len != 0 {
		return false
	}
	for _, reserved := range event.reserved {
		if reserved != 0 {
			return false
		}
	}
	return true
}

func nativeResultBuffer(pointer unsafe.Pointer, kind resultBufferKind) ([]byte, error) {
	owner := (*C.ClickInvocationResultHandle)(pointer)
	switch kind {
	case resultStdout:
		return copyBuffer(C.go_click_result_stdout(owner))
	case resultStderr:
		return copyBuffer(C.go_click_result_stderr(owner))
	case resultCombined:
		return copyBuffer(C.go_click_result_combined(owner))
	case resultSnapshot:
		return copyBuffer(C.go_click_result_snapshot(owner))
	default:
		return nil, ErrInvalidArgument
	}
}

func nativeResultValue(pointer unsafe.Pointer) (unsafe.Pointer, error) {
	receipt := C.go_click_result_value((*C.ClickInvocationResultHandle)(pointer))
	return reconcileOwnerReceipt(ownerValue, uint32(receipt.result), receipt.pointer)
}

type callbackState struct{ fn CommandCallback }

type callbackToken struct {
	adapterID  uint64
	generation uint64
	contextID  uint64
}

func (t callbackToken) native() C.ClickCallbackContext {
	return C.ClickCallbackContext{
		adapter_id: C.uint64_t(t.adapterID),
		generation: C.uint64_t(t.generation),
		context_id: C.uint64_t(t.contextID),
	}
}

var (
	invocationCookie atomic.Uint64
	callbackFailures = struct {
		sync.Mutex
		values map[uint64][]error
	}{values: make(map[uint64][]error)}
	callbackDropObserver = struct {
		sync.Mutex
		fn func()
	}{}
)

func recordCallbackFailure(cookie uint64, err error) {
	if cookie == 0 || err == nil {
		return
	}
	callbackFailures.Lock()
	callbackFailures.values[cookie] = append(callbackFailures.values[cookie], err)
	callbackFailures.Unlock()
}

func takeCallbackFailures(cookie uint64) []error {
	callbackFailures.Lock()
	values := callbackFailures.values[cookie]
	delete(callbackFailures.values, cookie)
	callbackFailures.Unlock()
	return values
}

//export goClickCommandInvoke
func goClickCommandInvoke(token C.uintptr_t, nativeContext C.ClickCallbackContext, nativeCookie C.uint64_t) (status C.ClickCallbackStatus) {
	cookie := uint64(nativeCookie)
	status = C.CLICK_CALLBACK_ERROR
	defer func() {
		if recovered := recover(); recovered != nil {
			if recoveredError, ok := recovered.(error); ok {
				recordCallbackFailure(cookie, recoveredError)
			} else {
				recordCallbackFailure(cookie, fmt.Errorf("click: callback panic: %v", recovered))
			}
			status = C.CLICK_CALLBACK_ERROR
		}
	}()
	state, ok := cgo.Handle(uintptr(token)).Value().(*callbackState)
	if !ok || state == nil || state.fn == nil {
		recordCallbackFailure(cookie, ErrCallback)
		return C.CLICK_CALLBACK_ERROR
	}
	context := &CallbackContext{token: callbackToken{
		adapterID:  uint64(nativeContext.adapter_id),
		generation: uint64(nativeContext.generation),
		contextID:  uint64(nativeContext.context_id),
	}}
	context.active.Store(true)
	defer context.active.Store(false)
	result, err := state.fn(context)
	if err != nil {
		recordCallbackFailure(cookie, err)
		return C.CLICK_CALLBACK_ERROR
	}
	if result.exit != nil {
		if err := context.publishExit(*result.exit); err != nil {
			recordCallbackFailure(cookie, err)
			return C.CLICK_CALLBACK_ERROR
		}
		return C.CLICK_CALLBACK_CONTROL
	}
	if err := context.publishValue(result.value); err != nil {
		recordCallbackFailure(cookie, err)
		return C.CLICK_CALLBACK_ERROR
	}
	return C.CLICK_CALLBACK_OK
}

//export goClickCommandDrop
func goClickCommandDrop(token C.uintptr_t) {
	defer func() { _ = recover() }()
	cgo.Handle(uintptr(token)).Delete()
	callbackDropObserver.Lock()
	observer := callbackDropObserver.fn
	callbackDropObserver.Unlock()
	if observer != nil {
		observer()
	}
}
