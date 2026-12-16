using System;
using System.Collections.Generic;
using Supersource.Kinds;

namespace Supersource.Compare;

public static partial class Merge
{
    /// <summary>
    /// What was decided about nodes theirs put in the place of another, by their ids. Both are null
    /// until a node is in them.
    /// </summary>
    struct Stands
    {
        /// <summary>Each node they made that reads the same as one of ours in the same place, and ours.</summary>
        public Dictionary<long, long> Same;

        /// <summary>
        /// The nodes they put where what we have stands: one they made does not come across, with
        /// everything in it, and one they moved there stays where it is here.
        /// </summary>
        public HashSet<long> LeftOut;
    }

    /// <summary>
    /// Finds the nodes both sides put something in the place of. A child is replaced where it is gone
    /// from its parent and something else follows the child it followed. Two different replacements
    /// are two versions of one node, and a conflict.
    ///
    /// A child that is the only one of its kind under its parent in every state, as a function's body
    /// is, stays the only one: ours stands and theirs is left out, also where they replaced it and we
    /// changed it. Among several of one kind, as the layers of a picture are, both stay and nothing is
    /// lost.
    ///
    /// A place says something only where the parent's kind says that the order of its children does,
    /// or where the parent holds one child in every state. The children of any other parent are a
    /// collection, in which two new ones are two.
    /// </summary>
    static Stands Replaced(
        in Source common,
        in Source ours,
        in Source theirs,
        in KindTable table,
        in Lens lens,
        bool[] kept,
        ref MergeNote[] notes,
        ref int noteCount)
    {
        Stands stands = default;

        for (long i = 0; i < common.NodeCount; i++)
        {
            NodeId parent = new NodeId(i);
            if (!common.IsLive(parent) || !ours.IsLive(parent) || !theirs.IsLive(parent))
            {
                continue;
            }

            ReadOnlySpan<long> was = SourceWalk.Children(in common, parent);
            ReadOnlySpan<long> mine = SourceWalk.Children(in ours, parent);
            ReadOnlySpan<long> yours = SourceWalk.Children(in theirs, parent);
            if (was.Length == 0 || SameOrder(was, yours))
            {
                continue;
            }

            bool alone = was.Length == 1 && mine.Length == 1 && yours.Length == 1;
            if (!alone && !KindTable.SchemaOf(in table, common.Nodes[i].Kind).ChildOrderSignificant)
            {
                continue;
            }

            HashSet<long> before = SetOf(was);
            Dictionary<long, List<long>> put = null, putHere = null;

            // Two children replaced side by side share one place, which is decided once.
            var decided = new HashSet<long>();

            // The nearest child before this one that each side still has here, and none at the start.
            long after = NodeId.None.Index, afterHere = NodeId.None.Index;
            for (int c = 0; c < was.Length; c++)
            {
                NodeId child = new NodeId(was[c]);
                bool here = ours.Parent(child) == parent;
                long place = after, placeHere = afterHere;
                afterHere = here ? was[c] : afterHere;
                if (theirs.Parent(child) == parent)
                {
                    after = was[c];
                    continue;
                }

                put ??= Added(yours, before);
                if (!put.TryGetValue(place, out List<long> theirPut))
                {
                    continue;
                }

                // Ours and theirs of a child that is the only one of its kind, and none of one that is not.
                KindId kind = common.Nodes[child.Index].Kind;
                NodeId ourOnly = alone ? new NodeId(mine[0]) : OnlyOne(in ours, in Lens.Same, mine, kind);
                NodeId theirOnly = alone ? new NodeId(yours[0]) : OnlyOne(in theirs, in lens, yours, kind);
                bool only = ourOnly.IsSome && theirPut.Contains(theirOnly.Index)
                    && OnlyOne(in common, in Lens.Same, was, kind).IsSome;

                if (here)
                {
                    // Where we left the child alone, their delete takes it and theirs takes its place.
                    if (!only || theirs.IsLive(child) || !Touched(in common, in ours, child))
                    {
                        continue;
                    }

                    KeepWhole(in common, child, kept);
                    LeaveOut(ref stands, theirOnly);
                    noteCount = Note(ref notes, noteCount, child, Facet.Existence, Decision.Conflict,
                        "they replaced it and we changed it; ours stands");
                    continue;
                }

                putHere ??= Added(mine, before);
                if (!putHere.TryGetValue(placeHere, out List<long> ourPut))
                {
                    continue;
                }

                only &= ourPut.Contains(ourOnly.Index);
                if (only)
                {
                    ourPut = new List<long> { ourOnly.Index };
                    theirPut = new List<long> { theirOnly.Index };
                }
                else if (!decided.Add(place))
                {
                    continue;
                }

                NodeId first = new NodeId(ourPut[0]);
                string both = "both replaced " + child + " under " + parent;
                if (SameTrees(in common, in ours, in theirs, in lens, ourPut, theirPut, ref stands))
                {
                    noteCount = Note(ref notes, noteCount, first, Facet.Existence, Decision.Agreed,
                        both + " with the same");
                    continue;
                }

                if (only)
                {
                    LeaveOut(ref stands, theirOnly);
                }
                noteCount = Note(ref notes, noteCount, first, Facet.Existence, Decision.Conflict,
                    both + " with something different; " + (only ? "ours stands" : "both are here"));
            }
        }

        return stands;
    }

