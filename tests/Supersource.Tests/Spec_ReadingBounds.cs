using System;
using System.Collections.Generic;
using Supersource.Format;
using Xunit;

namespace Supersource.Format.Tests;

/// <summary>
/// Reading bytes from a stranger costs what the bytes justify. Every count a file states is checked
/// against the bytes left in its section before memory is taken for it, so a small file that claims
/// many names, runs, children or bytes is refused at once. The one cost the bytes do not bound is the
/// table of ids, about a byte for every eight ids the file says it has handed out, since a source
/// edited for weeks holds far more ids than nodes (DOCS.md, "In-memory storage").
/// </summary>
public class Spec_ReadingBounds
{
    const ushort Major = 6;

    static void UVar(List<byte> to, ulong value)
    {
        while (value >= 0x80)
        {
            to.Add((byte)(value | 0x80));
            value >>= 7;
        }
        to.Add((byte)value);
    }

    static void U32(List<byte> to, uint value)
    {
        to.AddRange(BitConverter.GetBytes(value));
    }

    static List<byte> Identity(ulong nextId)
    {
        List<byte> s = new List<byte>();
        s.AddRange(BitConverter.GetBytes(1UL));
        s.AddRange(BitConverter.GetBytes(2UL));
        UVar(s, 0);          // the root, id 0, as a signed varint
        UVar(s, nextId);
        return s;
    }

    /// <summary>One library and one kind, `k`, with the identity made from its name.</summary>
    static List<byte> KindNames(ulong claimedNames = 1)
    {
        List<byte> s = new List<byte>();
        UVar(s, 1);
        s.AddRange(BitConverter.GetBytes(3UL));
        s.AddRange(BitConverter.GetBytes(4UL));
        UVar(s, claimedNames);
        UVar(s, 0);          // library slot
        UVar(s, 0);          // a number made from the label
        UVar(s, 1);
        s.Add((byte)'k');
        return s;
    }

    static List<byte> NoNames()
    {
        List<byte> s = new List<byte>();
        UVar(s, 0);
        UVar(s, 0);
        return s;
    }

    /// <summary>The root alone, of kind `k`, whose payload, children and references are what the caller says.</summary>
    static List<byte> Nodes(ulong runs = 1, ulong payloadLength = 0, ulong children = 0, ulong references = 0)
    {
        List<byte> s = new List<byte>();
        UVar(s, runs);
        UVar(s, 0);          // the run starts at id 0
        UVar(s, 1);          // and holds one node
        UVar(s, (1UL << 1) | 1);   // kind slot 0 plus one, with its payload length written
        UVar(s, payloadLength);
        UVar(s, children);
        UVar(s, references);
        return s;
    }

    static byte[] File(List<byte> identity, List<byte> kinds, List<byte> nodes)
    {
        List<byte> f = new List<byte>();
        f.AddRange(SourceWrite.Magic);
        f.AddRange(BitConverter.GetBytes(Major));
        f.AddRange(BitConverter.GetBytes((ushort)0));
        U32(f, 4);
        Section(f, SectionId.Identity, identity);
        Section(f, SectionId.KindNames, kinds);
        Section(f, SectionId.RelationNames, NoNames());
        Section(f, SectionId.Nodes, nodes);
        return f.ToArray();
    }

    static void Section(List<byte> f, SectionId id, List<byte> content)
    {
        U32(f, (uint)id);
        f.AddRange(BitConverter.GetBytes((ulong)content.Count));
        f.AddRange(content);
    }

    /// <summary>Reads the bytes and answers the memory reading took, or -1 when the file was refused.</summary>
    static long Taken(byte[] bytes)
    {
        long before = GC.GetAllocatedBytesForCurrentThread();
        bool read = SourceRead.TryFromBytes(bytes, out _, out _);
        long after = GC.GetAllocatedBytesForCurrentThread();
        return read ? after - before : -1;
    }

    /// <summary>What reading a file of this many bytes and ids may take: a fixed start, a small factor of its bytes, and the table of ids.</summary>
    static long Allowed(byte[] bytes, long ids)
    {
        return (1L << 20) + 64L * bytes.Length + ids / 8;
    }

    [Fact]
    public void A_small_honest_file_reads_within_its_bound()
    {
        byte[] bytes = File(Identity(1), KindNames(), Nodes());
        long taken = Taken(bytes);
        Assert.True(taken >= 0, "the file should read");
        Assert.True(taken <= Allowed(bytes, 1), "reading took " + taken + " bytes");
    }

    [Theory]
    [InlineData("names")]
    [InlineData("runs")]
    [InlineData("children")]
    [InlineData("references")]
    [InlineData("payload")]
    public void A_count_the_bytes_cannot_hold_is_refused_before_memory_is_taken(string claim)
    {
        const ulong huge = 1UL << 30;
        byte[] bytes = claim switch
        {
            "names" => File(Identity(1), KindNames(huge), Nodes()),
            "runs" => File(Identity(1), KindNames(), Nodes(runs: huge)),
            "children" => File(Identity(1), KindNames(), Nodes(children: huge)),
            "references" => File(Identity(1), KindNames(), Nodes(references: huge)),
            _ => File(Identity(1), KindNames(), Nodes(payloadLength: huge)),
        };

        long before = GC.GetAllocatedBytesForCurrentThread();
        Assert.False(SourceRead.TryFromBytes(bytes, out _, out string problem));
        long taken = GC.GetAllocatedBytesForCurrentThread() - before;

        Assert.Contains("claims", problem);
        Assert.True(taken <= Allowed(bytes, 1), claim + ": refusing took " + taken + " bytes");
    }

    [Fact]
    public void The_ids_a_file_has_handed_out_cost_about_a_byte_for_every_eight()
    {
        // One node, and the most ids a source can have handed out: a source whose every other node
        // was deleted. Its bytes are few, and its table of ids is the one cost they do not bound.
        const long ids = int.MaxValue;
        byte[] bytes = File(Identity((ulong)ids), KindNames(), Nodes());

        long taken = Taken(bytes);
        Assert.True(taken >= 0, "the file should read");
        Assert.True(taken <= Allowed(bytes, ids), "reading took " + taken + " bytes");
    }

    [Fact]
    public void More_ids_than_a_source_can_hold_are_refused()
    {
        byte[] bytes = File(Identity((ulong)int.MaxValue + 1), KindNames(), Nodes());
        Assert.False(SourceRead.TryFromBytes(bytes, out _, out string problem));
        Assert.Contains("ids", problem);
    }
}
