using System;
using System.Text;
using Supersource.Compare;
using Supersource.Format;
using Supersource.Kinds;
using Xunit;

namespace Supersource.Compare.Tests;

/// <summary>
/// A tree's fingerprint is the same in two states exactly when the tree reads the same in both
/// (Quire docs/proposals/102): what is in the tree counts, and its ids, its place and the kinds'
/// labels do not.
/// </summary>
public class Spec_TreeFingerprint
{
    static readonly SourceId Library = SourceId.Mint();
    static readonly QualifiedName Doc = new QualifiedName(Library, "doc");
    static readonly QualifiedName Section = new QualifiedName(Library, "section");
    static readonly QualifiedName Paragraph = new QualifiedName(Library, "paragraph");
    static readonly QualifiedName Cites = new QualifiedName(Library, "cites");

    struct World
    {
        public SourceFile File;
        public NodeId Root, First, Second, Opening, Closing, Elsewhere;
        public KindId Paragraph;
        public RelationId Cites;
    }

    /// <summary>
    /// A document of two sections, the first holding two paragraphs and the second one, with the
    /// handles interned in either order.
    /// </summary>
    static World Build(bool reversed = false)
    {
        World w = default;
        w.File = SourceFile.Create(16);
        KindId doc, section;
        if (reversed)
        {
            w.Paragraph = KindTable.Intern(ref w.File.Table, Paragraph);
            section = KindTable.Intern(ref w.File.Table, Section);
            doc = KindTable.Intern(ref w.File.Table, Doc);
        }
        else
        {
            doc = KindTable.Intern(ref w.File.Table, Doc);
            section = KindTable.Intern(ref w.File.Table, Section);
            w.Paragraph = KindTable.Intern(ref w.File.Table, Paragraph);
        }
        w.Cites = KindTable.InternRelation(ref w.File.Table, Cites);
        KindTable.DefineSchema(ref w.File.Table, doc, StructuralFact.None, PayloadFormat.Text, default);
        KindTable.DefineSchema(ref w.File.Table, section, StructuralFact.ChildOrderSignificant, PayloadFormat.Text, default);
        KindTable.DefineSchema(ref w.File.Table, w.Paragraph, StructuralFact.None, PayloadFormat.Text, default);

        SourceBuild.MintIdentity(ref w.File.Src);
        w.Root = SourceBuild.AddRoot(ref w.File.Src, doc);
        w.First = Add(ref w.File.Src, w.Root, section, "Formats");
        w.Opening = Add(ref w.File.Src, w.First, w.Paragraph, "A file holds a graph.");
        w.Closing = Add(ref w.File.Src, w.First, w.Paragraph, "Ids are never reused.");
        w.Second = Add(ref w.File.Src, w.Root, section, "Tools");
        w.Elsewhere = Add(ref w.File.Src, w.Second, w.Paragraph, "Diff compares two states.");
        return w;
    }

    static NodeId Add(ref Source src, NodeId parent, KindId kind, string text)
    {
        NodeId node = SourceBuild.AddChild(ref src, parent, kind);
        SourceBuild.SetPayload(ref src, node, Encoding.UTF8.GetBytes(text));
        return node;
    }

    static byte[] Of(in World w, NodeId node) => TreeFingerprint.Of(in w.File.Src, in w.File.Table, node);

    [Fact]
    public void A_fingerprint_is_32_bytes_and_the_same_each_time_it_is_asked()
    {
        World w = Build();
        byte[] first = Of(in w, w.First);
        Assert.Equal(TreeFingerprint.Size, first.Length);
        Assert.Equal(first, Of(in w, w.First));
        Assert.NotEqual(first, Of(in w, w.Second));
    }

    [Fact]
    public void A_payload_changed_inside_the_tree_changes_it_and_a_change_elsewhere_does_not()
    {
        World w = Build();
        byte[] first = Of(in w, w.First), second = Of(in w, w.Second), root = Of(in w, w.Root);

        SourceBuild.SetPayload(ref w.File.Src, w.Closing, Encoding.UTF8.GetBytes("Ids are never used twice."));

        Assert.NotEqual(first, Of(in w, w.First));
        Assert.NotEqual(root, Of(in w, w.Root));
        Assert.Equal(second, Of(in w, w.Second));
    }

    [Fact]
    public void A_kind_changed_inside_the_tree_changes_it()
    {
        World w = Build();
        byte[] before = Of(in w, w.Second);
        KindId note = KindTable.Intern(ref w.File.Table, new QualifiedName(Library, "note"));
        KindTable.DefineSchema(ref w.File.Table, note, StructuralFact.None, PayloadFormat.Text, default);

        SourceBuild.SetKind(ref w.File.Src, w.Elsewhere, note);

        Assert.NotEqual(before, Of(in w, w.Second));
    }

    [Fact]
    public void A_child_moved_to_another_place_among_its_siblings_changes_it()
    {
        World w = Build();
        byte[] before = Of(in w, w.First);

        SourceBuild.ReorderChild(ref w.File.Src, w.First, 0, 1);

        Assert.NotEqual(before, Of(in w, w.First));
    }

