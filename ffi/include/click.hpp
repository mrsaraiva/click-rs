#ifndef CLICK_HPP
#define CLICK_HPP

#include "click.h"

#include <cstring>
#include <cstdint>
#include <functional>
#include <string>
#include <stdexcept>
#include <type_traits>
#include <utility>
#include <vector>

namespace click {

class buffer final {
public:
    buffer() noexcept = default;

    explicit buffer(ClickBuffer raw) noexcept : raw_(raw) {}

    buffer(const buffer &) = delete;
    buffer &operator=(const buffer &) = delete;

    buffer(buffer &&other) noexcept : raw_(std::exchange(other.raw_, ClickBuffer{nullptr, 0})) {}

    buffer &operator=(buffer &&other) noexcept {
        if (this != &other) {
            click_buffer_free(&raw_);
            raw_ = std::exchange(other.raw_, ClickBuffer{nullptr, 0});
        }
        return *this;
    }

    ~buffer() noexcept { click_buffer_free(&raw_); }

    static buffer copy(const std::uint8_t *data, std::uint64_t len) {
        ClickBuffer output{nullptr, 0};
        const ClickResult result = click_buffer_copy(ClickBytesView{data, len}, &output);
        if (result != CLICK_OK) {
            throw std::runtime_error("click_buffer_copy failed");
        }
        return buffer(output);
    }

    const std::uint8_t *data() const noexcept { return raw_.data; }
    std::uint64_t size() const noexcept { return raw_.len; }

private:
    ClickBuffer raw_{nullptr, 0};
};

class value final {
public:
    value() noexcept = default;

    explicit value(ClickValueHandle *raw) noexcept : raw_(raw) {}

    value(const value &) = delete;
    value &operator=(const value &) = delete;

    value(value &&other) noexcept : raw_(std::exchange(other.raw_, nullptr)) {}

    value &operator=(value &&other) noexcept {
        if (this != &other) {
            click_value_destroy(&raw_);
            raw_ = std::exchange(other.raw_, nullptr);
        }
        return *this;
    }

    ~value() noexcept { click_value_destroy(&raw_); }

    static value from_i64(std::int64_t integer) {
        ClickValueHandle *output = nullptr;
        ClickValueInput input{CLICK_VALUE_I64, 0, integer, ClickBytesView{nullptr, 0}};
        const ClickResult result = click_value_new(input, &output);
        if (result != CLICK_OK || output == nullptr) {
            click_value_destroy(&output);
            throw std::runtime_error("click_value_new failed");
        }
        return value(output);
    }

    static value from_f64_bits(std::uint64_t bits) {
        ClickValueHandle *output = nullptr;
        const ClickResult result = click_value_new_f64_bits(bits, &output);
        if (result != CLICK_OK || output == nullptr) {
            click_value_destroy(&output);
            throw std::runtime_error("click_value_new_f64_bits failed");
        }
        return value(output);
    }

    static value from_datetime(std::int64_t unix_seconds, std::uint32_t nanosecond) {
        ClickValueHandle *output = nullptr;
        const ClickDateTimeValue input{unix_seconds, nanosecond, 0};
        const ClickResult result = click_value_new_datetime(input, &output);
        if (result != CLICK_OK || output == nullptr) {
            click_value_destroy(&output);
            throw std::runtime_error("click_value_new_datetime failed");
        }
        return value(output);
    }

    static value from_uuid(const std::uint8_t (&bytes)[16]) {
        ClickValueHandle *output = nullptr;
        const ClickResult result =
            click_value_new_uuid(ClickBytesView{bytes, 16}, &output);
        if (result != CLICK_OK || output == nullptr) {
            click_value_destroy(&output);
            throw std::runtime_error("click_value_new_uuid failed");
        }
        return value(output);
    }

    static value sequence(ClickValueTag tag,
                          const std::vector<std::reference_wrapper<const value>> &items) {
        std::vector<const ClickValueHandle *> raw;
        raw.reserve(items.size());
        for (const value &item : items) {
            raw.push_back(item.raw_);
        }
        ClickValueHandle *output = nullptr;
        const ClickResult result = click_value_new_sequence(
            tag, raw.empty() ? nullptr : raw.data(),
            static_cast<std::uint64_t>(raw.size()), &output);
        if (result != CLICK_OK || output == nullptr) {
            click_value_destroy(&output);
            throw std::runtime_error("click_value_new_sequence failed");
        }
        return value(output);
    }

