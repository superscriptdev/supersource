using System;
using System.Runtime.InteropServices;

namespace Supersource.Kinds;
/// <summary>
/// Structural facts encoded in kind schemas. Adding a fact changes the schema vocabulary;
/// application validation rules are separate.
/// </summary>
[Flags]
public enum StructuralFact : ushort
{
    None = 0,

    // 1 << 0 and 1 << 1 are retired (declaration and opens-scope): which kinds a name can resolve
    // to, and where names are visible, is a language's knowledge of its own kinds. Files before
    // major 5 may carry the bits, and a reader drops them.

    /// <summary>
    /// The interior has no declared structure available to a generic reader. Its bytes
    /// remain content that readers can preserve without interpreting.
    /// </summary>
    InteriorOpaque = 1 << 2,

    /// <summary>Sibling order is meaningful and should be preserved by comparison tools.</summary>
    ChildOrderSignificant = 1 << 3,

    /// <summary>
    /// Nodes of this kind annotate their parent. Readers can distinguish annotations from
    /// ordinary members; applications decide their presentation and semantic significance.
    /// </summary>
    Annotation = 1 << 4,

    /// <summary>
    /// Nodes of this kind matter while a source is edited, as comments, guides and notes do, and a
    /// build made for people who only use the source leaves them out.
    /// </summary>
    EditingOnly = 1 << 5,
}

/// <summary>
/// Who a field or a choice is, apart from its name: the source that declares it and its node there.
/// A rename keeps it, and a field declared again under an old name is another. None for a field of a
/// kind declared in C#, which has no node, and which a reader matches by name.
/// </summary>
public readonly struct FieldIdentity : IEquatable<FieldIdentity>
{
    public readonly SourceId Source;
    public readonly ulong Node;

    public FieldIdentity(SourceId source, ulong node)
    {
        Source = source;
        Node = node;
    }

    public bool IsSome
    {
        get { return Node != 0 || !Source.IsNone; }
    }

    public bool Equals(FieldIdentity other)
    {
        return Source.Equals(other.Source) && Node == other.Node;
    }

    public override bool Equals(object obj)
    {
        return obj is FieldIdentity other && Equals(other);
    }

    public override int GetHashCode()
    {
        return HashCode.Combine(Source, Node);
    }
}

/// <summary>One value a field may hold, with its name: `Multiply`, held as 1.</summary>
public struct PayloadChoice : IEquatable<PayloadChoice>
{
    public long Value;
    public string Name;
    public FieldIdentity Identity;

    public static PayloadChoice Of(long value, string name, FieldIdentity identity = default)
    {
        PayloadChoice choice;
        choice.Value = value;
        choice.Name = name ?? string.Empty;
        choice.Identity = identity;
        return choice;
    }

    public bool Equals(PayloadChoice other)
    {
        return Value == other.Value && Name == other.Name && Identity.Equals(other.Identity);
    }

    public override bool Equals(object obj)
    {
        return obj is PayloadChoice other && Equals(other);
    }

    public override int GetHashCode()
    {
        return HashCode.Combine(Value, Name);
    }
}

/// <summary>
/// What a field's bytes mean beyond where they lie, for a reader without the kind's software: who the
/// field is, whether an integer stands for 0 to 1, the named values it may hold, the bytes it takes when
/// it is missing, and the least and greatest value it may hold. Every part is optional.
/// </summary>
public sealed class FieldMeaning : IEquatable<FieldMeaning>
{
    public FieldIdentity Identity;

    /// <summary>
    /// The identities of the record fields the field lies inside, outermost first, or null for a field of
    /// the payload's own type: `position.x` holds `position`'s, so it and `normal.x` stay two fields though
    /// both are `Vec3.x`.
    /// </summary>
    public FieldIdentity[] Within;

    /// <summary>
    /// The integer stands for its value over its largest: a u8 or u16 from 0 to 1, an i8 or i16 from
    /// -1 to 1, as graphics formats read unorm and snorm numbers.
    /// </summary>
    public bool Normalised;

