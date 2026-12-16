using System;
using System.Text;
using Supersource.Compare;
using Supersource.Kinds;
using Xunit;

namespace Supersource.Compare.Tests;

/// <summary>
/// Where a merge puts the children of a node, and what it does when both sides put something else
/// in the place of one. A state is written as its tree in text: <c>doc(a, b(c))</c>.
/// </summary>
public class Spec_MergeChildren
{
    static readonly SourceId Library = SourceId.Mint();

    struct World
    {
        public KindTable Table;
        public KindId Ordered, Loose, Word, Body;
        public RelationId About;
        public Source Common;
        public NodeId Root, A, B, C;
    }

    /// <summary>doc(a, b, c) under a root whose order means something, or under one whose order does not.</summary>
    static World Build(bool ordered = true)
    {
        World w = default;
        w.Table = TestKinds.CreateTable(out TestKinds.Ids _);
        w.Ordered = KindTable.Intern(ref w.Table, new QualifiedName(Library, "ordered"));
        w.Loose = KindTable.Intern(ref w.Table, new QualifiedName(Library, "loose"));
        w.Word = KindTable.Intern(ref w.Table, new QualifiedName(Library, "word"));
        w.Body = KindTable.Intern(ref w.Table, new QualifiedName(Library, "body"));
        w.About = KindTable.InternRelation(ref w.Table, new QualifiedName(Library, "about"));
        RelationId[] about = { w.About };
        KindTable.DefineSchema(ref w.Table, w.Ordered, StructuralFact.ChildOrderSignificant, PayloadFormat.Text, about);
        KindTable.DefineSchema(ref w.Table, w.Loose, StructuralFact.None, PayloadFormat.Text, about);
        KindTable.DefineSchema(ref w.Table, w.Word, StructuralFact.None, PayloadFormat.Text, about);
        KindTable.DefineSchema(ref w.Table, w.Body, StructuralFact.None, PayloadFormat.Text, about);

        w.Common = Source.Create(16);
        SourceBuild.MintIdentity(ref w.Common);
        w.Root = SourceBuild.AddRoot(ref w.Common, ordered ? w.Ordered : w.Loose);
        Text(ref w.Common, w.Root, "doc");
        w.A = Add(ref w.Common, in w, w.Root, "a");
        w.B = Add(ref w.Common, in w, w.Root, "b");
        w.C = Add(ref w.Common, in w, w.Root, "c");
        return w;
    }

    static void Text(ref Source src, NodeId node, string text) =>
        SourceBuild.SetPayload(ref src, node, Encoding.UTF8.GetBytes(text));

    static NodeId Add(ref Source src, in World w, NodeId parent, string text, int at = -1)
    {
        NodeId node = SourceBuild.AddNode(ref src, w.Word);
        SourceBuild.InsertChild(ref src, parent, at < 0 ? SourceWalk.ChildCount(in src, parent) : at, node);
        Text(ref src, node, text);
        return node;
    }

    static Source Copy(in Source src) => SourceCompact.Compact(in src);

    static string Tree(in Source src) => Tree(in src, src.Root);

    static string Tree(in Source src, NodeId node)
    {
        var text = new StringBuilder(Encoding.UTF8.GetString(SourceWalk.Payload(in src, node)));
        ReadOnlySpan<long> run = SourceWalk.Children(in src, node);
        for (int i = 0; i < run.Length; i++)
        {
            text.Append(i == 0 ? "(" : ", ").Append(Tree(in src, new NodeId(run[i])));
        }
        return run.Length > 0 ? text.Append(')').ToString() : text.ToString();
    }

    static NodeId Find(in Source src, string text)
    {
        for (long i = 0; i < src.NodeCount; i++)
        {
            NodeId node = new NodeId(i);
            if (src.IsLive(node) && Encoding.UTF8.GetString(SourceWalk.Payload(in src, node)) == text) return node;
        }
        return NodeId.None;
    }

    static Source Merged(in World w, in Source ours, in Source theirs, out MergeNote[] notes)
    {
        notes = null;
        Source merged = Merge.Between(in w.Common, in ours, in theirs, in w.Table, ref notes, out int count);
        Array.Resize(ref notes, count);

        Format.SourceFile file = Format.SourceFile.Create(4);
        file.Src = merged;
        Assert.True(Format.SourceValidate.Check(in file, out _));
        return merged;
    }

    static int Contested(MergeNote[] notes) =>
        Array.FindAll(notes, n => n.How is Decision.Conflict or Decision.Unrepresentable).Length;

