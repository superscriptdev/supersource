using System;
using System.Text;
using Supersource.Format;
using Supersource.Kinds;
using Supersource.Resolve;
using Xunit;

namespace Supersource.Resolve.Tests;

public class Spec_Resolve
{
    static class Recipes
    {
        public static readonly SourceId Library = SourceId.Mint();

        public static readonly QualifiedName Book = new QualifiedName(Library, "book");
        public static readonly QualifiedName Recipe = new QualifiedName(Library, "recipe");
        public static readonly QualifiedName Ingredient = new QualifiedName(Library, "ingredient");
        public static readonly QualifiedName Step = new QualifiedName(Library, "step");
        public static readonly QualifiedName UseOf = new QualifiedName(Library, "use");

        public static readonly QualifiedName UsesName = new QualifiedName(Library, "uses");
        public static readonly QualifiedName NoteRelation = new QualifiedName(Library, "notes");
    }

    struct World
    {
        public Source Src;
        public KindTable Table;
        public TestKinds.Ids Boot;

        public KindId Book, Recipe, Ingredient, Step, Use;
        public RelationId Uses, Notes;

        public NodeId Root;
        public NodeId Salt;        // book-level ingredient
        public NodeId Cake;        // recipe (opens a scope)
        public NodeId Flour;       // cake-level ingredient
        public NodeId CakeSalt;    // shadows the book-level salt
        public NodeId CakeStep;    // step inside cake
        public NodeId Bread;       // sibling recipe
        public NodeId BreadStep;
    }

    static World Build()
    {
        World w = default;
        w.Table = TestKinds.CreateTable(out w.Boot);

        w.Book = KindTable.Intern(ref w.Table, Recipes.Book);
        w.Recipe = KindTable.Intern(ref w.Table, Recipes.Recipe);
        w.Ingredient = KindTable.Intern(ref w.Table, Recipes.Ingredient);
        w.Step = KindTable.Intern(ref w.Table, Recipes.Step);
        w.Use = KindTable.Intern(ref w.Table, Recipes.UseOf);
        w.Uses = KindTable.InternRelation(ref w.Table, Recipes.UsesName);
        w.Notes = KindTable.InternRelation(ref w.Table, Recipes.NoteRelation);

        KindTable.DefineSchema(ref w.Table, w.Book,
            StructuralFact.None, PayloadFormat.Text, default);
        KindTable.DefineSchema(ref w.Table, w.Recipe,
            StructuralFact.None, PayloadFormat.Text, default);
        KindTable.DefineSchema(ref w.Table, w.Ingredient,
            StructuralFact.None, PayloadFormat.Text, default);
        KindTable.DefineSchema(ref w.Table, w.Step,
            StructuralFact.None, PayloadFormat.Text, default);
        KindTable.DefineSchema(ref w.Table, w.Use,
            StructuralFact.None, PayloadFormat.None,
            new RelationId[] { w.Uses });

        w.Src = Source.Create(32);
        SourceBuild.MintIdentity(ref w.Src);

        w.Root = SourceBuild.AddRoot(ref w.Src, w.Book);
        Label(ref w.Src, w.Root, "pantry");

        w.Salt = SourceBuild.AddChild(ref w.Src, w.Root, w.Ingredient);
        Label(ref w.Src, w.Salt, "salt");

        w.Cake = SourceBuild.AddChild(ref w.Src, w.Root, w.Recipe);
        Label(ref w.Src, w.Cake, "cake");

        w.Flour = SourceBuild.AddChild(ref w.Src, w.Cake, w.Ingredient);
        Label(ref w.Src, w.Flour, "flour");

        w.CakeSalt = SourceBuild.AddChild(ref w.Src, w.Cake, w.Ingredient);
        Label(ref w.Src, w.CakeSalt, "salt");

        w.CakeStep = SourceBuild.AddChild(ref w.Src, w.Cake, w.Step);
        Label(ref w.Src, w.CakeStep, "mix");

        w.Bread = SourceBuild.AddChild(ref w.Src, w.Root, w.Recipe);
        Label(ref w.Src, w.Bread, "bread");

        w.BreadStep = SourceBuild.AddChild(ref w.Src, w.Bread, w.Step);
        Label(ref w.Src, w.BreadStep, "knead");

        return w;
    }

    static void Label(ref Source src, NodeId id, string text)
    {
        SourceBuild.SetPayload(ref src, id, Encoding.UTF8.GetBytes(text));
    }

    [Fact]
    public void A_reference_says_whether_it_is_bound_unbound_or_dangling()
    {
        World w = Build();
        NodeId use = SourceBuild.AddChild(ref w.Src, w.CakeStep, w.Use);
        SourceBuild.AddRef(ref w.Src, use, w.Uses, w.Flour);
        SourceBuild.AddUnboundRef(ref w.Src, use, w.Uses, Encoding.UTF8.GetBytes("sugar"));
        SourceBuild.AddRef(ref w.Src, use, w.Uses, w.Salt);

        Assert.Equal(RefState.Bound, SourceWalk.StateOf(in w.Src, SourceWalk.RefAt(in w.Src, use, 0)));
        Assert.Equal(RefState.Unbound, SourceWalk.StateOf(in w.Src, SourceWalk.RefAt(in w.Src, use, 1)));

        // Deletion means gone: what pointed at the node now points at nothing live.
        SourceBuild.Delete(ref w.Src, w.Salt);
        Assert.Equal(RefState.Dangling, SourceWalk.StateOf(in w.Src, SourceWalk.RefAt(in w.Src, use, 2)));

        // An id the source never gave out is only in a damaged file.
        Ref forged = Ref.Bound(w.Uses, new NodeId(w.Src.NodeCount + 10));
        Assert.Equal(RefState.OutOfRange, SourceWalk.StateOf(in w.Src, in forged));
    }

