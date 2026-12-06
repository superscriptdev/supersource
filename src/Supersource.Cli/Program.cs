using System;
using System.Buffers.Binary;
using System.Globalization;
using System.IO;
using System.Text;
using Supersource;
using Supersource.Format;
using Supersource.Kinds;
using Supersource.Resolve;
using Supersource.Rules;
using Supersource.Compare;
using Supersource.Timeline;

namespace Supersource.Cli;
/// <summary>
/// Generic CLI for reading, comparing and editing source graphs without domain libraries.
/// Dispatch also serves tools that extend this command set with their own verbs.
/// </summary>
public static class Program
{
    /// <summary>One layer's verb table. False means "not mine, ask the layer below".</summary>
    public delegate bool Verbs(string[] args, out int code);

    /// <summary>Command names owned by this CLI, exposed for extension dispatch.</summary>
    public static readonly string[] VerbNames =
    {
        "roundtrip", "cat", "stat", "validate", "rules", "missing", "refs",
        "sections", "upgrade", "diff", "fingerprint", "merge", "kinds", "verify",
        "find", "node", "deps", "put", "new",
    };

    public static int Main(string[] args)
    {
        return Dispatch(args, TryRun, Usage);
    }

    /// <summary>Dispatches commands and maps corrupt-input and I/O failures to exit code 2.</summary>
    public static int Dispatch(string[] args, Verbs verbs, Action<TextWriter> usage)
    {
        // Labels and text payloads are UTF-8, and a console left on the system code page prints
        // anything outside ASCII as something else, MCP's JSON included. Setting InputEncoding
        // replaces Console.In, which drops whatever an MCP server had already read ahead of the
        // request it is dispatching, so each is set only when it is not UTF-8 already.
        var utf8 = new System.Text.UTF8Encoding(false);
        if (Console.OutputEncoding.CodePage != 65001) Console.OutputEncoding = utf8;
        if (Console.InputEncoding.CodePage != 65001) Console.InputEncoding = utf8;

        if (args.Length == 0)
        {
            usage(Console.Error);
            return 1;
        }

        if (args.Length == 1 && (args[0] == "--help" || args[0] == "-h" || args[0] == "help"))
        {
            usage(Console.Out);
            return 0;
        }

        // A verb that reads or writes a source a live project holds works in the branch
        // `--branch` names, or in the live state for `--branch live` (Quire docs/live-project.md,
        // phase 6); without it, everyone works live, agents too (decision 2).
        string branch = null;
        int at = Array.IndexOf(args, "--branch");
        if (at > 0 && at + 1 < args.Length && args[0] != "branch")
        {
            branch = args[at + 1];
            var rest = new string[args.Length - 2];
            Array.Copy(args, 0, rest, 0, at);
            Array.Copy(args, at + 2, rest, at, args.Length - at - 2);
            args = rest;
        }

        try
        {
            int code;
            using (branch == null ? null : Supersource.Seam.SeamEdit.In(branch == "live" ? "" : branch))
            {
                if (verbs(args, out code))
                {
                    return code;
                }
            }

            Console.Error.WriteLine("unknown command: " + args[0]);
            usage(Console.Error);
            return 1;
        }
        catch (FormatCorruptException error)
        {
            Console.Error.WriteLine("corrupt: " + error.Message);
            return 2;
        }
        catch (FileNotFoundException)
        {
            Console.Error.WriteLine("no such file");
            return 2;
        }
        catch (Exception error) when (error is not OutOfMemoryException)
        {
            // A command that breaks inside says what broke and where, and fails, rather than ending
            // the process it runs in, which may be a test host or an agent's server running many.
            Console.Error.WriteLine(args[0] + " stopped on a fault in the tool: " + error.GetType().Name + ": " + error.Message + Where(error));
            return 4;
        }
    }

    /// <summary>Where an exception was thrown, as " at Type.Method (File.cs:line)", or empty when the trace says nothing.</summary>
    static string Where(Exception error)
    {
        var frames = new System.Diagnostics.StackTrace(error, true).GetFrames();
        if (frames == null || frames.Length == 0 || frames[0].GetMethod() == null) return "";
        var top = frames[0];
        var method = top.GetMethod();
        string at = " at " + method.DeclaringType?.Name + "." + method.Name;
        string file = top.GetFileName();
        return file == null ? at : at + " (" + Path.GetFileName(file) + ":" + top.GetFileLineNumber() + ")";
    }

