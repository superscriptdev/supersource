using System;
using System.IO;
using System.Text;
using Supersource.Cli;
using Supersource.Format;
using Supersource.Kinds;
using Xunit;

namespace Supersource.Cli.Tests;

/// <summary>
/// A reference to a node in another source, written as `cat` prints one: a `dependency` naming the
/// source and an `external-ref` naming the node there, with `--of-->` to the dependency. §5.1 gives
/// a source an identity, so the reference survives the file moving; `deps` reads these nodes and
/// resolution follows them.
/// </summary>
public class Spec_Extern : IDisposable
{
    readonly string dir;

    public Spec_Extern()
    {
        dir = Path.Combine(Path.GetTempPath(), "supersource-extern-" + Guid.NewGuid().ToString("N"));
        Directory.CreateDirectory(dir);
    }

    public void Dispose()
    {
        if (Directory.Exists(dir)) Directory.Delete(dir, true);
    }

    static int Run(string[] args, out string output, out string errors)
    {
        TextWriter wasOut = Console.Out, wasError = Console.Error;
        StringWriter captured = new(), complaints = new();
        Console.SetOut(captured);
        Console.SetError(complaints);
        try
        {
            return Program.Main(args);
        }
        finally
        {
            Console.SetOut(wasOut);
            Console.SetError(wasError);
            output = captured.ToString();
            errors = complaints.ToString();
        }
    }

    string At(string name) => Path.Combine(dir, name);

    const string Identity = "0000000000000000000000000000beef";

    /// <summary>A source with a stated identity, so a reference can name it.</summary>
    string Target()
    {
        string path = At("lib.ss");
        Assert.Equal(0, Run(new[] { "new", path, "--root", "notes", "--label", "lib",
            "--identity", Identity }, out _, out _));
        return path;
    }

    /// <summary>
    /// A source of its own text kinds, built through <see cref="KindTable"/> as a library written
    /// in C# builds them: a root of the first kind, labelled <paramref name="label"/>, and the
    /// relation <paramref name="relation"/> when one is named.
    /// </summary>
    static void Library(string path, string label, string relation, params string[] kinds)
    {
        SourceFile file = SourceFile.Create();
        SourceBuild.MintIdentity(ref file.Src);
        SourceId library = file.Src.Identity;
        if (relation != null)
        {
            RelationId made = KindTable.InternRelation(ref file.Table, new QualifiedName(library, relation));
            KindTable.DefineRelation(ref file.Table, made, PayloadFormat.None);
        }
        KindId root = KindId.Unknown;
        foreach (string name in kinds)
        {
            KindId kind = KindTable.Intern(ref file.Table, new QualifiedName(library, name));
            KindTable.DefineSchema(ref file.Table, kind, StructuralFact.None, PayloadFormat.Text);
            if (root.IsUnknown) root = kind;
        }
        NodeId at = SourceBuild.AddRoot(ref file.Src, root);
        SourceBuild.SetPayload(ref file.Src, at, Encoding.UTF8.GetBytes(label));
        File.WriteAllBytes(path, SourceWrite.ToBytes(in file));
    }

    /// <summary>A source with a relation of its own, so an ordinary edge has something to mean.</summary>
    string Importer(string name = "importer.ss")
    {
        string path = At(name);
        Library(path, "importer", "uses", "notes", "note");
        return path;
    }

    /// <summary>
    /// The root's line as `cat` prints it, then <paramref name="lines"/> under it after the
    /// children it has, which `...` keeps.
    /// </summary>
    static string Under(string file, string lines, string first = "")
    {
        Assert.Equal(0, Run(new[] { "cat", file, "n0" }, out string printed, out _));
        foreach (string line in printed.Split('\n'))
        {
            string trimmed = line.TrimEnd('\r', ' ');
            if (trimmed.EndsWith(" n0") && !trimmed.StartsWith(" ")) return trimmed + "\n" + first + "  ...\n" + lines;
        }
        throw new InvalidOperationException("cat printed no root line: " + printed);
    }

    /// <summary>An external reference to <paramref name="node"/>, named `@<paramref name="name"/>`, of the dependency `@lib`.</summary>
    static string Reference(long node, string name = "far") =>
        "  external-ref  {node " + node + "}  @" + name + "\n    --of--> @lib\n";

    /// <summary>The dependency `@lib`, on <paramref name="source"/> at <paramref name="hash"/>, found at <paramref name="locator"/>.</summary>
    static string Dependency(string hash = null, string locator = "", string source = Identity) =>
        "  dependency  {source " + source + ", hash " + (hash ?? new string('0', 64)) + "} \""
        + locator + "\"  @lib\n";

    static int Put(string file, string lines, out string said, out string errors, string first = "") =>
        Run(new[] { "put", file, "--text", Under(file, lines, first) }, out said, out errors);

    [Fact]
    public void An_authored_reference_resolves_against_its_target()
    {
        string target = Target();
        string importer = Importer();

        Assert.Equal(0, Put(importer, Reference(0, "lib_root") + Dependency(locator: "lib.ss"), out _, out string errors));
        Assert.Equal("", errors);

        Assert.Equal(0, Run(new[] { "deps", importer, target }, out string said, out _));
        Assert.Contains("bound", said);
        Assert.Contains("0 unresolved", said);
    }

