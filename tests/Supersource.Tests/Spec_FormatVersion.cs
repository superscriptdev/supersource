using System;
using System.IO;
using Supersource.Format;
using Supersource.Kinds;
using Supersource.Rules;
using Xunit;

namespace Supersource.Format.Tests;

public class Spec_FormatVersion
{
    static byte[] Legacy(string name)
    {
        return File.ReadAllBytes(Path.Combine(AppContext.BaseDirectory, "legacy", name));
    }

    static byte[] Current(string name)
    {
        SourceFile file = SourceRead.FromBytes(Legacy(name));
        return SourceWrite.ToBytes(in file);
    }

    [Theory]
    [InlineData("ordinary-v1.ss", 1)]
    [InlineData("hostile-v1.ss", 1)]
    [InlineData("ordinary-v2.ss", 2)]
    [InlineData("hostile-v2.ss", 2)]
    [InlineData("program-v5.ss", 5)]
    [InlineData("reduce-v5.ss", 5)]
    public void The_files_really_are_the_version_they_claim(string name, int major)
    {
        Assert.Equal(major, BitConverter.ToUInt16(Legacy(name), 8));
        Assert.True(SourceWrite.FormatMajor > major, "this build should be writing something newer");
    }

    /// <summary>
    /// Gives every kind and relation the table holds the identity a library of its own would state:
    /// a number within its library, by the order of its label, so two tables agree.
    /// </summary>
    static void StateIdentities(ref KindTable table)
    {
        QualifiedName[] kinds = new QualifiedName[table.KindCount];
        Array.Copy(table.KindNames, kinds, kinds.Length);
        foreach (QualifiedName name in kinds)
        {
            KindTable.Intern(ref table, new QualifiedName(name.Library, Number(kinds, name), name.Name));
        }
        QualifiedName[] relations = new QualifiedName[table.RelationCount];
        Array.Copy(table.RelationNames, relations, relations.Length);
        foreach (QualifiedName name in relations)
        {
            KindTable.InternRelation(ref table, new QualifiedName(name.Library, Number(relations, name), name.Name));
        }
    }

    static ulong Number(QualifiedName[] names, QualifiedName name)
    {
        ulong before = 1;
        foreach (QualifiedName other in names)
        {
            if (other.Library == name.Library && string.CompareOrdinal(other.Name, name.Name) < 0) before++;
        }
        return before;
    }

    static void Libraries(ref SourceFile file)
    {
        Libraries(ref file.Table);
    }

    static void Libraries(ref KindTable table)
    {
        ExternalKinds.Install(ref table);
        StateIdentities(ref table);
    }