    /// <summary>The named values the field holds, or null.</summary>
    public PayloadChoice[] Choices;

    /// <summary>The bytes the whole field takes when it is missing, or null.</summary>
    public byte[] Default;

    /// <summary>The least value, as the bytes of one scalar, or null when there is none.</summary>
    public byte[] Least;

    /// <summary>The greatest value, as the bytes of one scalar, or null when there is none.</summary>
    public byte[] Greatest;

    public bool IsEmpty
    {
        get
        {
            return !Identity.IsSome && Within == null && !Normalised && Choices == null && Default == null && Least == null
                && Greatest == null;
        }
    }

    public bool Equals(FieldMeaning other)
    {
        if (other is null)
        {
            return false;
        }
        return Identity.Equals(other.Identity) && SameWithin(Within, other.Within) && Normalised == other.Normalised
            && Same(Choices, other.Choices) && Same(Default, other.Default)
            && Same(Least, other.Least) && Same(Greatest, other.Greatest);
    }

    public override bool Equals(object obj)
    {
        return obj is FieldMeaning other && Equals(other);
    }

    public override int GetHashCode()
    {
        return HashCode.Combine(Identity, Normalised, Choices == null ? 0 : Choices.Length);
    }

    /// <summary>Whether two fields' meanings agree, where null is the empty meaning.</summary>
    public static bool Same(FieldMeaning a, FieldMeaning b)
    {
        bool noA = a is null || a.IsEmpty;
        bool noB = b is null || b.IsEmpty;
        if (noA || noB)
        {
            return noA && noB;
        }
        return a.Equals(b);
    }

    static bool Same(byte[] a, byte[] b)
    {
        if (a == null || b == null)
        {
            return a == null && b == null;
        }
        return a.AsSpan().SequenceEqual(b);
    }

    static bool SameWithin(FieldIdentity[] a, FieldIdentity[] b)
    {
        if (a == null || b == null)
        {
            return a == null && b == null;
        }
        if (a.Length != b.Length)
        {
            return false;
        }
        for (int i = 0; i < a.Length; i++)
        {
            if (!a[i].Equals(b[i]))
            {
                return false;
            }
        }
        return true;
    }

    static bool Same(PayloadChoice[] a, PayloadChoice[] b)
    {
        if (a == null || b == null)
        {
            return a == null && b == null;
        }
        if (a.Length != b.Length)
        {
            return false;
        }
        for (int i = 0; i < a.Length; i++)
        {
            if (!a[i].Equals(b[i]))
            {
                return false;
            }
        }
        return true;
    }
}

/// <summary>The five ways a payload can be read without its kind's software.</summary>
public enum PayloadForm : byte
{
    /// <summary>No bytes.</summary>
    None = 0,

    /// <summary>Bytes with no declared reading. Preserved exactly and never interpreted.</summary>
    Opaque = 1,

    /// <summary>UTF-8 text.</summary>
    Text = 2,

    /// <summary>Exactly one element.</summary>
    One = 3,

    /// <summary>An optional fixed-size header, then any number of elements.</summary>
    Many = 4,
}

/// <summary>A number a field holds. Little-endian.</summary>
public enum PayloadScalar : byte
{
    I8 = 1,
    I16 = 2,
    I32 = 3,
    I64 = 4,
    U8 = 5,
    U16 = 6,
    U32 = 7,
    U64 = 8,
    F16 = 9,
    F32 = 10,
    F64 = 11,

    /// <summary>One byte, 0 or 1.</summary>
    Bool = 12,
}

/// <summary>Sizes and names of <see cref="PayloadScalar"/>.</summary>
public static class PayloadScalars
{
    public static int Size(PayloadScalar scalar)
    {
        switch (scalar)
        {
            case PayloadScalar.I8:
            case PayloadScalar.U8:
            case PayloadScalar.Bool:
                return 1;
            case PayloadScalar.I16:
            case PayloadScalar.U16:
            case PayloadScalar.F16:
                return 2;
            case PayloadScalar.I32:
            case PayloadScalar.U32:
            case PayloadScalar.F32:
                return 4;
            case PayloadScalar.I64:
            case PayloadScalar.U64:
            case PayloadScalar.F64:
                return 8;
            default:
                return 0;
        }
    }