    /// <summary>A tool of the format's table, called as an agent's call reaches it: its arguments become the verb's argv.</summary>
    static string Tool(string name, params (string Name, string Value)[] arguments)
    {
        Assert.True(Mcp.Find(Mcp.Tools(), name, out McpTool tool));
        string[] argv = Mcp.Argv(in tool, wanted =>
        {
            foreach (var (key, value) in arguments) if (key == wanted) return value;
            return null;
        }, out string why);
        Assert.True(argv != null, why);
        string said = Mcp.Call(Program.Main, argv, out bool ok);
        Assert.True(ok, said);
        return said;
    }

    [Fact]
    public void The_deps_tool_resolves_against_the_libraries_it_is_given()
    {
        string target = Target();
        string importer = Importer();
        Assert.Equal(0, Put(importer, Reference(0) + Dependency(), out _, out _));

        string said = Tool("source.deps", ("file", importer), ("libs", target));
        Assert.Contains("0 unresolved", said);
    }

    [Fact]
    public void The_put_tool_seeds_kinds_from_another_source()
    {
        string importer = Importer();
        string kinds = At("kinds.ss");
        Library(kinds, "catalogue", null, "catalogue", "card");

        Tool("source.put", ("file", importer), ("text", Under(importer, "  card  \"seeded\"\n")), ("kinds", kinds));

        Assert.Equal(0, Run(new[] { "find", importer, "card" }, out string found, out _));
        Assert.Contains("seeded", found);
    }

    [Fact]
    public void An_unresolved_reference_is_named_in_the_formats_words()
    {
        string importer = Importer();
        Assert.Equal(0, Put(importer, Reference(0) + Dependency(), out _, out _));

        Assert.Equal(0, Run(new[] { "deps", importer }, out string said, out _));
        Assert.Contains("1 unresolved", said);
        Assert.DoesNotContain("hole", said, StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public void A_reference_with_no_target_present_is_a_hole_not_an_error()
    {
        // §6: an unresolved reference is a valid source that says what is missing.
        string importer = Importer();
        Assert.Equal(0, Put(importer, Reference(0) + Dependency(), out _, out _));

        Assert.Equal(0, Run(new[] { "deps", importer }, out string said, out _));
        Assert.Contains("1 cross-source reference", said);
    }

    [Fact]
    public void The_document_still_says_what_its_own_nodes_are()
    {
        // `put` knows the format's own kinds, and the file embeds the schemas of the kinds its
        // nodes use (§4.5).
        string importer = Importer();
        Assert.Equal(0, Put(importer, Reference(0) + Dependency(), out _, out _));

        Assert.Equal(0, Run(new[] { "stat", importer }, out string said, out _));
        Assert.Contains("uninterpretable  0", said);

        Assert.Equal(0, Run(new[] { "kinds", importer }, out string carried, out _));
        Assert.Contains("external-ref", carried);
    }

    [Fact]
    public void An_ordinary_edge_points_at_the_handle()
    {
        // Ordinary local edges point at these nodes: a reference across sources is drawn
        // exactly as one within a source.
        string importer = Importer();
        Assert.Equal(0, Put(importer, Reference(0, "lib_root") + Dependency(), out string said, out string errors,
            first: "  --uses--> @lib_root\n"));
        Assert.Equal("", errors);
        Assert.Contains("Connect", said);

        Assert.Equal(0, Run(new[] { "refs", importer, "n1" }, out string referrers, out _));
        Assert.Contains("n0", referrers);
    }

    [Fact]
    public void A_hash_is_carried_and_a_malformed_one_is_refused()
    {
        string importer = Importer();
        string good = new string('a', 64);

        Assert.Equal(0, Put(importer, Reference(0) + Dependency(hash: good), out _, out _));

        // The address is the dependency's, printed as the bytes it is.
        Assert.Equal(0, Run(new[] { "find", importer, "dependency" }, out string found, out _));
        Assert.Contains("hash " + good, found);
        Assert.Contains("source " + Identity, found);

        string other = Importer("other.ss");
        byte[] before = File.ReadAllBytes(other);
        Assert.Equal(1, Put(other, Reference(0) + Dependency(hash: new string('a', 62)), out _, out string errors));
        Assert.Contains("64 hex digits", errors);
        Assert.Equal(before, File.ReadAllBytes(other));
    }

    [Fact]
    public void An_unminted_source_cannot_be_referred_to()
    {
        // All zeroes is `SourceId.None`: legal for a source nobody points at (§5.1), and never
        // a target.
        string importer = Importer();
        Assert.Equal(1, Put(importer, Reference(0) + Dependency(source: new string('0', 32)),
            out _, out string errors));
        Assert.Contains("unminted", errors);
    }

    [Fact]
    public void References_into_one_source_share_its_dependency()
    {
        string importer = Importer();
        Assert.Equal(0, Put(importer, Reference(0, "first") + Reference(1, "second") + Dependency(),
            out _, out string errors));
        Assert.Equal("", errors);

        Assert.Equal(0, Run(new[] { "find", importer, "dependency" }, out string found, out _));
        Assert.Contains("1 node(s)", found);
        Assert.Equal(0, Run(new[] { "deps", importer }, out string said, out _));
        Assert.Contains("2 cross-source reference", said);
    }
}
