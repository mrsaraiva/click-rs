const std = @import("std");
const abi = @import("abi.zig");

pub const raw = abi.raw;

pub const Error = error{
    NullArgument,
    InvalidArgument,
    InvalidUtf8,
    InvalidState,
    LimitExceeded,
    Unsupported,
    Callback,
    Host,
    Snapshot,
    NativePanic,
    AbiMismatch,
};

pub const PathFlavor = enum(u32) {
    posix = raw.CLICK_PATH_POSIX,
    windows = raw.CLICK_PATH_WINDOWS,
};

pub const Outcome = enum(u32) {
    completed = raw.CLICK_OUTCOME_COMPLETED,
    help = raw.CLICK_OUTCOME_HELP,
    version = raw.CLICK_OUTCOME_VERSION,
    explicit_exit = raw.CLICK_OUTCOME_EXPLICIT_EXIT,
    failure = raw.CLICK_OUTCOME_ERROR,
};

pub const Stream = enum(u32) {
    stdout = raw.CLICK_OUTPUT_STDOUT,
    stderr = raw.CLICK_OUTPUT_STDERR,
};

pub const OutputOrigin = enum(u32) {
    click = raw.CLICK_OUTPUT_ORIGIN_CLICK,
    command_callback = raw.CLICK_OUTPUT_ORIGIN_COMMAND_CALLBACK,
    interactive_echo = raw.CLICK_OUTPUT_ORIGIN_INTERACTIVE_ECHO,
    external_renderer = raw.CLICK_OUTPUT_ORIGIN_EXTERNAL_RENDERER,
};

pub const ValueTag = enum(u32) {
    null_value = raw.CLICK_VALUE_NULL,
    boolean = raw.CLICK_VALUE_BOOL,
    i64 = raw.CLICK_VALUE_I64,
    string = raw.CLICK_VALUE_STRING,
    bytes = raw.CLICK_VALUE_BYTES,
};

pub const ValueInput = union(enum) {
    null_value,
    boolean: bool,
    i64: i64,
    string: []const u8,
    bytes: []const u8,
};

pub const Environment = struct {
    key: []const u8,
    value: []const u8,
};

pub const Invocation = struct {
    program_name: []const u8,
    argv: []const []const u8,
    environment: []const Environment = &.{},
    logical_cwd: []const u8 = "/",
    path_flavor: PathFlavor = .posix,
    output_events: u64 = 1024,
    output_bytes: u64 = 1024 * 1024,
};

pub const BoolOption = struct {
    name: []const u8,
    help: []const u8 = "",
    required: bool = false,
};

pub const StringArgument = struct {
    name: []const u8,
    help: []const u8 = "",
    required: bool = false,
};

/// A patch for optional command metadata. `unchanged` does not participate in
/// the atomic update, `clear` stores no value, and `set` preserves an explicit
/// empty string as distinct from clearing the value.
pub const TextPatch = union(enum) {
    unchanged,
    clear,
    set: []const u8,
};

pub const CommandConfig = struct {
    help: TextPatch = .unchanged,
    epilog: TextPatch = .unchanged,
    short_help: TextPatch = .unchanged,
    options_metavar: ?[]const u8 = null,
    deprecated: TextPatch = .unchanged,
    add_help_option: ?bool = null,
    no_args_is_help: ?bool = null,
    hidden: ?bool = null,
    allow_extra_args: ?bool = null,
    allow_interspersed_args: ?bool = null,
    ignore_unknown_options: ?bool = null,
};

pub const GroupConfig = struct {
    help: TextPatch = .unchanged,
    epilog: TextPatch = .unchanged,
    short_help: TextPatch = .unchanged,
    deprecated: TextPatch = .unchanged,
    subcommand_metavar: TextPatch = .unchanged,
    add_help_option: ?bool = null,
    no_args_is_help: ?bool = null,
    hidden: ?bool = null,
    chain: ?bool = null,
    invoke_without_command: ?bool = null,
    subcommand_required: ?bool = null,
};

pub const CommandRegistration = struct {
    name: []const u8,
    aliases: []const []const u8 = &.{},
};

pub const Event = struct {
    sequence: u64,
    stream: Stream,
    origin: OutputOrigin,
    flush_after: bool,
    delivered_prefix_bytes: u64,
    bytes: []u8,

    pub fn deinit(self: *Event, allocator: std.mem.Allocator) void {
        allocator.free(self.bytes);
        self.bytes = &.{};
    }
};

const BufferStorage = extern struct {
    data: ?*anyopaque = null,
    len: u64 = 0,
};

comptime {
    if (@sizeOf(BufferStorage) != @sizeOf(raw.ClickBuffer) or
        @alignOf(BufferStorage) != @alignOf(raw.ClickBuffer) or
        @offsetOf(BufferStorage, "data") != @offsetOf(raw.ClickBuffer, "data") or
        @offsetOf(BufferStorage, "len") != @offsetOf(raw.ClickBuffer, "len"))
        @compileError("private Zig buffer storage does not match ClickBuffer");
}

fn rawBuffer(storage: *BufferStorage) *raw.ClickBuffer {
    return @ptrCast(@alignCast(storage));
}

pub fn check(result: u32) Error!void {
    return switch (result) {
        raw.CLICK_OK => {},
        raw.CLICK_ERROR_NULL_ARGUMENT => error.NullArgument,
        raw.CLICK_ERROR_INVALID_ARGUMENT => error.InvalidArgument,
        raw.CLICK_ERROR_INVALID_UTF8 => error.InvalidUtf8,
        raw.CLICK_ERROR_INVALID_STATE => error.InvalidState,
        raw.CLICK_ERROR_LIMIT_EXCEEDED => error.LimitExceeded,
        raw.CLICK_ERROR_UNSUPPORTED => error.Unsupported,
        raw.CLICK_ERROR_CALLBACK => error.Callback,
        raw.CLICK_ERROR_HOST => error.Host,
        raw.CLICK_ERROR_SNAPSHOT => error.Snapshot,
        raw.CLICK_ERROR_PANIC => error.NativePanic,
        else => error.AbiMismatch,
    };
}

pub fn ensureAbi() Error!void {
    var version: raw.ClickAbiVersion = std.mem.zeroes(raw.ClickAbiVersion);
    try check(raw.click_abi_version(&version));
    const features = raw.CLICK_FEATURE_OWNED_BUFFERS |
        raw.CLICK_FEATURE_VALUES |
        raw.CLICK_FEATURE_COMMAND_GRAPHS |
        raw.CLICK_FEATURE_SNAPSHOTS |
        raw.CLICK_FEATURE_INVOCATION |
        raw.CLICK_FEATURE_COMMAND_CALLBACKS;
    if (version.abi_major != raw.CLICK_ABI_MAJOR or
        version.abi_minor != raw.CLICK_ABI_MINOR or
        version.snapshot_major != raw.CLICK_SNAPSHOT_MAJOR or
        version.snapshot_minor != raw.CLICK_SNAPSHOT_MINOR or
        version.feature_flags != features)
        return error.AbiMismatch;

    var layout: raw.ClickAbiLayout = std.mem.zeroes(raw.ClickAbiLayout);
    try check(raw.click_abi_layout(&layout));
    try validateAbiLayout(layout);
    var graph_layout: raw.ClickGraphAbiLayout = std.mem.zeroes(raw.ClickGraphAbiLayout);
    try check(raw.click_graph_abi_layout(&graph_layout));
    try validateGraphAbiLayout(graph_layout);
}

