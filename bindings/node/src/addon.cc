#include <napi.h>

#include <atomic>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <memory>
#include <new>
#include <optional>
#include <string>
#include <thread>
#include <unordered_set>
#include <utility>
#include <vector>

#include "click.h"

namespace click_node {

struct NativeOwner;

constexpr std::uint32_t kAbiMismatch = 10;
constexpr std::uint64_t kRequiredFeatures =
    CLICK_FEATURE_OWNED_BUFFERS | CLICK_FEATURE_VALUES | CLICK_FEATURE_COMMAND_GRAPHS |
    CLICK_FEATURE_SNAPSHOTS | CLICK_FEATURE_INVOCATION | CLICK_FEATURE_COMMAND_CALLBACKS;

static_assert(sizeof(ClickResult) == sizeof(std::uint32_t));
static_assert(sizeof(ClickStr) == 16 && offsetof(ClickStr, data) == 0 &&
              offsetof(ClickStr, len) == 8);
static_assert(sizeof(ClickCommandConfigInput) == 128);
static_assert(sizeof(ClickGroupConfigInput) == 128);
static_assert(sizeof(ClickCommandRegistrationInput) == 64);

struct AddonData {
  explicit AddonData(napi_env value) : env(value), thread(std::this_thread::get_id()) {}

