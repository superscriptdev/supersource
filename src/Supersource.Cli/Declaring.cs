using System;
using System.Collections.Generic;
using System.IO;
using Supersource.Format;
using Supersource.Kinds;

namespace Supersource.Cli;

/// <summary>
/// Creating a source, seeded with the kinds of a library.
///
/// A kind library is a source: <see cref="QualifiedName"/>'s `Library` is a
/// <see cref="SourceId"/>, so a kind's identity is the identity of the source that declares it
/// plus its number there. A library declares its kinds and relations in text, as Superscript's
/// `kind` and `relation` declarations, or in C# through <see cref="KindTable"/>, as the format's
/// own and the language's are.
/// </summary>
public static class Declaring
{
    // ---- new --------------------------------------------------------------------------------

    /// <summary>
    /// `new &lt;out.ss&gt; --root &lt;kind&gt; [--label text] [--kinds source.ss]
    /// [--identity mint|&lt;32 hex&gt;] [--force]`
    ///
    /// `--root` names a kind seeded in by `--kinds`, or else a plain name that becomes a kind
    /// of the new source's own, with a text payload: a source needs no other library's kind
    /// to start from. The schemas of the kinds it uses are embedded, so it states what its own
    /// nodes are.
    /// </summary>
    public static int New(string[] args)
    {
        if (args.Length < 2) return NewUsage();

        string path = args[1];
        string root = null;
        string label = null;
        string kinds = null;
        string identity = "mint";
        bool force = false;

        for (int i = 2; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--root" when root == null && i + 1 < args.Length: root = args[++i]; break;
                case "--label" when label == null && i + 1 < args.Length: label = args[++i]; break;
                case "--kinds" when kinds == null && i + 1 < args.Length: kinds = args[++i]; break;
                case "--identity" when i + 1 < args.Length: identity = args[++i]; break;
                case "--force" when !force: force = true; break;
                default: return NewUsage();
            }
        }

        if (root == null) return NewUsage();

