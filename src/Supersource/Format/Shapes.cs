using System;
using System.Collections.Generic;
using System.Text;
using Supersource.Kinds;

namespace Supersource.Format;

/// <summary>
/// How much a file in blocks describes itself (Quire docs/proposals/104, "How much a file describes
/// itself"). Each level holds everything the one before it holds, in the order Sealed, By reference,
/// Shapes, Everything, and every level holds each kind's and relation's shape hash. The level is a
/// fact of the file: one graph saved at each level has one content hash.
/// </summary>
public enum Described : byte
{
    /// <summary>The full shapes, the schemas and what their fields mean, so the file reads alone. The default.</summary>
    Shapes = 0,

    /// <summary>The shape hashes alone. A reader whose own shapes hash the same reads the bytes, and any other refuses.</summary>
    Sealed = 1,

    /// <summary>The shape hashes and a pin to the version of each kind library, through which a reader fetches a shape it lacks.</summary>
    ByReference = 2,

    /// <summary>The full shapes, and each field's description and unit, for a reader with nothing installed.</summary>
    Everything = 3,
}

/// <summary>
/// The three settings a save in blocks takes, each a variable of its own, and three presets as starting
/// points: Editing, Sharing and Smallest (Quire docs/proposals/104, "Saving for editing and for sharing").
/// </summary>
public readonly record struct SaveSettings(Described Described, byte Compression, bool Compacted)
{
    /// <summary>Shapes, uncompressed and appended: the quickest save of a file being edited.</summary>
    public static readonly SaveSettings Editing = new(Described.Shapes, 0, false);

    /// <summary>Shapes, compressed and compacted: a file that reads alone, to hand on.</summary>
    public static readonly SaveSettings Sharing = new(Described.Shapes, 6, true);

    /// <summary>By reference, compressed at the smallest and compacted.</summary>
    public static readonly SaveSettings Smallest = new(Described.ByReference, 9, true);
}

/// <summary>A field's description and its unit, which a file holds at <see cref="Described.Everything"/>.</summary>
public sealed class FieldDescription
{
    /// <summary>The kind or relation the field belongs to.</summary>
    public QualifiedName Owner;

    public bool OfRelation;

    public FieldIdentity Field;

    /// <summary>The unit of measure, such as <c>px</c> or <c>s</c>, or empty.</summary>
    public string Unit = "";

    /// <summary>The description in each language the author chose, by language tag.</summary>
    public (string Language, string Text)[] Texts = Array.Empty<(string, string)>();
}

/// <summary>
/// Where a reader finds the shapes a file at <see cref="Described.Sealed"/> or
/// <see cref="Described.ByReference"/> does not hold: the program's own, and a library fetched by
/// the version the file pins.
/// </summary>
public sealed class ShapeSource
{
    public delegate bool FetchLibrary(SourceId library, ContentHash version, out KindTable table);

    /// <summary>The kinds and relations of the program that reads, with their shapes.</summary>
    public KindTable Known;

    /// <summary>Fetches a kind library at a pinned version, or answers false.</summary>
    public FetchLibrary Fetch;
}

/// <summary>A file whose kind is stored in a shape the reader neither has nor can fetch.</summary>
public sealed class ShapeRefusedException : FormatCorruptException
{
    public readonly QualifiedName Kind;

    public ShapeRefusedException(QualifiedName kind, string message) : base(message)
    {
        Kind = kind;
    }
}

/// <summary>
/// A kind's or relation's shape hash: a SHA-256 of how its payload lays its data out, its form, its
/// element's and header's sizes, and each field's name, scalar, offset, count and whether it stands for
/// 0 to 1. Two shapes with one hash lay their bytes out alike, so a reader whose own shape hashes as the
/// file's reads the bytes where they lie. Identities, choices, defaults, ranges and facts are what
/// matching, conversion and editing use, and stay out of it. The reader of sources in Superscript
/// answers the same hash for a type's layout (<c>sourcefile.shape_hash</c>).
/// <code>
/// "supersource shape 1" · u8 has a format
/// u8 form, as the schema section numbers it · element · header
/// element  u32 size · u32 count · (u32 nameLength · name · u8 scalar · u32 offset · u32 count · u8 normalised)*
/// </code>
/// </summary>
public static class ShapeHash
{
    static readonly byte[] Tag = Encoding.ASCII.GetBytes("supersource shape 1");