  napi_env env;
  std::thread::id thread;
  bool abi_checked{false};
  NativeOwner* deferred{nullptr};
  NativeOwner* test_prepared{nullptr};
  std::unordered_set<NativeOwner*> owners;
  Napi::FunctionReference click_error;
  Napi::FunctionReference promise_then;
  std::uint64_t deferred_finalizers{0};
  std::uint64_t drained_finalizers{0};
  std::shared_ptr<std::atomic<std::uint64_t>> callback_drops{
      std::make_shared<std::atomic<std::uint64_t>>(0)};
};

void DrainDeferred(AddonData* data) noexcept;

AddonData* Data(Napi::Env env) {
  AddonData* data = env.GetInstanceData<AddonData>();
  if (data == nullptr || data->env != static_cast<napi_env>(env) ||
      data->thread != std::this_thread::get_id()) {
    throw Napi::Error::New(env, "click-rs operation used from the wrong Node environment thread");
  }
  return data;
}

[[noreturn]] void ThrowClick(Napi::Env env, ClickResult result, const char* operation) {
  AddonData* data = Data(env);
  const std::string message =
      std::string(operation) + " failed (click result " + std::to_string(result) + ")";
  if (!data->click_error.IsEmpty()) {
    Napi::Object error =
        data->click_error.New({Napi::String::New(env, message), Napi::Number::New(env, result)});
    throw Napi::Error(env, error);
  }
  Napi::Error error = Napi::Error::New(env, message);
  error.Value().Set("code", Napi::Number::New(env, result));
  throw error;
}

bool KnownResult(ClickResult result);

void Check(Napi::Env env, ClickResult result, const char* operation) {
  if (result != CLICK_OK)
    ThrowClick(env, KnownResult(result) ? result : kAbiMismatch, operation);
}

bool KnownResult(ClickResult result) {
  switch (result) {
  case CLICK_OK:
  case CLICK_ERROR_NULL_ARGUMENT:
  case CLICK_ERROR_INVALID_ARGUMENT:
  case CLICK_ERROR_INVALID_UTF8:
  case CLICK_ERROR_INVALID_STATE:
  case CLICK_ERROR_LIMIT_EXCEEDED:
  case CLICK_ERROR_UNSUPPORTED:
  case CLICK_ERROR_CALLBACK:
  case CLICK_ERROR_HOST:
  case CLICK_ERROR_SNAPSHOT:
  case CLICK_ERROR_PANIC:
    return true;
  default:
    return false;
  }
}

void EnsureAbi(Napi::Env env) {
  AddonData* data = Data(env);
  if (data->abi_checked)
    return;
  ClickAbiVersion version{};
  ClickAbiLayout layout{};
  ClickGraphAbiLayout graph_layout{};
  Check(env, click_abi_version(&version), "click_abi_version");
  Check(env, click_abi_layout(&layout), "click_abi_layout");
  Check(env, click_graph_abi_layout(&graph_layout), "click_graph_abi_layout");
  const bool version_ok = version.abi_major == CLICK_ABI_MAJOR &&
                          version.abi_minor == CLICK_ABI_MINOR &&
                          version.snapshot_major == CLICK_SNAPSHOT_MAJOR &&
                          version.snapshot_minor == CLICK_SNAPSHOT_MINOR &&
                          (version.feature_flags & kRequiredFeatures) == kRequiredFeatures;
  const bool layout_ok =
      layout.struct_size == sizeof(ClickAbiLayout) &&
      layout.struct_align == alignof(ClickAbiLayout) && layout.result_size == sizeof(ClickResult) &&
      layout.result_align == alignof(ClickResult) &&
      layout.abi_version_size == sizeof(ClickAbiVersion) &&
      layout.abi_version_align == alignof(ClickAbiVersion) &&
      layout.abi_version_abi_major_offset == offsetof(ClickAbiVersion, abi_major) &&
      layout.abi_version_abi_minor_offset == offsetof(ClickAbiVersion, abi_minor) &&
      layout.abi_version_snapshot_major_offset == offsetof(ClickAbiVersion, snapshot_major) &&
      layout.abi_version_snapshot_minor_offset == offsetof(ClickAbiVersion, snapshot_minor) &&
      layout.abi_version_feature_flags_offset == offsetof(ClickAbiVersion, feature_flags) &&
      layout.bytes_view_size == sizeof(ClickBytesView) &&
      layout.bytes_view_align == alignof(ClickBytesView) &&
      layout.bytes_view_data_offset == offsetof(ClickBytesView, data) &&
      layout.bytes_view_len_offset == offsetof(ClickBytesView, len) &&
      layout.str_view_size == sizeof(ClickStr) && layout.str_view_align == alignof(ClickStr) &&
      layout.str_view_data_offset == offsetof(ClickStr, data) &&
      layout.str_view_len_offset == offsetof(ClickStr, len) &&
      layout.buffer_size == sizeof(ClickBuffer) && layout.buffer_align == alignof(ClickBuffer) &&
      layout.buffer_data_offset == offsetof(ClickBuffer, data) &&
      layout.buffer_len_offset == offsetof(ClickBuffer, len) &&
      layout.value_input_size == sizeof(ClickValueInput) &&
      layout.value_input_align == alignof(ClickValueInput) &&
      layout.value_input_tag_offset == offsetof(ClickValueInput, tag) &&
      layout.value_input_reserved_offset == offsetof(ClickValueInput, reserved) &&
      layout.value_input_integer_offset == offsetof(ClickValueInput, integer) &&
      layout.value_input_bytes_offset == offsetof(ClickValueInput, bytes) &&
      layout.bool_option_input_size == sizeof(ClickBoolOptionInput) &&
      layout.bool_option_input_align == alignof(ClickBoolOptionInput) &&
      layout.bool_option_input_name_offset == offsetof(ClickBoolOptionInput, name) &&
      layout.bool_option_input_help_offset == offsetof(ClickBoolOptionInput, help) &&
      layout.bool_option_input_required_offset == offsetof(ClickBoolOptionInput, required) &&
      layout.bool_option_input_reserved_offset == offsetof(ClickBoolOptionInput, reserved) &&
      layout.string_argument_input_size == sizeof(ClickStringArgumentInput) &&
      layout.string_argument_input_align == alignof(ClickStringArgumentInput) &&
      layout.string_argument_input_name_offset == offsetof(ClickStringArgumentInput, name) &&
      layout.string_argument_input_help_offset == offsetof(ClickStringArgumentInput, help) &&
      layout.string_argument_input_required_offset ==
          offsetof(ClickStringArgumentInput, required) &&
      layout.string_argument_input_reserved_offset ==
          offsetof(ClickStringArgumentInput, reserved) &&
      layout.environment_input_size == sizeof(ClickEnvironmentInput) &&
      layout.environment_input_align == alignof(ClickEnvironmentInput) &&
      layout.environment_input_key_offset == offsetof(ClickEnvironmentInput, key) &&
      layout.environment_input_value_offset == offsetof(ClickEnvironmentInput, value) &&
      layout.invocation_input_size == sizeof(ClickInvocationInput) &&
      layout.invocation_input_align == alignof(ClickInvocationInput) &&
      layout.invocation_input_program_name_offset == offsetof(ClickInvocationInput, program_name) &&
      layout.invocation_input_argv_offset == offsetof(ClickInvocationInput, argv) &&
      layout.invocation_input_argv_len_offset == offsetof(ClickInvocationInput, argv_len) &&
      layout.invocation_input_environment_offset == offsetof(ClickInvocationInput, environment) &&
      layout.invocation_input_environment_len_offset ==
          offsetof(ClickInvocationInput, environment_len) &&
      layout.invocation_input_logical_cwd_offset == offsetof(ClickInvocationInput, logical_cwd) &&
      layout.invocation_input_path_flavor_offset == offsetof(ClickInvocationInput, path_flavor) &&
      layout.invocation_input_reserved_offset == offsetof(ClickInvocationInput, reserved) &&
      layout.invocation_input_output_events_offset ==
          offsetof(ClickInvocationInput, output_events) &&
      layout.invocation_input_output_bytes_offset == offsetof(ClickInvocationInput, output_bytes) &&
      layout.output_event_size == sizeof(ClickOutputEvent) &&
      layout.output_event_align == alignof(ClickOutputEvent) &&
      layout.output_event_sequence_offset == offsetof(ClickOutputEvent, sequence) &&
      layout.output_event_stream_offset == offsetof(ClickOutputEvent, stream) &&
      layout.output_event_origin_offset == offsetof(ClickOutputEvent, origin) &&
      layout.output_event_flush_after_offset == offsetof(ClickOutputEvent, flush_after) &&
      layout.output_event_reserved_offset == offsetof(ClickOutputEvent, reserved) &&
      layout.output_event_delivered_prefix_bytes_offset ==
          offsetof(ClickOutputEvent, delivered_prefix_bytes) &&
      layout.output_event_bytes_offset == offsetof(ClickOutputEvent, bytes) &&
      layout.callback_context_size == sizeof(ClickCallbackContext) &&
      layout.callback_context_align == alignof(ClickCallbackContext) &&
      layout.callback_context_adapter_id_offset == offsetof(ClickCallbackContext, adapter_id) &&
      layout.callback_context_generation_offset == offsetof(ClickCallbackContext, generation) &&
      layout.callback_context_context_id_offset == offsetof(ClickCallbackContext, context_id) &&
      layout.callback_context_reserved_offset == offsetof(ClickCallbackContext, reserved) &&
      layout.command_callback_descriptor_size == sizeof(ClickCommandCallbackDescriptor) &&
      layout.command_callback_descriptor_align == alignof(ClickCommandCallbackDescriptor) &&
      layout.command_callback_descriptor_struct_size_offset ==
          offsetof(ClickCommandCallbackDescriptor, struct_size) &&
      layout.command_callback_descriptor_flags_offset ==
          offsetof(ClickCommandCallbackDescriptor, flags) &&
      layout.command_callback_descriptor_userdata_offset ==
          offsetof(ClickCommandCallbackDescriptor, userdata) &&
      layout.command_callback_descriptor_invoke_offset ==
          offsetof(ClickCommandCallbackDescriptor, invoke) &&
      layout.command_callback_descriptor_drop_offset ==
          offsetof(ClickCommandCallbackDescriptor, drop) &&
      layout.command_callback_descriptor_reserved_offset ==
          offsetof(ClickCommandCallbackDescriptor, reserved);
  const bool graph_layout_ok =
      graph_layout.struct_size == sizeof(ClickGraphAbiLayout) &&
      graph_layout.struct_align == alignof(ClickGraphAbiLayout) &&
      graph_layout.command_config_size == sizeof(ClickCommandConfigInput) &&
      graph_layout.command_config_align == alignof(ClickCommandConfigInput) &&
      graph_layout.command_config_present_offset == offsetof(ClickCommandConfigInput, present) &&
      graph_layout.command_config_flags_offset == offsetof(ClickCommandConfigInput, flags) &&
      graph_layout.command_config_help_offset == offsetof(ClickCommandConfigInput, help) &&
      graph_layout.command_config_epilog_offset == offsetof(ClickCommandConfigInput, epilog) &&
      graph_layout.command_config_short_help_offset ==
          offsetof(ClickCommandConfigInput, short_help) &&
      graph_layout.command_config_options_metavar_offset ==
          offsetof(ClickCommandConfigInput, options_metavar) &&
      graph_layout.command_config_deprecated_offset ==
          offsetof(ClickCommandConfigInput, deprecated) &&
      graph_layout.command_config_reserved_offset ==
          offsetof(ClickCommandConfigInput, reserved) &&
      graph_layout.group_config_size == sizeof(ClickGroupConfigInput) &&
      graph_layout.group_config_align == alignof(ClickGroupConfigInput) &&
      graph_layout.group_config_present_offset == offsetof(ClickGroupConfigInput, present) &&
      graph_layout.group_config_flags_offset == offsetof(ClickGroupConfigInput, flags) &&
      graph_layout.group_config_help_offset == offsetof(ClickGroupConfigInput, help) &&
      graph_layout.group_config_epilog_offset == offsetof(ClickGroupConfigInput, epilog) &&
      graph_layout.group_config_short_help_offset == offsetof(ClickGroupConfigInput, short_help) &&
      graph_layout.group_config_deprecated_offset == offsetof(ClickGroupConfigInput, deprecated) &&
      graph_layout.group_config_subcommand_metavar_offset ==
          offsetof(ClickGroupConfigInput, subcommand_metavar) &&
      graph_layout.group_config_reserved_offset == offsetof(ClickGroupConfigInput, reserved) &&
      graph_layout.registration_input_size == sizeof(ClickCommandRegistrationInput) &&
      graph_layout.registration_input_align == alignof(ClickCommandRegistrationInput) &&
      graph_layout.registration_input_name_offset ==
          offsetof(ClickCommandRegistrationInput, name) &&
      graph_layout.registration_input_aliases_offset ==
          offsetof(ClickCommandRegistrationInput, aliases) &&
      graph_layout.registration_input_aliases_len_offset ==
          offsetof(ClickCommandRegistrationInput, aliases_len) &&
      graph_layout.registration_input_reserved_offset ==
          offsetof(ClickCommandRegistrationInput, reserved);
  if (!version_ok || !layout_ok || !graph_layout_ok)
    ThrowClick(env, kAbiMismatch, "Click ABI validation");
  data->abi_checked = true;
}

ClickStr Str(const std::string& value) {
  return ClickStr{reinterpret_cast<const std::uint8_t*>(value.data()), value.size()};
}

class BufferGuard {
public:
  BufferGuard() = default;
  BufferGuard(const BufferGuard&) = delete;
  BufferGuard& operator=(const BufferGuard&) = delete;
  ~BufferGuard() { click_buffer_free(&buffer_); }
  ClickBuffer* output() { return &buffer_; }
  void Validate(Napi::Env env) {
    if (buffer_.data == nullptr && buffer_.len != 0) {
      buffer_ = ClickBuffer{nullptr, 0};
      ThrowClick(env, kAbiMismatch, "native buffer ownership receipt");
    }
    if (buffer_.len > std::numeric_limits<std::size_t>::max()) {
      throw Napi::RangeError::New(env, "native buffer exceeds Node address space");
    }
  }
  Napi::Buffer<std::uint8_t> Copy(Napi::Env env) {
    Validate(env);
    return Napi::Buffer<std::uint8_t>::Copy(env, buffer_.data,
                                            static_cast<std::size_t>(buffer_.len));
  }

private:
  ClickBuffer buffer_{nullptr, 0};
};

class EventGuard {
public:
  EventGuard() = default;
  EventGuard(const EventGuard&) = delete;
  EventGuard& operator=(const EventGuard&) = delete;
  ~EventGuard() { click_output_event_destroy(&event_); }
  ClickOutputEvent* output() { return &event_; }
  const ClickOutputEvent& value(Napi::Env env, std::optional<std::uint64_t> expected_sequence =
                                                   std::nullopt) {
    if (event_.bytes.data == nullptr && event_.bytes.len != 0) {
      event_.bytes = ClickBuffer{nullptr, 0};
      ThrowClick(env, kAbiMismatch, "native output event ownership receipt");
    }
    const bool valid_stream =
        event_.stream == CLICK_OUTPUT_STDOUT || event_.stream == CLICK_OUTPUT_STDERR;
    const bool valid_origin = event_.origin >= CLICK_OUTPUT_ORIGIN_CLICK &&
                              event_.origin <= CLICK_OUTPUT_ORIGIN_EXTERNAL_RENDERER;
    bool reserved_zero = true;
    for (std::uint8_t byte : event_.reserved)
      reserved_zero = reserved_zero && byte == 0;
    if (!valid_stream || !valid_origin || event_.flush_after > 1 || !reserved_zero ||
        event_.delivered_prefix_bytes > event_.bytes.len ||
        (expected_sequence.has_value() && event_.sequence != *expected_sequence))
      ThrowClick(env, kAbiMismatch, "native output event receipt");
    return event_;
  }

private:
  ClickOutputEvent event_{};
};

struct CallbackData {
  std::shared_ptr<std::atomic<std::uint64_t>> callback_drops;
  napi_ref promise_then{nullptr};
  napi_env env;
  std::thread::id thread;
  napi_ref function{nullptr};
  napi_ref pending_exception{nullptr};
  std::atomic<bool> native_dropped{false};
  bool native_accepted{false};
  bool active{false};