fn sizeOf(comptime T: type) u32 {
    return @intCast(@sizeOf(T));
}

fn alignOf(comptime T: type) u32 {
    return @intCast(@alignOf(T));
}

fn offsetOf(comptime T: type, comptime field: []const u8) u32 {
    return @intCast(@offsetOf(T, field));
}

fn validateAbiLayout(layout: raw.ClickAbiLayout) Error!void {
    if (layout.struct_size != sizeOf(raw.ClickAbiLayout) or
        layout.struct_align != alignOf(raw.ClickAbiLayout) or
        layout.result_size != sizeOf(raw.ClickResult) or
        layout.result_align != alignOf(raw.ClickResult) or
        layout.abi_version_size != sizeOf(raw.ClickAbiVersion) or
        layout.abi_version_align != alignOf(raw.ClickAbiVersion) or
        layout.abi_version_abi_major_offset != offsetOf(raw.ClickAbiVersion, "abi_major") or
        layout.abi_version_abi_minor_offset != offsetOf(raw.ClickAbiVersion, "abi_minor") or
        layout.abi_version_snapshot_major_offset != offsetOf(raw.ClickAbiVersion, "snapshot_major") or
        layout.abi_version_snapshot_minor_offset != offsetOf(raw.ClickAbiVersion, "snapshot_minor") or
        layout.abi_version_feature_flags_offset != offsetOf(raw.ClickAbiVersion, "feature_flags") or
        layout.bytes_view_size != sizeOf(raw.ClickBytesView) or
        layout.bytes_view_align != alignOf(raw.ClickBytesView) or
        layout.bytes_view_data_offset != offsetOf(raw.ClickBytesView, "data") or
        layout.bytes_view_len_offset != offsetOf(raw.ClickBytesView, "len") or
        layout.str_view_size != sizeOf(raw.ClickStr) or
        layout.str_view_align != alignOf(raw.ClickStr) or
        layout.str_view_data_offset != offsetOf(raw.ClickStr, "data") or
        layout.str_view_len_offset != offsetOf(raw.ClickStr, "len") or
        layout.buffer_size != sizeOf(raw.ClickBuffer) or
        layout.buffer_align != alignOf(raw.ClickBuffer) or
        layout.buffer_data_offset != offsetOf(raw.ClickBuffer, "data") or
        layout.buffer_len_offset != offsetOf(raw.ClickBuffer, "len") or
        layout.value_input_size != sizeOf(raw.ClickValueInput) or
        layout.value_input_align != alignOf(raw.ClickValueInput) or
        layout.value_input_tag_offset != offsetOf(raw.ClickValueInput, "tag") or
        layout.value_input_reserved_offset != offsetOf(raw.ClickValueInput, "reserved") or
        layout.value_input_integer_offset != offsetOf(raw.ClickValueInput, "integer") or
        layout.value_input_bytes_offset != offsetOf(raw.ClickValueInput, "bytes") or
        layout.bool_option_input_size != sizeOf(raw.ClickBoolOptionInput) or
        layout.bool_option_input_align != alignOf(raw.ClickBoolOptionInput) or
        layout.bool_option_input_name_offset != offsetOf(raw.ClickBoolOptionInput, "name") or
        layout.bool_option_input_help_offset != offsetOf(raw.ClickBoolOptionInput, "help") or
        layout.bool_option_input_required_offset != offsetOf(raw.ClickBoolOptionInput, "required") or
        layout.bool_option_input_reserved_offset != offsetOf(raw.ClickBoolOptionInput, "reserved") or
        layout.string_argument_input_size != sizeOf(raw.ClickStringArgumentInput) or
        layout.string_argument_input_align != alignOf(raw.ClickStringArgumentInput) or
        layout.string_argument_input_name_offset != offsetOf(raw.ClickStringArgumentInput, "name") or
        layout.string_argument_input_help_offset != offsetOf(raw.ClickStringArgumentInput, "help") or
        layout.string_argument_input_required_offset != offsetOf(raw.ClickStringArgumentInput, "required") or
        layout.string_argument_input_reserved_offset != offsetOf(raw.ClickStringArgumentInput, "reserved") or
        layout.environment_input_size != sizeOf(raw.ClickEnvironmentInput) or
        layout.environment_input_align != alignOf(raw.ClickEnvironmentInput) or
        layout.environment_input_key_offset != offsetOf(raw.ClickEnvironmentInput, "key") or
        layout.environment_input_value_offset != offsetOf(raw.ClickEnvironmentInput, "value") or
        layout.invocation_input_size != sizeOf(raw.ClickInvocationInput) or
        layout.invocation_input_align != alignOf(raw.ClickInvocationInput) or
        layout.invocation_input_program_name_offset != offsetOf(raw.ClickInvocationInput, "program_name") or
        layout.invocation_input_argv_offset != offsetOf(raw.ClickInvocationInput, "argv") or
        layout.invocation_input_argv_len_offset != offsetOf(raw.ClickInvocationInput, "argv_len") or
        layout.invocation_input_environment_offset != offsetOf(raw.ClickInvocationInput, "environment") or
        layout.invocation_input_environment_len_offset != offsetOf(raw.ClickInvocationInput, "environment_len") or
        layout.invocation_input_logical_cwd_offset != offsetOf(raw.ClickInvocationInput, "logical_cwd") or
        layout.invocation_input_path_flavor_offset != offsetOf(raw.ClickInvocationInput, "path_flavor") or
        layout.invocation_input_reserved_offset != offsetOf(raw.ClickInvocationInput, "reserved") or
        layout.invocation_input_output_events_offset != offsetOf(raw.ClickInvocationInput, "output_events") or
        layout.invocation_input_output_bytes_offset != offsetOf(raw.ClickInvocationInput, "output_bytes") or
        layout.output_event_size != sizeOf(raw.ClickOutputEvent) or
        layout.output_event_align != alignOf(raw.ClickOutputEvent) or
        layout.output_event_sequence_offset != offsetOf(raw.ClickOutputEvent, "sequence") or
        layout.output_event_stream_offset != offsetOf(raw.ClickOutputEvent, "stream") or
        layout.output_event_origin_offset != offsetOf(raw.ClickOutputEvent, "origin") or
        layout.output_event_flush_after_offset != offsetOf(raw.ClickOutputEvent, "flush_after") or
        layout.output_event_reserved_offset != offsetOf(raw.ClickOutputEvent, "reserved") or
        layout.output_event_delivered_prefix_bytes_offset != offsetOf(raw.ClickOutputEvent, "delivered_prefix_bytes") or
        layout.output_event_bytes_offset != offsetOf(raw.ClickOutputEvent, "bytes") or
        layout.callback_context_size != sizeOf(raw.ClickCallbackContext) or
        layout.callback_context_align != alignOf(raw.ClickCallbackContext) or
        layout.callback_context_adapter_id_offset != offsetOf(raw.ClickCallbackContext, "adapter_id") or
        layout.callback_context_generation_offset != offsetOf(raw.ClickCallbackContext, "generation") or
        layout.callback_context_context_id_offset != offsetOf(raw.ClickCallbackContext, "context_id") or
        layout.callback_context_reserved_offset != offsetOf(raw.ClickCallbackContext, "reserved") or
        layout.command_callback_descriptor_size != sizeOf(raw.ClickCommandCallbackDescriptor) or
        layout.command_callback_descriptor_align != alignOf(raw.ClickCommandCallbackDescriptor) or
        layout.command_callback_descriptor_struct_size_offset != offsetOf(raw.ClickCommandCallbackDescriptor, "struct_size") or
        layout.command_callback_descriptor_flags_offset != offsetOf(raw.ClickCommandCallbackDescriptor, "flags") or
        layout.command_callback_descriptor_userdata_offset != offsetOf(raw.ClickCommandCallbackDescriptor, "userdata") or
        layout.command_callback_descriptor_invoke_offset != offsetOf(raw.ClickCommandCallbackDescriptor, "invoke") or
        layout.command_callback_descriptor_drop_offset != offsetOf(raw.ClickCommandCallbackDescriptor, "drop") or
        layout.command_callback_descriptor_reserved_offset != offsetOf(raw.ClickCommandCallbackDescriptor, "reserved"))
        return error.AbiMismatch;
}