    static NodeId Parent(this in Source src, NodeId node) =>
        src.IsLive(node) ? SourceWalk.Parent(in src, node) : NodeId.None;

    static bool Touched(in Source common, in Source side, NodeId node) =>
        TouchedAnything(in common, in side, in Lens.Same, node) || TouchedWithin(in common, in side, node);

    static void LeaveOut(ref Stands stands, NodeId theirs)
    {
        stands.LeftOut ??= new HashSet<long>();
        stands.LeftOut.Add(theirs.Index);
    }

    /// <summary>The child of one kind in a run, and none where the run has no such child or several.</summary>
    static NodeId OnlyOne(in Source src, in Lens lens, ReadOnlySpan<long> run, KindId kind)
    {
        NodeId only = NodeId.None;
        for (int i = 0; i < run.Length; i++)
        {
            if (Kind(in lens, src.Nodes[run[i]].Kind) != kind)
            {
                continue;
            }
            if (only.IsSome)
            {
                return NodeId.None;
            }
            only = new NodeId(run[i]);
        }
        return only;
    }

    /// <summary>
    /// The children in a run that were not there before, in order, by the child from before that they
    /// follow, or by none at the start of the run.
    /// </summary>
    static Dictionary<long, List<long>> Added(ReadOnlySpan<long> run, HashSet<long> before)
    {
        var added = new Dictionary<long, List<long>>();
        long after = NodeId.None.Index;
        for (int i = 0; i < run.Length; i++)
        {
            if (before.Contains(run[i]))
            {
                after = run[i];
                continue;
            }

            if (!added.TryGetValue(after, out List<long> here))
            {
                added[after] = here = new List<long>();
            }
            here.Add(run[i]);
        }
        return added;
    }

    static HashSet<long> SetOf(ReadOnlySpan<long> run)
    {
        var set = new HashSet<long>(run.Length);
        for (int i = 0; i < run.Length; i++)
        {
            set.Add(run[i]);
        }
        return set;
    }

