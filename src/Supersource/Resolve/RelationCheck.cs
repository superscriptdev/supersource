using System;
using Supersource.Kinds;

namespace Supersource.Resolve;
public enum FindingKind
{
    /// <summary>Node kind has no defined schema.</summary>
    UnresolvedKind = 1,

    /// <summary>Bound target is not live.</summary>
    DanglingReference,

    /// <summary>Reference has no target: an unbound reference.</summary>
    Unbound,
}

public struct Finding
{
    public FindingKind Kind;
    public NodeId Node;

    /// <summary>Index of the reference on that node, or -1 when the finding is about the node itself.</summary>
    public int RefIndex;

    public string Detail;
}

/// <summary>
/// Reports kinds with no schema, and unbound and dangling references, without rejecting or
/// modifying the source. A link of any relation may leave a piece of any kind: a kind lists no
/// relations (Quire docs/proposals/101, decision 5), and what a family's pieces may link to is a
/// check in the family's own code.
/// </summary>
public static class RelationCheck
{
    public static int Check(
        in Source src,
        in KindTable table,
        ref Finding[] into)
    {
        if (into == null)
        {
            into = new Finding[16];
        }

        int count = 0;

        for (long i = Source.NextLive(in src, 0); i < src.NodeCount; i = Source.NextLive(in src, i + 1))
        {
            NodeId id = new NodeId(i);
            if (!src.IsLive(id))
            {
                continue;
            }

            KindId kind = src.Nodes[i].Kind;

            if (!KindTable.HasSchema(in table, kind))
            {
                QualifiedName name = KindTable.NameOf(in table, kind);
                Add(ref into, ref count, FindingKind.UnresolvedKind, id, -1,
                    "no embedded schema for " + (name.IsNone ? "an unnamed kind" : name.ToString()));
                // A piece no schema describes reports that alone.
                continue;
            }

            ReadOnlySpan<Ref> refs = SourceWalk.References(in src, id);
            for (int r = 0; r < refs.Length; r++)
            {
                RefState state = SourceWalk.StateOf(in src, in refs[r]);
                if (state == RefState.Unbound)
                {
                    Add(ref into, ref count, FindingKind.Unbound, id, r,
                        "unbound: \"" + Text(SourceWalk.Label(in src, in refs[r])) + "\"");
                }
                else if (state != RefState.Bound)
                {
                    Add(ref into, ref count, FindingKind.DanglingReference, id, r,
                        "names " + refs[r].Target + (state == RefState.Dangling
                            ? ", which no longer exists"
                            : ", which this source never had"));
                }
            }
        }

        return count;
    }

    static string Text(ReadOnlySpan<byte> bytes)
    {
        return bytes.Length == 0 ? "" : System.Text.Encoding.UTF8.GetString(bytes);
    }

    static void Add(
        ref Finding[] into,
        ref int count,
        FindingKind kind,
        NodeId node,
        int refIndex,
        string detail)
    {
        if (count == into.Length)
        {
            Array.Resize(ref into, into.Length == 0 ? 16 : into.Length * 2);
        }
        into[count].Kind = kind;
        into[count].Node = node;
        into[count].RefIndex = refIndex;
        into[count].Detail = detail;
        count++;
    }
}