  ~CallbackData() {
    if (thread != std::this_thread::get_id() ||
        (native_accepted && !native_dropped.load(std::memory_order_acquire)))
      std::terminate();
    if (function != nullptr)
      napi_delete_reference(env, function);
    if (pending_exception != nullptr)
      napi_delete_reference(env, pending_exception);
    if (promise_then != nullptr)
      napi_delete_reference(env, promise_then);
  }
};

struct CallbackScope {
  ClickCallbackContext context;
  std::atomic<std::uint32_t> references{1};
  bool exited{false};
  bool active{true};
};

void ReleaseScope(void* raw_scope) noexcept {
  auto* scope = static_cast<CallbackScope*>(raw_scope);
  if (scope != nullptr && scope->references.fetch_sub(1, std::memory_order_acq_rel) == 1)
    delete scope;
}

thread_local CallbackScope* g_scope = nullptr;

void RecordPendingException(CallbackData* data, napi_value value) noexcept {
  if (data->pending_exception == nullptr) {
    napi_create_reference(data->env, value, 1, &data->pending_exception);
  }
}

void RecordMessage(CallbackData* data, const char* message) noexcept {
  napi_value message_value = nullptr;
  napi_value value = nullptr;
  if (napi_create_string_utf8(data->env, message, NAPI_AUTO_LENGTH, &message_value) == napi_ok &&
      napi_create_error(data->env, nullptr, message_value, &value) == napi_ok)
    RecordPendingException(data, value);
}

bool BytesFromValue(napi_env env, napi_value value, const std::uint8_t** data,
                    std::size_t* length) noexcept {
  bool is_buffer = false;
  if (napi_is_buffer(env, value, &is_buffer) != napi_ok || !is_buffer)
    return false;
  void* raw = nullptr;
  return napi_get_buffer_info(env, value, &raw, length) == napi_ok &&
         ((*data = static_cast<const std::uint8_t*>(raw)), true);
}

void ConsumePromiseRejection(CallbackData* data, napi_value promise) noexcept {
  napi_value then_function = nullptr;
  napi_value ignore = nullptr;
  napi_value undefined = nullptr;
  napi_value chained = nullptr;
  if (napi_get_reference_value(data->env, data->promise_then, &then_function) != napi_ok ||
      napi_get_undefined(data->env, &undefined) != napi_ok ||
      napi_create_function(
          data->env, "ignoreClickCallbackRejection", NAPI_AUTO_LENGTH,
          [](napi_env env, napi_callback_info) -> napi_value {
            napi_value undefined = nullptr;
            napi_get_undefined(env, &undefined);
            return undefined;
          },
          nullptr, &ignore) != napi_ok ||
      ([&]() {
        napi_value arguments[]{undefined, ignore};
        return napi_call_function(data->env, promise, then_function, 2, arguments, &chained);
      })() != napi_ok) {
    napi_value ignored_exception = nullptr;
    napi_get_and_clear_last_exception(data->env, &ignored_exception);
  }
}

ClickCallbackStatus CommandCallback(void* raw, ClickCallbackContext context) noexcept {
  auto* data = static_cast<CallbackData*>(raw);
  if (data == nullptr || data->env == nullptr || data->thread != std::this_thread::get_id() ||
      data->active || g_scope != nullptr)
    return CLICK_CALLBACK_ERROR;
  data->active = true;
  auto* scope = new (std::nothrow) CallbackScope{context, 1, false, true};
  if (scope == nullptr) {
    data->active = false;
    return CLICK_CALLBACK_ERROR;
  }
  g_scope = scope;
  napi_value function = nullptr;
  napi_value global = nullptr;
  napi_value callback_context = nullptr;
  napi_value result = nullptr;
  bool scope_finalizer_attached = false;
  napi_status status = napi_get_reference_value(data->env, data->function, &function);
  if (status == napi_ok)
    status = napi_get_global(data->env, &global);
  if (status == napi_ok)
    status = napi_create_object(data->env, &callback_context);
  if (status == napi_ok) {
    status = napi_add_finalizer(
        data->env, callback_context, scope,
        [](napi_env, void* raw_scope, void*) { ReleaseScope(raw_scope); }, nullptr, nullptr);
    scope_finalizer_attached = status == napi_ok;
  }
  if (status == napi_ok) {
    auto define = [&](const char* name, napi_callback callback) {
      napi_value fn = nullptr;
      if (napi_create_function(data->env, name, NAPI_AUTO_LENGTH, callback, scope, &fn) !=
          napi_ok) {
        status = napi_generic_failure;
        return;
      }
      scope->references.fetch_add(1, std::memory_order_relaxed);
      if (napi_add_finalizer(
              data->env, fn, scope,
              [](napi_env, void* raw_scope, void*) { ReleaseScope(raw_scope); }, nullptr,
              nullptr) != napi_ok) {
        ReleaseScope(scope);
        status = napi_generic_failure;
        return;
      }
      if (napi_set_named_property(data->env, callback_context, name, fn) != napi_ok)
        status = napi_generic_failure;
    };
    define("stdout", [](napi_env env, napi_callback_info info) -> napi_value {
      void* raw_scope = nullptr;
      size_t argc = 1;
      napi_value argv[1]{};
      napi_get_cb_info(env, info, &argc, argv, nullptr, &raw_scope);
      auto* current = static_cast<CallbackScope*>(raw_scope);
      if (current == nullptr || !current->active || g_scope != current) {
        napi_throw_error(env, nullptr, "callback context is outside its synchronous scope");
        return nullptr;
      }
      const std::uint8_t* bytes = nullptr;
      std::size_t len = 0;
      napi_value text = argc == 1 ? argv[0] : nullptr;
      napi_valuetype type = napi_undefined;
      if (text == nullptr || napi_typeof(env, text, &type) != napi_ok || type != napi_string) {
        napi_throw_type_error(env, nullptr, "stdout expects a string");
        return nullptr;
      }
      napi_get_value_string_utf8(env, text, nullptr, 0, &len);
      std::string storage;
      try {
        storage.resize(len + 1, '\0');
      } catch (...) {
        napi_throw_error(env, nullptr, "callback stdout allocation failed");
        return nullptr;
      }
      napi_get_value_string_utf8(env, text, storage.data(), storage.size(), &len);
      bytes = reinterpret_cast<const std::uint8_t*>(storage.data());
      ClickResult code =
          click_callback_output_write(current->context, CLICK_OUTPUT_STDOUT, {bytes, len});
      if (code != CLICK_OK) {
        napi_throw_error(env, nullptr, "callback stdout write failed");
        return nullptr;
      }
      napi_value undefined = nullptr;
      napi_get_undefined(env, &undefined);
      return undefined;
    });
    define("stderr", [](napi_env env, napi_callback_info info) -> napi_value {
      void* raw_scope = nullptr;
      size_t argc = 1;
      napi_value argv[1]{};
      napi_get_cb_info(env, info, &argc, argv, nullptr, &raw_scope);
      auto* current = static_cast<CallbackScope*>(raw_scope);
      if (current == nullptr || !current->active || g_scope != current) {
        napi_throw_error(env, nullptr, "callback context is outside its synchronous scope");
        return nullptr;
      }
      napi_valuetype type = napi_undefined;
      if (argc != 1 || napi_typeof(env, argv[0], &type) != napi_ok || type != napi_string) {
        napi_throw_type_error(env, nullptr, "stderr expects a string");
        return nullptr;
      }
      std::size_t len = 0;
      napi_get_value_string_utf8(env, argv[0], nullptr, 0, &len);
      std::string storage;
      try {
        storage.resize(len + 1, '\0');
      } catch (...) {
        napi_throw_error(env, nullptr, "callback stderr allocation failed");
        return nullptr;
      }
      napi_get_value_string_utf8(env, argv[0], storage.data(), storage.size(), &len);
      ClickResult code =
          click_callback_output_write(current->context, CLICK_OUTPUT_STDERR,
                                      {reinterpret_cast<const std::uint8_t*>(storage.data()), len});
      if (code != CLICK_OK) {
        napi_throw_error(env, nullptr, "callback stderr write failed");
        return nullptr;
      }
      napi_value undefined = nullptr;
      napi_get_undefined(env, &undefined);
      return undefined;
    });
    define("exit", [](napi_env env, napi_callback_info info) -> napi_value {
      void* raw_scope = nullptr;
      size_t argc = 1;
      napi_value argv[1]{};
      napi_get_cb_info(env, info, &argc, argv, nullptr, &raw_scope);
      auto* current = static_cast<CallbackScope*>(raw_scope);
      if (current == nullptr || !current->active || g_scope != current) {
        napi_throw_error(env, nullptr, "callback context is outside its synchronous scope");
        return nullptr;
      }
      double input_code = 0;
      if (argc != 1 || napi_get_value_double(env, argv[0], &input_code) != napi_ok ||
          !std::isfinite(input_code) || std::trunc(input_code) != input_code || input_code < 0 ||
          input_code > 255) {
        napi_throw_range_error(env, nullptr, "exit expects an integer from 0 through 255");
        return nullptr;
      }
      const auto code = static_cast<std::int32_t>(input_code);
      ClickResult result = click_callback_exit(current->context, code);
      if (result != CLICK_OK) {
        napi_throw_error(env, nullptr, "callback exit failed");
        return nullptr;
      }
      current->exited = true;
      napi_value undefined = nullptr;
      napi_get_undefined(env, &undefined);
      return undefined;
    });
    auto set_id = [&](const char* name, std::uint64_t value) {
      napi_value id = nullptr;
      if (napi_create_bigint_uint64(data->env, value, &id) != napi_ok ||
          napi_set_named_property(data->env, callback_context, name, id) != napi_ok)
        status = napi_generic_failure;
    };
    set_id("adapterId", context.adapter_id);
    set_id("generation", context.generation);
    set_id("contextId", context.context_id);
  }
  if (status == napi_ok)
    status = napi_call_function(data->env, global, function, 1, &callback_context, &result);
  bool promise = false;
  if (status == napi_ok)
    status = napi_is_promise(data->env, result, &promise);
  ClickResult publish = CLICK_OK;
  if (status == napi_ok && promise) {
    ConsumePromiseRejection(data, result);
    RecordMessage(data, "command callback must return synchronously");
    publish = CLICK_ERROR_CALLBACK;
  } else if (status == napi_ok && !scope->exited) {
    napi_valuetype type = napi_undefined;
    status = napi_typeof(data->env, result, &type);
    ClickValueInput value{CLICK_VALUE_NULL, 0, 0, {nullptr, 0}};
    std::string string_storage;
    if (status == napi_ok && (type == napi_null || type == napi_undefined)) {
    } else if (status == napi_ok && type == napi_boolean) {
      bool boolean = false;
      status = napi_get_value_bool(data->env, result, &boolean);
      value.tag = CLICK_VALUE_BOOL;
      value.integer = boolean ? 1 : 0;
    } else if (status == napi_ok && type == napi_bigint) {
      bool lossless = false;
      status = napi_get_value_bigint_int64(data->env, result, &value.integer, &lossless);
      value.tag = CLICK_VALUE_I64;
      if (!lossless) {
        RecordMessage(data, "callback BigInt is outside i64 range");
        publish = CLICK_ERROR_CALLBACK;
      }
    } else if (status == napi_ok && type == napi_number) {
      double number = 0;
      status = napi_get_value_double(data->env, result, &number);
      if (status == napi_ok && (!std::isfinite(number) || number < -9007199254740991.0 ||
                                number > 9007199254740991.0 || std::trunc(number) != number)) {
        RecordMessage(data, "callback Number must be a safe integer");
        publish = CLICK_ERROR_CALLBACK;
      } else if (status == napi_ok) {
        value.tag = CLICK_VALUE_I64;
        value.integer = static_cast<std::int64_t>(number);
      }
    } else if (status == napi_ok && type == napi_string) {
      std::size_t len = 0;
      status = napi_get_value_string_utf8(data->env, result, nullptr, 0, &len);
      try {
        string_storage.resize(len + 1);
      } catch (...) {
        RecordMessage(data, "command callback string allocation failed");
        publish = CLICK_ERROR_CALLBACK;
      }
      if (status == napi_ok && publish == CLICK_OK)
        status = napi_get_value_string_utf8(data->env, result, string_storage.data(),
                                            string_storage.size(), &len);
      if (publish == CLICK_OK) {
        value.tag = CLICK_VALUE_STRING;
        value.bytes = {reinterpret_cast<const std::uint8_t*>(string_storage.data()), len};
      }
    } else if (status == napi_ok) {
      RecordMessage(data, "unsupported command callback return value");
      publish = CLICK_ERROR_CALLBACK;
    }
    if (status == napi_ok && publish == CLICK_OK)
      publish = click_callback_value_set(context, value);
    if (status == napi_ok && publish != CLICK_OK && data->pending_exception == nullptr)
      RecordMessage(data, "command callback return value was rejected by the Click ABI");
  }
  if (status != napi_ok) {
    napi_value exception = nullptr;
    if (napi_get_and_clear_last_exception(data->env, &exception) == napi_ok && exception != nullptr)
      RecordPendingException(data, exception);
    else
      RecordMessage(data, "command callback failed");
  }
  const bool controlled = scope->exited;
  scope->active = false;
  g_scope = nullptr;
  data->active = false;
  if (!scope_finalizer_attached)
    ReleaseScope(scope);
  return status == napi_ok && publish == CLICK_OK
             ? (controlled ? CLICK_CALLBACK_CONTROL : CLICK_CALLBACK_OK)
             : CLICK_CALLBACK_ERROR;
}

void CallbackDrop(void* raw) noexcept {
  auto* data = static_cast<CallbackData*>(raw);
  if (data != nullptr) {
    data->native_dropped.store(true, std::memory_order_release);
    data->callback_drops->fetch_add(1, std::memory_order_relaxed);
  }
}

enum class OwnerKind { CommandBuilder, GroupBuilder, Command, Result, Value, Adapter };

struct NativeOwner {
  OwnerKind kind;
  void* pointer;
  std::vector<std::shared_ptr<CallbackData>> callbacks;
  NativeOwner* deferred_next{nullptr};
};

void FreeOwner(NativeOwner* owner) noexcept {
  if (owner == nullptr || owner->pointer == nullptr)
    return;
  switch (owner->kind) {
  case OwnerKind::CommandBuilder: {
    auto* p = static_cast<ClickCommandBuilder*>(owner->pointer);
    click_command_builder_destroy(&p);
    break;
  }
  case OwnerKind::GroupBuilder: {
    auto* p = static_cast<ClickGroupBuilder*>(owner->pointer);
    click_group_builder_destroy(&p);
    break;
  }
  case OwnerKind::Command: {
    auto* p = static_cast<ClickCommandHandle*>(owner->pointer);
    click_command_destroy(&p);
    break;
  }
  case OwnerKind::Result: {
    auto* p = static_cast<ClickInvocationResultHandle*>(owner->pointer);
    click_invocation_result_destroy(&p);
    break;
  }
  case OwnerKind::Value: {
    auto* p = static_cast<ClickValueHandle*>(owner->pointer);
    click_value_destroy(&p);
    break;
  }
  case OwnerKind::Adapter: {
    auto* p = static_cast<ClickCallbackAdapterHandle*>(owner->pointer);
    click_callback_adapter_destroy(&p);
    break;
  }
  }
  owner->pointer = nullptr;
  owner->callbacks.clear();
}

void DrainDeferred(AddonData* data) noexcept {
  NativeOwner* owner = data->deferred;
  data->deferred = nullptr;
  while (owner != nullptr) {
    NativeOwner* next = owner->deferred_next;
    FreeOwner(owner);
    delete owner;
    ++data->drained_finalizers;
    owner = next;
  }
}

void FinalizeOwner(Napi::Env env, NativeOwner* owner) {
  AddonData* data = env.GetInstanceData<AddonData>();
  if (data != nullptr && data->thread != std::this_thread::get_id())
    std::terminate();
  if (data != nullptr && data->owners.erase(owner) != 1)
    std::terminate();
  if (data != nullptr && g_scope != nullptr && g_scope->active) {
    owner->deferred_next = data->deferred;
    data->deferred = owner;
    ++data->deferred_finalizers;
    return;
  }
  FreeOwner(owner);
  delete owner;
}

void CleanupEnvironment(void* raw) noexcept {
  auto* data = static_cast<AddonData*>(raw);
  if (data == nullptr || data->thread != std::this_thread::get_id())
    std::terminate();
  for (NativeOwner* owner : data->owners)
    FreeOwner(owner);
  NativeOwner* owner = data->deferred;
  data->deferred = nullptr;
  while (owner != nullptr) {
    NativeOwner* next = owner->deferred_next;
    FreeOwner(owner);
    delete owner;
    owner = next;
  }
  owner = data->test_prepared;
  data->test_prepared = nullptr;
  while (owner != nullptr) {
    NativeOwner* next = owner->deferred_next;
    FreeOwner(owner);
    data->owners.erase(owner);
    delete owner;
    owner = next;
  }
  data->click_error.Reset();
  data->promise_then.Reset();
}

NativeOwner* OwnerArg(const Napi::CallbackInfo& info, std::size_t index, OwnerKind kind,
                      const char* operation) {
  if (info.Length() <= index || !info[index].IsExternal())
    throw Napi::TypeError::New(info.Env(), std::string(operation) + ": invalid native owner");
  auto* owner = info[index].As<Napi::External<NativeOwner>>().Data();
  AddonData* data = Data(info.Env());
  if (owner == nullptr || data->owners.find(owner) == data->owners.end())
    throw Napi::TypeError::New(info.Env(), std::string(operation) + ": foreign native owner");
  if (owner->kind != kind || owner->pointer == nullptr)
    throw Napi::Error::New(info.Env(),
                           std::string(operation) + ": owner is closed or wrong family");
  return owner;
}

NativeOwner* AnyOwnerArg(const Napi::CallbackInfo& info, std::size_t index,
                         const char* operation) {
  if (info.Length() <= index || !info[index].IsExternal())
    throw Napi::TypeError::New(info.Env(), std::string(operation) + ": invalid native owner");
  auto* owner = info[index].As<Napi::External<NativeOwner>>().Data();
  AddonData* data = Data(info.Env());
  if (owner == nullptr || data->owners.find(owner) == data->owners.end())
    throw Napi::TypeError::New(info.Env(), std::string(operation) + ": foreign native owner");
  return owner;
}

Napi::External<NativeOwner> Publish(Napi::Env env, OwnerKind kind, void* pointer,
                                    std::vector<std::shared_ptr<CallbackData>> callbacks = {}) {
  NativeOwner pending{kind, pointer, {}, nullptr};
  std::unique_ptr<NativeOwner> owner;
  try {
    owner =
        std::make_unique<NativeOwner>(NativeOwner{kind, pointer, std::move(callbacks), nullptr});
    pending.pointer = nullptr;
    AddonData* data = Data(env);
    data->owners.insert(owner.get());
    auto external = Napi::External<NativeOwner>::New(env, owner.get(), FinalizeOwner);
    owner.release();
    return external;
  } catch (...) {
    if (owner != nullptr) {
      Data(env)->owners.erase(owner.get());
      FreeOwner(owner.get());
    } else
      FreeOwner(&pending);
    throw;
  }
}

std::string StringArg(const Napi::Value& value, const char* operation) {
  if (!value.IsString())
    throw Napi::TypeError::New(value.Env(), std::string(operation) + ": expected string");
  return value.As<Napi::String>().Utf8Value();
}

ClickStr TextPatch(const Napi::Object& patch, const char* key, std::uint64_t bit,
                   std::uint64_t& present, std::optional<std::string>& storage,
                   bool nullable) {
  if (!patch.HasOwnProperty(key))
    return ClickStr{nullptr, 0};
  present |= bit;
  Napi::Value value = patch.Get(key);
  if (value.IsNull()) {
    if (!nullable)
      throw Napi::TypeError::New(patch.Env(), std::string(key) + " cannot be null");
    return ClickStr{nullptr, 0};
  }
  storage = StringArg(value, key);
  return Str(*storage);
}

void BoolPatch(const Napi::Object& patch, const char* key, std::uint64_t bit,
               std::uint64_t& present, std::uint64_t& flags) {
  if (!patch.HasOwnProperty(key))
    return;
  Napi::Value value = patch.Get(key);
  if (!value.IsBoolean())
    throw Napi::TypeError::New(patch.Env(), std::string(key) + " must be a boolean");
  present |= bit;
  if (value.As<Napi::Boolean>().Value())
    flags |= bit;
}

Napi::Value Close(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  if (g_scope != nullptr && g_scope->active)
    throw Napi::Error::New(info.Env(), "close is not allowed inside an active command callback");
  FreeOwner(AnyOwnerArg(info, 0, "close"));
  return info.Env().Undefined();
}

Napi::Value CommandBuilderNew(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  std::string name = StringArg(info[0], "commandBuilderNew");
  ClickCommandBuilder* out = nullptr;
  const ClickResult result = click_command_builder_new(Str(name), &out);
  if (result != CLICK_OK || out == nullptr) {
    if (out != nullptr)
      click_command_builder_destroy(&out);
    if (result != CLICK_OK)
      Check(info.Env(), result, "click_command_builder_new");
    ThrowClick(info.Env(), kAbiMismatch, "click_command_builder_new ownership receipt");
  }
  return Publish(info.Env(), OwnerKind::CommandBuilder, out);
}

Napi::Value GroupBuilderNew(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  std::string name = StringArg(info[0], "groupBuilderNew");
  ClickGroupBuilder* out = nullptr;
  const ClickResult result = click_group_builder_new(Str(name), &out);
  if (result != CLICK_OK || out == nullptr) {
    if (out != nullptr)
      click_group_builder_destroy(&out);
    if (result != CLICK_OK)
      Check(info.Env(), result, "click_group_builder_new");
    ThrowClick(info.Env(), kAbiMismatch, "click_group_builder_new ownership receipt");
  }
  return Publish(info.Env(), OwnerKind::GroupBuilder, out);
}

Napi::Value SetHelp(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = AnyOwnerArg(info, 0, "setHelp");
  std::string help = StringArg(info[1], "setHelp");
  if (owner == nullptr || owner->pointer == nullptr)
    throw Napi::Error::New(info.Env(), "setHelp: closed owner");
  ClickResult result =
      owner->kind == OwnerKind::CommandBuilder
          ? click_command_builder_set_help(static_cast<ClickCommandBuilder*>(owner->pointer),
                                           Str(help))
      : owner->kind == OwnerKind::GroupBuilder
          ? click_group_builder_set_help(static_cast<ClickGroupBuilder*>(owner->pointer), Str(help))
          : CLICK_ERROR_INVALID_STATE;
  Check(info.Env(), result, "setHelp");
  return info[0];
}

Napi::Value ConfigureCommand(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::CommandBuilder, "configureCommand");
  if (info.Length() != 2 || !info[1].IsObject() || info[1].IsArray())
    throw Napi::TypeError::New(info.Env(), "configureCommand: expected configuration object");
  Napi::Object patch = info[1].As<Napi::Object>();
  ClickCommandConfigInput input{};
  std::optional<std::string> help;
  std::optional<std::string> epilog;
  std::optional<std::string> short_help;
  std::optional<std::string> options_metavar;
  std::optional<std::string> deprecated;
  input.help = TextPatch(patch, "help", CLICK_COMMAND_CONFIG_HELP, input.present, help, true);
  input.epilog = TextPatch(patch, "epilog", CLICK_COMMAND_CONFIG_EPILOG, input.present, epilog,
                           true);
  input.short_help = TextPatch(patch, "shortHelp", CLICK_COMMAND_CONFIG_SHORT_HELP,
                               input.present, short_help, true);
  input.options_metavar =
      TextPatch(patch, "optionsMetavar", CLICK_COMMAND_CONFIG_OPTIONS_METAVAR, input.present,
                options_metavar, false);
  input.deprecated = TextPatch(patch, "deprecated", CLICK_COMMAND_CONFIG_DEPRECATED,
                               input.present, deprecated, true);
  BoolPatch(patch, "addHelpOption", CLICK_COMMAND_CONFIG_ADD_HELP_OPTION, input.present,
            input.flags);
  BoolPatch(patch, "noArgsIsHelp", CLICK_COMMAND_CONFIG_NO_ARGS_IS_HELP, input.present,
            input.flags);
  BoolPatch(patch, "hidden", CLICK_COMMAND_CONFIG_HIDDEN, input.present, input.flags);
  BoolPatch(patch, "allowExtraArgs", CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS, input.present,
            input.flags);
  BoolPatch(patch, "allowInterspersedArgs", CLICK_COMMAND_CONFIG_ALLOW_INTERSPERSED_ARGS,
            input.present, input.flags);
  BoolPatch(patch, "ignoreUnknownOptions", CLICK_COMMAND_CONFIG_IGNORE_UNKNOWN_OPTIONS,
            input.present, input.flags);
  Check(info.Env(), click_command_builder_configure(
                        static_cast<ClickCommandBuilder*>(owner->pointer), input),
        "click_command_builder_configure");
  return info[0];
}

