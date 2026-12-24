using ClickRs;

ClickAbi.Validate();
using ClickCommandBuilder leafBuilder = ClickCommandBuilder.Create("consumer")
    .Configure(new ClickCommandConfig
    {
        Help = ClickOptionalText.From("Packaged command."),
        AddHelpOption = true,
    })
    .Callback(context =>
    {
        context.WriteStdout("package\n");
        return ClickCallbackResult.Integer(91);
    });
using ClickCommand leaf = leafBuilder.Finish();
using ClickGroupBuilder rootBuilder = ClickGroupBuilder.Create("package-root")
    .Configure(new ClickGroupConfig
    {
        Help = ClickOptionalText.From("Packaged group."),
        AddHelpOption = true,
    })
    .Register(leaf, new ClickCommandRegistration("run", "r"));
using ClickCommand command = rootBuilder.Finish();
using ClickInvocationResult result = command.Invoke(new ClickInvocation
{
    ProgramName = "package-root",
    Arguments = ["r"],
    Environment = new Dictionary<string, string> { ["SOURCE"] = "package" },
    LogicalCwd = "/consumer",
});
using ClickValue value = result.CompletedValue();
Console.Write($"{result.Outcome}:{value.AsInteger()}:{result.StdoutText}");
