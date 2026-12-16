using System;
using System.IO;
using System.IO.MemoryMappedFiles;
using System.Security.Cryptography;
using Supersource.Kinds;

namespace Supersource.Format;
/// <summary>
/// Decodes framing, names, embedded schemas, nodes and journals, and interprets no payload beyond
/// the length its format fixes. Structural validation and rules are separate operations.
/// </summary>
public static class SourceRead
{
    /// <summary>
    /// Reads section headers without decoding their contents. Grows into as needed and returns the
    /// number of spans written.
    /// </summary>
    public static int Sections(byte[] bytes, ref SectionSpan[] into)
    {
        using (MemoryStream over = new MemoryStream(bytes, false))
        {
            return Sections(over, ref into);
        }
    }

    /// <summary>Walks length-framed section headers on a seekable stream without reading section contents.</summary>
    public static int Sections(Stream stream, ref SectionSpan[] into)
    {
        stream.Position = 0;
        ByteReader head = ByteReader.Over(Exactly(stream, SourceWrite.Magic.Length + 2 + 2 + 4));

        ReadOnlySpan<byte> magic = head.Bytes(SourceWrite.Magic.Length);
        for (int i = 0; i < SourceWrite.Magic.Length; i++)
        {
            if (magic[i] != SourceWrite.Magic[i])
            {
                throw new FormatCorruptException("not a Supersource file: bad magic");
            }
        }

        head.U16();
        head.U16();

        uint claimed = head.U32();
        long room = stream.Length - stream.Position;
        if (claimed > room / 12)
        {
            throw new FormatCorruptException(
                "the section table claims " + claimed + " sections, and only " + room + " bytes remain");
        }

        int count = (int)claimed;
        if (into == null || into.Length < count)
        {
            into = new SectionSpan[count < 4 ? 4 : count];
        }

        long at = stream.Position;
        for (int i = 0; i < count; i++)
        {
            stream.Position = at;
            ByteReader header = ByteReader.Over(Exactly(stream, 12));

            into[i].Id = header.U32();

            ulong length = header.U64();
            into[i].At = at + 12;

            if (length > (ulong)(stream.Length - into[i].At))
            {
                throw new FormatCorruptException(
                    "section " + into[i].Id + " claims " + length + " bytes and the file is shorter");
            }

            into[i].Length = (long)length;
            at = into[i].At + into[i].Length;
        }

        return count;
    }

    /// <summary>Decodes a source and reports FormatCorruptException as false with a problem description.</summary>
    public static bool TryFromBytes(byte[] bytes, out SourceFile file, out string problem)
    {
        try
        {
            file = FromBytes(bytes);
            problem = null;
            return true;
        }
        catch (FormatCorruptException corrupt)
        {
            file = default;
            problem = corrupt.Message;
            return false;
        }
    }

    /// <summary>
    /// Read a source, throwing <see cref="FormatCorruptException"/> on a malformed one.
    /// <see cref="TryFromBytes"/> is the form to prefer where the bytes are not yours.
    /// </summary>
    /// <summary>
    /// Read a source whose file may hold its shapes only by hash, at Sealed or By reference: a shape it
    /// lacks is taken from <paramref name="shapes"/>, and a kind whose shape is found nowhere is refused
    /// with <see cref="ShapeRefusedException"/>, which names it.
    /// </summary>
    public static SourceFile FromBytes(byte[] bytes, ShapeSource shapes)
    {
        MappedFile none = default;
        using (MemoryStream over = new MemoryStream(bytes, false))
        {
            return Read(over, in none, null, shapes);
        }
    }

    public static SourceFile FromBytes(byte[] bytes)
    {
        using (MemoryStream over = new MemoryStream(bytes, false))
        {
            return FromStream(over);
        }
    }

    /// <summary>
    /// Memory-maps a file and borrows its payload bytes. Call SourceFile.Close when finished, or
    /// compact into owned storage before closing the mapping. <paramref name="chunkBytes"/> is the
    /// source's <see cref="Source.ChunkBytes"/>, which decides which payloads of a file in blocks stay
    /// mapped in their pieces.
    /// </summary>
    public static unsafe SourceFile FromFile(string path, int chunkBytes = 0)
    {
        using (FileStream stream = new FileStream(
            path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite, WindowBytes, FileOptions.RandomAccess))
        {
            if (stream.Length == 0)
            {
                throw new FormatCorruptException("the file is empty");
            }

            // Allow other readers and replacement of the file while this mapping remains open.
            MemoryMappedFile mapping = MemoryMappedFile.CreateFromFile(
                stream, null, 0, MemoryMappedFileAccess.Read, HandleInheritability.None, true);

            MemoryMappedViewAccessor view = null;
            try
            {
                view = mapping.CreateViewAccessor(0, stream.Length, MemoryMappedFileAccess.Read);

                byte* mapped = null;
                view.SafeMemoryMappedViewHandle.AcquirePointer(ref mapped);

                MappedFile file = default;
                file.Base = mapped;
                file.Length = stream.Length;
                file.ChunkBytes = chunkBytes;

                stream.Position = 0;
                SourceFile read = FromStream(stream, in file);

                read.Mapping = mapping;
                read.View = view;
                return read;
            }
            catch
            {
                if (view != null)
                {
                    view.SafeMemoryMappedViewHandle.ReleasePointer();
                    view.Dispose();
                }
                mapping.Dispose();
                throw;
            }
        }
    }

    /// <summary>How much of a section is resident while it is being read.</summary>
    public const int WindowBytes = 1 << 16;

    /// <summary>
    /// Decodes a seekable stream, reading sections in dependency order. Unknown sections are
    /// retained in full for preservation; known large sections use a bounded window.
    /// </summary>
    public static SourceFile FromStream(Stream stream)
    {
        MappedFile none = default;
        return FromStream(stream, in none);
    }

    /// <summary>
    /// Reads framing while borrowing payload bytes from a mapping of the whole file. The caller
    /// must keep the mapping open until those payloads are no longer used.
    /// </summary>
    public static SourceFile FromStream(Stream stream, in MappedFile mapping)
    {
        return Read(stream, in mapping, null);
    }