    /// <summary>
    /// Whether the two runs read the same: the same nodes from the common state, and nodes each side
    /// made with the same kind, payload, children and references. A reference to another node both
    /// made reads the same where that node does, in the same place. Adds each pair to
    /// <see cref="Stands.Same"/> when they do, and nothing when they do not.
    /// </summary>
    static bool SameTrees(
        in Source common,
        in Source ours,
        in Source theirs,
        in Lens lens,
        List<long> ourRun,
        List<long> theirRun,
        ref Stands stands)
    {
        if (ourRun.Count != theirRun.Count)
        {
            return false;
        }

        var pairs = stands.Same == null
            ? new Dictionary<long, long>()
            : new Dictionary<long, long>(stands.Same);
        var taken = new HashSet<long>(pairs.Values);

        var left = new Stack<(NodeId Mine, NodeId Yours)>();
        for (int i = 0; i < ourRun.Count; i++)
        {
            left.Push((new NodeId(ourRun[i]), new NodeId(theirRun[i])));
        }

        while (left.Count > 0)
        {
            (NodeId mine, NodeId yours) = left.Pop();
            bool made = MadeBy(in common, in theirs, yours);
            if (made != MadeBy(in common, in ours, mine))
            {
                return false;
            }

            // What both have from the common state is decided on its own.
            if (!made)
            {
                if (mine != yours)
                {
                    return false;
                }
                continue;
            }

            if (pairs.TryGetValue(yours.Index, out long paired))
            {
                if (paired != mine.Index)
                {
                    return false;
                }
                continue;
            }

            ReadOnlySpan<long> ourChildren = SourceWalk.Children(in ours, mine);
            ReadOnlySpan<long> theirChildren = SourceWalk.Children(in theirs, yours);
            ReadOnlySpan<Ref> ourRefs = SourceWalk.References(in ours, mine);
            ReadOnlySpan<Ref> theirRefs = SourceWalk.References(in theirs, yours);
            if (!taken.Add(mine.Index)
                || ours.Nodes[mine.Index].Kind != Kind(in lens, theirs.Nodes[yours.Index].Kind)
                || ourChildren.Length != theirChildren.Length
                || ourRefs.Length != theirRefs.Length
                || !SourceWalk.SamePayload(in ours, mine, in theirs, yours))
            {
                return false;
            }

            pairs[yours.Index] = mine.Index;
            left.Push((SourceWalk.Parent(in ours, mine), SourceWalk.Parent(in theirs, yours)));
            for (int i = 0; i < ourChildren.Length; i++)
            {
                left.Push((new NodeId(ourChildren[i]), new NodeId(theirChildren[i])));
            }

            for (int i = 0; i < ourRefs.Length; i++)
            {
                if (ourRefs[i].Relation != Relation(in lens, theirRefs[i].Relation)
                    || ourRefs[i].IsUnbound != theirRefs[i].IsUnbound
                    || !SourceWalk.EdgeData(in ours, in ourRefs[i])
                        .SequenceEqual(SourceWalk.EdgeData(in theirs, in theirRefs[i])))
                {
                    return false;
                }
                if (!ourRefs[i].IsUnbound)
                {
                    left.Push((ourRefs[i].Target, theirRefs[i].Target));
                }
            }
        }

        stands.Same = pairs;
        return true;
    }