    [Theory]
    [InlineData("program-v5.ss", false)]
    [InlineData("program-v5.ss", true)]
    [InlineData("reduce-v5.ss", false)]
    [InlineData("reduce-v5.ss", true)]
    public void A_major_5_file_reads_writes_at_major_6_and_reads_back_the_same(string name, bool withLibraries)
    {
        SourceFile before = SourceRead.FromBytes(Legacy(name));
        if (withLibraries) Libraries(ref before);

        byte[] six = SourceWrite.ToBytes(in before);
        Assert.Equal(6, BitConverter.ToUInt16(six, 8));

        // Read back with and without the libraries: the same kinds, by identity and by label. A
        // reader with the libraries knows the identities they state for the names, whether or not
        // the writer had them.
        for (int pass = 0; pass < 2; pass++)
        {
            SourceFile after = SourceRead.FromBytes(six);
            KindTable expected = KindTable.Clone(in before.Table);
            if (pass == 1)
            {
                Libraries(ref after);
                Libraries(ref expected);
            }
            bool stated = withLibraries || pass == 1;

            Assert.Equal(before.Src.Identity, after.Src.Identity);
            Assert.Equal(before.Src.Root, after.Src.Root);
            Assert.Equal(before.Src.NodeCount, after.Src.NodeCount);
            for (int i = 0; i < before.Src.NodeCount; i++)
            {
                NodeId node = new NodeId(i);
                Assert.Equal(before.Src.IsLive(node), after.Src.IsLive(node));
                if (!before.Src.IsLive(node)) continue;

                QualifiedName kind = KindTable.NameOf(in expected, before.Src.Nodes[i].Kind);
                QualifiedName read = KindTable.NameOf(in after.Table, after.Src.Nodes[i].Kind);
                Assert.Equal(kind, read);
                Assert.Equal(kind.Name, read.Name);
                Assert.Equal(stated, !read.IsMadeFromLabel);

                KindSchema was = KindTable.SchemaOf(in before.Table, before.Src.Nodes[i].Kind);
                KindSchema now = KindTable.SchemaOf(in after.Table, after.Src.Nodes[i].Kind);
                Assert.Equal(was.Facts, now.Facts);
                Assert.Equal(was.Payload, now.Payload);
                Assert.Equal(
                    SourceWalk.Payload(in before.Src, node).ToArray(),
                    SourceWalk.Payload(in after.Src, node).ToArray());
                Assert.Equal(
                    SourceWalk.Children(in before.Src, node).ToArray(),
                    SourceWalk.Children(in after.Src, node).ToArray());

                ReadOnlySpan<Ref> mine = SourceWalk.References(in before.Src, node);
                ReadOnlySpan<Ref> theirs = SourceWalk.References(in after.Src, node);
                Assert.Equal(mine.Length, theirs.Length);
                for (int e = 0; e < mine.Length; e++)
                {
                    QualifiedName relation = KindTable.RelationNameOf(in expected, mine[e].Relation);
                    Assert.Equal(relation, KindTable.RelationNameOf(in after.Table, theirs[e].Relation));
                    Assert.Equal(relation.Name, KindTable.RelationNameOf(in after.Table, theirs[e].Relation).Name);
                    Assert.Equal(mine[e].Target, theirs[e].Target);
                    Assert.Equal(
                        SourceWalk.EdgeData(in before.Src, in mine[e]).ToArray(),
                        SourceWalk.EdgeData(in after.Src, in theirs[e]).ToArray());
                }
            }

            // And it writes back as it was read, by a reader that knows what the writer knew.
            if (stated == withLibraries)
            {
                Assert.Equal(six, SourceWrite.ToBytes(in after));
            }
        }
    }

    [Theory]
    [InlineData("program-v5.ss", "caaeb695d55499b3d3e04e6be7a670258a9e0de98a33db1cdc5832c7ad758b77")]
    [InlineData("reduce-v5.ss", "e39a611abd9487ae653b37a0eb9777391bdd2e5aff5d159cc00bcb380873781a")]
    public void A_major_5_file_keeps_the_content_hash_it_had_before_major_6(string name, string hash)
    {
        // The hashes the build before major 6 gave them: a kind hashes as its library and label,
        // and the relations a major-5 schema listed stay in its hash.
        SourceFile file = SourceRead.FromBytes(Legacy(name));
        Assert.Equal(hash, SourceHash.Of(in file).ToString());

        // And so with its libraries installed.
        Libraries(ref file);
        Assert.Equal(hash, SourceHash.Of(in file).ToString());
    }

    [Theory]
    [InlineData("ordinary-v1.ss")]
    [InlineData("hostile-v1.ss")]
    [InlineData("ordinary-v2.ss")]
    [InlineData("hostile-v2.ss")]
    public void An_older_file_reads(string name)
    {
        SourceFile file = SourceRead.FromBytes(Legacy(name));

        Assert.True(file.Src.NodeCount > 0);
        Assert.True(file.Src.Root.IsSome);
        Assert.False(file.Src.Identity.IsNone);

        for (int i = 0; i < file.Src.NodeCount; i++)
        {
            NodeId node = new NodeId(i);
            NodeId parent = SourceWalk.Parent(in file.Src, node);
            if (parent.IsNone)
            {
                continue;
            }

            // The parent link and the child run agree, which is the thing a delta-coded
            // index would break first if the two decoders disagreed.
            Assert.True(SourceWalk.IndexInParent(in file.Src, node) >= 0);
        }
    }

