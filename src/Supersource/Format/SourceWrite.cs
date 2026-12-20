using System;
using System.Buffers.Binary;
using System.IO;
using System.Security.Cryptography;
using Supersource.Kinds;
using Supersource.Timeline;

namespace Supersource.Format;
/// <summary>
/// Serializes names in first-use order, schemas once per kind, and live nodes in id order,
/// preserving child and reference order. Arena offsets and capacities are rebuilt on load. A full
/// write always writes the current format; unknown sections keep their bytes and relative order.
/// </summary>
public static class SourceWrite
{
    /// <summary>Signature with CR, LF and SUB bytes to detect common text-transfer damage.</summary>
    public static readonly byte[] Magic = new byte[] { 0x53, 0x53, 0x53, 0x52, 0x43, 0x0D, 0x0A, 0x1A };

    /// <summary>
    /// Current major format version. Version 6 names each kind and relation by its identity, with
    /// its name as a label beside it, and its schemas list no relations (Quire docs/proposals/101).
    /// Version 5 kept the format's own metadata in sections — the schemas are a section rather than
    /// nodes in the graph — and wrote each thing once: live nodes only, no stored parent or flags, no
    /// payload length a schema already fixes, and the next id in the identity section. Readers also
    /// support the earlier major versions.
    /// </summary>
    public const ushort FormatMajor = 6;
    /// <summary>
    /// Current minor format version. Compatible additions use new length-framed sections. A file says
    /// minor 1 only when it holds what minor 1 added, the meanings section, so every other file is
    /// written byte for byte as before.
    /// </summary>
    public const ushort FormatMinor = 1;

    /// <summary>
    /// Serializes to a byte array. Use <see cref="ToStream(in SourceFile, Stream)"/> for sources
    /// too large for an array.
    /// </summary>
    public static byte[] ToBytes(in SourceFile file)
    {
        using (MemoryStream into = new MemoryStream())
        {
            ToStream(in file, into);
            return into.ToArray();
        }
    }

    /// <summary>
    /// The major that cuts the nodes into blocks, with an outline of the parts and an index of the
    /// blocks, so a reader takes one part without the rest (Quire docs/proposals/104). This build reads
    /// it, and writes it only through <see cref="ToBlocks"/> until every reader of sources does.
    /// </summary>
    public const ushort BlocksMajor = 7;

    /// <summary>The source in blocks, at <see cref="BlocksMajor"/>.</summary>
    public static byte[] ToBlocks(in SourceFile file)
    {
        return ToBlocks(in file, null);
    }

    /// <summary>
    /// A partial copy of the source in blocks: the blocks <paramref name="holds"/> answers false for are
    /// left out, and the index lists each with its hash and marks it not held, so a fetched copy of it is
    /// known for the block it is (<see cref="AppendBlock"/>). The outline still names every part.
    /// </summary>
    public static byte[] ToBlocks(in SourceFile file, Func<int, bool> holds)
    {
        using (MemoryStream into = new MemoryStream())
        {
            Write(in file, into, out _, blocks: true, holds);
            return into.ToArray();
        }
    }

    /// <summary>
    /// Write a source to a file, without ever holding all of it at once.
    ///
    /// Written to a `.writing` sibling and renamed over the destination, the same name
    /// <see cref="Replace"/> uses for a write in progress. A reader may hold the destination
    /// mapped — `SourceRead.FromFile` borrows payload bytes from a mapping that stays open until
    /// `SourceFile.Close` — and Windows refuses to truncate a file with a mapped section open,
    /// whatever the share mode says. The rename swaps the directory entry instead, and leaves
    /// the old content in place when the write fails.
    /// </summary>
    public static void ToFile(in SourceFile file, string path)
    {
        string beside = path + ".writing";
        try
        {
            using (FileStream sink = new FileStream(
                beside, FileMode.Create, FileAccess.ReadWrite, FileShare.Read, WindowBytes))
            {
                ToStream(in file, sink);
                sink.Flush(true);
            }

            Swap(beside, path);
        }
        finally
        {
            if (File.Exists(beside))
            {
                File.Delete(beside);
            }
        }
    }

    /// <summary>
    /// Puts a written file in the place of another, once its bytes are on the disk. The new file must
    /// begin with the format's magic, so a write that came out empty or zeroed never replaces a good
    /// file. The file it replaces is kept first, as `PreviousOf` names it, so a write that is lost
    /// anyway (the power going between the rename and the disk) leaves the version before it to open.
    /// The caller flushes the new file to the disk (`Flush(true)`) before it calls this: without that,
    /// the system may record the rename before the bytes, and a power cut leaves a file of zeros.
    /// </summary>
    public static void Swap(string beside, string path)
    {
        using (FileStream check = new FileStream(beside, FileMode.Open, FileAccess.Read, FileShare.Read))
        {
            Span<byte> head = stackalloc byte[Magic.Length];
            if (check.Read(head) != Magic.Length || !head.SequenceEqual(Magic))
            {
                throw new IOException("the file written for " + path + " does not begin as a source does, so the file it would replace is kept");
            }
        }

        if (File.Exists(path))
        {
            try
            {
                string previous = PreviousOf(path);
                Directory.CreateDirectory(Path.GetDirectoryName(previous));
                File.Copy(path, previous, true);
            }
            catch (IOException)
            {
                // The copy is a second line of defence; the flushed rename below is the first.
            }
            catch (UnauthorizedAccessException)
            {
            }
        }

        File.Move(beside, path, true);
    }

    /// <summary>
    /// Writes a source's bytes to a file beside it and puts that file in its place, the bytes on the
    /// disk before the rename (`Swap`). Every writer of a whole source goes this way.
    /// </summary>
    public static void SaveBytes(string path, byte[] bytes)
    {
        string writing = path + ".writing";
        WriteFlushed(writing, bytes);
        Swap(writing, path);
    }