Napi::Value ConfigureGroup(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::GroupBuilder, "configureGroup");
  if (info.Length() != 2 || !info[1].IsObject() || info[1].IsArray())
    throw Napi::TypeError::New(info.Env(), "configureGroup: expected configuration object");
  Napi::Object patch = info[1].As<Napi::Object>();
  ClickGroupConfigInput input{};
  std::optional<std::string> help;
  std::optional<std::string> epilog;
  std::optional<std::string> short_help;
  std::optional<std::string> deprecated;
  std::optional<std::string> subcommand_metavar;
  input.help = TextPatch(patch, "help", CLICK_GROUP_CONFIG_HELP, input.present, help, true);
  input.epilog =
      TextPatch(patch, "epilog", CLICK_GROUP_CONFIG_EPILOG, input.present, epilog, true);
  input.short_help = TextPatch(patch, "shortHelp", CLICK_GROUP_CONFIG_SHORT_HELP, input.present,
                               short_help, true);
  input.deprecated = TextPatch(patch, "deprecated", CLICK_GROUP_CONFIG_DEPRECATED,
                               input.present, deprecated, true);
  input.subcommand_metavar =
      TextPatch(patch, "subcommandMetavar", CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR,
                input.present, subcommand_metavar, true);
  BoolPatch(patch, "addHelpOption", CLICK_GROUP_CONFIG_ADD_HELP_OPTION, input.present,
            input.flags);
  BoolPatch(patch, "noArgsIsHelp", CLICK_GROUP_CONFIG_NO_ARGS_IS_HELP, input.present,
            input.flags);
  BoolPatch(patch, "hidden", CLICK_GROUP_CONFIG_HIDDEN, input.present, input.flags);
  BoolPatch(patch, "chain", CLICK_GROUP_CONFIG_CHAIN, input.present, input.flags);
  BoolPatch(patch, "invokeWithoutCommand", CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND,
            input.present, input.flags);
  BoolPatch(patch, "subcommandRequired", CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED, input.present,
            input.flags);
  Check(info.Env(),
        click_group_builder_configure(static_cast<ClickGroupBuilder*>(owner->pointer), input),
        "click_group_builder_configure");
  return info[0];
}

