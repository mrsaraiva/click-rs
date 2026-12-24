const std = @import("std");

const native_archive_option = "click-ffi-static";
const native_include_option = "click-ffi-include-dir";
const frozen_header_sha256 = [_]u8{
    0x0d, 0x15, 0x73, 0xd1, 0x54, 0x26, 0xde, 0x95,
    0x68, 0x2b, 0x0b, 0x02, 0x06, 0xb9, 0x45, 0x3f,
    0x3c, 0xac, 0x5c, 0x73, 0xf4, 0x50, 0x78, 0x1f,
    0xee, 0xb3, 0x09, 0xf2, 0x23, 0xdf, 0xb1, 0x87,
};

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize = b.standardOptimizeOption(.{});

    const include_dir_text = b.option(
        []const u8,
        native_include_option,
        "Directory containing the generated click.h header",
    ) orelse defaultIncludeDir(b);
    const archive_text = b.option(
        []const u8,
        native_archive_option,
        "Exact target-matching click-ffi static archive",
    ) orelse defaultArchive(target);

    const include_dir = absoluteFromBuildRoot(b, include_dir_text);
    const archive = absoluteFromBuildRoot(b, archive_text);
    const header = b.pathJoin(&.{ include_dir, "click.h" });
    requireFile(b, header, native_include_option);
    requireFrozenHeader(b, header);
    requireFile(b, archive, native_archive_option);

    const click_module = b.addModule("click", .{
        .root_source_file = b.path("src/click.zig"),
        .target = target,
        .optimize = optimize,
    });
    configureNative(click_module, include_dir, archive, target);

    const tests_module = b.createModule(.{
        .root_source_file = b.path("tests/click_test.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{.{ .name = "click", .module = click_module }},
    });
    const tests = b.addTest(.{
        .name = "click-zig-tests",
        .root_module = tests_module,
    });
    const run_tests = b.addRunArtifact(tests);
    const test_step = b.step("test", "Build and run the Zig binding tests");
    test_step.dependOn(&run_tests.step);

    const demo_module = b.createModule(.{
        .root_source_file = b.path("examples/demo.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{.{ .name = "click", .module = click_module }},
    });
    const demo = b.addExecutable(.{
        .name = "click-zig-demo",
        .root_module = demo_module,
    });
    const run_demo = b.addRunArtifact(demo);
    if (b.args) |args| run_demo.addArgs(args);
    const example_step = b.step("example", "Build and run the Zig binding demo");
    example_step.dependOn(&run_demo.step);

    const module_check = b.addTest(.{
        .name = "click-zig-module-check",
        .root_module = click_module,
    });
    const run_module_tests = b.addRunArtifact(module_check);
    test_step.dependOn(&run_module_tests.step);
    const check_step = b.step("check", "Compile the binding and demo without running them");
    check_step.dependOn(&module_check.step);
    check_step.dependOn(&demo.step);
    b.default_step.dependOn(check_step);

    const package_command = b.addSystemCommand(&.{
        "sh",
        b.pathFromRoot("package.sh"),
        b.getInstallPath(.prefix, "click-zig-a1.tar.gz"),
    });
    const package_step = b.step("package", "Create the deterministic A1 Zig source package");
    package_step.dependOn(&package_command.step);

    const verify_native_command = b.addSystemCommand(&.{
        "sh",
        b.pathFromRoot("verify-native.sh"),
        archive,
    });
    const verify_native_step = b.step(
        "verify-native",
        "Verify the exact 48-symbol A1 inventory in a native archive",
    );
    verify_native_step.dependOn(&verify_native_command.step);
}

fn configureNative(
    module: *std.Build.Module,
    include_dir: []const u8,
    archive: []const u8,
    target: std.Build.ResolvedTarget,
) void {
    module.addIncludePath(.{ .cwd_relative = include_dir });
    module.addObjectFile(.{ .cwd_relative = archive });
    module.linkSystemLibrary("c", .{});

    switch (target.result.os.tag) {
        .linux => {
            module.linkSystemLibrary("gcc_s", .{});
            module.linkSystemLibrary("util", .{});
            module.linkSystemLibrary("rt", .{});
            module.linkSystemLibrary("pthread", .{});
            module.linkSystemLibrary("m", .{});
            module.linkSystemLibrary("dl", .{});
        },
        .macos => {
            module.linkSystemLibrary("System", .{});
            module.linkSystemLibrary("m", .{});
            module.linkFramework("CoreFoundation", .{});
            module.linkFramework("Security", .{});
        },
        .windows => {
            module.linkSystemLibrary("advapi32", .{});
            module.linkSystemLibrary("bcrypt", .{});
            module.linkSystemLibrary("cfgmgr32", .{});
            module.linkSystemLibrary("dbghelp", .{});
            module.linkSystemLibrary("gdi32", .{});
            module.linkSystemLibrary("kernel32", .{});
            module.linkSystemLibrary("ntdll", .{});
            module.linkSystemLibrary("user32", .{});
            module.linkSystemLibrary("userenv", .{});
            module.linkSystemLibrary("ws2_32", .{});
        },
        else => {},
    }
}

fn defaultIncludeDir(b: *std.Build) []const u8 {
    const packaged_header = b.pathFromRoot("include/click.h");
    return if (fileExists(b, packaged_header)) "include" else "../../ffi/include";
}

fn defaultArchive(target: std.Build.ResolvedTarget) []const u8 {
    if (!target.query.isNative()) {
        std.debug.print(
            "click Zig bindings: cross-target builds require -D{s}=<path>\n",
            .{native_archive_option},
        );
        std.process.exit(1);
    }
    return if (target.result.os.tag == .windows)
        "../../target/release/click_ffi.lib"
    else
        "../../target/release/libclick_ffi.a";
}

fn absoluteFromBuildRoot(b: *std.Build, path: []const u8) []const u8 {
    return if (std.fs.path.isAbsolute(path)) path else b.pathFromRoot(path);
}

fn requireFile(b: *std.Build, path: []const u8, option_name: []const u8) void {
    if (!fileExists(b, path)) {
        std.debug.print(
            "click Zig bindings: required file not found: {s}\npass -D{s}=<path>\n",
            .{ path, option_name },
        );
        std.process.exit(1);
    }
}

fn requireFrozenHeader(b: *std.Build, path: []const u8) void {
    const contents = std.fs.cwd().readFileAlloc(b.allocator, path, 2 * 1024 * 1024) catch |failure| {
        std.debug.print("click Zig bindings: cannot read frozen A1 header {s}: {s}\n", .{
            path,
            @errorName(failure),
        });
        std.process.exit(1);
    };
    defer b.allocator.free(contents);
    var actual: [32]u8 = undefined;
    std.crypto.hash.sha2.Sha256.hash(contents, &actual, .{});
    if (!std.mem.eql(u8, &actual, &frozen_header_sha256)) {
        std.debug.print(
            "click Zig bindings: click.h is not the frozen A1 contract; expected SHA-256 0d1573d15426de95682b0b0206b9453f3cac5c73f450781feeb309f223dfb187\n",
            .{},
        );
        std.process.exit(1);
    }
}

fn fileExists(b: *std.Build, path: []const u8) bool {
    _ = b;
    std.fs.cwd().access(path, .{}) catch return false;
    return true;
}