    /// <summary>Writes bytes to a file and waits until the disk holds them.</summary>
    public static void WriteFlushed(string path, byte[] bytes)
    {
        using FileStream sink = new FileStream(path, FileMode.Create, FileAccess.Write, FileShare.Read, WindowBytes);
        sink.Write(bytes, 0, bytes.Length);
        sink.Flush(true);
    }

    /// <summary>
    /// Where the version a save replaced is kept: outside the project, so no repository sees it, under
    /// the system's folder of temporary files, by the file's name and a hash of its whole path.
    /// </summary>
    public static string PreviousOf(string path)
    {
        string full = Path.GetFullPath(path);
        Kinds.ContentHash hash = Kinds.ContentHash.Of(System.Text.Encoding.UTF8.GetBytes(full.ToLowerInvariant()));
        string tag = hash.ToString();
        if (tag.Length > 16) tag = tag.Substring(0, 16);
        return Path.Combine(Path.GetTempPath(), "supersource-previous", tag + "-" + Path.GetFileName(full));
    }

    /// <summary>How much of the output is buffered before it is handed to the sink.</summary>
    public const int WindowBytes = 1 << 16;

    /// <summary>Digest and name-slot mappings returned by a write for subsequent incremental saves.</summary>
    public struct Written
    {
        public Kinds.ContentHash Digest;
        public uint[] Order;
        public int[] KindSlot;
        public int[] RelationSlot;
    }

    /// <summary>
    /// Saves in place, refusing when a known stored digest has changed. Appends a journal when
    /// possible; otherwise writes a sibling temporary file and replaces the destination. Files
    /// without a digest cannot be checked for stale saves. Does not provide concurrent-writer
    /// isolation or crash durability.
    /// </summary>
    public static bool Replace(ref SourceFile file, string path, out string refusal)
    {
        refusal = null;

        if (file.DigestKind != DigestKind.None && File.Exists(path))
        {
            ContentHash now = SourceRead.DigestOf(path);
            if (!now.IsNone && !now.Equals(file.Digest))
            {
                refusal = "the file has been written since it was read";
                return false;
            }
        }

        // Use the append path only when logged edits cover the change. A file in blocks appends the
        // blocks that changed instead, and stays in blocks when it is written whole.
        bool blocks = file.Major == BlocksMajor;
        if (blocks ? !file.Compacted && AppendBlocks(ref file, path) : Append(ref file, path))
        {
            return true;
        }

        string beside = path + ".writing";
        try
        {
            Written written;
            using (FileStream sink = new FileStream(
                beside, FileMode.Create, FileAccess.ReadWrite, FileShare.Read, WindowBytes))
            {
                Write(in file, sink, out written, blocks);
                sink.Flush(true);
            }

            Swap(beside, path);
            Saved(ref file, in written);
            return true;
        }
        finally
        {
            if (File.Exists(beside))
            {
                File.Delete(beside);
            }
        }
    }

    /// <summary>What a source knows about itself once it is on disk.</summary>
    /// <summary>
    /// A save of a file in blocks that appends what changed (Quire docs/proposals/104, step 4): each
    /// block whose bytes the file does not hold yet, each header section that changed, a new outline
    /// and a new index, after which the header counts the new sections. A block the file holds already
    /// stays where it is, found by its hash. The older copies of what it wrote again are dead space,
    /// which a whole write drops. False, with nothing written, when the names the blocks refer to
    /// changed, or the meanings went, since only a whole write can say so.
    /// </summary>
    static bool AppendBlocks(ref SourceFile file, string path)
    {
        if (file.Major != BlocksMajor || !File.Exists(path))
        {
            return false;
        }
        CollectNames(in file, out int[] kindOrder, out int[] kindSlot, out int[] relationOrder, out int[] relationSlot);
        BlockLayout.Cut cut = BlockLayout.Of(in file);
        var now = new byte[BlockLayout.HeaderIds.Length][];
        for (int h = 0; h < now.Length; h++) now[h] = Header(in file, BlockLayout.HeaderIds[h], kindOrder, relationOrder, cut, kindSlot);

        using FileStream stream = new FileStream(path, FileMode.Open, FileAccess.ReadWrite, FileShare.Read, WindowBytes);
        SectionSpan[] spans = null;
        int count = SourceRead.Sections(stream, ref spans);
        var was = new byte[now.Length][];
        int index = -1;
        for (int i = 0; i < count; i++)
        {
            int h = BlockLayout.HeaderAt((SectionId)spans[i].Id);
            if (h >= 0) was[h] = Bytes(stream, spans[i]);
            if (spans[i].Id == (uint)SectionId.Index) index = i;
        }
        int kindNames = BlockLayout.HeaderAt(SectionId.KindNames);
        int relationNames = BlockLayout.HeaderAt(SectionId.RelationNames);
        if (index < 0 || !Same(was[kindNames], now[kindNames]) || !Same(was[relationNames], now[relationNames]))
        {
            return false;
        }
        for (int h = 0; h < now.Length; h++)
        {
            // A section the file holds and this save leaves out would still be read: only a whole write drops it.
            if (was[h] != null && now[h] == null) return false;
        }

        BlockEntry[] held = BlockLayout.ReadIndex(ByteReader.Over(Bytes(stream, spans[index])), stream.Length, out _);
        var byHash = new System.Collections.Generic.Dictionary<Kinds.ContentHash, BlockEntry>();
        foreach (BlockEntry entry in held)
        {
            if (entry.Held) byHash[entry.Hash] = entry;
        }

        var appended = new System.Collections.Generic.List<uint>();
        stream.Position = stream.Length;
        for (int h = 0; h < now.Length; h++)
        {
            if (now[h] != null && !Same(was[h], now[h]))
            {
                AppendSection(stream, BlockLayout.HeaderIds[h], now[h]);
                appended.Add((uint)BlockLayout.HeaderIds[h]);
            }
        }
        BlockPlan plan = PlanOf(in file, cut);
        var entries = new BlockEntry[plan.Count];
        for (int b = 0; b < entries.Length; b++)
        {
            byte[] raw = RawOf(in file, plan, b, kindSlot, relationSlot);
            byte[] bytes = BlockLayout.Store(raw, file.Compression, out byte codec);
            Kinds.ContentHash hash = Kinds.ContentHash.Of(bytes);
            if (byHash.TryGetValue(hash, out BlockEntry kept) && kept.Length == bytes.Length && kept.Codec == codec)
            {
                // The same bytes the file holds already, in this block's place in the index.
                entries[b] = EntryOf(plan, b, kept.Offset, bytes, codec, raw.Length, held: true);
                continue;
            }
            long at = AppendSection(stream, SectionId.Block, bytes);
            entries[b] = EntryOf(plan, b, at, bytes, codec, raw.Length, held: true);
            appended.Add((uint)SectionId.Block);
        }
        byte[] indexBytes = BlockLayout.WriteIndex(entries, BlockLayout.HeaderHash(now), plan.PieceBytes);
        long indexAt = AppendSection(stream, SectionId.Index, indexBytes);
        appended.Add((uint)SectionId.Index);
        AppendSection(stream, SectionId.Footer, Footer(indexAt));
        appended.Add((uint)SectionId.Footer);
        stream.Flush(true);

        // The sections are on the disk before the header counts them, so a save cut short leaves the
        // file as it was, with bytes after it that no reader reaches.
        Span<byte> four = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(four, (uint)(count + appended.Count));
        stream.Position = Magic.Length + 4;
        stream.Write(four);
        stream.Flush(true);

        uint[] order = new uint[count + appended.Count];
        for (int i = 0; i < count; i++) order[i] = spans[i].Id;
        appended.CopyTo(order, count);
        Written written = default;
        written.Digest = Kinds.ContentHash.Of(indexBytes);
        written.Order = order;
        written.KindSlot = kindSlot;
        written.RelationSlot = relationSlot;
        Saved(ref file, in written);
        return true;
    }