    public static bool TryRun(string[] args, out int code)
    {
        switch (args[0])
        {
            case "roundtrip": code = RoundTrip(Arg(args, 1)); return true;
            case "cat":       code = Cat(args); return true;
            case "node":      code = InspectNode(args); return true;
            case "put":       code = Put.Run(args); return true;
            case "new":       code = Declaring.New(args); return true;
            case "stat":      code = Stat(Arg(args, 1)); return true;
            case "validate":  code = Validate(Arg(args, 1)); return true;
            case "rules":     code = Rules(Arg(args, 1)); return true;
            case "missing":   code = Missing(Arg(args, 1)); return true;
            case "refs":      code = Refs(Arg(args, 1), Arg(args, 2)); return true;
            case "sections":  code = Sections(Arg(args, 1)); return true;
            case "upgrade":   code = Upgrade(args); return true;
            case "diff":      code = Diff(Arg(args, 1), Arg(args, 2)); return true;
            case "fingerprint": code = Fingerprint(args); return true;
            case "merge":     code = MergeFiles(args); return true;
            case "kinds":     code = Kinds(Arg(args, 1)); return true;
            case "verify":    code = Verify(Arg(args, 1)); return true;
            case "find":      code = Find(Arg(args, 1), Opt(args, 2), Opt(args, 3)); return true;
            case "deps":      code = Deps.Run(Arg(args, 1), Rest(args, 2)); return true;
            default:          code = 0; return false;
        }
    }

    public static void Usage(TextWriter w)
    {
        Header(w, "supersource");
        VerbLines(w);
    }

    /// <summary>Writes the usage header with the caller’s command name.</summary>
    public static void Header(TextWriter w, string command)
    {
        w.WriteLine(command + " <command> [arguments]");
        w.WriteLine();
    }

    /// <summary>This layer's verbs, with no header, for the layers that contain it.</summary>
    public static void VerbLines(TextWriter w)
    {
        w.WriteLine("  new <out.ss> --root <kind> [--label t] [--kinds <source.ss>] [--identity mint|<hex>] [--force]  create a source");
        w.WriteLine("  put <file> (<text> | - | --text t) [--kinds <source.ss>] [--dry-run] [--expect-hash <sha256>] [--why <line>]  write text as cat prints it back; --why: a line saying why, which a live project keeps with the change");
        w.WriteLine("  --help                              show usage");
        w.WriteLine("  cat <file> [n]                       print the graph, or the subtree under n, as put reads it");
        w.WriteLine("  node <file> <n>                      inspect one node, its children and references");
        w.WriteLine("  stat <file>                          counts, payload sizes and schema coverage");
        w.WriteLine("  validate <file>                      check structural integrity");
        w.WriteLine("  rules <file>                         check source rules and schema conformance");
        w.WriteLine("  missing <file>                       list unbound and dangling references");
        w.WriteLine("  refs <file> <n>                      nodes that reference node n");
        w.WriteLine("  kinds <file>                         embedded kind schemas");
        w.WriteLine("  find <file> <kind> [text]            find nodes by local kind name and payload text");
        w.WriteLine("  sections <file>                      section sizes and unknown sections");
        w.WriteLine("  verify <file>                        check the stored digest");
        w.WriteLine("  roundtrip <file>                     compare a temporary rewrite; needs write access");
        w.WriteLine("  upgrade <file>                       rewrite in place using the current format");
        w.WriteLine("  diff <before> <after>                compare two states of one source");
        w.WriteLine("  fingerprint <file> [n] [--children]  a tree's SHA-256, of the root or of node n, the same in two states exactly when the tree reads the same; --children: also each direct child's");
        w.WriteLine("  merge <base> <ours> <theirs> <out>    write a three-way merge and print its decisions");
        w.WriteLine("  deps <file> [libs...]                inspect and resolve external references");
    }

    public static string Arg(string[] args, int at)
    {
        if (at >= args.Length)
        {
            throw new FileNotFoundException();
        }
        return args[at];
    }

    public static string Opt(string[] args, int at)
    {
        return at < args.Length ? args[at] : null;
    }

    public static string[] Rest(string[] args, int from)
    {
        if (from >= args.Length)
        {
            return Array.Empty<string>();
        }
        string[] rest = new string[args.Length - from];
        Array.Copy(args, from, rest, 0, rest.Length);
        return rest;
    }

