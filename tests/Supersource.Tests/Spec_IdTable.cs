using System;
using System.Text;
using Supersource.Format;
using Supersource.Kinds;
using Xunit;

namespace Supersource.Tests;

/// <summary>
/// A source keeps an entry for every id it handed out, and a long-edited one has handed out many
/// more than it holds. Its per-id tables are pages, and a page of ids no node uses is one empty page
/// shared by them all, so reading such a source, hashing it and indexing its references cost in
/// proportion to its nodes. These tests hold that, and that nothing ever writes the shared page.
/// </summary>
public class Spec_IdTable
{
    const int Kept = 600;
    const int Spent = 120_000;

    /// <summary>
    /// A source that added <see cref="Spent"/> nodes and deleted all but <see cref="Kept"/>, the
    /// kept ones in a few runs, as a source edited by rewriting its declarations does.
    /// </summary>
    static SourceFile Edited(out TestKinds.Ids ids, out RelationId about)
    {
        SourceFile file = SourceFile.Create(16);
        file.Table = TestKinds.CreateTable(out ids);
        about = KindTable.InternRelation(ref file.Table, new QualifiedName(TestKinds.Library, "about"));
        SourceBuild.MintIdentity(ref file.Src);
        NodeId root = SourceBuild.AddRoot(ref file.Src, ids.Leaf);

        // What is not kept goes under one node, deleted whole at the end.
        NodeId spent = SourceBuild.AddChild(ref file.Src, root, ids.Leaf);
        NodeId previous = root;
        for (int i = 2; i < Spent; i++)
        {
            bool keep = i % 20_000 >= 2 && i % 20_000 <= Kept / 6 + 1;
            NodeId node = SourceBuild.AddChild(ref file.Src, keep ? root : spent, ids.Leaf);
            if (!keep)
            {
                continue;
            }
            SourceBuild.SetPayload(ref file.Src, node, Encoding.UTF8.GetBytes("kept " + i));
            SourceBuild.AddRef(ref file.Src, node, about, previous);
            previous = node;
        }

        SourceBuild.Delete(ref file.Src, spent);
        return file;
    }

    static bool EmptyPagesAreEmpty(in Source src)
    {
        return src.Nodes.EmptyPageIsEmpty() && src.Capacities.EmptyPageIsEmpty() && src.NodeRevision.EmptyPageIsEmpty();
    }

    [Fact]
    public void Reading_takes_pages_only_where_nodes_are()
    {
        SourceFile edited = Edited(out _, out _);
        SourceFile read = SourceRead.FromBytes(SourceWrite.ToBytes(in edited));

        Assert.Equal(Spent, read.Src.NodeCount);
        Assert.Equal(Kept + 1, read.Src.LiveNodeCount());

        // Six runs of a hundred nodes, and the root: a page or two each, of 469 pages of ids.
        int pages = read.Src.Nodes.PagesHeld();
        Assert.InRange(pages, 7, 14);
        Assert.Equal(pages, read.Src.Capacities.PagesHeld());
        Assert.Equal(pages, read.Src.NodeRevision.PagesHeld());

        Assert.Equal(SourceHash.Of(in edited), SourceHash.Of(in read));
        Assert.Equal(SourceWrite.ToBytes(in edited), SourceWrite.ToBytes(in read));
        Assert.True(EmptyPagesAreEmpty(in read.Src));
    }

    [Fact]
    public void A_walk_over_live_nodes_passes_empty_pages_whole()
    {
        SourceFile read = SourceRead.FromBytes(SourceWrite.ToBytes(Edited(out _, out _)));

        long walked = 0;
        long last = -1;
        for (long i = Source.NextLive(in read.Src, 0); i < read.Src.NodeCount; i = Source.NextLive(in read.Src, i + 1))
        {
            Assert.True(read.Src.IsLive(new NodeId(i)));
            Assert.True(i > last);
            last = i;
            walked++;
        }

        Assert.Equal(Kept + 1, walked);
        Assert.Equal(Spent - Kept - 1, read.Src.DeletedNodeCount());
    }

    [Fact]
    public void Edits_after_reading_write_only_pages_of_their_own()
    {
        SourceFile read = SourceRead.FromBytes(SourceWrite.ToBytes(Edited(out TestKinds.Ids ids, out RelationId about)));
        Source src = read.Src;
        NodeId root = src.Root;

        // A new node takes the next id, whose page no node used.
        NodeId added = SourceBuild.AddChild(ref src, root, ids.Leaf);
        Assert.Equal(Spent, added.Index);
        SourceBuild.SetPayload(ref src, added, Encoding.UTF8.GetBytes("added"));

        // A node put back at a deleted id in the middle of an empty page, and one far past the next id.
        NodeId back = SourceBuild.AddNodeAt(ref src, new NodeId(50_000), ids.Leaf);
        Assert.Equal(50_000, back.Index);
        SourceBuild.AppendChild(ref src, root, back);
        NodeId far = SourceBuild.AddNodeAt(ref src, new NodeId(Spent * 3), ids.Leaf);
        Assert.Equal(Spent * 3 + 1, src.NodeCount);
        SourceBuild.AppendChild(ref src, root, far);
        SourceBuild.AddRef(ref src, far, about, back);

        // A subtree deleted and restored, and the whole compacted.
        Removed removed = SourceBuild.Capture(in src, back);
        SourceBuild.Delete(ref src, back);
        Assert.False(src.IsLive(back));
        SourceBuild.Restore(ref src, removed);
        SourceBuild.AppendChild(ref src, root, back);
        Source tight = SourceCompact.Compact(in src);

        Backrefs index = default;
        Backrefs.Build(in tight, ref index);
        Assert.Equal(1, Backrefs.CountTo(in index, back));
        Assert.Equal(0, Backrefs.CountTo(in index, new NodeId(70_000)));

        Assert.Equal(Kept + 4, tight.LiveNodeCount());
        Assert.True(EmptyPagesAreEmpty(in src));
        Assert.True(EmptyPagesAreEmpty(in tight));
        Assert.True(index.Runs.EmptyPageIsEmpty());

        // Read back, the same source.
        read.Src = tight;
        SourceFile again = SourceRead.FromBytes(SourceWrite.ToBytes(in read));
        Assert.Equal(SourceHash.Of(in read), SourceHash.Of(in again));
    }

    [Fact]
    public void Room_made_for_ids_can_be_written_at_every_one()
    {
        Source src = Source.Create(4);
        Source.EnsureNodeCapacity(ref src, 1000);
        Assert.Equal((1000 + IdTable<Node>.PageSize - 1) / IdTable<Node>.PageSize, src.Nodes.PagesHeld());

        // Reserved without entries, an id's page has none until a node takes it.
        Source.ReserveIds(ref src, 100_000);
        Assert.False(src.Nodes.Holds(90_000));
        Source.Take(ref src, 90_000);
        Assert.True(src.Nodes.Holds(90_000));
        Assert.False(src.Nodes.Holds(80_000));
    }
}
