using System.Text;
using Supersource.Compare;
using Supersource.Format;
using Supersource.Kinds;
using Xunit;

namespace Supersource.StrangerTests;

/// <summary>
/// A tree's fingerprint needs no family: a reader with none of the libraries that wrote a file
/// gives the same fingerprints for the same tree, whichever writer numbered the file's handles
/// (Quire docs/proposals/102).
/// </summary>
public class Spec_StrangerFingerprint
{
    static byte[] Saved(SourceId family, SourceId identity, bool reversed)
    {
        var file = SourceFile.Create();
        var scene = new QualifiedName(family, 3, "scene");
        var shape = new QualifiedName(family, 5, "shape");
        var lit = new QualifiedName(family, 9, "lit-by");
        KindId sceneKind, shapeKind;
        if (reversed)
        {
            shapeKind = KindTable.Intern(ref file.Table, shape);
            sceneKind = KindTable.Intern(ref file.Table, scene);
        }
        else
        {
            sceneKind = KindTable.Intern(ref file.Table, scene);
            shapeKind = KindTable.Intern(ref file.Table, shape);
        }
        RelationId litBy = KindTable.InternRelation(ref file.Table, lit);
        KindTable.DefineSchema(ref file.Table, sceneKind, StructuralFact.None, PayloadFormat.Opaque, default);
        KindTable.DefineSchema(ref file.Table, shapeKind, StructuralFact.None, PayloadFormat.Opaque, default);

        file.Src.Identity = identity;
        NodeId root = SourceBuild.AddRoot(ref file.Src, sceneKind);
        NodeId lamp = SourceBuild.AddChild(ref file.Src, root, shapeKind);
        SourceBuild.SetPayload(ref file.Src, lamp, Encoding.UTF8.GetBytes("lamp"));
        NodeId table = SourceBuild.AddChild(ref file.Src, root, shapeKind);
        SourceBuild.SetPayload(ref file.Src, table, new byte[] { 1, 2, 3, 4 });
        SourceBuild.AddRef(ref file.Src, table, litBy, lamp);
        return SourceWrite.ToBytes(in file);
    }

    [Fact]
    public void A_stranger_gives_the_same_fingerprints_as_another_writer_s_copy()
    {
        var family = SourceId.Mint();
        var identity = SourceId.Mint();
        SourceFile one = SourceRead.FromBytes(Saved(family, identity, reversed: false));
        SourceFile two = SourceRead.FromBytes(Saved(family, identity, reversed: true));

        Assert.Equal(TreeFingerprint.Of(in one.Src, in one.Table, one.Src.Root),
            TreeFingerprint.Of(in two.Src, in two.Table, two.Src.Root));
        var left = TreeFingerprint.OfChildren(in one.Src, in one.Table, one.Src.Root);
        var right = TreeFingerprint.OfChildren(in two.Src, in two.Table, two.Src.Root);
        Assert.Equal(2, left.Length);
        for (int i = 0; i < left.Length; i++) Assert.Equal(left[i].Fingerprint, right[i].Fingerprint);
    }
}
