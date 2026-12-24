const std = @import("std");
const click = @import("click");

const Probe = struct {
    calls: usize = 0,
    drops: usize = 0,
};

const ThreadDropProbe = struct {
    drops: usize = 0,
    thread_id: ?std.Thread.Id = null,
};

const ProbeState = struct {
    observer: *Probe,
};

const ThreadDropState = struct {
    observer: *ThreadDropProbe,
};

const ScopeObserver = struct {
    stale: ?click.CallbackContext = null,
    ordinary_reentry_rejected: bool = false,
    wrong_thread_rejected: bool = false,
    drops: usize = 0,
};

const ScopeState = struct {
    observer: *ScopeObserver,
};

const PoisonObserver = struct {
    first_limit: bool = false,
    second_limit: bool = false,
};

const PoisonState = struct {
    observer: *PoisonObserver,
};

fn valueCallback(state: *ProbeState, context: click.CallbackContext) !click.CallbackResult {
    state.observer.calls += 1;
    try context.write(.stdout, "hello\n");
    try context.write(.stderr, "note\n");
    return .{ .value = .{ .string = "callback-value" } };
}

fn exitCallback(context: click.CallbackContext) !click.CallbackResult {
    try context.write(.stdout, "exit\n");
    return .{ .exit = 17 };
}

fn failingCallback(context: click.CallbackContext) !click.CallbackResult {
    try context.write(.stdout, "rolled-back\n");
    return error.DeliberateCallbackFailure;
}

fn callbackDrop(state: *ProbeState) void {
    state.observer.drops += 1;
}

fn threadDrop(state: *ThreadDropState) void {
    state.observer.drops += 1;
    state.observer.thread_id = std.Thread.getCurrentId();
}

fn nullCallback(context: click.CallbackContext) !click.CallbackResult {
    _ = context;
    return .{ .value = .null_value };
}

fn scopedCallback(state: *ScopeState, context: click.CallbackContext) !click.CallbackResult {
    state.observer.stale = context;
    click.ensureAbi() catch |failure| {
        state.observer.ordinary_reentry_rejected = failure == error.Callback;
    };
    const WrongThreadProbe = struct {
        context: click.CallbackContext,
        rejected: *bool,

        fn run(self: @This()) void {
            self.context.write(.stdout, "wrong-thread") catch |failure| {
                self.rejected.* = failure == error.InvalidState;
                return;
            };
            self.rejected.* = false;
        }
    };
    const thread = try std.Thread.spawn(.{}, WrongThreadProbe.run, .{WrongThreadProbe{
        .context = context,
        .rejected = &state.observer.wrong_thread_rejected,
    }});
    thread.join();
    try context.write(.stdout, "committed\n");
    return .{ .value = .null_value };
}

fn scopedDrop(state: *ScopeState) void {
    state.observer.drops += 1;
}

fn poisonCallback(state: *PoisonState, context: click.CallbackContext) !click.CallbackResult {
    context.write(.stdout, "too-large") catch |failure| {
        state.observer.first_limit = failure == error.LimitExceeded;
    };
    context.write(.stdout, "") catch |failure| {
        state.observer.second_limit = failure == error.LimitExceeded;
    };
    return .{ .value = .null_value };
}

fn invalidExitCallback(context: click.CallbackContext) !click.CallbackResult {
    _ = context;
    return .{ .exit = 256 };
}

