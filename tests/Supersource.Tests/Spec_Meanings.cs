using System;
using Supersource.Format;
using Supersource.Kinds;
using Supersource.Rules;
using Xunit;

namespace Supersource.Format.Tests;

/// <summary>
/// A kind's shape says what its fields mean beyond where their bytes lie: who each field is, whether
/// an integer stands for 0 to 1, the named values it may hold, its default, its range, and which of a
/// header's fields hold a grid's dimensions. A file carries them in a section of its own, so a reader
/// without the kind's software shows a choice by its name and a build that predates the section keeps it.
/// </summary>
public class Spec_Meanings
{
    static readonly SourceId Library = new SourceId(0x104, 0x1);
    static readonly SourceId Declares = new SourceId(0x104, 0x2);

    /// <summary>A layer: opacity a unorm8 defaulting to 255, a blend of three choices, and an offset in -4096..4096 inside two records.</summary>
    static PayloadFormat Layer()
    {
        FieldMeaning opacity = new FieldMeaning
        {
            Identity = new FieldIdentity(Declares, 11),
            Normalised = true,
            Default = new byte[] { 255 },
        };
        FieldMeaning blend = new FieldMeaning
        {
            Identity = new FieldIdentity(Declares, 12),
            Choices = new[]
            {
                PayloadChoice.Of(0, "Normal", new FieldIdentity(Declares, 21)),
                PayloadChoice.Of(1, "Multiply", new FieldIdentity(Declares, 22)),
                PayloadChoice.Of(2, "Screen", new FieldIdentity(Declares, 23)),
            },
            Default = new byte[] { 0 },
        };
        FieldMeaning offset = new FieldMeaning
        {
            Identity = new FieldIdentity(Declares, 13),
            Within = new[] { new FieldIdentity(Declares, 30), new FieldIdentity(Declares, 31) },
            Least = BitConverter.GetBytes(-4096),
            Greatest = BitConverter.GetBytes(4096),
        };
        return PayloadFormat.One(PayloadElement.Of(8,
            PayloadField.Of("opacity", PayloadScalar.U8, 0).With(opacity),
            PayloadField.Of("blend", PayloadScalar.U8, 1).With(blend),
            PayloadField.Of("offset", PayloadScalar.I32, 4).With(offset)));
    }

    /// <summary>Pixels after a header whose width and height are the grid's dimensions.</summary>
    static PayloadFormat Pixels()
    {
        PayloadElement header = PayloadElement.Of(8,
            PayloadField.Of("width", PayloadScalar.I32, 0),
            PayloadField.Of("height", PayloadScalar.I32, 4));
        PayloadElement pixel = PayloadElement.Of(4,
            PayloadField.Of("rgba", PayloadScalar.U8, 0, 4).With(new FieldMeaning { Normalised = true }));
        return PayloadFormat.Many(pixel, header).By(0, 1);
    }

    static SourceFile Picture(out NodeId layer, out NodeId pixels)
    {
        SourceFile file = SourceFile.Create(16);
        file.Src.Identity = new SourceId(0x104, 0x3);
        KindId picture = KindTable.Intern(ref file.Table, new QualifiedName(Library, 1, "picture"));
        KindId layerKind = KindTable.Intern(ref file.Table, new QualifiedName(Library, 2, "layer"));
        KindId pixelsKind = KindTable.Intern(ref file.Table, new QualifiedName(Library, 3, "pixels"));
        KindId guide = KindTable.Intern(ref file.Table, new QualifiedName(Library, 4, "guide"));
        KindTable.DefineSchema(ref file.Table, picture, StructuralFact.ChildOrderSignificant, PayloadFormat.None);
        KindTable.DefineSchema(ref file.Table, layerKind, StructuralFact.None, Layer());
        KindTable.DefineSchema(ref file.Table, pixelsKind, StructuralFact.None, Pixels());
        KindTable.DefineSchema(ref file.Table, guide, StructuralFact.EditingOnly, PayloadFormat.None);

        NodeId root = SourceBuild.AddRoot(ref file.Src, picture);
        layer = SourceBuild.AddChild(ref file.Src, root, layerKind);
        SourceBuild.SetPayload(ref file.Src, layer, new byte[] { 128, 1, 0, 0, 16, 0, 0, 0 });
        pixels = SourceBuild.AddChild(ref file.Src, layer, pixelsKind);
        byte[] grid = new byte[8 + 2 * 3 * 4];
        BitConverter.GetBytes(2).CopyTo(grid, 0);
        BitConverter.GetBytes(3).CopyTo(grid, 4);
        SourceBuild.SetPayload(ref file.Src, pixels, grid);
        SourceBuild.AddChild(ref file.Src, root, guide);
        return file;
    }

