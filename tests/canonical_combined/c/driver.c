#include "click.h"

#include <assert.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <threads.h>

static ClickStr str_view(const char *value) {
    ClickStr output = {(const uint8_t *)value, (uint64_t)strlen(value)};
    return output;
}

static void print_hex(const uint8_t *bytes, uint64_t length) {
    static const char digits[] = "0123456789abcdef";
    for (uint64_t index = 0; index < length; ++index) {
        putchar(digits[bytes[index] >> 4]);
        putchar(digits[bytes[index] & 15]);
    }
}

static atomic_uint callback_calls;
static atomic_uint callback_drops;
static atomic_uint callback_active;
static atomic_uint callback_max_active;

static ClickCallbackStatus probe_callback(void *userdata, ClickCallbackContext context) {
    assert(userdata == &callback_calls);
    static const uint8_t output[] = "ffi:ok\n";
    atomic_fetch_add_explicit(&callback_calls, 1, memory_order_relaxed);
    unsigned active = atomic_fetch_add_explicit(&callback_active, 1, memory_order_seq_cst) + 1;
    unsigned maximum = atomic_load_explicit(&callback_max_active, memory_order_seq_cst);
    while (active > maximum &&
           !atomic_compare_exchange_weak_explicit(
               &callback_max_active, &maximum, active,
               memory_order_seq_cst, memory_order_seq_cst)) {
    }
    for (unsigned attempt = 0; attempt < 64; ++attempt) {
        thrd_yield();
    }
    if (click_callback_output_write(
            context, CLICK_OUTPUT_STDOUT,
            (ClickBytesView){output, sizeof(output) - 1}) != CLICK_OK) {
        atomic_fetch_sub_explicit(&callback_active, 1, memory_order_seq_cst);
        return CLICK_CALLBACK_ERROR;
    }
    ClickValueInput value = {CLICK_VALUE_I64, 0, 7, {NULL, 0}};
    if (click_callback_value_set(context, value) != CLICK_OK) {
        atomic_fetch_sub_explicit(&callback_active, 1, memory_order_seq_cst);
        return CLICK_CALLBACK_ERROR;
    }
    atomic_fetch_sub_explicit(&callback_active, 1, memory_order_seq_cst);
    return CLICK_CALLBACK_OK;
}

static void probe_drop(void *userdata) {
    assert(userdata == &callback_calls);
    atomic_fetch_add_explicit(&callback_drops, 1, memory_order_relaxed);
}

static ClickCommandHandle *build_graph(void) {
    ClickCallbackAdapterHandle *adapter = NULL;
    ClickCommandCallbackDescriptor descriptor = {
        sizeof(ClickCommandCallbackDescriptor), 0, &callback_calls,
        probe_callback, probe_drop, {0, 0}};
    assert(click_callback_adapter_new(descriptor, &adapter) == CLICK_OK);

    ClickCommandBuilder *leaf = NULL;
    assert(click_command_builder_new(str_view("probe"), &leaf) == CLICK_OK);
    ClickStr option_names[] = {str_view("--loud")};
    ClickOptionInput option = {0};
    option.struct_size = sizeof(ClickOptionInput);
    option.struct_version = CLICK_OPTION_INPUT_VERSION;
    option.names = option_names;
    option.names_len = 1;
    option.help.present = 1;
    option.help.value = str_view("Loud output.");
    option.type_.tag = CLICK_PARAMETER_TYPE_BOOL;
    option.action = CLICK_OPTION_ACTION_BOOL_FLAG;
    option.nargs_kind = CLICK_NARGS_COUNT;
    option.nargs_count = 1;
    ClickArgumentInput argument = {0};
    argument.struct_size = sizeof(ClickArgumentInput);
    argument.struct_version = CLICK_ARGUMENT_INPUT_VERSION;
    argument.name = str_view("name");
    argument.help.present = 1;
    argument.help.value = str_view("Probe name.");
    argument.type_.tag = CLICK_PARAMETER_TYPE_STRING;
    argument.nargs_kind = CLICK_NARGS_COUNT;
    argument.required = 1;
    argument.expose_value = 1;
    argument.nargs_count = 1;
    assert(click_command_builder_add_option(leaf, option) == CLICK_OK);
    assert(click_command_builder_add_argument(leaf, argument) == CLICK_OK);
    assert(click_command_builder_set_callback(leaf, adapter) == CLICK_OK);
    click_callback_adapter_destroy(&adapter);

    ClickCommandHandle *child = NULL;
    assert(click_command_builder_finish(&leaf, &child) == CLICK_OK);
    ClickGroupBuilder *group = NULL;
    assert(click_group_builder_new(str_view("atlas-ffi-current"), &group) == CLICK_OK);
    assert(click_group_builder_add_command(group, child) == CLICK_OK);
    click_command_destroy(&child);
    ClickCommandHandle *root = NULL;
    assert(click_group_builder_finish(&group, &root) == CLICK_OK);
    return root;
}