    [Theory]
    [InlineData(0, "doc(new, a, b!, c)")]
    [InlineData(1, "doc(a, new, b!, c)")]
    [InlineData(2, "doc(a, b!, new, c)")]
    [InlineData(3, "doc(a, b!, c, new)")]
    public void A_child_they_added_keeps_its_place(int at, string expected)
    {
        foreach (bool ordered in new[] { true, false })
        {
            World w = Build(ordered);
            Source ours = Copy(in w.Common);
            Text(ref ours, w.B, "b!");
            Source theirs = Copy(in w.Common);
            Add(ref theirs, in w, w.Root, "new", at);

            Assert.Equal(expected, Tree(Merged(in w, in ours, in theirs, out MergeNote[] notes)));
            Assert.Empty(notes);
        }
    }

    [Fact]
    public void Children_they_added_side_by_side_keep_their_order_whatever_order_they_were_made_in()
    {
        World w = Build();
        Source ours = Copy(in w.Common);
        Text(ref ours, w.B, "b!");
        Source theirs = Copy(in w.Common);
        Add(ref theirs, in w, w.Root, "two", 1);
        Add(ref theirs, in w, w.Root, "one", 1);
        NodeId made = Add(ref theirs, in w, w.Root, "made");
        Add(ref theirs, in w, made, "y");
        Add(ref theirs, in w, made, "x", 0);

        Assert.Equal("doc(a, one, two, b!, c, made(x, y))", Tree(Merged(in w, in ours, in theirs, out _)));
    }

    [Fact]
    public void A_child_they_added_after_one_that_is_gone_follows_the_nearest_before_it_that_is_left()
    {
        World w = Build();
        Source ours = Copy(in w.Common);
        SourceBuild.Delete(ref ours, w.B);
        Source theirs = Copy(in w.Common);
        Add(ref theirs, in w, w.Root, "new", 2);
        Assert.Equal("doc(a, new, c)", Tree(Merged(in w, in ours, in theirs, out _)));

        SourceBuild.Delete(ref ours, w.A);
        Assert.Equal("doc(new, c)", Tree(Merged(in w, in ours, in theirs, out _)));
    }

    [Theory]
    [InlineData(0, "doc(ours, theirs, a, b, c)")]
    [InlineData(2, "doc(a, b, ours, theirs, c)")]
    [InlineData(3, "doc(a, b, c, ours, theirs)")]
    public void Children_both_added_at_one_place_stand_ours_first(int at, string expected)
    {
        World w = Build();
        Source ours = Copy(in w.Common);
        Add(ref ours, in w, w.Root, "ours", at);
        Source theirs = Copy(in w.Common);
        Add(ref theirs, in w, w.Root, "theirs", at);

        Assert.Equal(expected, Tree(Merged(in w, in ours, in theirs, out MergeNote[] notes)));
        Assert.Equal(0, Contested(notes));
    }

    [Fact]
    public void A_node_they_moved_goes_where_they_put_it()
    {
        World w = Build();
        NodeId inner = Add(ref w.Common, in w, w.C, "inner");
        Source ours = Copy(in w.Common);
        Text(ref ours, w.B, "b!");
        Source theirs = Copy(in w.Common);
        SourceBuild.Move(ref theirs, inner, w.Root, 1);

        Assert.Equal("doc(a, inner, b!, c)", Tree(Merged(in w, in ours, in theirs, out _)));
    }

    [Fact]
    public void A_reorder_of_theirs_stands_beside_children_either_side_added()
    {
        World w = Build();
        Source ours = Copy(in w.Common);
        Add(ref ours, in w, w.Root, "ours", 1);
        Source theirs = Copy(in w.Common);
        SourceBuild.ReorderChild(ref theirs, w.Root, 2, 0);
        Add(ref theirs, in w, w.Root, "theirs", 1);

        // What each side added stays after the child it followed there.
        Assert.Equal("doc(c, theirs, a, ours, b)", Tree(Merged(in w, in ours, in theirs, out MergeNote[] notes)));
        Assert.Equal((w.Root, Facet.ChildOrder, Decision.OneSide), (notes[0].Node, notes[0].Facet, notes[0].How));

        SourceBuild.ReorderChild(ref ours, w.Root, 3, 2);
        Assert.Equal("doc(a, ours, c, theirs, b)", Tree(Merged(in w, in ours, in theirs, out notes)));
        Assert.Equal((w.Root, Facet.ChildOrder, Decision.Conflict), (notes[0].Node, notes[0].Facet, notes[0].How));
    }