    [Theory]
    [InlineData("ordinary-v1.ss")]
    [InlineData("hostile-v1.ss")]
    [InlineData("ordinary-v2.ss")]
    [InlineData("hostile-v2.ss")]
    [InlineData("vec-v4.ss")]
    [InlineData("externs-v4.ss")]
    [InlineData("program-v5.ss")]
    [InlineData("reduce-v5.ss")]
    public void Rewriting_an_older_file_keeps_its_graph(string name)
    {
        SourceFile before = SourceRead.FromBytes(Legacy(name));
        SourceFile after = SourceRead.FromBytes(Current(name));

        Assert.Equal(before.Src.Identity, after.Src.Identity);
        Assert.Equal(before.Src.Root, after.Src.Root);
        Assert.Equal(before.Src.NodeCount, after.Src.NodeCount);
        Assert.Equal(before.UnknownCount, after.UnknownCount);

        for (int i = 0; i < before.UnknownCount; i++)
        {
            Assert.Equal(before.UnknownSections[i].Id, after.UnknownSections[i].Id);
            Assert.Equal(before.UnknownSections[i].Bytes, after.UnknownSections[i].Bytes);
        }

        for (int i = 0; i < before.Src.NodeCount; i++)
        {
            NodeId node = new NodeId(i);

            // A deleted id stays deleted and holds nothing: a file holds a state.
            Assert.Equal(before.Src.IsLive(node), after.Src.IsLive(node));
            if (!before.Src.IsLive(node))
            {
                continue;
            }

            Assert.Equal(before.Src.Nodes[i].Parent, after.Src.Nodes[i].Parent);
            Assert.Equal(
                SourceWalk.Payload(in before.Src, node).ToArray(),
                SourceWalk.Payload(in after.Src, node).ToArray());

            // Kinds and relations are interned per load, so the durable name is what has to
            // match — comparing handles would compare two tables and prove nothing.
            QualifiedName kind = KindTable.NameOf(in before.Table, before.Src.Nodes[i].Kind);
            Assert.Equal(kind, KindTable.NameOf(in after.Table, after.Src.Nodes[i].Kind));
            Assert.Equal(
                KindTable.HasSchema(in before.Table, before.Src.Nodes[i].Kind),
                KindTable.HasSchema(in after.Table, after.Src.Nodes[i].Kind));
            Assert.Equal(
                KindTable.SchemaOf(in before.Table, before.Src.Nodes[i].Kind).Payload,
                KindTable.SchemaOf(in after.Table, after.Src.Nodes[i].Kind).Payload);

            Assert.Equal(
                SourceWalk.Children(in before.Src, node).ToArray(),
                SourceWalk.Children(in after.Src, node).ToArray());

            ReadOnlySpan<Ref> mine = SourceWalk.References(in before.Src, node);
            ReadOnlySpan<Ref> theirs = SourceWalk.References(in after.Src, node);
            Assert.Equal(mine.Length, theirs.Length);

            for (int e = 0; e < mine.Length; e++)
            {
                Assert.Equal(mine[e].Target, theirs[e].Target);
                Assert.Equal(mine[e].IsBound, theirs[e].IsBound);
                Assert.Equal(
                    KindTable.RelationNameOf(in before.Table, mine[e].Relation),
                    KindTable.RelationNameOf(in after.Table, theirs[e].Relation));
                Assert.Equal(
                    SourceWalk.Label(in before.Src, in mine[e]).ToArray(),
                    SourceWalk.Label(in after.Src, in theirs[e]).ToArray());
            }
        }
    }

    [Fact]
    public void A_version_4_file_keeps_its_schemas_as_a_section_and_none_as_nodes()
    {
        SourceFile old = SourceRead.FromBytes(Legacy("vec-v4.ss"));

        // Its schema nodes were read into the table and then removed from the graph.
        for (int i = 0; i < old.Src.NodeCount; i++)
        {
            if (!old.Src.IsLive(new NodeId(i)))
            {
                continue;
            }
            QualifiedName kind = KindTable.NameOf(in old.Table, old.Src.Nodes[i].Kind);
            Assert.NotEqual("schema-set", kind.Name);
            Assert.NotEqual("kind-schema", kind.Name);
            Assert.True(KindTable.HasSchema(in old.Table, old.Src.Nodes[i].Kind), kind.Name);
        }

        // The old formats arrive as the new ones: a name is text.
        KindId function = KindTable.Lookup(in old.Table, KindTable.NameOf(in old.Table, old.Src.Nodes[4].Kind));
        Assert.Equal(PayloadFormat.Text, KindTable.SchemaOf(in old.Table, function).Payload);
    }