Napi::Value AddBoolOption(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::CommandBuilder, "addBoolOption");
  std::string name = StringArg(info[1], "addBoolOption name");
  std::string help = StringArg(info[2], "addBoolOption help");
  bool required = info[3].ToBoolean();
  ClickBoolOptionInput input{
      Str(name), Str(help), static_cast<std::uint8_t>(required), {0, 0, 0, 0, 0, 0, 0}};
  Check(info.Env(),
        click_command_builder_add_bool_option(static_cast<ClickCommandBuilder*>(owner->pointer),
                                              input),
        "click_command_builder_add_bool_option");
  return info[0];
}

Napi::Value AddStringArgument(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::CommandBuilder, "addStringArgument");
  std::string name = StringArg(info[1], "addStringArgument name");
  std::string help = StringArg(info[2], "addStringArgument help");
  bool required = info[3].ToBoolean();
  ClickStringArgumentInput input{
      Str(name), Str(help), static_cast<std::uint8_t>(required), {0, 0, 0, 0, 0, 0, 0}};
  Check(info.Env(),
        click_command_builder_add_string_argument(static_cast<ClickCommandBuilder*>(owner->pointer),
                                                  input),
        "click_command_builder_add_string_argument");
  return info[0];
}

Napi::Value CallbackAdapterNew(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  if (info.Length() != 1 || !info[0].IsFunction())
    throw Napi::TypeError::New(info.Env(), "callbackAdapterNew: expected function");
  auto data = std::make_shared<CallbackData>();
  data->callback_drops = Data(info.Env())->callback_drops;
  data->env = info.Env();
  data->thread = std::this_thread::get_id();
  napi_value promise_then = Data(info.Env())->promise_then.Value();
  if (napi_create_reference(info.Env(), promise_then, 1, &data->promise_then) != napi_ok)
    throw Napi::Error::New(info.Env(), "callbackAdapterNew: Promise.then reference failed");
  if (napi_create_reference(info.Env(), info[0], 1, &data->function) != napi_ok)
    throw Napi::Error::New(info.Env(), "callbackAdapterNew: reference allocation failed");
  ClickCommandCallbackDescriptor descriptor{
      sizeof(ClickCommandCallbackDescriptor), 0, data.get(), CommandCallback, CallbackDrop, {0, 0}};
  std::vector<std::shared_ptr<CallbackData>> callbacks;
  callbacks.push_back(data);
  ClickCallbackAdapterHandle* adapter = nullptr;
  const ClickResult result = click_callback_adapter_new(descriptor, &adapter);
  if (result != CLICK_OK || adapter == nullptr) {
    if (adapter != nullptr)
      click_callback_adapter_destroy(&adapter);
    if (result != CLICK_OK)
      Check(info.Env(), result, "click_callback_adapter_new");
    ThrowClick(info.Env(), kAbiMismatch, "click_callback_adapter_new ownership receipt");
  }
  data->native_accepted = true;
  return Publish(info.Env(), OwnerKind::Adapter, adapter, std::move(callbacks));
}

