#include "click.hpp"

#include <cassert>
#include <cstdint>
#include <cstring>
#include <utility>

static unsigned fake_foreign_drop_count = 0;
static unsigned fake_native_adapter_drop_count = 0;
static unsigned fake_command_drop_count = 0;

static void fake_foreign_drop(void *) noexcept {
    ++fake_foreign_drop_count;
}

static void fake_adapter_destroy(ClickCallbackAdapterHandle **owner) {
    assert(owner != nullptr && *owner != nullptr);
    ++fake_native_adapter_drop_count;
    *owner = nullptr;
}

static void fake_command_destroy(ClickCommandHandle **owner) {
    assert(owner != nullptr && *owner != nullptr);
    ++fake_command_drop_count;
    *owner = nullptr;
}

static void assert_cpp_receipt_reconciliation() {
    int foreign_state = 0;
    {
        ClickCallbackAdapterHandle *output = nullptr;
        click::detail::constructor_receipt_guard<int, ClickCallbackAdapterHandle> guard{
            &foreign_state, &output, &fake_adapter_destroy, &fake_foreign_drop};
    }
    assert(fake_foreign_drop_count == 1);
    assert(fake_native_adapter_drop_count == 0);

    {
        ClickCallbackAdapterHandle *output =
            reinterpret_cast<ClickCallbackAdapterHandle *>(std::uintptr_t{1});
        click::detail::constructor_receipt_guard<int, ClickCallbackAdapterHandle> guard{
            &foreign_state, &output, &fake_adapter_destroy, &fake_foreign_drop};
    }
    assert(fake_foreign_drop_count == 1);
    assert(fake_native_adapter_drop_count == 1);

    ClickCallbackAdapterHandle *accepted_adapter =
        reinterpret_cast<ClickCallbackAdapterHandle *>(std::uintptr_t{1});
    {
        click::detail::constructor_receipt_guard<int, ClickCallbackAdapterHandle> guard{
            &foreign_state, &accepted_adapter, &fake_adapter_destroy,
            &fake_foreign_drop};
        guard.release_to_native();
    }
    assert(fake_foreign_drop_count == 1);
    assert(fake_native_adapter_drop_count == 1);
    fake_adapter_destroy(&accepted_adapter);
    assert(fake_native_adapter_drop_count == 2);

    ClickCommandHandle *sentinel =
        reinterpret_cast<ClickCommandHandle *>(std::uintptr_t{1});
    ClickCommandHandle *accepted = click::detail::reconcile_finish_receipt(
        CLICK_OK, static_cast<ClickCommandBuilder *>(nullptr), sentinel,
        &fake_command_destroy, "accepted");
    assert(accepted == sentinel);
    assert(fake_command_drop_count == 0);

    bool threw = false;
    try {
        (void)click::detail::reconcile_finish_receipt(
            CLICK_ERROR_PANIC,
            reinterpret_cast<ClickCommandBuilder *>(std::uintptr_t{2}), sentinel,
            &fake_command_destroy, "malformed non-OK owner receipt");
    } catch (const std::runtime_error &) {
        threw = true;
    }
    assert(threw);
    assert(fake_command_drop_count == 1);

    threw = false;
    try {
        (void)click::detail::reconcile_finish_receipt(
            CLICK_OK, reinterpret_cast<ClickCommandBuilder *>(std::uintptr_t{2}),
            sentinel, &fake_command_destroy, "malformed dual-owner receipt");
    } catch (const std::runtime_error &) {
        threw = true;
    }
    assert(threw);
    assert(fake_command_drop_count == 2);

    threw = false;
    try {
        (void)click::detail::reconcile_finish_receipt(
            CLICK_OK, reinterpret_cast<ClickCommandBuilder *>(std::uintptr_t{2}),
            static_cast<ClickCommandHandle *>(nullptr), &fake_command_destroy,
            "malformed OK receipt");
    } catch (const std::runtime_error &) {
        threw = true;
    }
    assert(threw);
    assert(fake_command_drop_count == 2);
}

