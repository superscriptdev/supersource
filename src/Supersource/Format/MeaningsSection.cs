using System;
using System.Security.Cryptography;
using System.Text;
using Supersource.Kinds;

namespace Supersource.Format;

/// <summary>
/// What the schemas' fields mean beyond where their bytes lie: each field's identity, whether an
/// integer stands for 0 to 1, its named values, its default and its range, and which of a header's
/// fields hold a grid's dimensions. A section of its own beside <see cref="SchemaSection"/>, so a
/// build that predates it keeps it as bytes and writes it back unchanged.
///
/// An entry names its kind or relation by identity, never by a slot of the name tables, which an
/// older build may write in another order. It carries the first eight bytes of a SHA-256 of the
/// format it extends, as the schema section lays it out, and a reader leaves out an entry whose
/// format has changed since, which an older build that rewrote the schema may have done.
///
/// <code>
/// uvar entryCount · (uvar entryLength · entry)*
/// entry    u8 target (0 kind, 1 relation) · u64 libraryHi · u64 libraryLo · uvar number · u64 layout
///          uvar dimensionCount · uvar headerField*
///          uvar meaningCount · meaning*
/// meaning  u8 part (0 element, 1 header) · uvar field · u8 has
///          has 1:  identity
///          has 64: uvar steps · identity*, the record fields it lies inside, outermost first, after the identity
///          has 2:  the integer stands for 0 to 1
///          has 4:  uvar choiceCount · (svar value · uvar nameLength · name · u8 identified · identity?)*
///          has 8:  the default, as many bytes as the field covers
///          has 16: the least value, as many bytes as one scalar
///          has 32: the greatest value, likewise
/// identity u64 sourceHi · u64 sourceLo · uvar node
/// </code>
///
/// An entry is framed by its length, so a reader skips what a later build added to an entry, and the
/// reader of sources in Superscript finds each one without reading its parts.
/// </summary>
static class MeaningsSection
{
    const byte Identified = 1;
    const byte Normalised = 2;
    const byte Choices = 4;
    const byte Default = 8;
    const byte Least = 16;
    const byte Greatest = 32;
    const byte Inside = 64;

    /// <summary>Whether any kind or relation the file names says more than its layout.</summary>
    public static bool Any(in KindTable table, int[] kindOrder, int[] relationOrder)
    {
        for (int i = 0; i < kindOrder.Length; i++)
        {
            KindId kind = new KindId(kindOrder[i]);
            if (KindTable.HasSchema(in table, kind) && KindTable.SchemaOf(in table, kind).Payload.HasMeanings)
            {
                return true;
            }
        }
        for (int i = 0; i < relationOrder.Length; i++)
        {
            if (KindTable.RelationSchemaOf(in table, new RelationId(relationOrder[i])).Payload.HasMeanings)
            {
                return true;
            }
        }
        return false;
    }

    public static byte[] Write(in KindTable table, int[] kindOrder, int[] relationOrder)
    {
        ByteWriter w = ByteWriter.Create(256);

        int entries = 0;
        for (int i = 0; i < kindOrder.Length; i++)
        {
            KindId kind = new KindId(kindOrder[i]);
            if (KindTable.HasSchema(in table, kind) && KindTable.SchemaOf(in table, kind).Payload.HasMeanings)
            {
                entries++;
            }
        }
        for (int i = 0; i < relationOrder.Length; i++)
        {
            if (KindTable.RelationSchemaOf(in table, new RelationId(relationOrder[i])).Payload.HasMeanings)
            {
                entries++;
            }
        }

        w.UVar((ulong)entries);
        for (int i = 0; i < kindOrder.Length; i++)
        {
            KindId kind = new KindId(kindOrder[i]);
            if (!KindTable.HasSchema(in table, kind))
            {
                continue;
            }
            PayloadFormat format = KindTable.SchemaOf(in table, kind).Payload;
            if (format.HasMeanings)
            {
                Framed(ref w, 0, KindTable.NameOf(in table, kind), in format);
            }
        }
        for (int i = 0; i < relationOrder.Length; i++)
        {
            RelationId relation = new RelationId(relationOrder[i]);
            PayloadFormat format = KindTable.RelationSchemaOf(in table, relation).Payload;
            if (format.HasMeanings)
            {
                Framed(ref w, 1, KindTable.RelationNameOf(in table, relation), in format);
            }
        }
        return w.ToArray();
    }

    static void Framed(ref ByteWriter w, byte target, QualifiedName name, in PayloadFormat format)
    {
        ByteWriter entry = ByteWriter.Create(64);
        WriteEntry(ref entry, target, name, in format);
        byte[] body = entry.ToArray();
        w.UVar((ulong)body.Length);
        w.Bytes(body);
    }