    /// <summary>The size of a payload's pieces when the file names none: small enough that an edit writes little.</summary>
    public const int DefaultPieceBytes = 1 << 22;

    /// <summary>
    /// The blocks a save in blocks writes, in the order its index lists them: each block of nodes, then
    /// each piece of each payload larger than a block's share, with the number of the block of its node.
    /// </summary>
    sealed class BlockPlan
    {
        public BlockLayout.Cut Cut;
        public readonly System.Collections.Generic.List<(int Owner, long Node, long Piece)> Pieces = new();
        public readonly System.Collections.Generic.HashSet<long> Outside = new();
        public int PieceBytes;

        public int Count => Cut.Blocks.Count + Pieces.Count;

        public int OwnerOf(int p) => p < Cut.Blocks.Count ? p : Pieces[p - Cut.Blocks.Count].Owner;
    }

    static BlockPlan PlanOf(in SourceFile file, BlockLayout.Cut cut)
    {
        var plan = new BlockPlan { Cut = cut, PieceBytes = file.PieceBytes > 0 ? file.PieceBytes : DefaultPieceBytes };
        for (int b = 0; b < cut.Blocks.Count; b++)
        {
            foreach (long id in cut.Blocks[b])
            {
                long length = SourceWalk.PayloadLength(in file.Src, new NodeId(id));
                if (length <= BlockLayout.PayloadShare) continue;
                plan.Outside.Add(id);
                long pieces = (length + plan.PieceBytes - 1) / plan.PieceBytes;
                for (long k = 0; k < pieces; k++) plan.Pieces.Add((b, id, k));
            }
        }
        return plan;
    }

    /// <summary>A planned block's bytes before they are stored: a block's nodes, or a piece of a payload.</summary>
    static byte[] RawOf(in SourceFile file, BlockPlan plan, int p, int[] kindSlot, int[] relationSlot)
    {
        if (p < plan.Cut.Blocks.Count)
        {
            ByteWriter block = ByteWriter.Create(256);
            WriteRuns(ref block, in file, plan.Cut.Blocks[p], kindSlot, relationSlot, plan.Outside);
            return block.ToArray();
        }
        (_, long node, long piece) = plan.Pieces[p - plan.Cut.Blocks.Count];
        long from = piece * plan.PieceBytes;
        byte[] raw = new byte[(int)Math.Min(plan.PieceBytes, SourceWalk.PayloadLength(in file.Src, new NodeId(node)) - from)];
        SourceWalk.ReadPayload(in file.Src, new NodeId(node), from, raw);
        return raw;
    }

    static BlockEntry EntryOf(BlockPlan plan, int p, long offset, byte[] stored, byte codec, long raw, bool held)
    {
        Kinds.ContentHash hash = Kinds.ContentHash.Of(stored);
        if (p < plan.Cut.Blocks.Count) return new BlockEntry(offset, stored.Length, hash, held, codec, raw);
        (int owner, long node, long piece) = plan.Pieces[p - plan.Cut.Blocks.Count];
        return new BlockEntry(offset, stored.Length, hash, held, codec, raw, owner, node, piece);
    }

    /// <summary>
    /// The index entries of the blocks from <paramref name="next"/> that a partial copy leaves out, each
    /// with its length and hash and marked not held, a payload's pieces with the block of its node.
    /// Answers the next block it holds.
    /// </summary>
    static int NotHeld(in SourceFile file, BlockPlan plan, BlockEntry[] entries, int next, Func<int, bool> holds,
        int[] kindSlot, int[] relationSlot)
    {
        while (holds != null && next < entries.Length && !holds(plan.OwnerOf(next)))
        {
            byte[] raw = RawOf(in file, plan, next, kindSlot, relationSlot);
            byte[] bytes = BlockLayout.Store(raw, file.Compression, out byte codec);
            entries[next] = EntryOf(plan, next, 0, bytes, codec, raw.Length, held: false);
            next++;
        }
        return next;
    }

