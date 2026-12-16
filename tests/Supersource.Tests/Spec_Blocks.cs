using System;
using System.IO;
using System.Text;
using Supersource.Format;
using Supersource.Kinds;
using Xunit;

namespace Supersource.Format.Tests;

/// <summary>
/// Major 7 cuts a source's nodes into blocks along its top-level parts, with an outline of the parts
/// and an index of the blocks, so a program lists the parts at once and reads one part without the
/// rest (Quire docs/proposals/104, "The file in blocks").
/// </summary>
public class Spec_Blocks
{
    static readonly SourceId Library = new SourceId(0x104, 0x7);

    /// <summary>
    /// A module of three declarations: a large one of 100 statements, and two small ones whose
    /// statements refer into the large one. Nodes are made part by part, interleaved.
    /// </summary>
    static SourceFile Module(out NodeId big, out NodeId small, out NodeId other)
    {
        SourceFile file = SourceFile.Create(256);
        file.Src.Identity = new SourceId(0x104, 0x8);
        KindId module = KindTable.Intern(ref file.Table, new QualifiedName(Library, 1, "module"));
        KindId declaration = KindTable.Intern(ref file.Table, new QualifiedName(Library, 2, "declaration"));
        KindId statement = KindTable.Intern(ref file.Table, new QualifiedName(Library, 3, "statement"));
        RelationId calls = KindTable.InternRelation(ref file.Table, new QualifiedName(Library, 4, "calls"));
        KindTable.DefineSchema(ref file.Table, module, StructuralFact.ChildOrderSignificant, PayloadFormat.None);
        KindTable.DefineSchema(ref file.Table, declaration, StructuralFact.ChildOrderSignificant, PayloadFormat.Text);
        KindTable.DefineSchema(ref file.Table, statement, StructuralFact.None, PayloadFormat.One(PayloadScalar.I32));

        NodeId root = SourceBuild.AddRoot(ref file.Src, module);
        big = SourceBuild.AddChild(ref file.Src, root, declaration);
        SourceBuild.SetPayload(ref file.Src, big, Encoding.UTF8.GetBytes("draw"));
        small = SourceBuild.AddChild(ref file.Src, root, declaration);
        SourceBuild.SetPayload(ref file.Src, small, Encoding.UTF8.GetBytes("size"));
        other = SourceBuild.AddChild(ref file.Src, root, declaration);
        SourceBuild.SetPayload(ref file.Src, other, Encoding.UTF8.GetBytes("name"));
        for (int i = 0; i < 100; i++)
        {
            NodeId s = SourceBuild.AddChild(ref file.Src, big, statement);
            SourceBuild.SetPayload(ref file.Src, s, BitConverter.GetBytes(i));
            if (i % 30 == 0)
            {
                NodeId t = SourceBuild.AddChild(ref file.Src, small, statement);
                SourceBuild.SetPayload(ref file.Src, t, BitConverter.GetBytes(-i));
                SourceBuild.AddRef(ref file.Src, t, calls, s);
            }
        }
        NodeId last = SourceBuild.AddChild(ref file.Src, other, statement);
        SourceBuild.SetPayload(ref file.Src, last, BitConverter.GetBytes(7));
        return file;
    }

    [Fact]
    public void A_source_in_blocks_reads_back_as_the_same_graph()
    {
        SourceFile file = Module(out _, out _, out _);
        byte[] blocks = SourceWrite.ToBlocks(in file);
        Assert.Equal(SourceWrite.BlocksMajor, BitConverter.ToUInt16(blocks, 8));

        SourceFile back = SourceRead.FromBytes(blocks);
        Assert.Equal(SourceHash.Of(in file), SourceHash.Of(in back));
        // Written again in the major everyone reads, it is the file the source itself makes.
        Assert.Equal(SourceWrite.ToBytes(in file), SourceWrite.ToBytes(in back));
        Assert.Equal(blocks, SourceWrite.ToBlocks(in back));
    }

