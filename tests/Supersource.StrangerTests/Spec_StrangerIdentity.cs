using System.Text;
using Supersource.Format;
using Supersource.Kinds;
using Xunit;

namespace Supersource.StrangerTests;

/// <summary>
/// A reader without a family keeps each kind's identity and label as the file carries them
/// (Quire docs/proposals/101, decision 4).
/// </summary>
public class Spec_StrangerIdentity
{
    [Fact]
    public void A_stranger_keeps_the_identities_and_labels_of_a_family_it_does_not_have()
    {
        var family = SourceId.Mint();
        var paragraph = new QualifiedName(family, 7, "paragraph");
        // Two kinds of one family may share a label, as two nested modules may each declare `item`.
        var first = new QualifiedName(family, 11, "item");
        var second = new QualifiedName(family, 12, "item");
        var comments = new QualifiedName(family, 9, "comments_on");

        SourceFile file = SourceFile.Create(16);
        SourceBuild.MintIdentity(ref file.Src);
        KindId p = KindTable.Intern(ref file.Table, paragraph);
        KindId a = KindTable.Intern(ref file.Table, first);
        KindId b = KindTable.Intern(ref file.Table, second);
        RelationId r = KindTable.InternRelation(ref file.Table, comments);
        KindTable.DefineSchema(ref file.Table, p, StructuralFact.ChildOrderSignificant, PayloadFormat.Text);
        KindTable.DefineSchema(ref file.Table, a, StructuralFact.None, PayloadFormat.Text);
        KindTable.DefineSchema(ref file.Table, b, StructuralFact.None, PayloadFormat.None);
        KindTable.DefineRelation(ref file.Table, r, PayloadFormat.None);

        NodeId root = SourceBuild.AddRoot(ref file.Src, p);
        SourceBuild.SetPayload(ref file.Src, root, Encoding.UTF8.GetBytes("the stranger test"));
        NodeId one = SourceBuild.AddChild(ref file.Src, root, a);
        SourceBuild.SetPayload(ref file.Src, one, Encoding.UTF8.GetBytes("one"));
        NodeId two = SourceBuild.AddChild(ref file.Src, root, b);
        SourceBuild.AddRef(ref file.Src, two, r, root);

        byte[] saved = SourceWrite.ToBytes(in file);
        SourceFile read = SourceRead.FromBytes(saved);

        QualifiedName readOne = KindTable.NameOf(in read.Table, read.Src.Nodes[one.Index].Kind);
        QualifiedName readTwo = KindTable.NameOf(in read.Table, read.Src.Nodes[two.Index].Kind);
        Assert.Equal(first, readOne);
        Assert.Equal(second, readTwo);
        Assert.Equal("item", readOne.Name);
        Assert.Equal("item", readTwo.Name);
        Assert.NotEqual(read.Src.Nodes[one.Index].Kind, read.Src.Nodes[two.Index].Kind);
        Assert.Equal(PayloadFormat.Text, KindTable.SchemaOf(in read.Table, read.Src.Nodes[one.Index].Kind).Payload);
        Assert.Equal(PayloadFormat.None, KindTable.SchemaOf(in read.Table, read.Src.Nodes[two.Index].Kind).Payload);

        Ref edge = SourceWalk.References(in read.Src, two)[0];
        QualifiedName relation = KindTable.RelationNameOf(in read.Table, edge.Relation);
        Assert.Equal(comments, relation);
        Assert.Equal("comments_on", relation.Name);

        Assert.Equal(saved, SourceWrite.ToBytes(in read));
        Assert.Equal(SourceHash.Of(in file), SourceHash.Of(in read));
    }
}