    static KindSchema SchemaNamed(in SourceFile file, ulong number)
    {
        return KindTable.SchemaOf(in file.Table, KindTable.Lookup(in file.Table, new QualifiedName(Library, number, null)));
    }

    [Fact]
    public void Every_meaning_is_written_and_read_back_the_same()
    {
        SourceFile file = Picture(out _, out _);
        SourceFile back = SourceRead.FromBytes(SourceWrite.ToBytes(in file));

        Assert.Equal(Layer(), SchemaNamed(in back, 2).Payload);
        // The offset lies inside two records, and keeps their identities, outermost first.
        Assert.Equal(new FieldIdentity(Declares, 31), SchemaNamed(in back, 2).Payload.Element.Fields[2].Meaning.Within[1]);
        Assert.Equal(Pixels(), SchemaNamed(in back, 3).Payload);
        Assert.True(SchemaNamed(in back, 4).EditingOnly);
        Assert.Equal(SourceHash.Of(in file), SourceHash.Of(in back));
    }

    [Fact]
    public void A_reader_without_the_family_sees_the_names_and_the_grid()
    {
        SourceFile back = SourceRead.FromBytes(SourceWrite.ToBytes(Picture(out _, out _)));

        Assert.Equal(
            "one {opacity unorm8 @0 = 255, blend u8 @1 {Normal = 0, Multiply = 1, Screen = 2} = 0, offset i32 @4 in -4096..4096} 8",
            SchemaNamed(in back, 2).Payload.ToString());
        Assert.Equal(
            "many {rgba unorm8×4 @0} 4 by (width, height) after {width i32 @0, height i32 @4} 8",
            SchemaNamed(in back, 3).Payload.ToString());
    }

    [Fact]
    public void A_file_with_meanings_is_minor_one_and_one_without_is_written_as_before()
    {
        byte[] with = SourceWrite.ToBytes(Picture(out _, out _));
        Assert.Equal(1, BitConverter.ToUInt16(with, 10));

        SourceFile plain = SourceFile.Create(4);
        KindId k = KindTable.Intern(ref plain.Table, new QualifiedName(Library, 9, "plain"));
        KindTable.DefineSchema(ref plain.Table, k, StructuralFact.None, PayloadFormat.One(PayloadScalar.I32));
        SourceBuild.AddRoot(ref plain.Src, k);

        byte[] without = SourceWrite.ToBytes(in plain);
        Assert.Equal(0, BitConverter.ToUInt16(without, 10));

        SectionSpan[] spans = null;
        int count = SourceRead.Sections(without, ref spans);
        for (int i = 0; i < count; i++)
        {
            Assert.NotEqual((uint)SectionId.Meanings, spans[i].Id);
        }
    }

