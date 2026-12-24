using ClickRs;
using System.Text.Json;

ClickAbiVersion abi = ClickAbi.Validate();
using ClickCommandBuilder greetBuilder = ClickCommandBuilder.Create("greet")
    .Configure(new ClickCommandConfig
    {
        Help = ClickOptionalText.From("Emit a greeting."),
        ShortHelp = ClickOptionalText.From("Greet somebody."),
    })
    .BoolOption("--shout", "Uppercase the greeting.")
    .StringArgument("name", "Name to greet.")
    .Callback(context =>
    {
        context.WriteStdout("hello\n");
        context.WriteStderr("note\n");
        return ClickCallbackResult.String("callback-value");
    });
using ClickCommand greet = greetBuilder.Finish();

using ClickCommandBuilder exitBuilder = ClickCommandBuilder.Create("exit")
    .Callback(context =>
    {
        context.WriteStdout("exit\n");
        return ClickCallbackResult.Exit(19);
    });
using ClickCommand exit = exitBuilder.Finish();

using ClickGroupBuilder rootBuilder = ClickGroupBuilder.Create("bindings-core")
    .Configure(new ClickGroupConfig
    {
        Help = ClickOptionalText.From("Binding-safe graph."),
        SubcommandMetavar = ClickOptionalText.From("ACTION [ARGS]..."),
    })
    .Register(greet, new ClickCommandRegistration("greet", "hi"))
    .Command(exit);
using ClickCommand root = rootBuilder.Finish();

using ClickInvocationResult completed = root.Invoke(new ClickInvocation
{
    ProgramName = "bindings-core",
    Arguments = ["greet", "--shout", "Ada"],
    Environment = new Dictionary<string, string> { ["CLICK_CANONICAL"] = "explicit" },
    LogicalCwd = "/workspace",
});
using ClickValue value = completed.CompletedValue();

using ClickInvocationResult help = root.Invoke(new ClickInvocation
{
    ProgramName = "bindings-core",
    Arguments = ["--help"],
    Environment = new Dictionary<string, string>(),
    LogicalCwd = "/workspace",
});

using ClickInvocationResult error = root.Invoke(new ClickInvocation
{
    ProgramName = "bindings-core",
    Arguments = ["missing"],
    Environment = new Dictionary<string, string>(),
    LogicalCwd = "/workspace",
});

using ClickInvocationResult exited = root.Invoke(new ClickInvocation
{
    ProgramName = "bindings-core",
    Arguments = ["exit"],
    Environment = new Dictionary<string, string>(),
    LogicalCwd = "/workspace",
});

Console.WriteLine(JsonSerializer.Serialize(new
{
    abi = $"{abi.AbiMajor}.{abi.AbiMinor}",
    rootId = root.RootId,
    commandSnapshotBytes = root.Snapshot().Length,
    outcome = completed.Outcome.ToString(),
    value = value.AsString(),
    stdout = completed.StdoutText,
    stderr = completed.StderrText,
    events = completed.Events.Select(item => new { item.Sequence, stream = item.Stream.ToString(), item.Text }),
    help = help.Outcome.ToString(),
    helpSnapshotBytes = help.Snapshot().Length,
    error = error.Outcome.ToString(),
    errorSnapshotBytes = error.Snapshot().Length,
    explicitExit = exited.Outcome.ToString(),
    exitCode = exited.ExitCode,
}));
