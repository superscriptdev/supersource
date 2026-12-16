using System;

namespace Supersource.Kinds;
/// <summary>
/// Interns kinds and relations, each known by its identity (<see cref="QualifiedName"/>), into local
/// handles. Handles are meaningful only within this table. An interned kind may have no defined
/// schema.
///
/// Each identity carries the label it is shown by, and the table finds a kind by its identity and,
/// for an identity made from a name, by its library and label: such a name stands for the kind its
/// library calls by that name, so it finds the kind of that label whatever its identity, and a kind
/// interned by a made name takes the identity its library states once the table interns that. A
/// file of format major 5 names its kinds so, and C# that names a kind by its library and text does.
/// Two kinds may share a label; a made name then finds the first interned.
/// </summary>
public struct KindTable
{
    /// <summary>Indexed by KindId.Value.</summary>
    public KindSchema[] Schemas;

    /// <summary>Each kind's identity, with the label it is shown by.</summary>
    public QualifiedName[] KindNames;
    public bool[] SchemaDefined;
    public int KindCount;

    /// <summary>Indexed by RelationId.Value.</summary>
    public QualifiedName[] RelationNames;

    /// <summary>What an edge of each relation carries, parallel to <see cref="RelationNames"/>.</summary>
    public RelationSchema[] RelationSchemas;

    public int RelationCount;

    /// <summary>Backing store for the relations a schema read from a major-5 file listed.</summary>
    public RelationId[] RelationArena;
    public int RelationArenaUsed;

    /// <summary>
    /// Counts every change to the names or schemas, so a save can tell whether the table it last
    /// wrote is still the one it holds. A table change is not an operation on the graph, and a
    /// journal could not carry it.
    /// </summary>
    public int Revision;

    // By identity, and by library and label.
    int[] kindBuckets;
    int[] relationBuckets;
    int[] kindLabels;
    int[] relationLabels;

    public static KindTable Create(int capacity = 64)
    {
        if (capacity < 8)
        {
            capacity = 8;
        }

        KindTable t = default;
        t.Schemas = new KindSchema[capacity];
        t.KindNames = new QualifiedName[capacity];
        t.SchemaDefined = new bool[capacity];
        t.KindCount = 0;
        t.RelationNames = new QualifiedName[capacity];
        t.RelationSchemas = new RelationSchema[capacity];
        t.RelationCount = 0;
        t.RelationArena = new RelationId[capacity];
        t.RelationArenaUsed = 0;
        t.kindBuckets = new int[NextPowerOfTwo(capacity * 2)];
        t.relationBuckets = new int[NextPowerOfTwo(capacity * 2)];
        t.kindLabels = new int[NextPowerOfTwo(capacity * 2)];
        t.relationLabels = new int[NextPowerOfTwo(capacity * 2)];
        return t;
    }

    /// <summary>
    /// An independent copy that interns the same names in the same slots, so a KindId or
    /// RelationId taken from the original addresses the same kind in the copy. Interning a new
    /// name into either table afterwards does not affect the other. Qualified names are immutable
    /// and are shared rather than duplicated.
    /// </summary>
    public static KindTable Clone(in KindTable t)
    {
        KindTable into = default;
        into.Schemas = t.Schemas == null ? null : (KindSchema[])t.Schemas.Clone();
        into.KindNames = t.KindNames == null ? null : (QualifiedName[])t.KindNames.Clone();
        into.SchemaDefined = t.SchemaDefined == null ? null : (bool[])t.SchemaDefined.Clone();
        into.KindCount = t.KindCount;
        into.RelationNames = t.RelationNames == null ? null : (QualifiedName[])t.RelationNames.Clone();
        into.RelationSchemas =
            t.RelationSchemas == null ? null : (RelationSchema[])t.RelationSchemas.Clone();
        into.RelationCount = t.RelationCount;
        into.RelationArena = t.RelationArena == null ? null : (RelationId[])t.RelationArena.Clone();
        into.RelationArenaUsed = t.RelationArenaUsed;
        into.Revision = t.Revision;
        // The lookups are built again from the names up to the counts, never copied: a copy of a
        // table shares its arrays with the table it was copied from, which may have interned more
        // names into them since, and copied lookups would find those past the counts.
        into.kindBuckets = t.kindBuckets;
        into.kindLabels = t.kindLabels;
        into.relationBuckets = t.relationBuckets;
        into.relationLabels = t.relationLabels;
        if (into.kindBuckets != null)
        {
            Rehash(ref into.kindBuckets, into.KindNames, into.KindCount);
            Rehash(ref into.kindLabels, into.KindNames, into.KindCount, byLabel: true);
        }
        if (into.relationBuckets != null)
        {
            Rehash(ref into.relationBuckets, into.RelationNames, into.RelationCount);
            Rehash(ref into.relationLabels, into.RelationNames, into.RelationCount, byLabel: true);
        }
        return into;
    }