    /// <summary>
    /// Puts the children of one node of theirs in their order in the merge, once every child is
    /// under its parent.
    ///
    /// A child that came across, made by them or moved there, follows the sibling it follows in
    /// theirs, or the nearest one before it that is here, and goes first where none is. Where we
    /// added children at the same place, ours come first. Their reorder of the children all three
    /// states hold here is taken where we did not reorder them, and each child we added stays after
    /// the one it followed.
    /// </summary>
    static int Arrange(
        ref Source merged,
        in Source common,
        in Source ours,
        in Source theirs,
        in Lens lens,
        NodeId parent,
        ref MergeNote[] notes,
        int count)
    {
        NodeId here = Remap(lens.Nodes, parent);
        ReadOnlySpan<long> yours = SourceWalk.Children(in theirs, parent);
        bool shared = common.IsLive(parent);
        ReadOnlySpan<long> was = shared ? SourceWalk.Children(in common, parent) : default;
        if (yours.Length == 0 || !merged.IsLive(here) || (shared && SameOrder(was, yours)))
        {
            return count;
        }

        // A node they made has a fresh id here, which ours does not hold.
        ReadOnlySpan<long> mine = ours.IsLive(here) ? SourceWalk.Children(in ours, here) : default;
        ReadOnlySpan<long> have = SourceWalk.Children(in merged, here);
        HashSet<long> before = SetOf(was), held = SetOf(mine), present = SetOf(have);

        var wanted = new List<long>(yours.Length);
        for (int i = 0; i < yours.Length; i++)
        {
            long child = Remap(lens.Nodes, new NodeId(yours[i])).Index;
            if (present.Contains(child))
            {
                wanted.Add(child);
            }
        }
        var want = new HashSet<long>(wanted);

        // The children all three states hold here, in the order of each.
        bool Stays(long child) => before.Contains(child) && held.Contains(child) && want.Contains(child);
        List<long> wasOrder = Where(was, Stays), ourOrder = Where(mine, Stays);
        List<long> theirOrder = wanted.FindAll(Stays);

        bool reorder = false;
        if (!Same(wasOrder, theirOrder))
        {
            if (Same(wasOrder, ourOrder))
            {
                reorder = true;
                count = Note(ref notes, count, here, Facet.ChildOrder, Decision.OneSide, "reordered by them");
            }
            else
            {
                count = Same(ourOrder, theirOrder)
                    ? Note(ref notes, count, here, Facet.ChildOrder, Decision.Agreed,
                        "both reordered it the same way")
                    : Note(ref notes, count, here, Facet.ChildOrder, Decision.Conflict,
                        "both reordered the children; ours stands");
            }
        }

        // What is here without what came across, in our order or in theirs.
        List<long> run = Where(have, child => held.Contains(child) || !want.Contains(child));
        if (reorder)
        {
            var moving = new HashSet<long>(theirOrder);
            Dictionary<long, List<long>> following = Added(run.ToArray(), moving);
            run = following.TryGetValue(NodeId.None.Index, out List<long> first) ? first : new List<long>();
            foreach (long child in theirOrder)
            {
                run.Add(child);
                if (following.TryGetValue(child, out List<long> rest))
                {
                    run.AddRange(rest);
                }
            }
        }

        // What came across, by the child it follows.
        var anchors = new HashSet<long>(run);
        anchors.IntersectWith(want);
        Dictionary<long, List<long>> arrived = Added(wanted.ToArray(), anchors);

        var final = new List<long>(have.Length);
        arrived.TryGetValue(NodeId.None.Index, out List<long> waiting);
        foreach (long child in run)
        {
            // One only we have here stays right after the child before it.
            if (anchors.Contains(child) || before.Contains(child))
            {
                final.AddRange(waiting ?? (IEnumerable<long>)Array.Empty<long>());
                arrived.TryGetValue(child, out waiting);
            }
            final.Add(child);
        }
        final.AddRange(waiting ?? (IEnumerable<long>)Array.Empty<long>());

        for (int at = 0; at < final.Count; at++)
        {
            ReadOnlySpan<long> now = SourceWalk.Children(in merged, here);
            if (now[at] != final[at])
            {
                SourceBuild.ReorderChild(ref merged, here, at + now.Slice(at).IndexOf(final[at]), at);
            }
        }

        return count;
    }

    static List<long> Where(ReadOnlySpan<long> run, Predicate<long> keep)
    {
        var kept = new List<long>(run.Length);
        for (int i = 0; i < run.Length; i++)
        {
            if (keep(run[i]))
            {
                kept.Add(run[i]);
            }
        }
        return kept;
    }

    static bool Same(List<long> a, List<long> b) =>
        System.Runtime.InteropServices.CollectionsMarshal.AsSpan(a)
            .SequenceEqual(System.Runtime.InteropServices.CollectionsMarshal.AsSpan(b));
}