    /// <summary>
    /// Checks byte preservation on rewrite; journalled files are checked after folding their
    /// journals.
    /// </summary>
    static int RoundTrip(string path)
    {
        SourceFile file = SourceRead.FromFile(path);

        // A full rewrite folds journals into the graph, so journalled files are not
        // byte-identical.
        int journals = 0;
        for (int i = 0; i < file.SectionOrderCount; i++)
        {
            if (file.SectionOrder[i] == (uint)SectionId.Journal)
            {
                journals++;
            }
        }

        // Use a sibling file to avoid retaining the rewritten source bytes in memory.
        string beside = path + ".roundtrip";
        try
        {
            long nodes = file.Src.NodeCount;
            SourceWrite.ToFile(in file, beside);
            SourceFile.Close(ref file);

            long at = FirstDifference(path, beside, out long originalLength, out long rewrittenLength);

            if (journals > 0)
            {
                // The claim that survives: the folded file says the same thing.
                SourceFile folded = SourceRead.FromFile(beside);
                long same = folded.Src.NodeCount;
                SourceFile.Close(ref folded);

                if (same != nodes)
                {
                    Console.Error.WriteLine("DIFFERS: " + nodes + " nodes in, " + same + " out");
                    return 3;
                }

                Console.WriteLine("folded " + journals + " journal(s): " + originalLength +
                    " bytes in, " + rewrittenLength + " out, " + nodes + " nodes either way");
                return 0;
            }

            if (at >= 0)
            {
                Console.Error.WriteLine(originalLength == rewrittenLength
                    ? "DIFFERS at byte " + at
                    : "DIFFERS: " + originalLength + " bytes in, " + rewrittenLength + " out");
                return 3;
            }

            Console.WriteLine("identical (" + originalLength + " bytes, " +
                file.UnknownCount + " section(s) preserved unread)");
            return 0;
        }
        finally
        {
            SourceFile.Close(ref file);
            if (File.Exists(beside))
            {
                File.Delete(beside);
            }
        }
    }

    /// <summary>Returns the first differing byte offset, or -1. Compares through fixed-size buffers.</summary>
    static long FirstDifference(string left, string right, out long leftLength, out long rightLength)
    {
        using (FileStream a = File.OpenRead(left))
        using (FileStream b = File.OpenRead(right))
        {
            leftLength = a.Length;
            rightLength = b.Length;

            byte[] one = new byte[1 << 16];
            byte[] two = new byte[1 << 16];
            long at = 0;

            while (true)
            {
                int got = a.Read(one, 0, one.Length);
                int had = b.Read(two, 0, two.Length);

                int common = got < had ? got : had;
                for (int i = 0; i < common; i++)
                {
                    if (one[i] != two[i])
                    {
                        return at + i;
                    }
                }

                if (got != had)
                {
                    return at + common;
                }
                if (got == 0)
                {
                    return -1;
                }

                at += got;
            }
        }
    }

    /// <summary>
    /// Writes a three-way merge after remapping each input’s kind and relation handles by qualified
    /// name, and prints what it decided. A conflict keeps ours and returns exit code 3; the merged
    /// file holds the merged state and nothing about how it was reached.
    /// </summary>
    static int MergeFiles(string[] args)
    {
        string output = Arg(args, 4);
        SourceFile common = SourceRead.FromFile(args[1]);
        SourceFile ours = SourceRead.FromFile(args[2]);
        SourceFile theirs = SourceRead.FromFile(args[3]);

        if (ours.Src.Identity != common.Src.Identity || theirs.Src.Identity != common.Src.Identity)
        {
            Console.Error.WriteLine("these are not three states of one source");
            return 3;
        }

        // Into our numbering, by name. Both of the others.
        KindRemap.Apply(ref common.Src, in common.Table, ref ours.Table);
        KindRemap.Apply(ref theirs.Src, in theirs.Table, ref ours.Table);

        MergeNote[] notes = null;
        SourceFile merged = SourceFile.Create(16);
        merged.Table = ours.Table;
        merged.Src = Merge.Between(in common.Src, in ours.Src, in theirs.Src,
            in merged.Table, ref notes, out int count);

        int conflicts = 0;
        for (int i = 0; i < count; i++)
        {
            bool decided = notes[i].How == Decision.Conflict
                || notes[i].How == Decision.Unrepresentable;
            conflicts += decided ? 1 : 0;

            Console.WriteLine(
                (decided ? "DECIDED  " : "         ") +
                notes[i].Node.ToString().PadRight(8) +
                notes[i].Facet.ToString().PadRight(12) +
                notes[i].Detail);
        }

        SourceWrite.ToFile(in merged, output);

        // Keep the mapped inputs open until writing has finished.
        SourceFile.Close(ref common);
        SourceFile.Close(ref ours);
        SourceFile.Close(ref theirs);

        Console.WriteLine();
        Console.WriteLine(count == 0
            ? "merged cleanly; nothing to decide"
            : count + " decision(s), " + conflicts + " of them contested");
        return conflicts > 0 ? 3 : 0;
    }