    /// <summary>The footer: where the index's bytes start.</summary>
    static byte[] Footer(long indexAt)
    {
        byte[] bytes = new byte[8];
        BinaryPrimitives.WriteUInt64LittleEndian(bytes, (ulong)indexAt);
        return bytes;
    }

    /// <summary>
    /// A block fetched for a partial copy, appended to it: its bytes, which must have the hash and the
    /// length the copy's index gives the block, and a new index that marks it held. False, with nothing
    /// written, when they differ or the copy holds the block already.
    /// </summary>
    public static bool AppendBlock(string path, int block, byte[] bytes, out string refusal)
    {
        refusal = null;
        using FileStream stream = new FileStream(path, FileMode.Open, FileAccess.ReadWrite, FileShare.Read, WindowBytes);
        SectionSpan[] spans = null;
        int count = SourceRead.Sections(stream, ref spans);
        int index = -1;
        for (int i = 0; i < count; i++)
        {
            if (spans[i].Id == (uint)SectionId.Index) index = i;
        }
        if (index < 0)
        {
            refusal = "the file is not in blocks";
            return false;
        }
        BlockEntry[] entries = BlockLayout.ReadIndex(ByteReader.Over(Bytes(stream, spans[index])), stream.Length, out Kinds.ContentHash header, out int pieceBytes);
        if (block < 0 || block >= entries.Length)
        {
            refusal = "the index lists " + entries.Length + " blocks";
            return false;
        }
        if (entries[block].Held)
        {
            refusal = "the copy holds block " + block + " already";
            return false;
        }
        if (bytes.Length != entries[block].Length || !Kinds.ContentHash.Of(bytes).Equals(entries[block].Hash))
        {
            refusal = "the bytes are not block " + block + ": the index gives it another hash";
            return false;
        }

        stream.Position = stream.Length;
        long at = AppendSection(stream, SectionId.Block, bytes);
        entries[block] = entries[block].At(at, held: true);
        long indexAt = AppendSection(stream, SectionId.Index, BlockLayout.WriteIndex(entries, header, pieceBytes));
        AppendSection(stream, SectionId.Footer, Footer(indexAt));
        stream.Flush(true);
        Span<byte> four = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(four, (uint)(count + 3));
        stream.Position = Magic.Length + 4;
        stream.Write(four);
        stream.Flush(true);
        return true;
    }

    /// <summary>
    /// A section before the nodes, as the file's level has it, or null for one this file leaves out. A
    /// file in blocks holds its shape hashes at every level, its shapes at Shapes and Everything, its pins
    /// where it knows its libraries' versions and By reference needs them, and its descriptions at
    /// Everything. A file of major 6 holds its shapes.
    /// </summary>
    static byte[] Header(in SourceFile file, SectionId id, int[] kindOrder, int[] relationOrder, BlockLayout.Cut cut, int[] kindSlot)
    {
        bool blocks = cut != null;
        bool shapes = !blocks || ShapeSections.HoldsShapes(file.Described);
        return id switch
        {
            SectionId.Identity => WriteIdentity(in file),
            SectionId.KindNames => WriteKindNames(in file, kindOrder),
            SectionId.RelationNames => WriteRelationNames(in file, relationOrder),
            SectionId.ShapeHashes when blocks => ShapeSections.WriteHashes(in file.Table, kindOrder, relationOrder),
            SectionId.Pins when blocks && file.Described != Described.Sealed =>
                ShapeSections.WritePins(in file, kindOrder, relationOrder, required: file.Described == Described.ByReference),
            SectionId.Schemas when shapes => SchemaSection.Write(in file.Table, kindOrder, relationOrder),
            SectionId.Meanings when shapes && (blocks ? MeaningsSection.Any(in file.Table, kindOrder, relationOrder) : HasMeanings(in file.Table)) =>
                MeaningsSection.Write(in file.Table, kindOrder, relationOrder),
            SectionId.Descriptions when blocks && file.Described == Described.Everything => ShapeSections.WriteDescriptions(file.Descriptions),
            SectionId.Outline when blocks => BlockLayout.WriteOutline(in file, cut, kindSlot),
            _ => null,
        };
    }

    static byte[] Bytes(Stream stream, SectionSpan span)
    {
        byte[] bytes = new byte[span.Length];
        stream.Position = span.At;
        stream.ReadExactly(bytes);
        return bytes;
    }

    static bool Same(byte[] a, byte[] b)
    {
        return a == null ? b == null : b != null && a.AsSpan().SequenceEqual(b);
    }

    /// <summary>A section at the stream's end: its id, its length and its bytes. Answers where its bytes start.</summary>
    static long AppendSection(Stream stream, SectionId id, byte[] bytes)
    {
        Span<byte> head = stackalloc byte[12];
        BinaryPrimitives.WriteUInt32LittleEndian(head, (uint)id);
        BinaryPrimitives.WriteUInt64LittleEndian(head.Slice(4), (ulong)bytes.Length);
        stream.Write(head);
        long at = stream.Position;
        stream.Write(bytes);
        return at;
    }

    static void Saved(ref SourceFile file, in Written written)
    {
        file.Digest = written.Digest;
        file.DigestKind = written.Digest.IsNone ? DigestKind.None : DigestKind.Sha256;
        file.SectionOrder = written.Order;
        file.SectionOrderCount = written.Order.Length;
        file.KindSlot = written.KindSlot;
        file.RelationSlot = written.RelationSlot;
        file.SavedAt = file.Log.At;
        file.SavedStamp = file.Src.Stamp;
        file.SavedTableRevision = file.Table.Revision;
    }