    /// <summary>Takes b away and puts text in its place, of b's kind, as writing a function does with its body.</summary>
    static NodeId Replace(ref Source src, in World w, string text)
    {
        KindId kind = src.Nodes[w.B.Index].Kind;
        int at = SourceWalk.IndexInParent(in src, w.B);
        SourceBuild.Delete(ref src, w.B);
        NodeId node = Add(ref src, in w, w.Root, text, at);
        SourceBuild.SetKind(ref src, node, kind);
        return node;
    }

    [Fact]
    public void Two_put_in_the_place_of_the_only_one_of_its_kind_conflict_and_ours_stands_alone()
    {
        World w = Build();
        SourceBuild.SetKind(ref w.Common, w.B, w.Body);
        Add(ref w.Common, in w, w.B, "inner");
        Source ours = Copy(in w.Common);
        NodeId mine = Replace(ref ours, in w, "mine");
        Source theirs = Copy(in w.Common);
        Add(ref theirs, in w, Replace(ref theirs, in w, "theirs"), "inside");
        Add(ref theirs, in w, w.Root, "beside", 2);

        // Theirs is left out whole, and what they added beside it comes across.
        Source merged = Merged(in w, in ours, in theirs, out MergeNote[] notes);
        Assert.Equal("doc(a, mine, beside, c)", Tree(in merged));
        MergeNote said = Assert.Single(notes);
        Assert.Equal((mine, Facet.Existence, Decision.Conflict), (said.Node, said.Facet, said.How));
        Assert.Equal("both replaced " + w.B + " under " + w.Root + " with something different; ours stands", said.Detail);
    }

    [Fact]
    public void Two_put_in_the_place_of_one_among_several_conflict_and_both_stay()
    {
        World w = Build();
        Source ours = Copy(in w.Common);
        Replace(ref ours, in w, "mine");
        Source theirs = Copy(in w.Common);
        Replace(ref theirs, in w, "theirs");

        Assert.Equal("doc(a, mine, theirs, c)", Tree(Merged(in w, in ours, in theirs, out MergeNote[] notes)));
        MergeNote said = Assert.Single(notes);
        Assert.Equal(Decision.Conflict, said.How);
        Assert.Equal("both replaced " + w.B + " under " + w.Root + " with something different; both are here", said.Detail);
    }

    [Fact]
    public void Two_put_in_the_place_of_an_only_child_conflict_whatever_its_parent_says_of_order()
    {
        foreach (bool only in new[] { true, false })
        {
            World w = Build(ordered: false);
            if (only)
            {
                SourceBuild.Delete(ref w.Common, w.A);
                SourceBuild.Delete(ref w.Common, w.C);
            }
            Source ours = Copy(in w.Common);
            Replace(ref ours, in w, "mine");
            Source theirs = Copy(in w.Common);
            SourceBuild.SetKind(ref theirs, Replace(ref theirs, in w, "theirs"), w.Body);

            Assert.Equal(only ? "doc(mine)" : "doc(a, mine, theirs, c)",
                Tree(Merged(in w, in ours, in theirs, out MergeNote[] notes)));
            Assert.Equal(only ? 1 : 0, Contested(notes));
        }
    }

    [Fact]
    public void The_same_put_in_the_place_of_one_by_both_is_agreement_and_stands_once()
    {
        World w = Build();
        Source ours = Copy(in w.Common);
        Text(ref ours, w.C, "c!");
        NodeId shared = NodeId.None;
        foreach (bool mine in new[] { true, false })
        {
            Source side = mine ? ours : Copy(in w.Common);
            if (!mine) Add(ref side, in w, w.A, "shifts their ids");
            NodeId helper = Add(ref side, in w, w.Root, "helper");
            SourceBuild.Delete(ref side, w.B);
            NodeId put = Add(ref side, in w, w.Root, "put", 1);
            SourceBuild.AddRef(ref side, Add(ref side, in w, put, "use"), w.About, helper);
            SourceBuild.AddRef(ref side, helper, w.About, put);
            if (mine)
            {
                ours = side;
                shared = put;
                continue;
            }

            // Something only they have points into it, and finds ours.
            SourceBuild.AddRef(ref side, w.A, w.About, put);
            Source merged = Merged(in w, in ours, in side, out MergeNote[] notes);
            Assert.Equal("doc(a(shifts their ids), put(use), c!, helper)", Tree(in merged));
            Assert.Equal(0, Contested(notes));
            Assert.Contains(notes, n => n.Node == shared && n.How == Decision.Agreed);
            Assert.Equal(shared, SourceWalk.Target(in merged, w.A, w.About));
        }
    }