    /// <summary>
    /// Compares states of the same source by node ID, after remapping the before state's kind and
    /// relation handles into the after state's table by qualified name.
    /// </summary>
    /// <summary>
    /// `fingerprint`: the SHA-256 of a tree, the root's or a node's, and with `--children` each
    /// direct child's on a line of its own. Exit 3 when the node is not live in this state.
    /// </summary>
    static int Fingerprint(string[] args)
    {
        string path = null, node = null;
        bool children = false, extra = false;
        for (int i = 1; i < args.Length; i++)
        {
            if (args[i] == "--children") children = true;
            else if (path == null) path = args[i];
            else if (node == null) node = args[i];
            else extra = true;
        }
        if (path == null || extra)
        {
            Console.Error.WriteLine("usage: fingerprint <file> [n] [--children]");
            return 1;
        }

        SourceFile file = SourceRead.FromFile(path);
        try
        {
            NodeId id = node == null ? file.Src.Root : ParseNode(node);
            byte[] print = TreeFingerprint.Of(in file.Src, in file.Table, id);
            if (print == null)
            {
                Console.Error.WriteLine("no live node " + (node ?? "at the root") + " in this state");
                return 3;
            }
            Console.WriteLine(id + " " + Convert.ToHexStringLower(print));
            if (children)
            {
                foreach (var (child, childPrint) in TreeFingerprint.OfChildren(in file.Src, in file.Table, id))
                    Console.WriteLine("  " + child + " " + Convert.ToHexStringLower(childPrint));
            }
            return 0;
        }
        finally
        {
            SourceFile.Close(ref file);
        }
    }

    static int Diff(string beforePath, string afterPath)
    {
        if (afterPath == null)
        {
            Console.Error.WriteLine("usage: diff <before.ss> <after.ss>");
            return 1;
        }

        SourceFile before = SourceRead.FromFile(beforePath);
        SourceFile after = SourceRead.FromFile(afterPath);

        if (before.Src.Identity != after.Src.Identity)
        {
            Console.Error.WriteLine(
                "these are two sources, not two states of one: " +
                before.Src.Identity + " and " + after.Src.Identity);
            return 3;
        }

        // Each file numbers its names in its own first-use order; diff compares handles.
        KindRemap.Apply(ref before.Src, in before.Table, ref after.Table);

        Operation[] ops = null;
        int count = StructuralDiff.Between(in before.Src, in after.Src, in after.Table, ref ops);

        for (int i = 0; i < count; i++)
        {
            Console.WriteLine(
                ops[i].Kind.ToString().PadRight(12) +
                ops[i].Node + Describe(in after, in ops[i]));
        }

        Console.WriteLine();
        Console.WriteLine(count == 0 ? "no change" : count + " operation(s)");
        return 0;
    }

    /// <summary>
    /// Rewrites a file in the current format, preserving unknown sections. An already-current file
    /// is left unchanged.
    /// </summary>
    static int Upgrade(string[] args)
    {
        string path = Arg(args, 1);

        if (args.Length != 2)
        {
            Console.Error.WriteLine("usage: upgrade <file> (rewrites in place; takes no options)");
            return 1;
        }

        SourceFile file = SourceRead.FromFile(path);

        ContentHash digestOnLoad = file.Digest;
        bool wasDigestless = file.DigestKind == DigestKind.None;

        // Write and validate the sibling file before replacing the original.
        string beside = path + ".migrating";
        try
        {
            SourceWrite.ToFile(in file, beside);

            long differsAt = FirstDifference(path, beside, out long originalLength, out long rewrittenLength);
            if (differsAt < 0)
            {
                Console.WriteLine("already current (" + originalLength + " bytes)");
                return 0;
            }

            // Read the rewrite back before it replaces the original.
            SourceFile check = SourceRead.FromFile(beside);
            bool same = check.Src.NodeCount == file.Src.NodeCount
                && check.UnknownCount == file.UnknownCount;
            SourceFile.Close(ref check);

            if (!same)
            {
                Console.Error.WriteLine("REFUSED: the rewritten file does not read back the same");
                return 3;
            }

            // Both files have to be let go before one can replace the other: a mapped file
            // is open, and on some systems an open file cannot be overwritten.
            ContentHash since = SourceRead.DigestOf(path);
            SourceFile.Close(ref file);

            if (!wasDigestless && !since.IsNone && !since.Equals(digestOnLoad))
            {
                Console.Error.WriteLine("REFUSED: the file has been written since it was read");
                return 3;
            }

            File.Move(beside, path, true);

            long delta = rewrittenLength - originalLength;
            Console.WriteLine(
                originalLength + " -> " + rewrittenLength + " bytes (" +
                (delta > 0 ? "+" : "") + delta + ", " +
                Percent((int)-delta, (int)originalLength) + " smaller)");
            return 0;
        }
        finally
        {
            SourceFile.Close(ref file);
            if (File.Exists(beside))
            {
                File.Delete(beside);
            }
        }
    }