static ClickCallbackStatus cpp_value_callback(ClickCallbackContext context) {
    try {
        static const std::uint8_t bytes[] = {'c', 'p', 'p', '\n'};
        if (click_callback_output_write(
                context, CLICK_OUTPUT_STDOUT, ClickBytesView{bytes, sizeof(bytes)}) != CLICK_OK) {
            return CLICK_CALLBACK_ERROR;
        }
        if (click_callback_value_set(
                context, ClickValueInput{
                    CLICK_VALUE_I64, 0, 77, ClickBytesView{nullptr, 0}}) != CLICK_OK) {
            return CLICK_CALLBACK_ERROR;
        }
        return CLICK_CALLBACK_OK;
    } catch (...) {
        return CLICK_CALLBACK_ERROR;
    }
}

static ClickCallbackStatus cpp_exit_callback(ClickCallbackContext context) {
    try {
        static const std::uint8_t bytes[] = {'e', 'x', 'i', 't', '\n'};
        if (click_callback_output_write(
                context, CLICK_OUTPUT_STDOUT, ClickBytesView{bytes, sizeof(bytes)}) != CLICK_OK) {
            return CLICK_CALLBACK_ERROR;
        }
        if (click_callback_exit(context, 19) != CLICK_OK) {
            return CLICK_CALLBACK_ERROR;
        }
        return CLICK_CALLBACK_CONTROL;
    } catch (...) {
        return CLICK_CALLBACK_ERROR;
    }
}