    /// <summary>
    /// Appends logged edits when the log has advanced from the saved position, stamps form an
    /// unbroken chain, and all operation names already have file slots. Returns false to request a
    /// full rewrite otherwise.
    /// </summary>
    static bool Append(ref SourceFile file, string path)
    {
        if (file.DigestKind == DigestKind.None
            || file.SectionOrderCount == 0
            || file.KindSlot == null
            || !File.Exists(path))
        {
            return false;
        }

        // A changed table changes the names or schemas a file holds, and only a full write can say so.
        if (file.Table.Revision != file.SavedTableRevision)
        {
            return false;
        }

        // An append keeps every section already in the file, so a file in an older format, or
        // one still carrying a retired section, is written in full, which is what brings it to
        // this one.
        if (file.Major != FormatMajor)
        {
            return false;
        }
        for (int i = 0; i < file.SectionOrderCount; i++)
        {
            if (file.SectionOrder[i] == (uint)SectionId.RetiredHistory)
            {
                return false;
            }
        }

        int from = file.SavedAt;
        int to = file.Log.At;
        if (to < from)
        {
            return false;
        }

        // With no new entries, a changed stamp requires a full rewrite.
        if (to == from)
        {
            return file.Src.Stamp == file.SavedStamp;
        }

        ulong stamp = file.SavedStamp;
        for (int i = from; i < to; i++)
        {
            if (file.Log.Entries[i].StampBefore != stamp)
            {
                return false;
            }
            stamp = file.Log.Entries[i].StampAfter;
        }

        if (stamp != file.Src.Stamp)
        {
            return false;
        }

        int count = JournalCodec.Collect(in file.Log, from, to, out Operation[] ops);
        for (int i = 0; i < count; i++)
        {
            int kind = JournalCodec.NamesKind(ops[i].Kind) ? ops[i].NodeKind.Value : -1;
            if (kind >= 0 && (kind >= file.KindSlot.Length || file.KindSlot[kind] < 0))
            {
                return false;
            }

            int relation = JournalCodec.NamesRelation(ops[i].Kind) ? ops[i].Relation.Value : -1;
            if (relation >= 0 && (relation >= file.RelationSlot.Length || file.RelationSlot[relation] < 0))
            {
                return false;
            }
        }

        using (FileStream sink = new FileStream(
            path, FileMode.Open, FileAccess.ReadWrite, FileShare.Read, WindowBytes))
        {
            long contentAt;
            long end;

            sink.Position = sink.Length;
            {
                ByteWriter w = ByteWriter.Over(sink, WindowBytes);
                w.U32((uint)SectionId.Journal);
                w.U64(0);
                w.Flush();

                contentAt = sink.Position;
                JournalCodec.Write(ref w, ops, count, file.KindSlot, file.RelationSlot);
                w.Flush();
                end = sink.Position;
            }

            Span<byte> patch = stackalloc byte[8];
            sink.Position = contentAt - 8;
            BinaryPrimitives.WriteUInt64LittleEndian(patch, (ulong)(end - contentAt));
            sink.Write(patch);
            sink.Flush(true);

            // The journal is on the disk before the header counts it, so a save cut short leaves the
            // file as it was, with bytes after it that no reader reaches.
            sink.Position = Magic.Length + 2 + 2;
            BinaryPrimitives.WriteUInt32LittleEndian(patch.Slice(0, 4), (uint)(file.SectionOrderCount + 1));
            sink.Write(patch.Slice(0, 4));
            sink.Flush(true);
        }

        if (file.SectionOrderCount == file.SectionOrder.Length)
        {
            Array.Resize(ref file.SectionOrder, file.SectionOrderCount + 4);
        }
        file.SectionOrder[file.SectionOrderCount] = (uint)SectionId.Journal;
        file.SectionOrderCount++;

        file.Digest = SourceRead.DigestOf(path);
        file.SavedAt = to;
        file.SavedStamp = file.Src.Stamp;
        return true;
    }

    /// <summary>Writes to a seekable stream, patching section lengths after their content has been streamed.</summary>
    public static void ToStream(in SourceFile file, Stream sink)
    {
        Written written;
        ToStream(in file, sink, out written);
    }

    /// <summary>As above, saying what it wrote — see <see cref="Written"/>.</summary>
    public static void ToStream(in SourceFile file, Stream sink, out Written written)
    {
        Write(in file, sink, out written, blocks: false);
    }

    static void Write(in SourceFile file, Stream sink, out Written written, bool blocks, Func<int, bool> holds = null)
    {
        written = default;
        if (!sink.CanSeek)
        {
            throw new InvalidOperationException(
                "a section's length is written before its content, so writing needs a stream that can seek");
        }

        // First-use order, so the tables depend only on the graph and the source's own declarations.
        int[] kindOrder;
        int[] kindSlot;
        int[] relationOrder;
        int[] relationSlot;
        CollectNames(in file, out kindOrder, out kindSlot, out relationOrder, out relationSlot);

        // Hash section contents, excluding framing headers whose lengths are patched after
        // writing.
        using IncrementalHash digest = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);

        ByteWriter w = ByteWriter.Over(sink, WindowBytes);
        w.Hash = digest;
        w.Bytes(Magic);
        w.U16(blocks ? BlocksMajor : FormatMajor);
        w.U16(blocks ? (ushort)0 : HasMeanings(in file.Table) ? FormatMinor : (ushort)0);

        BlockLayout.Cut cut = blocks ? BlockLayout.Of(in file) : null;
        BlockPlan plan = blocks ? PlanOf(in file, cut) : null;
        BlockEntry[] entries = blocks ? new BlockEntry[plan.Count] : null;
        long indexAt = 0;
        var headers = new byte[BlockLayout.HeaderIds.Length][];
        for (int h = 0; h < headers.Length; h++) headers[h] = Header(in file, BlockLayout.HeaderIds[h], kindOrder, relationOrder, cut, kindSlot);
        int nextBlock = 0;
        uint[] order = SectionOrder(in file, plan, holds, headers);
        w.U32((uint)order.Length);

        written.Order = order;
        written.KindSlot = kindSlot;
        written.RelationSlot = relationSlot;

        long digestAt = -1;
        int nextUnknown = 0;

        // One buffer for every section's length, patched in place after each is written.
        Span<byte> length = stackalloc byte[8];

