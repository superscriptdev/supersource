using System;
using System.Text;
using Supersource.Format;
using Supersource.Kinds;
using Xunit;

namespace Supersource.Tests;

/// <summary>
/// A kind is known by its identity, its library and a number, and its name is a label every file
/// carries beside it (Quire docs/proposals/101, decision 4).
/// </summary>
public class Spec_Identity
{
    static readonly SourceId Library = new SourceId(0x5555555555555555UL, 0x6666666666666666UL);

    static QualifiedName Named(string name) => new QualifiedName(Library, name);
    static QualifiedName Stated(ulong number, string name) => new QualifiedName(Library, number, name);

    static SourceFile Reopen(in SourceFile file) => SourceRead.FromBytes(SourceWrite.ToBytes(in file));

    /// <summary>A source of one member under an object, its kinds of the identities given.</summary>
    static SourceFile Members(QualifiedName obj, QualifiedName member)
    {
        SourceFile file = SourceFile.Create(16);
        SourceBuild.MintIdentity(ref file.Src);
        KindId o = KindTable.Intern(ref file.Table, obj);
        KindId m = KindTable.Intern(ref file.Table, member);
        KindTable.DefineSchema(ref file.Table, o, StructuralFact.ChildOrderSignificant, PayloadFormat.None);
        KindTable.DefineSchema(ref file.Table, m, StructuralFact.None, PayloadFormat.Text);
        NodeId root = SourceBuild.AddRoot(ref file.Src, o);
        NodeId child = SourceBuild.AddChild(ref file.Src, root, m);
        SourceBuild.SetPayload(ref file.Src, child, Encoding.UTF8.GetBytes("key"));
        return file;
    }

    [Fact]
    public void A_name_is_a_label_and_the_identity_is_the_library_and_its_number()
    {
        Assert.Equal(Stated(7, "member"), Stated(7, "pair"));
        Assert.NotEqual(Stated(7, "member"), Stated(8, "member"));
        Assert.Equal(Named("member"), Named("member"));
        Assert.True(Named("member").IsMadeFromLabel);
        Assert.False(Stated(7, "member").IsMadeFromLabel);
    }

    [Fact]
    public void A_name_made_from_a_label_finds_the_kind_its_library_states_for_it()
    {
        KindTable table = KindTable.Create();
        KindId member = KindTable.Intern(ref table, Stated(7, "member"));

        Assert.Equal(member, KindTable.Lookup(in table, Named("member")));
        Assert.Equal(member, KindTable.Intern(ref table, Named("member")));
        Assert.Equal(1, table.KindCount);
    }

    [Fact]
    public void A_kind_interned_by_its_name_takes_the_identity_its_library_states_once_it_is_interned()
    {
        KindTable table = KindTable.Create();
        KindId member = KindTable.Intern(ref table, Named("member"));

        Assert.Equal(member, KindTable.Intern(ref table, Stated(7, "member")));
        Assert.Equal(Stated(7, "member"), KindTable.NameOf(in table, member));
        Assert.Equal(member, KindTable.Lookup(in table, Stated(7, "member")));
        Assert.Equal(member, KindTable.Lookup(in table, Named("member")));
    }

    [Fact]
    public void Two_kinds_may_share_a_label_and_a_file_keeps_them_apart()
    {
        SourceFile file = Members(Stated(1, "member"), Stated(2, "member"));
        SourceFile back = Reopen(in file);

        NodeId root = back.Src.Root;
        NodeId child = new NodeId(SourceWalk.Children(in back.Src, root)[0]);
        Assert.NotEqual(back.Src.Nodes[root.Index].Kind, back.Src.Nodes[child.Index].Kind);
        Assert.Equal(Stated(1, "member"), KindTable.NameOf(in back.Table, back.Src.Nodes[root.Index].Kind));
        Assert.Equal(Stated(2, "member"), KindTable.NameOf(in back.Table, back.Src.Nodes[child.Index].Kind));
        Assert.Equal("member", KindTable.NameOf(in back.Table, back.Src.Nodes[child.Index].Kind).Name);
    }