    static value map(const std::vector<
                     std::pair<std::string, std::reference_wrapper<const value>>> &items) {
        std::vector<ClickMapEntryInput> raw;
        raw.reserve(items.size());
        for (const auto &item : items) {
            raw.push_back(ClickMapEntryInput{
                ClickStr{reinterpret_cast<const std::uint8_t *>(item.first.data()),
                         static_cast<std::uint64_t>(item.first.size())},
                item.second.get().raw_, {0, 0}});
        }
        ClickValueHandle *output = nullptr;
        const ClickResult result = click_value_new_map(
            raw.empty() ? nullptr : raw.data(),
            static_cast<std::uint64_t>(raw.size()), &output);
        if (result != CLICK_OK || output == nullptr) {
            click_value_destroy(&output);
            throw std::runtime_error("click_value_new_map failed");
        }
        return value(output);
    }

    std::int64_t as_i64() const {
        std::int64_t output = 0;
        const ClickResult result = click_value_get_i64(raw_, &output);
        if (result != CLICK_OK) {
            throw std::runtime_error("click_value_get_i64 failed");
        }
        return output;
    }

    std::uint64_t as_f64_bits() const {
        std::uint64_t output = 0;
        if (click_value_get_f64_bits(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_value_get_f64_bits failed");
        }
        return output;
    }

    ClickDateTimeValue as_datetime() const {
        ClickDateTimeValue output{};
        if (click_value_get_datetime(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_value_get_datetime failed");
        }
        return output;
    }

    std::uint64_t size() const {
        std::uint64_t output = 0;
        if (click_value_container_len(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_value_container_len failed");
        }
        return output;
    }

    value item(std::uint64_t index) const {
        ClickValueHandle *output = nullptr;
        const ClickResult result = click_value_copy_item(raw_, index, &output);
        if (result != CLICK_OK || output == nullptr) {
            click_value_destroy(&output);
            throw std::runtime_error("click_value_copy_item failed");
        }
        return value(output);
    }

    value map_value(std::uint64_t index) const {
        ClickValueHandle *output = nullptr;
        const ClickResult result = click_value_copy_map_value(raw_, index, &output);
        if (result != CLICK_OK || output == nullptr) {
            click_value_destroy(&output);
            throw std::runtime_error("click_value_copy_map_value failed");
        }
        return value(output);
    }

    buffer map_key(std::uint64_t index) const {
        ClickBuffer output{nullptr, 0};
        const ClickResult result = click_value_copy_map_key(raw_, index, &output);
        if (result != CLICK_OK) {
            click_buffer_free(&output);
            throw std::runtime_error("click_value_copy_map_key failed");
        }
        return buffer(output);
    }

    ClickValueTag tag() const {
        ClickValueTag output = 0;
        if (click_value_tag(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_value_tag failed");
        }
        return output;
    }

private:
    ClickValueHandle *raw_ = nullptr;
};

inline ClickStr borrowed_string(const char *text) noexcept {
    return ClickStr{reinterpret_cast<const std::uint8_t *>(text),
                    static_cast<std::uint64_t>(std::strlen(text))};
}

namespace detail {

template <typename ForeignState, typename NativeOwner>
class constructor_receipt_guard final {
public:
    using native_destroy_fn = void (*)(NativeOwner **);
    using foreign_destroy_fn = void (*)(void *) noexcept;

    constructor_receipt_guard(
        ForeignState *foreign_state, NativeOwner **native_output,
        native_destroy_fn native_destroy, foreign_destroy_fn foreign_destroy) noexcept
        : foreign_state_(foreign_state), native_output_(native_output),
          native_destroy_(native_destroy), foreign_destroy_(foreign_destroy) {}
    constructor_receipt_guard(const constructor_receipt_guard &) = delete;
    constructor_receipt_guard &operator=(const constructor_receipt_guard &) = delete;

    ~constructor_receipt_guard() noexcept {
        if (!armed_) {
            return;
        }
        if (*native_output_ != nullptr) {
            native_destroy_(native_output_);
        } else {
            foreign_destroy_(foreign_state_);
        }
    }

    void release_to_native() noexcept { armed_ = false; }

private:
    ForeignState *foreign_state_;
    NativeOwner **native_output_;
    native_destroy_fn native_destroy_;
    foreign_destroy_fn foreign_destroy_;
    bool armed_ = true;
};

template <typename Builder, typename Owner>
Owner *reconcile_finish_receipt(
    ClickResult result, Builder *builder_after, Owner *output,
    void (*destroy_output)(Owner **), const char *operation) {
    if (result == CLICK_OK && builder_after == nullptr && output != nullptr) {
        return output;
    }
    if (output != nullptr) {
        destroy_output(&output);
    }
    throw std::runtime_error(operation);
}

} // namespace detail

class invocation_result;

class callback_adapter final {
public:
    callback_adapter() noexcept = default;
    explicit callback_adapter(ClickCallbackAdapterHandle *raw) noexcept : raw_(raw) {}
    callback_adapter(const callback_adapter &) = delete;
    callback_adapter &operator=(const callback_adapter &) = delete;
    callback_adapter(callback_adapter &&other) noexcept
        : raw_(std::exchange(other.raw_, nullptr)) {}
    callback_adapter &operator=(callback_adapter &&other) noexcept {
        if (this != &other) {
            click_callback_adapter_destroy(&raw_);
            raw_ = std::exchange(other.raw_, nullptr);
        }
        return *this;
    }
    ~callback_adapter() noexcept { click_callback_adapter_destroy(&raw_); }

    template <typename Callable>
    static callback_adapter create(Callable &&callable) {
        using state = std::decay_t<Callable>;
        state *userdata = new state(std::forward<Callable>(callable));
        ClickCommandCallbackDescriptor input{
            sizeof(ClickCommandCallbackDescriptor), 0, userdata,
            &invoke_trampoline<state>, &drop_trampoline<state>, {0, 0}};
        ClickCallbackAdapterHandle *output = nullptr;
        detail::constructor_receipt_guard<state, ClickCallbackAdapterHandle> receipt{
            userdata, &output, &click_callback_adapter_destroy,
            &drop_trampoline<state>};
        const ClickResult result = click_callback_adapter_new(input, &output);
        if (result != CLICK_OK || output == nullptr) {
            throw std::runtime_error("click_callback_adapter_new failed");
        }
        receipt.release_to_native();
        return callback_adapter(output);
    }

    ClickCallbackAdapterHandle *get() const noexcept { return raw_; }

private:
    template <typename State>
    static ClickCallbackStatus invoke_trampoline(
        void *userdata, ClickCallbackContext context) noexcept {
        try {
            return std::invoke(*static_cast<State *>(userdata), context);
        } catch (...) {
            return CLICK_CALLBACK_ERROR;
        }
    }

    template <typename State>
    static void drop_trampoline(void *userdata) noexcept {
        try {
            delete static_cast<State *>(userdata);
        } catch (...) {
        }
    }

    ClickCallbackAdapterHandle *raw_ = nullptr;
};

class command final {
public:
    command() noexcept = default;
    explicit command(ClickCommandHandle *raw) noexcept : raw_(raw) {}
    command(const command &) = delete;
    command &operator=(const command &) = delete;
    command(command &&other) noexcept : raw_(std::exchange(other.raw_, nullptr)) {}
    command &operator=(command &&other) noexcept {
        if (this != &other) {
            click_command_destroy(&raw_);
            raw_ = std::exchange(other.raw_, nullptr);
        }
        return *this;
    }
    ~command() noexcept { click_command_destroy(&raw_); }

    ClickCommandHandle *get() const noexcept { return raw_; }

    std::uint64_t root_id() const {
        std::uint64_t output = 0;
        if (click_command_root_id(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_command_root_id failed");
        }
        return output;
    }

    buffer snapshot() const {
        ClickBuffer output{nullptr, 0};
        if (click_command_snapshot(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_command_snapshot failed");
        }
        return buffer(output);
    }

    invocation_result invoke(
        const std::vector<const char *> &argv,
        const char *program_name = nullptr) const;

private:
    ClickCommandHandle *raw_ = nullptr;
};

class command_builder final {
public:
    command_builder() noexcept = default;
    explicit command_builder(ClickCommandBuilder *raw) noexcept : raw_(raw) {}
    command_builder(const command_builder &) = delete;
    command_builder &operator=(const command_builder &) = delete;
    command_builder(command_builder &&other) noexcept
        : raw_(std::exchange(other.raw_, nullptr)) {}
    command_builder &operator=(command_builder &&other) noexcept {
        if (this != &other) {
            click_command_builder_destroy(&raw_);
            raw_ = std::exchange(other.raw_, nullptr);
        }
        return *this;
    }
    ~command_builder() noexcept { click_command_builder_destroy(&raw_); }

    static command_builder create(const char *name) {
        ClickCommandBuilder *output = nullptr;
        if (click_command_builder_new(borrowed_string(name), &output) != CLICK_OK) {
            throw std::runtime_error("click_command_builder_new failed");
        }
        return command_builder(output);
    }

    command_builder &add_bool_option(
        const char *name, const char *help, bool required = false) {
        const ClickStr name_view = borrowed_string(name);
        ClickOptionInput input{};
        input.struct_size = sizeof(ClickOptionInput);
        input.struct_version = CLICK_OPTION_INPUT_VERSION;
        input.names = &name_view;
        input.names_len = 1;
        input.help.present = 1;
        input.help.value = borrowed_string(help);
        input.type_.tag = CLICK_PARAMETER_TYPE_BOOL;
        input.action = CLICK_OPTION_ACTION_BOOL_FLAG;
        input.nargs_kind = CLICK_NARGS_COUNT;
        input.nargs_count = 1;
        input.required = static_cast<std::uint8_t>(required ? 1 : 0);
        return add_option(input);
    }

    command_builder &add_string_argument(
        const char *name, const char *help, bool required = true) {
        ClickArgumentInput input{};
        input.struct_size = sizeof(ClickArgumentInput);
        input.struct_version = CLICK_ARGUMENT_INPUT_VERSION;
        input.name = borrowed_string(name);
        input.help.present = 1;
        input.help.value = borrowed_string(help);
        input.type_.tag = CLICK_PARAMETER_TYPE_STRING;
        input.nargs_kind = CLICK_NARGS_COUNT;
        input.nargs_count = 1;
        input.required = static_cast<std::uint8_t>(required ? 1 : 0);
        input.expose_value = 1;
        return add_argument(input);
    }

    command_builder &add_option(const ClickOptionInput &input) {
        if (click_command_builder_add_option(raw_, input) != CLICK_OK) {
            throw std::runtime_error("click_command_builder_add_option failed");
        }
        return *this;
    }

    command_builder &add_argument(const ClickArgumentInput &input) {
        if (click_command_builder_add_argument(raw_, input) != CLICK_OK) {
            throw std::runtime_error("click_command_builder_add_argument failed");
        }
        return *this;
    }

    command_builder &help_option(const ClickOptionInput &input) {
        if (click_command_builder_set_help_option(raw_, input) != CLICK_OK) {
            throw std::runtime_error("click_command_builder_set_help_option failed");
        }
        return *this;
    }

    command_builder &configure(const ClickCommandConfigInput &input) {
        if (click_command_builder_configure(raw_, input) != CLICK_OK) {
            throw std::runtime_error("click_command_builder_configure failed");
        }
        return *this;
    }

    command_builder &callback(const callback_adapter &adapter) {
        if (click_command_builder_set_callback(raw_, adapter.get()) != CLICK_OK) {
            throw std::runtime_error("click_command_builder_set_callback failed");
        }
        return *this;
    }

    command finish() {
        ClickCommandHandle *output = nullptr;
        const ClickResult result = click_command_builder_finish(&raw_, &output);
        return command(detail::reconcile_finish_receipt(
            result, raw_, output, &click_command_destroy,
            "click_command_builder_finish failed"));
    }

private:
    ClickCommandBuilder *raw_ = nullptr;
};

class group_builder final {
public:
    group_builder() noexcept = default;
    explicit group_builder(ClickGroupBuilder *raw) noexcept : raw_(raw) {}
    group_builder(const group_builder &) = delete;
    group_builder &operator=(const group_builder &) = delete;
    group_builder(group_builder &&other) noexcept
        : raw_(std::exchange(other.raw_, nullptr)) {}
    group_builder &operator=(group_builder &&other) noexcept {
        if (this != &other) {
            click_group_builder_destroy(&raw_);
            raw_ = std::exchange(other.raw_, nullptr);
        }
        return *this;
    }
    ~group_builder() noexcept { click_group_builder_destroy(&raw_); }

    static group_builder create(const char *name) {
        ClickGroupBuilder *output = nullptr;
        if (click_group_builder_new(borrowed_string(name), &output) != CLICK_OK) {
            throw std::runtime_error("click_group_builder_new failed");
        }
        return group_builder(output);
    }

    group_builder &add(const command &child) {
        if (click_group_builder_add_command(raw_, child.get()) != CLICK_OK) {
            throw std::runtime_error("click_group_builder_add_command failed");
        }
        return *this;
    }

    group_builder &add_option(const ClickOptionInput &input) {
        if (click_group_builder_add_option(raw_, input) != CLICK_OK) {
            throw std::runtime_error("click_group_builder_add_option failed");
        }
        return *this;
    }

    group_builder &add_argument(const ClickArgumentInput &input) {
        if (click_group_builder_add_argument(raw_, input) != CLICK_OK) {
            throw std::runtime_error("click_group_builder_add_argument failed");
        }
        return *this;
    }

    group_builder &help_option(const ClickOptionInput &input) {
        if (click_group_builder_set_help_option(raw_, input) != CLICK_OK) {
            throw std::runtime_error("click_group_builder_set_help_option failed");
        }
        return *this;
    }

    group_builder &configure(const ClickGroupConfigInput &input) {
        if (click_group_builder_configure(raw_, input) != CLICK_OK) {
            throw std::runtime_error("click_group_builder_configure failed");
        }
        return *this;
    }

    group_builder &add_registered(
        const command &child, const char *name,
        const std::vector<const char *> &aliases = {}) {
        std::vector<ClickStr> alias_views;
        alias_views.reserve(aliases.size());
        for (const char *alias : aliases) {
            alias_views.push_back(borrowed_string(alias));
        }
        ClickCommandRegistrationInput input{
            borrowed_string(name),
            alias_views.empty() ? nullptr : alias_views.data(),
            static_cast<std::uint64_t>(alias_views.size()),
            {0, 0, 0, 0}};
        if (click_group_builder_add_command_registration(
                raw_, child.get(), input) != CLICK_OK) {
            throw std::runtime_error(
                "click_group_builder_add_command_registration failed");
        }
        return *this;
    }

    command finish() {
        ClickCommandHandle *output = nullptr;
        const ClickResult result = click_group_builder_finish(&raw_, &output);
        return command(detail::reconcile_finish_receipt(
            result, raw_, output, &click_command_destroy,
            "click_group_builder_finish failed"));
    }

private:
    ClickGroupBuilder *raw_ = nullptr;
};

class render_artifact final {
public:
    render_artifact() noexcept = default;
    explicit render_artifact(ClickRenderArtifact raw) noexcept : raw_(raw) {}
    render_artifact(const render_artifact &) = delete;
    render_artifact &operator=(const render_artifact &) = delete;
    render_artifact(render_artifact &&other) noexcept
        : raw_(std::exchange(other.raw_, ClickRenderArtifact{})) {}
    render_artifact &operator=(render_artifact &&other) noexcept {
        if (this != &other) {
            click_render_artifact_destroy(&raw_);
            raw_ = std::exchange(other.raw_, ClickRenderArtifact{});
        }
        return *this;
    }
    ~render_artifact() noexcept { click_render_artifact_destroy(&raw_); }

    const std::uint8_t *data() const noexcept { return raw_.bytes.data; }
    std::uint64_t size() const noexcept { return raw_.bytes.len; }
    const ClickSnapshotArtifactReceipt &receipt() const noexcept { return raw_.receipt; }
    const ClickRenderInsertion &insertion() const noexcept { return raw_.insertion; }

private:
    friend class invocation_result;
    ClickRenderArtifact raw_{};
};

class invocation_result final {
public:
    invocation_result() noexcept = default;
    explicit invocation_result(ClickInvocationResultHandle *raw) noexcept : raw_(raw) {}
    invocation_result(const invocation_result &) = delete;
    invocation_result &operator=(const invocation_result &) = delete;
    invocation_result(invocation_result &&other) noexcept
        : raw_(std::exchange(other.raw_, nullptr)) {}
    invocation_result &operator=(invocation_result &&other) noexcept {
        if (this != &other) {
            click_invocation_result_destroy(&raw_);
            raw_ = std::exchange(other.raw_, nullptr);
        }
        return *this;
    }
    ~invocation_result() noexcept { click_invocation_result_destroy(&raw_); }

    std::uint32_t outcome() const {
        std::uint32_t output = 0;
        if (click_invocation_result_outcome(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_invocation_result_outcome failed");
        }
        return output;
    }

    std::int32_t exit_code() const {
        std::int32_t output = 0;
        if (click_invocation_result_exit_code(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_invocation_result_exit_code failed");
        }
        return output;
    }

    value params() const {
        ClickValueHandle *output = nullptr;
        if (click_invocation_result_copy_params(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_invocation_result_copy_params failed");
        }
        return value(output);
    }

    std::uint64_t event_count() const {
        std::uint64_t output = 0;
        if (click_invocation_result_event_count(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_invocation_result_event_count failed");
        }
        return output;
    }

    buffer stdout_bytes() const {
        ClickBuffer output{nullptr, 0};
        if (click_invocation_result_copy_stdout(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_invocation_result_copy_stdout failed");
        }
        return buffer(output);
    }

    value completed_value() const {
        ClickValueHandle *output = nullptr;
        if (click_invocation_result_copy_value(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_invocation_result_copy_value failed");
        }
        return value(output);
    }

    ClickRenderSlot render_slot() const {
        ClickRenderSlot output{};
        if (click_invocation_result_render_slot(raw_, &output) != CLICK_OK) {
            throw std::runtime_error("click_invocation_result_render_slot failed");
        }
        return output;
    }

    render_artifact prepare_render_artifact() {
        ClickRenderArtifact output{};
        const ClickResult result = click_invocation_result_snapshot(raw_, &output);
        if (result != CLICK_OK || output.bytes.data == nullptr) {
            click_render_artifact_destroy(&output);
            throw std::runtime_error("click_invocation_result_snapshot failed");
        }
        return render_artifact(output);
    }

    void resolve_render_artifact(const render_artifact &artifact,
                                 const std::uint8_t *bytes, std::uint64_t len) {
        ClickRendererReceiptInput receipt{};
        receipt.struct_size = sizeof(ClickRendererReceiptInput);
        receipt.struct_version = CLICK_RENDERER_RECEIPT_INPUT_VERSION;
        receipt.render_request_id = artifact.raw_.receipt.render_request_id;
        receipt.operation_role = artifact.raw_.receipt.required_operation_role;
        std::memcpy(receipt.input_artifact_sha256,
                    artifact.raw_.receipt.artifact_sha256,
                    sizeof(receipt.input_artifact_sha256));
        receipt.output_byte_length = len;
        std::uint32_t error_code = 0;
        const ClickResult result = click_invocation_result_resolve_render_slot(
            raw_, &artifact.raw_, receipt, ClickBytesView{bytes, len}, &error_code);
        if (result != CLICK_OK) {
            throw std::runtime_error("click_invocation_result_resolve_render_slot failed");
        }
    }

private:
    ClickInvocationResultHandle *raw_ = nullptr;
};

inline invocation_result command::invoke(
    const std::vector<const char *> &argv,
    const char *program_name) const {
    std::vector<ClickStr> views;
    views.reserve(argv.size());
    for (const char *argument : argv) {
        views.push_back(borrowed_string(argument));
    }
    const char *effective_program_name =
        (program_name != nullptr && program_name[0] != '\0') ? program_name : "cli";
    ClickInvocationInput input{
        borrowed_string(effective_program_name),
        views.empty() ? nullptr : views.data(),
        static_cast<std::uint64_t>(views.size()),
        nullptr,
        0,
        borrowed_string("/"),
        CLICK_PATH_POSIX,
        0,
        32,
        4096,
    };
    ClickInvocationResultHandle *output = nullptr;
    if (click_command_invoke(raw_, input, &output) != CLICK_OK) {
        throw std::runtime_error("click_command_invoke failed");
    }
    return invocation_result(output);
}

} // namespace click

#endif