    static void WriteEntry(ref ByteWriter w, byte target, QualifiedName name, in PayloadFormat format)
    {
        w.U8(target);
        w.U64(name.Library.Hi);
        w.U64(name.Library.Lo);
        w.UVar(name.Local);
        w.U64(Layout(in format));

        int dimensions = format.Dimensions == null ? 0 : format.Dimensions.Length;
        w.UVar((ulong)dimensions);
        for (int d = 0; d < dimensions; d++)
        {
            w.UVar(format.Dimensions[d]);
        }

        int count = Count(format.Element) + Count(format.Header);
        w.UVar((ulong)count);
        WriteMeanings(ref w, 0, format.Element);
        WriteMeanings(ref w, 1, format.Header);
    }

    static int Count(PayloadElement element)
    {
        int count = 0;
        for (int i = 0; element.Fields != null && i < element.Fields.Length; i++)
        {
            if (element.Fields[i].Meaning != null && !element.Fields[i].Meaning.IsEmpty)
            {
                count++;
            }
        }
        return count;
    }

    static void WriteMeanings(ref ByteWriter w, byte part, PayloadElement element)
    {
        for (int i = 0; element.Fields != null && i < element.Fields.Length; i++)
        {
            FieldMeaning meaning = element.Fields[i].Meaning;
            if (meaning == null || meaning.IsEmpty)
            {
                continue;
            }

            byte has = 0;
            if (meaning.Identity.IsSome) has |= Identified;
            if (meaning.Normalised) has |= Normalised;
            if (meaning.Choices != null) has |= Choices;
            if (meaning.Default != null) has |= Default;
            if (meaning.Least != null) has |= Least;
            if (meaning.Greatest != null) has |= Greatest;
            if (meaning.Within != null) has |= Inside;

            w.U8(part);
            w.UVar((ulong)i);
            w.U8(has);
            if (meaning.Identity.IsSome)
            {
                WriteIdentity(ref w, meaning.Identity);
            }
            if (meaning.Within != null)
            {
                w.UVar((ulong)meaning.Within.Length);
                foreach (FieldIdentity step in meaning.Within) WriteIdentity(ref w, step);
            }
            if (meaning.Choices != null)
            {
                w.UVar((ulong)meaning.Choices.Length);
                for (int c = 0; c < meaning.Choices.Length; c++)
                {
                    PayloadChoice choice = meaning.Choices[c];
                    w.SVar(choice.Value);
                    byte[] name = Encoding.UTF8.GetBytes(choice.Name ?? string.Empty);
                    w.UVar((ulong)name.Length);
                    w.Bytes(name);
                    w.U8(choice.Identity.IsSome ? (byte)1 : (byte)0);
                    if (choice.Identity.IsSome)
                    {
                        WriteIdentity(ref w, choice.Identity);
                    }
                }
            }
            if (meaning.Default != null)
            {
                w.Bytes(meaning.Default);
            }
            if (meaning.Least != null)
            {
                w.Bytes(meaning.Least);
            }
            if (meaning.Greatest != null)
            {
                w.Bytes(meaning.Greatest);
            }
        }
    }

    static void WriteIdentity(ref ByteWriter w, FieldIdentity identity)
    {
        w.U64(identity.Source.Hi);
        w.U64(identity.Source.Lo);
        w.UVar(identity.Node);
    }

    /// <summary>The first eight bytes of a SHA-256 of the format as the schema section lays it out.</summary>
    public static ulong Layout(in PayloadFormat format)
    {
        ByteWriter w = ByteWriter.Create(64);
        SchemaSection.WriteFormat(ref w, in format);
        Span<byte> digest = stackalloc byte[32];
        SHA256.HashData(w.ToArray(), digest);
        return BitConverter.ToUInt64(digest);
    }

    /// <summary>
    /// Gives each schema in the table what the section says its fields mean. An entry for a kind or
    /// relation the table does not hold, or whose format has changed since it was written, is left out.
    /// </summary>
    public static void Read(ByteReader r, ref KindTable table)
    {
        // A length, a target, a library, a number, a layout and two counts.
        int entries = r.UVarCount(1 + 1 + 16 + 1 + 8 + 2, "meanings");
        for (int e = 0; e < entries; e++)
        {
            int length = (int)r.UVarLength("a meaning");
            ByteReader framed = ByteReader.Over(r.BytesCopy(length));
            Entry(ref framed, ref table);
        }
    }