fn canonicalGraph(probe: *Probe) !click.Command {
    var leaf = try click.CommandBuilder.init("greet");
    defer leaf.deinit();
    try leaf.configure(.{
        .help = .{ .set = "Emit a greeting." },
        .epilog = .{ .set = "Command epilog." },
        .short_help = .{ .set = "Greets one name." },
        .options_metavar = "[FLAGS]",
        .deprecated = .clear,
        .add_help_option = true,
        .no_args_is_help = false,
        .hidden = false,
        .allow_extra_args = false,
        .allow_interspersed_args = true,
        .ignore_unknown_options = false,
    });
    try leaf.addBoolOption(.{ .name = "--shout", .help = "Uppercase the greeting." });
    try leaf.addStringArgument(.{ .name = "name", .help = "Name to greet.", .required = true });
    var adapter = try click.CallbackAdapter.initOwned(
        ProbeState,
        .{ .observer = probe },
        valueCallback,
        callbackDrop,
    );
    defer adapter.deinit();
    try leaf.setCallback(&adapter);
    var child = try leaf.finish();
    defer child.deinit();
    var group = try click.GroupBuilder.init("bindings-core");
    defer group.deinit();
    try group.configure(.{
        .help = .{ .set = "Binding-safe graph." },
        .epilog = .{ .set = "Group epilog." },
        .short_help = .{ .set = "Binding-safe root." },
        .deprecated = .clear,
        .subcommand_metavar = .{ .set = "ACTION [ARGS]..." },
        .add_help_option = true,
        .no_args_is_help = false,
        .hidden = false,
        .chain = false,
        .invoke_without_command = false,
        .subcommand_required = true,
    });
    try group.addCommandRegistration(std.testing.allocator, &child, .{
        .name = "greet",
        .aliases = &.{ "hi", "hello" },
    });
    return group.finish();
}

test "ABI metadata, buffers, and scalar values" {
    try click.ensureAbi();
    try std.testing.expectError(error.NullArgument, click.check(click.raw.CLICK_ERROR_NULL_ARGUMENT));
    try std.testing.expectError(error.AbiMismatch, click.check(123456));

    var buffer = try click.Buffer.copy("a\x00b");
    defer buffer.deinit();
    const copied = try buffer.copyBytes(std.testing.allocator);
    defer std.testing.allocator.free(copied);
    try std.testing.expectEqualSlices(u8, "a\x00b", copied);

    var null_value = try click.Value.init(.null_value);
    defer null_value.deinit();
    try std.testing.expectEqual(click.ValueTag.null_value, try null_value.tag());

    var boolean = try click.Value.init(.{ .boolean = true });
    defer boolean.deinit();
    try std.testing.expect(try boolean.asBool());

    var integer = try click.Value.init(.{ .i64 = -42 });
    defer integer.deinit();
    try std.testing.expectEqual(@as(i64, -42), try integer.asI64());

    var string = try click.Value.init(.{ .string = "héllo" });
    defer string.deinit();
    var failing = std.testing.FailingAllocator.init(std.testing.allocator, .{ .fail_index = 0 });
    try std.testing.expectError(error.OutOfMemory, string.copyString(failing.allocator()));
    const text = try string.copyString(std.testing.allocator);
    defer std.testing.allocator.free(text);
    try std.testing.expectEqualStrings("héllo", text);

    const invalid = [_]u8{0xff};
    try std.testing.expectError(error.InvalidUtf8, click.Value.init(.{ .string = &invalid }));
    try std.testing.expectError(error.InvalidUtf8, click.CommandBuilder.init(&invalid));

    const forged_context = click.CallbackContext{ .token = .{ 1, 1, 1, 0 } };
    try std.testing.expectError(error.InvalidState, forged_context.write(.stdout, "forged"));
}

