using System;
using System.IO;
using Supersource.Cli;
using Xunit;

namespace Supersource.Cli.Tests;

/// <summary>`find` over one source and over folders: the line that matched, and where it stands.</summary>
public class Spec_Find : IDisposable
{
    readonly string dir = Path.Combine(Path.GetTempPath(), "supersource-find-" + Guid.NewGuid().ToString("N"));

    public Spec_Find() => Directory.CreateDirectory(Path.Combine(dir, "inner"));

    public void Dispose() => Directory.Delete(dir, true);

    static int Run(out string output, params string[] args)
    {
        TextWriter wasOut = Console.Out, wasError = Console.Error;
        var captured = new StringWriter();
        Console.SetOut(captured);
        Console.SetError(captured);
        try { return Program.Main(args); }
        finally
        {
            Console.SetOut(wasOut);
            Console.SetError(wasError);
            output = captured.ToString();
        }
    }

    [Fact]
    public void A_folder_is_searched_and_a_match_says_where_it_stands()
    {
        string vec = Path.Combine(AppContext.BaseDirectory, "fixtures", "vec.ss");
        File.Copy(vec, Path.Combine(dir, "a.ss"));
        File.Copy(vec, Path.Combine(dir, "inner", "b.ss"));
        File.WriteAllText(Path.Combine(dir, "stray.ss"), "not a source");

        Assert.Equal(0, Run(out string one, "find", Path.Combine(dir, "a.ss"), "function", "ADD"));
        Assert.Contains("\"add\"", one);
        Assert.Contains("1 node(s)", one);

        Assert.Equal(0, Run(out string all, "find", dir, "function", "add"));
        Assert.Contains("a.ss", all);
        Assert.Contains("inner/b.ss", all);
        Assert.Contains("2 node(s) in 2 of 2 source(s)", all);
        Assert.Contains("not read", all);

        // A match names what it is in, and what it is about.
        Assert.Equal(0, Run(out string doc, "find", Path.Combine(dir, "a.ss"), "doc", "two numbers"));
        Assert.Contains("\"sums two numbers\"  in vec  about add", doc);

        Assert.Equal(0, Run(out string any, "find", Path.Combine(dir, "a.ss"), "any", "add"));
        Assert.Contains("function", any);
        Assert.Equal(2, Run(out _, "find", Path.Combine(dir, "nowhere"), "any", "add"));
    }
}