    [Fact]
    public void What_they_put_in_the_place_of_a_node_we_changed_inside_is_left_out_with_their_delete()
    {
        World w = Build();
        NodeId inner = Add(ref w.Common, in w, w.B, "inner");
        Source ours = Copy(in w.Common);
        Text(ref ours, inner, "inner!");
        Source theirs = Copy(in w.Common);
        Replace(ref theirs, in w, "theirs");

        // Among several of its kind theirs is one more, and stays beside ours.
        Assert.Equal("doc(a, theirs, b(inner!), c)", Tree(Merged(in w, in ours, in theirs, out MergeNote[] among)));
        Assert.Equal(1, Contested(among));

        w = Build();
        SourceBuild.SetKind(ref w.Common, w.B, w.Body);
        inner = Add(ref w.Common, in w, w.B, "inner");
        ours = Copy(in w.Common);
        Text(ref ours, inner, "inner!");
        theirs = Copy(in w.Common);
        Replace(ref theirs, in w, "theirs");
        Assert.Equal("doc(a, b(inner!), c)", Tree(Merged(in w, in ours, in theirs, out MergeNote[] notes)));
        MergeNote said = Assert.Single(notes);
        Assert.Equal((w.B, Facet.Existence, Decision.Conflict), (said.Node, said.Facet, said.How));
        Assert.Equal("they replaced it and we changed it; ours stands", said.Detail);
    }

    [Fact]
    public void What_they_put_in_the_place_of_a_node_we_left_alone_takes_its_place()
    {
        World w = Build();
        Source ours = Copy(in w.Common);
        Text(ref ours, w.A, "a!");
        Source theirs = Copy(in w.Common);
        SourceBuild.Delete(ref theirs, w.B);
        Add(ref theirs, in w, w.Root, "theirs", 1);

        Assert.Equal("doc(a!, theirs, c)", Tree(Merged(in w, in ours, in theirs, out MergeNote[] notes)));
        Assert.Equal(0, Contested(notes));
    }

    [Fact]
    public void A_node_both_wrapped_keeps_our_wrapper_and_stays_whole()
    {
        World w = Build();
        SourceBuild.Delete(ref w.Common, w.A);
        SourceBuild.Delete(ref w.Common, w.C);
        Source ours = Copy(in w.Common);
        SourceBuild.Move(ref ours, w.B, Add(ref ours, in w, w.Root, "mine", 0), 0);
        Source theirs = Copy(in w.Common);
        Text(ref theirs, w.B, "b!");
        SourceBuild.Move(ref theirs, w.B, Add(ref theirs, in w, w.Root, "theirs", 0), 0);

        Assert.Equal("doc(mine(b!))", Tree(Merged(in w, in ours, in theirs, out MergeNote[] notes)));
        Assert.True(Contested(notes) > 0);
    }

    [Fact]
    public void A_wrapper_they_took_away_leaves_what_was_in_it()
    {
        World w = Build();
        NodeId inner = Add(ref w.Common, in w, w.B, "inner");
        Source ours = Copy(in w.Common);
        Text(ref ours, w.A, "a!");
        Source theirs = Copy(in w.Common);
        SourceBuild.Move(ref theirs, inner, w.Root, 1);
        SourceBuild.Delete(ref theirs, w.B);

        Assert.Equal("doc(a!, inner, c)", Tree(Merged(in w, in ours, in theirs, out MergeNote[] notes)));
        Assert.Equal(0, Contested(notes));
    }

    [Fact]
    public void A_delete_of_theirs_does_not_take_a_node_they_moved_out_where_the_move_does_not_stand()
    {
        World w = Build();
        NodeId inner = Add(ref w.Common, in w, w.B, "inner");
        Source ours = Copy(in w.Common);
        SourceBuild.Delete(ref ours, w.C);
        Source theirs = Copy(in w.Common);
        SourceBuild.Move(ref theirs, inner, w.C, 0);
        SourceBuild.Delete(ref theirs, w.B);

        Assert.Equal("doc(a, b(inner))", Tree(Merged(in w, in ours, in theirs, out MergeNote[] notes)));
        Assert.True(Contested(notes) > 0);
    }
}