    /// <summary>
    /// Prints the embedded schemas without loading their authoring libraries: each kind by its
    /// label, with its library, its identity there and its schema, then each relation the file
    /// names, with what its links carry.
    /// </summary>
    static int Kinds(string path)
    {
        SourceFile file = SourceRead.FromFile(path);

        int described = 0;
        for (int i = 0; i < file.Table.KindCount; i++)
        {
            KindId kind = new KindId(i);
            QualifiedName name = KindTable.NameOf(in file.Table, kind);
            if (name.IsNone)
            {
                continue;
            }

            bool has = KindTable.HasSchema(in file.Table, kind);
            KindSchema schema = KindTable.SchemaOf(in file.Table, kind);

            Console.WriteLine(name.Name.PadRight(24) + (has ? "" : "(no schema)"));
            Console.WriteLine("    library    " + name.Library);
            Console.WriteLine("    identity   " + Identity(name));
            if (!has)
            {
                continue;
            }

            described++;
            Console.WriteLine("    facts      " + (schema.Facts == StructuralFact.None
                ? "none" : schema.Facts.ToString()));
            Console.WriteLine("    payload    " + schema.Payload);
        }

        Console.WriteLine();
        Console.WriteLine(described + " of " + file.Table.KindCount + " kind(s) described");

        bool first = true;
        for (int i = 0; i < file.Table.RelationCount; i++)
        {
            RelationId relation = new RelationId(i);
            QualifiedName name = KindTable.RelationNameOf(in file.Table, relation);
            if (name.IsNone)
            {
                continue;
            }

            if (first)
            {
                Console.WriteLine();
                first = false;
            }
            Console.WriteLine("relation " + name.Name);
            Console.WriteLine("    library    " + name.Library);
            Console.WriteLine("    identity   " + Identity(name));
            Console.WriteLine("    carries    " + KindTable.RelationSchemaOf(in file.Table, relation).Payload);
        }
        return 0;
    }

    /// <summary>A kind's or relation's number within its library, or that it is made from its label.</summary>
    static string Identity(QualifiedName name)
    {
        return name.IsMadeFromLabel ? "its label" : name.Local.ToString(CultureInfo.InvariantCulture);
    }

    /// <summary>
    /// Finds nodes by local kind name and optional payload text. A shared local name matches every
    /// library using it.
    /// </summary>
    static int Find(string path, string kind, string text)
    {
        if (kind == null)
        {
            Console.Error.WriteLine("usage: find <file> <kind> [text]");
            return 1;
        }

        SourceFile file = SourceRead.FromFile(path);
        try
        {
            byte[] wanted = text == null ? null : Encoding.UTF8.GetBytes(text);
            int found = 0;

            for (long i = 0; i < file.Src.NodeCount; i++)
            {
                NodeId node = new NodeId(i);
                if (!file.Src.IsLive(node))
                {
                    continue;
                }

                QualifiedName name = KindTable.NameOf(in file.Table, file.Src.Nodes[i].Kind);
                if (name.IsNone || name.Name != kind)
                {
                    continue;
                }

                if (wanted != null && !Holds(in file.Src, node, wanted))
                {
                    continue;
                }

                found++;
                Console.WriteLine(node.ToString().PadRight(10) + Payload(in file, node));
            }

            Console.WriteLine();
            Console.WriteLine(found + " node(s)");
            return 0;
        }
        finally
        {
            SourceFile.Close(ref file);
        }
    }

    /// <summary>Whether a payload of any size holds the bytes, searched in overlapping windows.</summary>
    static bool Holds(in Source src, NodeId node, byte[] wanted)
    {
        if (SourceWalk.IsContiguous(in src, node))
        {
            return Holds(SourceWalk.Payload(in src, node), wanted);
        }
        long length = SourceWalk.PayloadLength(in src, node);
        int overlap = Math.Max(wanted.Length - 1, 0);
        byte[] window = new byte[SourceWalk.Window + overlap];
        for (long at = 0; at < length; at += SourceWalk.Window)
        {
            int count = (int)Math.Min(window.Length, length - at);
            SourceWalk.ReadPayload(in src, node, at, new Span<byte>(window, 0, count));
            if (Holds(new ReadOnlySpan<byte>(window, 0, count), wanted)) return true;
        }
        return false;
    }

    static bool Holds(ReadOnlySpan<byte> payload, byte[] wanted)
    {
        for (int at = 0; at + wanted.Length <= payload.Length; at++)
        {
            int i = 0;
            while (i < wanted.Length && payload[at + i] == wanted[i])
            {
                i++;
            }
            if (i == wanted.Length)
            {
                return true;
            }
        }
        return false;
    }

    /// <summary>Checks the stored digest. A file without a digest is reported as unverifiable.</summary>
    static int Verify(string path)
    {
        if (!SourceRead.Verify(path, out ContentHash recorded, out ContentHash actual))
        {
            if (recorded.IsNone)
            {
                Console.WriteLine("no digest; this file predates them (upgrade adds one)");
                return 0;
            }

            Console.Error.WriteLine("CORRUPT: the content does not match the digest");
            Console.Error.WriteLine("  recorded  " + recorded);
            Console.Error.WriteLine("  actual    " + actual);
            return 3;
        }

        Console.WriteLine("intact (" + actual + ")");
        return 0;
    }

