using System;
using Supersource.Kinds;

namespace Supersource.Compare;
/// <summary>Outcome of a merge decision.</summary>
public enum Decision : byte
{
    /// <summary>Only one side touched it, and that side's version stands.</summary>
    OneSide = 0,

    /// <summary>Both sides made the same change. Nothing to decide.</summary>
    Agreed = 1,

    /// <summary>Conflicting changes; ours was retained.</summary>
    Conflict = 2,

    /// <summary>
    /// Their change could not be expressed here at all: a move under a node we deleted, an
    /// edge to something that is gone. Ours stands.
    /// </summary>
    Unrepresentable = 3,

    /// <summary>Both sides changed disjoint payload regions, and both changes were retained.</summary>
    Combined = 4,
}

/// <summary>What about a node had to be decided.</summary>
public enum Facet : byte
{
    Payload = 0,
    Containment = 1,
    ChildOrder = 2,
    Edges = 3,

    /// <summary>One side deleted it and the other did not.</summary>
    Existence = 4,

    /// <summary>Its kind.</summary>
    Kind = 5,
}

/// <summary>A recorded merge decision about one node and facet.</summary>
public struct MergeNote
{
    public NodeId Node;
    public Facet Facet;
    public Decision How;
    public string Detail;
}

/// <summary>
/// Three-way merge by durable node ID and facet. Nodes only theirs made receive fresh IDs, with
/// their references remapped. Unresolved conflicts retain ours and produce notes.
/// </summary>
public static partial class Merge
{
    /// <summary>
    /// Maps one side’s node, kind and relation handles into the merged source. Null maps mean
    /// identity. The node map is indexed by the side's ids, and holds each id the side made a node
    /// at its id in the merge, and every other id itself.
    /// </summary>
    struct Lens
    {
        public long[] Nodes;
        public KindId[] Kinds;
        public RelationId[] Relations;

        public static readonly Lens Same = default;
    }

    /// <summary>
    /// Merges states using the same KindTable. Returns decisions in notes and their count in
    /// noteCount.
    /// </summary>
    public static Source Between(
        in Source common,
        in Source ours,
        in Source theirs,
        in KindTable table,
        ref MergeNote[] notes,
        out int noteCount)
    {
        Lens lens = Lens.Same;
        return Between(in common, in ours, in theirs, in table, ref lens, ref notes, out noteCount);
    }

    /// <summary>
    /// Remaps theirs through its table. Common must already use table’s numbering; use KindRemap
    /// before calling.
    /// </summary>
    public static Source Between(
        in Source common,
        in Source ours,
        in Source theirs,
        ref KindTable table,
        in KindTable theirsTable,
        ref MergeNote[] notes,
        out int noteCount)
    {
        Lens lens = default;

        lens.Kinds = new KindId[theirsTable.KindCount];
        for (int i = 0; i < theirsTable.KindCount; i++)
        {
            QualifiedName name = theirsTable.KindNames[i];
            lens.Kinds[i] = name.IsNone ? KindId.Unknown : KindTable.Intern(ref table, name);
        }

        lens.Relations = new RelationId[theirsTable.RelationCount];
        for (int i = 0; i < theirsTable.RelationCount; i++)
        {
            QualifiedName name = theirsTable.RelationNames[i];
            lens.Relations[i] = name.IsNone
                ? RelationId.Unknown
                : KindTable.InternRelation(ref table, name);
        }

        return Between(in common, in ours, in theirs, in table, ref lens, ref notes, out noteCount);
    }