    public static string Name(PayloadScalar scalar)
    {
        switch (scalar)
        {
            case PayloadScalar.I8: return "i8";
            case PayloadScalar.I16: return "i16";
            case PayloadScalar.I32: return "i32";
            case PayloadScalar.I64: return "i64";
            case PayloadScalar.U8: return "u8";
            case PayloadScalar.U16: return "u16";
            case PayloadScalar.U32: return "u32";
            case PayloadScalar.U64: return "u64";
            case PayloadScalar.F16: return "f16";
            case PayloadScalar.F32: return "f32";
            case PayloadScalar.F64: return "f64";
            case PayloadScalar.Bool: return "bool";
            default: return "?";
        }
    }

    /// <summary>The scalar a name spells, such as `f32`, or false.</summary>
    public static bool TryParse(string name, out PayloadScalar scalar)
    {
        for (PayloadScalar s = PayloadScalar.I8; s <= PayloadScalar.Bool; s++)
        {
            if (Name(s) == name)
            {
                scalar = s;
                return true;
            }
        }
        scalar = default;
        return false;
    }
}

/// <summary>
/// A named scalar at an offset inside an element or a header, optionally repeated a fixed number
/// of times: `position f32×3 @0`. What lets a stranger read a vertex, a row or a pixel.
/// </summary>
public struct PayloadField : IEquatable<PayloadField>
{
    public string Name;
    public PayloadScalar Type;

    /// <summary>Bytes from the start of the element.</summary>
    public ushort Offset;

    /// <summary>How many scalars in a row. One for a plain field.</summary>
    public ushort Repeat;

    /// <summary>What the field's bytes mean beyond where they lie, or null.</summary>
    public FieldMeaning Meaning;

    public static PayloadField Of(string name, PayloadScalar type, ushort offset, ushort repeat = 1)
    {
        PayloadField field;
        field.Name = name ?? string.Empty;
        field.Type = type;
        field.Offset = offset;
        field.Repeat = repeat < 1 ? (ushort)1 : repeat;
        field.Meaning = null;
        return field;
    }

    /// <summary>The same field with a meaning.</summary>
    public PayloadField With(FieldMeaning meaning)
    {
        PayloadField field = this;
        field.Meaning = meaning;
        return field;
    }

    /// <summary>The bytes this field covers.</summary>
    public int Size
    {
        get { return PayloadScalars.Size(Type) * Repeat; }
    }

    public bool Equals(PayloadField other)
    {
        return Name == other.Name && Type == other.Type && Offset == other.Offset && Repeat == other.Repeat
            && FieldMeaning.Same(Meaning, other.Meaning);
    }

    /// <summary>Whether the field is laid out as <paramref name="other"/> is, whatever either means.</summary>
    public bool SameLayout(PayloadField other)
    {
        return Name == other.Name && Type == other.Type && Offset == other.Offset && Repeat == other.Repeat;
    }

    public override bool Equals(object obj)
    {
        return obj is PayloadField other && Equals(other);
    }

    public override int GetHashCode()
    {
        return HashCode.Combine(Name, Type, Offset, Repeat);
    }
}

/// <summary>
/// The fixed-size unit a <see cref="PayloadForm.One"/> or <see cref="PayloadForm.Many"/> payload is
/// made of, and the shape of a header. Either just sized — a reader can find element *n* but not
/// look inside it — or described by fields. There are no nested elements and no variable-length
/// fields: those make a type system, which is a language's.
/// </summary>
public struct PayloadElement : IEquatable<PayloadElement>
{
    /// <summary>Bytes per element. Zero only for an absent header.</summary>
    public ushort Size;

