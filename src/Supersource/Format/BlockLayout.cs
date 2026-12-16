using System;
using System.Collections.Generic;
using Supersource.Kinds;

namespace Supersource.Format;

/// <summary>A top-level part of a source as the outline names it, before any of its nodes is read.</summary>
public readonly struct OutlinePart
{
    public readonly NodeId Node;
    public readonly KindId Kind;

    /// <summary>The part's payload when its kind holds text, such as a declaration's name, else empty.</summary>
    public readonly string Label;

    /// <summary>The block that holds the part's nodes.</summary>
    public readonly int Block;

    public OutlinePart(NodeId node, KindId kind, string label, int block)
    {
        Node = node;
        Kind = kind;
        Label = label;
        Block = block;
    }
}

/// <summary>One block as the index lists it.</summary>
public readonly struct BlockEntry
{
    /// <summary>Where the block's bytes start in the file, and how many there are.</summary>
    public readonly long Offset, Length;

    /// <summary>The SHA-256 of the block's bytes as the file stores them, checked before they are used.</summary>
    public readonly ContentHash Hash;

    /// <summary>Whether this copy holds the block. A partial copy lists the blocks it lacks.</summary>
    public readonly bool Held;

    /// <summary>How the block is stored: <see cref="BlockLayout.Stored"/> as it is, <see cref="BlockLayout.Deflated"/> compressed.</summary>
    public readonly byte Codec;

    /// <summary>How many bytes the block holds once it is decompressed: its <see cref="Length"/> when it is stored as it is.</summary>
    public readonly long RawLength;

    /// <summary>
    /// For a piece of a large payload, the block that holds its node, else -1: a payload larger than a
    /// block's share lies in pieces of its own, so a block written again never carries it along.
    /// </summary>
    public readonly int Owner;

    /// <summary>For a piece of a payload, its node and which piece of the payload it is.</summary>
    public readonly long Node, Piece;

    public BlockEntry(long offset, long length, ContentHash hash, bool held, byte codec = 0, long rawLength = -1,
        int owner = -1, long node = 0, long piece = 0)
    {
        Offset = offset;
        Length = length;
        Hash = hash;
        Held = held;
        Codec = codec;
        RawLength = rawLength < 0 ? length : rawLength;
        Owner = owner;
        Node = node;
        Piece = piece;
    }

    /// <summary>The same block, lying elsewhere.</summary>
    public BlockEntry At(long offset, bool held)
    {
        return new BlockEntry(offset, Length, Hash, held, Codec, RawLength, Owner, Node, Piece);
    }

    public bool IsPiece => Owner >= 0;
}

/// <summary>What reading one block came to.</summary>
public enum BlockRead
{
    /// <summary>Its nodes are in the source now.</summary>
    Read,

    /// <summary>This copy does not hold it.</summary>
    NotHeld,

    /// <summary>Its bytes do not match the index's hash, so nothing of it was read.</summary>
    Damaged,
}

/// <summary>
/// How a source is cut into blocks (major 7, Quire docs/proposals/104): the root and every node
/// outside the parts in block 0, and each top-level part's subtree in a block of its own, where small
/// neighbours share one. A part is a child of the root, as a declaration is of a module.
/// </summary>
internal static class BlockLayout
{
    /// <summary>A part with fewer nodes than this shares a block with its small neighbours.</summary>
    const int SmallPart = 64;

    /// <summary>A shared block takes small parts until it holds this many nodes.</summary>
    const int SharedNodes = 1024;

    /// <summary>A label longer than this is left out of the outline.</summary>
    const int LabelBytes = 256;

    internal sealed class Cut
    {
        /// <summary>Each block's nodes, in ascending id.</summary>
        public List<long[]> Blocks = new();
        public List<(NodeId Node, int Block)> Parts = new();
    }

    /// <summary>
    /// The sections before the nodes, in the order a file has them, which the index's header hash covers,
    /// each by its last copy in the file: what a reader takes before any block.
    /// </summary>
    /// <summary>
    /// A block's share of one payload: a larger payload lies in pieces of its own, so a block of nodes
    /// written again never carries it along.
    /// </summary>
    public const int PayloadShare = 1 << 16;

