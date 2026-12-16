using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text;
using Supersource.Format;
using Supersource.Kinds;

namespace Supersource.Cli;

/// <summary>
/// `find`: the nodes of a kind, or of any, whose text holds some words, in a source or in every
/// source of a folder. It prints the line that matched, and where the node stands: the labels
/// around it as a path, and the label of what it points at first, such as what a comment is about.
/// What those labels mean is the kinds' business. Words are found whatever their case, and across
/// the end of a line, since text wraps where its writer's editor did.
/// </summary>
static class FindVerb
{
    public const string UsageLine =
        "  find <file|folder> <kind|any> [text] [--in <file|folder>...]  nodes by local kind name and payload text, each with the line that matched and where it stands; a folder is every source under it";

    const string Any = "any";

    /// <summary>Letters shown on each side of the words in a long line, and of a label in a path.</summary>
    const int Beside = 100, LabelShown = 60;

    public static int Run(string[] args)
    {
        var given = new List<string>();
        var at = new List<string>();
        bool others = false;
        foreach (string arg in args.Skip(1))
        {
            if (arg == "--in") others = true;
            else if (arg.StartsWith("--", StringComparison.Ordinal) && !others && given.Count < 2) return Usage();
            else (others ? at : given).Add(arg);
        }
        if (given.Count is < 2 or > 3 || others && at.Count == 0) return Usage();
        at.Insert(0, given[0]);
        bool many = at.Count > 1 || Directory.Exists(given[0]);
        if (!SourcesAt.List(at, out List<string> paths, out string missing))
        {
            Console.Error.WriteLine("no file or folder at " + missing);
            return 2;
        }

        int found = 0, held = 0;
        var unread = new List<string>();
        foreach (string path in paths)
        {
            List<string> lines;
            try { lines = One(path, given[1], given.Count > 2 ? given[2] : null); }
            catch (Exception error) when (many) { unread.Add(path.Replace('\\', '/') + ": " + error.Message); continue; }
            if (lines.Count == 0) continue;
            found += lines.Count;
            held++;
            if (many) Console.WriteLine((held > 1 ? Environment.NewLine : "") + path.Replace('\\', '/'));
            foreach (string line in lines) Console.WriteLine((many ? "  " : "") + line);
        }

        Console.WriteLine();
        Console.WriteLine(found + " node(s)" + (many ? " in " + held + " of " + (paths.Count - unread.Count) + " source(s)" : ""));
        foreach (string path in unread) Console.WriteLine("not read  " + path);
        return 0;
    }

    static int Usage()
    {
        Console.Error.WriteLine("usage:" + UsageLine[1..]);
        return 1;
    }

    static List<string> One(string path, string kind, string text)
    {
        var lines = new List<string>();
        SourceFile file = SourceRead.FromFile(path);
        try
        {
            byte[] wanted = text == null ? null : Encoding.UTF8.GetBytes(text);
            for (long i = Source.NextLive(in file.Src, 0); i < file.Src.NodeCount; i = Source.NextLive(in file.Src, i + 1))
            {
                var node = new NodeId(i);
                QualifiedName name = KindTable.NameOf(in file.Table, file.Src.Nodes[i].Kind);
                if (name.IsNone || kind != Any && name.Name != kind) continue;
                string shown;
                if (IsText(in file, node))
                {
                    if (!Line(Encoding.UTF8.GetString(SourceWalk.Payload(in file.Src, node)), text, out shown)) continue;
                    shown = shown.Length == 0 ? "" : "\"" + shown + "\"";
                }
                else
                {
                    if (wanted != null && !Program.Holds(in file.Src, node, wanted)) continue;
                    shown = Program.Payload(in file, node);
                }
                string place = Around(in file, node);
                string toward = Toward(in file, node);
                lines.Add(node.ToString().PadRight(10) + (kind == Any ? name.Name.PadRight(16) : "") + shown
                    + (place.Length == 0 ? "" : "  in " + place) + (toward.Length == 0 ? "" : "  " + toward));
            }
        }
        finally
        {
            SourceFile.Close(ref file);
        }
        return lines;
    }

    static bool IsText(in SourceFile file, NodeId node)
    {
        if (!SourceWalk.IsContiguous(in file.Src, node)) return false;
        PayloadFormat format = GraphText.FormatOf(in file.Table, file.Src.Nodes[node.Index].Kind);
        // Text after a header, such as a dependency's address, is shown whole, its header with it.
        return format.Form == PayloadForm.Text && format.Header.Size == 0;
    }