    [Fact]
    public void A_link_of_any_relation_may_leave_a_piece_of_any_kind()
    {
        World w = Build();

        NodeId use = SourceBuild.AddChild(ref w.Src, w.CakeStep, w.Use);
        SourceBuild.AddRef(ref w.Src, use, w.Uses, w.Flour);
        SourceBuild.AddRef(ref w.Src, use, w.Notes, w.Cake);

        Finding[] findings = null;
        Assert.Equal(0, RelationCheck.Check(in w.Src, in w.Table, ref findings));
    }

    [Fact]
    public void A_comment_on_a_paragraph_passes_and_its_relation_keeps_its_data_format()
    {
        // A comments family's link kept on a documents family's paragraph: neither family names
        // the other (Quire docs/proposals/101, decision 5).
        SourceId documents = SourceId.Mint();
        SourceId comments = SourceId.Mint();
        SourceFile file = SourceFile.Create(16);
        SourceBuild.MintIdentity(ref file.Src);

        KindId paragraph = KindTable.Intern(ref file.Table, new QualifiedName(documents, "paragraph"));
        KindId comment = KindTable.Intern(ref file.Table, new QualifiedName(comments, "comment"));
        RelationId commentsOn = KindTable.InternRelation(ref file.Table, new QualifiedName(comments, "comments_on"));
        KindTable.DefineSchema(ref file.Table, paragraph, StructuralFact.None, PayloadFormat.Text);
        KindTable.DefineSchema(ref file.Table, comment, StructuralFact.None, PayloadFormat.Text);
        PayloadFormat range = PayloadFormat.One(PayloadElement.Of(16,
            PayloadField.Of("start", PayloadScalar.I64, 0),
            PayloadField.Of("length", PayloadScalar.I64, 8)));
        KindTable.DefineRelation(ref file.Table, commentsOn, range);

        NodeId root = SourceBuild.AddRoot(ref file.Src, paragraph);
        SourceBuild.SetPayload(ref file.Src, root, Encoding.UTF8.GetBytes("some words of a paragraph"));
        NodeId note = SourceBuild.AddChild(ref file.Src, root, comment);
        byte[] address = new byte[16];
        address[0] = 5;
        address[8] = 5;
        SourceBuild.AddRef(ref file.Src, note, commentsOn, root, address);

        Finding[] findings = null;
        Assert.Equal(0, RelationCheck.Check(in file.Src, in file.Table, ref findings));

        // A reader without either family keeps the link, and reads its address by the format the
        // file carries for the relation.
        SourceFile back = SourceRead.FromBytes(SourceWrite.ToBytes(in file));
        Assert.Equal(0, RelationCheck.Check(in back.Src, in back.Table, ref findings));
        Ref link = SourceWalk.RefAt(in back.Src, note, 0);
        Assert.Equal(range, KindTable.RelationSchemaOf(in back.Table, link.Relation).Payload);
        Assert.Equal(address, SourceWalk.EdgeData(in back.Src, in link).ToArray());
    }

    [Fact]
    public void Unbound_references_are_reported_as_situations_not_as_errors()
    {
        World w = Build();

        NodeId use = SourceBuild.AddChild(ref w.Src, w.CakeStep, w.Use);
        SourceBuild.AddUnboundRef(ref w.Src, use, w.Uses, Encoding.UTF8.GetBytes("saffron"));

        Finding[] findings = null;
        int count = RelationCheck.Check(in w.Src, in w.Table, ref findings);

        bool sawUnbound = false;
        for (int i = 0; i < count; i++)
        {
            if (findings[i].Kind == FindingKind.Unbound && findings[i].Node == use)
            {
                Assert.Contains("saffron", findings[i].Detail);
                sawUnbound = true;
            }
        }
        Assert.True(sawUnbound);
    }

    [Fact]
    public void An_uninterpretable_kind_reports_once()
    {
        World w = Build();

        KindId ghost = KindTable.Intern(ref w.Table, new QualifiedName(SourceId.Mint(), "ghost"));
        NodeId node = SourceBuild.AddChild(ref w.Src, w.CakeStep, ghost);
        SourceBuild.AddRef(ref w.Src, node, w.Uses, w.Flour);
        SourceBuild.AddRef(ref w.Src, node, w.Notes, w.Cake);

        Finding[] findings = null;
        int count = RelationCheck.Check(in w.Src, in w.Table, ref findings);

        int about = 0;
        for (int i = 0; i < count; i++)
        {
            if (findings[i].Node != node)
            {
                continue;
            }
            Assert.Equal(FindingKind.UnresolvedKind, findings[i].Kind);
            about++;
        }

        Assert.Equal(1, about);
    }

    [Fact]
    public void A_clean_document_reports_nothing()
    {
        World w = Build();

        NodeId use = SourceBuild.AddChild(ref w.Src, w.CakeStep, w.Use);
        SourceBuild.AddRef(ref w.Src, use, w.Uses, w.Flour);

        Finding[] findings = null;
        Assert.Equal(0, RelationCheck.Check(in w.Src, in w.Table, ref findings));
    }
}