    /// <summary>Reads section headers without decoding their contents, including unknown sections.</summary>
    static int Sections(string path)
    {
        byte[] bytes = File.ReadAllBytes(path);

        SectionSpan[] spans = null;
        int count = SourceRead.Sections(bytes, ref spans);

        int framing = bytes.Length;
        for (int i = 0; i < count; i++)
        {
            framing -= (int)spans[i].Length;
        }

        for (int i = 0; i < count; i++)
        {
            string name = NameOfSection(spans[i].Id);
            Console.WriteLine(
                ("0x" + spans[i].Id.ToString("x")).PadLeft(10) + "  " +
                name.PadRight(16) +
                spans[i].Length.ToString().PadLeft(9) + "  " +
                Percent(spans[i].Length, bytes.Length));
        }

        Console.WriteLine();
        Console.WriteLine(
            "".PadLeft(10) + "  " + "framing".PadRight(16) +
            framing.ToString().PadLeft(9) + "  " + Percent(framing, bytes.Length));
        Console.WriteLine(
            "".PadLeft(10) + "  " + "total".PadRight(16) +
            bytes.Length.ToString().PadLeft(9));
        return 0;
    }

    static string Percent(int part, int whole)
    {
        if (whole <= 0)
        {
            return "";
        }
        // Use invariant formatting for stable command output.
        return (100.0 * part / whole).ToString("F1", CultureInfo.InvariantCulture).PadLeft(5) + "%";
    }

    /// <summary>Returns a known section name or an unread-section label.</summary>
    static string NameOfSection(uint id)
    {
        switch ((SectionId)id)
        {
            case SectionId.Identity: return "identity";
            case SectionId.KindNames: return "kind names";
            case SectionId.RelationNames: return "relation names";
            case SectionId.Nodes: return "nodes";
            case SectionId.Schemas: return "schemas";
            case SectionId.Checksum: return "checksum";
            case SectionId.Journal: return "journal";
            case SectionId.RetiredHistory: return "retired history (dropped on save)";
            default: return "(unread)";
        }
    }

    /// <summary>The part of an operation worth showing, which differs by kind.</summary>
    internal static string Describe(in SourceFile file, in Operation op)
    {
        switch (op.Kind)
        {
            case OpKind.Insert:
            case OpKind.Wrap:
                return "  in " + op.Parent + " at " + op.Index +
                    "  " + KindTable.NameOf(in file.Table, op.NodeKind).Name;

            case OpKind.Move:
                return "  " + op.OldParent + "[" + op.OldIndex + "] -> " +
                    op.Parent + "[" + op.Index + "]";

            case OpKind.Splice:
                return "  at " + op.Index + " -" + op.Count +
                    " +" + (op.Value == null ? 0 : op.Value.Length) + " bytes";

            case OpKind.ModifyValue:
                return "  " + (op.Value == null ? 0 : op.Value.Length) + " bytes";

            case OpKind.Connect:
            case OpKind.Disconnect:
                return "  " + KindTable.RelationNameOf(in file.Table, op.Relation).Name +
                    " -> " + op.Target;

            default:
                return string.Empty;
        }
    }

    /// <summary>
    /// `cat <file> [n]`: the graph, or the subtree under one node, as text `put` reads back.
    /// </summary>
    static int Cat(string[] args)
    {
        if (args.Length < 2 || args.Length > 3)
        {
            Console.Error.WriteLine("usage: cat <file> [n]");
            return 1;
        }

        // The open session's source while one holds the file.
        SourceFile file = Supersource.Seam.SeamEdit.ReadOf(args[1]);
        try
        {
            NodeId from = file.Src.Root;
            if (args.Length == 3)
            {
                from = ParseNode(args[2]);
                if (from.Index >= file.Src.NodeCount || !file.Src.IsLive(from))
                {
                    Console.Error.WriteLine("no live node " + args[2]);
                    return 2;
                }
            }

            GraphText.Header(in file, Console.Out);
            if (from.IsSome && file.Src.IsLive(from))
            {
                GraphText.Print(in file, from, Console.Out);
            }
            return 0;
        }
        finally
        {
            SourceFile.Close(ref file);
        }
    }