test "configuration patches and registrations remain atomic" {
    var leaf_builder = try click.CommandBuilder.init("leaf");
    defer leaf_builder.deinit();
    try leaf_builder.configure(.{ .help = .{ .set = "" } });
    try leaf_builder.configure(.{ .help = .clear });
    try leaf_builder.configure(.{ .help = .{ .set = "Leaf help." } });
    var leaf = try leaf_builder.finish();
    defer leaf.deinit();

    var group = try click.GroupBuilder.init("root");
    defer group.deinit();
    try std.testing.expectError(error.InvalidArgument, group.configure(.{
        .invoke_without_command = true,
        .subcommand_required = true,
    }));
    var failing = std.testing.FailingAllocator.init(std.testing.allocator, .{ .fail_index = 0 });
    try std.testing.expectError(error.OutOfMemory, group.addCommandRegistration(
        failing.allocator(),
        &leaf,
        .{ .name = "not-added", .aliases = &.{"alias"} },
    ));
    try group.addCommandRegistration(std.testing.allocator, &leaf, .{
        .name = "leaf",
        .aliases = &.{ "l", "run" },
    });
    try std.testing.expectError(error.InvalidArgument, group.addCommandRegistration(
        std.testing.allocator,
        &leaf,
        .{ .name = "leaf", .aliases = &.{"again"} },
    ));
    var root = try group.finish();
    defer root.deinit();

    var alias_result = try root.invoke(std.testing.allocator, .{
        .program_name = "root",
        .argv = &.{"run"},
    });
    defer alias_result.deinit();
    try std.testing.expectEqual(click.Outcome.completed, try alias_result.outcome());

    var no_alloc = std.testing.FailingAllocator.init(std.testing.allocator, .{ .fail_index = 0 });
    try std.testing.expectError(error.LimitExceeded, root.invoke(no_alloc.allocator(), .{
        .program_name = "root",
        .argv = &.{"run"},
        .output_events = click.raw.CLICK_INVOCATION_MAX_OUTPUT_EVENTS + 1,
    }));
}

test "canonical graph, callback, ordered output, help, and error snapshots" {
    const allocator = std.testing.allocator;
    var probe = Probe{};
    var root = try canonicalGraph(&probe);
    defer root.deinit();
    try std.testing.expectEqual(@as(u64, 1), try root.rootId());

    const graph_snapshot = try root.snapshot(allocator);
    defer allocator.free(graph_snapshot);
    try std.testing.expect(graph_snapshot.len > 40);

    var result = try root.invoke(allocator, .{
        .program_name = "bindings-core",
        .argv = &.{ "greet", "Ada" },
        .environment = &.{.{ .key = "CLICK_CANONICAL", .value = "explicit" }},
        .logical_cwd = "/workspace",
    });
    defer result.deinit();
    try std.testing.expectEqual(click.Outcome.completed, try result.outcome());
    try std.testing.expectEqual(@as(usize, 1), probe.calls);
    try std.testing.expectEqual(@as(u64, 2), try result.eventCount());
    var first = try result.event(allocator, 0);
    defer first.deinit(allocator);
    try std.testing.expectEqual(click.Stream.stdout, first.stream);
    try std.testing.expectEqual(click.OutputOrigin.command_callback, first.origin);
    try std.testing.expectEqualStrings("hello\n", first.bytes);
    var second = try result.event(allocator, 1);
    defer second.deinit(allocator);
    try std.testing.expectEqual(click.Stream.stderr, second.stream);
    try std.testing.expectEqualStrings("note\n", second.bytes);
    const combined = try result.combined(allocator);
    defer allocator.free(combined);
    try std.testing.expectEqualStrings("hello\nnote\n", combined);
    var value = try result.copyValue();
    defer value.deinit();
    const text = try value.copyString(allocator);
    defer allocator.free(text);
    try std.testing.expectEqualStrings("callback-value", text);

    var alias_result = try root.invoke(allocator, .{
        .program_name = "bindings-core",
        .argv = &.{ "hello", "Ada" },
        .logical_cwd = "/workspace",
    });
    defer alias_result.deinit();
    try std.testing.expectEqual(click.Outcome.completed, try alias_result.outcome());

    var help = try root.invoke(allocator, .{
        .program_name = "bindings-core",
        .argv = &.{ "greet", "--help" },
        .logical_cwd = "/workspace",
    });
    defer help.deinit();
    try std.testing.expectEqual(click.Outcome.help, try help.outcome());
    const help_snapshot = try help.snapshot(allocator);
    defer allocator.free(help_snapshot);
    try std.testing.expect(help_snapshot.len > 40);

    var failure = try root.invoke(allocator, .{
        .program_name = "bindings-core",
        .argv = &.{"greet"},
        .logical_cwd = "/workspace",
    });
    defer failure.deinit();
    try std.testing.expectEqual(click.Outcome.failure, try failure.outcome());
    try std.testing.expectEqual(@as(i32, 2), try failure.exitCode());
    const error_snapshot = try failure.snapshot(allocator);
    defer allocator.free(error_snapshot);
    try std.testing.expect(error_snapshot.len > 40);

    result.deinit();
    alias_result.deinit();
    help.deinit();
    failure.deinit();
    root.deinit();
    try std.testing.expectEqual(@as(usize, 1), probe.drops);
}