    static void Entry(ref ByteReader r, ref KindTable table)
    {
        {
            byte target = r.U8();
            if (target > 1)
            {
                throw new FormatCorruptException("a meaning names target " + target + ", which this build does not know");
            }
            SourceId library = new SourceId(r.U64(), r.U64());
            ulong number = r.UVar();
            ulong layout = r.U64();

            int dimensionCount = r.UVarCount(1, "dimensions");
            ushort[] dimensions = dimensionCount == 0 ? null : new ushort[dimensionCount];
            for (int d = 0; d < dimensionCount; d++)
            {
                dimensions[d] = (ushort)r.UVarInt();
            }

            QualifiedName name = new QualifiedName(library, number, null);
            bool isKind = target == 0;
            KindId kind = isKind ? KindTable.Lookup(in table, name) : KindId.Unknown;
            RelationId relation = isKind ? RelationId.Unknown : KindTable.LookupRelation(in table, name);

            PayloadFormat format = default;
            bool known;
            if (isKind)
            {
                known = !kind.IsUnknown && KindTable.HasSchema(in table, kind);
                if (known)
                {
                    format = KindTable.SchemaOf(in table, kind).Payload;
                }
            }
            else
            {
                known = !relation.IsUnknown;
                if (known)
                {
                    format = KindTable.RelationSchemaOf(in table, relation).Payload;
                }
            }

            // Read every meaning whatever happens to them, so the next entry starts where it should.
            PayloadElement element = Copy(format.Element);
            PayloadElement header = Copy(format.Header);
            bool fits = known && Layout(in format) == layout;

            int count = r.UVarCount(3, "field meanings");
            for (int m = 0; m < count; m++)
            {
                byte part = r.U8();
                if (part > 1)
                {
                    throw new FormatCorruptException("a meaning names part " + part + ", which this build does not know");
                }
                int field = r.UVarInt();
                ref PayloadElement into = ref (part == 1 ? ref header : ref element);
                bool there = into.Fields != null && field < into.Fields.Length;
                PayloadScalar scalar = there ? into.Fields[field].Type : PayloadScalar.U8;
                int fieldSize = there ? into.Fields[field].Size : 0;

                FieldMeaning meaning = ReadMeaning(ref r, scalar, fieldSize, there);
                if (fits && there)
                {
                    into.Fields[field].Meaning = meaning;
                }
                else
                {
                    fits = fits && there;
                }
            }

            if (!fits)
            {
                return;
            }

            format.Element = element;
            format.Header = header;
            format.Dimensions = Dimensions(dimensions, header);
            if (isKind)
            {
                KindSchema schema = KindTable.SchemaOf(in table, kind);
                KindTable.DefineSchema(ref table, kind, schema.Facts, format);
            }
            else
            {
                KindTable.DefineRelation(ref table, relation, format);
            }
        }
    }

    static ushort[] Dimensions(ushort[] dimensions, PayloadElement header)
    {
        if (dimensions == null)
        {
            return null;
        }
        for (int d = 0; d < dimensions.Length; d++)
        {
            if (header.Fields == null || dimensions[d] >= header.Fields.Length)
            {
                throw new FormatCorruptException("a grid names header field " + dimensions[d] + ", which the header does not have");
            }
        }
        return dimensions;
    }

    static PayloadElement Copy(PayloadElement element)
    {
        if (element.Fields == null || element.Fields.Length == 0)
        {
            return element;
        }
        PayloadElement copy = element;
        copy.Fields = (PayloadField[])element.Fields.Clone();
        return copy;
    }

    static FieldMeaning ReadMeaning(ref ByteReader r, PayloadScalar scalar, int fieldSize, bool there)
    {
        byte has = r.U8();
        if ((has & Default) != 0 || (has & Least) != 0 || (has & Greatest) != 0)
        {
            if (!there)
            {
                throw new FormatCorruptException("a meaning gives a value to a field its schema does not have");
            }
        }

        FieldMeaning meaning = new FieldMeaning();
        if ((has & Identified) != 0)
        {
            meaning.Identity = ReadIdentity(ref r);
        }
        if ((has & Inside) != 0)
        {
            int steps = (int)r.UVarLength("the records a field lies inside");
            meaning.Within = new FieldIdentity[steps];
            for (int s = 0; s < steps; s++) meaning.Within[s] = ReadIdentity(ref r);
        }
        meaning.Normalised = (has & Normalised) != 0;
        if ((has & Choices) != 0)
        {
            // A value, a name's length and whether it has an identity.
            int count = r.UVarCount(3, "choices");
            meaning.Choices = new PayloadChoice[count];
            for (int c = 0; c < count; c++)
            {
                long value = r.SVar();
                int length = r.UVarCount(1, "choice name");
                string name = Encoding.UTF8.GetString(r.Bytes(length));
                FieldIdentity identity = r.U8() != 0 ? ReadIdentity(ref r) : default;
                meaning.Choices[c] = PayloadChoice.Of(value, name, identity);
            }
        }
        int one = PayloadScalars.Size(scalar);
        if ((has & Default) != 0)
        {
            meaning.Default = r.Bytes(fieldSize).ToArray();
        }
        if ((has & Least) != 0)
        {
            meaning.Least = r.Bytes(one).ToArray();
        }
        if ((has & Greatest) != 0)
        {
            meaning.Greatest = r.Bytes(one).ToArray();
        }
        return meaning;
    }

    static FieldIdentity ReadIdentity(ref ByteReader r)
    {
        SourceId source = new SourceId(r.U64(), r.U64());
        return new FieldIdentity(source, r.UVar());
    }
}