    [Fact]
    public void The_outline_names_each_part_and_one_part_reads_alone_with_its_subtree_whole()
    {
        SourceFile file = Module(out NodeId big, out NodeId small, out NodeId other);
        BlockedSource open = SourceRead.OpenBlocks(SourceWrite.ToBlocks(in file));

        Assert.Equal(new[] { "draw", "size", "name" }, Array.ConvertAll(open.Outline, p => p.Label));
        Assert.Equal(big, open.Outline[0].Node);
        // The large part has a block of its own, and the two small ones share one.
        Assert.Equal(3, open.Index.Length);
        Assert.Equal(open.BlockOf(small), open.BlockOf(other));
        Assert.NotEqual(open.BlockOf(big), open.BlockOf(small));

        Assert.Equal(BlockRead.Read, open.ReadBlock(open.BlockOf(small)));
        ref readonly Source src = ref open.File.Src;
        Assert.True(src.Nodes[small.Index].IsLive);
        Assert.Equal(4, src.Nodes[small.Index].ChildCount);
        for (int c = 0; c < 4; c++)
        {
            long child = src.Children[src.Nodes[small.Index].ChildOffset + c];
            Assert.True(src.Nodes[child].IsLive);
            Assert.Equal(small, src.Nodes[child].Parent);
        }
        // The large part is not read, though the small one refers into it.
        Assert.False(src.Nodes.Holds(big.Index) && src.Nodes[big.Index].IsLive);

        // Every block read, it is the whole source.
        for (int b = 0; b < open.Index.Length; b++) Assert.Equal(BlockRead.Read, open.ReadBlock(b));
        Assert.Equal(SourceHash.Of(in file), SourceHash.Of(in open.File));
        Assert.Equal(open.File.Src.Root, open.File.Src.Nodes[small.Index].Parent);
    }

    [Fact]
    public void A_block_whose_bytes_changed_is_damaged_and_nothing_of_it_is_read()
    {
        SourceFile file = Module(out NodeId big, out _, out _);
        byte[] bytes = SourceWrite.ToBlocks(in file);
        BlockedSource open = SourceRead.OpenBlocks(bytes);
        int block = open.BlockOf(big);
        bytes[open.Index[block].Offset + open.Index[block].Length - 1] ^= 0xFF;

        Assert.Equal(BlockRead.Damaged, open.ReadBlock(block));
        Assert.False(open.IsRead(block));
        Assert.False(open.File.Src.Nodes.Holds(big.Index) && open.File.Src.Nodes[big.Index].IsLive);
    }

    static int Count(byte[] bytes, SectionId id)
    {
        SectionSpan[] spans = null;
        int count = SourceRead.Sections(bytes, ref spans);
        int found = 0;
        for (int i = 0; i < count; i++) if (spans[i].Id == (uint)id) found++;
        return found;
    }