fn validateGraphAbiLayout(layout: raw.ClickGraphAbiLayout) Error!void {
    if (layout.struct_size != sizeOf(raw.ClickGraphAbiLayout) or
        layout.struct_align != alignOf(raw.ClickGraphAbiLayout) or
        layout.command_config_size != sizeOf(raw.ClickCommandConfigInput) or
        layout.command_config_align != alignOf(raw.ClickCommandConfigInput) or
        layout.command_config_present_offset != offsetOf(raw.ClickCommandConfigInput, "present") or
        layout.command_config_flags_offset != offsetOf(raw.ClickCommandConfigInput, "flags") or
        layout.command_config_help_offset != offsetOf(raw.ClickCommandConfigInput, "help") or
        layout.command_config_epilog_offset != offsetOf(raw.ClickCommandConfigInput, "epilog") or
        layout.command_config_short_help_offset != offsetOf(raw.ClickCommandConfigInput, "short_help") or
        layout.command_config_options_metavar_offset != offsetOf(raw.ClickCommandConfigInput, "options_metavar") or
        layout.command_config_deprecated_offset != offsetOf(raw.ClickCommandConfigInput, "deprecated") or
        layout.command_config_reserved_offset != offsetOf(raw.ClickCommandConfigInput, "reserved") or
        layout.group_config_size != sizeOf(raw.ClickGroupConfigInput) or
        layout.group_config_align != alignOf(raw.ClickGroupConfigInput) or
        layout.group_config_present_offset != offsetOf(raw.ClickGroupConfigInput, "present") or
        layout.group_config_flags_offset != offsetOf(raw.ClickGroupConfigInput, "flags") or
        layout.group_config_help_offset != offsetOf(raw.ClickGroupConfigInput, "help") or
        layout.group_config_epilog_offset != offsetOf(raw.ClickGroupConfigInput, "epilog") or
        layout.group_config_short_help_offset != offsetOf(raw.ClickGroupConfigInput, "short_help") or
        layout.group_config_deprecated_offset != offsetOf(raw.ClickGroupConfigInput, "deprecated") or
        layout.group_config_subcommand_metavar_offset != offsetOf(raw.ClickGroupConfigInput, "subcommand_metavar") or
        layout.group_config_reserved_offset != offsetOf(raw.ClickGroupConfigInput, "reserved") or
        layout.registration_input_size != sizeOf(raw.ClickCommandRegistrationInput) or
        layout.registration_input_align != alignOf(raw.ClickCommandRegistrationInput) or
        layout.registration_input_name_offset != offsetOf(raw.ClickCommandRegistrationInput, "name") or
        layout.registration_input_aliases_offset != offsetOf(raw.ClickCommandRegistrationInput, "aliases") or
        layout.registration_input_aliases_len_offset != offsetOf(raw.ClickCommandRegistrationInput, "aliases_len") or
        layout.registration_input_reserved_offset != offsetOf(raw.ClickCommandRegistrationInput, "reserved"))
        return error.AbiMismatch;
}

fn validateUtf8(value: []const u8) Error!void {
    if (!std.unicode.utf8ValidateSlice(value)) return error.InvalidUtf8;
}

fn checkedLen(value: []const u8) Error!u64 {
    return std.math.cast(u64, value.len) orelse error.LimitExceeded;
}

fn checkedAddWithin(total: *u64, amount: u64, maximum: u64) Error!void {
    total.* = std.math.add(u64, total.*, amount) catch return error.LimitExceeded;
    if (total.* > maximum) return error.LimitExceeded;
}

fn preflightInvocation(invocation: Invocation) Error!void {
    const argv_len = std.math.cast(u64, invocation.argv.len) orelse return error.LimitExceeded;
    if (argv_len > raw.CLICK_INVOCATION_MAX_ARGV_ITEMS) return error.LimitExceeded;
    const environment_len = std.math.cast(u64, invocation.environment.len) orelse
        return error.LimitExceeded;
    if (environment_len > raw.CLICK_INVOCATION_MAX_ENVIRONMENT_ENTRIES)
        return error.LimitExceeded;
    if (invocation.output_events > raw.CLICK_INVOCATION_MAX_OUTPUT_EVENTS or
        invocation.output_bytes > raw.CLICK_INVOCATION_MAX_OUTPUT_BYTES)
        return error.LimitExceeded;

    try validateUtf8(invocation.program_name);
    try validateUtf8(invocation.logical_cwd);
    const program_bytes = try checkedLen(invocation.program_name);
    const cwd_bytes = try checkedLen(invocation.logical_cwd);
    if (program_bytes > raw.CLICK_INVOCATION_MAX_PROGRAM_NAME_BYTES or
        cwd_bytes > raw.CLICK_INVOCATION_MAX_LOGICAL_CWD_BYTES)
        return error.LimitExceeded;

    var argv_bytes: u64 = 0;
    for (invocation.argv) |argument| {
        try validateUtf8(argument);
        const length = try checkedLen(argument);
        if (length > raw.CLICK_INVOCATION_MAX_ARG_BYTES) return error.LimitExceeded;
        try checkedAddWithin(&argv_bytes, length, raw.CLICK_INVOCATION_MAX_ARGV_BYTES);
    }
    var environment_bytes: u64 = 0;
    for (invocation.environment) |entry| {
        try validateUtf8(entry.key);
        try validateUtf8(entry.value);
        const key_bytes = try checkedLen(entry.key);
        const value_bytes = try checkedLen(entry.value);
        if (key_bytes > raw.CLICK_INVOCATION_MAX_ENVIRONMENT_KEY_BYTES or
            value_bytes > raw.CLICK_INVOCATION_MAX_ENVIRONMENT_VALUE_BYTES)
            return error.LimitExceeded;
        try checkedAddWithin(
            &environment_bytes,
            key_bytes,
            raw.CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES,
        );
        try checkedAddWithin(
            &environment_bytes,
            value_bytes,
            raw.CLICK_INVOCATION_MAX_ENVIRONMENT_BYTES,
        );
    }
    var copied_bytes: u64 = 0;
    try checkedAddWithin(&copied_bytes, program_bytes, raw.CLICK_INVOCATION_MAX_COPIED_BYTES);
    try checkedAddWithin(&copied_bytes, cwd_bytes, raw.CLICK_INVOCATION_MAX_COPIED_BYTES);
    try checkedAddWithin(&copied_bytes, argv_bytes, raw.CLICK_INVOCATION_MAX_COPIED_BYTES);
    try checkedAddWithin(
        &copied_bytes,
        environment_bytes,
        raw.CLICK_INVOCATION_MAX_COPIED_BYTES,
    );
}