    static unsafe SourceFile Read(Stream stream, in MappedFile mapping, BlockedSource open, ShapeSource shapes = null)
    {
        if (!stream.CanSeek)
        {
            throw new FormatCorruptException(
                "a source is read in dependency order, which needs a stream that can seek");
        }

        byte[] head = Exactly(stream, SourceWrite.Magic.Length + 2 + 2 + 4);
        ByteReader r = ByteReader.Over(head);

        ReadOnlySpan<byte> magic = r.Bytes(SourceWrite.Magic.Length);
        for (int i = 0; i < SourceWrite.Magic.Length; i++)
        {
            if (magic[i] != SourceWrite.Magic[i])
            {
                throw new FormatCorruptException("not a Supersource file: bad magic");
            }
        }

        ushort major = r.U16();
        r.U16();   // minor: a newer minor only ever adds sections, which skip on their own

        if (major > SourceWrite.BlocksMajor)
        {
            // Reject newer major versions whose known sections may have incompatible layouts.
            throw new FormatCorruptException(
                "source is format major " + major + "; this build reads " + SourceWrite.BlocksMajor);
        }

        SourceFile file = SourceFile.Create(16);
        file.Major = major;

        uint claimed = r.U32();
        long room = stream.Length - stream.Position;

        // A section header is an id and a 64-bit length: twelve bytes before any content.
        if (claimed > room / 12)
        {
            throw new FormatCorruptException(
                "the section table claims " + claimed + " sections, and only " + room + " bytes remain");
        }

        int sectionCount = (int)claimed;
        file.SectionOrder = new uint[sectionCount];
        file.SectionOrderCount = 0;
        file.UnknownSections = new UnknownSection[sectionCount];
        file.UnknownCount = 0;

        // Names are needed before nodes, and sections may arrive in any order, so the node
        // section is located first and read last.
        QualifiedName[] kindNames = new QualifiedName[0];
        QualifiedName[] relationNames = new QualifiedName[0];
        long nodesAt = -1;
        long nodesLength = 0;
        long schemasAt = -1;
        long schemasLength = 0;
        long meaningsAt = -1;
        long meaningsLength = 0;
        long nextId = -1;
        var blocks = new System.Collections.Generic.List<(long At, long Length)>();
        long outlineAt = -1, outlineLength = 0, indexAt = -1, indexLength = 0;
        byte[] shapeHashes = null, pins = null, descriptions = null;

        // Journals are applied in file order, after everything else. There may be any
        // number of them — one per save that appended rather than rewrote.
        long[] journalAt = new long[4];
        long[] journalLength = new long[4];
        int journalCount = 0;

        long at = stream.Position;
        for (int i = 0; i < sectionCount; i++)
        {
            stream.Position = at;
            ByteReader header = ByteReader.Over(Exactly(stream, 12));

            uint id = header.U32();
            ulong length64 = header.U64();

            long content = at + 12;
            if (length64 > (ulong)(stream.Length - content))
            {
                throw new FormatCorruptException(
                    "section " + id + " claims " + length64 + " bytes and the file is shorter");
            }

            long length = (long)length64;
            at = content + length;

            file.SectionOrder[file.SectionOrderCount] = id;
            file.SectionOrderCount++;

            switch ((SectionId)id)
            {
                case SectionId.Identity:
                    nextId = ReadIdentity(Small(stream, content, length, "identity"), ref file, major);
                    break;
                case SectionId.Schemas:
                    // After the names it refers to, before the nodes whose lengths it may fix.
                    schemasAt = content;
                    schemasLength = length;
                    break;
                case SectionId.Meanings:
                    // After the schemas it extends.
                    meaningsAt = content;
                    meaningsLength = length;
                    break;
                case SectionId.KindNames:
                    kindNames = ReadNames(Small(stream, content, length, "kind names"), major);
                    break;
                case SectionId.RelationNames:
                    relationNames = ReadNames(Small(stream, content, length, "relation names"), major);
                    break;
                case SectionId.Nodes:
                    nodesAt = content;
                    nodesLength = length;
                    break;
                case SectionId.Outline when major >= SourceWrite.BlocksMajor:
                    outlineAt = content;
                    outlineLength = length;
                    break;
                case SectionId.Block when major >= SourceWrite.BlocksMajor:
                    blocks.Add((content, length));
                    break;
                case SectionId.Index when major >= SourceWrite.BlocksMajor:
                    indexAt = content;
                    indexLength = length;
                    break;
                case SectionId.Footer when major >= SourceWrite.BlocksMajor:
                    // Where the last index starts, for a reader that reads from the end; this one walks the sections.
                    break;
                case SectionId.ShapeHashes when major >= SourceWrite.BlocksMajor:
                    shapeHashes = Whole(stream, content, length, "shape hashes");
                    break;
                case SectionId.Pins when major >= SourceWrite.BlocksMajor:
                    pins = Whole(stream, content, length, "pins");
                    break;
                case SectionId.Descriptions when major >= SourceWrite.BlocksMajor:
                    descriptions = Whole(stream, content, length, "descriptions");
                    break;
                case SectionId.RetiredHistory:
                    // Neither decoded nor preserved, so the next save drops it. Keeping it would
                    // keep every edit ever made to the source, including everything removed.
                    break;
                case SectionId.Journal:
                    if (journalCount == journalAt.Length)
                    {
                        Array.Resize(ref journalAt, journalCount * 2);
                        Array.Resize(ref journalLength, journalCount * 2);
                    }
                    journalAt[journalCount] = content;
                    journalLength[journalCount] = length;
                    journalCount++;
                    break;
                case SectionId.Checksum:
                    ReadDigest(Small(stream, content, length, "checksum"), ref file);
                    break;
                default:
                    Preserve(ref file, id, Whole(stream, content, length, "section " + id));
                    break;
            }
        }

        // Intern file names into this table’s local handles.
        KindId[] kinds = new KindId[kindNames.Length];
        for (int i = 0; i < kindNames.Length; i++)
        {
            kinds[i] = KindTable.Intern(ref file.Table, kindNames[i]);
        }

        RelationId[] relations = new RelationId[relationNames.Length];
        for (int i = 0; i < relationNames.Length; i++)
        {
            relations[i] = KindTable.InternRelation(ref file.Table, relationNames[i]);
        }

        if (schemasAt >= 0)
        {
            SchemaSection.Read(Small(stream, schemasAt, schemasLength, "schemas"), ref file.Table, kinds, relations,
                listsRelations: major <= 5);
        }

        if (meaningsAt >= 0)
        {
            MeaningsSection.Read(Small(stream, meaningsAt, meaningsLength, "meanings"), ref file.Table);
        }

        // How much the file describes itself, and the shapes it holds only by hash, filled in or refused.
        if (pins != null) file.LibraryVersions = ShapeSections.ReadPins(ByteReader.Over(pins));
        if (descriptions != null) file.Descriptions = ShapeSections.ReadDescriptions(ByteReader.Over(descriptions));
        file.Described = schemasAt >= 0 || shapeHashes == null
            ? descriptions != null ? Described.Everything : Described.Shapes
            : pins != null ? Described.ByReference : Described.Sealed;
        if (shapeHashes != null)
        {
            ShapeSections.ReadHashes(ByteReader.Over(shapeHashes), out ContentHash[] kindHashes, out ContentHash[] relationHashes);
            ShapeSections.Fill(ref file, kinds, relations, kindHashes, relationHashes, shapes);
        }

        if (major >= SourceWrite.BlocksMajor)
        {
            ReadBlocks(stream, ref file, kinds, relations, nextId, in mapping, blocks, outlineAt, outlineLength, indexAt, indexLength, open);
            if (open != null && journalCount > 0)
            {
                throw new FormatCorruptException("a source with a journal is read whole");
            }
        }

        if (nodesAt >= 0)
        {
            stream.Position = nodesAt;
            ByteReader nodes = ByteReader.Over(stream, nodesLength, WindowBytes, nodesAt);

            if (major >= 5)
            {
                ReadNodesV5(nodes, ref file, kinds, relations, nextId, in mapping);
            }
            else if (major >= 2)
            {
                ReadNodes(nodes, ref file, kinds, relations, in mapping);
            }
            else
            {
                ReadNodesV1(nodes, ref file, kinds, relations, in mapping);
            }
        }

        if (major < 5)
        {
            // An older file kept its schemas as nodes and its deleted nodes with their content.
            // Read into the model this build has: schemas in the table, the deleted gone.
            Clear(ref file.Src);
            LegacySchemaNodes.Convert(ref file);
            LegacyExternals.Convert(ref file);
        }

        // Retain the file’s original name-slot mapping for later journal appends.
        file.KindSlot = new int[file.Table.KindCount];
        file.RelationSlot = new int[file.Table.RelationCount];
        for (int i = 0; i < file.KindSlot.Length; i++)
        {
            file.KindSlot[i] = -1;
        }
        for (int i = 0; i < file.RelationSlot.Length; i++)
        {
            file.RelationSlot[i] = -1;
        }
        for (int i = 0; i < kinds.Length; i++)
        {
            file.KindSlot[kinds[i].Value] = i;
        }
        for (int i = 0; i < relations.Length; i++)
        {
            file.RelationSlot[relations[i].Value] = i;
        }

        ContentHash[] journalDigest = new ContentHash[journalCount];
        for (int i = 0; i < journalCount; i++)
        {
            // Replay operations after the saved graph. The journal’s trailing digest is verified
            // separately by Verify.
            stream.Position = journalAt[i];
            long entries = journalLength[i] - JournalCodec.DigestBytes;
            if (entries < 0)
            {
                throw new FormatCorruptException("a journal section is too short to carry its own digest");
            }

            ByteReader journal = ByteReader.Over(stream, entries, WindowBytes, journalAt[i]);
            if (!JournalCodec.Replay(journal, ref file.Src, kinds, relations))
            {
                throw new FormatCorruptException(
                    "a journal is a version this build does not know, and skipping it would " +
                    "give back a source missing the edits it records");
            }

            journalDigest[i] = Read32(Whole(stream, journalAt[i] + entries,
                JournalCodec.DigestBytes, "journal digest"));
        }

        file.Digest = Fold(file.Digest, journalDigest, journalCount);

        // A session starts from the file as it is: an empty log, nothing to undo and nothing
        // unsaved.
        file.SavedAt = 0;
        file.SavedStamp = file.Src.Stamp;
        file.SavedTableRevision = file.Table.Revision;


        return file;
    }