Napi::Value SetCallback(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::CommandBuilder, "setCallback");
  auto* adapter = OwnerArg(info, 1, OwnerKind::Adapter, "setCallback");
  auto callbacks = adapter->callbacks;
  Check(info.Env(),
        click_command_builder_set_callback(
            static_cast<ClickCommandBuilder*>(owner->pointer),
            static_cast<ClickCallbackAdapterHandle*>(adapter->pointer)),
        "click_command_builder_set_callback");
  owner->callbacks.swap(callbacks);
  return info[0];
}

Napi::Value AddCommand(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* group = OwnerArg(info, 0, OwnerKind::GroupBuilder, "addCommand");
  auto* command = OwnerArg(info, 1, OwnerKind::Command, "addCommand");
  auto callbacks = group->callbacks;
  callbacks.insert(callbacks.end(), command->callbacks.begin(), command->callbacks.end());
  Check(info.Env(),
        click_group_builder_add_command(static_cast<ClickGroupBuilder*>(group->pointer),
                                        static_cast<ClickCommandHandle*>(command->pointer)),
        "click_group_builder_add_command");
  group->callbacks.swap(callbacks);
  return info[0];
}

Napi::Value AddCommandRegistration(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* group = OwnerArg(info, 0, OwnerKind::GroupBuilder, "addCommandRegistration");
  auto* command = OwnerArg(info, 1, OwnerKind::Command, "addCommandRegistration");
  std::string name = StringArg(info[2], "addCommandRegistration name");
  if (info.Length() != 4 || !info[3].IsArray())
    throw Napi::TypeError::New(info.Env(), "addCommandRegistration aliases must be an array");
  Napi::Array array = info[3].As<Napi::Array>();
  std::vector<std::string> alias_storage;
  alias_storage.reserve(array.Length());
  for (std::uint32_t index = 0; index < array.Length(); ++index)
    alias_storage.push_back(StringArg(array.Get(index), "addCommandRegistration alias"));
  std::vector<ClickStr> aliases;
  aliases.reserve(alias_storage.size());
  for (const std::string& alias : alias_storage)
    aliases.push_back(Str(alias));
  ClickCommandRegistrationInput input{Str(name), aliases.empty() ? nullptr : aliases.data(),
                                      aliases.size(), {0, 0, 0, 0}};
  auto callbacks = group->callbacks;
  callbacks.insert(callbacks.end(), command->callbacks.begin(), command->callbacks.end());
  Check(info.Env(),
        click_group_builder_add_command_registration(
            static_cast<ClickGroupBuilder*>(group->pointer),
            static_cast<ClickCommandHandle*>(command->pointer), input),
        "click_group_builder_add_command_registration");
  group->callbacks.swap(callbacks);
  return info[0];
}

Napi::Value Finish(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = AnyOwnerArg(info, 0, "finish");
  if (owner == nullptr || owner->pointer == nullptr)
    throw Napi::Error::New(info.Env(), "finish: closed owner");
  ClickCommandHandle* output = nullptr;
  ClickResult result = CLICK_ERROR_INVALID_STATE;
  void* original = owner->pointer;
  if (owner->kind == OwnerKind::CommandBuilder) {
    auto* input = static_cast<ClickCommandBuilder*>(owner->pointer);
    result = click_command_builder_finish(&input, &output);
    owner->pointer = input;
  } else if (owner->kind == OwnerKind::GroupBuilder) {
    auto* input = static_cast<ClickGroupBuilder*>(owner->pointer);
    result = click_group_builder_finish(&input, &output);
    owner->pointer = input;
  }
  const bool valid_success = result == CLICK_OK && owner->pointer == nullptr && output != nullptr;
  const bool valid_retained_error =
      result != CLICK_OK && owner->pointer != nullptr && output == nullptr;
  const bool valid_consumed_error =
      result != CLICK_OK && owner->pointer == nullptr && output == nullptr;
  if (!valid_success && !valid_retained_error && !valid_consumed_error) {
    if (output != nullptr && output != owner->pointer)
      click_command_destroy(&output);
    if (owner->pointer != nullptr && owner->pointer != original) {
      if (owner->kind == OwnerKind::CommandBuilder) {
        auto* replacement = static_cast<ClickCommandBuilder*>(owner->pointer);
        click_command_builder_destroy(&replacement);
      } else {
        auto* replacement = static_cast<ClickGroupBuilder*>(owner->pointer);
        click_group_builder_destroy(&replacement);
      }
      owner->pointer = nullptr;
    }
    ThrowClick(info.Env(), kAbiMismatch, "finish ownership receipt");
  }
  if (valid_consumed_error)
    owner->callbacks.clear();
  if (valid_retained_error || valid_consumed_error)
    Check(info.Env(), result, "finish");
  auto callbacks = std::move(owner->callbacks);
  return Publish(info.Env(), OwnerKind::Command, output, std::move(callbacks));
}

Napi::Value RootId(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::Command, "rootId");
  std::uint64_t id = 0;
  Check(info.Env(), click_command_root_id(static_cast<ClickCommandHandle*>(owner->pointer), &id),
        "click_command_root_id");
  return Napi::BigInt::New(info.Env(), id);
}

Napi::Value CommandSnapshot(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::Command, "commandSnapshot");
  BufferGuard buffer;
  Check(info.Env(),
        click_command_snapshot(static_cast<ClickCommandHandle*>(owner->pointer), buffer.output()),
        "click_command_snapshot");
  return buffer.Copy(info.Env());
}