fn nativeStr(value: []const u8) Error!raw.ClickStr {
    try validateUtf8(value);
    return .{
        .data = if (value.len == 0) null else value.ptr,
        .len = try checkedLen(value),
    };
}

fn nativePresentStr(value: []const u8) Error!raw.ClickStr {
    try validateUtf8(value);
    return .{
        .data = value.ptr,
        .len = try checkedLen(value),
    };
}

fn applyTextPatch(
    present: *u64,
    field: *raw.ClickStr,
    bit: u64,
    patch: TextPatch,
) Error!void {
    switch (patch) {
        .unchanged => {},
        .clear => {
            present.* |= bit;
            field.* = std.mem.zeroes(raw.ClickStr);
        },
        .set => |value| {
            present.* |= bit;
            field.* = try nativePresentStr(value);
        },
    }
}

fn applyBoolPatch(present: *u64, flags: *u64, bit: u64, value: ?bool) void {
    if (value) |enabled| {
        present.* |= bit;
        if (enabled) flags.* |= bit;
    }
}

fn nativeBytes(value: []const u8) Error!raw.ClickBytesView {
    return .{
        .data = if (value.len == 0) null else value.ptr,
        .len = try checkedLen(value),
    };
}

fn nativeValue(value: ValueInput) Error!raw.ClickValueInput {
    var result: raw.ClickValueInput = std.mem.zeroes(raw.ClickValueInput);
    switch (value) {
        .null_value => result.tag = raw.CLICK_VALUE_NULL,
        .boolean => |boolean| {
            result.tag = raw.CLICK_VALUE_BOOL;
            result.integer = @intFromBool(boolean);
        },
        .i64 => |integer| {
            result.tag = raw.CLICK_VALUE_I64;
            result.integer = integer;
        },
        .string => |string| {
            try validateUtf8(string);
            result.tag = raw.CLICK_VALUE_STRING;
            result.bytes = try nativeBytes(string);
        },
        .bytes => |bytes| {
            result.tag = raw.CLICK_VALUE_BYTES;
            result.bytes = try nativeBytes(bytes);
        },
    }
    return result;
}

fn copyNativeBuffer(allocator: std.mem.Allocator, result: u32, buffer: *raw.ClickBuffer) ![]u8 {
    defer raw.click_buffer_free(buffer);
    if (result != raw.CLICK_OK and !nativeBufferIsNeutral(buffer.*)) return error.AbiMismatch;
    try check(result);
    const len = std.math.cast(usize, buffer.len) orelse return error.AbiMismatch;
    if (len == 0) {
        if (buffer.data != null) return error.AbiMismatch;
        return allocator.alloc(u8, 0);
    }
    const data = buffer.data orelse return error.AbiMismatch;
    return allocator.dupe(u8, data[0..len]);
}

fn nativeBufferIsNeutral(buffer: raw.ClickBuffer) bool {
    return buffer.data == null and buffer.len == 0;
}

fn nativeHandle(comptime T: type, handle: ?*anyopaque) ?*T {
    return if (handle) |pointer| @ptrCast(@alignCast(pointer)) else null;
}

fn checkScalarReceipt(result: u32, neutral: bool) Error!void {
    if (result != raw.CLICK_OK and !neutral) return error.AbiMismatch;
    try check(result);
}

pub const Buffer = struct {
    storage: BufferStorage = .{},

    pub fn copy(bytes: []const u8) !Buffer {
        try ensureAbi();
        var self = Buffer{};
        errdefer self.deinit();
        const result = raw.click_buffer_copy(try nativeBytes(bytes), rawBuffer(&self.storage));
        if (result != raw.CLICK_OK and (self.storage.data != null or self.storage.len != 0))
            return error.AbiMismatch;
        try check(result);
        if ((self.storage.len == 0) != (self.storage.data == null)) return error.AbiMismatch;
        return self;
    }

    pub fn deinit(self: *Buffer) void {
        raw.click_buffer_free(rawBuffer(&self.storage));
    }

    pub fn copyBytes(self: *const Buffer, allocator: std.mem.Allocator) ![]u8 {
        const len = std.math.cast(usize, self.storage.len) orelse return error.AbiMismatch;
        if (len == 0) {
            if (self.storage.data != null) return error.AbiMismatch;
            return allocator.alloc(u8, 0);
        }
        const data: [*]const u8 = @ptrCast(self.storage.data orelse return error.AbiMismatch);
        return allocator.dupe(u8, data[0..len]);
    }
};

pub const Value = struct {
    handle: ?*anyopaque,

    pub fn init(input: ValueInput) !Value {
        try ensureAbi();
        var output: ?*raw.ClickValueHandle = null;
        const result = raw.click_value_new(try nativeValue(input), &output);
        switch (classifyOwnerConstructorReceipt(result, output != null)) {
            .success => return .{ .handle = output },
            .foreign_owned_error => {
                try check(result);
                unreachable;
            },
            .malformed_foreign_owned => return error.AbiMismatch,
            .malformed_native_owned => {
                raw.click_value_destroy(&output);
                return error.AbiMismatch;
            },
        }
    }

    pub fn deinit(self: *Value) void {
        var handle = nativeHandle(raw.ClickValueHandle, self.handle);
        raw.click_value_destroy(&handle);
        self.handle = null;
    }

    pub fn tag(self: *const Value) !ValueTag {
        const handle = nativeHandle(raw.ClickValueHandle, self.handle) orelse return error.InvalidState;
        var output: u32 = 0;
        const result = raw.click_value_tag(handle, &output);
        try checkScalarReceipt(result, output == 0);
        return std.meta.intToEnum(ValueTag, output) catch error.AbiMismatch;
    }

    pub fn asBool(self: *const Value) !bool {
        const handle = nativeHandle(raw.ClickValueHandle, self.handle) orelse return error.InvalidState;
        var output: u8 = 0;
        const result = raw.click_value_get_bool(handle, &output);
        try checkScalarReceipt(result, output == 0);
        return switch (output) {
            0 => false,
            1 => true,
            else => error.AbiMismatch,
        };
    }

    pub fn asI64(self: *const Value) !i64 {
        const handle = nativeHandle(raw.ClickValueHandle, self.handle) orelse return error.InvalidState;
        var output: i64 = 0;
        const result = raw.click_value_get_i64(handle, &output);
        try checkScalarReceipt(result, output == 0);
        return output;
    }

    pub fn copyString(self: *const Value, allocator: std.mem.Allocator) ![]u8 {
        const handle = nativeHandle(raw.ClickValueHandle, self.handle) orelse return error.InvalidState;
        var output: raw.ClickBuffer = std.mem.zeroes(raw.ClickBuffer);
        return copyNativeBuffer(allocator, raw.click_value_copy_string(handle, &output), &output);
    }

    pub fn copyBytes(self: *const Value, allocator: std.mem.Allocator) ![]u8 {
        const handle = nativeHandle(raw.ClickValueHandle, self.handle) orelse return error.InvalidState;
        var output: raw.ClickBuffer = std.mem.zeroes(raw.ClickBuffer);
        return copyNativeBuffer(allocator, raw.click_value_copy_bytes(handle, &output), &output);
    }
};

