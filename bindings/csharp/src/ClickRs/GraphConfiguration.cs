namespace ClickRs;

/// <summary>A presence-bearing optional text update.</summary>
public readonly record struct ClickOptionalText
{
    private ClickOptionalText(bool isSpecified, string? value)
    {
        IsSpecified = isSpecified;
        Value = value;
    }

    /// <summary>Whether this update should be applied.</summary>
    public bool IsSpecified { get; }

    /// <summary>The new value, or <see langword="null"/> to clear it.</summary>
    public string? Value { get; }

    /// <summary>Leaves the current value unchanged.</summary>
    public static ClickOptionalText Unspecified => default;

    /// <summary>Clears the current optional value.</summary>
    public static ClickOptionalText Clear => new(true, null);

    /// <summary>Replaces the current value, preserving an explicitly empty string.</summary>
    public static ClickOptionalText From(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        return new(true, value);
    }
}

/// <summary>One atomic update to a command's A1 configuration.</summary>
public sealed record ClickCommandConfig
{
    public ClickOptionalText Help { get; init; }
    public ClickOptionalText Epilog { get; init; }
    public ClickOptionalText ShortHelp { get; init; }
    public ClickOptionalText Deprecated { get; init; }
    public string? OptionsMetavar { get; init; }
    public bool? AddHelpOption { get; init; }
    public bool? NoArgsIsHelp { get; init; }
    public bool? Hidden { get; init; }
    public bool? AllowExtraArgs { get; init; }
    public bool? AllowInterspersedArgs { get; init; }
    public bool? IgnoreUnknownOptions { get; init; }
}

/// <summary>One atomic update to a group or collection's A1 configuration.</summary>
public sealed record ClickGroupConfig
{
    public ClickOptionalText Help { get; init; }
    public ClickOptionalText Epilog { get; init; }
    public ClickOptionalText ShortHelp { get; init; }
    public ClickOptionalText Deprecated { get; init; }
    public ClickOptionalText SubcommandMetavar { get; init; }
    public bool? AddHelpOption { get; init; }
    public bool? NoArgsIsHelp { get; init; }
    public bool? Hidden { get; init; }
    public bool? Chain { get; init; }
    public bool? InvokeWithoutCommand { get; init; }
    public bool? SubcommandRequired { get; init; }
}

/// <summary>An atomic child registration with a primary name and owned aliases.</summary>
public sealed record ClickCommandRegistration
{
    public ClickCommandRegistration(string name, params string[] aliases)
    {
        ArgumentNullException.ThrowIfNull(name);
        ArgumentNullException.ThrowIfNull(aliases);
        if (aliases.Length > NativeConstants.GraphMaxChildren)
        {
            throw new ArgumentOutOfRangeException(nameof(aliases), "Alias count exceeds the frozen graph limit.");
        }
        if (aliases.Any(alias => alias is null))
        {
            throw new ArgumentException("Aliases cannot contain null.", nameof(aliases));
        }
        Name = name;
        Aliases = Array.AsReadOnly((string[])aliases.Clone());
    }

    public string Name { get; }
    public IReadOnlyList<string> Aliases { get; }
}