    /// <summary>The lines of a text the words are in, or its first line when no words are asked for.</summary>
    static bool Line(string said, string text, out string line)
    {
        line = "";
        // The same length as the text, so a place in one is the place in the other.
        string flat = said.Replace('\r', ' ').Replace('\n', ' ');
        if (string.IsNullOrEmpty(text))
        {
            int end = said.IndexOf('\n');
            line = end < 0 ? said : said[..end].TrimEnd() + " …";
            return true;
        }
        var lines = new List<string>();
        int shown = -1;
        for (int at = flat.IndexOf(text, StringComparison.OrdinalIgnoreCase); at >= 0;
             at = flat.IndexOf(text, at + 1, StringComparison.OrdinalIgnoreCase))
        {
            if (at < shown) continue;
            int from = at == 0 ? 0 : said.LastIndexOf('\n', at - 1) + 1;
            int to = said.IndexOf('\n', at + text.Length - 1);
            if (to < 0) to = said.Length;
            // A line of hundreds of letters is shown around the words.
            int left = Math.Max(from, at - Beside), right = Math.Min(to, at + text.Length + Beside);
            lines.Add((left > from ? "…" : "") + flat[left..right].Trim() + (right < to ? "…" : ""));
            shown = to;
        }
        line = string.Join(" … ", lines);
        return lines.Count > 0;
    }

    /// <summary>The labels of what a node stands in, outermost first, without the source's own.</summary>
    static string Around(in SourceFile file, NodeId node)
    {
        var names = new List<string>();
        for (NodeId at = file.Src.Nodes[node.Index].Parent; at.IsSome && at != file.Src.Root && file.Src.IsLive(at); at = file.Src.Nodes[at.Index].Parent)
            if (Label(in file, at) is { } label && (names.Count == 0 || names[0] != label)) names.Insert(0, label);
        return string.Join(".", names);
    }

    /// <summary>What a node points at first, when that has a label: what a comment is about, or a parameter's type.</summary>
    static string Toward(in SourceFile file, NodeId node)
    {
        if (SourceWalk.RefCount(in file.Src, node) == 0) return "";
        Ref r = SourceWalk.RefAt(in file.Src, node, 0);
        if (!r.IsBound || !file.Src.IsLive(r.Target) || Label(in file, r.Target) is not { } label) return "";
        return (KindTable.RelationNameOf(in file.Table, r.Relation).Name ?? "?") + " " + label;
    }

    static string Label(in SourceFile file, NodeId node)
    {
        if (!IsText(in file, node)) return null;
        string text = Encoding.UTF8.GetString(SourceWalk.Payload(in file.Src, node));
        return text.Length > 0 && (char.IsLetter(text[0]) || text[0] == '_') && !text.Contains('\n')
            ? text.Length > LabelShown ? text[..LabelShown].TrimEnd() + "…" : text : null;
    }
}

/// <summary>The sources among files and folders, every folder under a folder included.</summary>
public static class SourcesAt
{
    /// <summary>False when something given is not there, with what.</summary>
    public static bool List(IReadOnlyList<string> given, out List<string> paths, out string missing)
    {
        paths = new List<string>();
        missing = null;
        var all = new List<string>();
        foreach (string at in given)
        {
            if (File.Exists(at)) all.Add(at);
            else if (Directory.Exists(at)) Under(at, all);
            else { missing = at; return false; }
        }
        var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (string path in all) if (seen.Add(Path.GetFullPath(path))) paths.Add(path);
        return true;
    }

    /// <summary>Folders of builds, packages and tools, and those whose name begins with a dot, hold no source of a person's.</summary>
    static void Under(string folder, List<string> into)
    {
        string[] files = Directory.GetFiles(folder, "*.ss");
        Array.Sort(files, StringComparer.Ordinal);
        into.AddRange(files);
        string[] folders = Directory.GetDirectories(folder);
        Array.Sort(folders, StringComparer.Ordinal);
        foreach (string inner in folders)
            if (Path.GetFileName(inner) is var name && name[0] != '.' && name is not ("bin" or "obj" or "node_modules")) Under(inner, into);
    }
}