    /// <summary>What is inside, or empty when the element is only sized.</summary>
    public PayloadField[] Fields;

    public bool IsDescribed
    {
        get { return Fields != null && Fields.Length > 0; }
    }

    /// <summary>An element a reader can count but not look inside.</summary>
    public static PayloadElement Sized(ushort size)
    {
        PayloadElement element;
        element.Size = size;
        element.Fields = Array.Empty<PayloadField>();
        return element;
    }

    /// <summary>An element that is one scalar.</summary>
    public static PayloadElement Of(PayloadScalar scalar)
    {
        return Of((ushort)PayloadScalars.Size(scalar), PayloadField.Of(string.Empty, scalar, 0));
    }

    /// <summary>An element of named fields. Size may exceed what the fields cover, for padding.</summary>
    public static PayloadElement Of(ushort size, params PayloadField[] fields)
    {
        PayloadElement element;
        element.Size = size;
        element.Fields = fields ?? Array.Empty<PayloadField>();
        return element;
    }

    /// <summary>Whether this is exactly one scalar, unnamed, at offset zero.</summary>
    public bool Is(PayloadScalar scalar)
    {
        return Fields != null && Fields.Length == 1 && Fields[0].Type == scalar && Fields[0].Offset == 0
            && Fields[0].Repeat == 1 && Size == PayloadScalars.Size(scalar)
            && string.IsNullOrEmpty(Fields[0].Name);
    }

    public bool Equals(PayloadElement other)
    {
        if (Size != other.Size)
        {
            return false;
        }
        int mine = Fields == null ? 0 : Fields.Length;
        int theirs = other.Fields == null ? 0 : other.Fields.Length;
        if (mine != theirs)
        {
            return false;
        }
        for (int i = 0; i < mine; i++)
        {
            if (!Fields[i].Equals(other.Fields[i]))
            {
                return false;
            }
        }
        return true;
    }

    public override bool Equals(object obj)
    {
        return obj is PayloadElement other && Equals(other);
    }

    public override int GetHashCode()
    {
        return HashCode.Combine(Size, Fields == null ? 0 : Fields.Length);
    }
}

/// <summary>
/// How a kind's payload bytes, or a relation's edge data, read without the kind's software. Stated
/// once per kind in its schema; a node stores only its bytes.
/// </summary>
public struct PayloadFormat : IEquatable<PayloadFormat>
{
    public PayloadForm Form;

    /// <summary>For One and Many: what each element is.</summary>
    public PayloadElement Element;

    /// <summary>For Many and Text: what comes before the elements or the text. Size zero for none.</summary>
    public PayloadElement Header;

    /// <summary>
    /// For Many after a header: the header's fields that hold the elements' dimensions, first the one
    /// that varies fastest, so the elements form a grid read row by row. Null for a plain row of
    /// elements.
    /// </summary>
    public ushort[] Dimensions;

    /// <summary>The same format whose elements form a grid of the header's fields at these indices.</summary>
    public PayloadFormat By(params ushort[] headerFields)
    {
        PayloadFormat format = this;
        format.Dimensions = headerFields == null || headerFields.Length == 0 ? null : headerFields;
        return format;
    }

    /// <summary>Whether this format, or its header or element, says anything beyond where bytes lie.</summary>
    public bool HasMeanings
    {
        get { return Dimensions != null || Means(Element) || Means(Header); }
    }

    static bool Means(PayloadElement element)
    {
        if (element.Fields == null)
        {
            return false;
        }
        for (int i = 0; i < element.Fields.Length; i++)
        {
            if (element.Fields[i].Meaning != null && !element.Fields[i].Meaning.IsEmpty)
            {
                return true;
            }
        }
        return false;
    }

    /// <summary>Whether two formats lay their bytes out alike, whatever either says they mean.</summary>
    public bool SameLayout(PayloadFormat other)
    {
        return Form == other.Form && SameLayout(Element, other.Element) && SameLayout(Header, other.Header);
    }