    /// <summary>A block stored as it is.</summary>
    public const byte Stored = 0;

    /// <summary>A block compressed by raw Deflate (RFC 1951).</summary>
    public const byte Deflated = 1;

    /// <summary>
    /// A block's bytes as a save stores them: deflated at <paramref name="level"/>, from 1 the fastest to 9
    /// the smallest, when that makes them smaller, and as they are otherwise or at level 0.
    /// </summary>
    internal static byte[] Store(byte[] raw, int level, out byte codec)
    {
        codec = Stored;
        if (level <= 0 || raw.Length < 64) return raw;
        using var into = new System.IO.MemoryStream(raw.Length / 2 + 64);
        using (var deflate = new System.IO.Compression.DeflateStream(into,
            new System.IO.Compression.ZLibCompressionOptions { CompressionLevel = Math.Min(level, 9) }, leaveOpen: true))
        {
            deflate.Write(raw);
        }
        if (into.Length >= raw.Length) return raw;
        codec = Deflated;
        return into.ToArray();
    }

    /// <summary>A stored block's bytes as they are, decompressed to exactly the length the index gives them.</summary>
    internal static byte[] Raw(ReadOnlySpan<byte> stored, in BlockEntry entry)
    {
        if (entry.Codec == Stored) return stored.ToArray();
        byte[] raw = new byte[entry.RawLength];
        using var from = new System.IO.MemoryStream(stored.ToArray(), writable: false);
        using var inflate = new System.IO.Compression.DeflateStream(from, System.IO.Compression.CompressionMode.Decompress);
        try
        {
            int done = 0;
            while (done < raw.Length)
            {
                int got = inflate.Read(raw, done, raw.Length - done);
                if (got <= 0) throw new FormatCorruptException("a compressed block ends before the " + raw.Length + " bytes the index gives it");
                done += got;
            }
            if (inflate.Read(new byte[1], 0, 1) != 0) throw new FormatCorruptException("a compressed block holds more than the index gives it");
        }
        catch (System.IO.InvalidDataException)
        {
            throw new FormatCorruptException("a compressed block is damaged");
        }
        return raw;
    }

    internal static readonly SectionId[] HeaderIds =
    {
        SectionId.Identity, SectionId.KindNames, SectionId.RelationNames, SectionId.ShapeHashes, SectionId.Pins,
        SectionId.Schemas, SectionId.Meanings, SectionId.Descriptions, SectionId.Outline,
    };

    /// <summary>The header hash over each header section's bytes, null for one the file lacks.</summary>
    internal static ContentHash HeaderHash(byte[][] sections)
    {
        using var hash = System.Security.Cryptography.IncrementalHash.CreateHash(System.Security.Cryptography.HashAlgorithmName.SHA256);
        Span<byte> length = stackalloc byte[8];
        foreach (byte[] bytes in sections)
        {
            // Each section's length first, so no two lists of sections hash alike.
            System.Buffers.Binary.BinaryPrimitives.WriteInt64LittleEndian(length, bytes == null ? -1 : bytes.Length);
            hash.AppendData(length);
            if (bytes != null) hash.AppendData(bytes);
        }
        return ContentHash.FromDigest(hash.GetCurrentHash());
    }

    internal static int HeaderAt(SectionId id)
    {
        return Array.IndexOf(HeaderIds, id);
    }