test "one finished graph supports concurrent alias invocations" {
    var builder = try click.CommandBuilder.init("leaf");
    defer builder.deinit();
    var adapter = try click.CallbackAdapter.init(nullCallback);
    defer adapter.deinit();
    try builder.setCallback(&adapter);
    var leaf = try builder.finish();
    defer leaf.deinit();
    var group = try click.GroupBuilder.init("root");
    defer group.deinit();
    try group.addCommandRegistration(std.heap.page_allocator, &leaf, .{
        .name = "leaf",
        .aliases = &.{ "one", "two" },
    });
    var root = try group.finish();
    defer root.deinit();

    const Runner = struct {
        fn run(command: *const click.Command, spelling: []const u8, passed: *bool) void {
            var result = command.invoke(std.heap.page_allocator, .{
                .program_name = "root",
                .argv = &.{spelling},
            }) catch return;
            defer result.deinit();
            passed.* = (result.outcome() catch return) == .completed;
        }
    };
    var first_passed = false;
    var second_passed = false;
    const first = try std.Thread.spawn(.{}, Runner.run, .{ &root, "one", &first_passed });
    const second = try std.Thread.spawn(.{}, Runner.run, .{ &root, "two", &second_passed });
    first.join();
    second.join();
    try std.testing.expect(first_passed);
    try std.testing.expect(second_passed);
}

test "explicit exit and null callback values" {
    const allocator = std.testing.allocator;
    var builder = try click.CommandBuilder.init("exit");
    defer builder.deinit();
    var adapter = try click.CallbackAdapter.init(exitCallback);
    defer adapter.deinit();
    try builder.setCallback(&adapter);
    var command = try builder.finish();
    defer command.deinit();
    var result = try command.invoke(allocator, .{ .program_name = "exit", .argv = &.{} });
    defer result.deinit();
    try std.testing.expectEqual(click.Outcome.explicit_exit, try result.outcome());
    try std.testing.expectEqual(@as(i32, 17), try result.exitCode());
    try std.testing.expectEqual(@as(u64, 1), try result.eventCount());

    var null_builder = try click.CommandBuilder.init("null");
    defer null_builder.deinit();
    var null_adapter = try click.CallbackAdapter.init(nullCallback);
    defer null_adapter.deinit();
    try null_builder.setCallback(&null_adapter);
    var null_command = try null_builder.finish();
    defer null_command.deinit();
    var null_result = try null_command.invoke(allocator, .{ .program_name = "null", .argv = &.{} });
    defer null_result.deinit();
    var null_value = try null_result.copyValue();
    defer null_value.deinit();
    try std.testing.expectEqual(click.ValueTag.null_value, try null_value.tag());
}

test "callback failure rolls back scoped output" {
    const allocator = std.testing.allocator;
    var builder = try click.CommandBuilder.init("failure");
    defer builder.deinit();
    var adapter = try click.CallbackAdapter.init(failingCallback);
    defer adapter.deinit();
    try builder.setCallback(&adapter);
    var command = try builder.finish();
    defer command.deinit();
    var result = try command.invoke(allocator, .{
        .program_name = "failure",
        .argv = &.{},
        .environment = &.{.{ .key = "ONLY_EXPLICIT", .value = "yes" }},
        .logical_cwd = "/logical",
    });
    defer result.deinit();
    try std.testing.expectEqual(click.Outcome.failure, try result.outcome());
    try std.testing.expectEqual(@as(u64, 0), try result.eventCount());
    const stdout = try result.stdout(allocator);
    defer allocator.free(stdout);
    try std.testing.expectEqual(@as(usize, 0), stdout.len);
}

