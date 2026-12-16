using System;
using System.IO;
using System.Text;
using Supersource.Cli;
using Supersource.Format;
using Supersource.Kinds;
using Xunit;

namespace Supersource.Cli.Tests;

/// <summary>
/// `new`: creating a document, seeded with the kinds of a library. A library declares its kinds in
/// text or in C#; these tests build theirs through <see cref="KindTable"/>, as a C# library does.
/// </summary>
public class Spec_Declaring : IDisposable
{
    readonly string dir;

    public Spec_Declaring()
    {
        dir = Path.Combine(Path.GetTempPath(), "supersource-declaring-" + Guid.NewGuid().ToString("N"));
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

    string At(string name)
    {
        return Path.Combine(dir, name);
    }

    /// <summary>
    /// A library of its own kinds, and of <paramref name="relation"/> when one is named, under a
    /// root `notes` labelled by the file's name. Each kind is named by its library and its label,
    /// as a library written in C# names one.
    /// </summary>
    string Library(string name, string relation, params (string Name, StructuralFact Facts, PayloadFormat Payload)[] kinds)
    {
        string path = At(name);
        SourceFile file = SourceFile.Create();
        SourceBuild.MintIdentity(ref file.Src);
        SourceId library = file.Src.Identity;
        if (relation != null)
        {
            RelationId made = KindTable.InternRelation(ref file.Table, new QualifiedName(library, relation));
            KindTable.DefineRelation(ref file.Table, made, PayloadFormat.None);
        }
        foreach (var (kind, facts, payload) in kinds)
        {
            KindId made = KindTable.Intern(ref file.Table, new QualifiedName(library, kind));
            KindTable.DefineSchema(ref file.Table, made, facts, payload);
        }
        KindId notes = KindTable.Intern(ref file.Table, new QualifiedName(library, "notes"));
        KindTable.DefineSchema(ref file.Table, notes, StructuralFact.None, PayloadFormat.Text);
        NodeId root = SourceBuild.AddRoot(ref file.Src, notes);
        SourceBuild.SetPayload(ref file.Src, root, Encoding.UTF8.GetBytes(Path.GetFileNameWithoutExtension(name)));
        File.WriteAllBytes(path, SourceWrite.ToBytes(in file));
        return path;
    }

    /// <summary>Four prose-shaped kinds and a relation of the library's own.</summary>
    string Library() => Library("prose.ss", "documents",
        ("article", StructuralFact.ChildOrderSignificant, PayloadFormat.Text),
        ("section", StructuralFact.None, PayloadFormat.Text),
        ("paragraph", StructuralFact.ChildOrderSignificant, PayloadFormat.Text),
        ("rule", StructuralFact.None, PayloadFormat.None));

    // ---- new ---------------------------------------------------------------------------------

    [Fact]
    public void New_creates_a_document_rooted_at_the_named_kind()
    {
        string path = At("one.ss");
        Assert.Equal(0, Run(new[] { "new", path, "--root", "notes", "--label", "start" },
            out string said, out string errors));

        Assert.Equal("", errors);
        Assert.Contains("root       n0  notes", said);
        Assert.True(File.Exists(path));

        Assert.Equal(0, Run(new[] { "cat", path }, out string graph, out _));
        Assert.Contains("start", graph);
    }

    [Fact]
    public void New_embeds_the_schemas_it_needs()
    {
        // Asked of the file: the root's kind is the document's own, so only its embedded
        // schema says what it is.
        string path = At("one.ss");
        Run(new[] { "new", path, "--root", "notes" }, out _, out _);

        Assert.Equal(0, Run(new[] { "kinds", path }, out string carried, out _));
        Assert.Contains("notes", carried);

        Assert.Equal(0, Run(new[] { "sections", path }, out string sections, out _));
        Assert.DoesNotContain("unknown", sections.ToLowerInvariant());
    }

    [Fact]
    public void New_refuses_an_existing_destination_unless_forced()
    {
        string path = At("one.ss");
        Run(new[] { "new", path, "--root", "notes" }, out _, out _);

        Assert.Equal(3, Run(new[] { "new", path, "--root", "notes" }, out _, out string errors));
        Assert.Contains("exists", errors);

        Assert.Equal(0, Run(new[] { "new", path, "--root", "notes", "--force" }, out _, out _));
    }

    [Fact]
    public void An_identity_is_minted_unless_one_is_given()
    {
        // §5.1: a minted identity lets a reference to the document survive the file moving.
        // The explicit form is for a library whose consumers pin it.
        string one = At("one.ss");
        string two = At("two.ss");
        Run(new[] { "new", one, "--root", "notes" }, out string first, out _);
        Run(new[] { "new", two, "--root", "notes" }, out string second, out _);
        Assert.NotEqual(Identity(first), Identity(second));

        string fixed_ = At("three.ss");
        Run(new[] { "new", fixed_, "--root", "notes", "--identity", "00000000000000000000000000000abc" },
            out string stated, out _);
        Assert.Contains("abc", Identity(stated));
    }

    static string Identity(string said)
    {
        foreach (string line in said.Split('\n'))
        {
            if (line.StartsWith("source", StringComparison.Ordinal)) return line.Trim();
        }

        return "";
    }

    [Fact]
    public void A_label_needs_a_root_that_can_hold_text()
    {
        // A rule carries no payload, so a label on it would be bytes its schema says are not
        // there.
        string library = Library();
        Assert.Equal(1, Run(new[] { "new", At("one.ss"), "--root", "rule", "--kinds", library, "--label", "x" },
            out _, out string errors));
        Assert.Contains("text", errors);
        Assert.False(File.Exists(At("one.ss")));
    }

    [Fact]
    public void A_root_no_library_supplies_is_a_kind_of_the_documents_own()
    {
        // A data document needs no other library's kind to start from.
        string path = At("accounts.ss");
        Assert.Equal(0, Run(new[] { "new", path, "--root", "accounts", "--identity",
            "00000000000000000000000000000abc" }, out _, out _));

        Assert.Equal(0, Run(new[] { "kinds", path }, out string kinds, out _));
        Assert.Contains("accounts", kinds);
        Assert.Contains("00000000000000000000000000000abc", kinds);
    }

    [Fact]
    public void A_qualified_root_no_library_supplies_names_what_to_do_about_it()
    {
        Assert.Equal(1, Run(new[] { "new", At("one.ss"), "--root", "prose/article" }, out _, out string errors));
        Assert.Contains("prose/article", errors);
        Assert.False(File.Exists(At("one.ss")));
    }

    // ---- a library ---------------------------------------------------------------------------

    [Fact]
    public void A_library_carries_its_kinds_and_relations_without_a_node_for_them()
    {
        // A source's own kinds are written with it, so a library needs no node of them.
        string path = Library();

        foreach (string kind in new[] { "article", "section", "paragraph" })
        {
            Assert.Equal(0, Run(new[] { "find", path, kind }, out string found, out _));
            Assert.Contains("0 node(s)", found);
        }

        // A build that compiled no kind library reads them back out of the file.
        Assert.Equal(0, Run(new[] { "kinds", path }, out string carried, out _));
        Assert.Contains("paragraph", carried);
        Assert.Contains("ChildOrderSignificant", carried);
        Assert.Contains("relation documents", carried);
    }

    [Fact]
    public void Elements_and_fields_are_read_back_from_the_file()
    {
        var vertex = PayloadElement.Of(16,
            PayloadField.Of("position", PayloadScalar.F32, 0, 3),
            PayloadField.Of("visible", PayloadScalar.Bool, 12));
        var header = PayloadElement.Of(4, PayloadField.Of("count", PayloadScalar.U32, 0));
        string path = Library("mesh.ss", null,
            ("count", StructuralFact.None, PayloadFormat.One(PayloadScalar.U32)),
            ("vertices", StructuralFact.None, PayloadFormat.Many(vertex, header)));

        Assert.Equal(0, Run(new[] { "kinds", path }, out string carried, out string errors));
        Assert.Equal("", errors);
        Assert.Contains("one u32", carried);
        Assert.Contains("many {position f32×3 @0, visible bool @12} 16 after {count u32 @0} 4", carried);
    }

    // ---- the round trip ----------------------------------------------------------------------

    [Fact]
    public void A_declared_kind_survives_into_a_fresh_document()
    {
        // A kind reaches a second document through a file: a build that compiled no kind
        // library reads it back by name, with its facts and payload format, the §22 stranger
        // applied to a kind rather than to a node.
        string library = Library();
        string document = At("doc.ss");

        Assert.Equal(0, Run(new[] { "new", document, "--root", "article", "--kinds", library,
            "--label", "On Formats" }, out string said, out string errors));
        Assert.Equal("", errors);
        Assert.Contains("seeded from", said);
        // new names the kinds it seeded by their labels.
        Assert.Contains("article", said.Split('\n')[0]);
        Assert.Contains("root       n0  article", said);

        Assert.Equal(0, Run(new[] { "stat", document }, out string stat, out _));
        Assert.Contains("uninterpretable  0", stat);
        // A library written in C# names a kind by its library and label, so its identity is made
        // from the label.
        Assert.Matches(@"kinds +\d+ named, \d+ known by their label alone", stat);

        Assert.Equal(0, Run(new[] { "kinds", document }, out string carried, out _));
        Assert.Contains("article", carried);
        Assert.Contains("ChildOrderSignificant", carried);
        Assert.Contains("text", carried);

        // The document names the relations its links use, and it has none yet: a kind lists no
        // relations to carry one in (Quire docs/proposals/101, decision 5).
        Assert.DoesNotContain("relation documents", carried);
    }
}