static ClickInvocationResultHandle *invoke(ClickCommandHandle *root, int malformed) {
    ClickStr success[] = {str_view("probe"), str_view("Ada"), str_view("--loud")};
    ClickStr failure[] = {str_view("probe")};
    ClickInvocationInput input = {
        str_view("atlas-ffi-current"), malformed ? failure : success,
        malformed ? 1 : 3, NULL, 0, str_view("/"), CLICK_PATH_POSIX, 0, 64, 4096};
    ClickInvocationResultHandle *result = NULL;
    assert(click_command_invoke(root, input, &result) == CLICK_OK);
    return result;
}

typedef struct {
    ClickCommandHandle *root;
    atomic_uint *ready;
    atomic_bool *start;
    int ok;
} ThreadProbe;

static int concurrent_invoke(void *opaque) {
    ThreadProbe *probe = opaque;
    atomic_fetch_add_explicit(probe->ready, 1, memory_order_seq_cst);
    while (!atomic_load_explicit(probe->start, memory_order_seq_cst)) {
        thrd_yield();
    }
    ClickInvocationResultHandle *result = invoke(probe->root, 0);
    uint32_t outcome = 0;
    probe->ok = click_invocation_result_outcome(result, &outcome) == CLICK_OK &&
                outcome == CLICK_OUTCOME_COMPLETED;
    click_invocation_result_destroy(&result);
    return 0;
}