    static Source Between(
        in Source common,
        in Source ours,
        in Source theirs,
        in KindTable table,
        ref Lens theirsLens,
        ref MergeNote[] notes,
        out int noteCount)
    {
        Check(in common, in ours, "ours");
        Check(in common, in theirs, "theirs");

        if (notes == null)
        {
            notes = new MergeNote[16];
        }

        noteCount = 0;

        // Handle equal and unchanged states before treating each side’s new slots as independent
        // allocations. Otherwise a fast-forward would duplicate nodes.
        if (SameState(in theirs, in common) || SameState(in theirs, in ours))
        {
            return SourceCompact.Compact(in ours);
        }

        if (SameState(in ours, in common))
        {
            return SourceCompact.Compact(in theirs);
        }

        Source merged = SourceCompact.Compact(in ours);

        long shared = common.NodeCount;

        // The nodes a delete of theirs that does not stand keeps, beneath the one it named.
        bool[] kept = new bool[shared];

        Stands stands = Replaced(in common, in ours, in theirs, in table, in theirsLens, kept,
            ref notes, ref noteCount);

        // Make every node they made before copying references to them.
        theirsLens.Nodes = Adopt(ref merged, in common, in theirs, in theirsLens, in stands,
            ref notes, ref noteCount);

        for (long i = 0; i < shared; i++)
        {
            NodeId node = new NodeId(i);
            if (!common.IsLive(node) || !theirs.IsLive(node))
            {
                continue;
            }

            if (!merged.IsLive(node))
            {
                if (TouchedAnything(in common, in theirs, in theirsLens, node))
                {
                    noteCount = Note(ref notes, noteCount, node, Facet.Existence,
                        Decision.Conflict, "we deleted it and they changed it; ours stands");
                }
                continue;
            }

            noteCount = KindOf(ref merged, in common, in theirs, in theirsLens, node,
                ref notes, noteCount);
            noteCount = Payload(ref merged, in common, in theirs, in table, node,
                ref notes, noteCount);
            noteCount = Containment(ref merged, in common, in theirs, in theirsLens, in stands, node,
                ref notes, noteCount);
            noteCount = Edges(ref merged, in common, in theirs, in theirsLens, node,
                ref notes, noteCount);
        }

        // Their deletes come after their moves, so a node they took out of one is out of it here.
        for (long i = 0; i < shared; i++)
        {
            NodeId node = new NodeId(i);
            if (!common.IsLive(node) || theirs.IsLive(node) || !merged.IsLive(node) || kept[i])
            {
                continue;
            }

            // A delete takes everything beneath the node, so one that would take a change of ours
            // anywhere in it, or a node they kept, does not stand, and keeps the node whole.
            string stays =
                TouchedAnything(in common, in ours, in Lens.Same, node)
                    ? "they deleted it and we changed it; ours stands"
                : TouchedWithin(in common, in ours, node)
                    ? "they deleted it and we changed something inside it; ours stands"
                : HoldsOneOf(in merged, in theirs, node)
                    ? "they deleted it and what they moved out of it is still inside it; ours stands"
                : null;
            if (stays != null)
            {
                KeepWhole(in common, node, kept);
                noteCount = Note(ref notes, noteCount, node, Facet.Existence, Decision.Conflict, stays);
                continue;
            }

            SourceBuild.Delete(ref merged, node);
            noteCount = Note(ref notes, noteCount, node, Facet.Existence, Decision.OneSide,
                "deleted by them");
        }

        // Every child is under its parent now, so each can take its place among the others.
        for (long i = 0; i < theirs.NodeCount; i++)
        {
            NodeId node = new NodeId(i);
            if (theirs.IsLive(node))
            {
                noteCount = Arrange(ref merged, in common, in ours, in theirs, in theirsLens, node,
                    ref notes, noteCount);
            }
        }

        return merged;
    }

    static void Check(in Source common, in Source side, string which)
    {
        if (!common.Identity.IsNone && !side.Identity.IsNone && common.Identity != side.Identity)
        {
            throw new InvalidOperationException(
                which + " is a different source from the common state, not a later state of it");
        }

        if (side.NodeCount < common.NodeCount)
        {
            throw new InvalidOperationException(
                which + " has fewer slots than the common state, so it is not descended from it");
        }
    }