    [Fact]
    public void A_reference_inside_the_tree_counts_by_its_target_s_place()
    {
        World w = Build();
        byte[] before = Of(in w, w.First);

        SourceBuild.AddRef(ref w.File.Src, w.Opening, w.Cites, w.Closing);
        byte[] cited = Of(in w, w.First);
        Assert.NotEqual(before, cited);

        // The same tree written again with new inner ids reads the same, so it keeps the fingerprint.
        NodeId again = Add(ref w.File.Src, w.Root, KindTable.Lookup(in w.File.Table, Section), "Formats");
        NodeId opening = Add(ref w.File.Src, again, w.Paragraph, "A file holds a graph.");
        NodeId closing = Add(ref w.File.Src, again, w.Paragraph, "Ids are never reused.");
        SourceBuild.AddRef(ref w.File.Src, opening, w.Cites, closing);
        Assert.Equal(cited, Of(in w, again));
    }

    [Fact]
    public void A_reference_out_of_the_tree_counts_by_its_target_s_id()
    {
        World w = Build();
        SourceBuild.AddRef(ref w.File.Src, w.Opening, w.Cites, w.Elsewhere);
        byte[] toElsewhere = Of(in w, w.First);

        // The same words citing another node outside the tree read differently.
        World other = Build();
        SourceBuild.AddRef(ref other.File.Src, other.Opening, other.Cites, other.Second);
        Assert.NotEqual(toElsewhere, Of(in other, other.First));

        // A change to the target outside leaves the tree alone: only its id counts.
        SourceBuild.SetPayload(ref w.File.Src, w.Elsewhere, Encoding.UTF8.GetBytes("Merge joins three."));
        Assert.Equal(toElsewhere, Of(in w, w.First));
    }

    [Fact]
    public void Identical_trees_with_different_ids_share_a_fingerprint()
    {
        World w = Build();
        NodeId copy = Add(ref w.File.Src, w.Second, KindTable.Lookup(in w.File.Table, Section), "Formats");
        Add(ref w.File.Src, copy, w.Paragraph, "A file holds a graph.");
        Add(ref w.File.Src, copy, w.Paragraph, "Ids are never reused.");

        Assert.Equal(Of(in w, w.First), Of(in w, copy));
    }

    [Fact]
    public void A_moved_tree_keeps_it()
    {
        World w = Build();
        byte[] before = Of(in w, w.First);

        SourceBuild.Move(ref w.File.Src, w.First, w.Second, 1);

        Assert.Equal(before, Of(in w, w.First));
    }

    [Fact]
    public void A_kind_or_a_relation_renamed_within_its_library_keeps_it()
    {
        World w = Build();
        SourceBuild.AddRef(ref w.File.Src, w.Opening, w.Cites, w.Closing);
        byte[] before = Of(in w, w.First);

        KindRename.Apply(ref w.File, new[]
        {
            Rename.Kind(Paragraph, new QualifiedName(Library, "para")),
            Rename.Relation(Cites, new QualifiedName(Library, "quotes")),
        });

        Assert.Equal("para", KindTable.NameOf(in w.File.Table, w.Paragraph).Name);
        Assert.Equal(before, Of(in w, w.First));
    }

    [Fact]
    public void A_kind_moved_into_another_library_is_another_kind_and_changes_it()
    {
        World w = Build();
        byte[] before = Of(in w, w.First);

        KindRename.Apply(ref w.File, new[] { Rename.Kind(Paragraph, new QualifiedName(SourceId.Mint(), "paragraph")) });

        Assert.NotEqual(before, Of(in w, w.First));
    }

    [Fact]
    public void Two_sources_that_number_their_handles_differently_agree()
    {
        World w = Build(), reversed = Build(reversed: true);

        Assert.Equal(Of(in w, w.Root), Of(in reversed, reversed.Root));
    }

    [Fact]
    public void A_node_that_is_not_live_has_none()
    {
        World w = Build();
        SourceBuild.Delete(ref w.File.Src, w.Closing);

        Assert.Null(Of(in w, w.Closing));
        Assert.Null(Of(in w, NodeId.None));
        Assert.Null(Of(in w, new NodeId(w.File.Src.NodeCount + 5)));
        Assert.Null(TreeFingerprint.OfChildren(in w.File.Src, in w.File.Table, w.Closing));
    }

    [Fact]
    public void Each_child_s_fingerprint_comes_in_child_order()
    {
        World w = Build();
        var children = TreeFingerprint.OfChildren(in w.File.Src, in w.File.Table, w.Root);

        Assert.Equal(2, children.Length);
        Assert.Equal(w.First, children[0].Child);
        Assert.Equal(Of(in w, w.First), children[0].Fingerprint);
        Assert.Equal(w.Second, children[1].Child);
        Assert.Equal(Of(in w, w.Second), children[1].Fingerprint);
    }

    [Fact]
    public void A_state_read_back_from_its_bytes_gives_the_same_fingerprints()
    {
        World w = Build();
        SourceBuild.AddRef(ref w.File.Src, w.Opening, w.Cites, w.Elsewhere);
        SourceFile back = SourceRead.FromBytes(SourceWrite.ToBytes(in w.File));

        Assert.Equal(Of(in w, w.Root), TreeFingerprint.Of(in back.Src, in back.Table, w.Root));
        Assert.Equal(Of(in w, w.First), TreeFingerprint.Of(in back.Src, in back.Table, w.First));
    }
}