    static bool SameLayout(PayloadElement a, PayloadElement b)
    {
        int mine = a.Fields == null ? 0 : a.Fields.Length;
        int theirs = b.Fields == null ? 0 : b.Fields.Length;
        if (a.Size != b.Size || mine != theirs)
        {
            return false;
        }
        for (int i = 0; i < mine; i++)
        {
            if (!a.Fields[i].SameLayout(b.Fields[i]))
            {
                return false;
            }
        }
        return true;
    }

    public static readonly PayloadFormat None = Of(PayloadForm.None);
    public static readonly PayloadFormat Opaque = Of(PayloadForm.Opaque);
    public static readonly PayloadFormat Text = Of(PayloadForm.Text);

    static PayloadFormat Of(PayloadForm form)
    {
        PayloadFormat format = default;
        format.Form = form;
        return format;
    }

    /// <summary>Exactly one scalar: a number, or a boolean.</summary>
    public static PayloadFormat One(PayloadScalar scalar)
    {
        return One(PayloadElement.Of(scalar));
    }

    /// <summary>Exactly one element.</summary>
    public static PayloadFormat One(PayloadElement element)
    {
        PayloadFormat format = Of(PayloadForm.One);
        format.Element = element;
        return format;
    }

    /// <summary>UTF-8 text after a fixed header: an address and then a name, say.</summary>
    public static PayloadFormat TextAfter(PayloadElement header)
    {
        PayloadFormat format = Of(PayloadForm.Text);
        format.Header = header.Fields == null ? PayloadElement.Sized(header.Size) : header;
        return format;
    }

    /// <summary>Any number of one scalar.</summary>
    public static PayloadFormat Many(PayloadScalar scalar)
    {
        return Many(PayloadElement.Of(scalar));
    }

    /// <summary>Any number of elements, after a header when one is given.</summary>
    public static PayloadFormat Many(PayloadElement element, PayloadElement header = default)
    {
        PayloadFormat format = Of(PayloadForm.Many);
        format.Element = element;
        format.Header = header.Fields == null ? PayloadElement.Sized(header.Size) : header;
        return format;
    }

    /// <summary>The length every payload of this format has, or -1 when it varies.</summary>
    public int FixedLength
    {
        get
        {
            switch (Form)
            {
                case PayloadForm.None: return 0;
                case PayloadForm.One: return Element.Size;
                default: return -1;
            }
        }
    }

    /// <summary>Whether a payload is made of fixed-size elements: One or Many.</summary>
    public bool HasElements
    {
        get { return (Form == PayloadForm.One || Form == PayloadForm.Many) && Element.Size > 0; }
    }

    /// <summary>Bytes before the first element.</summary>
    public int ElementsStart
    {
        get { return Form == PayloadForm.Many ? Header.Size : 0; }
    }

    /// <summary>Bytes before the elements or the text: the header's size, or zero.</summary>
    public int HeaderSize
    {
        get { return Form == PayloadForm.Many || Form == PayloadForm.Text ? Header.Size : 0; }
    }

    /// <summary>Complete elements in a payload of this many bytes. Zero when it has none.</summary>
    public int ElementCount(int length)
    {
        if (!HasElements || length <= ElementsStart)
        {
            return 0;
        }
        return (length - ElementsStart) / Element.Size;
    }

    /// <summary>Whether this is exactly one scalar of the given type.</summary>
    public bool Is(PayloadScalar scalar)
    {
        return Form == PayloadForm.One && Element.Is(scalar);
    }

    public bool Equals(PayloadFormat other)
    {
        return Form == other.Form && Element.Equals(other.Element) && Header.Equals(other.Header)
            && SameDimensions(Dimensions, other.Dimensions);
    }

    static bool SameDimensions(ushort[] a, ushort[] b)
    {
        if (a == null || b == null)
        {
            return a == null && b == null;
        }
        return a.AsSpan().SequenceEqual(b);
    }