    /// <summary>
    /// Whether theirs made the node at <paramref name="id"/> after the common state: one theirs
    /// holds and the common state does not. An id is never handed out twice, and a session hands
    /// ids out in blocks, which may lie below the common state's count, so where the id falls says
    /// nothing. An id they handed out and then deleted holds no node, so it is not one.
    /// </summary>
    static bool MadeBy(in Source common, in Source theirs, NodeId id)
    {
        return theirs.IsLive(id) && !common.IsLive(id);
    }

    /// <summary>
    /// Makes every node theirs made at a fresh id: first each with its kind and payload, in the
    /// order of their ids, then each last under its parent with its references, using the
    /// completed ID map; <see cref="Arrange"/> puts it in its place there. One that reads the same
    /// as a node of ours in its place is that node. One left out is deleted with everything in it,
    /// so a reference to it names a node that is gone. Answers the map, indexed by their ids.
    /// </summary>
    static long[] Adopt(
        ref Source merged,
        in Source common,
        in Source theirs,
        in Lens lens,
        in Stands stands,
        ref MergeNote[] notes,
        ref int noteCount)
    {
        long[] remap = new long[theirs.NodeCount];

        for (long i = 0; i < remap.Length; i++)
        {
            remap[i] = i;
            NodeId original = new NodeId(i);
            if (!MadeBy(in common, in theirs, original))
            {
                continue;
            }

            if (stands.Same != null && stands.Same.TryGetValue(i, out long ours))
            {
                remap[i] = ours;
                continue;
            }

            NodeId here = SourceBuild.AddNode(ref merged, Kind(in lens, theirs.Nodes[i].Kind));
            remap[i] = here.Index;

            long length = SourceWalk.PayloadLength(in theirs, original);
            if (length > 0)
            {
                Adopt(ref merged, here, in theirs, original);
            }
        }

        Lens wired = lens;
        wired.Nodes = remap;

        for (long i = 0; i < remap.Length; i++)
        {
            NodeId original = new NodeId(i);
            if (!MadeBy(in common, in theirs, original) || stands.Same?.ContainsKey(i) == true)
            {
                continue;
            }

            NodeId here = new NodeId(remap[i]);
            NodeId parent = Remap(remap, theirs.Nodes[i].Parent);

            // If their new node’s parent is not here, retain the node under the root, with its
            // references, and report the placement.
            if (parent.IsNone || !merged.IsLive(parent))
            {
                parent = merged.Root;
                if (parent.IsNone || !merged.IsLive(parent))
                {
                    continue;
                }

                noteCount = Note(ref notes, noteCount, here, Facet.Containment,
                    Decision.Unrepresentable,
                    "they added it inside something that is not here; it is at the root");
            }

            SourceBuild.AppendChild(ref merged, parent, here);

            ReadOnlySpan<Ref> refs = SourceWalk.References(in theirs, original);
            for (int r = 0; r < refs.Length; r++)
            {
                Adopt(ref merged, in theirs, in wired, here, in refs[r]);
            }
        }

        if (stands.LeftOut != null)
        {
            foreach (long id in stands.LeftOut)
            {
                if (MadeBy(in common, in theirs, new NodeId(id)))
                {
                    SourceBuild.Delete(ref merged, new NodeId(remap[id]));
                }
            }
        }

        return remap;
    }

    static void Adopt(
        ref Source merged,
        in Source theirs,
        in Lens lens,
        NodeId here,
        in Ref edge)
    {
        RelationId relation = Relation(in lens, edge.Relation);

        if (edge.IsUnbound)
        {
            SourceBuild.AddUnboundRef(ref merged, here, relation,
                SourceWalk.EdgeData(in theirs, in edge));
            return;
        }

        SourceBuild.AddRef(ref merged, here, relation, Remap(lens.Nodes, edge.Target),
            SourceWalk.EdgeData(in theirs, in edge));
    }

    static KindId Kind(in Lens lens, KindId theirs)
    {
        if (lens.Kinds == null)
        {
            return theirs;
        }
        return theirs.Value >= 0 && theirs.Value < lens.Kinds.Length
            ? lens.Kinds[theirs.Value]
            : KindId.Unknown;
    }

