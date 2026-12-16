using System;
using Supersource.Kinds;

namespace Supersource.Format;

/// <summary>
/// A source in blocks, read a block at a time (Quire docs/proposals/104, "The file in blocks"). Opening
/// reads the header sections, the outline and the index, so a program lists the parts at once and
/// shows each part's stand-in until its block is read. <see cref="ReadBlock"/> adds a block's nodes to
/// <see cref="File"/>, and a part read alone holds its subtree whole. A block not read yet and a block
/// this copy does not hold are one state to the program above.
/// </summary>
public sealed class BlockedSource
{
    /// <summary>The source, holding the nodes of the blocks read so far.</summary>
    public SourceFile File;

    /// <summary>Each top-level part: its id, kind, label and block.</summary>
    public OutlinePart[] Outline;

    /// <summary>Each block: where it lies, its length, its hash and whether this copy holds it.</summary>
    public BlockEntry[] Index;

    internal byte[] Bytes;
    internal KindId[] Kinds;
    internal RelationId[] Relations;
    internal int[] KindLength, RelationLength;
    internal bool[] Done;
    internal int PieceBytes;

    /// <summary>Whether the block's nodes are in <see cref="File"/>.</summary>
    public bool IsRead(int block)
    {
        return Done[block];
    }

    /// <summary>
    /// Reads one block's nodes into <see cref="File"/>: <see cref="BlockRead.NotHeld"/> when this copy
    /// lacks it, and <see cref="BlockRead.Damaged"/>, with nothing read, when its bytes do not match the
    /// index's hash. Reading a block twice reads it once.
    /// </summary>
    public BlockRead ReadBlock(int block)
    {
        if (block < 0 || block >= Index.Length)
        {
            throw new ArgumentOutOfRangeException(nameof(block), "the index lists " + Index.Length + " blocks");
        }
        if (Done[block])
        {
            return BlockRead.Read;
        }
        BlockEntry entry = Index[block];
        if (entry.IsPiece)
        {
            // A piece of a payload is read with the block of its node.
            return ReadBlock(entry.Owner);
        }
        if (!entry.Held)
        {
            return BlockRead.NotHeld;
        }
        ReadOnlySpan<byte> bytes = Bytes.AsSpan((int)entry.Offset, (int)entry.Length);
        if (!ContentHash.Of(bytes).Equals(entry.Hash))
        {
            return BlockRead.Damaged;
        }

        // The pieces of its large payloads, all held and whole before anything is read.
        var pieces = SourceRead.PiecesOf(Index, block);
        foreach (var list in pieces.Values)
        {
            foreach (BlockEntry piece in list)
            {
                if (!piece.Held) return BlockRead.NotHeld;
                if (!ContentHash.Of(Bytes.AsSpan((int)piece.Offset, (int)piece.Length)).Equals(piece.Hash)) return BlockRead.Damaged;
            }
        }
        ByteReader r;
        if (entry.Codec == BlockLayout.Stored)
        {
            r = ByteReader.Over(Bytes, (int)entry.Offset, (int)entry.Length);
        }
        else
        {
            try
            {
                r = ByteReader.Over(BlockLayout.Raw(bytes, in entry));
            }
            catch (FormatCorruptException)
            {
                return BlockRead.Damaged;
            }
        }
        SourceRead.Runs(ref r, ref File.Src, (int)File.Src.NodeCount, Kinds, Relations, KindLength, RelationLength, -1,
            pieces.Count == 0 ? null : new System.Collections.Generic.HashSet<long>(pieces.Keys));
        foreach (var (node, list) in pieces)
        {
            SourceRead.Place(ref File.Src, node, list, PieceBytes, p => Bytes.AsSpan((int)p.Offset, (int)p.Length).ToArray());
        }
        SourceRead.Contain(ref File.Src, strict: false);
        Done[block] = true;
        return BlockRead.Read;
    }

    /// <summary>
    /// A block's bytes as this copy holds them, to send to a copy that lacks it
    /// (<see cref="SourceWrite.AppendBlock"/>), or null for a block this copy does not hold.
    /// </summary>
    public byte[] BytesOf(int block)
    {
        BlockEntry entry = Index[block];
        return entry.Held ? Bytes.AsSpan((int)entry.Offset, (int)entry.Length).ToArray() : null;
    }

    /// <summary>The block that holds a part, by the part's node, or -1 for a node that is no part.</summary>
    public int BlockOf(NodeId part)
    {
        foreach (OutlinePart entry in Outline)
        {
            if (entry.Node.Equals(part)) return entry.Block;
        }
        return -1;
    }
}
