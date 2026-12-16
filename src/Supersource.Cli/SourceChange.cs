using System;
using System.Collections.Generic;
using System.IO;
using System.Text;
using Supersource.Format;
using Supersource.Kinds;
using Supersource.Rules;
using Supersource.Timeline;

namespace Supersource.Cli;

/// <summary>
/// One change a verb makes to a source. The source is read from its file, or from the live
/// project that holds the file, and its structure is checked. The verb's operations go through the
/// log, so ids are kept and undo has what it needs. Then the nodes they touched are checked against
/// their schemas, and the result is saved, or sent to the project under the verb's name. `put`
/// makes its operations from text, and the engine's `rename` and `comments` make theirs directly.
/// </summary>
public sealed class SourceChange : IDisposable
{
    /// <summary>The source, as the operations so far leave it.</summary>
    public SourceFile File;

    /// <summary>A line for each operation done, as the verb prints them.</summary>
    public readonly StringBuilder Report = new StringBuilder();

    /// <summary>How many operations have been done.</summary>
    public int Steps { get; private set; }

    readonly HashSet<NodeId> touched = new HashSet<NodeId>();
    readonly string verb;
    readonly string path;
    readonly string before;
    readonly int dangling;
    Seam.SeamEdit seam;

    /// <summary>A change refused before it was made, for the reason given: exit 3.</summary>
    public sealed class Refused : Exception
    {
        public Refused(string reason) : base(reason) { }
    }

    SourceChange(string verb, string path, Seam.SeamEdit seam, SourceFile file, string before)
    {
        this.verb = verb;
        this.path = path;
        this.seam = seam;
        this.before = before;
        File = file;
        dangling = Dangling(in File.Src);
    }

    /// <summary>
    /// Opens the source at <paramref name="path"/> for <paramref name="verb"/>, as `supersource
    /// put` or `superscript rename`: the session's source while a live project holds the file,
    /// the file's otherwise. Refused when <paramref name="expectHash"/> names other bytes than
    /// the file holds; throws <see cref="ArgumentException"/> when its structure does not check.
    /// </summary>
    public static SourceChange Open(string verb, string path, string expectHash = null)
    {
        if (Seam.SeamEdit.Open(path, out Seam.SeamEdit seam, writes: expectHash == null))
        {
            if (expectHash != null)
            {
                seam.Dispose();
                throw new Refused("a session holds the file, and --expect-hash names the file's bytes, "
                    + "which are not what the session holds; read it again without --expect-hash");
            }
            var held = new SourceChange(verb, path, seam, seam.Read(), null);
            held.CheckStructure();
            return held;
        }

        string before = ContentHash.OfFile(path).ToString();
        if (expectHash != null && !string.Equals(before, expectHash, StringComparison.OrdinalIgnoreCase))
        {
            throw new Refused("file hash differs from --expect-hash; inspect the current file before retrying");
        }
        var change = new SourceChange(verb, path, null, SourceRead.FromFile(path), before);
        change.CheckStructure();
        return change;
    }

    /// <summary>
    /// Applies one operation through the log and reports it, with <paramref name="note"/> after
    /// it. Answers the node the operation made or changed.
    /// </summary>
    public NodeId Do(Operation op, string note = null)
    {
        Log.Do(ref File.Log, ref File.Src, op);
        Operation applied = File.Log.Entries[File.Log.At - 1].Op;
        Steps++;
        touched.Add(applied.Node);
        Report.Append(Steps).Append("  ").Append(applied.Kind).Append("  ").Append(applied.Node)
            .Append(Program.Describe(in File, in applied));
        if (note != null) Report.Append("  ").Append(note);
        Report.AppendLine();
        return applied.Node;
    }