    static RelationId Relation(in Lens lens, RelationId theirs)
    {
        if (lens.Relations == null)
        {
            return theirs;
        }
        return theirs.Value >= 0 && theirs.Value < lens.Relations.Length
            ? lens.Relations[theirs.Value]
            : RelationId.Unknown;
    }

    /// <summary>
    /// Maps an id of theirs into the merge: a node they made to its fresh id, any other id to
    /// itself, and one past their count to none.
    /// </summary>
    static NodeId Remap(long[] remap, NodeId theirs)
    {
        if (remap == null || theirs.IsNone)
        {
            return theirs;
        }

        return theirs.Index < remap.Length ? new NodeId(remap[theirs.Index]) : NodeId.None;
    }

    /// <summary>Their payload, copied into ours: in windows, so one of any size comes across.</summary>
    static void Adopt(ref Source merged, NodeId into, in Source theirs, NodeId from)
    {
        if (SourceWalk.IsContiguous(in theirs, from))
        {
            SourceBuild.SetPayload(ref merged, into, SourceWalk.Payload(in theirs, from));
            return;
        }
        using System.IO.Stream bytes = SourceWalk.OpenPayload(in theirs, from);
        SourceBuild.SetPayload(ref merged, into, bytes, bytes.Length);
    }

    static int Payload(
        ref Source merged,
        in Source common,
        in Source theirs,
        in KindTable table,
        NodeId node,
        ref MergeNote[] notes,
        int count)
    {
        if (SourceWalk.SamePayload(in theirs, node, in common, node))
        {
            return count;
        }

        if (SourceWalk.SamePayload(in merged, node, in common, node))
        {
            Adopt(ref merged, node, in theirs, node);
            return Note(ref notes, count, node, Facet.Payload, Decision.OneSide,
                "changed by them");
        }

        if (SourceWalk.SamePayload(in merged, node, in theirs, node))
        {
            return Note(ref notes, count, node, Facet.Payload, Decision.Agreed,
                "both made the same change");
        }

        // Combining regions reads every state as one span; a payload larger than that is decided
        // whole, and two different changes to it conflict.
        if (!SourceWalk.IsContiguous(in common, node) || !SourceWalk.IsContiguous(in merged, node)
            || !SourceWalk.IsContiguous(in theirs, node))
        {
            return Note(ref notes, count, node, Facet.Payload, Decision.Conflict,
                "both changed a payload too large to combine; ours stands");
        }

        ReadOnlySpan<byte> was = SourceWalk.Payload(in common, node);
        ReadOnlySpan<byte> mine = SourceWalk.Payload(in merged, node);
        ReadOnlySpan<byte> theirsBytes = SourceWalk.Payload(in theirs, node);

        // Try combining disjoint changed regions. A single region per side may report conflicts
        // that a more detailed domain diff could avoid.
        if (Combine(in table, merged.Nodes[node.Index].Kind, was, mine, theirsBytes,
                out byte[] combined))
        {
            SourceBuild.SetPayload(ref merged, node, combined);
            return Note(ref notes, count, node, Facet.Payload, Decision.Combined,
                "both changed the payload, in regions that do not overlap");
        }

        return Note(ref notes, count, node, Facet.Payload, Decision.Conflict,
            "both changed the payload in the same place; ours stands");
    }