int main(int argc, char **argv) {
    if (argc != 3 || strlen(argv[2]) != 32) {
        fprintf(stderr, "usage: driver success|error RUN_ID\n");
        return 2;
    }
    const int malformed = strcmp(argv[1], "error") == 0;
    if (!malformed && strcmp(argv[1], "success") != 0) {
        return 2;
    }

    ClickCommandHandle *root = build_graph();
    ClickBuffer graph_snapshot = {NULL, 0};
    assert(click_command_snapshot(root, &graph_snapshot) == CLICK_OK);
    ClickInvocationResultHandle *result = invoke(root, malformed);
    uint32_t outcome = 0;
    int32_t exit_code = -1;
    uint64_t event_count = 0;
    assert(click_invocation_result_outcome(result, &outcome) == CLICK_OK);
    assert(click_invocation_result_exit_code(result, &exit_code) == CLICK_OK);
    assert(click_invocation_result_event_count(result, &event_count) == CLICK_OK);
    ClickBuffer stdout_bytes = {NULL, 0};
    ClickBuffer stderr_bytes = {NULL, 0};
    ClickRenderArtifact result_snapshot = {0};
    if (malformed) {
        assert(click_invocation_result_snapshot(result, &result_snapshot) == CLICK_OK);
        assert(click_invocation_result_copy_stdout(result, &stdout_bytes) ==
               CLICK_ERROR_INVALID_STATE);
        assert(click_invocation_result_copy_stderr(result, &stderr_bytes) ==
               CLICK_ERROR_INVALID_STATE);
    } else {
        assert(click_invocation_result_copy_stdout(result, &stdout_bytes) == CLICK_OK);
        assert(click_invocation_result_copy_stderr(result, &stderr_bytes) == CLICK_OK);
    }
    ClickOutputEvent *events = calloc((size_t)(event_count == 0 ? 1 : event_count), sizeof(*events));
    assert(events != NULL);
    for (uint64_t index = 0; index < event_count; ++index) {
        assert(click_invocation_result_event(result, index, &events[index]) == CLICK_OK);
    }
    int64_t value = 0;
    if (!malformed) {
        ClickValueHandle *completed = NULL;
        assert(click_invocation_result_copy_value(result, &completed) == CLICK_OK);
        assert(click_value_get_i64(completed, &value) == CLICK_OK);
        click_value_destroy(&completed);
    }

    atomic_uint ready = 0;
    atomic_bool start = false;
    ThreadProbe probes[2] = {{root, &ready, &start, 0}, {root, &ready, &start, 0}};
    thrd_t threads[2];
    assert(thrd_create(&threads[0], concurrent_invoke, &probes[0]) == thrd_success);
    assert(thrd_create(&threads[1], concurrent_invoke, &probes[1]) == thrd_success);
    while (atomic_load_explicit(&ready, memory_order_seq_cst) != 2) {
        thrd_yield();
    }
    atomic_store_explicit(&start, true, memory_order_seq_cst);
    thrd_join(threads[0], NULL);
    thrd_join(threads[1], NULL);
    assert(probes[0].ok && probes[1].ok);
    assert(atomic_load_explicit(&callback_max_active, memory_order_seq_cst) == 1);

    unsigned malformed_receipts = 0;
    ClickBuffer non_neutral = {graph_snapshot.data, 0};
    if (click_command_snapshot(root, &non_neutral) == CLICK_ERROR_INVALID_STATE &&
        non_neutral.data == graph_snapshot.data) {
        ++malformed_receipts;
    }
    ClickOutputEvent non_neutral_event = {0};
    non_neutral_event.bytes.data = graph_snapshot.data;
    if (click_invocation_result_event(result, 0, &non_neutral_event) ==
            CLICK_ERROR_INVALID_STATE &&
        non_neutral_event.bytes.data == graph_snapshot.data) {
        ++malformed_receipts;
    }

    click_invocation_result_destroy(&result);
    click_command_destroy(&root);
    assert(atomic_load_explicit(&callback_drops, memory_order_relaxed) == 1);
    printf("{\"schema\":1,\"adapter\":\"c\",\"run_id\":\"%s\",", argv[2]);
    printf("\"capabilities\":[\"group\",\"bool_option\",\"string_argument\",\"command_callback\",\"ordered_output\",\"command_snapshot\",\"ownership\",\"concurrency\"],");
    printf("\"excluded\":[\"aliases\",\"collections\",\"parameter_types_beyond_bool_and_string\",\"interactive_host\",\"structured_completion\"],");
    printf("\"graph_snapshot_hex\":\"");
    print_hex(graph_snapshot.data, graph_snapshot.len);
    printf("\",\"result\":{\"run\":\"main\",\"outcome\":%u,\"exit_code\":%d,\"event_count\":%llu,\"stdout_hex\":",
           outcome, exit_code, (unsigned long long)event_count);
    if (malformed) {
        printf("null,\"stderr_hex\":null");
    } else {
        putchar('"');
        print_hex(stdout_bytes.data, stdout_bytes.len);
        printf("\",\"stderr_hex\":\"");
        print_hex(stderr_bytes.data, stderr_bytes.len);
        putchar('"');
    }
    printf(",\"snapshot_hex\":\"");
    print_hex(result_snapshot.bytes.data, result_snapshot.bytes.len);
    printf("\",\"pending_render_slot\":%s,\"events\":[", malformed ? "true" : "false");
    for (uint64_t index = 0; index < event_count; ++index) {
        if (index != 0) {
            putchar(',');
        }
        printf("{\"sequence\":%llu,\"stream\":%u,\"origin\":%u,\"bytes_hex\":\"",
               (unsigned long long)events[index].sequence,
               events[index].stream, events[index].origin);
        print_hex(events[index].bytes.data, events[index].bytes.len);
        printf("\"}");
    }
    putchar(']');
    const unsigned concurrent_successes = (unsigned)probes[0].ok + (unsigned)probes[1].ok;
    printf(",\"value_i64\":%lld},\"callback_calls\":%u,\"callback_drops\":%u,\"concurrent_successes\":%u,\"callback_max_active\":%u,\"malformed_receipts\":%u}\n",
           (long long)value,
           atomic_load_explicit(&callback_calls, memory_order_relaxed),
           atomic_load_explicit(&callback_drops, memory_order_relaxed),
           concurrent_successes,
           atomic_load_explicit(&callback_max_active, memory_order_relaxed),
           malformed_receipts);
    for (uint64_t index = 0; index < event_count; ++index) {
        click_output_event_destroy(&events[index]);
    }
    free(events);
    click_buffer_free(&stdout_bytes);
    click_buffer_free(&stderr_bytes);
    click_render_artifact_destroy(&result_snapshot);
    click_buffer_free(&graph_snapshot);
    return 0;
}
