using System;
using System.Buffers;
using System.Buffers.Binary;
using System.Collections.Generic;
using System.Security.Cryptography;
using Supersource.Kinds;

namespace Supersource.Compare;

/// <summary>
/// A tree's fingerprint: a SHA-256 over a node and everything under it, the same in two states of
/// a source exactly when the node's tree reads the same in both. History, version control and a
/// log ask one question of two states, whether a part changed, and this answers it in one
/// comparison without either reader knowing what the part is.
/// </summary>
/// <remarks>
/// Each node of the tree is hashed in order, parent before children and children in their order:
/// its kind's identity (library and number, never the label, so renaming a kind within its library
/// changes no fingerprint), its payload's length and bytes as stored, each reference's relation
/// identity, whether its target is inside the tree, the target's place in the tree or its id when
/// outside, and the reference's own data, and last the number of children, which closes the node.
/// Ids of the tree's own nodes and the tree's place in its parent stay out, so a part written again
/// with new inner ids, or moved, keeps its fingerprint.
/// </remarks>
public static class TreeFingerprint
{
    /// <summary>A fingerprint's length in bytes.</summary>
    public const int Size = 32;

    /// <summary>
    /// The fingerprint of the tree under <paramref name="id"/>, or null when the node is not live
    /// in this state. Payloads are read in windows, so a large one costs its size in reads and no
    /// more in memory.
    /// </summary>
    public static byte[] Of(in Source src, in KindTable table, NodeId id)
    {
        if (!IsLive(in src, id)) return null;

        // Each node's place in the tree, in the order it is hashed.
        var order = new List<long>();
        var place = new Dictionary<long, long>();
        var pending = new Stack<long>();
        pending.Push(id.Index);
        while (pending.Count > 0)
        {
            long node = pending.Pop();
            place[node] = order.Count;
            order.Add(node);
            ReadOnlySpan<long> children = SourceWalk.Children(in src, new NodeId(node));
            for (int i = children.Length - 1; i >= 0; i--) pending.Push(children[i]);
        }

        using var hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        Span<byte> word = stackalloc byte[8];
        byte[] window = null;
        try
        {
            foreach (long node in order)
            {
                var at = new NodeId(node);
                Name(hash, KindTable.NameOf(in table, src.Nodes[node].Kind), word);

                long length = SourceWalk.PayloadLength(in src, at);
                Number(hash, length, word);
                if (length <= int.MaxValue && SourceWalk.IsContiguous(in src, at))
                {
                    hash.AppendData(SourceWalk.Payload(in src, at));
                }
                else
                {
                    window ??= ArrayPool<byte>.Shared.Rent((int)Math.Min(length, SourceWalk.Window));
                    for (long from = 0; from < length; from += window.Length)
                    {
                        int count = (int)Math.Min(window.Length, length - from);
                        SourceWalk.ReadPayload(in src, at, from, new Span<byte>(window, 0, count));
                        hash.AppendData(new ReadOnlySpan<byte>(window, 0, count));
                    }
                }

                foreach (Ref r in SourceWalk.References(in src, at))
                {
                    Name(hash, KindTable.RelationNameOf(in table, r.Relation), word);
                    bool inside = place.TryGetValue(r.Target.Index, out long within);
                    hash.AppendData(inside ? Inside : Outside);
                    Number(hash, inside ? within : r.Target.Index, word);
                    ReadOnlySpan<byte> data = SourceWalk.EdgeData(in src, in r);
                    Number(hash, data.Length, word);
                    hash.AppendData(data);
                }

                Number(hash, SourceWalk.Children(in src, at).Length, word);
            }
        }
        finally
        {
            if (window != null) ArrayPool<byte>.Shared.Return(window);
        }
        return hash.GetHashAndReset();
    }

    /// <summary>
    /// Each direct child of <paramref name="id"/> with its tree's fingerprint, in child order, or
    /// null when the node is not live. The children's trees do not overlap, so the list for a
    /// source's root is one pass over the source.
    /// </summary>
    public static (NodeId Child, byte[] Fingerprint)[] OfChildren(in Source src, in KindTable table, NodeId id)
    {
        if (!IsLive(in src, id)) return null;
        ReadOnlySpan<long> children = SourceWalk.Children(in src, id);
        var prints = new (NodeId, byte[])[children.Length];
        for (int i = 0; i < children.Length; i++)
        {
            var child = new NodeId(children[i]);
            prints[i] = (child, Of(in src, in table, child));
        }
        return prints;
    }

    static readonly byte[] Inside = { 1 };
    static readonly byte[] Outside = { 0 };

    static bool IsLive(in Source src, NodeId id)
    {
        return !id.IsNone && id.Index >= 0 && id.Index < src.NodeCount && src.IsLive(id);
    }

    /// <summary>A kind's or a relation's identity: its library and its number in that library.</summary>
    static void Name(IncrementalHash hash, QualifiedName name, Span<byte> word)
    {
        Number(hash, (long)name.Library.Hi, word);
        Number(hash, (long)name.Library.Lo, word);
        Number(hash, (long)name.Local, word);
    }

    static void Number(IncrementalHash hash, long value, Span<byte> word)
    {
        BinaryPrimitives.WriteInt64LittleEndian(word, value);
        hash.AppendData(word);
    }
}
