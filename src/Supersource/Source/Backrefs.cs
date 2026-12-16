using System;
using System.Runtime.InteropServices;

namespace Supersource;
/// <summary>One edge pointing at a node: who holds it, and which of their edges it is.</summary>
[StructLayout(LayoutKind.Sequential)]
public struct Backref
{
    public NodeId From;

    /// <summary>Index within the referring node’s reference run.</summary>
    public int RefIndex;
}

/// <summary>Where a target's edges lie in <see cref="Backrefs.Entries"/>.</summary>
[StructLayout(LayoutKind.Sequential)]
public struct BackrefRun
{
    public int Start;
    public int Count;
}

/// <summary>
/// Back-reference index with a contiguous run per target. Includes references from live nodes,
/// including references to deleted targets. Rebuilding reuses its arrays; the source graph remains
/// authoritative.
/// </summary>
public struct Backrefs
{
    /// <summary>
    /// Each target's run, by id. Held in pages, and a page gets entries of its own only when an
    /// edge points into it, so the index costs in proportion to the edges, whatever the next id.
    /// </summary>
    public IdTable<BackrefRun> Runs;

    public Backref[] Entries;
    public int EntryCount;

    /// <summary>
    /// Source identity, stamp and node count captured when the index was built. A revision count
    /// alone cannot distinguish independently loaded states.
    /// </summary>
    public SourceId Identity;
    public ulong BuiltAt;
    public long NodeCount;

    /// <summary>Checks whether the index describes the current source state.</summary>
    public static bool IsCurrent(in Backrefs index, in Source src)
    {
        return index.Runs != null
            && index.Identity == src.Identity
            && index.NodeCount == src.NodeCount
            && index.BuiltAt == src.Stamp;
    }

    /// <summary>
    /// Build, or rebuild in place. O(nodes + edges), visiting live nodes and the pages edges point
    /// into, and no allocation when the arrays already fit.
    /// </summary>
    public static void Build(in Source src, ref Backrefs index)
    {
        long slots = src.NodeCount;

        if (index.Runs == null || index.Runs.Length < slots)
        {
            index.Runs = IdTable<BackrefRun>.Create(slots);
        }
        else
        {
            index.Runs.Clear();
        }
        IdTable<BackrefRun> runs = index.Runs;

        // Pass one: how many edges point at each slot.
        int total = 0;
        for (long i = Source.NextLive(in src, 0); i < slots; i = Source.NextLive(in src, i + 1))
        {
            int offset = src.Nodes[i].RefOffset;
            int count = src.Nodes[i].RefCount;
            for (int r = 0; r < count; r++)
            {
                long target = src.Refs[offset + r].Target.Index;
                if (target < 0 || target >= slots)
                {
                    continue;   // unbound or out of range: there is no slot to index it under
                }

                runs.Take(target);
                runs[target].Count++;
                total++;
            }
        }

        // Counts become starts, over the pages an edge points into. Each count goes back to zero
        // to be the write cursor of the pass after.
        int running = 0;
        for (long i = 0; i < slots; i++)
        {
            if (!runs.Holds(i))
            {
                i = IdTable<BackrefRun>.NextPage(i) - 1;
                continue;
            }
            ref BackrefRun run = ref runs[i];
            run.Start = running;
            running += run.Count;
            run.Count = 0;
        }

        if (index.Entries == null || index.Entries.Length < total)
        {
            index.Entries = new Backref[total < 8 ? 8 : total];
        }

        // Place edges in source-slot order for stable results; each run's count grows back as its
        // edges arrive.
        for (long i = Source.NextLive(in src, 0); i < slots; i = Source.NextLive(in src, i + 1))
        {
            int offset = src.Nodes[i].RefOffset;
            int count = src.Nodes[i].RefCount;
            for (int r = 0; r < count; r++)
            {
                long target = src.Refs[offset + r].Target.Index;
                if (target < 0 || target >= slots)
                {
                    continue;
                }

                ref BackrefRun run = ref runs[target];
                int at = run.Start + run.Count;
                run.Count++;

                index.Entries[at].From = new NodeId(i);
                index.Entries[at].RefIndex = r;
            }
        }

        index.EntryCount = total;
        index.Identity = src.Identity;
        index.NodeCount = slots;
        index.BuiltAt = src.Stamp;
    }

    /// <summary>Returns incoming edges ordered by referring node. Out-of-range targets return an empty span.</summary>
    public static ReadOnlySpan<Backref> To(in Backrefs index, NodeId target)
    {
        if (index.Runs == null || target.Index < 0 || target.Index >= index.NodeCount)
        {
            return ReadOnlySpan<Backref>.Empty;
        }

        BackrefRun run = index.Runs[target.Index];
        return new ReadOnlySpan<Backref>(index.Entries, run.Start, run.Count);
    }

    /// <summary>How many edges point at this node.</summary>
    public static int CountTo(in Backrefs index, NodeId target)
    {
        if (index.Runs == null || target.Index < 0 || target.Index >= index.NodeCount)
        {
            return 0;
        }
        return index.Runs[target.Index].Count;
    }
}