    [Fact]
    public void A_save_appends_only_the_blocks_that_changed_and_the_file_reads_as_the_edited_graph()
    {
        string path = Path.Combine(Path.GetTempPath(), "blocks-" + Guid.NewGuid().ToString("N") + ".ss");
        try
        {
            Module(out _, out NodeId small, out _);
            SourceFile written = Module(out _, out _, out _);
            File.WriteAllBytes(path, SourceWrite.ToBlocks(in written));
            long before = new FileInfo(path).Length;

            SourceFile file = SourceRead.FromBytes(File.ReadAllBytes(path));
            NodeId statement = new NodeId(file.Src.Children[file.Src.Nodes[small.Index].ChildOffset]);
            SourceBuild.SetPayload(ref file.Src, statement, BitConverter.GetBytes(12345));
            Assert.True(SourceWrite.Replace(ref file, path, out string refusal), refusal);

            byte[] after = File.ReadAllBytes(path);
            // The small parts' shared block and an index, and nothing of the large part or the header.
            Assert.Equal(4, Count(after, SectionId.Block));
            Assert.Equal(2, Count(after, SectionId.Index));
            Assert.Equal(1, Count(after, SectionId.Outline));
            Assert.True(after.Length - before < before / 2);

            SourceFile back = SourceRead.FromBytes(after);
            Assert.Equal(SourceHash.Of(in file), SourceHash.Of(in back));
            Assert.Equal(12345, BitConverter.ToInt32(SourceWalk.Payload(in back.Src, statement)));
            Assert.True(SourceRead.Verify(path, out _, out _));
            Assert.Equal(file.Digest, SourceRead.DigestOf(path));

            BlockedSource open = SourceRead.OpenBlocks(after);
            Assert.Equal(BlockRead.Read, open.ReadBlock(open.BlockOf(small)));
            Assert.Equal(12345, BitConverter.ToInt32(SourceWalk.Payload(in open.File.Src, statement)));

            // A second save of the same state appends an index alone, and the file stays whole.
            Assert.True(SourceWrite.Replace(ref back, path, out refusal), refusal);
            Assert.Equal(4, Count(File.ReadAllBytes(path), SectionId.Block));
            Assert.True(SourceRead.Verify(path, out _, out _));
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void A_save_whose_names_changed_writes_the_file_whole_in_blocks_with_no_dead_ones()
    {
        string path = Path.Combine(Path.GetTempPath(), "blocks-" + Guid.NewGuid().ToString("N") + ".ss");
        try
        {
            SourceFile written = Module(out _, out _, out _);
            File.WriteAllBytes(path, SourceWrite.ToBlocks(in written));
            SourceFile file = SourceRead.FromBytes(File.ReadAllBytes(path));
            KindId note = KindTable.Intern(ref file.Table, new QualifiedName(Library, 9, "note"));
            SourceBuild.AddChild(ref file.Src, file.Src.Root, note);
            Assert.True(SourceWrite.Replace(ref file, path, out string refusal), refusal);

            byte[] after = File.ReadAllBytes(path);
            Assert.Equal(SourceWrite.BlocksMajor, BitConverter.ToUInt16(after, 8));
            Assert.Equal(1, Count(after, SectionId.Index));
            Assert.Equal(SourceHash.Of(in file), SourceHash.Of(SourceRead.FromBytes(after)));
            Assert.True(SourceRead.Verify(path, out _, out _));
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void A_partial_copy_names_the_part_it_lacks_and_reads_whole_once_the_block_is_fetched()
    {
        string path = Path.Combine(Path.GetTempPath(), "blocks-" + Guid.NewGuid().ToString("N") + ".ss");
        try
        {
            SourceFile file = Module(out NodeId big, out NodeId small, out _);
            BlockedSource whole = SourceRead.OpenBlocks(SourceWrite.ToBlocks(in file));
            int lacking = whole.BlockOf(big);
            File.WriteAllBytes(path, SourceWrite.ToBlocks(in file, b => b != lacking));

            byte[] partial = File.ReadAllBytes(path);
            BlockedSource open = SourceRead.OpenBlocks(partial);
            Assert.Equal("draw", open.Outline[0].Label);
            Assert.False(open.Index[lacking].Held);
            Assert.Equal(BlockRead.NotHeld, open.ReadBlock(lacking));
            Assert.Equal(BlockRead.Read, open.ReadBlock(open.BlockOf(small)));
            Assert.Throws<FormatCorruptException>(() => SourceRead.FromBytes(partial));
            Assert.True(SourceRead.Verify(path, out _, out _));

            // Bytes that are not the block are refused, and the block itself is appended.
            Assert.False(SourceWrite.AppendBlock(path, lacking, whole.BytesOf(open.BlockOf(small)), out string refusal));
            Assert.Contains("another hash", refusal);
            Assert.True(SourceWrite.AppendBlock(path, lacking, whole.BytesOf(lacking), out refusal), refusal);

            SourceFile back = SourceRead.FromBytes(File.ReadAllBytes(path));
            Assert.Equal(SourceHash.Of(in file), SourceHash.Of(in back));
            Assert.True(SourceRead.Verify(path, out _, out _));
            Assert.False(SourceWrite.AppendBlock(path, lacking, whole.BytesOf(lacking), out refusal));
        }
        finally
        {
            File.Delete(path);
        }
    }

    static readonly ContentHash Version = ContentHash.Of(new byte[] { 1, 0, 4 });

    /// <summary>The module, with a version for its library and one field's description.</summary>
    static SourceFile Described(out KindTable shapes)
    {
        SourceFile file = Module(out _, out _, out _);
        file.LibraryVersions = new() { [Library] = Version };
        file.Descriptions = new()
        {
            new FieldDescription
            {
                Owner = new QualifiedName(Library, 3, "statement"), Field = new FieldIdentity(Library, 30),
                Unit = "px", Texts = new[] { ("en", "How far it goes"), ("da", "Hvor langt den går") },
            },
        };
        shapes = KindTable.Clone(in file.Table);
        return file;
    }

    [Fact]
    public void One_graph_saved_at_each_level_has_one_content_hash_and_each_holds_more_than_the_one_before()
    {
        SourceFile file = Described(out KindTable known);
        ContentHash expected = SourceHash.Of(in file);
        var shapes = new ShapeSource { Known = known };

        int size = 0;
        foreach (Described level in new[] { Format.Described.Sealed, Format.Described.ByReference, Format.Described.Shapes, Format.Described.Everything })
        {
            file.Described = level;
            byte[] bytes = SourceWrite.ToBlocks(in file);
            Assert.True(bytes.Length > size, level + " holds more than the level before it");
            size = bytes.Length;

            SourceFile back = SourceRead.FromBytes(bytes, shapes);
            Assert.Equal(level, back.Described);
            Assert.Equal(expected, SourceHash.Of(in back));
            Assert.Equal(level == Format.Described.Sealed ? 0 : 1, Count(bytes, SectionId.Pins));
            Assert.Equal(level is Format.Described.Shapes or Format.Described.Everything ? 1 : 0, Count(bytes, SectionId.Schemas));
        }
        SourceFile everything = SourceRead.FromBytes(SourceWrite.ToBlocks(in file));
        Assert.Equal("px", everything.Descriptions[0].Unit);
        Assert.Equal("Hvor langt den går", everything.Descriptions[0].Texts[1].Text);
        Assert.Equal(Version, everything.LibraryVersions[Library]);

        // A save at another level that leaves a section out writes the file whole.
        string path = Path.Combine(Path.GetTempPath(), "levels-" + Guid.NewGuid().ToString("N") + ".ss");
        try
        {
            File.WriteAllBytes(path, SourceWrite.ToBlocks(in file));
            SourceFile opened = SourceRead.FromBytes(File.ReadAllBytes(path));
            opened.Described = Format.Described.Sealed;
            Assert.True(SourceWrite.Replace(ref opened, path, out string refusal), refusal);
            byte[] sealedBytes = File.ReadAllBytes(path);
            Assert.Equal(0, Count(sealedBytes, SectionId.Schemas));
            Assert.Equal(expected, SourceHash.Of(SourceRead.FromBytes(sealedBytes, shapes)));
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void A_file_that_holds_its_shapes_by_hash_is_refused_with_the_kind_named_unless_a_shape_hashes_the_same()
    {
        SourceFile file = Described(out KindTable known);
        ContentHash expected = SourceHash.Of(in file);
        file.Described = Format.Described.Sealed;
        byte[] sealedBytes = SourceWrite.ToBlocks(in file);
        file.Described = Format.Described.ByReference;
        byte[] pinned = SourceWrite.ToBlocks(in file);

        // The program's statement is wider than the file's.
        KindTable changed = KindTable.Clone(in known);
        KindId statement = KindTable.Lookup(in changed, new QualifiedName(Library, 3, "statement"));
        KindTable.DefineSchema(ref changed, statement, StructuralFact.None, PayloadFormat.One(PayloadScalar.I64));

        Assert.Throws<ShapeRefusedException>(() => SourceRead.FromBytes(sealedBytes));
        var refused = Assert.Throws<ShapeRefusedException>(() => SourceRead.FromBytes(sealedBytes, new ShapeSource { Known = changed }));
        Assert.Equal("statement", refused.Kind.Name);
        Assert.Contains("statement", refused.Message);

        // By reference, the shape comes from the library at the version the file pins.
        bool fetched = false;
        var shapes = new ShapeSource
        {
            Known = changed,
            Fetch = (SourceId library, ContentHash version, out KindTable table) =>
            {
                fetched = true;
                table = known;
                return library == Library && version.Equals(Version);
            },
        };
        Assert.Equal(expected, SourceHash.Of(SourceRead.FromBytes(pinned, shapes)));
        Assert.True(fetched);
        Assert.Throws<ShapeRefusedException>(() => SourceRead.FromBytes(sealedBytes, shapes));
        shapes.Fetch = (SourceId library, ContentHash version, out KindTable table) => { table = default; return false; };
        Assert.Throws<ShapeRefusedException>(() => SourceRead.FromBytes(pinned, shapes));
    }

    [Fact]
    public void A_compressed_file_is_smaller_and_reads_one_part_alone_as_the_uncompressed_file_does()
    {
        SourceFile file = Module(out NodeId big, out NodeId small, out _);
        byte[] plain = SourceWrite.ToBlocks(in file);
        file.Use(SaveSettings.Sharing);
        byte[] compressed = SourceWrite.ToBlocks(in file);
        Assert.True(compressed.Length < plain.Length);
        Assert.Equal(SourceHash.Of(in file), SourceHash.Of(SourceRead.FromBytes(compressed)));

        BlockedSource a = SourceRead.OpenBlocks(plain);
        BlockedSource b = SourceRead.OpenBlocks(compressed);
        int block = b.BlockOf(big);
        Assert.NotEqual(0, b.Index[block].Codec);
        Assert.Equal(BlockRead.Read, a.ReadBlock(a.BlockOf(big)));
        Assert.Equal(BlockRead.Read, b.ReadBlock(block));
        ReadOnlySpan<long> statements = SourceWalk.Children(in b.File.Src, big);
        Assert.Equal(100, statements.Length);
        Assert.Equal(SourceWalk.Children(in a.File.Src, big).ToArray(), statements.ToArray());
        foreach (long s in statements)
        {
            Assert.Equal(SourceWalk.Payload(in a.File.Src, new NodeId(s)).ToArray(), SourceWalk.Payload(in b.File.Src, new NodeId(s)).ToArray());
        }
        Assert.False(b.File.Src.Nodes.Holds(SourceWalk.Children(in file.Src, small)[0]) && b.File.Src.IsLive(new NodeId(SourceWalk.Children(in file.Src, small)[0])));

        // A compacted save writes the file whole, with no dead blocks.
        string path = Path.Combine(Path.GetTempPath(), "compressed-" + Guid.NewGuid().ToString("N") + ".ss");
        try
        {
            File.WriteAllBytes(path, compressed);
            SourceFile opened = SourceRead.FromBytes(File.ReadAllBytes(path));
            opened.Use(SaveSettings.Sharing);
            SourceBuild.SetPayload(ref opened.Src, new NodeId(statements[0]), BitConverter.GetBytes(4242));
            Assert.True(SourceWrite.Replace(ref opened, path, out string refusal), refusal);
            byte[] after = File.ReadAllBytes(path);
            Assert.Equal(1, Count(after, SectionId.Index));
            Assert.Equal(3, Count(after, SectionId.Block));
            Assert.True(SourceRead.Verify(path, out _, out _));
            Assert.Equal(SourceHash.Of(in opened), SourceHash.Of(SourceRead.FromBytes(after)));
        }
        finally
        {
            File.Delete(path);
        }
    }

    static byte[] Pixels(int length)
    {
        var bytes = new byte[length];
        for (int i = 0; i < length; i++) bytes[i] = (byte)(i * 7 + (i >> 9));
        return bytes;
    }

    /// <summary>The module with a picture of <paramref name="length"/> bytes in its small part, cut in pieces of 64 KiB.</summary>
    static SourceFile Pictured(out NodeId picture, out NodeId small, int length)
    {
        SourceFile file = Module(out _, out small, out _);
        KindId image = KindTable.Intern(ref file.Table, new QualifiedName(Library, 6, "image"));
        KindTable.DefineSchema(ref file.Table, image, StructuralFact.None, PayloadFormat.Opaque);
        picture = SourceBuild.AddChild(ref file.Src, small, image);
        SourceBuild.SetPayload(ref file.Src, picture, Pixels(length));
        file.PieceBytes = 1 << 16;
        return file;
    }

    static byte[] PayloadOf(in Source src, NodeId node)
    {
        var bytes = new byte[SourceWalk.PayloadLength(in src, node)];
        SourceWalk.ReadPayload(in src, node, 0, bytes);
        return bytes;
    }

    [Fact]
    public void A_payload_larger_than_a_blocks_share_lies_in_pieces_and_an_edit_appends_only_the_piece_it_changed()
    {
        string path = Path.Combine(Path.GetTempPath(), "pieces-" + Guid.NewGuid().ToString("N") + ".ss");
        try
        {
            SourceFile file = Pictured(out NodeId picture, out NodeId small, 300_000);
            byte[] bytes = SourceWrite.ToBlocks(in file);
            Assert.Equal(3 + 5, Count(bytes, SectionId.Block));
            Assert.Equal(SourceHash.Of(in file), SourceHash.Of(SourceRead.FromBytes(bytes)));
            File.WriteAllBytes(path, bytes);

            SourceFile opened = SourceRead.FromBytes(File.ReadAllBytes(path));
            var removed = new byte[1];
            SourceBuild.Splice(ref opened.Src, picture, 200_000, 1, new byte[] { 0xEE }, removed, out _);
            Assert.True(SourceWrite.Replace(ref opened, path, out string refusal), refusal);

            // The piece that changed, and neither the other pieces nor the block of the picture's node.
            byte[] after = File.ReadAllBytes(path);
            Assert.Equal(3 + 5 + 1, Count(after, SectionId.Block));
            Assert.True(after.Length - bytes.Length < 70_000);
            byte[] edited = Pixels(300_000);
            edited[200_000] = 0xEE;
            SourceFile back = SourceRead.FromBytes(after);
            Assert.Equal(edited, PayloadOf(in back.Src, picture));
            Assert.Equal(SourceHash.Of(in opened), SourceHash.Of(in back));
            Assert.True(SourceRead.Verify(path, out _, out _));

            // The footer finds the last index from the end, and a block read alone brings its payload's pieces.
            SectionSpan[] spans = null;
            int sections = SourceRead.Sections(after, ref spans);
            long lastIndex = -1;
            for (int i = 0; i < sections; i++) if (spans[i].Id == (uint)SectionId.Index) lastIndex = spans[i].At;
            using (var stream = new MemoryStream(after, writable: false))
            {
                Assert.Equal(lastIndex, SourceRead.IndexAt(stream));
            }
            BlockedSource open = SourceRead.OpenBlocks(after);
            Assert.Equal(BlockRead.Read, open.ReadBlock(open.BlockOf(small)));
            Assert.Equal(edited, PayloadOf(in open.File.Src, picture));
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void A_mapped_payload_in_pieces_stays_in_the_file_and_a_byte_edited_takes_one_page()
    {
        string path = Path.Combine(Path.GetTempPath(), "pieces-" + Guid.NewGuid().ToString("N") + ".ss");
        try
        {
            SourceFile file = Pictured(out NodeId picture, out _, 300_000);
            File.WriteAllBytes(path, SourceWrite.ToBlocks(in file));
            byte[] onDisk = File.ReadAllBytes(path);

            SourceFile mapped = SourceRead.FromFile(path, chunkBytes: 1 << 12);
            try
            {
                long address = mapped.Src.Nodes[picture.Index].PayloadOffset;
                Assert.NotNull(mapped.Src.Blob[Source.SegmentOf(address)].PieceAt);
                Assert.Equal(0L, Source.PatchedBytes(in mapped.Src, address));
                Assert.Equal(Pixels(300_000), PayloadOf(in mapped.Src, picture));

                SourceBuild.Splice(ref mapped.Src, picture, 200_000, 1, new byte[] { 0xEE }, new byte[1], out _);
                Assert.Equal((long)Source.DefaultPageBytes, Source.PatchedBytes(in mapped.Src, mapped.Src.Nodes[picture.Index].PayloadOffset));
                Assert.Equal(0xEE, PayloadOf(in mapped.Src, picture)[200_000]);
                Assert.Equal(onDisk, File.ReadAllBytes(path));
            }
            finally
            {
                SourceFile.Close(ref mapped);
            }
        }
        finally
        {
            File.Delete(path);
        }
    }

    [Fact]
    public void A_source_of_major_six_reads_as_before_and_has_no_blocks_to_open()
    {
        SourceFile file = Module(out _, out _, out _);
        byte[] six = SourceWrite.ToBytes(in file);
        Assert.Equal(6, BitConverter.ToUInt16(six, 8));
        Assert.Equal(SourceHash.Of(in file), SourceHash.Of(SourceRead.FromBytes(six)));
        Assert.Throws<FormatCorruptException>(() => SourceRead.OpenBlocks(six));
    }
}