        for (int i = 0; i < order.Length; i++)
        {
            uint id = order[i];

            w.U32(id);
            w.Flush();

            long lengthAt = sink.Position;
            w.U64(0);
            w.Flush();
            long contentAt = sink.Position;

            // Its own bytes are the one thing a digest cannot cover.
            w.Hashing = (SectionId)id != SectionId.Checksum;

            int at = BlockLayout.HeaderAt((SectionId)id);
            if (at >= 0)
            {
                w.Bytes(headers[at]);
            }

            switch ((SectionId)id)
            {
                case SectionId.Identity:
                case SectionId.KindNames:
                case SectionId.RelationNames:
                case SectionId.Schemas:
                case SectionId.Meanings:
                case SectionId.Outline:
                case SectionId.ShapeHashes:
                case SectionId.Pins:
                case SectionId.Descriptions:
                    break;
                case SectionId.Nodes:
                    WriteNodes(ref w, in file, kindSlot, relationSlot);
                    break;
                case SectionId.Block:
                {
                    nextBlock = NotHeld(in file, plan, entries, nextBlock, holds, kindSlot, relationSlot);
                    byte[] raw = RawOf(in file, plan, nextBlock, kindSlot, relationSlot);
                    byte[] bytes = BlockLayout.Store(raw, file.Compression, out byte codec);
                    w.Flush();
                    entries[nextBlock] = EntryOf(plan, nextBlock, sink.Position, bytes, codec, raw.Length, held: true);
                    w.Bytes(bytes);
                    nextBlock++;
                    break;
                }
                case SectionId.Index:
                {
                    nextBlock = NotHeld(in file, plan, entries, nextBlock, holds, kindSlot, relationSlot);
                    // A file in blocks carries no checksum: its digest is its index's, which hashes every
                    // block and the header, so a save that appends needs no pass over the whole file.
                    byte[] index = BlockLayout.WriteIndex(entries, BlockLayout.HeaderHash(headers), plan.PieceBytes);
                    indexAt = contentAt;
                    w.Bytes(index);
                    written.Digest = Kinds.ContentHash.Of(index);
                    break;
                }
                case SectionId.Footer:
                    w.Bytes(Footer(indexAt));
                    break;
                case SectionId.Checksum:
                    // Written blank and filled in below, once there is something to say.
                    w.U8((byte)DigestKind.Sha256);
                    w.Bytes(new byte[32]);
                    break;
                default:
                    w.Bytes(NextUnknown(in file, id, ref nextUnknown));
                    break;
            }

            w.Flush();
            w.Hashing = false;

            long end = sink.Position;

            if ((SectionId)id == SectionId.Checksum)
            {
                digestAt = contentAt + 1;
            }

            sink.Position = lengthAt;
            BinaryPrimitives.WriteUInt64LittleEndian(length, (ulong)(end - contentAt));
            sink.Write(length);

            sink.Position = end;
        }