Napi::Value Invoke(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::Command, "invoke");
  Napi::Object options = info[1].As<Napi::Object>();
  std::string program = StringArg(options.Get("programName"), "invoke programName");
  std::string cwd = StringArg(options.Get("cwd"), "invoke cwd");
  Napi::Array argv_array = options.Get("argv").As<Napi::Array>();
  std::vector<std::string> argv_storage;
  std::vector<ClickStr> argv;
  argv_storage.reserve(argv_array.Length());
  argv.reserve(argv_array.Length());
  for (std::uint32_t i = 0; i < argv_array.Length(); ++i)
    argv_storage.push_back(StringArg(argv_array.Get(i), "invoke argv"));
  for (const auto& item : argv_storage)
    argv.push_back(Str(item));
  Napi::Object env_object = options.Get("env").As<Napi::Object>();
  Napi::Array keys = env_object.GetPropertyNames();
  std::vector<std::string> env_storage;
  std::vector<ClickEnvironmentInput> environment;
  env_storage.reserve(keys.Length() * 2);
  environment.reserve(keys.Length());
  for (std::uint32_t i = 0; i < keys.Length(); ++i) {
    std::string key = StringArg(keys.Get(i), "invoke env key");
    std::string value = StringArg(env_object.Get(key), "invoke env value");
    env_storage.push_back(std::move(key));
    env_storage.push_back(std::move(value));
  }
  for (std::size_t i = 0; i < env_storage.size(); i += 2)
    environment.push_back({Str(env_storage[i]), Str(env_storage[i + 1])});
  const std::uint32_t path_flavor = options.Get("pathFlavor").ToNumber().Uint32Value();
  bool events_lossless = false;
  bool bytes_lossless = false;
  const std::uint64_t max_events =
      options.Get("maxEvents").As<Napi::BigInt>().Uint64Value(&events_lossless);
  const std::uint64_t max_bytes =
      options.Get("maxBytes").As<Napi::BigInt>().Uint64Value(&bytes_lossless);
  if (!events_lossless || !bytes_lossless)
    throw Napi::RangeError::New(info.Env(), "invocation limits must be unsigned 64-bit integers");
  ClickInvocationInput input{Str(program),       argv.data(), argv.size(), environment.data(),
                             environment.size(), Str(cwd),    path_flavor, 0,
                             max_events,         max_bytes};
  auto callbacks = owner->callbacks;
  ClickInvocationResultHandle* output = nullptr;
  ClickResult code =
      click_command_invoke(static_cast<ClickCommandHandle*>(owner->pointer), input, &output);
  DrainDeferred(Data(info.Env()));
  if (code != CLICK_OK || output == nullptr) {
    if (output != nullptr)
      click_invocation_result_destroy(&output);
    if (code != CLICK_OK)
      Check(info.Env(), code, "click_command_invoke");
    ThrowClick(info.Env(), kAbiMismatch, "click_command_invoke ownership receipt");
  }
  for (const auto& callback : owner->callbacks) {
    if (callback->pending_exception != nullptr) {
      napi_value exception = nullptr;
      napi_get_reference_value(info.Env(), callback->pending_exception, &exception);
      napi_delete_reference(info.Env(), callback->pending_exception);
      callback->pending_exception = nullptr;
      click_invocation_result_destroy(&output);
      napi_throw(info.Env(), exception);
      return info.Env().Undefined();
    }
  }
  return Publish(info.Env(), OwnerKind::Result, output, std::move(callbacks));
}

Napi::Value ResultScalar(const Napi::CallbackInfo& info, int which) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::Result, "result");
  if (which == 0) {
    std::uint64_t value = 0;
    Check(info.Env(),
          click_invocation_result_id(static_cast<ClickInvocationResultHandle*>(owner->pointer),
                                     &value),
          "result id");
    return Napi::BigInt::New(info.Env(), value);
  }
  if (which == 1) {
    std::uint32_t value = 0;
    Check(info.Env(),
          click_invocation_result_outcome(static_cast<ClickInvocationResultHandle*>(owner->pointer),
                                          &value),
          "result outcome");
    return Napi::Number::New(info.Env(), value);
  }
  std::int32_t value = 0;
  Check(info.Env(),
        click_invocation_result_exit_code(static_cast<ClickInvocationResultHandle*>(owner->pointer),
                                          &value),
        "result exitCode");
  return Napi::Number::New(info.Env(), value);
}
Napi::Value ResultId(const Napi::CallbackInfo& i) { return ResultScalar(i, 0); }
Napi::Value ResultOutcome(const Napi::CallbackInfo& i) { return ResultScalar(i, 1); }
Napi::Value ResultExitCode(const Napi::CallbackInfo& i) { return ResultScalar(i, 2); }

Napi::Value CopyBufferResult(const Napi::CallbackInfo& info, int which) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::Result, "result bytes");
  BufferGuard buffer;
  auto* result = static_cast<ClickInvocationResultHandle*>(owner->pointer);
  ClickResult code = which == 0   ? click_invocation_result_copy_stdout(result, buffer.output())
                     : which == 1 ? click_invocation_result_copy_stderr(result, buffer.output())
                     : which == 2 ? click_invocation_result_copy_combined(result, buffer.output())
                                  : click_invocation_result_snapshot(result, buffer.output());
  Check(info.Env(), code, "result bytes");
  return buffer.Copy(info.Env());
}
Napi::Value ResultStdout(const Napi::CallbackInfo& i) { return CopyBufferResult(i, 0); }
Napi::Value ResultStderr(const Napi::CallbackInfo& i) { return CopyBufferResult(i, 1); }
Napi::Value ResultCombined(const Napi::CallbackInfo& i) { return CopyBufferResult(i, 2); }
Napi::Value ResultSnapshot(const Napi::CallbackInfo& i) { return CopyBufferResult(i, 3); }

Napi::Value ResultEvents(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::Result, "result events");
  auto* result = static_cast<ClickInvocationResultHandle*>(owner->pointer);
  std::uint64_t count = 0;
  Check(info.Env(), click_invocation_result_event_count(result, &count), "event count");
  if (count > std::numeric_limits<std::uint32_t>::max())
    throw Napi::RangeError::New(info.Env(), "event count exceeds JavaScript array limit");
  Napi::Array array = Napi::Array::New(info.Env(), count);
  for (std::uint64_t i = 0; i < count; ++i) {
    EventGuard event;
    Check(info.Env(), click_invocation_result_event(result, i, event.output()), "event");
    const ClickOutputEvent& value = event.value(info.Env(), i);
    Napi::Object item = Napi::Object::New(info.Env());
    item.Set("sequence", Napi::BigInt::New(info.Env(), value.sequence));
    item.Set("stream", value.stream);
    item.Set("origin", value.origin);
    item.Set("flushAfter", value.flush_after != 0);
    item.Set("deliveredPrefixBytes", Napi::BigInt::New(info.Env(), value.delivered_prefix_bytes));
    item.Set("bytes",
             Napi::Buffer<std::uint8_t>::Copy(info.Env(), value.bytes.data, value.bytes.len));
    array.Set(static_cast<std::uint32_t>(i), item);
  }
  return array;
}

Napi::Value ResultValue(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::Result, "result value");
  ClickValueHandle* value = nullptr;
  const ClickResult result = click_invocation_result_copy_value(
      static_cast<ClickInvocationResultHandle*>(owner->pointer), &value);
  if (result != CLICK_OK || value == nullptr) {
    if (value != nullptr)
      click_value_destroy(&value);
    if (result != CLICK_OK)
      Check(info.Env(), result, "result value");
    ThrowClick(info.Env(), kAbiMismatch, "result value ownership receipt");
  }
  return Publish(info.Env(), OwnerKind::Value, value);
}

Napi::Value ValueNew(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  if (info.Length() != 1)
    throw Napi::TypeError::New(info.Env(), "valueNew: expected one scalar value");
  const Napi::Value input = info[0];
  napi_valuetype type = napi_undefined;
  Check(info.Env(),
        napi_typeof(info.Env(), input, &type) == napi_ok ? CLICK_OK : CLICK_ERROR_INVALID_STATE,
        "valueNew type");
  ClickValueInput value{CLICK_VALUE_NULL, 0, 0, {nullptr, 0}};
  std::string string_storage;
  if (type == napi_null) {
  } else if (type == napi_boolean) {
    value.tag = CLICK_VALUE_BOOL;
    value.integer = input.As<Napi::Boolean>().Value() ? 1 : 0;
  } else if (type == napi_bigint) {
    bool lossless = false;
    value.tag = CLICK_VALUE_I64;
    value.integer = input.As<Napi::BigInt>().Int64Value(&lossless);
    if (!lossless)
      throw Napi::RangeError::New(info.Env(), "ClickValue BigInt is outside i64 range");
  } else if (type == napi_number) {
    const double number = input.As<Napi::Number>().DoubleValue();
    if (!std::isfinite(number) || number < -9007199254740991.0 || number > 9007199254740991.0 ||
        std::trunc(number) != number)
      throw Napi::RangeError::New(info.Env(), "ClickValue Number must be a safe integer");
    value.tag = CLICK_VALUE_I64;
    value.integer = static_cast<std::int64_t>(number);
  } else if (type == napi_string) {
    string_storage = input.As<Napi::String>().Utf8Value();
    value.tag = CLICK_VALUE_STRING;
    value.bytes = {reinterpret_cast<const std::uint8_t*>(string_storage.data()),
                   string_storage.size()};
  } else {
    const std::uint8_t* bytes = nullptr;
    std::size_t length = 0;
    if (!BytesFromValue(info.Env(), input, &bytes, &length))
      throw Napi::TypeError::New(info.Env(),
                                 "ClickValue supports null, boolean, integer, string, or Buffer");
    value.tag = CLICK_VALUE_BYTES;
    value.bytes = {bytes, length};
  }
  ClickValueHandle* output = nullptr;
  const ClickResult result = click_value_new(value, &output);
  if (result != CLICK_OK || output == nullptr) {
    if (output != nullptr)
      click_value_destroy(&output);
    if (result != CLICK_OK)
      Check(info.Env(), result, "click_value_new");
    ThrowClick(info.Env(), kAbiMismatch, "click_value_new ownership receipt");
  }
  return Publish(info.Env(), OwnerKind::Value, output);
}