pub const CallbackContext = struct {
    token: [4]u64,

    fn fromNative(context: raw.ClickCallbackContext) CallbackContext {
        return .{ .token = .{
            context.adapter_id,
            context.generation,
            context.context_id,
            context.reserved,
        } };
    }

    fn toNative(self: CallbackContext) raw.ClickCallbackContext {
        return .{
            .adapter_id = self.token[0],
            .generation = self.token[1],
            .context_id = self.token[2],
            .reserved = self.token[3],
        };
    }

    pub fn write(self: CallbackContext, stream: Stream, bytes: []const u8) !void {
        try check(raw.click_callback_output_write(self.toNative(), @intFromEnum(stream), try nativeBytes(bytes)));
    }
};

pub const CallbackResult = union(enum) {
    value: ValueInput,
    exit: i32,
};

fn publishCallbackResult(context: raw.ClickCallbackContext, result: CallbackResult) raw.ClickCallbackStatus {
    return switch (result) {
        .value => |value| blk: {
            check(raw.click_callback_value_set(context, nativeValue(value) catch
                break :blk raw.CLICK_CALLBACK_ERROR)) catch
                break :blk raw.CLICK_CALLBACK_ERROR;
            break :blk raw.CLICK_CALLBACK_OK;
        },
        .exit => |code| blk: {
            check(raw.click_callback_exit(context, code)) catch
                break :blk raw.CLICK_CALLBACK_ERROR;
            break :blk raw.CLICK_CALLBACK_CONTROL;
        },
    };
}

const OwnerConstructorReceipt = enum {
    success,
    foreign_owned_error,
    malformed_foreign_owned,
    malformed_native_owned,
};

fn classifyOwnerConstructorReceipt(result: u32, has_output: bool) OwnerConstructorReceipt {
    if (result == raw.CLICK_OK) {
        return if (has_output) .success else .malformed_foreign_owned;
    }
    return if (has_output) .malformed_native_owned else .foreign_owned_error;
}

const FinishReceipt = enum {
    success,
    native_error,
    malformed,
};

fn classifyFinishReceipt(result: u32, builder_live: bool, output_live: bool) FinishReceipt {
    if (result == raw.CLICK_OK)
        return if (!builder_live and output_live) .success else .malformed;
    return if (output_live) .malformed else .native_error;
}

fn OwnedCallback(comptime T: type) type {
    return struct {
        value: T,
        invoke: *const fn (*T, CallbackContext) anyerror!CallbackResult,
        drop: ?*const fn (*T) void,

        fn nativeInvoke(userdata: ?*anyopaque, context: raw.ClickCallbackContext) callconv(.c) raw.ClickCallbackStatus {
            const pointer = userdata orelse return raw.CLICK_CALLBACK_ERROR;
            const self: *@This() = @ptrCast(@alignCast(pointer));
            const result = self.invoke(&self.value, CallbackContext.fromNative(context)) catch
                return raw.CLICK_CALLBACK_ERROR;
            return publishCallbackResult(context, result);
        }

        fn nativeDrop(userdata: ?*anyopaque) callconv(.c) void {
            const pointer = userdata orelse return;
            const self: *@This() = @ptrCast(@alignCast(pointer));
            if (self.drop) |drop| drop(&self.value);
            std.heap.c_allocator.destroy(self);
        }
    };
}

pub const CallbackAdapter = struct {
    handle: ?*anyopaque,

    pub fn init(callback: *const fn (CallbackContext) anyerror!CallbackResult) !CallbackAdapter {
        const Stateless = struct {
            callback: *const fn (CallbackContext) anyerror!CallbackResult,
        };
        return initOwned(Stateless, .{ .callback = callback }, struct {
            fn invoke(state: *Stateless, context: CallbackContext) anyerror!CallbackResult {
                return state.callback(context);
            }
        }.invoke, null);
    }

    /// Moves `value` into the native-retained adapter box. `invoke` and the
    /// optional `drop` always receive that owned value, never borrowed raw
    /// userdata. The box uses the C allocator because final graph release may
    /// occur on any thread.
    pub fn initOwned(
        comptime T: type,
        value: T,
        invoke: *const fn (*T, CallbackContext) anyerror!CallbackResult,
        drop: ?*const fn (*T) void,
    ) !CallbackAdapter {
        try ensureAbi();
        const State = OwnedCallback(T);
        const state = try std.heap.c_allocator.create(State);
        var ownership_transferred = false;
        errdefer if (!ownership_transferred) std.heap.c_allocator.destroy(state);
        state.* = .{ .value = value, .invoke = invoke, .drop = drop };
        var output: ?*raw.ClickCallbackAdapterHandle = null;
        var descriptor: raw.ClickCommandCallbackDescriptor = std.mem.zeroes(raw.ClickCommandCallbackDescriptor);
        descriptor.struct_size = @sizeOf(raw.ClickCommandCallbackDescriptor);
        descriptor.userdata = state;
        descriptor.invoke = State.nativeInvoke;
        descriptor.drop = State.nativeDrop;
        const result = raw.click_callback_adapter_new(descriptor, &output);
        ownership_transferred = output != null;
        switch (classifyOwnerConstructorReceipt(result, output != null)) {
            .success => return .{ .handle = output.? },
            .foreign_owned_error => {
                try check(result);
                unreachable;
            },
            .malformed_foreign_owned => return error.AbiMismatch,
            .malformed_native_owned => {
                raw.click_callback_adapter_destroy(&output);
                return error.AbiMismatch;
            },
        }
    }

    pub fn deinit(self: *CallbackAdapter) void {
        var handle = nativeHandle(raw.ClickCallbackAdapterHandle, self.handle);
        raw.click_callback_adapter_destroy(&handle);
        self.handle = null;
    }
};