    [Fact]
    public void Renaming_a_kind_changes_its_label_and_keeps_its_identity_and_its_nodes()
    {
        SourceFile file = Members(Stated(1, "object"), Stated(2, "member"));
        KindId member = KindTable.Lookup(in file.Table, Stated(2, "member"));

        RenameResult result = KindRename.Apply(ref file, new[] { Rename.Kind(Stated(2, "member"), Named("pair")) });

        Assert.Equal(1, result.Renamed);
        Assert.Equal(0, result.NodesMoved);
        Assert.Equal(Stated(2, "pair"), KindTable.NameOf(in file.Table, member));
        Assert.Equal("pair", KindTable.NameOf(in file.Table, member).Name);

        SourceFile back = Reopen(in file);
        KindId read = KindTable.Lookup(in back.Table, Stated(2, "anything"));
        Assert.Equal("pair", KindTable.NameOf(in back.Table, read).Name);
        Assert.Equal(read, KindTable.Lookup(in back.Table, Named("pair")));
    }

    [Fact]
    public void A_file_written_before_a_rename_shows_its_old_label_without_the_family_and_the_new_one_with_it()
    {
        SourceFile family = Members(Stated(1, "object"), Stated(2, "member"));
        byte[] before = SourceWrite.ToBytes(in family);
        KindRename.Apply(ref family, new[] { Rename.Kind(Stated(2, "member"), Named("pair")) });

        // Without the family, the file's own label.
        SourceFile alone = SourceRead.FromBytes(before);
        NodeId child = new NodeId(SourceWalk.Children(in alone.Src, alone.Src.Root)[0]);
        Assert.Equal("member", KindTable.NameOf(in alone.Table, alone.Src.Nodes[child.Index].Kind).Name);

        // With it, the name the family gives the kind now, and the same kind.
        KindTable table = KindTable.Clone(in family.Table);
        KindRemap.Apply(ref alone.Src, in alone.Table, ref table);
        Assert.Equal(KindTable.Lookup(in table, Stated(2, "member")), alone.Src.Nodes[child.Index].Kind);
        Assert.Equal("pair", KindTable.NameOf(in table, alone.Src.Nodes[child.Index].Kind).Name);
    }

    [Fact]
    public void A_declaration_written_again_under_another_name_is_another_kind()
    {
        SourceFile file = Members(Stated(1, "object"), Stated(2, "member"));
        KindId member = KindTable.Lookup(in file.Table, Stated(2, "member"));

        // The same family declares `pair` anew: a new declaration, a new identity.
        KindId pair = KindTable.Intern(ref file.Table, Stated(3, "pair"));

        Assert.NotEqual(member, pair);
        Assert.Equal(member, KindTable.Lookup(in file.Table, Named("member")));
        Assert.Equal(pair, KindTable.Lookup(in file.Table, Named("pair")));
    }

    [Fact]
    public void A_name_made_from_a_label_is_written_as_its_label_alone()
    {
        SourceFile made = Members(Named("object"), Named("member"));
        SourceFile stated = Members(Stated(1, "object"), Stated(2, "member"));

        // Each name made from its label costs one byte for the number, 0; a stated one its number.
        SourceFile back = Reopen(in made);
        KindId member = back.Src.Nodes[new NodeId(SourceWalk.Children(in back.Src, back.Src.Root)[0]).Index].Kind;
        Assert.Equal(Named("member"), KindTable.NameOf(in back.Table, member));
        Assert.True(KindTable.NameOf(in back.Table, member).IsMadeFromLabel);
        Assert.Equal(SourceWrite.ToBytes(in made).Length, SourceWrite.ToBytes(in stated).Length);
    }

    [Fact]
    public void A_renamed_kind_whose_identity_was_made_from_its_old_name_keeps_that_identity()
    {
        SourceFile file = Members(Named("object"), Named("member"));
        KindRename.Apply(ref file, new[] { Rename.Kind(Named("member"), Named("pair")) });

        SourceFile back = Reopen(in file);
        KindId pair = KindTable.Lookup(in back.Table, Named("member"));
        Assert.False(pair.IsUnknown);
        Assert.Equal("pair", KindTable.NameOf(in back.Table, pair).Name);
        Assert.Equal(pair, KindTable.Lookup(in back.Table, Named("pair")));
    }
}