    /// <summary>
    /// Combines disjoint changes in common-state coordinates. Returns false for overlapping
    /// changes, atomic payloads or an unchanged side.
    /// </summary>
    static bool Combine(
        in KindTable table,
        KindId kind,
        ReadOnlySpan<byte> was,
        ReadOnlySpan<byte> mine,
        ReadOnlySpan<byte> theirs,
        out byte[] combined)
    {
        combined = null;

        // Only text and payloads of fixed-size elements have independently mergeable units here.
        // Anything else, opaque bytes and text after a header included, is decided whole.
        KindSchema schema = KindTable.SchemaOf(in table, kind);
        PayloadDiff.Shape shape = PayloadDiff.ShapeOf(in schema);
        if (shape != PayloadDiff.Shape.Text && shape != PayloadDiff.Shape.Array)
        {
            return false;
        }

        if (!PayloadDiff.Region(shape, in schema.Payload, was, mine,
                out int ourAt, out int ourRemoved, out int ourInserted))
        {
            return false;
        }

        if (!PayloadDiff.Region(shape, in schema.Payload, was, theirs,
                out int theirAt, out int theirRemoved, out int theirInserted))
        {
            return false;
        }

        int at;
        if (ourAt + ourRemoved <= theirAt)
        {
            // Ours comes first, so theirs has moved by the difference ours made.
            at = theirAt + ourInserted - ourRemoved;
        }
        else if (theirAt + theirRemoved <= ourAt)
        {
            // Theirs comes first, inside the part of ours that is still the common state.
            at = theirAt;
        }
        else
        {
            return false;
        }

        if (at < 0 || at + theirRemoved > mine.Length)
        {
            return false;
        }

        combined = new byte[mine.Length - theirRemoved + theirInserted];
        mine.Slice(0, at).CopyTo(combined);
        theirs.Slice(theirAt, theirInserted).CopyTo(new Span<byte>(combined, at, theirInserted));
        mine.Slice(at + theirRemoved).CopyTo(
            new Span<byte>(combined, at + theirInserted, mine.Length - at - theirRemoved));
        return true;
    }

    static int Containment(
        ref Source merged,
        in Source common,
        in Source theirs,
        in Lens lens,
        in Stands stands,
        NodeId node,
        ref MergeNote[] notes,
        int count)
    {
        NodeId was = SourceWalk.Parent(in common, node);
        NodeId mine = SourceWalk.Parent(in merged, node);
        NodeId want = Remap(lens.Nodes, SourceWalk.Parent(in theirs, node));

        if (want == was)
        {
            return count;
        }

        if (mine != was)
        {
            return mine == want
                ? Note(ref notes, count, node, Facet.Containment, Decision.Agreed,
                    "both moved it to the same place")
                : Note(ref notes, count, node, Facet.Containment, Decision.Conflict,
                    "both moved it, to different places; ours stands");
        }

        if (want.IsNone || !merged.IsLive(want))
        {
            return Note(ref notes, count, node, Facet.Containment, Decision.Unrepresentable,
                "they moved it under a node that is not here; ours stands");
        }

        if (stands.LeftOut?.Contains(node.Index) == true)
        {
            return Note(ref notes, count, node, Facet.Containment, Decision.Conflict,
                "they moved it to a place we put something else in; ours stands");
        }

        // Cycles are the one thing containment refuses, and a merge is exactly where two
        // innocent moves make one.
        if (Contains(in merged, node, want))
        {
            return Note(ref notes, count, node, Facet.Containment, Decision.Unrepresentable,
                "their move would make containment cyclic; ours stands");
        }

        SourceBuild.Move(ref merged, node, want, SourceWalk.ChildCount(in merged, want));
        return Note(ref notes, count, node, Facet.Containment, Decision.OneSide,
            "moved by them");
    }