    /// <summary>
    /// The handle of a kind, allocating one if the table has none. Does not define a schema. A name
    /// made from its label finds the kind of that label in its library; a stated identity takes the
    /// place of a made name of its label, keeping its handle.
    /// </summary>
    public static KindId Intern(ref KindTable t, QualifiedName name)
    {
        int found = Find(t.kindBuckets, t.kindLabels, t.KindNames, name, out bool made);
        if (found >= 0)
        {
            if (made && !name.IsMadeFromLabel)
            {
                // The library states the identity a made name stood for.
                t.KindNames[found] = name.Labelled(t.KindNames[found].Name);
                Rehash(ref t.kindBuckets, t.KindNames, t.KindCount);
                t.Revision++;
            }
            return new KindId(found);
        }

        EnsureKindCapacity(ref t, t.KindCount + 1);

        int index = t.KindCount;
        t.KindCount++;
        t.KindNames[index] = name;
        t.SchemaDefined[index] = false;
        t.Schemas[index] = default;
        t.Schemas[index].Kind = new KindId(index);
        t.Revision++;
        Index(ref t.kindBuckets, ref t.kindLabels, t.KindNames, t.KindCount, index);
        return new KindId(index);
    }

    /// <summary>
    /// Handle for this identity if the table has one, found as <see cref="Intern"/> finds it,
    /// KindId.Unknown otherwise. Never allocates.
    /// </summary>
    public static KindId Lookup(in KindTable t, QualifiedName name)
    {
        int found = Find(t.kindBuckets, t.kindLabels, t.KindNames, name, out _);
        return found < 0 ? KindId.Unknown : new KindId(found);
    }

    /// <summary>The kind's identity, with the label it is shown by.</summary>
    public static QualifiedName NameOf(in KindTable t, KindId kind)
    {
        if (kind.Value < 0 || kind.Value >= t.KindCount)
        {
            return default;
        }
        return t.KindNames[kind.Value];
    }

    /// <summary>Returns whether the table has a defined schema for the kind.</summary>
    public static bool HasSchema(in KindTable t, KindId kind)
    {
        return kind.Value >= 0 && kind.Value < t.KindCount && t.SchemaDefined[kind.Value];
    }

    /// <summary>
    /// Returns the schema, or all-zero facts when undefined. Use HasSchema to distinguish an absent
    /// definition from declared zero values.
    /// </summary>
    public static KindSchema SchemaOf(in KindTable t, KindId kind)
    {
        if (kind.Value < 0 || kind.Value >= t.KindCount)
        {
            return default;
        }
        return t.Schemas[kind.Value];
    }

    /// <summary>Defines a kind's facts and payload format.</summary>
    public static void DefineSchema(ref KindTable t, KindId kind, StructuralFact facts, PayloadFormat payload)
    {
        if (kind.Value < 0 || kind.Value >= t.KindCount)
        {
            throw new ArgumentOutOfRangeException(nameof(kind));
        }

        t.Schemas[kind.Value].Kind = kind;
        t.Schemas[kind.Value].Facts = facts;
        t.Schemas[kind.Value].Payload = payload;
        t.SchemaDefined[kind.Value] = true;
        t.Revision++;
    }

    /// <summary>
    /// Defines a kind's facts and payload format, keeping <paramref name="listed"/> as the relations
    /// its schema lists when there are any. A kind lists no relations since format major 6 (Quire
    /// docs/proposals/101, decision 5): what a major-5 file listed is kept for its content hash, and
    /// a copy of such a schema passes it on. An empty list leaves what the kind listed as it was.
    /// </summary>
    public static void DefineSchema(
        ref KindTable t,
        KindId kind,
        StructuralFact facts,
        PayloadFormat payload,
        ReadOnlySpan<RelationId> listed)
    {
        DefineSchema(ref t, kind, facts, payload);
        if (listed.Length == 0)
        {
            return;
        }

        EnsureRelationArenaCapacity(ref t, t.RelationArenaUsed + listed.Length);
        int offset = t.RelationArenaUsed;
        for (int i = 0; i < listed.Length; i++)
        {
            t.RelationArena[offset + i] = listed[i];
        }
        t.RelationArenaUsed += listed.Length;
        t.Schemas[kind.Value].RelationOffset = offset;
        t.Schemas[kind.Value].RelationCount = listed.Length;
    }

    /// <summary>
    /// State what an edge of this relation carries. Most carry nothing, which is the
    /// default and needs no call.
    /// </summary>
    public static void DefineRelation(ref KindTable t, RelationId relation, PayloadFormat payload)
    {
        if (relation.Value < 0 || relation.Value >= t.RelationCount)
        {
            throw new ArgumentOutOfRangeException(nameof(relation));
        }

        t.RelationSchemas[relation.Value].Payload = payload;
        t.Revision++;
    }