    static int InspectNode(string[] args)
    {
        if (args.Length != 3)
        {
            Console.Error.WriteLine("usage: node <file> <n>");
            return 1;
        }

        NodeId id = ParseNode(args[2]);
        SourceFile file = SourceRead.FromFile(args[1]);
        try
        {
            if (id.IsNone || id.Index >= file.Src.NodeCount)
            {
                Console.Error.WriteLine("no node " + args[2]);
                return 2;
            }

            Console.WriteLine("source " + file.Src.Identity);
            Console.WriteLine("state " + (file.Src.IsLive(id) ? "live" : "deleted"));
            Console.WriteLine("parent " + file.Src.Nodes[id.Index].Parent);
            Console.WriteLine("kind " + KindTable.NameOf(in file.Table, file.Src.Nodes[id.Index].Kind));
            Console.WriteLine("payload " + file.Src.Nodes[id.Index].PayloadLength + " bytes");
            GraphText.Node(in file, id, 0, Console.Out, true);

            ReadOnlySpan<long> children = SourceWalk.Children(in file.Src, id);
            Console.WriteLine("children " + children.Length);
            for (int i = 0; i < children.Length; i++)
            {
                Console.WriteLine("  " + new NodeId(children[i]));
            }
            return 0;
        }
        finally
        {
            SourceFile.Close(ref file);
        }
    }

    /// <summary>Reports schema coverage and declared opacity without interpreting payloads.</summary>
    static int Stat(string path)
    {
        SourceFile file = SourceRead.FromFile(path);

        int live = 0;
        int noSchema = 0;
        int declaredOpaque = 0;
        int opaquePayload = 0;
        long payloadBytes = 0;
        long opaqueBytes = 0;

        for (long i = 0; i < file.Src.NodeCount; i++)
        {
            NodeId id = new NodeId(i);
            if (!file.Src.IsLive(id))
            {
                continue;
            }

            live++;
            KindId kind = file.Src.Nodes[i].Kind;
            long bytes = file.Src.Nodes[i].PayloadLength;
            payloadBytes += bytes;

            if (!KindTable.HasSchema(in file.Table, kind))
            {
                noSchema++;
                opaqueBytes += bytes;
                continue;
            }

            KindSchema schema = KindTable.SchemaOf(in file.Table, kind);
            if (schema.InteriorOpaque)
            {
                declaredOpaque++;
            }
            if (schema.Payload == PayloadFormat.Opaque)
            {
                opaquePayload++;
                opaqueBytes += bytes;
            }
        }

        // A kind or relation whose identity is made from its label has no number its library
        // states, as one read from a major-5 file or named by text has until its library is known.
        int kindsByLabel = 0;
        for (int i = 0; i < file.Table.KindCount; i++)
        {
            QualifiedName name = KindTable.NameOf(in file.Table, new KindId(i));
            if (!name.IsNone && name.IsMadeFromLabel) kindsByLabel++;
        }
        int relationsByLabel = 0;
        for (int i = 0; i < file.Table.RelationCount; i++)
        {
            QualifiedName name = KindTable.RelationNameOf(in file.Table, new RelationId(i));
            if (!name.IsNone && name.IsMadeFromLabel) relationsByLabel++;
        }

        Console.WriteLine("nodes            " + live + " live, " + file.Src.DeletedNodeCount() + " deleted");
        Console.WriteLine("kinds            " + file.Table.KindCount + " named, " + kindsByLabel + " known by their label alone");
        Console.WriteLine("relations        " + file.Table.RelationCount + " named, " + relationsByLabel + " known by their label alone");
        Console.WriteLine();
        Console.WriteLine("uninterpretable  " + noSchema + Percent(noSchema, live) + "  no embedded schema");
        Console.WriteLine("opaque interior  " + declaredOpaque + Percent(declaredOpaque, live) + "  declared");
        Console.WriteLine("opaque payload   " + opaquePayload + Percent(opaquePayload, live) + "  declared");
        Console.WriteLine();
        Console.WriteLine("payload bytes    " + payloadBytes + ", " + opaqueBytes + " opaque" + Percent(opaqueBytes, payloadBytes));
        Console.WriteLine("unread sections  " + file.UnknownCount);

        return 0;
    }

    static string Percent(long part, long whole)
    {
        if (whole == 0)
        {
            return "";
        }
        // Invariant culture: tool output that changes shape with the host locale is not
        // something another tool can read, and this is meant to be tracked over time.
        return " (" + (part * 100.0 / whole).ToString(
            "0.#", System.Globalization.CultureInfo.InvariantCulture) + "%)";
    }

    static int Validate(string path)
    {
        SourceFile file = SourceRead.FromFile(path);

        Problem[] problems;
        if (SourceValidate.Check(in file, out problems))
        {
            Console.WriteLine("structurally sound");
            Console.WriteLine();
            Console.WriteLine("Note: this checks structural truths only. Unbound and dangling");
            Console.WriteLine("references and uninterpretable kinds are valid states (§3.6, §6),");
            Console.WriteLine("and source rules are a separate check (§18.4).");
            return 0;
        }

        for (int i = 0; i < problems.Length; i++)
        {
            Console.Error.WriteLine(problems[i].Kind + "  " + problems[i].Node + "  " + problems[i].Detail);
        }
        Console.Error.WriteLine();
        Console.Error.WriteLine(problems.Length + " problem(s)");
        return 3;
    }