pub const CommandBuilder = struct {
    handle: ?*anyopaque,

    pub fn init(name: []const u8) !CommandBuilder {
        try ensureAbi();
        var output: ?*raw.ClickCommandBuilder = null;
        const result = raw.click_command_builder_new(try nativeStr(name), &output);
        switch (classifyOwnerConstructorReceipt(result, output != null)) {
            .success => return .{ .handle = output },
            .foreign_owned_error => {
                try check(result);
                unreachable;
            },
            .malformed_foreign_owned => return error.AbiMismatch,
            .malformed_native_owned => {
                raw.click_command_builder_destroy(&output);
                return error.AbiMismatch;
            },
        }
    }

    pub fn deinit(self: *CommandBuilder) void {
        var handle = nativeHandle(raw.ClickCommandBuilder, self.handle);
        raw.click_command_builder_destroy(&handle);
        self.handle = null;
    }

    pub fn setHelp(self: *CommandBuilder, help: []const u8) !void {
        try check(raw.click_command_builder_set_help(
            nativeHandle(raw.ClickCommandBuilder, self.handle) orelse return error.InvalidState,
            try nativeStr(help),
        ));
    }

    pub fn setCallback(self: *CommandBuilder, callback: *const CallbackAdapter) !void {
        try check(raw.click_command_builder_set_callback(
            nativeHandle(raw.ClickCommandBuilder, self.handle) orelse return error.InvalidState,
            nativeHandle(raw.ClickCallbackAdapterHandle, callback.handle) orelse return error.InvalidState,
        ));
    }

    pub fn configure(self: *CommandBuilder, config: CommandConfig) !void {
        const handle = nativeHandle(raw.ClickCommandBuilder, self.handle) orelse return error.InvalidState;
        var input: raw.ClickCommandConfigInput = std.mem.zeroes(raw.ClickCommandConfigInput);
        try applyTextPatch(&input.present, &input.help, raw.CLICK_COMMAND_CONFIG_HELP, config.help);
        try applyTextPatch(&input.present, &input.epilog, raw.CLICK_COMMAND_CONFIG_EPILOG, config.epilog);
        try applyTextPatch(
            &input.present,
            &input.short_help,
            raw.CLICK_COMMAND_CONFIG_SHORT_HELP,
            config.short_help,
        );
        if (config.options_metavar) |value| {
            input.present |= raw.CLICK_COMMAND_CONFIG_OPTIONS_METAVAR;
            input.options_metavar = try nativePresentStr(value);
        }
        try applyTextPatch(
            &input.present,
            &input.deprecated,
            raw.CLICK_COMMAND_CONFIG_DEPRECATED,
            config.deprecated,
        );
        applyBoolPatch(
            &input.present,
            &input.flags,
            raw.CLICK_COMMAND_CONFIG_ADD_HELP_OPTION,
            config.add_help_option,
        );
        applyBoolPatch(
            &input.present,
            &input.flags,
            raw.CLICK_COMMAND_CONFIG_NO_ARGS_IS_HELP,
            config.no_args_is_help,
        );
        applyBoolPatch(&input.present, &input.flags, raw.CLICK_COMMAND_CONFIG_HIDDEN, config.hidden);
        applyBoolPatch(
            &input.present,
            &input.flags,
            raw.CLICK_COMMAND_CONFIG_ALLOW_EXTRA_ARGS,
            config.allow_extra_args,
        );
        applyBoolPatch(
            &input.present,
            &input.flags,
            raw.CLICK_COMMAND_CONFIG_ALLOW_INTERSPERSED_ARGS,
            config.allow_interspersed_args,
        );
        applyBoolPatch(
            &input.present,
            &input.flags,
            raw.CLICK_COMMAND_CONFIG_IGNORE_UNKNOWN_OPTIONS,
            config.ignore_unknown_options,
        );
        try check(raw.click_command_builder_configure(handle, input));
    }

    pub fn addBoolOption(self: *CommandBuilder, option: BoolOption) !void {
        var input: raw.ClickBoolOptionInput = std.mem.zeroes(raw.ClickBoolOptionInput);
        input.name = try nativeStr(option.name);
        input.help = try nativeStr(option.help);
        input.required = @intFromBool(option.required);
        try check(raw.click_command_builder_add_bool_option(
            nativeHandle(raw.ClickCommandBuilder, self.handle) orelse return error.InvalidState,
            input,
        ));
    }

    pub fn addStringArgument(self: *CommandBuilder, argument: StringArgument) !void {
        var input: raw.ClickStringArgumentInput = std.mem.zeroes(raw.ClickStringArgumentInput);
        input.name = try nativeStr(argument.name);
        input.help = try nativeStr(argument.help);
        input.required = @intFromBool(argument.required);
        try check(raw.click_command_builder_add_string_argument(
            nativeHandle(raw.ClickCommandBuilder, self.handle) orelse return error.InvalidState,
            input,
        ));
    }

    pub fn finish(self: *CommandBuilder) !Command {
        var builder = nativeHandle(raw.ClickCommandBuilder, self.handle);
        var output: ?*raw.ClickCommandHandle = null;
        const result = raw.click_command_builder_finish(&builder, &output);
        self.handle = builder;
        switch (classifyFinishReceipt(result, builder != null, output != null)) {
            .success => return .{ .handle = output },
            .native_error => {
                try check(result);
                unreachable;
            },
            .malformed => {
                raw.click_command_destroy(&output);
                return error.AbiMismatch;
            },
        }
    }
};

pub const GroupBuilder = struct {
    handle: ?*anyopaque,

    pub fn init(name: []const u8) !GroupBuilder {
        try ensureAbi();
        var output: ?*raw.ClickGroupBuilder = null;
        const result = raw.click_group_builder_new(try nativeStr(name), &output);
        switch (classifyOwnerConstructorReceipt(result, output != null)) {
            .success => return .{ .handle = output },
            .foreign_owned_error => {
                try check(result);
                unreachable;
            },
            .malformed_foreign_owned => return error.AbiMismatch,
            .malformed_native_owned => {
                raw.click_group_builder_destroy(&output);
                return error.AbiMismatch;
            },
        }
    }

    pub fn deinit(self: *GroupBuilder) void {
        var handle = nativeHandle(raw.ClickGroupBuilder, self.handle);
        raw.click_group_builder_destroy(&handle);
        self.handle = null;
    }

    pub fn setHelp(self: *GroupBuilder, help: []const u8) !void {
        try check(raw.click_group_builder_set_help(
            nativeHandle(raw.ClickGroupBuilder, self.handle) orelse return error.InvalidState,
            try nativeStr(help),
        ));
    }

    pub fn configure(self: *GroupBuilder, config: GroupConfig) !void {
        const handle = nativeHandle(raw.ClickGroupBuilder, self.handle) orelse return error.InvalidState;
        var input: raw.ClickGroupConfigInput = std.mem.zeroes(raw.ClickGroupConfigInput);
        try applyTextPatch(&input.present, &input.help, raw.CLICK_GROUP_CONFIG_HELP, config.help);
        try applyTextPatch(&input.present, &input.epilog, raw.CLICK_GROUP_CONFIG_EPILOG, config.epilog);
        try applyTextPatch(
            &input.present,
            &input.short_help,
            raw.CLICK_GROUP_CONFIG_SHORT_HELP,
            config.short_help,
        );
        try applyTextPatch(
            &input.present,
            &input.deprecated,
            raw.CLICK_GROUP_CONFIG_DEPRECATED,
            config.deprecated,
        );
        try applyTextPatch(
            &input.present,
            &input.subcommand_metavar,
            raw.CLICK_GROUP_CONFIG_SUBCOMMAND_METAVAR,
            config.subcommand_metavar,
        );
        applyBoolPatch(
            &input.present,
            &input.flags,
            raw.CLICK_GROUP_CONFIG_ADD_HELP_OPTION,
            config.add_help_option,
        );
        applyBoolPatch(
            &input.present,
            &input.flags,
            raw.CLICK_GROUP_CONFIG_NO_ARGS_IS_HELP,
            config.no_args_is_help,
        );
        applyBoolPatch(&input.present, &input.flags, raw.CLICK_GROUP_CONFIG_HIDDEN, config.hidden);
        applyBoolPatch(&input.present, &input.flags, raw.CLICK_GROUP_CONFIG_CHAIN, config.chain);
        applyBoolPatch(
            &input.present,
            &input.flags,
            raw.CLICK_GROUP_CONFIG_INVOKE_WITHOUT_COMMAND,
            config.invoke_without_command,
        );
        applyBoolPatch(
            &input.present,
            &input.flags,
            raw.CLICK_GROUP_CONFIG_SUBCOMMAND_REQUIRED,
            config.subcommand_required,
        );
        try check(raw.click_group_builder_configure(handle, input));
    }

    pub fn addCommand(self: *GroupBuilder, command: *const Command) !void {
        try check(raw.click_group_builder_add_command(
            nativeHandle(raw.ClickGroupBuilder, self.handle) orelse return error.InvalidState,
            nativeHandle(raw.ClickCommandHandle, command.handle) orelse return error.InvalidState,
        ));
    }

    pub fn addCommandRegistration(
        self: *GroupBuilder,
        allocator: std.mem.Allocator,
        command: *const Command,
        registration: CommandRegistration,
    ) !void {
        const handle = nativeHandle(raw.ClickGroupBuilder, self.handle) orelse return error.InvalidState;
        const command_handle = nativeHandle(raw.ClickCommandHandle, command.handle) orelse
            return error.InvalidState;
        const alias_count = std.math.cast(u64, registration.aliases.len) orelse
            return error.LimitExceeded;
        if (alias_count > raw.CLICK_GRAPH_MAX_CHILDREN) return error.LimitExceeded;
        try validateUtf8(registration.name);
        var copied_bytes = try checkedLen(registration.name);
        if (copied_bytes > raw.CLICK_GRAPH_MAX_COPIED_BYTES) return error.LimitExceeded;
        for (registration.aliases) |alias| {
            try validateUtf8(alias);
            try checkedAddWithin(
                &copied_bytes,
                try checkedLen(alias),
                raw.CLICK_GRAPH_MAX_COPIED_BYTES,
            );
        }
        const aliases = try allocator.alloc(raw.ClickStr, registration.aliases.len);
        defer allocator.free(aliases);
        for (registration.aliases, 0..) |alias, index| aliases[index] = try nativeStr(alias);
        var input: raw.ClickCommandRegistrationInput = std.mem.zeroes(raw.ClickCommandRegistrationInput);
        input.name = try nativeStr(registration.name);
        input.aliases = if (aliases.len == 0) null else aliases.ptr;
        input.aliases_len = std.math.cast(u64, aliases.len) orelse return error.LimitExceeded;
        try check(raw.click_group_builder_add_command_registration(handle, command_handle, input));
    }

    pub fn finish(self: *GroupBuilder) !Command {
        var builder = nativeHandle(raw.ClickGroupBuilder, self.handle);
        var output: ?*raw.ClickCommandHandle = null;
        const result = raw.click_group_builder_finish(&builder, &output);
        self.handle = builder;
        switch (classifyFinishReceipt(result, builder != null, output != null)) {
            .success => return .{ .handle = output },
            .native_error => {
                try check(result);
                unreachable;
            },
            .malformed => {
                raw.click_command_destroy(&output);
                return error.AbiMismatch;
            },
        }
    }
};