    /// <summary>The schema section's number for text after a header.</summary>
    const byte TextAfterHeader = 5;

    public static ContentHash Of(in KindTable table, KindId kind)
    {
        if (!KindTable.HasSchema(in table, kind))
        {
            ByteWriter none = ByteWriter.Create(24);
            none.Bytes(Tag);
            none.U8(0);
            return ContentHash.Of(none.ToArray());
        }
        return Of(KindTable.SchemaOf(in table, kind).Payload);
    }

    public static ContentHash OfRelation(in KindTable table, RelationId relation)
    {
        return Of(KindTable.RelationSchemaOf(in table, relation).Payload);
    }

    /// <summary>The hash of a payload format's layout.</summary>
    public static ContentHash Of(in PayloadFormat format)
    {
        ByteWriter w = ByteWriter.Create(128);
        w.Bytes(Tag);
        w.U8(1);
        bool textAfter = format.Form == PayloadForm.Text && format.Header.Size > 0;
        w.U8(textAfter ? TextAfterHeader : (byte)format.Form);
        bool element = !textAfter && (format.Form == PayloadForm.One || format.Form == PayloadForm.Many);
        Element(ref w, element ? format.Element : default);
        Element(ref w, textAfter || format.Form == PayloadForm.Many ? format.Header : default);
        return ContentHash.Of(w.ToArray());
    }

    static void Element(ref ByteWriter w, in PayloadElement element)
    {
        w.U32(element.Size);
        int count = element.Fields == null ? 0 : element.Fields.Length;
        w.U32((uint)count);
        for (int i = 0; i < count; i++)
        {
            PayloadField field = element.Fields[i];
            byte[] name = Encoding.UTF8.GetBytes(field.Name ?? string.Empty);
            w.U32((uint)name.Length);
            w.Bytes(name);
            w.U8((byte)field.Type);
            w.U32(field.Offset);
            w.U32(field.Repeat);
            w.U8(field.Meaning != null && field.Meaning.Normalised ? (byte)1 : (byte)0);
        }
    }
}

/// <summary>
/// The sections a file in blocks describes itself with.
/// <code>
/// ShapeHashes   uvar kindCount · 32 bytes each, in the kind names' order · uvar relationCount · 32 bytes each
/// Pins          uvar count · (u64 libraryHi · u64 libraryLo · 32 bytes version)*
/// Descriptions  uvar count · (uvar length · entry)*
///   entry       u8 target (0 kind, 1 relation) · u64 libraryHi · u64 libraryLo · uvar number
///               · u64 fieldHi · u64 fieldLo · uvar fieldNode · string unit · uvar textCount · (string language · string text)*
/// </code>
/// </summary>
static class ShapeSections
{
    internal static bool HoldsShapes(Described level) => level is Described.Shapes or Described.Everything;

    internal static byte[] WriteHashes(in KindTable table, int[] kindOrder, int[] relationOrder)
    {
        ByteWriter w = ByteWriter.Create(16 + 32 * (kindOrder.Length + relationOrder.Length));
        Span<byte> hash = stackalloc byte[32];
        w.UVar((ulong)kindOrder.Length);
        foreach (int kind in kindOrder)
        {
            ShapeHash.Of(in table, new KindId(kind)).WriteTo(hash);
            w.Bytes(hash);
        }
        w.UVar((ulong)relationOrder.Length);
        foreach (int relation in relationOrder)
        {
            ShapeHash.OfRelation(in table, new RelationId(relation)).WriteTo(hash);
            w.Bytes(hash);
        }
        return w.ToArray();
    }

    internal static void ReadHashes(ByteReader r, out ContentHash[] kinds, out ContentHash[] relations)
    {
        kinds = new ContentHash[r.UVarCount(32, "shape hashes")];
        for (int i = 0; i < kinds.Length; i++) kinds[i] = ContentHash.FromDigest(r.Bytes(32));
        relations = new ContentHash[r.UVarCount(32, "shape hashes")];
        for (int i = 0; i < relations.Length; i++) relations[i] = ContentHash.FromDigest(r.Bytes(32));
    }

