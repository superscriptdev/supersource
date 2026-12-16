using System;
using System.Collections.Generic;
using System.Security.Cryptography;
using Supersource.Kinds;

namespace Supersource.Format;

/// <summary>
/// A build: a source of its own made from an edited one for people who only read, play or run it
/// (Quire docs/proposals/104, "Builds"). The edited source stays whole.
/// </summary>
public static class Builds
{
    /// <summary>The relation from a build's root to the dependency on the state it was made from.</summary>
    public static readonly QualifiedName BuiltFrom = new(ExternalKinds.Library, "built-from");

    /// <summary>
    /// What a kind gives a build in place of what an editor keeps, such as a picture's layers flattened
    /// into one: called with the build and each node of the kind, after the editing-only nodes are gone.
    /// </summary>
    public delegate void Export(ref SourceFile build, NodeId node);

    /// <summary>
    /// A generic build. It copies the source, leaves out every node of an editing-only kind with what it
    /// contains and the edges into it, calls <paramref name="exports"/> for each node of a kind it names,
    /// pins the exact state it was made from, and saves Sealed unless <paramref name="settings"/> says
    /// otherwise. The build's identity follows from the edited source's, so one state builds to one
    /// content hash.
    /// </summary>
    public static SourceFile Make(in SourceFile edited, IReadOnlyDictionary<QualifiedName, Export> exports = null,
        SaveSettings? settings = null, string locator = null)
    {
        SourceFile build = SourceFile.Create(16);
        build.Table = KindTable.Clone(in edited.Table);
        build.Src = SourceCompact.Compact(in edited.Src);
        build.Src.Identity = IdentityOf(edited.Src.Identity);
        build.LibraryVersions = edited.LibraryVersions == null ? null : new(edited.LibraryVersions);
        build.Use(settings ?? new SaveSettings(Described.Sealed, 0, true));

        LeaveOutEditing(ref build);

        if (exports != null && exports.Count > 0)
        {
            for (long i = Source.NextLive(in build.Src, 0); i < build.Src.NodeCount; i = Source.NextLive(in build.Src, i + 1))
            {
                QualifiedName kind = KindTable.NameOf(in build.Table, build.Src.Nodes[i].Kind);
                if (exports.TryGetValue(kind, out Export export)) export(ref build, new NodeId(i));
            }
        }

        ExternalKinds.Ids ids = ExternalKinds.Install(ref build.Table);
        RelationId builtFrom = KindTable.InternRelation(ref build.Table, BuiltFrom);
        NodeId pin = ExternalKinds.DependencyFor(ref build.Src, in ids, edited.Src.Identity, SourceHash.Of(in edited), locator);
        SourceBuild.AddRef(ref build.Src, build.Src.Root, builtFrom, pin);
        return build;
    }

    /// <summary>The source and the state a build was made from, or false for a source that is no build.</summary>
    public static bool MadeFrom(in SourceFile build, out SourceId source, out ContentHash state)
    {
        source = default;
        state = default;
        RelationId builtFrom = KindTable.LookupRelation(in build.Table, BuiltFrom);
        if (builtFrom.Value < 0 || build.Src.Root.IsNone) return false;
        foreach (Ref edge in SourceWalk.References(in build.Src, build.Src.Root))
        {
            if (edge.Relation.Value != builtFrom.Value || !build.Src.IsLive(edge.Target)) continue;
            return ExternalKinds.TryDecodeDependency(SourceWalk.Payload(in build.Src, edge.Target), out source, out state, out _);
        }
        return false;
    }

    static SourceId IdentityOf(SourceId edited)
    {
        Span<byte> made = stackalloc byte[32];
        Span<byte> from = stackalloc byte[16 + 17];
        "supersource build"u8.CopyTo(from);
        BitConverter.TryWriteBytes(from.Slice(17), edited.Hi);
        BitConverter.TryWriteBytes(from.Slice(25), edited.Lo);
        SHA256.HashData(from, made);
        return new SourceId(BitConverter.ToUInt64(made), BitConverter.ToUInt64(made.Slice(8)));
    }

    static void LeaveOutEditing(ref SourceFile build)
    {
        for (long i = Source.NextLive(in build.Src, 0); i < build.Src.NodeCount; i = Source.NextLive(in build.Src, i + 1))
        {
            NodeId node = new NodeId(i);
            if (node.Index == build.Src.Root.Index) continue;
            KindId kind = build.Src.Nodes[i].Kind;
            if (KindTable.HasSchema(in build.Table, kind)
                && (KindTable.SchemaOf(in build.Table, kind).Facts & StructuralFact.EditingOnly) != 0)
            {
                SourceBuild.Delete(ref build.Src, node);
            }
        }

        // An edge into what was left out goes with it.
        for (long i = Source.NextLive(in build.Src, 0); i < build.Src.NodeCount; i = Source.NextLive(in build.Src, i + 1))
        {
            NodeId node = new NodeId(i);
            ReadOnlySpan<Ref> refs = SourceWalk.References(in build.Src, node);
            for (int r = refs.Length - 1; r >= 0; r--)
            {
                NodeId target = SourceWalk.References(in build.Src, node)[r].Target;
                if (!target.IsNone && !build.Src.IsLive(target)) SourceBuild.RemoveRef(ref build.Src, node, r);
            }
        }
    }
}