    public override bool Equals(object obj)
    {
        return obj is PayloadFormat other && Equals(other);
    }

    public override int GetHashCode()
    {
        return HashCode.Combine(Form, Element.GetHashCode(), Header.GetHashCode());
    }

    public static bool operator ==(PayloadFormat a, PayloadFormat b) { return a.Equals(b); }
    public static bool operator !=(PayloadFormat a, PayloadFormat b) { return !a.Equals(b); }

    /// <summary>`none`, `text`, `one i64`, `many {position f32×3 @0, …} 32` and so on.</summary>
    public override string ToString()
    {
        switch (Form)
        {
            case PayloadForm.None: return "none";
            case PayloadForm.Opaque: return "opaque";
            case PayloadForm.Text:
                return Header.Size > 0 ? "text after " + Describe(Header) : "text";
            case PayloadForm.One: return "one " + Describe(Element);
            case PayloadForm.Many:
                return Header.Size > 0
                    ? "many " + Describe(Element) + Grid() + " after " + Describe(Header)
                    : "many " + Describe(Element);
            default: return "?";
        }
    }

    /// <summary>` by (width, height)` for a grid, naming the header's fields, or nothing.</summary>
    string Grid()
    {
        if (Dimensions == null)
        {
            return string.Empty;
        }
        System.Text.StringBuilder text = new System.Text.StringBuilder(" by (");
        for (int i = 0; i < Dimensions.Length; i++)
        {
            if (i > 0)
            {
                text.Append(", ");
            }
            int at = Dimensions[i];
            text.Append(Header.Fields != null && at < Header.Fields.Length ? Header.Fields[at].Name : "#" + at);
        }
        return text.Append(')').ToString();
    }

    /// <summary>A scalar's name, or `unorm8` and its neighbours for an integer that stands for 0 to 1.</summary>
    static string ScalarName(PayloadField field)
    {
        if (field.Meaning != null && field.Meaning.Normalised)
        {
            switch (field.Type)
            {
                case PayloadScalar.U8: return "unorm8";
                case PayloadScalar.U16: return "unorm16";
                case PayloadScalar.I8: return "snorm8";
                case PayloadScalar.I16: return "snorm16";
            }
        }
        return PayloadScalars.Name(field.Type);
    }

    /// <summary>The value one scalar's bytes hold, as text: `255`, `-1.5`, `true`.</summary>
    public static string ScalarText(PayloadScalar type, ReadOnlySpan<byte> bytes)
    {
        if (bytes.Length < PayloadScalars.Size(type))
        {
            return "?";
        }
        System.Globalization.CultureInfo invariant = System.Globalization.CultureInfo.InvariantCulture;
        switch (type)
        {
            case PayloadScalar.I8: return ((sbyte)bytes[0]).ToString(invariant);
            case PayloadScalar.U8: return bytes[0].ToString(invariant);
            case PayloadScalar.Bool: return bytes[0] != 0 ? "true" : "false";
            case PayloadScalar.I16: return System.Buffers.Binary.BinaryPrimitives.ReadInt16LittleEndian(bytes).ToString(invariant);
            case PayloadScalar.U16: return System.Buffers.Binary.BinaryPrimitives.ReadUInt16LittleEndian(bytes).ToString(invariant);
            case PayloadScalar.I32: return System.Buffers.Binary.BinaryPrimitives.ReadInt32LittleEndian(bytes).ToString(invariant);
            case PayloadScalar.U32: return System.Buffers.Binary.BinaryPrimitives.ReadUInt32LittleEndian(bytes).ToString(invariant);
            case PayloadScalar.I64: return System.Buffers.Binary.BinaryPrimitives.ReadInt64LittleEndian(bytes).ToString(invariant);
            case PayloadScalar.U64: return System.Buffers.Binary.BinaryPrimitives.ReadUInt64LittleEndian(bytes).ToString(invariant);
            case PayloadScalar.F16: return ((float)System.Buffers.Binary.BinaryPrimitives.ReadHalfLittleEndian(bytes)).ToString("R", invariant);
            case PayloadScalar.F32: return System.Buffers.Binary.BinaryPrimitives.ReadSingleLittleEndian(bytes).ToString("R", invariant);
            case PayloadScalar.F64: return System.Buffers.Binary.BinaryPrimitives.ReadDoubleLittleEndian(bytes).ToString("R", invariant);
            default: return "?";
        }
    }