Napi::Value ValueRead(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  auto* owner = OwnerArg(info, 0, OwnerKind::Value, "value");
  auto* value = static_cast<ClickValueHandle*>(owner->pointer);
  ClickValueTag tag = 0;
  Check(info.Env(), click_value_tag(value, &tag), "value tag");
  if (tag == CLICK_VALUE_NULL)
    return info.Env().Null();
  if (tag == CLICK_VALUE_BOOL) {
    std::uint8_t out = 0;
    Check(info.Env(), click_value_get_bool(value, &out), "value bool");
    return Napi::Boolean::New(info.Env(), out != 0);
  }
  if (tag == CLICK_VALUE_I64) {
    std::int64_t out = 0;
    Check(info.Env(), click_value_get_i64(value, &out), "value i64");
    return Napi::BigInt::New(info.Env(), out);
  }
  BufferGuard buffer;
  if (tag == CLICK_VALUE_STRING) {
    Check(info.Env(), click_value_copy_string(value, buffer.output()), "value string");
    buffer.Validate(info.Env());
    return Napi::String::New(info.Env(), reinterpret_cast<const char*>(buffer.output()->data),
                             buffer.output()->len);
  }
  if (tag == CLICK_VALUE_BYTES) {
    Check(info.Env(), click_value_copy_bytes(value, buffer.output()), "value bytes");
    return buffer.Copy(info.Env());
  }
  ThrowClick(info.Env(), CLICK_ERROR_UNSUPPORTED, "value read");
}

Napi::Value EnsureAbiExport(const Napi::CallbackInfo& info) {
  EnsureAbi(info.Env());
  return info.Env().Undefined();
}

Napi::Value Configure(const Napi::CallbackInfo& info) {
  if (info.Length() != 1 || !info[0].IsFunction())
    throw Napi::TypeError::New(info.Env(), "_configure: expected ClickError constructor");
  AddonData* data = Data(info.Env());
  data->click_error.Reset();
  data->click_error = Napi::Persistent(info[0].As<Napi::Function>());
  return info.Env().Undefined();
}

Napi::Value TestStats(const Napi::CallbackInfo& info) {
  AddonData* data = Data(info.Env());
  Napi::Object result = Napi::Object::New(info.Env());
  result.Set("deferredFinalizers", Napi::BigInt::New(info.Env(), data->deferred_finalizers));
  result.Set("drainedFinalizers", Napi::BigInt::New(info.Env(), data->drained_finalizers));
  result.Set("callbackDrops",
             Napi::BigInt::New(info.Env(), data->callback_drops->load(std::memory_order_relaxed)));
  return result;
}

Napi::Value TestPrepareDeferred(const Napi::CallbackInfo& info) {
  AddonData* data = Data(info.Env());
  if (g_scope != nullptr || data->test_prepared != nullptr)
    throw Napi::Error::New(info.Env(), "test deferred-owner preparation is already active");
  const std::uint32_t count = info[0].As<Napi::Number>().Uint32Value();
  for (std::uint32_t index = 0; index < count; ++index) {
    ClickCommandBuilder* builder = nullptr;
    const std::string name = "deferred-" + std::to_string(index);
    const ClickResult result = click_command_builder_new(Str(name), &builder);
    if (result != CLICK_OK || builder == nullptr) {
      if (builder != nullptr)
        click_command_builder_destroy(&builder);
      if (result != CLICK_OK)
        Check(info.Env(), result, "test deferred owner construction");
      ThrowClick(info.Env(), kAbiMismatch, "test deferred owner ownership receipt");
    }
    auto* owner = new NativeOwner{OwnerKind::CommandBuilder, builder, {}, data->test_prepared};
    data->owners.insert(owner);
    data->test_prepared = owner;
  }
  return info.Env().Undefined();
}

Napi::Value TestFinalizePrepared(const Napi::CallbackInfo& info) {
  AddonData* data = Data(info.Env());
  if (g_scope == nullptr || !g_scope->active)
    throw Napi::Error::New(info.Env(), "test deferred-owner finalization requires a callback");
  NativeOwner* owner = data->test_prepared;
  data->test_prepared = nullptr;
  while (owner != nullptr) {
    NativeOwner* next = owner->deferred_next;
    owner->deferred_next = nullptr;
    FinalizeOwner(info.Env(), owner);
    owner = next;
  }
  return info.Env().Undefined();
}

Napi::Value TestResult(const Napi::CallbackInfo& info) {
  const std::uint32_t result = info[0].As<Napi::Number>().Uint32Value();
  Check(info.Env(), result, "test result");
  return info.Env().Undefined();
}

Napi::Value TestMalformedBuffer(const Napi::CallbackInfo& info) {
  BufferGuard buffer;
  buffer.output()->len = 1;
  return buffer.Copy(info.Env());
}

Napi::Value TestMalformedEvent(const Napi::CallbackInfo& info) {
  EventGuard event;
  const std::uint32_t variant =
      info.Length() == 0 ? 0 : info[0].As<Napi::Number>().Uint32Value();
  event.output()->stream = CLICK_OUTPUT_STDOUT;
  event.output()->origin = CLICK_OUTPUT_ORIGIN_CLICK;
  if (variant == 0)
    event.output()->bytes.len = 1;
  else if (variant == 1)
    event.output()->stream = 99;
  else if (variant == 2)
    event.output()->origin = 99;
  else if (variant == 3)
    event.output()->flush_after = 2;
  else if (variant == 4)
    event.output()->reserved[0] = 1;
  else if (variant == 5)
    event.output()->delivered_prefix_bytes = 1;
  else
    event.output()->sequence = 1;
  event.value(info.Env(), 0);
  return info.Env().Undefined();
}

Napi::Object Init(Napi::Env env, Napi::Object exports) {
  auto* data = new AddonData(env);
  env.SetInstanceData(data);
  if (napi_add_env_cleanup_hook(env, CleanupEnvironment, data) != napi_ok)
    throw Napi::Error::New(env, "failed to install click-rs environment cleanup hook");
  Napi::Object promise = env.Global().Get("Promise").As<Napi::Object>();
  Napi::Object prototype = promise.Get("prototype").As<Napi::Object>();
  data->promise_then = Napi::Persistent(prototype.Get("then").As<Napi::Function>());
  exports.Set("ensureAbi", Napi::Function::New(env, EnsureAbiExport));
  exports.Set("_configure", Napi::Function::New(env, Configure));
  exports.Set("_testStats", Napi::Function::New(env, TestStats));
  exports.Set("_testPrepareDeferred", Napi::Function::New(env, TestPrepareDeferred));
  exports.Set("_testFinalizePrepared", Napi::Function::New(env, TestFinalizePrepared));
  exports.Set("_testResult", Napi::Function::New(env, TestResult));
  exports.Set("_testMalformedBuffer", Napi::Function::New(env, TestMalformedBuffer));
  exports.Set("_testMalformedEvent", Napi::Function::New(env, TestMalformedEvent));
  exports.Set("close", Napi::Function::New(env, Close));
  exports.Set("commandBuilderNew", Napi::Function::New(env, CommandBuilderNew));
  exports.Set("groupBuilderNew", Napi::Function::New(env, GroupBuilderNew));
  exports.Set("setHelp", Napi::Function::New(env, SetHelp));
  exports.Set("configureCommand", Napi::Function::New(env, ConfigureCommand));
  exports.Set("configureGroup", Napi::Function::New(env, ConfigureGroup));
  exports.Set("addBoolOption", Napi::Function::New(env, AddBoolOption));
  exports.Set("addStringArgument", Napi::Function::New(env, AddStringArgument));
  exports.Set("callbackAdapterNew", Napi::Function::New(env, CallbackAdapterNew));
  exports.Set("setCallback", Napi::Function::New(env, SetCallback));
  exports.Set("addCommand", Napi::Function::New(env, AddCommand));
  exports.Set("addCommandRegistration", Napi::Function::New(env, AddCommandRegistration));
  exports.Set("finish", Napi::Function::New(env, Finish));
  exports.Set("rootId", Napi::Function::New(env, RootId));
  exports.Set("commandSnapshot", Napi::Function::New(env, CommandSnapshot));
  exports.Set("invoke", Napi::Function::New(env, Invoke));
  exports.Set("resultId", Napi::Function::New(env, ResultId));
  exports.Set("resultOutcome", Napi::Function::New(env, ResultOutcome));
  exports.Set("resultExitCode", Napi::Function::New(env, ResultExitCode));
  exports.Set("resultStdout", Napi::Function::New(env, ResultStdout));
  exports.Set("resultStderr", Napi::Function::New(env, ResultStderr));
  exports.Set("resultCombined", Napi::Function::New(env, ResultCombined));
  exports.Set("resultSnapshot", Napi::Function::New(env, ResultSnapshot));
  exports.Set("resultEvents", Napi::Function::New(env, ResultEvents));
  exports.Set("resultValue", Napi::Function::New(env, ResultValue));
  exports.Set("valueNew", Napi::Function::New(env, ValueNew));
  exports.Set("valueRead", Napi::Function::New(env, ValueRead));
  return exports;
}

NODE_API_MODULE(click_native, Init)
} // namespace click_node