int main() {
    assert_cpp_receipt_reconciliation();
    ClickGraphAbiLayout graph_layout{};
    assert(click_graph_abi_layout(&graph_layout) == CLICK_OK);
    assert(graph_layout.struct_size == sizeof(ClickGraphAbiLayout));
    assert(graph_layout.command_config_size == sizeof(ClickCommandConfigInput));
    assert(graph_layout.group_config_size == sizeof(ClickGroupConfigInput));
    assert(graph_layout.registration_input_size ==
           sizeof(ClickCommandRegistrationInput));

    static const std::uint8_t input[] = {'c', 0, 'p', 'p'};
    click::buffer first = click::buffer::copy(input, sizeof(input));
    assert(first.size() == sizeof(input));
    click::buffer second = std::move(first);
    assert(first.size() == 0);
    assert(second.size() == sizeof(input));
    click::value number = click::value::from_i64(-42);
    assert(number.as_i64() == -42);
    click::value moved = std::move(number);
    assert(moved.as_i64() == -42);
    click::value floating = click::value::from_f64_bits(UINT64_C(0x7ff0000000000001));
    assert(floating.as_f64_bits() == UINT64_C(0x7ff8000000000000));
    click::value datetime = click::value::from_datetime(1700000000, 123456789);
    assert(datetime.as_datetime().nanosecond == 123456789);
    const std::uint8_t uuid_bytes[16] = {
        0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0,
        1, 2, 3, 4, 5, 6, 7, 8};
    click::value uuid = click::value::from_uuid(uuid_bytes);
    click::value tuple = click::value::sequence(
        CLICK_VALUE_TUPLE, {std::cref(moved), std::cref(datetime), std::cref(uuid)});
    assert(tuple.size() == 3);
    assert(tuple.item(0).as_i64() == -42);
    click::value map = click::value::map(
        {{"number", std::cref(moved)}, {"tuple", std::cref(tuple)}});
    assert(map.size() == 2);
    assert(map.map_value(0).as_i64() == -42);
    click::buffer map_key = map.map_key(1);
    assert(map_key.size() == 5);
    assert(std::memcmp(map_key.data(), "tuple", 5) == 0);

    click::command_builder leaf = click::command_builder::create("greet");
    ClickCommandConfigInput command_config{};
    command_config.present = CLICK_COMMAND_CONFIG_HELP |
                             CLICK_COMMAND_CONFIG_EPILOG |
                             CLICK_COMMAND_CONFIG_SHORT_HELP |
                             CLICK_COMMAND_CONFIG_OPTIONS_METAVAR;
    command_config.help = click::borrowed_string("C++ configured command.");
    command_config.epilog = click::borrowed_string("C++ command epilog.");
    command_config.short_help = click::borrowed_string("C++ greet.");
    command_config.options_metavar = click::borrowed_string("[FLAGS]");
    leaf.configure(command_config);
    leaf.add_bool_option("--shout", "Uppercase");
    ClickStr count_names[] = {
        click::borrowed_string("--count"), click::borrowed_string("-c")};
    ClickOptionInput count{};
    count.struct_size = sizeof(ClickOptionInput);
    count.struct_version = CLICK_OPTION_INPUT_VERSION;
    count.names = count_names;
    count.names_len = 2;
    count.type_.tag = CLICK_PARAMETER_TYPE_INT_RANGE;
    count.type_.flags = CLICK_PARAMETER_TYPE_BOUND_MIN |
                        CLICK_PARAMETER_TYPE_BOUND_MAX;
    count.type_.integer_min = 1;
    count.type_.integer_max = 3;
    count.action = CLICK_OPTION_ACTION_VALUE;
    count.nargs_kind = CLICK_NARGS_COUNT;
    count.nargs_count = 1;
    leaf.add_option(count);
    auto add_value_option = [&leaf](const char *spelling, std::uint16_t tag) {
        ClickStr name = click::borrowed_string(spelling);
        ClickOptionInput input{};
        input.struct_size = sizeof(ClickOptionInput);
        input.struct_version = CLICK_OPTION_INPUT_VERSION;
        input.names = &name;
        input.names_len = 1;
        input.type_.tag = tag;
        input.action = CLICK_OPTION_ACTION_VALUE;
        input.nargs_kind = CLICK_NARGS_COUNT;
        input.nargs_count = 1;
        leaf.add_option(input);
    };
    add_value_option("--float", CLICK_PARAMETER_TYPE_FLOAT);
    ClickStr bounded_name = click::borrowed_string("--bounded");
    ClickOptionInput bounded{};
    bounded.struct_size = sizeof(ClickOptionInput);
    bounded.struct_version = CLICK_OPTION_INPUT_VERSION;
    bounded.names = &bounded_name;
    bounded.names_len = 1;
    bounded.type_.tag = CLICK_PARAMETER_TYPE_FLOAT_RANGE;
    bounded.type_.flags = CLICK_PARAMETER_TYPE_BOUND_MIN |
                          CLICK_PARAMETER_TYPE_BOUND_MAX;
    bounded.type_.float_min_bits = 0;
    double bounded_maximum = 1.0;
    std::memcpy(&bounded.type_.float_max_bits, &bounded_maximum,
                sizeof(bounded_maximum));
    bounded.action = CLICK_OPTION_ACTION_VALUE;
    bounded.nargs_kind = CLICK_NARGS_COUNT;
    bounded.nargs_count = 1;
    leaf.add_option(bounded);
    ClickStr when_name = click::borrowed_string("--when");
    ClickStr formats[] = {click::borrowed_string("%Y-%m-%d")};
    ClickOptionInput when{};
    when.struct_size = sizeof(ClickOptionInput);
    when.struct_version = CLICK_OPTION_INPUT_VERSION;
    when.names = &when_name;
    when.names_len = 1;
    when.type_.tag = CLICK_PARAMETER_TYPE_DATETIME;
    when.type_.strings = formats;
    when.type_.strings_len = 1;
    when.action = CLICK_OPTION_ACTION_VALUE;
    when.nargs_kind = CLICK_NARGS_COUNT;
    when.nargs_count = 1;
    leaf.add_option(when);
    add_value_option("--uuid", CLICK_PARAMETER_TYPE_UUID);
    ClickStr path_name = click::borrowed_string("--path");
    ClickOptionInput path{};
    path.struct_size = sizeof(ClickOptionInput);
    path.struct_version = CLICK_OPTION_INPUT_VERSION;
    path.names = &path_name;
    path.names_len = 1;
    path.type_.tag = CLICK_PARAMETER_TYPE_PATH;
    path.type_.flags = CLICK_PARAMETER_TYPE_PATH_FILE_OKAY |
                       CLICK_PARAMETER_TYPE_PATH_DIR_OKAY;
    path.action = CLICK_OPTION_ACTION_VALUE;
    path.nargs_kind = CLICK_NARGS_COUNT;
    path.nargs_count = 1;
    leaf.add_option(path);
    add_value_option("--raw", CLICK_PARAMETER_TYPE_UNPROCESSED);

    ClickStr unsupported_name = click::borrowed_string("--custom");
    ClickOptionInput unsupported{};
    unsupported.struct_size = sizeof(ClickOptionInput);
    unsupported.struct_version = CLICK_OPTION_INPUT_VERSION;
    unsupported.names = &unsupported_name;
    unsupported.names_len = 1;
    unsupported.type_.tag = CLICK_PARAMETER_TYPE_CUSTOM;
    unsupported.action = CLICK_OPTION_ACTION_VALUE;
    unsupported.nargs_kind = CLICK_NARGS_COUNT;
    unsupported.nargs_count = 1;
    bool unsupported_rejected = false;
    try {
        leaf.add_option(unsupported);
    } catch (const std::runtime_error &) {
        unsupported_rejected = true;
    }
    assert(unsupported_rejected);
    ClickStr choices[] = {
        click::borrowed_string("Ada"), click::borrowed_string("Grace")};
    ClickArgumentInput name{};
    name.struct_size = sizeof(ClickArgumentInput);
    name.struct_version = CLICK_ARGUMENT_INPUT_VERSION;
    name.name = click::borrowed_string("name");
    name.type_.tag = CLICK_PARAMETER_TYPE_CHOICE;
    name.type_.flags = CLICK_PARAMETER_TYPE_CASE_SENSITIVE;
    name.type_.strings = choices;
    name.type_.strings_len = 2;
    name.nargs_kind = CLICK_NARGS_COUNT;
    name.nargs_count = 1;
    name.required = 1;
    name.expose_value = 1;
    leaf.add_argument(name);
    std::uint16_t tuple_elements[] = {
        CLICK_PARAMETER_TYPE_STRING, CLICK_PARAMETER_TYPE_INT};
    ClickArgumentInput pair{};
    pair.struct_size = sizeof(ClickArgumentInput);
    pair.struct_version = CLICK_ARGUMENT_INPUT_VERSION;
    pair.name = click::borrowed_string("pair");
    pair.type_.tag = CLICK_PARAMETER_TYPE_TUPLE;
    pair.type_.tuple_elements = tuple_elements;
    pair.type_.tuple_elements_len = 2;
    pair.nargs_kind = CLICK_NARGS_COUNT;
    pair.nargs_count = 2;
    pair.required = 1;
    pair.expose_value = 1;
    leaf.add_argument(pair);

    ClickStr help_names[] = {
        click::borrowed_string("--assist"), click::borrowed_string("-h")};
    ClickOptionInput help_option{};
    help_option.struct_size = sizeof(ClickOptionInput);
    help_option.struct_version = CLICK_OPTION_INPUT_VERSION;
    help_option.names = help_names;
    help_option.names_len = 2;
    help_option.flag_value.present = 1;
    help_option.flag_value.value = click::borrowed_string("true");
    help_option.type_.tag = CLICK_PARAMETER_TYPE_STRING;
    help_option.action = CLICK_OPTION_ACTION_FLAG;
    help_option.nargs_kind = CLICK_NARGS_COUNT;
    help_option.nargs_count = 1;
    help_option.eager = 1;
    leaf.help_option(help_option);
    click::callback_adapter callback =
        click::callback_adapter::create(cpp_value_callback);
    leaf.callback(callback);
    callback = click::callback_adapter{};
    click::command child = leaf.finish();
    click::group_builder group = click::group_builder::create("root");
    ClickGroupConfigInput group_config{};
    group_config.present = CLICK_GROUP_CONFIG_HELP |
                           CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR;
    group_config.help = click::borrowed_string("C++ configured group.");
    group_config.subcommand_metavar = click::borrowed_string("ACTION [ARGS]...");
    group.configure(group_config);
    ClickStr root_verbose_name = click::borrowed_string("--verbose");
    ClickOptionInput root_verbose{};
    root_verbose.struct_size = sizeof(ClickOptionInput);
    root_verbose.struct_version = CLICK_OPTION_INPUT_VERSION;
    root_verbose.names = &root_verbose_name;
    root_verbose.names_len = 1;
    root_verbose.type_.tag = CLICK_PARAMETER_TYPE_BOOL;
    root_verbose.action = CLICK_OPTION_ACTION_BOOL_FLAG;
    root_verbose.nargs_kind = CLICK_NARGS_COUNT;
    root_verbose.nargs_count = 1;
    group.add_option(root_verbose).help_option(help_option).add_registered(
        child, "greet", {"hi", "hello"});
    child = click::command{};
    click::command root = group.finish();
    assert(root.root_id() == 1);
    click::buffer snapshot = root.snapshot();
    assert(snapshot.size() > 40);
    click::invocation_result invocation =
        root.invoke({"--verbose", "hello", "-c", "2", "--float", "1.25",
                     "--bounded", "0.5", "--when", "2026-09-12", "--uuid",
                     "550e8400-e29b-41d4-a716-446655440000", "--path",
                     "relative.txt", "--raw", "opaque", "Ada", "name", "7"},
                    "smoke-app");
    assert(invocation.outcome() == CLICK_OUTCOME_COMPLETED);
    click::value params = invocation.params();
    assert(params.tag() == CLICK_VALUE_MAP);
    assert(params.size() > 0);
    click::value completed = invocation.completed_value();
    assert(completed.tag() == CLICK_VALUE_I64);
    assert(completed.as_i64() == 77);
    assert(invocation.event_count() == 1);
    click::buffer callback_stdout = invocation.stdout_bytes();
    assert(callback_stdout.size() == 4);
    click::invocation_result invalid_choice = root.invoke({"hello", "Bob", "name", "7"});
    assert(invalid_choice.outcome() == CLICK_OUTCOME_ERROR);
    click::render_artifact invalid_choice_artifact = invalid_choice.prepare_render_artifact();
    assert(invalid_choice_artifact.size() > 40);
    click::invocation_result custom_help = root.invoke({"hello", "-h"});
    assert(custom_help.outcome() == CLICK_OUTCOME_HELP);
    assert(custom_help.render_slot().present == 1);
    click::render_artifact custom_help_artifact = custom_help.prepare_render_artifact();
    assert(custom_help_artifact.size() > 40);
    static const std::uint8_t rendered_help[] = {'c', '+', '+', ' ', 'h', 'e', 'l', 'p', '\n'};
    custom_help.resolve_render_artifact(custom_help_artifact, rendered_help,
                                        sizeof(rendered_help));
    click::buffer rendered_stdout = custom_help.stdout_bytes();
    assert(rendered_stdout.size() == sizeof(rendered_help));
    assert(std::memcmp(rendered_stdout.data(), rendered_help,
                       sizeof(rendered_help)) == 0);
    click::invocation_result root_help = root.invoke({"-h"});
    assert(root_help.outcome() == CLICK_OUTCOME_HELP);
    click::render_artifact root_help_artifact = root_help.prepare_render_artifact();
    assert(root_help_artifact.size() > 40);

    click::command_builder exit_builder = click::command_builder::create("exit");
    click::callback_adapter exit_adapter = click::callback_adapter::create(cpp_exit_callback);
    exit_builder.callback(exit_adapter);
    click::command exit_command = exit_builder.finish();
    click::invocation_result exited = exit_command.invoke({});
    assert(exited.outcome() == CLICK_OUTCOME_EXPLICIT_EXIT);
    assert(exited.exit_code() == 19);
    assert(exited.event_count() == 1);

    click::command_builder throwing_builder = click::command_builder::create("throwing");
    click::callback_adapter throwing_adapter = click::callback_adapter::create(
        [](ClickCallbackContext) -> ClickCallbackStatus {
            throw std::runtime_error("contained C++ callback exception");
        });
    throwing_builder.callback(throwing_adapter);
    click::command throwing_command = throwing_builder.finish();
    click::invocation_result throwing_result = throwing_command.invoke({});
    assert(throwing_result.outcome() == CLICK_OUTCOME_ERROR);

    click::group_builder argument_group = click::group_builder::create("argument-root");
    ClickArgumentInput root_argument{};
    root_argument.struct_size = sizeof(ClickArgumentInput);
    root_argument.struct_version = CLICK_ARGUMENT_INPUT_VERSION;
    root_argument.name = click::borrowed_string("root-value");
    root_argument.type_.tag = CLICK_PARAMETER_TYPE_STRING;
    root_argument.nargs_kind = CLICK_NARGS_COUNT;
    root_argument.nargs_count = 1;
    root_argument.expose_value = 1;
    argument_group.add_argument(root_argument);
    click::command argument_root = argument_group.finish();
    assert(argument_root.root_id() == 1);
    return 0;
}
