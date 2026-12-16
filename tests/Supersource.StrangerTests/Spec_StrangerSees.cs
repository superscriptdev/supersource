using System.Text;
using Supersource.Format;
using Supersource.Kinds;
using Xunit;

namespace Supersource.StrangerTests;

/// <summary>
/// The code family's `sees` relation, a module's edge to a module it reads by name (Quire
/// docs/proposals/204), arrived as a relation the family added without a change of the format. A
/// reader without the family keeps each edge, its order and its relation's name.
/// </summary>
public class Spec_StrangerSees
{
    // Exactly what a stranger would have: names copied off the wire, not linked.
    static readonly SourceId Code = new SourceId(0x5375706572736372UL, 0x6970745F636F6465UL);

    [Fact]
    public void A_stranger_keeps_the_modules_a_module_uses_in_their_order()
    {
        SourceFile file = SourceFile.Create(16);
        SourceBuild.MintIdentity(ref file.Src);
        KindId module = KindTable.Intern(ref file.Table, new QualifiedName(Code, "module"));
        RelationId sees = KindTable.InternRelation(ref file.Table, new QualifiedName(Code, "sees"));
        KindTable.DefineSchema(ref file.Table, module, StructuralFact.None, PayloadFormat.Text);
        KindTable.DefineRelation(ref file.Table, sees, PayloadFormat.None);

        NodeId root = SourceBuild.AddRoot(ref file.Src, module);
        SourceBuild.SetPayload(ref file.Src, root, Encoding.UTF8.GetBytes("toolkit"));
        NodeId core = SourceBuild.AddChild(ref file.Src, root, module);
        SourceBuild.SetPayload(ref file.Src, core, Encoding.UTF8.GetBytes("core"));
        NodeId motion = SourceBuild.AddChild(ref file.Src, root, module);
        SourceBuild.SetPayload(ref file.Src, motion, Encoding.UTF8.GetBytes("motion"));
        NodeId input = SourceBuild.AddChild(ref file.Src, root, module);
        SourceBuild.SetPayload(ref file.Src, input, Encoding.UTF8.GetBytes("input"));
        SourceBuild.AddRef(ref file.Src, input, sees, core);
        SourceBuild.AddRef(ref file.Src, input, sees, motion);

        byte[] saved = SourceWrite.ToBytes(in file);
        SourceFile read = SourceRead.FromBytes(saved);

        var edges = SourceWalk.References(in read.Src, input);
        Assert.Equal(2, edges.Length);
        Assert.Equal(core, edges[0].Target);
        Assert.Equal(motion, edges[1].Target);
        QualifiedName relation = KindTable.RelationNameOf(in read.Table, edges[0].Relation);
        Assert.Equal(new QualifiedName(Code, "sees"), relation);
        Assert.Equal("sees", relation.Name);

        // Written again by the stranger, the source is the same bytes and the same hash.
        Assert.Equal(saved, SourceWrite.ToBytes(in read));
        Assert.Equal(SourceHash.Of(in file), SourceHash.Of(in read));
    }
}