        SourceFile seed = default;
        SourceFile file = default;
        try
        {
            if (File.Exists(path) && !force)
            {
                return Refuse("new", path + " exists; pass --force to replace it");
            }

            file = SourceFile.Create();

            if (kinds != null)
            {
                if (!File.Exists(kinds))
                {
                    return Reject("new", "no kind source at " + kinds);
                }

                seed = SourceRead.FromFile(kinds);
                var labels = new List<string>();
                int brought = Seed(ref file.Table, in seed.Table, labels);
                Console.WriteLine("kinds      " + brought + " seeded from " + kinds
                    + (labels.Count > 0 ? ": " + string.Join(", ", labels) : ""));
            }

            file.Src.Identity = Identity(identity, label);
            KindId rootKind = Seeded(in file.Table, root);
            bool own = rootKind.IsUnknown;
            if (rootKind.IsUnknown)
            {
                if (root.Length == 0 || root.Contains('/'))
                {
                    return Reject("new", "no seeded kind is " + root + ", and a kind of this source's own needs a plain name");
                }
                rootKind = KindTable.Intern(ref file.Table, new QualifiedName(file.Src.Identity, root));
                KindTable.DefineSchema(ref file.Table, rootKind, StructuralFact.None, PayloadFormat.Text, default);
            }
            KindSchema schema = KindTable.SchemaOf(in file.Table, rootKind);

            if (label != null && schema.Payload != PayloadFormat.Text)
            {
                return Reject("new",
                    "--label needs a root whose payload is text; " + root + " is " + schema.Payload);
            }

            NodeId at = SourceBuild.AddRoot(ref file.Src, rootKind);
            if (label != null)
            {
                SourceBuild.SetPayload(ref file.Src, at, PayloadCodec.WriteUtf8(label));
            }

            SourceWrite.ToFile(in file, path);

            Console.WriteLine("source     " + file.Src.Identity);
            Console.WriteLine("root       n" + at.Index + "  " + root
                + (own ? ", a kind of this source's own: no library declares it, so only this file's schema says what it is" : ""));
            Console.WriteLine("wrote      " + path);
            return 0;
        }
        catch (Exception error) when (error is ArgumentException || error is FormatException
            || error is InvalidOperationException || error is FormatCorruptException)
        {
            return Reject("new", error.Message);
        }
        catch (Exception error) when (error is IOException || error is UnauthorizedAccessException)
        {
            Console.Error.WriteLine("new I/O error: " + error.Message);
            return 2;
        }
        finally
        {
            SourceFile.Close(ref seed);
            SourceFile.Close(ref file);
        }
    }

    static int NewUsage()
    {
        Console.Error.WriteLine(
            "usage: new <out.ss> --root <kind> [--label <text>] [--kinds <source.ss>] "
            + "[--identity mint|<32 hex>] [--force]");
        return 1;
    }

    /// <summary>
    /// `mint` for an identity of its own (§5.1), or 32 hex digits for a source whose consumers
    /// pin it.
    /// </summary>
    static SourceId Identity(string requested, string label)
    {
        if (requested == "mint") return SourceId.Mint();

        if (requested.Length != 32)
        {
            throw new ArgumentException("--identity must be \"mint\" or 32 hex digits");
        }

        ulong hi = 0;
        ulong lo = 0;
        for (int i = 0; i < 32; i++)
        {
            if (!Uri.IsHexDigit(requested[i]))
            {
                throw new ArgumentException("--identity must be 32 hex digits");
            }

            ulong digit = (ulong)Convert.ToInt32(requested[i].ToString(), 16);
            if (i < 16) hi = (hi << 4) | digit;
            else lo = (lo << 4) | digit;
        }

        if (hi == 0 && lo == 0) throw new ArgumentException("--identity cannot be all zeroes");
        return new SourceId(hi, lo);
    }

    /// <summary>
    /// Copy every named kind and relation that carries a schema out of one table and into
    /// another, keeping its identity and its label: a seeded kind stays the same kind, declared by
    /// the same library, and is shown by the label the seed carries.
    ///
    /// Reads the seed's embedded schemas, which is what `SourceRead` populates a table from. A
    /// seed whose schemas are not embedded brings nothing.
    /// </summary>
    internal static int Seed(ref KindTable into, in KindTable from)
    {
        return Seed(ref into, in from, null);
    }

    /// <summary>The same, adding the label of each kind it brings to <paramref name="labels"/>.</summary>
    internal static int Seed(ref KindTable into, in KindTable from, List<string> labels)
    {
        for (int i = 0; i < from.RelationCount; i++)
        {
            var was = new RelationId(i);
            QualifiedName name = KindTable.RelationNameOf(in from, was);
            if (name.IsNone) continue;

            RelationId now = KindTable.InternRelation(ref into, name);
            RelationSchema schema = KindTable.RelationSchemaOf(in from, was);
            KindTable.DefineRelation(ref into, now, schema.Payload);
        }

        int brought = 0;

        for (int i = 0; i < from.KindCount; i++)
        {
            var was = new KindId(i);
            QualifiedName name = KindTable.NameOf(in from, was);
            if (name.IsNone || !KindTable.HasSchema(in from, was)) continue;

            // A kind lists no relations (Quire docs/proposals/101, decision 5), so a list a
            // major-5 seed carried stays with that file's hash and is not brought.
            KindSchema schema = KindTable.SchemaOf(in from, was);
            KindId kind = KindTable.Intern(ref into, name);
            KindTable.DefineSchema(ref into, kind, schema.Facts, schema.Payload);
            labels?.Add(name.Name);
            brought++;
        }

        return brought;
    }

    /// <summary>
    /// A kind the table already has by that label, written alone or after its library as
    /// `library-id/label`, or unknown when it has none.
    /// </summary>
    static KindId Seeded(in KindTable table, string requested)
    {
        for (int i = 0; i < table.KindCount; i++)
        {
            QualifiedName candidate = KindTable.NameOf(in table, new KindId(i));
            if (!candidate.IsNone && (candidate.Name == requested || candidate.ToString() == requested))
            {
                return Named(in table, requested);
            }
        }
        return KindId.Unknown;
    }

    static KindId Named(in KindTable table, string requested)
    {
        int found = -1;
        for (int i = 0; i < table.KindCount; i++)
        {
            QualifiedName candidate = KindTable.NameOf(in table, new KindId(i));
            if (candidate.IsNone) continue;
            if (candidate.Name != requested && candidate.ToString() != requested) continue;
            if (found >= 0)
            {
                throw new ArgumentException(
                    "two kinds are labelled " + requested + "; name one as library-id/label");
            }

            found = i;
        }

        if (found < 0 || !KindTable.HasSchema(in table, new KindId(found)))
        {
            throw new ArgumentException(
                "no kind labelled " + requested + " carries a schema here; seed one with --kinds");
        }

        return new KindId(found);
    }

    static int Reject(string verb, string why)
    {
        Console.Error.WriteLine(verb + " rejected: " + why);
        return 1;
    }

    static int Refuse(string verb, string why)
    {
        Console.Error.WriteLine(verb + " refused: " + why);
        return 3;
    }
}