    [Fact]
    public void Meanings_whose_schema_changed_since_are_left_out()
    {
        // An older build that rewrote the layer's schema keeps the meanings as bytes. Here the blend
        // field became signed, so what they say may no longer hold, and a reader drops them.
        SourceFile file = Picture(out _, out _);
        byte[] bytes = SourceWrite.ToBytes(in file);

        SectionSpan[] spans = null;
        int count = SourceRead.Sections(bytes, ref spans);
        int schemas = -1;
        for (int i = 0; i < count; i++)
        {
            if (spans[i].Id == (uint)SectionId.Schemas)
            {
                schemas = (int)spans[i].At;
            }
        }
        int blend = IndexOf(bytes, schemas, "blend"u8) + "blend".Length;
        Assert.Equal((byte)PayloadScalar.U8, bytes[blend]);
        bytes[blend] = (byte)PayloadScalar.I8;

        SourceFile back = SourceRead.FromBytes(bytes);
        PayloadFormat layer = SchemaNamed(in back, 2).Payload;
        Assert.False(layer.HasMeanings);
        Assert.Equal(PayloadScalar.I8, layer.Element.Fields[1].Type);
        Assert.True(SchemaNamed(in back, 3).Payload.HasMeanings, "the pixels' schema did not change");
    }

    static int IndexOf(byte[] bytes, int from, ReadOnlySpan<byte> what)
    {
        int at = bytes.AsSpan(from).IndexOf(what);
        Assert.True(at >= 0);
        return from + at;
    }

    [Theory]
    [InlineData(1, 7, "none of its choices")]
    [InlineData(5, 0x40, "above its greatest")]
    public void A_value_no_choice_names_or_outside_its_range_is_reported(int at, byte value, string said)
    {
        SourceFile file = Picture(out NodeId layer, out _);
        byte[] payload = new byte[] { 128, 1, 0, 0, 16, 0, 0, 0 };
        payload[at] = value;
        SourceBuild.SetPayload(ref file.Src, layer, payload);

        RuleSet rules = RuleSet.Create();
        RuleSet.Add(ref rules, StockRule.PayloadMatchesTheSchema, Severity.Warn);
        RuleViolation[] found = null;
        int count = RuleSet.Run(in rules, in file.Src, in file.Table, ref found);

        Assert.Equal(1, count);
        Assert.Equal(layer, found[0].Node);
        Assert.Contains(said, found[0].Message);
    }

    [Fact]
    public void A_grid_whose_elements_are_not_its_dimensions_multiplied_is_reported()
    {
        SourceFile file = Picture(out _, out NodeId pixels);
        byte[] grid = new byte[8 + 5 * 4];
        BitConverter.GetBytes(2).CopyTo(grid, 0);
        BitConverter.GetBytes(3).CopyTo(grid, 4);
        SourceBuild.SetPayload(ref file.Src, pixels, grid);

        RuleSet rules = RuleSet.Create();
        RuleSet.Add(ref rules, StockRule.PayloadMatchesTheSchema, Severity.Warn);
        RuleViolation[] found = null;
        int count = RuleSet.Run(in rules, in file.Src, in file.Table, ref found);

        Assert.Equal(1, count);
        Assert.Contains("grid of 6 elements and carries 5", found[0].Message);
    }

    [Fact]
    public void Meanings_change_the_content_hash_and_a_source_without_them_keeps_its_own()
    {
        SourceFile with = Picture(out _, out _);
        SourceFile without = Picture(out _, out _);
        KindId layer = KindTable.Lookup(in without.Table, new QualifiedName(Library, 2, null));
        PayloadFormat bare = Layer();
        bare.Element.Fields = (PayloadField[])bare.Element.Fields.Clone();
        for (int i = 0; i < bare.Element.Fields.Length; i++)
        {
            bare.Element.Fields[i].Meaning = null;
        }
        KindId pixels = KindTable.Lookup(in without.Table, new QualifiedName(Library, 3, null));
        PayloadFormat plainPixels = PayloadFormat.Many(PayloadElement.Of(4, PayloadField.Of("rgba", PayloadScalar.U8, 0, 4)),
            Pixels().Header);
        KindTable.DefineSchema(ref without.Table, layer, StructuralFact.None, bare);
        KindTable.DefineSchema(ref without.Table, pixels, StructuralFact.None, plainPixels);

        Assert.NotEqual(SourceHash.Of(in with), SourceHash.Of(in without));
        Assert.True(SchemaNamed(in with, 2).Payload.SameLayout(SchemaNamed(in without, 2).Payload));
    }
}