    /// <summary>
    /// Borrows payload bytes from a mapping when available; otherwise copies them. Mapped payloads
    /// have zero owned capacity and relocate on first edit.
    /// </summary>
    static void ReadPayload(ref Source src, ref ByteReader r, long node, long length, int mapped)
    {
        if (mapped >= 0)
        {
            src.Nodes[node].PayloadOffset = Source.BlobAddress(mapped, r.Position);
            src.Nodes[node].PayloadLength = length;
            src.Capacities[node].Payload = 0;
            r.Skip(length);
            return;
        }

        long offset = Source.ReserveBlob(ref src, length);
        // In pieces: a payload need not fit the reader's window, nor one span, nor one array.
        long done = 0;
        while (done < length)
        {
            int n = (int)Math.Min(length - done, 1 << 20);
            Source.Write(ref src, offset, done, r.Bytes(n));
            done += n;
        }

        src.Nodes[node].PayloadOffset = offset;
        src.Nodes[node].PayloadLength = length;
        src.Capacities[node].Payload = length;
    }

    /// <summary>What the file says about itself. Recorded, not checked — see <see cref="Verify"/>.</summary>
    static void ReadDigest(ByteReader r, ref SourceFile file)
    {
        DigestKind kind = (DigestKind)r.U8();
        if (kind != DigestKind.Sha256 || r.Remaining < 32)
        {
            // A digest this build cannot compute is not a corrupt file; it is a file that
            // knows something we do not. Nothing is claimed about it.
            return;
        }

        file.DigestKind = kind;
        file.Digest = new ContentHash(r.U64(), r.U64(), r.U64(), r.U64());
    }

    /// <summary>
    /// Combines the stored checksum with journal digests in order. Returns the checksum unchanged
    /// when there are no journals.
    /// </summary>
    static ContentHash Fold(ContentHash checksum, ContentHash[] journals, int count)
    {
        if (count == 0 || checksum.IsNone)
        {
            return checksum;
        }

        Span<byte> bytes = stackalloc byte[32];
        using IncrementalHash folded = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);

        checksum.WriteTo(bytes);
        folded.AppendData(bytes);
        for (int i = 0; i < count; i++)
        {
            journals[i].WriteTo(bytes);
            folded.AppendData(bytes);
        }