    static int Edges(
        ref Source merged,
        in Source common,
        in Source theirs,
        in Lens lens,
        NodeId node,
        ref MergeNote[] notes,
        int count)
    {
        bool theyChanged = !SameRefs(in theirs, node, in lens, in common, node, in Lens.Same);
        if (!theyChanged)
        {
            return count;
        }

        bool weChanged = !SameRefs(in merged, node, in Lens.Same, in common, node, in Lens.Same);

        if (weChanged)
        {
            // Their side is the one that needs translating, whichever side of the
            // comparison it is written on.
            return SameRefs(in merged, node, in Lens.Same, in theirs, node, in lens)
                ? Note(ref notes, count, node, Facet.Edges, Decision.Agreed,
                    "both made the same change to the edges")
                : Note(ref notes, count, node, Facet.Edges, Decision.Conflict,
                    "both changed the edges; ours stands");
        }

        // Only theirs changed the reference run. Replace it as a whole to preserve reference
        // indices.
        for (int r = SourceWalk.RefCount(in merged, node) - 1; r >= 0; r--)
        {
            SourceBuild.RemoveRef(ref merged, node, r);
        }

        ReadOnlySpan<Ref> want = SourceWalk.References(in theirs, node);
        for (int r = 0; r < want.Length; r++)
        {
            Adopt(ref merged, in theirs, in lens, node, in want[r]);
        }

        return Note(ref notes, count, node, Facet.Edges, Decision.OneSide, "changed by them");
    }

    /// <summary>
    /// Decides a node's kind: theirs where only they changed it, and ours otherwise.
    /// </summary>
    static int KindOf(
        ref Source merged,
        in Source common,
        in Source theirs,
        in Lens lens,
        NodeId node,
        ref MergeNote[] notes,
        int count)
    {
        KindId was = common.Nodes[node.Index].Kind;
        KindId mine = merged.Nodes[node.Index].Kind;
        KindId want = Kind(in lens, theirs.Nodes[node.Index].Kind);

        if (want == was)
        {
            return count;
        }

        if (mine != was)
        {
            return mine == want
                ? Note(ref notes, count, node, Facet.Kind, Decision.Agreed,
                    "both retyped it the same way")
                : Note(ref notes, count, node, Facet.Kind, Decision.Conflict,
                    "both retyped it, to different kinds; ours stands");
        }

        SourceBuild.SetKind(ref merged, node, want);
        return Note(ref notes, count, node, Facet.Kind, Decision.OneSide, "retyped by them");
    }

    /// <summary>
    /// Whether side changed the node since the common state in any facet, read on the node alone,
    /// with side's kinds and relations read through its lens and ids as they are.
    /// </summary>
    static bool TouchedAnything(in Source common, in Source side, in Lens lens, NodeId node)
    {
        if (!side.IsLive(node) || !common.IsLive(node))
        {
            return false;
        }

        Lens numbers = lens;
        numbers.Nodes = null;

        return Kind(in lens, side.Nodes[node.Index].Kind) != common.Nodes[node.Index].Kind
            || !SourceWalk.SamePayload(in side, node, in common, node)
            || SourceWalk.Parent(in side, node) != SourceWalk.Parent(in common, node)
            || !SameOrder(SourceWalk.Children(in side, node), SourceWalk.Children(in common, node))
            || !SameRefs(in side, node, in numbers, in common, node, in Lens.Same);
    }

    /// <summary>
    /// Whether side changed anything beneath the node since the common state: a node the common
    /// state holds beneath it that side deleted or changed in any facet.
    /// </summary>
    static bool TouchedWithin(in Source common, in Source side, NodeId node)
    {
        var walk = new System.Collections.Generic.Stack<NodeId>();
        walk.Push(node);
        while (walk.Count > 0)
        {
            ReadOnlySpan<long> run = SourceWalk.Children(in common, walk.Pop());
            for (int c = 0; c < run.Length; c++)
            {
                NodeId child = new NodeId(run[c]);
                if (!side.IsLive(child) || TouchedAnything(in common, in side, in Lens.Same, child))
                {
                    return true;
                }
                walk.Push(child);
            }
        }
        return false;
    }

    /// <summary>Whether anything beneath the node here is live in theirs.</summary>
    static bool HoldsOneOf(in Source merged, in Source theirs, NodeId node)
    {
        var walk = new System.Collections.Generic.Stack<NodeId>();
        walk.Push(node);
        while (walk.Count > 0)
        {
            ReadOnlySpan<long> run = SourceWalk.Children(in merged, walk.Pop());
            for (int c = 0; c < run.Length; c++)
            {
                NodeId child = new NodeId(run[c]);
                if (theirs.IsLive(child))
                {
                    return true;
                }
                walk.Push(child);
            }
        }
        return false;
    }