pub const Command = struct {
    handle: ?*anyopaque,

    pub fn deinit(self: *Command) void {
        var handle = nativeHandle(raw.ClickCommandHandle, self.handle);
        raw.click_command_destroy(&handle);
        self.handle = null;
    }

    pub fn rootId(self: *const Command) !u64 {
        var output: u64 = 0;
        const result = raw.click_command_root_id(
            nativeHandle(raw.ClickCommandHandle, self.handle) orelse return error.InvalidState,
            &output,
        );
        try checkScalarReceipt(result, output == 0);
        if (output == 0) return error.AbiMismatch;
        return output;
    }

    pub fn snapshot(self: *const Command, allocator: std.mem.Allocator) ![]u8 {
        var output: raw.ClickBuffer = std.mem.zeroes(raw.ClickBuffer);
        return copyNativeBuffer(
            allocator,
            raw.click_command_snapshot(
                nativeHandle(raw.ClickCommandHandle, self.handle) orelse return error.InvalidState,
                &output,
            ),
            &output,
        );
    }

    pub fn invoke(self: *const Command, allocator: std.mem.Allocator, invocation: Invocation) !InvocationResult {
        const handle = nativeHandle(raw.ClickCommandHandle, self.handle) orelse return error.InvalidState;
        try preflightInvocation(invocation);
        const argv = try allocator.alloc(raw.ClickStr, invocation.argv.len);
        defer allocator.free(argv);
        for (invocation.argv, 0..) |argument, index| argv[index] = try nativeStr(argument);
        const environment = try allocator.alloc(raw.ClickEnvironmentInput, invocation.environment.len);
        defer allocator.free(environment);
        for (invocation.environment, 0..) |entry, index| {
            environment[index] = .{
                .key = try nativeStr(entry.key),
                .value = try nativeStr(entry.value),
            };
        }
        const input: raw.ClickInvocationInput = .{
            .program_name = try nativeStr(invocation.program_name),
            .argv = if (argv.len == 0) null else argv.ptr,
            .argv_len = std.math.cast(u64, argv.len) orelse return error.LimitExceeded,
            .environment = if (environment.len == 0) null else environment.ptr,
            .environment_len = std.math.cast(u64, environment.len) orelse return error.LimitExceeded,
            .logical_cwd = try nativeStr(invocation.logical_cwd),
            .path_flavor = @intFromEnum(invocation.path_flavor),
            .reserved = 0,
            .output_events = invocation.output_events,
            .output_bytes = invocation.output_bytes,
        };
        var output: ?*raw.ClickInvocationResultHandle = null;
        const result = raw.click_command_invoke(handle, input, &output);
        switch (classifyOwnerConstructorReceipt(result, output != null)) {
            .success => return .{ .handle = output },
            .foreign_owned_error => {
                try check(result);
                unreachable;
            },
            .malformed_foreign_owned => return error.AbiMismatch,
            .malformed_native_owned => {
                raw.click_invocation_result_destroy(&output);
                return error.AbiMismatch;
            },
        }
    }
};

fn validateOutputEventReceipt(event: raw.ClickOutputEvent) Error!void {
    _ = std.meta.intToEnum(Stream, event.stream) catch return error.AbiMismatch;
    _ = std.meta.intToEnum(OutputOrigin, event.origin) catch return error.AbiMismatch;
    if (event.flush_after > 1) return error.AbiMismatch;
    for (event.reserved) |byte| {
        if (byte != 0) return error.AbiMismatch;
    }
    if ((event.bytes.len == 0) != (event.bytes.data == null)) return error.AbiMismatch;
    if (event.delivered_prefix_bytes > event.bytes.len) return error.AbiMismatch;
    _ = std.math.cast(usize, event.bytes.len) orelse return error.AbiMismatch;
}

fn outputEventIsNeutral(event: raw.ClickOutputEvent) bool {
    if (event.sequence != 0 or event.stream != 0 or event.origin != 0 or
        event.flush_after != 0 or event.delivered_prefix_bytes != 0 or
        !nativeBufferIsNeutral(event.bytes)) return false;
    for (event.reserved) |byte| {
        if (byte != 0) return false;
    }
    return true;
}

