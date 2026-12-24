const std = @import("std");
const click = @import("click");

const DemoState = struct {
    drops: usize = 0,
};

const DemoCallbackState = struct {
    observer: *DemoState,
};

fn greet(state: *DemoCallbackState, context: click.CallbackContext) !click.CallbackResult {
    _ = state;
    try context.write(.stdout, "hello\n");
    try context.write(.stderr, "note\n");
    return .{ .value = .{ .string = "callback-value" } };
}

fn count(state: *DemoCallbackState, context: click.CallbackContext) !click.CallbackResult {
    _ = state;
    try context.write(.stdout, "counted\n");
    return .{ .value = .{ .i64 = 77 } };
}

fn nothing(state: *DemoCallbackState, context: click.CallbackContext) !click.CallbackResult {
    _ = state;
    _ = context;
    return .{ .value = .null_value };
}

fn quit(state: *DemoCallbackState, context: click.CallbackContext) !click.CallbackResult {
    _ = state;
    try context.write(.stdout, "exit\n");
    return .{ .exit = 19 };
}

fn dropped(state: *DemoCallbackState) void {
    state.observer.drops += 1;
}

fn callbackCommand(
    state: *DemoState,
    name: []const u8,
    callback: *const fn (*DemoCallbackState, click.CallbackContext) anyerror!click.CallbackResult,
) !click.Command {
    var builder = try click.CommandBuilder.init(name);
    defer builder.deinit();
    var adapter = try click.CallbackAdapter.initOwned(
        DemoCallbackState,
        .{ .observer = state },
        callback,
        dropped,
    );
    defer adapter.deinit();
    try builder.setCallback(&adapter);
    return builder.finish();
}

pub fn main() !void {
    var debug_allocator: std.heap.DebugAllocator(.{}) = .init;
    defer if (debug_allocator.deinit() == .leak) @panic("click Zig demo leaked memory");
    const allocator = debug_allocator.allocator();
    try click.ensureAbi();

    var state = DemoState{};
    var leaf = try click.CommandBuilder.init("greet");
    defer leaf.deinit();
    try leaf.configure(.{
        .help = .{ .set = "Emit a greeting." },
        .epilog = .{ .set = "Command epilog." },
        .short_help = .{ .set = "Greets one name." },
        .options_metavar = "[FLAGS]",
        .add_help_option = true,
        .allow_interspersed_args = true,
    });
    try leaf.addBoolOption(.{ .name = "--shout", .help = "Uppercase the greeting." });
    try leaf.addStringArgument(.{ .name = "name", .help = "Name to greet.", .required = true });
    var greet_adapter = try click.CallbackAdapter.initOwned(
        DemoCallbackState,
        .{ .observer = &state },
        greet,
        dropped,
    );
    defer greet_adapter.deinit();
    try leaf.setCallback(&greet_adapter);
    var greet_command = try leaf.finish();
    defer greet_command.deinit();
    var count_command = try callbackCommand(&state, "count", count);
    defer count_command.deinit();
    var nothing_command = try callbackCommand(&state, "nothing", nothing);
    defer nothing_command.deinit();
    var quit_command = try callbackCommand(&state, "quit", quit);
    defer quit_command.deinit();

    var group = try click.GroupBuilder.init("bindings-core");
    defer group.deinit();
    try group.configure(.{
        .help = .{ .set = "Binding-safe graph." },
        .epilog = .{ .set = "Group epilog." },
        .short_help = .{ .set = "Binding-safe root." },
        .subcommand_metavar = .{ .set = "ACTION [ARGS]..." },
        .add_help_option = true,
        .subcommand_required = true,
    });
    try group.addCommandRegistration(allocator, &greet_command, .{
        .name = "greet",
        .aliases = &.{ "hi", "hello" },
    });
    try group.addCommand(&count_command);
    try group.addCommand(&nothing_command);
    try group.addCommand(&quit_command);
    var root = try group.finish();
    defer root.deinit();

    const graph_snapshot = try root.snapshot(allocator);
    defer allocator.free(graph_snapshot);
    var result = try root.invoke(allocator, .{
        .program_name = "bindings-core",
        .argv = &.{ "hello", "Ada" },
        .environment = &.{.{ .key = "CLICK_CANONICAL", .value = "explicit" }},
        .logical_cwd = "/workspace",
    });
    defer result.deinit();
    const stdout = try result.stdout(allocator);
    defer allocator.free(stdout);
    const stderr = try result.stderr(allocator);
    defer allocator.free(stderr);
    var string_value = try result.copyValue();
    defer string_value.deinit();
    const value_text = try string_value.copyString(allocator);
    defer allocator.free(value_text);

    const writer = std.fs.File.stdout().deprecatedWriter();
    try writer.print(
        "root={d} graph_snapshot={d} outcome={s} value={s}\nstdout={s}stderr={s}events={d}\n",
        .{
            try root.rootId(),
            graph_snapshot.len,
            @tagName(try result.outcome()),
            value_text,
            stdout,
            stderr,
            try result.eventCount(),
        },
    );

    var count_result = try root.invoke(allocator, .{
        .program_name = "bindings-core",
        .argv = &.{"count"},
        .logical_cwd = "/workspace",
    });
    defer count_result.deinit();
    var integer_value = try count_result.copyValue();
    defer integer_value.deinit();
    var nothing_result = try root.invoke(allocator, .{
        .program_name = "bindings-core",
        .argv = &.{"nothing"},
        .logical_cwd = "/workspace",
    });
    defer nothing_result.deinit();
    var null_value = try nothing_result.copyValue();
    defer null_value.deinit();
    var exit_result = try root.invoke(allocator, .{
        .program_name = "bindings-core",
        .argv = &.{"quit"},
        .logical_cwd = "/workspace",
    });
    defer exit_result.deinit();
    try writer.print(
        "i64={d} null={s} explicit_exit={d}\n",
        .{ try integer_value.asI64(), @tagName(try null_value.tag()), try exit_result.exitCode() },
    );

    var help = try root.invoke(allocator, .{
        .program_name = "bindings-core",
        .argv = &.{ "greet", "--help" },
        .logical_cwd = "/workspace",
    });
    defer help.deinit();
    const help_snapshot = try help.snapshot(allocator);
    defer allocator.free(help_snapshot);
    var failure = try root.invoke(allocator, .{
        .program_name = "bindings-core",
        .argv = &.{"greet"},
        .logical_cwd = "/workspace",
    });
    defer failure.deinit();
    const error_snapshot = try failure.snapshot(allocator);
    defer allocator.free(error_snapshot);
    try writer.print(
        "help={s}:{d} error={s}:{d}:exit={d}\n",
        .{
            @tagName(try help.outcome()),
            help_snapshot.len,
            @tagName(try failure.outcome()),
            error_snapshot.len,
            try failure.exitCode(),
        },
    );

    string_value.deinit();
    integer_value.deinit();
    null_value.deinit();
    result.deinit();
    count_result.deinit();
    nothing_result.deinit();
    exit_result.deinit();
    help.deinit();
    failure.deinit();
    root.deinit();
    greet_command.deinit();
    count_command.deinit();
    nothing_command.deinit();
    quit_command.deinit();
    greet_adapter.deinit();
    try writer.print("callback_drops={d}\n", .{state.drops});
}