    [Fact]
    public void A_version_4_external_reference_becomes_a_node_id_and_a_shared_dependency()
    {
        SourceFile old = SourceRead.FromBytes(Legacy("externs-v4.ss"));
        ExternalKinds.Ids ids = ExternalKinds.Install(ref old.Table);

        int references = 0, dependencies = 0;
        NodeId shared = NodeId.None;
        for (int i = 0; i < old.Src.NodeCount; i++)
        {
            NodeId node = new NodeId(i);
            if (!old.Src.IsLive(node))
            {
                continue;
            }
            if (old.Src.Nodes[i].Kind == ids.Dependency)
            {
                dependencies++;
                Assert.Equal(old.Src.Root, SourceWalk.Parent(in old.Src, node));
            }
            if (old.Src.Nodes[i].Kind != ids.ExternalRef)
            {
                continue;
            }

            references++;
            Assert.Equal(8, SourceWalk.Payload(in old.Src, node).Length);
            Assert.True(ExternalKinds.TryDecode(in old.Src, node, out External external));
            Assert.Equal("frame-stdlib.ss", external.Locator);
            Assert.False(external.Source.IsNone);

            NodeId dependency = ExternalKinds.DependencyOf(in old.Src, node);
            if (shared.IsNone) shared = dependency;
            Assert.Equal(shared, dependency);
        }

        // Every reference into the one library it uses shares its address.
        Assert.True(references > 1);
        Assert.Equal(1, dependencies);

        // And every payload reads as its schema says, the new dependency's included.
        RuleViolation[] wrong = null;
        Assert.Equal(0, RuleSet.Check(StockRule.PayloadMatchesTheSchema, in old.Src, in old.Table, ref wrong, 0));
        Assert.Equal(0, RuleSet.Check(StockRule.EveryKindIsInterpretable, in old.Src, in old.Table, ref wrong, 0));
    }

    [Theory]
    [InlineData("ordinary-v1.ss")]
    [InlineData("hostile-v1.ss")]
    [InlineData("ordinary-v2.ss")]
    [InlineData("hostile-v2.ss")]
    [InlineData("vec-v4.ss")]
    [InlineData("externs-v4.ss")]
    public void The_current_version_is_smaller(string name)
    {
        Assert.True(Current(name).Length < Legacy(name).Length);
    }

    [Theory]
    [InlineData("ordinary-v1.ss")]
    [InlineData("hostile-v1.ss")]
    [InlineData("ordinary-v2.ss")]
    [InlineData("hostile-v2.ss")]
    [InlineData("vec-v4.ss")]
    [InlineData("externs-v4.ss")]
    [InlineData("program-v5.ss")]
    [InlineData("reduce-v5.ss")]
    public void Converting_twice_changes_nothing_the_second_time(string name)
    {
        byte[] once = Current(name);
        SourceFile loaded = SourceRead.FromBytes(once);
        Assert.Equal(once, SourceWrite.ToBytes(in loaded));
    }

    [Fact]
    public void A_newer_major_is_refused_rather_than_guessed_at()
    {
        byte[] bytes = Current("ordinary-v1.ss");
        bytes[8] = (byte)(SourceWrite.FormatMajor + 1);

        Assert.Throws<FormatCorruptException>(() => SourceRead.FromBytes(bytes));
    }

    [Fact]
    public void A_padded_variable_width_integer_is_corruption_rather_than_a_smaller_number()
    {
        ByteWriter w = ByteWriter.Create(16);
        w.UVar(1);
        Assert.Equal(1, w.Length);

        // The same value spelled in two bytes: a continuation that adds nothing.
        byte[] padded = new byte[] { 0x81, 0x00 };
        ByteReader r = ByteReader.Over(padded);
        Assert.Throws<FormatCorruptException>(() => r.UVar());
    }

    [Theory]
    [InlineData(0L)]
    [InlineData(1L)]
    [InlineData(-1L)]
    [InlineData(63L)]
    [InlineData(-64L)]
    [InlineData(int.MaxValue)]
    [InlineData(int.MinValue)]
    [InlineData(long.MaxValue)]
    [InlineData(long.MinValue)]
    public void Signed_variable_width_integers_round_trip(long value)
    {
        ByteWriter w = ByteWriter.Create(16);
        w.SVar(value);

        ByteReader r = ByteReader.Over(w.ToArray());
        Assert.Equal(value, r.SVar());
        Assert.Equal(0, r.Remaining);
    }

    [Fact]
    public void Minus_one_costs_one_byte()
    {
        ByteWriter w = ByteWriter.Create(16);
        w.SVar(-1);
        Assert.Equal(1, w.Length);
    }
}