    /// <summary>
    /// The pin of each library whose kinds or relations the file gives a shape. Refuses a library with
    /// no version when <paramref name="required"/>, which By reference is.
    /// </summary>
    internal static byte[] WritePins(in SourceFile file, int[] kindOrder, int[] relationOrder, bool required)
    {
        var libraries = new SortedSet<SourceId>(Comparer<SourceId>.Create((a, b) =>
            a.Hi != b.Hi ? a.Hi.CompareTo(b.Hi) : a.Lo.CompareTo(b.Lo)));
        foreach (int kind in kindOrder)
        {
            if (KindTable.HasSchema(in file.Table, new KindId(kind))) libraries.Add(KindTable.NameOf(in file.Table, new KindId(kind)).Library);
        }
        foreach (int relation in relationOrder)
        {
            if (KindTable.RelationSchemaOf(in file.Table, new RelationId(relation)).Payload.Form != PayloadForm.None)
            {
                libraries.Add(KindTable.RelationNameOf(in file.Table, new RelationId(relation)).Library);
            }
        }
        var pins = new List<(SourceId, ContentHash)>();
        foreach (SourceId library in libraries)
        {
            if (file.LibraryVersions != null && file.LibraryVersions.TryGetValue(library, out ContentHash version))
            {
                pins.Add((library, version));
            }
            else if (required)
            {
                throw new InvalidOperationException("the kind library " + library + " has no version to pin, which a file saved By reference needs");
            }
        }
        if (pins.Count == 0) return null;
        ByteWriter w = ByteWriter.Create(8 + 48 * pins.Count);
        Span<byte> hash = stackalloc byte[32];
        w.UVar((ulong)pins.Count);
        foreach ((SourceId library, ContentHash version) in pins)
        {
            w.U64(library.Hi);
            w.U64(library.Lo);
            version.WriteTo(hash);
            w.Bytes(hash);
        }
        return w.ToArray();
    }

    internal static Dictionary<SourceId, ContentHash> ReadPins(ByteReader r)
    {
        int count = r.UVarCount(48, "pins");
        var pins = new Dictionary<SourceId, ContentHash>(count);
        for (int i = 0; i < count; i++)
        {
            var library = new SourceId(r.U64(), r.U64());
            pins[library] = ContentHash.FromDigest(r.Bytes(32));
        }
        return pins;
    }

    internal static byte[] WriteDescriptions(List<FieldDescription> descriptions)
    {
        if (descriptions == null || descriptions.Count == 0) return null;
        ByteWriter w = ByteWriter.Create(256);
        w.UVar((ulong)descriptions.Count);
        foreach (FieldDescription d in descriptions)
        {
            ByteWriter e = ByteWriter.Create(64);
            e.U8(d.OfRelation ? (byte)1 : (byte)0);
            e.U64(d.Owner.Library.Hi);
            e.U64(d.Owner.Library.Lo);
            e.UVar(d.Owner.Local);
            e.U64(d.Field.Source.Hi);
            e.U64(d.Field.Source.Lo);
            e.UVar(d.Field.Node);
            e.Str(d.Unit ?? "");
            e.UVar((ulong)d.Texts.Length);
            foreach ((string language, string text) in d.Texts)
            {
                e.Str(language);
                e.Str(text);
            }
            byte[] entry = e.ToArray();
            w.UVar((ulong)entry.Length);
            w.Bytes(entry);
        }
        return w.ToArray();
    }

    internal static List<FieldDescription> ReadDescriptions(ByteReader r)
    {
        int count = r.UVarCount(2, "descriptions");
        var descriptions = new List<FieldDescription>(count);
        for (int i = 0; i < count; i++)
        {
            int length = (int)r.UVarLength("a description");
            ByteReader e = ByteReader.Over(r.BytesCopy(length));
            var d = new FieldDescription();
            d.OfRelation = e.U8() == 1;
            var library = new SourceId(e.U64(), e.U64());
            d.Owner = new QualifiedName(library, e.UVar(), null);
            var source = new SourceId(e.U64(), e.U64());
            d.Field = new FieldIdentity(source, e.UVar());
            d.Unit = e.Str();
            d.Texts = new (string, string)[e.UVarCount(8, "description texts")];
            for (int t = 0; t < d.Texts.Length; t++) d.Texts[t] = (e.Str(), e.Str());
            descriptions.Add(d);
        }
        return descriptions;
    }

