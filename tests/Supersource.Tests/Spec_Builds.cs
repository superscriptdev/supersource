using System;
using System.Collections.Generic;
using System.Text;
using Supersource.Format;
using Supersource.Kinds;
using Xunit;

namespace Supersource.Format.Tests;

/// <summary>
/// A build is a source of its own made from an edited one for people who only use it: without what
/// only editing needs, pinned to the state it came from (Quire docs/proposals/104, "Builds").
/// </summary>
public class Spec_Builds
{
    static readonly SourceId Library = new SourceId(0x104, 0x9);

    /// <summary>A picture of two layers, with a comment on one and a guide that a layer refers to.</summary>
    static SourceFile Picture(out NodeId first, out NodeId second)
    {
        SourceFile file = SourceFile.Create(64);
        file.Src.Identity = new SourceId(0x104, 0xA);
        KindId picture = KindTable.Intern(ref file.Table, new QualifiedName(Library, 1, "picture"));
        KindId layer = KindTable.Intern(ref file.Table, new QualifiedName(Library, 2, "layer"));
        KindId comment = KindTable.Intern(ref file.Table, new QualifiedName(Library, 3, "comment"));
        KindId guide = KindTable.Intern(ref file.Table, new QualifiedName(Library, 4, "guide"));
        RelationId snaps = KindTable.InternRelation(ref file.Table, new QualifiedName(Library, 5, "snaps-to"));
        KindTable.DefineSchema(ref file.Table, picture, StructuralFact.ChildOrderSignificant, PayloadFormat.None);
        KindTable.DefineSchema(ref file.Table, layer, StructuralFact.None, PayloadFormat.Opaque);
        KindTable.DefineSchema(ref file.Table, comment, StructuralFact.EditingOnly | StructuralFact.Annotation, PayloadFormat.Text);
        KindTable.DefineSchema(ref file.Table, guide, StructuralFact.EditingOnly, PayloadFormat.One(PayloadScalar.I32));

        NodeId root = SourceBuild.AddRoot(ref file.Src, picture);
        first = SourceBuild.AddChild(ref file.Src, root, layer);
        SourceBuild.SetPayload(ref file.Src, first, new byte[] { 1, 2, 3 });
        second = SourceBuild.AddChild(ref file.Src, root, layer);
        SourceBuild.SetPayload(ref file.Src, second, new byte[] { 4, 5 });
        NodeId note = SourceBuild.AddChild(ref file.Src, first, comment);
        SourceBuild.SetPayload(ref file.Src, note, Encoding.UTF8.GetBytes("darker here"));
        NodeId line = SourceBuild.AddChild(ref file.Src, root, guide);
        SourceBuild.SetPayload(ref file.Src, line, BitConverter.GetBytes(16));
        SourceBuild.AddRef(ref file.Src, second, snaps, line);
        return file;
    }

    static int CountOf(in SourceFile file, string kind)
    {
        int count = 0;
        for (long i = Source.NextLive(in file.Src, 0); i < file.Src.NodeCount; i = Source.NextLive(in file.Src, i + 1))
        {
            if (KindTable.NameOf(in file.Table, file.Src.Nodes[i].Kind).Name == kind) count++;
        }
        return count;
    }

    [Fact]
    public void A_build_leaves_out_comments_and_guides_pins_the_state_it_came_from_and_builds_again_to_one_hash()
    {
        SourceFile edited = Picture(out NodeId first, out NodeId second);
        ContentHash state = SourceHash.Of(in edited);
        SourceFile build = Builds.Make(in edited);

        Assert.Equal(0, CountOf(in build, "comment"));
        Assert.Equal(0, CountOf(in build, "guide"));
        Assert.Equal(2, CountOf(in build, "layer"));
        Assert.Equal(0, SourceWalk.References(in build.Src, second).Length);
        Assert.Equal(new byte[] { 1, 2, 3 }, SourceWalk.Payload(in build.Src, first).ToArray());
        Assert.Equal(1, CountOf(in edited, "comment"));

        Assert.True(Builds.MadeFrom(in build, out SourceId from, out ContentHash pinned));
        Assert.Equal(edited.Src.Identity, from);
        Assert.Equal(state, pinned);
        Assert.NotEqual(edited.Src.Identity, build.Src.Identity);
        Assert.Equal(Described.Sealed, build.Described);

        SourceFile edited2 = Picture(out _, out _);
        SourceFile again = Builds.Make(in edited2);
        Assert.Equal(SourceHash.Of(in build), SourceHash.Of(in again));

        // Saved Sealed, it reads with the program's own shapes.
        byte[] bytes = SourceWrite.ToBlocks(in build);
        SourceFile read = SourceRead.FromBytes(bytes, new ShapeSource { Known = build.Table });
        Assert.Equal(SourceHash.Of(in build), SourceHash.Of(in read));
        Assert.True(Builds.MadeFrom(in read, out _, out ContentHash readPin));
        Assert.Equal(state, readPin);
    }

    [Fact]
    public void A_build_gives_a_kind_what_its_export_answers()
    {
        SourceFile edited = Picture(out NodeId first, out NodeId second);
        var exports = new Dictionary<QualifiedName, Builds.Export>
        {
            // The picture flattens its layers into one.
            [new QualifiedName(Library, 1, "picture")] = (ref SourceFile build, NodeId node) =>
            {
                SourceBuild.Delete(ref build.Src, second);
                SourceBuild.SetPayload(ref build.Src, first, new byte[] { 9 });
            },
        };
        SourceFile build = Builds.Make(in edited, exports);
        Assert.Equal(1, CountOf(in build, "layer"));
        Assert.Equal(new byte[] { 9 }, SourceWalk.Payload(in build.Src, first).ToArray());
        Assert.Equal(2, CountOf(in edited, "layer"));
    }
}
