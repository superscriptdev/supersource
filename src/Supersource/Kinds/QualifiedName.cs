using System;

namespace Supersource.Kinds;
/// <summary>
/// A kind's or relation's identity, with its name as a label. The identity is the library that
/// declares it and a number within that library: a number the library states, as a declaration's
/// node does in a library written as text, or one made from a name. Unlike interned handles,
/// identities can be compared across independently loaded sources.
///
/// The name is a label, not part of the identity: a rename changes the label and keeps the kind,
/// and two kinds may share a label. A number made from a name stands for the kind the library calls
/// by that name, which is how a kind is named in a file of format major 5 and older.
/// <see cref="KindTable"/> resolves such a name to the kind its library states for it, when the
/// table holds one.
///
/// A library written in C# gives each kind the number made from the name it was first given,
/// which never changes: a kind renamed there is <see cref="Renamed"/>, and keeps the identity every
/// file written before the rename holds.
/// </summary>
public readonly struct QualifiedName : IEquatable<QualifiedName>
{
    /// <summary>Identity of the kind library source that declares this name.</summary>
    public readonly SourceId Library;

    /// <summary>
    /// The number that, with the library, is the kind's identity: one the library states, or one
    /// made from a name, which has its top bit set (<see cref="MadeFrom"/>).
    /// </summary>
    public readonly ulong Local;

    /// <summary>The name the kind is shown by: a label, never part of its identity.</summary>
    public readonly string Name;

    /// <summary>The kind the library calls <paramref name="name"/>: an identity made from the name.</summary>
    public QualifiedName(SourceId library, string name)
    {
        Library = library;
        Local = name == null ? 0 : MadeFrom(name);
        Name = name;
    }

    /// <summary>A kind of the identity a library states, shown by <paramref name="name"/>.</summary>
    public QualifiedName(SourceId library, ulong local, string name)
    {
        Library = library;
        Local = local;
        Name = name;
    }

    public bool IsNone
    {
        get { return Name == null; }
    }

    /// <summary>The same identity shown by another label.</summary>
    public QualifiedName Labelled(string name)
    {
        return new QualifiedName(Library, Local, name);
    }

    /// <summary>
    /// A kind of a library written in C# that was first called <paramref name="first"/> and is now
    /// shown by <paramref name="name"/>: the identity made from its first name, which files written
    /// before the rename hold.
    /// </summary>
    public static QualifiedName Renamed(SourceId library, string first, string name)
    {
        return new QualifiedName(library, MadeFrom(first), name);
    }

    /// <summary>
    /// Whether the identity is the one made from the label it carries, so it names the kind its
    /// library calls by that label rather than one the library stated.
    /// </summary>
    public bool IsMadeFromLabel
    {
        get { return Name != null && Local == MadeFrom(Name); }
    }

    /// <summary>The top bit, set in every number made from a name and in none a library states.</summary>
    public const ulong Made = 1UL << 63;

    /// <summary>
    /// The number made from a name: FNV-1a over its UTF-8 bytes, with the top bit set. Files hold it,
    /// so it is fixed for good.
    /// </summary>
    public static ulong MadeFrom(string name)
    {
        const ulong Offset = 14695981039346656037UL;
        const ulong Prime = 1099511628211UL;

        ulong hash = Offset;
        byte[] bytes = System.Text.Encoding.UTF8.GetBytes(name);
        for (int i = 0; i < bytes.Length; i++)
        {
            hash = (hash ^ bytes[i]) * Prime;
        }
        return hash | Made;
    }

    public bool Equals(QualifiedName other)
    {
        return Library == other.Library && Local == other.Local;
    }

    public override bool Equals(object obj)
    {
        return obj is QualifiedName other && Equals(other);
    }

    /// <summary>FNV-1a over the library ID and the number, stable across processes.</summary>
    public override int GetHashCode()
    {
        const ulong Offset = 14695981039346656037UL;
        const ulong Prime = 1099511628211UL;

        ulong hash = Offset;
        hash = Mix(hash, Library.Hi, Prime);
        hash = Mix(hash, Library.Lo, Prime);
        hash = Mix(hash, Local, Prime);
        return (int)(hash ^ (hash >> 32));
    }

    /// <summary>A hash of a library and a label, for finding a kind by the name it is shown by.</summary>
    internal static int LabelHash(SourceId library, string name)
    {
        const ulong Offset = 14695981039346656037UL;
        const ulong Prime = 1099511628211UL;

        ulong hash = Offset;
        hash = Mix(hash, library.Hi, Prime);
        hash = Mix(hash, library.Lo, Prime);
        if (name != null)
        {
            for (int i = 0; i < name.Length; i++)
            {
                char c = name[i];
                hash = (hash ^ (byte)(c & 0xFF)) * Prime;
                hash = (hash ^ (byte)(c >> 8)) * Prime;
            }
        }
        return (int)(hash ^ (hash >> 32));
    }

    static ulong Mix(ulong hash, ulong value, ulong prime)
    {
        for (int i = 0; i < 8; i++)
        {
            hash = (hash ^ (byte)(value >> (i * 8))) * prime;
        }
        return hash;
    }

    public static bool operator ==(QualifiedName a, QualifiedName b)
    {
        return a.Equals(b);
    }

    public static bool operator !=(QualifiedName a, QualifiedName b)
    {
        return !a.Equals(b);
    }

    public override string ToString()
    {
        return Library.ToString() + "/" + (Name ?? "<none>");
    }
}