    /// <summary>Runs the CLI’s default generic rules. Domain checks belong to their authoring libraries.</summary>
    static int Rules(string path)
    {
        SourceFile file = SourceRead.FromFile(path);

        RuleSet rules = RuleSet.Create();
        RuleSet.Add(ref rules, StockRule.NoDanglingReferences, Severity.Block);
        RuleSet.Add(ref rules, StockRule.NoUnboundReferences, Severity.Warn);
        RuleSet.Add(ref rules, StockRule.EveryKindIsInterpretable, Severity.Warn);
        RuleSet.Add(ref rules, StockRule.PayloadMatchesTheSchema, Severity.Warn);
        RuleSet.Add(ref rules, StockRule.EdgeDataMatchesTheRelation, Severity.Warn);

        RuleViolation[] found = null;

        int count = RuleSet.Run(in rules, in file.Src, in file.Table, ref found);

        for (int i = 0; i < count; i++)
        {
            Console.WriteLine(
                (found[i].Severity == Severity.Block ? "BLOCK  " : "warn   ") +
                RuleSet.Describe(in found[i], in file.Table) + "  " +
                found[i].Rule + ": " + found[i].Message);
        }

        Console.WriteLine();
        if (count == 0)
        {
            Console.WriteLine("all rules pass");
            return 0;
        }

        bool blocked = RuleSet.Blocks(found, count);
        Console.WriteLine(count + " violation(s); " +
            (blocked ? "at least one blocks" : "none blocking"));
        return blocked ? 3 : 0;
    }

    /// <summary>
    /// What a source refers to and does not have: unbound references, which name something by
    /// label, and dangling ones, whose node was deleted. A valid state, not an error.
    /// </summary>
    static int Missing(string path)
    {
        SourceFile file = SourceRead.FromFile(path);

        Finding[] findings = null;
        int count = RelationCheck.Check(in file.Src, in file.Table, ref findings);

        int shown = 0;
        for (int i = 0; i < count; i++)
        {
            if (findings[i].Kind != FindingKind.Unbound && findings[i].Kind != FindingKind.DanglingReference)
            {
                continue;
            }
            Console.WriteLine(findings[i].Node + "  " + findings[i].Kind + "  " + findings[i].Detail);
            shown++;
        }

        Console.WriteLine();
        Console.WriteLine(shown + " missing. This is a valid state, not an error.");
        return 0;
    }

    static int Refs(string path, string node)
    {
        SourceFile file = SourceRead.FromFile(path);

        NodeId target = ParseNode(node);
        NodeId[] referrers = null;
        int count = SourceWalk.Referrers(in file.Src, target, ref referrers);

        for (int i = 0; i < count; i++)
        {
            Console.WriteLine(referrers[i] + "  " + Describe(in file, referrers[i]));
        }

        Console.WriteLine();
        Console.WriteLine(count + " referrer(s).");
        return 0;
    }

    public static NodeId ParseNode(string text)
    {
        string digits = text.StartsWith("n") ? text.Substring(1) : text;
        long index;
        if (!long.TryParse(digits, NumberStyles.None, CultureInfo.InvariantCulture, out index)
            || index == long.MaxValue)
        {
            throw new FormatCorruptException("not a node id: " + text);
        }
        return new NodeId(index);
    }

    /// <summary>
    /// A payload on one line, as `cat` prints it on its node's line, with the number of rows a
    /// `many` payload has instead of the rows themselves.
    /// </summary>
    public static string Payload(in SourceFile file, NodeId id)
    {
        if (!SourceWalk.IsContiguous(in file.Src, id))
        {
            return "<" + SourceWalk.PayloadLength(in file.Src, id) + " bytes>";
        }

        PayloadFormat format = GraphText.FormatOf(in file.Table, file.Src.Nodes[id.Index].Kind);
        string part = GraphText.Payload(in format, SourceWalk.Payload(in file.Src, id), out int rows, elide: true);
        if (rows == 0) return part;
        return (part.Length > 0 ? part + " " : "") + "(" + rows + (rows == 1 ? " row)" : " rows)");
    }

    public static string Describe(in SourceFile file, NodeId id)
    {
        QualifiedName kind = KindTable.NameOf(in file.Table, file.Src.Nodes[id.Index].Kind);
        string name = kind.Name ?? "<unknown-kind>";

        string payload = Payload(in file, id);
        return payload.Length == 0 ? name : name + " " + payload;
    }    }