        if (digestAt >= 0)
        {
            // The checksum last, once every section it covers has been hashed.
            long end = sink.Position;
            byte[] computed = digest.GetCurrentHash();
            sink.Position = digestAt;
            sink.Write(computed);
            sink.Position = end;

            ByteReader over = ByteReader.Over(computed);
            written.Digest = new Kinds.ContentHash(over.U64(), over.U64(), over.U64(), over.U64());
        }
    }

    static uint[] SectionOrder(in SourceFile file, BlockPlan plan, Func<int, bool> holds, byte[][] headers)
    {
        // The format's own sections in their canonical order: those before the nodes that this file
        // holds, then the nodes, or the blocks and their index; then the sections this build kept
        // without reading, in the order the file had them. Journals are not among either: a full
        // write folds their operations into the graph. A file in blocks carries no checksum.
        var order = new System.Collections.Generic.List<uint>(headers.Length + 4 + file.UnknownCount);
        for (int h = 0; h < headers.Length; h++)
        {
            if (headers[h] != null) order.Add((uint)BlockLayout.HeaderIds[h]);
        }
        if (plan == null)
        {
            order.Add((uint)SectionId.Nodes);
            order.Add((uint)SectionId.Checksum);
        }
        else
        {
            for (int p = 0; p < plan.Count; p++)
            {
                if (holds == null || holds(plan.OwnerOf(p))) order.Add((uint)SectionId.Block);
            }
            order.Add((uint)SectionId.Index);
            order.Add((uint)SectionId.Footer);
        }
        for (int i = 0; i < file.UnknownCount; i++)
        {
            order.Add(file.UnknownSections[i].Id);
        }
        return order.ToArray();
    }

    static bool HasMeanings(in KindTable table)
    {
        for (int k = 0; k < table.KindCount; k++)
        {
            KindId kind = new KindId(k);
            if (KindTable.HasSchema(in table, kind) && KindTable.SchemaOf(in table, kind).Payload.HasMeanings)
            {
                return true;
            }
        }
        for (int r = 0; r < table.RelationCount; r++)
        {
            if (KindTable.RelationSchemaOf(in table, new RelationId(r)).Payload.HasMeanings)
            {
                return true;
            }
        }
        return false;
    }

    static byte[] NextUnknown(in SourceFile file, uint id, ref int cursor)
    {
        for (int i = cursor; i < file.UnknownCount; i++)
        {
            if (file.UnknownSections[i].Id == id)
            {
                cursor = i + 1;
                return file.UnknownSections[i].Bytes;
            }
        }
        return new byte[0];
    }

    static byte[] WriteIdentity(in SourceFile file)
    {
        ByteWriter w = ByteWriter.Create(32);
        w.U64(file.Src.Identity.Hi);
        w.U64(file.Src.Identity.Lo);
        w.SVar(file.Src.Root.Index);

        // Every id below this was handed out once and is never handed out again.
        w.UVar((ulong)file.Src.NodeCount);
        return w.ToArray();
    }

    static byte[] WriteKindNames(in SourceFile file, int[] order)
    {
        QualifiedName[] names = new QualifiedName[order.Length];
        for (int i = 0; i < order.Length; i++)
        {
            names[i] = KindTable.NameOf(in file.Table, new KindId(order[i]));
        }
        return WriteNames(names, FormatMajor);
    }

    static byte[] WriteRelationNames(in SourceFile file, int[] order)
    {
        QualifiedName[] names = new QualifiedName[order.Length];
        for (int i = 0; i < order.Length; i++)
        {
            names[i] = KindTable.RelationNameOf(in file.Table, new RelationId(order[i]));
        }
        return WriteNames(names, FormatMajor);
    }

    /// <summary>
    /// Encodes each library ID once, then names referencing library slots. Library slots follow
    /// first-use order. Major 6 gives each name its identity's number within its library, 0 for an
    /// identity made from the label it carries, and then its label; major 5 gives the label alone,
    /// which reads as the identity made from it.
    ///
    /// <code>
    /// uvar libraryCount · (u64 hi · u64 lo)*
    /// uvar nameCount
    ///   uvar librarySlot · [major 6: uvar number] · uvar labelLength · label (utf8)
    /// </code>
    /// </summary>
    internal static byte[] WriteNames(QualifiedName[] names, ushort major)
    {
        SourceId[] libraries = new SourceId[names.Length];
        int[] libraryOf = new int[names.Length];
        int libraryCount = 0;

        for (int i = 0; i < names.Length; i++)
        {
            libraryOf[i] = -1;
            for (int l = 0; l < libraryCount; l++)
            {
                if (libraries[l] == names[i].Library)
                {
                    libraryOf[i] = l;
                    break;
                }
            }

            if (libraryOf[i] < 0)
            {
                libraries[libraryCount] = names[i].Library;
                libraryOf[i] = libraryCount;
                libraryCount++;
            }
        }

        ByteWriter w = ByteWriter.Create(512);

        w.UVar((ulong)libraryCount);
        for (int l = 0; l < libraryCount; l++)
        {
            w.U64(libraries[l].Hi);
            w.U64(libraries[l].Lo);
        }

        w.UVar((ulong)names.Length);
        for (int i = 0; i < names.Length; i++)
        {
            w.UVar((ulong)libraryOf[i]);
            if (major >= 6)
            {
                w.UVar(names[i].IsMadeFromLabel || names[i].Name == null ? 0UL : names[i].Local);
            }

            byte[] text = System.Text.Encoding.UTF8.GetBytes(names[i].Name ?? string.Empty);
            w.UVar((ulong)text.Length);
            w.Bytes(text);
        }

        return w.ToArray();
    }

    /// <summary>
    /// Writes live nodes in id order, as runs of consecutive ids. Each node is written once and
    /// says only what nothing else does: its kind, its payload, its children and its references.
    /// A parent is read off its children, everything written is live, and a payload's length is
    /// left out when the kind's schema fixes it and the payload agrees.
    ///
    /// <code>
    /// uvar runCount
    /// per run: uvar gap (ids skipped since the previous run) · uvar length
    /// per node:
    ///   uvar (kindSlot + 1) &lt;&lt; 1 | explicitLength
    ///   [uvar payloadLength] payload
    ///   uvar childCount · svar child − previous, starting from the node's own id
    ///   uvar refCount · per ref: uvar (relationSlot + 1) &lt;&lt; 1 | explicitLength ·
    ///                            uvar target + 1 · [uvar length] edge data
    /// </code>
    /// </summary>
    static void WriteNodes(ref ByteWriter w, in SourceFile file, int[] kindSlot, int[] relationSlot)
    {
        int runs = 0;
        long last = -2;
        for (long i = Source.NextLive(in file.Src, 0); i < file.Src.NodeCount; i = Source.NextLive(in file.Src, i + 1))
        {
            if (i != last + 1)
            {
                runs++;
            }
            last = i;
        }

        w.UVar((ulong)runs);

        long end = 0;
        long at = 0;
        while (at < file.Src.NodeCount)
        {
            at = Source.NextLive(in file.Src, at);
            if (at >= file.Src.NodeCount)
            {
                break;
            }

            long start = at;
            while (at < file.Src.NodeCount && file.Src.Nodes[at].IsLive)
            {
                at++;
            }

            w.UVar((ulong)(start - end));
            w.UVar((ulong)(at - start));
            for (long i = start; i < at; i++)
            {
                WriteNode(ref w, in file, i, kindSlot, relationSlot);
            }
            end = at;
        }
    }

    /// <summary>
    /// One block's nodes, in the layout of the nodes section: runs of consecutive ids among
    /// <paramref name="ids"/>, which ascend, each run's gap counted from the end of the run before.
    /// </summary>
    static void WriteRuns(ref ByteWriter w, in SourceFile file, long[] ids, int[] kindSlot, int[] relationSlot,
        System.Collections.Generic.HashSet<long> outside = null)
    {
        int runs = 0;
        for (int i = 0; i < ids.Length; i++)
        {
            if (i == 0 || ids[i] != ids[i - 1] + 1) runs++;
        }
        w.UVar((ulong)runs);

        long end = 0;
        int at = 0;
        while (at < ids.Length)
        {
            int start = at;
            while (at + 1 < ids.Length && ids[at + 1] == ids[at] + 1) at++;
            at++;
            w.UVar((ulong)(ids[start] - end));
            w.UVar((ulong)(at - start));
            for (int i = start; i < at; i++)
            {
                WriteNode(ref w, in file, ids[i], kindSlot, relationSlot, outside != null && outside.Contains(ids[i]));
            }
            end = ids[at - 1] + 1;
        }
    }

    /// <summary>
    /// A payload's bytes, in one span when it fits one and in pieces when it does not: a payload
    /// may be larger than an array, and the writer streams.
    /// </summary>
    static void WritePayload(ref ByteWriter w, in Source src, NodeId node, long length)
    {
        if (length <= Window && SourceWalk.IsContiguous(in src, node))
        {
            w.Bytes(SourceWalk.Payload(in src, node));
            return;
        }
        var window = new byte[(int)Math.Min(length, Window)];
        long done = 0;
        while (done < length)
        {
            int n = (int)Math.Min(window.Length, length - done);
            SourceWalk.ReadPayload(in src, node, done, window.AsSpan(0, n));
            w.Bytes(window.AsSpan(0, n));
            done += n;
        }
    }

    const int Window = 1 << 20;

    /// <summary>
    /// A node's record. A payload held in pieces of its own (<paramref name="outside"/>) keeps its length
    /// here and leaves its bytes to the pieces, which the index lists by the node.
    /// </summary>
    static void WriteNode(ref ByteWriter w, in SourceFile file, long i, int[] kindSlot, int[] relationSlot, bool outside = false)
    {
        KindId kind = file.Src.Nodes[i].Kind;
        long payloadLength = SourceWalk.PayloadLength(in file.Src, new NodeId(i));
        int kindAt = MapKind(kindSlot, kind);
        int fixedLength = kindAt >= 0 && KindTable.HasSchema(in file.Table, kind)
            ? KindTable.SchemaOf(in file.Table, kind).Payload.FixedLength
            : -1;
        bool explicitLength = fixedLength < 0 || fixedLength != payloadLength;

        w.UVar(((ulong)(kindAt + 1) << 1) | (explicitLength ? 1UL : 0UL));
        if (explicitLength)
        {
            w.UVar((ulong)payloadLength);
        }
        if (!outside)
        {
            WritePayload(ref w, in file.Src, new NodeId(i), payloadLength);
        }

        int childOffset = file.Src.Nodes[i].ChildOffset;
        int childCount = file.Src.Nodes[i].ChildCount;
        w.UVar((ulong)childCount);

        long previous = i;
        for (int c = 0; c < childCount; c++)
        {
            long child = file.Src.Children[childOffset + c];
            w.SVar(child - previous);
            previous = child;
        }

        int refOffset = file.Src.Nodes[i].RefOffset;
        int refCount = file.Src.Nodes[i].RefCount;
        w.UVar((ulong)refCount);
        for (int r = 0; r < refCount; r++)
        {
            Ref edge = file.Src.Refs[refOffset + r];
            ReadOnlySpan<byte> data = SourceWalk.EdgeData(in file.Src, in edge);
            // A relation the file cannot name has no schema a reader could find, so its length is
            // always written.
            int slot = MapRelation(relationSlot, edge.Relation);
            int fixedData = slot >= 0
                ? KindTable.RelationSchemaOf(in file.Table, edge.Relation).Payload.FixedLength
                : -1;
            bool explicitData = fixedData != data.Length;

            w.UVar(((ulong)(slot + 1) << 1) | (explicitData ? 1UL : 0UL));

            // Biased by one so that zero is `none` and no value is ambiguous.
            w.UVar((ulong)(edge.Target.Index + 1));
            if (explicitData)
            {
                w.UVar((ulong)data.Length);
            }
            w.Bytes(data);
        }
    }

    /// <summary>
    /// The kinds and relations a file names, in first-use order: what its live nodes and their
    /// references use, and what this source declares itself — a kind library's kinds and relations,
    /// with no node needed to carry them. Produces handle-to-slot maps.
    /// </summary>
    static void CollectNames(
        in SourceFile file,
        out int[] kindOrder,
        out int[] kindSlot,
        out int[] relationOrder,
        out int[] relationSlot)
    {
        kindSlot = new int[file.Table.KindCount];
        relationSlot = new int[file.Table.RelationCount];
        for (int i = 0; i < kindSlot.Length; i++)
        {
            kindSlot[i] = -1;
        }
        for (int i = 0; i < relationSlot.Length; i++)
        {
            relationSlot[i] = -1;
        }

        int[] kinds = new int[file.Table.KindCount];
        int kindCount = 0;
        int[] relations = new int[file.Table.RelationCount];
        int relationCount = 0;

        for (long i = Source.NextLive(in file.Src, 0); i < file.Src.NodeCount; i = Source.NextLive(in file.Src, i + 1))
        {
            if (!file.Src.Nodes[i].IsLive)
            {
                continue;
            }

            kindCount = Name(kindSlot, kinds, kindCount, file.Src.Nodes[i].Kind.Value);

            int refOffset = file.Src.Nodes[i].RefOffset;
            int refCount = file.Src.Nodes[i].RefCount;
            for (int r = 0; r < refCount; r++)
            {
                relationCount = Name(relationSlot, relations, relationCount,
                    file.Src.Refs[refOffset + r].Relation.Value);
            }
        }

        SourceId self = file.Src.Identity;
        if (!self.IsNone)
        {
            for (int k = 0; k < file.Table.KindCount; k++)
            {
                if (file.Table.KindNames[k].Library == self)
                {
                    kindCount = Name(kindSlot, kinds, kindCount, k);
                }
            }
            for (int r = 0; r < file.Table.RelationCount; r++)
            {
                if (file.Table.RelationNames[r].Library == self)
                {
                    relationCount = Name(relationSlot, relations, relationCount, r);
                }
            }
        }

        kindOrder = new int[kindCount];
        Array.Copy(kinds, kindOrder, kindCount);
        relationOrder = new int[relationCount];
        Array.Copy(relations, relationOrder, relationCount);
    }

    /// <summary>Gives a handle the next slot if it has none yet. Answers the new count.</summary>
    static int Name(int[] slot, int[] order, int count, int handle)
    {
        if (handle < 0 || handle >= slot.Length || slot[handle] >= 0)
        {
            return count;
        }
        slot[handle] = count;
        order[count] = handle;
        return count + 1;
    }

    static int MapKind(int[] kindSlot, KindId kind)
    {
        return kind.Value >= 0 && kind.Value < kindSlot.Length ? kindSlot[kind.Value] : -1;
    }

    static int MapRelation(int[] relationSlot, RelationId relation)
    {
        return relation.Value >= 0 && relation.Value < relationSlot.Length ? relationSlot[relation.Value] : -1;
    }
}