    static void DescribeMeaning(System.Text.StringBuilder text, PayloadField field)
    {
        FieldMeaning meaning = field.Meaning;
        if (meaning == null)
        {
            return;
        }
        if (meaning.Choices != null)
        {
            text.Append(" {");
            for (int c = 0; c < meaning.Choices.Length; c++)
            {
                if (c > 0)
                {
                    text.Append(", ");
                }
                text.Append(meaning.Choices[c].Name).Append(" = ").Append(meaning.Choices[c].Value);
            }
            text.Append('}');
        }
        if (meaning.Least != null || meaning.Greatest != null)
        {
            text.Append(" in ");
            if (meaning.Least != null)
            {
                text.Append(ScalarText(field.Type, meaning.Least));
            }
            text.Append("..");
            if (meaning.Greatest != null)
            {
                text.Append(ScalarText(field.Type, meaning.Greatest));
            }
        }
        if (meaning.Default != null)
        {
            text.Append(" = ");
            if (field.Repeat == 1)
            {
                text.Append(ScalarText(field.Type, meaning.Default));
            }
            else
            {
                text.Append(Convert.ToHexString(meaning.Default).ToLowerInvariant());
            }
        }
    }

    static string Describe(PayloadElement element)
    {
        if (element.Fields != null && element.Fields.Length == 1 && element.Is(element.Fields[0].Type)
            && element.Fields[0].Meaning == null)
        {
            return PayloadScalars.Name(element.Fields[0].Type);
        }
        if (!element.IsDescribed)
        {
            return element.Size + " bytes";
        }

        System.Text.StringBuilder text = new System.Text.StringBuilder("{");
        for (int i = 0; i < element.Fields.Length; i++)
        {
            PayloadField field = element.Fields[i];
            if (i > 0)
            {
                text.Append(", ");
            }
            text.Append(field.Name).Append(' ').Append(ScalarName(field));
            if (field.Repeat > 1)
            {
                text.Append('×').Append(field.Repeat);
            }
            text.Append(" @").Append(field.Offset);
            DescribeMeaning(text, field);
        }
        return text.Append("} ").Append(element.Size).ToString();
    }
}

/// <summary>What edge data a reference of this relation carries. None for most relations.</summary>
[StructLayout(LayoutKind.Sequential)]
public struct RelationSchema
{
    public PayloadFormat Payload;
}

/// <summary>
/// One kind's schema: what a reader needs to walk, check and write back its nodes without the
/// kind's software.
/// </summary>
public struct KindSchema
{
    /// <summary>The interned handle this schema describes. Index of this schema in KindTable.Schemas.</summary>
    public KindId Kind;

    public StructuralFact Facts;
    public PayloadFormat Payload;

    /// <summary>
    /// Run into KindTable.RelationArena: the relations a schema read from a file of format major 5
    /// or older listed for the kind. A kind lists no relations since major 6 (Quire
    /// docs/proposals/101, decision 5); the list is kept so such a file's content hash stays as it was.
    /// </summary>
    public int RelationOffset;
    public int RelationCount;

    public bool InteriorOpaque
    {
        get { return (Facts & StructuralFact.InteriorOpaque) != 0; }
    }

    public bool ChildOrderSignificant
    {
        get { return (Facts & StructuralFact.ChildOrderSignificant) != 0; }
    }

    public bool Annotates
    {
        get { return (Facts & StructuralFact.Annotation) != 0; }
    }

    public bool EditingOnly
    {
        get { return (Facts & StructuralFact.EditingOnly) != 0; }
    }
}