    /// <summary>
    /// Checks the nodes the operations touched, prints the source, the input and what was done to
    /// <paramref name="output"/>, then saves the file or sends the operations to the session that
    /// holds it, with <paramref name="why"/>. A dry run stops before saving. Answers the exit code:
    /// 0 done, no change or a dry run, 3 refused. A check that fails throws.
    /// </summary>
    public int Finish(TextWriter output, TextWriter errors, bool dryRun = false, string why = null)
    {
        CheckStructure();
        CheckPayloads();

        string word = verb.Substring(verb.IndexOf(' ') + 1);
        if (seam == null && ContentHash.OfFile(path).ToString() != before)
        {
            return Refuse(errors, word, "file changed while preparing the change; no save attempted");
        }

        output.WriteLine("source " + File.Src.Identity);
        output.WriteLine(seam == null ? "input hash " + before : "session " + seam.Signpost.Holder + ", at revision " + seam.Revision);
        output.Write(Report.ToString());

        int now = Dangling(in File.Src);
        if (now > dangling)
        {
            output.WriteLine((now - dangling) + " more node(s) now hold a reference to a deleted node; `missing` lists them");
        }

        if (Steps == 0)
        {
            output.WriteLine("no change");
            return 0;
        }
        if (dryRun)
        {
            output.WriteLine("dry run: " + Steps + " edit(s) checked; " + (seam == null ? "file unchanged" : "nothing sent"));
            return 0;
        }
        if (seam != null)
        {
            using (Seam.SeamEdit.Says(why))
            {
                var answer = seam.Send(in File, verb, Seam.SeamWriter.Tool, out int operations);
                if (answer.Outcome == Seam.SeamOutcome.Refused)
                {
                    errors.WriteLine(word + " " + Seam.SeamEdit.Said(answer, seam.Branch));
                    return 3;
                }
                output.WriteLine("sent " + Steps + " edit(s) as " + operations + " operation(s)");
                output.WriteLine(Seam.SeamEdit.Said(answer, seam.Branch));
                return 0;
            }
        }
        if (System.IO.File.Exists(path + ".writing"))
        {
            return Refuse(errors, word, "a .writing sibling already exists; preserve it before retrying");
        }
        if (!SourceWrite.Replace(ref File, path, out string refusal)) return Refuse(errors, word, refusal);
        output.WriteLine("saved " + Steps + " edit(s)");
        return 0;
    }

    public void Dispose()
    {
        seam?.Dispose();
        seam = null;
        SourceFile.Close(ref File);
    }

    static int Refuse(TextWriter errors, string word, string reason)
    {
        errors.WriteLine(word + " refused: " + reason);
        return 3;
    }

    void CheckStructure()
    {
        if (!SourceValidate.Check(in File, out Problem[] problems))
            throw new ArgumentException("structural validation failed: " + problems[0].Kind + " " + problems[0].Node);
    }

    void CheckPayloads()
    {
        RuleViolation[] found = new RuleViolation[8];
        int count = StockRules.PayloadMatchesTheSchema(in File.Src, in File.Table, ref found, 0);
        count = StockRules.EdgeDataMatchesTheRelation(in File.Src, in File.Table, ref found, count);
        for (int i = 0; i < count; i++)
            if (touched.Contains(found[i].Node))
                throw new ArgumentException(found[i].Node + ": " + found[i].Message);

        // A dependency names a source something points into, so never an unminted one (§5.1).
        foreach (NodeId node in touched)
        {
            if (node.IsNone || node.Index >= File.Src.NodeCount || !File.Src.IsLive(node)) continue;
            if (!KindTable.NameOf(in File.Table, File.Src.Nodes[node.Index].Kind).Equals(ExternalKinds.Dependency)) continue;
            if (ExternalKinds.TryDecodeDependency(SourceWalk.Payload(in File.Src, node), out SourceId source, out _, out _)
                && source.IsNone)
                throw new ArgumentException(node + ": an unminted source cannot be referred to");
        }
    }

    static int Dangling(in Source src)
    {
        NodeId[] found = null;
        return SourceWalk.Dangling(in src, ref found);
    }
}