test "finished graph retains callback and final release drops on releasing thread" {
    var probe = ThreadDropProbe{};
    var builder = try click.CommandBuilder.init("retained");
    defer builder.deinit();
    var adapter = try click.CallbackAdapter.initOwned(
        ThreadDropState,
        .{ .observer = &probe },
        struct {
            fn invoke(_: *ThreadDropState, context: click.CallbackContext) !click.CallbackResult {
                return nullCallback(context);
            }
        }.invoke,
        threadDrop,
    );
    try builder.setCallback(&adapter);
    adapter.deinit();
    try std.testing.expectEqual(@as(usize, 0), probe.drops);
    var command = try builder.finish();
    const main_thread = std.Thread.getCurrentId();
    const thread = try std.Thread.spawn(.{}, struct {
        fn release(owner: *click.Command) void {
            owner.deinit();
        }
    }.release, .{&command});
    thread.join();
    try std.testing.expect(command.handle == null);
    try std.testing.expectEqual(@as(usize, 1), probe.drops);
    try std.testing.expect(probe.thread_id != null);
    try std.testing.expect(probe.thread_id.? != main_thread);
}

test "scoped tokens reject stale and wrong-thread use and result retains graph" {
    const allocator = std.testing.allocator;
    var observer = ScopeObserver{};
    var builder = try click.CommandBuilder.init("scoped");
    defer builder.deinit();
    var adapter = try click.CallbackAdapter.initOwned(
        ScopeState,
        .{ .observer = &observer },
        scopedCallback,
        scopedDrop,
    );
    try builder.setCallback(&adapter);
    adapter.deinit();
    var command = try builder.finish();
    var result = try command.invoke(allocator, .{ .program_name = "scoped", .argv = &.{} });
    command.deinit();
    try std.testing.expectEqual(@as(usize, 0), observer.drops);
    try std.testing.expect(observer.ordinary_reentry_rejected);
    try std.testing.expect(observer.wrong_thread_rejected);
    try std.testing.expectError(error.InvalidState, observer.stale.?.write(.stdout, "stale"));
    try std.testing.expectEqual(click.Outcome.completed, try result.outcome());
    try std.testing.expectEqual(@as(u64, 1), try result.eventCount());
    const stdout = try result.stdout(allocator);
    defer allocator.free(stdout);
    try std.testing.expectEqualStrings("committed\n", stdout);
    var value = try result.copyValue();
    defer value.deinit();
    try std.testing.expectEqual(click.ValueTag.null_value, try value.tag());
    value.deinit();
    result.deinit();
    try std.testing.expectEqual(@as(usize, 1), observer.drops);
}

test "first callback sink error poisons later writes" {
    const allocator = std.testing.allocator;
    var observer = PoisonObserver{};
    var builder = try click.CommandBuilder.init("poison");
    defer builder.deinit();
    var adapter = try click.CallbackAdapter.initOwned(
        PoisonState,
        .{ .observer = &observer },
        poisonCallback,
        null,
    );
    defer adapter.deinit();
    try builder.setCallback(&adapter);
    var command = try builder.finish();
    defer command.deinit();
    var result = try command.invoke(allocator, .{
        .program_name = "poison",
        .argv = &.{},
        .output_events = 4,
        .output_bytes = 4,
    });
    defer result.deinit();
    try std.testing.expect(observer.first_limit);
    try std.testing.expect(observer.second_limit);
    try std.testing.expectEqual(click.Outcome.failure, try result.outcome());
    try std.testing.expectEqual(@as(u64, 0), try result.eventCount());
}

test "invalid callback exit is contained as a failed invocation" {
    const allocator = std.testing.allocator;
    var builder = try click.CommandBuilder.init("invalid-exit");
    defer builder.deinit();
    var adapter = try click.CallbackAdapter.init(invalidExitCallback);
    defer adapter.deinit();
    try builder.setCallback(&adapter);
    var command = try builder.finish();
    defer command.deinit();
    var result = try command.invoke(allocator, .{ .program_name = "invalid-exit", .argv = &.{} });
    defer result.deinit();
    try std.testing.expectEqual(click.Outcome.failure, try result.outcome());
    try std.testing.expectEqual(@as(u64, 0), try result.eventCount());
}