    /// <summary>What an edge of this relation carries. None for a relation nobody described.</summary>
    public static RelationSchema RelationSchemaOf(in KindTable t, RelationId relation)
    {
        if (relation.Value < 0 || relation.Value >= t.RelationCount)
        {
            return default;
        }
        return t.RelationSchemas[relation.Value];
    }

    /// <summary>
    /// The relations a schema read from a file of format major 5 or older listed for the kind, kept
    /// for that file's content hash. A kind lists none since major 6.
    /// </summary>
    public static ReadOnlySpan<RelationId> UsedRelations(in KindTable t, KindId kind)
    {
        if (kind.Value < 0 || kind.Value >= t.KindCount)
        {
            return ReadOnlySpan<RelationId>.Empty;
        }
        return new ReadOnlySpan<RelationId>(
            t.RelationArena,
            t.Schemas[kind.Value].RelationOffset,
            t.Schemas[kind.Value].RelationCount);
    }

    /// <summary>
    /// Renames a kind. Within its library a rename changes the label and keeps the kind, its
    /// identity and its handle, even where another kind has that label. Into another library it
    /// takes the identity <paramref name="to"/> names, or reports the kind that already has it as
    /// the survivor, whose handle KindRename then moves the nodes onto. Retired slots keep their
    /// old names. False when the table has no kind <paramref name="from"/> names.
    /// </summary>
    public static bool Rename(
        ref KindTable t,
        QualifiedName from,
        QualifiedName to,
        out KindId survivor,
        out KindId retired)
    {
        t.Revision++;
        bool renamed = Rename(ref t.KindNames, ref t.kindBuckets, ref t.kindLabels, t.KindCount,
            from, to, out int kept, out int gone);
        survivor = kept < 0 ? KindId.Unknown : new KindId(kept);
        retired = gone < 0 ? KindId.Unknown : new KindId(gone);
        return renamed;
    }

    /// <summary>The relation counterpart of <see cref="Rename"/>, with the same outcomes.</summary>
    public static bool RenameRelation(
        ref KindTable t,
        QualifiedName from,
        QualifiedName to,
        out RelationId survivor,
        out RelationId retired)
    {
        t.Revision++;
        bool renamed = Rename(ref t.RelationNames, ref t.relationBuckets, ref t.relationLabels, t.RelationCount,
            from, to, out int kept, out int gone);
        survivor = kept < 0 ? RelationId.Unknown : new RelationId(kept);
        retired = gone < 0 ? RelationId.Unknown : new RelationId(gone);
        return renamed;
    }

    static bool Rename(
        ref QualifiedName[] names,
        ref int[] buckets,
        ref int[] labels,
        int count,
        QualifiedName from,
        QualifiedName to,
        out int survivor,
        out int retired)
    {
        survivor = -1;
        retired = -1;

        int old = Find(buckets, labels, names, from, out _);
        if (old < 0)
        {
            return false;
        }

        if (to.Library == names[old].Library)
        {
            names[old] = names[old].Labelled(to.Name);
            Rehash(ref labels, names, count, byLabel: true);
            survivor = old;
            return true;
        }

        int existing = Find(buckets, labels, names, to, out _);
        if (existing >= 0)
        {
            survivor = existing;
            if (existing != old)
            {
                retired = old;
            }
            return true;
        }

        names[old] = to;
        Rehash(ref buckets, names, count);
        Rehash(ref labels, names, count, byLabel: true);
        survivor = old;
        return true;
    }

    /// <summary>The relation counterpart of <see cref="Intern"/>.</summary>
    public static RelationId InternRelation(ref KindTable t, QualifiedName name)
    {
        int found = Find(t.relationBuckets, t.relationLabels, t.RelationNames, name, out bool made);
        if (found >= 0)
        {
            if (made && !name.IsMadeFromLabel)
            {
                t.RelationNames[found] = name.Labelled(t.RelationNames[found].Name);
                Rehash(ref t.relationBuckets, t.RelationNames, t.RelationCount);
                t.Revision++;
            }
            return new RelationId(found);
        }

        EnsureRelationCapacity(ref t, t.RelationCount + 1);

        int index = t.RelationCount;
        t.RelationCount++;
        t.RelationNames[index] = name;
        t.RelationSchemas[index] = default;
        t.Revision++;
        Index(ref t.relationBuckets, ref t.relationLabels, t.RelationNames, t.RelationCount, index);
        return new RelationId(index);
    }

    /// <summary>The relation counterpart of <see cref="Lookup"/>.</summary>
    public static RelationId LookupRelation(in KindTable t, QualifiedName name)
    {
        int found = Find(t.relationBuckets, t.relationLabels, t.RelationNames, name, out _);
        return found < 0 ? RelationId.Unknown : new RelationId(found);
    }