pub const InvocationResult = struct {
    handle: ?*anyopaque,

    pub fn deinit(self: *InvocationResult) void {
        var handle = nativeHandle(raw.ClickInvocationResultHandle, self.handle);
        raw.click_invocation_result_destroy(&handle);
        self.handle = null;
    }

    pub fn id(self: *const InvocationResult) !u64 {
        var output: u64 = 0;
        const result = raw.click_invocation_result_id(
            nativeHandle(raw.ClickInvocationResultHandle, self.handle) orelse return error.InvalidState,
            &output,
        );
        try checkScalarReceipt(result, output == 0);
        if (output == 0) return error.AbiMismatch;
        return output;
    }

    pub fn outcome(self: *const InvocationResult) !Outcome {
        var output: u32 = 0;
        const result = raw.click_invocation_result_outcome(
            nativeHandle(raw.ClickInvocationResultHandle, self.handle) orelse return error.InvalidState,
            &output,
        );
        try checkScalarReceipt(result, output == 0);
        return std.meta.intToEnum(Outcome, output) catch error.AbiMismatch;
    }

    pub fn exitCode(self: *const InvocationResult) !i32 {
        var output: i32 = 0;
        const result = raw.click_invocation_result_exit_code(
            nativeHandle(raw.ClickInvocationResultHandle, self.handle) orelse return error.InvalidState,
            &output,
        );
        try checkScalarReceipt(result, output == 0);
        return output;
    }

    pub fn copyValue(self: *const InvocationResult) !Value {
        var output: ?*raw.ClickValueHandle = null;
        const result = raw.click_invocation_result_copy_value(
            nativeHandle(raw.ClickInvocationResultHandle, self.handle) orelse return error.InvalidState,
            &output,
        );
        switch (classifyOwnerConstructorReceipt(result, output != null)) {
            .success => return .{ .handle = output },
            .foreign_owned_error => {
                try check(result);
                unreachable;
            },
            .malformed_foreign_owned => return error.AbiMismatch,
            .malformed_native_owned => {
                raw.click_value_destroy(&output);
                return error.AbiMismatch;
            },
        }
    }

    pub fn eventCount(self: *const InvocationResult) !u64 {
        var output: u64 = 0;
        const result = raw.click_invocation_result_event_count(
            nativeHandle(raw.ClickInvocationResultHandle, self.handle) orelse return error.InvalidState,
            &output,
        );
        try checkScalarReceipt(result, output == 0);
        return output;
    }

    pub fn event(self: *const InvocationResult, allocator: std.mem.Allocator, index: u64) !Event {
        var native: raw.ClickOutputEvent = std.mem.zeroes(raw.ClickOutputEvent);
        defer raw.click_output_event_destroy(&native);
        const result = raw.click_invocation_result_event(
            nativeHandle(raw.ClickInvocationResultHandle, self.handle) orelse return error.InvalidState,
            index,
            &native,
        );
        if (result != raw.CLICK_OK and !outputEventIsNeutral(native)) return error.AbiMismatch;
        try check(result);
        try validateOutputEventReceipt(native);
        const stream = std.meta.intToEnum(Stream, native.stream) catch return error.AbiMismatch;
        const origin = std.meta.intToEnum(OutputOrigin, native.origin) catch return error.AbiMismatch;
        const flush_after = switch (native.flush_after) {
            0 => false,
            1 => true,
            else => return error.AbiMismatch,
        };
        const len = std.math.cast(usize, native.bytes.len) orelse return error.AbiMismatch;
        const bytes = if (len == 0)
            try allocator.alloc(u8, 0)
        else blk: {
            if (native.bytes.data == null) return error.AbiMismatch;
            break :blk try allocator.dupe(u8, native.bytes.data[0..len]);
        };
        return .{
            .sequence = native.sequence,
            .stream = stream,
            .origin = origin,
            .flush_after = flush_after,
            .delivered_prefix_bytes = native.delivered_prefix_bytes,
            .bytes = bytes,
        };
    }

    pub fn stdout(self: *const InvocationResult, allocator: std.mem.Allocator) ![]u8 {
        return self.copyBuffer(allocator, raw.click_invocation_result_copy_stdout);
    }

    pub fn stderr(self: *const InvocationResult, allocator: std.mem.Allocator) ![]u8 {
        return self.copyBuffer(allocator, raw.click_invocation_result_copy_stderr);
    }

    pub fn combined(self: *const InvocationResult, allocator: std.mem.Allocator) ![]u8 {
        return self.copyBuffer(allocator, raw.click_invocation_result_copy_combined);
    }

    pub fn snapshot(self: *const InvocationResult, allocator: std.mem.Allocator) ![]u8 {
        return self.copyBuffer(allocator, raw.click_invocation_result_snapshot);
    }

    fn copyBuffer(self: *const InvocationResult, allocator: std.mem.Allocator, function: anytype) ![]u8 {
        var output: raw.ClickBuffer = std.mem.zeroes(raw.ClickBuffer);
        return copyNativeBuffer(
            allocator,
            function(
                nativeHandle(raw.ClickInvocationResultHandle, self.handle) orelse
                    return error.InvalidState,
                &output,
            ),
            &output,
        );
    }
};

test "runtime ABI layout rejects a mismatched published offset" {
    var layout: raw.ClickAbiLayout = std.mem.zeroes(raw.ClickAbiLayout);
    try check(raw.click_abi_layout(&layout));
    try validateAbiLayout(layout);
    layout.invocation_input_output_bytes_offset += 1;
    try std.testing.expectError(error.AbiMismatch, validateAbiLayout(layout));

    var graph_layout: raw.ClickGraphAbiLayout = std.mem.zeroes(raw.ClickGraphAbiLayout);
    try check(raw.click_graph_abi_layout(&graph_layout));
    try validateGraphAbiLayout(graph_layout);
    graph_layout.registration_input_aliases_offset += 1;
    try std.testing.expectError(error.AbiMismatch, validateGraphAbiLayout(graph_layout));
}

test "output event receipt rejects non-canonical wire values" {
    var event: raw.ClickOutputEvent = std.mem.zeroes(raw.ClickOutputEvent);
    event.stream = raw.CLICK_OUTPUT_STDOUT;
    event.origin = raw.CLICK_OUTPUT_ORIGIN_COMMAND_CALLBACK;
    try validateOutputEventReceipt(event);

    event.bytes.data = @ptrFromInt(1);
    try std.testing.expectError(error.AbiMismatch, validateOutputEventReceipt(event));
    event.bytes.data = null;
    event.reserved[3] = 1;
    try std.testing.expectError(error.AbiMismatch, validateOutputEventReceipt(event));
    event.reserved[3] = 0;
    var payload = [_]u8{0};
    event.bytes = .{ .data = &payload, .len = 1 };
    event.delivered_prefix_bytes = 2;
    try std.testing.expectError(error.AbiMismatch, validateOutputEventReceipt(event));
}

test "ownership receipt classifiers reject every malformed publication" {
    try std.testing.expectEqual(
        OwnerConstructorReceipt.success,
        classifyOwnerConstructorReceipt(raw.CLICK_OK, true),
    );
    try std.testing.expectEqual(
        OwnerConstructorReceipt.malformed_foreign_owned,
        classifyOwnerConstructorReceipt(raw.CLICK_OK, false),
    );
    try std.testing.expectEqual(
        OwnerConstructorReceipt.foreign_owned_error,
        classifyOwnerConstructorReceipt(raw.CLICK_ERROR_INVALID_ARGUMENT, false),
    );
    try std.testing.expectEqual(
        OwnerConstructorReceipt.malformed_native_owned,
        classifyOwnerConstructorReceipt(raw.CLICK_ERROR_INVALID_ARGUMENT, true),
    );

    try std.testing.expectEqual(
        FinishReceipt.success,
        classifyFinishReceipt(raw.CLICK_OK, false, true),
    );
    try std.testing.expectEqual(
        FinishReceipt.native_error,
        classifyFinishReceipt(raw.CLICK_ERROR_INVALID_ARGUMENT, true, false),
    );
    try std.testing.expectEqual(
        FinishReceipt.native_error,
        classifyFinishReceipt(raw.CLICK_ERROR_PANIC, false, false),
    );
    try std.testing.expectEqual(FinishReceipt.malformed, classifyFinishReceipt(raw.CLICK_OK, true, true));
    try std.testing.expectEqual(FinishReceipt.malformed, classifyFinishReceipt(raw.CLICK_OK, false, false));
    try std.testing.expectEqual(
        FinishReceipt.malformed,
        classifyFinishReceipt(raw.CLICK_ERROR_INVALID_ARGUMENT, true, true),
    );
}