        Span<byte> digest = stackalloc byte[32];
        folded.GetHashAndReset(digest);
        return Read32(digest);
    }

    static ContentHash Read32(ReadOnlySpan<byte> digest)
    {
        ByteReader r = ByteReader.Over(digest.ToArray());
        return new ContentHash(r.U64(), r.U64(), r.U64(), r.U64());
    }

    /// <summary>
    /// Recomputes the file's checksum, journals folded in, and compares it with the one it carries.
    /// An absent checksum is reported through recorded.IsNone.
    /// </summary>
    public static bool Verify(string path, out ContentHash recorded, out ContentHash actual)
    {
        recorded = default;
        actual = default;

        using (FileStream stream = new FileStream(
            path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite, WindowBytes, FileOptions.SequentialScan))
        {
            SectionSpan[] spans = null;
            int count = Sections(stream, ref spans);
            if (MajorOf(stream) >= SourceWrite.BlocksMajor)
            {
                return VerifyBlocks(stream, spans, count, out recorded, out actual);
            }

            using IncrementalHash digest = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
            byte[] window = new byte[WindowBytes];

            ContentHash checksum = default;
            ContentHash[] said = new ContentHash[count];
            ContentHash[] found = new ContentHash[count];
            int journals = 0;

            for (int i = 0; i < count; i++)
            {
                if (spans[i].Id == (uint)SectionId.Checksum)
                {
                    ByteReader r = ByteReader.Over(Whole(stream, spans[i].At, spans[i].Length, "checksum"));
                    SourceFile carrying = default;
                    ReadDigest(r, ref carrying);
                    checksum = carrying.Digest;
                    continue;
                }

                // Hash each journal separately, matching the digest it stores.
                bool journal = spans[i].Id == (uint)SectionId.Journal;
                long left = spans[i].Length;
                IncrementalHash into = digest;
                IncrementalHash own = null;

                if (journal)
                {
                    if (left < JournalCodec.DigestBytes)
                    {
                        throw new FormatCorruptException("a journal section is too short to carry its own digest");
                    }

                    own = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
                    into = own;
                    left -= JournalCodec.DigestBytes;

                    said[journals] = Read32(
                        Whole(stream, spans[i].At + left, JournalCodec.DigestBytes, "journal digest"));
                }

                stream.Position = spans[i].At;
                while (left > 0)
                {
                    int want = left > window.Length ? window.Length : (int)left;
                    int got = stream.Read(window, 0, want);
                    if (got <= 0)
                    {
                        throw new FormatCorruptException("the file ends inside section " + spans[i].Id);
                    }

                    into.AppendData(window, 0, got);
                    left -= got;
                }

                if (journal)
                {
                    found[journals] = Read32(own.GetCurrentHash());
                    own.Dispose();
                    journals++;
                }
            }

            recorded = Fold(checksum, said, journals);
            actual = Fold(Read32(digest.GetCurrentHash()), found, journals);
        }

        return !recorded.IsNone && recorded.Equals(actual);
    }

    /// <summary>The pieces of each payload held apart, by node and in order, of one block's nodes or, at -1, of all.</summary>
    internal static System.Collections.Generic.Dictionary<long, System.Collections.Generic.List<BlockEntry>> PiecesOf(
        BlockEntry[] index, int owner)
    {
        var pieces = new System.Collections.Generic.Dictionary<long, System.Collections.Generic.List<BlockEntry>>();
        foreach (BlockEntry entry in index)
        {
            if (!entry.IsPiece || owner >= 0 && entry.Owner != owner) continue;
            if (!pieces.TryGetValue(entry.Node, out var list)) pieces[entry.Node] = list = new();
            list.Add(entry);
        }
        foreach (var list in pieces.Values) list.Sort((a, b) => a.Piece.CompareTo(b.Piece));
        return pieces;
    }

    /// <summary>
    /// The length of a node's payload, when its pieces make it: one piece of every size but the last,
    /// numbered from 0, as many as the length its record gives needs.
    /// </summary>
    static long PiecesMake(in Source src, long node, System.Collections.Generic.List<BlockEntry> pieces, int pieceBytes)
    {
        if (!src.Nodes.Holds(node) || !src.Nodes[node].IsLive)
        {
            throw new FormatCorruptException("the index lists pieces of node " + node + ", which no block read holds");
        }
        long length = src.Nodes[node].PayloadLength;
        if (pieces.Count != (length + pieceBytes - 1) / pieceBytes)
        {
            throw new FormatCorruptException("node " + node + "'s payload of " + length + " bytes has " + pieces.Count + " pieces");
        }
        for (int k = 0; k < pieces.Count; k++)
        {
            if (pieces[k].Piece != k || pieces[k].RawLength != Math.Min(pieceBytes, length - (long)k * pieceBytes))
            {
                throw new FormatCorruptException("node " + node + "'s payload has a piece out of place");
            }
        }
        return length;
    }

    /// <summary>
    /// Places a payload from its pieces: each one's stored bytes checked against its hash and
    /// decompressed, one after another into memory the source owns.
    /// </summary>
    internal static void Place(ref Source src, long node, System.Collections.Generic.List<BlockEntry> pieces, int pieceBytes,
        Func<BlockEntry, byte[]> storedOf)
    {
        long length = PiecesMake(in src, node, pieces, pieceBytes);
        long address = Source.ReserveBlob(ref src, length);
        foreach (BlockEntry piece in pieces)
        {
            byte[] stored = storedOf(piece);
            if (!ContentHash.Of(stored).Equals(piece.Hash))
            {
                throw new FormatCorruptException("a piece of node " + node + "'s payload does not hash as the index says");
            }
            Source.Write(ref src, address, piece.Piece * pieceBytes, BlockLayout.Raw(stored, in piece));
        }
        src.Nodes[node].PayloadOffset = address;
        src.Capacities[node].Payload = length;
    }

    /// <summary>
    /// A payload from its pieces in the file. One larger than a chunk, stored as it is in a mapped file,
    /// stays in the mapping, its pieces where they lie; any other is placed in memory.
    /// </summary>
    static void PlaceFromFile(Stream stream, ref Source src, long node, System.Collections.Generic.List<BlockEntry> pieces,
        int pieceBytes, int mapped)
    {
        long length = PiecesMake(in src, node, pieces, pieceBytes);
        bool stored = mapped >= 0 && length > src.ChunkLimit && pieces.TrueForAll(p => p.Codec == BlockLayout.Stored && p.Held);
        if (!stored)
        {
            Place(ref src, node, pieces, pieceBytes, p => Whole(stream, p.Offset, p.Length, "a payload's piece"));
            return;
        }
        long[] pieceAt = new long[pieces.Count];
        for (int k = 0; k < pieces.Count; k++)
        {
            if (!Hashed(stream, pieces[k].Offset, pieces[k].Length).Equals(pieces[k].Hash))
            {
                throw new FormatCorruptException("a piece of node " + node + "'s payload does not hash as the index says");
            }
            pieceAt[k] = pieces[k].Offset;
        }
        src.Nodes[node].PayloadOffset = Source.AddPieces(ref src, mapped, pieceAt, pieceBytes, length);
        src.Capacities[node].Payload = length;
    }

    /// <summary>
    /// Where the last index of a file in blocks starts, from its footer alone: one read from the end, for a
    /// reader that fetches by range. -1 for a file that ends in no footer.
    /// </summary>
    public static long IndexAt(Stream stream)
    {
        if (stream.Length < 20) return -1;
        stream.Position = stream.Length - 20;
        ByteReader r = ByteReader.Over(Exactly(stream, 20));
        if (r.U32() != (uint)SectionId.Footer || r.U64() != 8) return -1;
        long at = (long)r.U64();
        if (at < 12 || at > stream.Length - 20) throw new FormatCorruptException("the footer points past the file");
        stream.Position = at - 12;
        if (ByteReader.Over(Exactly(stream, 4)).U32() != (uint)SectionId.Index)
        {
            throw new FormatCorruptException("the footer points at no index");
        }
        return at;
    }

    /// <summary>The SHA-256 of a stretch of the stream, read in windows.</summary>
    static ContentHash Hashed(Stream stream, long at, long length)
    {
        using IncrementalHash hash = IncrementalHash.CreateHash(HashAlgorithmName.SHA256);
        byte[] window = new byte[(int)Math.Min(Math.Max(length, 1), WindowBytes)];
        stream.Position = at;
        while (length > 0)
        {
            int got = stream.Read(window, 0, (int)Math.Min(window.Length, length));
            if (got <= 0) throw new FormatCorruptException("the file ends inside a block");
            hash.AppendData(window, 0, got);
            length -= got;
        }
        return ContentHash.FromDigest(hash.GetCurrentHash());
    }

    static int MajorOf(Stream stream)
    {
        stream.Position = SourceWrite.Magic.Length;
        Span<byte> two = stackalloc byte[2];
        return stream.Read(two) == 2 ? two[0] | two[1] << 8 : 0;
    }

    /// <summary>The last section of the id among the spans, or -1.</summary>
    static int Last(SectionSpan[] spans, int count, SectionId id)
    {
        int found = -1;
        for (int i = 0; i < count; i++) if (spans[i].Id == (uint)id) found = i;
        return found;
    }

    /// <summary>
    /// A file in blocks is whole when every block its last index holds has the hash the index gives it,
    /// and the last copy of each header section the header hash. Its digest is its last index's, and
    /// <paramref name="actual"/> is that digest only when everything it covers matches.
    /// </summary>
    static bool VerifyBlocks(Stream stream, SectionSpan[] spans, int count, out ContentHash recorded, out ContentHash actual)
    {
        recorded = default;
        actual = default;
        int at = Last(spans, count, SectionId.Index);
        if (at < 0) return false;
        byte[] bytes = Whole(stream, spans[at].At, spans[at].Length, "block index");
        recorded = ContentHash.Of(bytes);
        BlockEntry[] index = BlockLayout.ReadIndex(ByteReader.Over(bytes), stream.Length, out ContentHash header);
        foreach (BlockEntry entry in index)
        {
            if (!entry.Held) continue;
            if (!ContentHash.Of(Whole(stream, entry.Offset, entry.Length, "block")).Equals(entry.Hash)) return false;
        }
        var sections = new byte[BlockLayout.HeaderIds.Length][];
        for (int h = 0; h < sections.Length; h++)
        {
            int s = Last(spans, count, BlockLayout.HeaderIds[h]);
            if (s >= 0) sections[h] = Whole(stream, spans[s].At, spans[s].Length, "header section");
        }
        if (!BlockLayout.HeaderHash(sections).Equals(header)) return false;
        actual = recorded;
        return true;
    }

    /// <summary>The digest a file carries, without reading anything else.</summary>
    public static ContentHash DigestOf(string path)
    {
        using (FileStream stream = new FileStream(
            path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite, 4096))
        {
            SectionSpan[] spans = null;
            int count = Sections(stream, ref spans);
            if (MajorOf(stream) >= SourceWrite.BlocksMajor)
            {
                int index = Last(spans, count, SectionId.Index);
                return index < 0 ? default : ContentHash.Of(Whole(stream, spans[index].At, spans[index].Length, "block index"));
            }

            ContentHash checksum = default;
            ContentHash[] journals = new ContentHash[count];
            int journalCount = 0;

            for (int i = 0; i < count; i++)
            {
                if (spans[i].Id == (uint)SectionId.Checksum)
                {
                    SourceFile carrying = default;
                    ReadDigest(ByteReader.Over(Whole(stream, spans[i].At, spans[i].Length, "checksum")),
                        ref carrying);
                    checksum = carrying.Digest;
                }
                else if (spans[i].Id == (uint)SectionId.Journal
                    && spans[i].Length >= JournalCodec.DigestBytes)
                {
                    journals[journalCount] = Read32(Whole(stream,
                        spans[i].At + spans[i].Length - JournalCodec.DigestBytes,
                        JournalCodec.DigestBytes, "journal digest"));
                    journalCount++;
                }
            }

            return Fold(checksum, journals, journalCount);
        }
    }

    /// <summary>
    /// Reads a section into a managed buffer after checking its length against the file and array
    /// limits.
    /// </summary>
    static ByteReader Small(Stream stream, long at, long length, string what)
    {
        const int Sane = 1 << 26;
        if (length > Sane)
        {
            throw new FormatCorruptException(
                what + " claims " + length + " bytes, which is not a " + what + " section");
        }

        return ByteReader.Over(Whole(stream, at, length, what));
    }

    /// <summary>Every byte of a section, for the things that have to be held rather than walked.</summary>
    static byte[] Whole(Stream stream, long at, long length, string what)
    {
        if (length > int.MaxValue)
        {
            throw new FormatCorruptException(
                what + " is " + length + " bytes, larger than this build can hold in one piece");
        }

        stream.Position = at;
        return Exactly(stream, (int)length);
    }

    /// <summary>Exactly this many bytes, or the file was shorter than it said it was.</summary>
    static byte[] Exactly(Stream stream, int count)
    {
        byte[] bytes = new byte[count];
        int got = 0;
        while (got < count)
        {
            int read = stream.Read(bytes, got, count - got);
            if (read <= 0)
            {
                throw new FormatCorruptException(
                    "the file ends " + (count - got) + " bytes early");
            }
            got += read;
        }
        return bytes;
    }

    /// <summary>The identity and the root, and from version 5 the next id, which it answers; -1 before.</summary>
    static long ReadIdentity(ByteReader r, ref SourceFile file, ushort major)
    {
        ulong hi = r.U64();
        ulong lo = r.U64();
        file.Src.Identity = new SourceId(hi, lo);

        // Versions 1 and 2 encode the root in four bytes; later versions use a signed varint.
        file.Src.Root = new NodeId(major >= 3 ? r.SVar() : r.I32());

        return major >= 5 ? (long)r.UVar() : -1;
    }

    /// <summary>
    /// Empties every slot that does not hold a live node. Files before version 5 wrote a deleted
    /// node with everything it held; a source keeps nothing of one.
    /// </summary>
    static void Clear(ref Source src)
    {
        for (long i = 0; i < src.NodeCount; i++)
        {
            if (src.Nodes[i].IsLive || !src.Nodes.Holds(i))
            {
                continue;
            }
            src.Nodes[i] = default;
            src.Nodes[i].Parent = NodeId.None;
            src.Capacities[i] = default;
        }
    }

    internal static QualifiedName[] ReadNames(ByteReader r, ushort major)
    {
        if (major < 2)
        {
            return ReadNamesV1(r);
        }

        // The libraries once, then the names pointing at them.
        int libraryCount = r.UVarCount(16, "library table");
        SourceId[] libraries = new SourceId[libraryCount];
        for (int i = 0; i < libraryCount; i++)
        {
            ulong hi = r.U64();
            ulong lo = r.U64();
            libraries[i] = new SourceId(hi, lo);
        }

        int count = r.UVarCount(major >= 6 ? 3 : 2, "name table");
        QualifiedName[] names = new QualifiedName[count];
        for (int i = 0; i < count; i++)
        {
            int library = r.UVarInt();
            if (library >= libraryCount)
            {
                throw new FormatCorruptException(
                    "name " + i + " names library " + library +
                    ", and the table holds " + libraryCount);
            }

            // Major 6 states each identity's number, 0 for one made from its label. Older majors
            // name a kind by its label alone, which is the identity made from it: the table finds
            // the identity its library states for that name, and keeps the made one where it has
            // no such library.
            ulong local = major >= 6 ? r.UVar() : 0;

            int length = r.UVarCount(1, "name");
            string text = length == 0
                ? string.Empty
                : System.Text.Encoding.UTF8.GetString(r.Bytes(length));

            names[i] = local == 0
                ? new QualifiedName(libraries[library], text)
                : new QualifiedName(libraries[library], local, text);
        }
        return names;
    }

    /// <summary>Version 1: every name carried its library's 128 bits beside it. Frozen.</summary>
    static QualifiedName[] ReadNamesV1(ByteReader r)
    {
        // A legacy name needs at least 16 identity bytes and a four-byte length.
        int count = r.Count(8 + 8 + 4, "name table");

        QualifiedName[] names = new QualifiedName[count];
        for (int i = 0; i < count; i++)
        {
            ulong hi = r.U64();
            ulong lo = r.U64();
            names[i] = new QualifiedName(new SourceId(hi, lo), r.Str());
        }
        return names;
    }

    /// <summary>
    /// Every live node, version 5: runs of consecutive ids, each node written once. A parent is
    /// read off its parent's child list, so it is set after every node is in place; a payload whose
    /// length is not written has the length its kind's schema fixes. See <see cref="SourceWrite"/>.
    /// </summary>
    static unsafe void ReadNodesV5(
        ByteReader r, ref SourceFile file, KindId[] kinds, RelationId[] relations, long nextId, in MappedFile mapping)
    {
        Source src = Prepared(in file, nextId, r.Remaining, in mapping, out int mapped);
        int count = (int)src.NodeCount;
        Lengths(in file, kinds, relations, out int[] kindLength, out int[] relationLength);
        Runs(ref r, ref src, count, kinds, relations, kindLength, relationLength, mapped);
        Contain(ref src, strict: true);
        file.Src = src;
    }

    /// <summary>
    /// A source with room for the ids below <paramref name="nextId"/> and no node yet. It is sized by
    /// the bytes its nodes take rather than by the next id, which a long history of edits takes far
    /// past the nodes there are. Every node takes at least three bytes, its kind and its two run
    /// counts, and is the child of one other at most, so <paramref name="span"/> bounds both the nodes
    /// and the children. The per-id tables are pages, and a page gets entries of its own when a node
    /// of it is read, so the ids no node holds cost nothing.
    /// </summary>
    static unsafe Source Prepared(in SourceFile file, long nextId, long span, in MappedFile mapping, out int mapped)
    {
        if (nextId < 0)
        {
            throw new FormatCorruptException("a version 5 source has no next id in its identity section");
        }
        if (nextId > int.MaxValue)
        {
            throw new FormatCorruptException("the source claims " + nextId + " ids, more than this build can hold");
        }

        int count = (int)nextId;
        int rows = (int)Math.Clamp(Math.Min(count, span / 3 + 1), 4, int.MaxValue);
        Source src = Source.Create(4);
        src.Children = new long[rows];
        src.Refs = new Ref[Math.Max(rows / 2, 4)];
        src.Identity = file.Src.Identity;
        src.Root = file.Src.Root;
        src.ChunkBytes = mapping.ChunkBytes;

        mapped = mapping.Base == null
            ? -1
            : Source.AddMappedSegment(ref src, mapping.Base, mapping.Length);

        Source.ReserveIds(ref src, count);
        src.NodeCount = count;
        return src;
    }

    /// <summary>Fixed lengths by file slot, so a node or an edge whose length is not written can be read.</summary>
    static void Lengths(in SourceFile file, KindId[] kinds, RelationId[] relations, out int[] kindLength, out int[] relationLength)
    {
        kindLength = new int[kinds.Length];
        for (int k = 0; k < kinds.Length; k++)
        {
            kindLength[k] = KindTable.HasSchema(in file.Table, kinds[k])
                ? KindTable.SchemaOf(in file.Table, kinds[k]).Payload.FixedLength
                : -1;
        }
        relationLength = new int[relations.Length];
        for (int e = 0; e < relations.Length; e++)
        {
            relationLength[e] = KindTable.RelationSchemaOf(in file.Table, relations[e]).Payload.FixedLength;
        }
    }

    /// <summary>The runs of nodes of a nodes section or of one block, each placed at its id.</summary>
    internal static void Runs(
        ref ByteReader r, ref Source src, int count, KindId[] kinds, RelationId[] relations,
        int[] kindLength, int[] relationLength, int mapped, System.Collections.Generic.HashSet<long> outside = null)
    {
        int runs = r.UVarCount(2, "node runs");
        long at = 0;
        for (int run = 0; run < runs; run++)
        {
            at += (long)r.UVar();
            long length = (long)r.UVar();
            if (at + length > count)
            {
                throw new FormatCorruptException(
                    "a node run reaches id " + (at + length) + ", past the next id " + count);
            }

            for (long i = at; i < at + length; i++)
            {
                if (src.Nodes.Holds(i) && src.Nodes[i].IsLive)
                {
                    throw new FormatCorruptException("node " + i + " is written twice");
                }
                ReadNodeV5(ref r, ref src, i, count, kinds, relations, kindLength, relationLength, mapped, outside);
            }
            at += length;
        }
    }

    /// <summary>
    /// Containment from the child lists: one parent each, and only a live node can be one. A source
    /// read a block at a time holds children it has not read yet, which <paramref name="strict"/> false
    /// leaves without a parent until their block arrives.
    /// </summary>
    internal static void Contain(ref Source src, bool strict)
    {
        int count = (int)src.NodeCount;
        for (long i = Source.NextLive(in src, 0); i < count; i = Source.NextLive(in src, i + 1))
        {
            int offset = src.Nodes[i].ChildOffset;
            for (int c = 0; c < src.Nodes[i].ChildCount; c++)
            {
                long child = src.Children[offset + c];
                if (!src.Nodes.Holds(child) || !src.Nodes[child].IsLive)
                {
                    if (!strict) continue;
                    throw new FormatCorruptException("node " + i + " contains " + child + ", which the file does not hold");
                }
                if (src.Nodes[child].Parent.IsSome && (strict || src.Nodes[child].Parent.Index != i))
                {
                    throw new FormatCorruptException("node " + child + " is contained twice");
                }
                src.Nodes[child].Parent = new NodeId(i);
            }
        }
    }

    /// <summary>
    /// Major 7: the outline and the index, and then every block, or, for a source opened a block at a
    /// time, none of them.
    /// </summary>
    static void ReadBlocks(
        Stream stream, ref SourceFile file, KindId[] kinds, RelationId[] relations, long nextId, in MappedFile mapping,
        System.Collections.Generic.List<(long At, long Length)> blocks, long outlineAt, long outlineLength,
        long indexAt, long indexLength, BlockedSource open)
    {
        if (indexAt < 0)
        {
            throw new FormatCorruptException("a source in blocks has no index of them");
        }
        byte[] indexBytes = Whole(stream, indexAt, indexLength, "block index");
        BlockEntry[] index = BlockLayout.ReadIndex(ByteReader.Over(indexBytes), stream.Length, out _, out int pieceBytes);
        file.PieceBytes = pieceBytes;
        file.Digest = ContentHash.Of(indexBytes);
        file.DigestKind = DigestKind.Sha256;

        // The last index says which blocks are live. A save that appends leaves the older copies of the
        // blocks it wrote again where they were, and they are read no more.
        long span = 0;
        var sections = new System.Collections.Generic.HashSet<(long, long)>(blocks);
        foreach (BlockEntry entry in index)
        {
            if (!entry.Held) continue;
            if (!sections.Contains((entry.Offset, entry.Length)))
            {
                throw new FormatCorruptException("the index puts a block at " + entry.Offset + ", where the file holds none");
            }
            span += entry.Length;
        }
        Source src = Prepared(in file, nextId, span, in mapping, out int mapped);
        Lengths(in file, kinds, relations, out int[] kindLength, out int[] relationLength);

        if (open == null)
        {
            foreach (BlockEntry entry in index)
            {
                if (!entry.Held)
                {
                    throw new FormatCorruptException("a partial copy lacks some of its blocks, so it is read a block at a time (OpenBlocks)");
                }
            }
            var pieces = PiecesOf(index, -1);
            var outside = pieces.Count == 0 ? null : new System.Collections.Generic.HashSet<long>(pieces.Keys);
            foreach (BlockEntry entry in index)
            {
                if (!entry.Held || entry.IsPiece) continue;

                // A block is checked against its hash before its nodes are used. A compressed one is read
                // from its decompressed bytes, so its payloads are copied rather than mapped.
                if (entry.Codec != BlockLayout.Stored)
                {
                    byte[] stored = Whole(stream, entry.Offset, entry.Length, "block");
                    if (!ContentHash.Of(stored).Equals(entry.Hash)) throw new FormatCorruptException("a block at " + entry.Offset + " does not hash as the index says");
                    ByteReader inflated = ByteReader.Over(BlockLayout.Raw(stored, in entry));
                    Runs(ref inflated, ref src, (int)src.NodeCount, kinds, relations, kindLength, relationLength, -1, outside);
                    continue;
                }
                if (!Hashed(stream, entry.Offset, entry.Length).Equals(entry.Hash))
                {
                    throw new FormatCorruptException("a block at " + entry.Offset + " does not hash as the index says");
                }
                stream.Position = entry.Offset;
                ByteReader r = ByteReader.Over(stream, entry.Length, WindowBytes, entry.Offset);
                Runs(ref r, ref src, (int)src.NodeCount, kinds, relations, kindLength, relationLength, mapped, outside);
            }
            foreach (var (node, list) in pieces)
            {
                PlaceFromFile(stream, ref src, node, list, pieceBytes, mapped);
            }
            Contain(ref src, strict: true);
        }
        else
        {
            open.Outline = outlineAt < 0
                ? new OutlinePart[0]
                : BlockLayout.ReadOutline(Small(stream, outlineAt, outlineLength, "outline"), kinds, index.Length);
            open.Index = index;
            open.Kinds = kinds;
            open.Relations = relations;
            open.KindLength = kindLength;
            open.RelationLength = relationLength;
            open.PieceBytes = pieceBytes;
        }
        file.Src = src;
    }

    /// <summary>
    /// A source in blocks with only its header sections, its outline and its index read, so a program
    /// lists its parts at once and reads each part's block when it is asked for
    /// (<see cref="BlockedSource.ReadBlock"/>). A source of an older major has no blocks, and is read whole.
    /// </summary>
    public static BlockedSource OpenBlocks(byte[] bytes, ShapeSource shapes = null)
    {
        var open = new BlockedSource { Bytes = bytes };
        MappedFile none = default;
        using (var stream = new MemoryStream(bytes, writable: false))
        {
            open.File = Read(stream, in none, open, shapes);
        }
        if (open.Index == null)
        {
            throw new FormatCorruptException("source is format major " + open.File.Major + ", which has no blocks to read one at a time");
        }
        open.Done = new bool[open.Index.Length];
        return open;
    }

    static unsafe void ReadNodeV5(
        ref ByteReader r, ref Source src, long i, int count, KindId[] kinds, RelationId[] relations,
        int[] kindLength, int[] relationLength, int mapped, System.Collections.Generic.HashSet<long> outside = null)
    {
        Source.Take(ref src, i);
        src.Nodes[i].Flags = NodeFlags.Live;

        ulong kindField = r.UVar();
        int kindSlot = (int)(kindField >> 1) - 1;
        src.Nodes[i].Kind = kindSlot >= 0 && kindSlot < kinds.Length ? kinds[kindSlot] : KindId.Unknown;

        long payloadLength;
        bool apart = outside != null && outside.Contains(i);
        if ((kindField & 1) != 0)
        {
            // A payload in pieces of its own has its length here and its bytes in the pieces, which check it.
            payloadLength = apart ? (long)Math.Min(r.UVar(), long.MaxValue) : r.UVarLength("payload");
        }
        else if (kindSlot >= 0 && kindSlot < kindLength.Length && kindLength[kindSlot] >= 0)
        {
            payloadLength = kindLength[kindSlot];
        }
        else
        {
            throw new FormatCorruptException("node " + i + " leaves its payload length to a schema that does not fix one");
        }
        if (apart)
        {
            // The bytes lie in pieces of their own, which the reader places once the nodes are read.
            src.Nodes[i].PayloadLength = payloadLength;
        }
        else if (payloadLength > 0)
        {
            ReadPayload(ref src, ref r, i, payloadLength, mapped);
        }

        int childCount = r.UVarCount(1, "child run");
        if (childCount > 0)
        {
            int offset = Source.ReserveChildren(ref src, childCount);
            long previous = i;
            for (int c = 0; c < childCount; c++)
            {
                long slot = r.SVar() + previous;
                if (slot < 0 || slot >= count)
                {
                    throw new FormatCorruptException(
                        "node " + i + " names child " + slot + ", but the next id is " + count);
                }
                src.Children[offset + c] = slot;
                previous = slot;
            }
            src.Nodes[i].ChildOffset = offset;
            src.Nodes[i].ChildCount = childCount;
            src.Capacities[i].Child = childCount;
        }

        // A relation and a target: two bytes even when both are empty.
        int refCount = r.UVarCount(2, "reference run");
        if (refCount > 0)
        {
            int offset = Source.ReserveRefs(ref src, refCount);
            for (int e = 0; e < refCount; e++)
            {
                ulong relationField = r.UVar();
                int relationSlot = (int)(relationField >> 1) - 1;

                // Biased by one on the way out, so zero is `none`.
                long target = (long)r.UVar() - 1;
                if (target >= count)
                {
                    throw new FormatCorruptException(
                        "node " + i + " references " + target + ", but the next id is " + count);
                }

                int dataLength;
                if ((relationField & 1) != 0)
                {
                    dataLength = r.UVarCount(1, "edge data");
                }
                else if (relationSlot >= 0 && relationSlot < relationLength.Length && relationLength[relationSlot] >= 0)
                {
                    dataLength = relationLength[relationSlot];
                }
                else
                {
                    throw new FormatCorruptException("a reference leaves its data length to a relation that does not fix one");
                }

                Ref edge = default;
                edge.Relation = relationSlot >= 0 && relationSlot < relations.Length
                    ? relations[relationSlot]
                    : RelationId.Unknown;
                edge.Target = new NodeId(target);

                if (dataLength > 0)
                {
                    int dataAt = Source.ReserveEdgeData(ref src, dataLength);
                    r.Bytes(dataLength).CopyTo(new Span<byte>(src.EdgeData, dataAt, dataLength));
                    edge.DataOffset = dataAt;
                    edge.DataLength = dataLength;
                }

                src.Refs[offset + e] = edge;
            }
            src.Nodes[i].RefOffset = offset;
            src.Nodes[i].RefCount = refCount;
            src.Capacities[i].Ref = refCount;
        }
    }

    /// <summary>
    /// Every slot, versions 2 to 4: flags, kind, a parent and every run, deleted slots included,
    /// with variable-width numbers and indices relative to the node holding them. Frozen.
    /// </summary>
    static unsafe void ReadNodes(
        ByteReader r, ref SourceFile file, KindId[] kinds, RelationId[] relations, in MappedFile mapping)
    {
        // Flags, kind, parent, and three counts, each one byte at its smallest.
        const int SmallestNode = 1 + 1 + 1 + 1 + 1 + 1;
        int count = r.UVarCount(SmallestNode, "node section");

        Source src = Source.Create(count < 4 ? 4 : count);
        src.Identity = file.Src.Identity;
        src.Root = file.Src.Root;

        // The file itself, as a segment payloads may point into. Registered here because
        // this is where the source they belong to comes into existence.
        int mapped = mapping.Base == null
            ? -1
            : Source.AddMappedSegment(ref src, mapping.Base, mapping.Length);

        // Every slot exists before any link is restored, because a parent may appear after
        // its child in slot order and a reference may point anywhere.
        Source.EnsureNodeCapacity(ref src, count);
        src.NodeCount = count;

        for (int i = 0; i < count; i++)
        {
            // These versions write every id, a deleted node's too, so every page gets entries.
            Source.Take(ref src, i);
            src.Nodes[i] = default;
            src.Capacities[i] = default;
            src.NodeRevision[i] = 0;

            src.Nodes[i].Flags = (NodeFlags)r.U8();

            int kindSlot = r.SVarInt();
            src.Nodes[i].Kind = kindSlot >= 0 && kindSlot < kinds.Length
                ? kinds[kindSlot]
                : KindId.Unknown;

            long parent = (long)r.SVarInt() + i;
            if (parent < -1 || parent >= count)
            {
                throw new FormatCorruptException(
                    "node " + i + " names parent slot " + parent +
                    ", but the source has " + count + " nodes");
            }
            src.Nodes[i].Parent = new NodeId((int)parent);

            long payloadLength = r.UVarLength("payload");
            if (payloadLength > 0)
            {
                ReadPayload(ref src, ref r, i, payloadLength, mapped);
            }

            int childCount = r.UVarCount(1, "child run");
            if (childCount > 0)
            {
                int offset = Source.ReserveChildren(ref src, childCount);
                long previous = i;

                for (int c = 0; c < childCount; c++)
                {
                    long slot = (long)r.SVarInt() + previous;

                    // Containment indices must name allocated slots; unlike references, child
                    // links cannot dangle.
                    if (slot < 0 || slot >= count)
                    {
                        throw new FormatCorruptException(
                            "node " + i + " names child slot " + slot +
                            ", but the source has " + count + " nodes");
                    }

                    src.Children[offset + c] = (int)slot;
                    previous = slot;
                }
                src.Nodes[i].ChildOffset = offset;
                src.Nodes[i].ChildCount = childCount;
                src.Capacities[i].Child = childCount;
            }

            // A relation, a target and a label length: three bytes even when all are empty.
            int refCount = r.UVarCount(3, "reference run");
            if (refCount > 0)
            {
                int offset = Source.ReserveRefs(ref src, refCount);
                for (int e = 0; e < refCount; e++)
                {
                    int relationSlot = r.SVarInt();

                    // Biased by one on the way out, so zero is `none`.
                    long target = (long)r.UVarInt() - 1;
                    if (target >= count)
                    {
                        throw new FormatCorruptException(
                            "node " + i + " references slot " + target +
                            ", but the source has " + count + " nodes");
                    }

                    int labelLength = r.UVarCount(1, "reference label");

                    Ref edge = default;
                    edge.Relation = relationSlot >= 0 && relationSlot < relations.Length
                        ? relations[relationSlot]
                        : RelationId.Unknown;
                    edge.Target = new NodeId((int)target);

                    if (labelLength > 0)
                    {
                        int labelAt = Source.ReserveEdgeData(ref src, labelLength);
                        r.Bytes(labelLength).CopyTo(new Span<byte>(src.EdgeData, labelAt, labelLength));
                        edge.DataOffset = labelAt;
                        edge.DataLength = labelLength;
                    }

                    src.Refs[offset + e] = edge;
                }
                src.Nodes[i].RefOffset = offset;
                src.Nodes[i].RefCount = refCount;
                src.Capacities[i].Ref = refCount;
            }
        }

        file.Src = src;
    }

    /// <summary>Version 1: every index and count a fixed four bytes. Frozen.</summary>
    static unsafe void ReadNodesV1(
        ByteReader r, ref SourceFile file, KindId[] kinds, RelationId[] relations, in MappedFile mapping)
    {
        // Bound node allocation by the smallest possible node encoding.
        const int SmallestNode = 1 + 4 + 4 + 4 + 4 + 4;
        int count = r.Count(SmallestNode, "node section");

        Source src = Source.Create(count < 4 ? 4 : count);
        src.Identity = file.Src.Identity;
        src.Root = file.Src.Root;

        // The file itself, as a segment payloads may point into. Registered here because
        // this is where the source they belong to comes into existence.
        int mapped = mapping.Base == null
            ? -1
            : Source.AddMappedSegment(ref src, mapping.Base, mapping.Length);

        // Every slot exists before any link is restored, because a parent may appear after
        // its child in slot order and a reference may point anywhere.
        Source.EnsureNodeCapacity(ref src, count);
        src.NodeCount = count;

        for (int i = 0; i < count; i++)
        {
            // Version 1 writes every id, a deleted node's too, so every page gets entries.
            Source.Take(ref src, i);
            src.Nodes[i] = default;
            src.Capacities[i] = default;
            src.NodeRevision[i] = 0;

            NodeFlags flags = (NodeFlags)r.U8();
            int kindSlot = r.I32();
            int parent = r.I32();

            src.Nodes[i].Flags = flags;
            src.Nodes[i].Kind = kindSlot >= 0 && kindSlot < kinds.Length
                ? kinds[kindSlot]
                : KindId.Unknown;
            if (parent < -1 || parent >= count)
            {
                throw new FormatCorruptException(
                    "node " + i + " names parent slot " + parent +
                    ", but the source has " + count + " nodes");
            }
            src.Nodes[i].Parent = new NodeId(parent);

            int payloadLength = r.Count(1, "payload");
            if (payloadLength > 0)
            {
                ReadPayload(ref src, ref r, i, payloadLength, mapped);
            }

            int childCount = r.Count(4, "child run");
            if (childCount > 0)
            {
                int offset = Source.ReserveChildren(ref src, childCount);
                for (int c = 0; c < childCount; c++)
                {
                    int slot = r.I32();

                    // Containment indices must name allocated slots; unlike references, child
                    // links cannot dangle.
                    if (slot < 0 || slot >= count)
                    {
                        throw new FormatCorruptException(
                            "node " + i + " names child slot " + slot +
                            ", but the source has " + count + " nodes");
                    }

                    src.Children[offset + c] = slot;
                }
                src.Nodes[i].ChildOffset = offset;
                src.Nodes[i].ChildCount = childCount;
                src.Capacities[i].Child = childCount;
            }

            // relation, target, and a label length: twelve bytes even when the label is empty.
            int refCount = r.Count(12, "reference run");
            if (refCount > 0)
            {
                int offset = Source.ReserveRefs(ref src, refCount);
                for (int e = 0; e < refCount; e++)
                {
                    int relationSlot = r.I32();
                    int target = r.I32();
                    int labelLength = r.Count(1, "reference label");

                    Ref edge = default;
                    edge.Relation = relationSlot >= 0 && relationSlot < relations.Length
                        ? relations[relationSlot]
                        : RelationId.Unknown;
                    edge.Target = new NodeId(target);

                    if (labelLength > 0)
                    {
                        int labelAt = Source.ReserveEdgeData(ref src, labelLength);
                        r.Bytes(labelLength).CopyTo(new Span<byte>(src.EdgeData, labelAt, labelLength));
                        edge.DataOffset = labelAt;
                        edge.DataLength = labelLength;
                    }

                    src.Refs[offset + e] = edge;
                }
                src.Nodes[i].RefOffset = offset;
                src.Nodes[i].RefCount = refCount;
                src.Capacities[i].Ref = refCount;
            }
        }

        file.Src = src;
    }

    /// <summary>Keep a section's bytes verbatim so writing the file back does not destroy it.</summary>
    static void Preserve(ref SourceFile file, uint id, byte[] bytes)
    {
        if (file.UnknownCount == file.UnknownSections.Length)
        {
            Array.Resize(ref file.UnknownSections, file.UnknownCount + 4);
        }

        file.UnknownSections[file.UnknownCount].Id = id;
        file.UnknownSections[file.UnknownCount].Bytes = bytes;
        file.UnknownCount++;
    }
}