    /// <summary>
    /// Checks each kind's and relation's shape against the hash the file gives it, and fills in a shape
    /// the file does not hold from <paramref name="shapes"/>: the program's own when it hashes the same,
    /// else the library the file pins. A shape the file holds that hashes otherwise is damage, and a
    /// shape found nowhere is refused with the kind named.
    /// </summary>
    internal static void Fill(ref SourceFile file, KindId[] kinds, RelationId[] relations,
        ContentHash[] kindHashes, ContentHash[] relationHashes, ShapeSource shapes)
    {
        if (kindHashes.Length != kinds.Length || relationHashes.Length != relations.Length)
        {
            throw new FormatCorruptException("the shape hashes do not match the names the file holds");
        }
        for (int i = 0; i < kinds.Length; i++)
        {
            if (ShapeHash.Of(in file.Table, kinds[i]).Equals(kindHashes[i])) continue;
            QualifiedName name = KindTable.NameOf(in file.Table, kinds[i]);
            if (KindTable.HasSchema(in file.Table, kinds[i]))
            {
                throw new FormatCorruptException("the shape of kind " + name.Name + " does not hash as the file says");
            }
            if (!Found(ref file, shapes, name, kindHashes[i], (in KindTable from, out bool same) =>
                {
                    KindId there = KindTable.Lookup(in from, name);
                    same = there.Value >= 0 && ShapeHash.Of(in from, there).Equals(kindHashes[i]);
                    return there.Value;
                }, kind: true, kinds[i].Value))
            {
                throw Refused(in file, name, "kind");
            }
        }
        for (int i = 0; i < relations.Length; i++)
        {
            if (ShapeHash.OfRelation(in file.Table, relations[i]).Equals(relationHashes[i])) continue;
            QualifiedName name = KindTable.RelationNameOf(in file.Table, relations[i]);
            if (KindTable.RelationSchemaOf(in file.Table, relations[i]).Payload.Form != PayloadForm.None)
            {
                throw new FormatCorruptException("the shape of relation " + name.Name + " does not hash as the file says");
            }
            if (!Found(ref file, shapes, name, relationHashes[i], (in KindTable from, out bool same) =>
                {
                    RelationId there = KindTable.LookupRelation(in from, name);
                    same = there.Value >= 0 && ShapeHash.OfRelation(in from, there).Equals(relationHashes[i]);
                    return there.Value;
                }, kind: false, relations[i].Value))
            {
                throw Refused(in file, name, "relation");
            }
        }
    }

    delegate int Match(in KindTable from, out bool same);

    static bool Found(ref SourceFile file, ShapeSource shapes, QualifiedName name, ContentHash said, Match match, bool kind, int into)
    {
        if (shapes == null) return false;
        if (shapes.Known.KindNames != null && Copy(ref file.Table, in shapes.Known, match, kind, into)) return true;
        return shapes.Fetch != null && file.LibraryVersions != null
            && file.LibraryVersions.TryGetValue(name.Library, out ContentHash version)
            && shapes.Fetch(name.Library, version, out KindTable fetched)
            && fetched.KindNames != null
            && Copy(ref file.Table, in fetched, match, kind, into);
    }

    static bool Copy(ref KindTable into, in KindTable from, Match match, bool kind, int at)
    {
        int there = match(in from, out bool same);
        if (!same) return false;
        if (kind)
        {
            KindSchema schema = KindTable.SchemaOf(in from, new KindId(there));
            ReadOnlySpan<RelationId> listed = KindTable.UsedRelations(in from, new KindId(there));
            var mapped = new RelationId[listed.Length];
            for (int r = 0; r < listed.Length; r++) mapped[r] = KindTable.InternRelation(ref into, KindTable.RelationNameOf(in from, listed[r]));
            KindTable.DefineSchema(ref into, new KindId(at), schema.Facts, schema.Payload, mapped);
        }
        else
        {
            KindTable.DefineRelation(ref into, new RelationId(at), KindTable.RelationSchemaOf(in from, new RelationId(there)).Payload);
        }
        return true;
    }

    static ShapeRefusedException Refused(in SourceFile file, QualifiedName name, string what)
    {
        string why = file.Described == Described.ByReference
            ? ", and the library it pins could not be fetched or holds another"
            : ", and the file holds only its hash";
        return new ShapeRefusedException(name, "the " + what + " " + name.Name + " is stored in a shape this reader does not have" + why);
    }
}