    internal static Cut Of(in SourceFile file)
    {
        ref readonly Source src = ref file.Src;
        var cut = new Cut();
        var inPart = new bool[src.NodeCount];
        var rest = new List<long>();
        var shared = new List<long>();
        int sharedBlock = -1;

        NodeId root = src.Root;
        bool rooted = root.IsSome && root.Index < src.NodeCount && src.Nodes[root.Index].IsLive;
        var stack = new Stack<long>();

        if (rooted)
        {
            int offset = src.Nodes[root.Index].ChildOffset;
            int count = src.Nodes[root.Index].ChildCount;
            // Block 0 comes first, and is filled once every part has taken its nodes.
            cut.Blocks.Add(null);
            for (int c = 0; c < count; c++)
            {
                long part = src.Children[offset + c];
                var nodes = new List<long>();
                stack.Push(part);
                while (stack.Count > 0)
                {
                    long n = stack.Pop();
                    if (inPart[n]) continue;
                    inPart[n] = true;
                    nodes.Add(n);
                    int at = src.Nodes[n].ChildOffset;
                    for (int k = src.Nodes[n].ChildCount - 1; k >= 0; k--) stack.Push(src.Children[at + k]);
                }

                if (nodes.Count >= SmallPart)
                {
                    nodes.Sort();
                    cut.Blocks.Add(nodes.ToArray());
                    cut.Parts.Add((new NodeId(part), cut.Blocks.Count - 1));
                    continue;
                }
                if (sharedBlock < 0 || shared.Count + nodes.Count > SharedNodes)
                {
                    Close(cut, shared, sharedBlock);
                    shared = new List<long>();
                    cut.Blocks.Add(null);
                    sharedBlock = cut.Blocks.Count - 1;
                }
                shared.AddRange(nodes);
                cut.Parts.Add((new NodeId(part), sharedBlock));
            }
            Close(cut, shared, sharedBlock);
        }
        else
        {
            cut.Blocks.Add(null);
        }

        for (long i = Source.NextLive(in src, 0); i < src.NodeCount; i = Source.NextLive(in src, i + 1))
        {
            if (!inPart[i]) rest.Add(i);
        }
        cut.Blocks[0] = rest.ToArray();
        return cut;
    }

    static void Close(Cut cut, List<long> shared, int block)
    {
        if (block < 0) return;
        shared.Sort();
        cut.Blocks[block] = shared.ToArray();
    }

    /// <summary>
    /// <code>
    /// uvar partCount
    /// per part: uvar node · uvar (kindSlot + 1) · uvar labelLength · label · uvar block
    /// </code>
    /// </summary>
    internal static byte[] WriteOutline(in SourceFile file, Cut cut, int[] kindSlot)
    {
        ByteWriter w = ByteWriter.Create(16 + cut.Parts.Count * 16);
        w.UVar((ulong)cut.Parts.Count);
        foreach (var (node, block) in cut.Parts)
        {
            KindId kind = file.Src.Nodes[node.Index].Kind;
            int slot = kind.Value >= 0 && kind.Value < kindSlot.Length ? kindSlot[kind.Value] : -1;
            ReadOnlySpan<byte> label = Label(in file, node, kind);
            w.UVar((ulong)node.Index);
            w.UVar((ulong)(slot + 1));
            w.UVar((ulong)label.Length);
            w.Bytes(label);
            w.UVar((ulong)block);
        }
        return w.ToArray();
    }

    static ReadOnlySpan<byte> Label(in SourceFile file, NodeId node, KindId kind)
    {
        if (!KindTable.HasSchema(in file.Table, kind) || KindTable.SchemaOf(in file.Table, kind).Payload.Form != PayloadForm.Text)
            return ReadOnlySpan<byte>.Empty;
        if (SourceWalk.PayloadLength(in file.Src, node) > LabelBytes) return ReadOnlySpan<byte>.Empty;
        return SourceWalk.Payload(in file.Src, node);
    }

    internal static OutlinePart[] ReadOutline(ByteReader r, KindId[] kinds, int blocks)
    {
        int count = r.UVarCount(4, "outline");
        var parts = new OutlinePart[count];
        for (int i = 0; i < count; i++)
        {
            long node = (long)r.UVar();
            int slot = (int)r.UVar() - 1;
            int length = r.UVarCount(1, "outline label");
            string label = System.Text.Encoding.UTF8.GetString(r.Bytes(length));
            int block = (int)r.UVar();
            if (block < 0 || block >= blocks)
                throw new FormatCorruptException("the outline puts part " + node + " in block " + block + ", and the index lists " + blocks);
            KindId kind = slot >= 0 && slot < kinds.Length ? kinds[slot] : KindId.Unknown;
            parts[i] = new OutlinePart(new NodeId(node), kind, label, block);
        }
        return parts;
    }