    /// <summary>Marks the node and everything the common state holds beneath it as kept.</summary>
    static void KeepWhole(in Source common, NodeId node, bool[] kept)
    {
        var walk = new System.Collections.Generic.Stack<NodeId>();
        walk.Push(node);
        while (walk.Count > 0)
        {
            NodeId at = walk.Pop();
            if (at.Index >= 0 && at.Index < kept.Length)
            {
                kept[at.Index] = true;
            }

            ReadOnlySpan<long> run = SourceWalk.Children(in common, at);
            for (int c = 0; c < run.Length; c++)
            {
                walk.Push(new NodeId(run[c]));
            }
        }
    }

    /// <summary>Compares ordered reference runs after translating each side’s IDs and handles.</summary>
    static bool SameRefs(
        in Source left,
        NodeId leftNode,
        in Lens leftLens,
        in Source right,
        NodeId rightNode,
        in Lens rightLens)
    {
        ReadOnlySpan<Ref> a = SourceWalk.References(in left, leftNode);
        ReadOnlySpan<Ref> b = SourceWalk.References(in right, rightNode);

        if (a.Length != b.Length)
        {
            return false;
        }

        for (int i = 0; i < a.Length; i++)
        {
            if (Relation(in leftLens, a[i].Relation) != Relation(in rightLens, b[i].Relation))
            {
                return false;
            }

            if (Remap(leftLens.Nodes, a[i].Target)
                != Remap(rightLens.Nodes, b[i].Target))
            {
                return false;
            }

            if (!SourceWalk.EdgeData(in left, in a[i]).SequenceEqual(SourceWalk.EdgeData(in right, in b[i])))
            {
                return false;
            }
        }
        return true;
    }

    /// <summary>Compares graph state slot by slot: the same ids live, and each live node the same.</summary>
    static bool SameState(in Source a, in Source b)
    {
        if (a.NodeCount != b.NodeCount || a.Root != b.Root)
        {
            return false;
        }

        for (long i = 0; i < a.NodeCount; i++)
        {
            NodeId node = new NodeId(i);

            if (a.IsLive(node) != b.IsLive(node))
            {
                return false;
            }
            if (!a.IsLive(node))
            {
                continue;
            }

            if (a.Nodes[i].Kind != b.Nodes[i].Kind || a.Nodes[i].Parent != b.Nodes[i].Parent)
            {
                return false;
            }
            if (!SourceWalk.SamePayload(in a, node, in b, node))
            {
                return false;
            }
            if (!SameOrder(SourceWalk.Children(in a, node), SourceWalk.Children(in b, node)))
            {
                return false;
            }
            if (!SameRefs(in a, node, in Lens.Same, in b, node, in Lens.Same))
            {
                return false;
            }
        }
        return true;
    }

    static bool SameOrder(ReadOnlySpan<long> a, ReadOnlySpan<long> b)
    {
        return a.SequenceEqual(b);
    }

    static bool Contains(in Source src, NodeId maybeAncestor, NodeId node)
    {
        NodeId walk = node;
        int steps = 0;
        while (walk.IsSome && steps <= src.NodeCount)
        {
            if (walk == maybeAncestor)
            {
                return true;
            }
            walk = SourceWalk.Parent(in src, walk);
            steps++;
        }
        return false;
    }

    static int Note(
        ref MergeNote[] notes,
        int count,
        NodeId node,
        Facet facet,
        Decision how,
        string detail)
    {
        if (count == notes.Length)
        {
            Array.Resize(ref notes, notes.Length == 0 ? 16 : notes.Length * 2);
        }

        notes[count].Node = node;
        notes[count].Facet = facet;
        notes[count].How = how;
        notes[count].Detail = detail;
        return count + 1;
    }
}