    /// <summary>The relation's identity, with the label it is shown by.</summary>
    public static QualifiedName RelationNameOf(in KindTable t, RelationId relation)
    {
        if (relation.Value < 0 || relation.Value >= t.RelationCount)
        {
            return default;
        }
        return t.RelationNames[relation.Value];
    }

    /// <summary>
    /// The slot of the entry a name finds, or -1. By identity first. A made name then finds the
    /// first entry of its library and label, and a stated identity the first entry of its label
    /// whose own identity is made from that label, which <paramref name="madeEntry"/> reports, so
    /// the caller can give it the stated identity.
    /// </summary>
    static int Find(int[] buckets, int[] labels, QualifiedName[] names, QualifiedName name, out bool madeEntry)
    {
        madeEntry = false;
        if (buckets == null)
        {
            return -1;
        }

        int slot = buckets[FindBucket(buckets, names, name)];
        if (slot != 0)
        {
            return slot - 1;
        }
        if (name.Name == null)
        {
            return -1;
        }

        int mask = labels.Length - 1;
        int at = QualifiedName.LabelHash(name.Library, name.Name) & mask;
        while (true)
        {
            int entry = labels[at];
            if (entry == 0)
            {
                return -1;
            }
            QualifiedName held = names[entry - 1];
            if (held.Library == name.Library && string.Equals(held.Name, name.Name, StringComparison.Ordinal)
                && (name.IsMadeFromLabel || held.IsMadeFromLabel))
            {
                madeEntry = held.IsMadeFromLabel;
                return entry - 1;
            }
            at = (at + 1) & mask;
        }
    }

    // Linear probing in power-of-two tables: one by identity, holding each identity once, and one by
    // library and label, holding every entry, so a label finds each kind that has it in the order
    // they were interned.

    static int FindBucket(int[] buckets, QualifiedName[] names, QualifiedName name)
    {
        int mask = buckets.Length - 1;
        int at = name.GetHashCode() & mask;

        while (true)
        {
            int slot = buckets[at];
            if (slot == 0)
            {
                return at;
            }
            if (names[slot - 1] == name)
            {
                return at;
            }
            at = (at + 1) & mask;
        }
    }

    static int FreeLabelBucket(int[] labels, QualifiedName name)
    {
        int mask = labels.Length - 1;
        int at = QualifiedName.LabelHash(name.Library, name.Name) & mask;
        while (labels[at] != 0)
        {
            at = (at + 1) & mask;
        }
        return at;
    }

    static void Index(ref int[] buckets, ref int[] labels, QualifiedName[] names, int count, int index)
    {
        if ((count + 1) * 2 > buckets.Length)
        {
            Rehash(ref buckets, names, count);
            Rehash(ref labels, names, count, byLabel: true);
            return;
        }
        buckets[FindBucket(buckets, names, names[index])] = index + 1;
        labels[FreeLabelBucket(labels, names[index])] = index + 1;
    }

    static void Rehash(ref int[] buckets, QualifiedName[] names, int count, bool byLabel = false)
    {
        int size = buckets.Length;
        while ((count + 1) * 2 > size)
        {
            size *= 2;
        }
        buckets = new int[size];
        for (int i = 0; i < count; i++)
        {
            if (byLabel)
            {
                buckets[FreeLabelBucket(buckets, names[i])] = i + 1;
            }
            else
            {
                int at = FindBucket(buckets, names, names[i]);
                if (buckets[at] == 0)
                {
                    buckets[at] = i + 1;
                }
            }
        }
    }

    static void EnsureKindCapacity(ref KindTable t, int needed)
    {
        if (t.Schemas.Length >= needed)
        {
            return;
        }

        int size = t.Schemas.Length;
        while (size < needed)
        {
            size *= 2;
        }
        Array.Resize(ref t.Schemas, size);
        Array.Resize(ref t.KindNames, size);
        Array.Resize(ref t.SchemaDefined, size);
    }

    static void EnsureRelationCapacity(ref KindTable t, int needed)
    {
        if (t.RelationNames.Length >= needed)
        {
            return;
        }

        int size = t.RelationNames.Length;
        while (size < needed)
        {
            size *= 2;
        }
        Array.Resize(ref t.RelationNames, size);
        Array.Resize(ref t.RelationSchemas, size);
    }

    static void EnsureRelationArenaCapacity(ref KindTable t, int needed)
    {
        if (t.RelationArena.Length >= needed)
        {
            return;
        }

        int size = t.RelationArena.Length;
        while (size < needed)
        {
            size *= 2;
        }
        Array.Resize(ref t.RelationArena, size);
    }

    static int NextPowerOfTwo(int n)
    {
        int p = 8;
        while (p < n)
        {
            p *= 2;
        }
        return p;
    }
}