    /// <summary>
    /// <code>
    /// uvar blockCount
    /// per block: u64 offset · u64 length · 32 bytes SHA-256 of the stored bytes · u8 held · u8 codec · u64 raw length
    ///            · uvar owner + 1, and for a piece of a payload (owner 0 is none): uvar node · uvar piece
    /// 32 bytes: SHA-256 of the header sections, as <see cref="HeaderIds"/> orders them
    /// u32: the size of every piece of a payload but its last
    /// </code>
    /// A file's digest is the SHA-256 of its last index, which so covers every live block and the header.
    /// </summary>
    internal static byte[] WriteIndex(BlockEntry[] entries, ContentHash header, int pieceBytes)
    {
        ByteWriter w = ByteWriter.Create(8 + entries.Length * 64);
        w.UVar((ulong)entries.Length);
        Span<byte> hash = stackalloc byte[32];
        foreach (BlockEntry entry in entries)
        {
            w.U64((ulong)entry.Offset);
            w.U64((ulong)entry.Length);
            entry.Hash.WriteTo(hash);
            w.Bytes(hash);
            w.U8(entry.Held ? (byte)1 : (byte)0);
            w.U8(entry.Codec);
            w.U64((ulong)entry.RawLength);
            w.UVar((ulong)(entry.Owner + 1));
            if (entry.IsPiece)
            {
                w.UVar((ulong)entry.Node);
                w.UVar((ulong)entry.Piece);
            }
        }
        header.WriteTo(hash);
        w.Bytes(hash);
        w.U32((uint)pieceBytes);
        return w.ToArray();
    }

    internal static BlockEntry[] ReadIndex(ByteReader r, long fileLength, out ContentHash header)
    {
        return ReadIndex(r, fileLength, out header, out _);
    }

    internal static BlockEntry[] ReadIndex(ByteReader r, long fileLength, out ContentHash header, out int pieceBytes)
    {
        int count = r.UVarCount(59, "block index");
        var entries = new BlockEntry[count];
        for (int i = 0; i < count; i++)
        {
            long offset = (long)r.U64();
            long length = (long)r.U64();
            ContentHash hash = ContentHash.FromDigest(r.Bytes(32));
            bool held = r.U8() != 0;
            byte codec = r.U8();
            long raw = (long)r.U64();
            if (held && (offset < 0 || length < 0 || offset > fileLength || length > fileLength - offset))
                throw new FormatCorruptException("block " + i + " lies past the end of the file");
            if (codec > Deflated)
                throw new FormatCorruptException("block " + i + " is stored by codec " + codec + ", which this build does not know");
            // Deflate makes at most 1032 bytes of one, so a larger claim is damage, and reading costs what the bytes justify.
            if (codec == Stored ? raw != length : raw < 0 || raw > length * 1032 + 64)
                throw new FormatCorruptException("block " + i + " claims " + raw + " bytes from " + length);
            ulong ownerField = r.UVar();
            if (ownerField > (ulong)count) throw new FormatCorruptException("block " + i + " names an owner past the index");
            int owner = (int)ownerField - 1;
            long node = owner >= 0 ? (long)r.UVar() : 0;
            long piece = owner >= 0 ? (long)r.UVar() : 0;
            if (owner >= count || owner == i)
                throw new FormatCorruptException("block " + i + " names block " + owner + " as its owner");
            entries[i] = new BlockEntry(offset, length, hash, held, codec, raw, owner, node, piece);
        }
        header = ContentHash.FromDigest(r.Bytes(32));
        pieceBytes = (int)r.U32();
        if (pieceBytes <= 0) throw new FormatCorruptException("the index gives pieces of " + pieceBytes + " bytes");
        return entries;
    }
}
