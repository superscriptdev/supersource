using System;
using System.Collections.Generic;
using System.IO;

namespace Supersource.Cli;

/// <summary>
/// One parameter of a tool, and how it reaches the command line.
///
/// A parameter states three things about itself: whether it is positional or a flag, whether a
/// flag carries a value, and whether it is required. The argv and the JSON schema are both
/// derived from those.
/// </summary>
public struct McpParam
{
    /// <summary>What the caller names it in `arguments`.</summary>
    public string Name;

    /// <summary>The flag as the CLI spells it, or null when this is a positional.</summary>
    public string Flag;

    /// <summary>A flag that is present or absent rather than one carrying a value.</summary>
    public bool Boolean;

    public bool Required;

    /// <summary>Split on whitespace into several positionals; see <see cref="Rest"/>.</summary>
    public bool Words;

    public string About;

    /// <summary>A positional argument, in the order the verb expects it.</summary>
    public static McpParam At(string name, string about, bool required = true)
    {
        McpParam p = default;
        p.Name = name;
        p.About = about;
        p.Required = required;
        return p;
    }

    /// <summary>
    /// Trailing positionals given as one space-separated string, each word its own argument.
    /// Last in a tool's table, and optional.
    /// </summary>
    public static McpParam Rest(string name, string about)
    {
        McpParam p = At(name, about, false);
        p.Words = true;
        return p;
    }

    /// <summary>A flag carrying a value: `--name value`.</summary>
    public static McpParam Option(string name, string about)
    {
        McpParam p = default;
        p.Name = name;
        p.Flag = "--" + name;
        p.About = about;
        return p;
    }

    /// <summary>A flag that is present or absent: `--name`.</summary>
    public static McpParam Switch(string name, string about)
    {
        McpParam p = default;
        p.Name = name;
        p.Flag = "--" + name;
        p.Boolean = true;
        p.About = about;
        return p;
    }
}

/// <summary>One tool an agent may call, and the argv it becomes.</summary>
public struct McpTool
{
    /// <summary>What the agent calls it. Dotted, so related tools read as a family.</summary>
    public string Name;

    public string About;

    /// <summary>The verb, as words. `Takes` follows them, in order.</summary>
    public string[] Verb;

    public McpParam[] Takes;

    /// <summary>Whether it can change a file. Stated in the generated description.</summary>
    public bool Writes;

    public static McpTool Read(string name, string about, string[] verb, params McpParam[] takes)
    {
        McpTool t = default;
        t.Name = name;
        t.About = about;
        t.Verb = verb;
        t.Takes = takes ?? Array.Empty<McpParam>();
        return t;
    }

    public static McpTool Write(string name, string about, string[] verb, params McpParam[] takes)
    {
        McpTool t = Read(name, about, verb, takes);
        t.Writes = true;
        return t;
    }
}

/// <summary>
/// A CLI's own verbs as tools an agent may call, and the argv a call becomes.
///
/// The verbs are the tools. Nothing here knows what a verb does: a tool is a name, a verb and an
/// ordered parameter list, and the answer is whatever the CLI printed. A verb becomes callable
/// by gaining a table row. The engine's `superscript mcp` speaks the protocol over these tables,
/// and its JSON stays there.
///
/// Nothing may write to stdout while a verb runs. The server speaks JSON-RPC over it, so a verb's
/// own output there is a protocol error rather than noise; <see cref="Call"/> redirects both
/// streams for the duration and hands back what it caught.
/// </summary>
public static class Mcp
{
    /// <summary>The name the client gave when it connected, or null before it has.</summary>
    public static string Client;

    /// <summary>
    /// The name the server's calls read and write under: the agent's own, when the process acts
    /// for one (Quire docs/proposals/615), else the client's.
    /// </summary>
    public static string AgentName() => Supersource.Seam.AgentIdentity.Current()?.Name ?? Client ?? "an MCP client";

    /// <summary>The tool with this name, or false.</summary>
    public static bool Find(McpTool[] tools, string name, out McpTool found)
    {
        found = default;
        for (int i = 0; i < tools.Length; i++)
        {
            if (tools[i].Name == name) { found = tools[i]; return true; }
        }

        return false;
    }

    /// <summary>
    /// The argv a call becomes, or null with the reason when the arguments do not fit.
    /// <paramref name="argument"/> gives each argument's value as text, `true` or `false` for a
    /// switch, and null when the call leaves it out.
    ///
    /// Positionals are appended in declaration order, and a missing required one is an error
    /// rather than a gap to skip. An optional positional is only valid as the last one, which
    /// <see cref="Check"/> enforces.
    /// </summary>
    public static string[] Argv(in McpTool tool, Func<string, string> argument, out string why)
    {
        why = null;
        var argv = new List<string>(tool.Verb);
        var flags = new List<string>();

        for (int i = 0; i < tool.Takes.Length; i++)
        {
            McpParam take = tool.Takes[i];
            string value = argument(take.Name);

            if (value == null)
            {
                if (take.Required)
                {
                    why = "missing required argument: " + take.Name;
                    return null;
                }

                continue;
            }

            if (take.Boolean)
            {
                // Present and false is absent: `{"check": false}` appends no flag.
                if (value == "false") continue;
                if (value != "true")
                {
                    why = take.Name + " is a flag; pass true or false";
                    return null;
                }

                flags.Add(take.Flag);
                continue;
            }

            if (value.Length == 0)
            {
                why = take.Name + " is empty";
                return null;
            }

            if (take.Words)
            {
                foreach (string word in value.Split((char[])null, StringSplitOptions.RemoveEmptyEntries)) argv.Add(word);
            }
            else if (take.Flag == null) argv.Add(value);
            else { flags.Add(take.Flag); flags.Add(value); }
        }

        // Flags after every positional: a verb reads its positionals by index, and some scan
        // the tail for options.
        argv.AddRange(flags);
        return argv.ToArray();
    }

    /// <summary>
    /// What a tool table has to be true for: no duplicate names, and no optional positional
    /// before a required one. Called from the tests of every layer that publishes a table.
    /// </summary>
    public static void Check(McpTool[] tools)
    {
        var names = new HashSet<string>(StringComparer.Ordinal);
        for (int i = 0; i < tools.Length; i++)
        {
            McpTool tool = tools[i];
            if (string.IsNullOrEmpty(tool.Name))
            {
                throw new ArgumentException("a tool with no name");
            }

            if (!names.Add(tool.Name))
            {
                throw new ArgumentException("two tools named " + tool.Name);
            }

            if (tool.Verb == null || tool.Verb.Length == 0)
            {
                throw new ArgumentException(tool.Name + " names no verb");
            }

            bool optionalSeen = false;
            for (int t = 0; t < tool.Takes.Length; t++)
            {
                McpParam take = tool.Takes[t];
                if (string.IsNullOrEmpty(take.Name))
                {
                    throw new ArgumentException(tool.Name + " has a parameter with no name");
                }

                if (take.Flag != null) continue;

                if (optionalSeen && take.Required)
                {
                    throw new ArgumentException(
                        tool.Name + ": required positional \"" + take.Name
                        + "\" follows an optional one, so argv would be off by a position");
                }

                optionalSeen |= !take.Required;
            }
        }
    }

    /// <summary>
    /// Run the verb and give back what it printed, both streams: a verb that refuses says why
    /// on stderr.
    /// </summary>
    public static string Call(Func<string[], int> run, string[] argv, out bool ok)
    {
        TextWriter outWas = Console.Out;
        TextWriter errWas = Console.Error;
        var into = new StringWriter();
        int code;

        try
        {
            Console.SetOut(into);
            Console.SetError(into);
            // A tool's write to an open session is an agent's, under the name the agent gave itself
            // (Quire docs/proposals/615) or else its client's, which the session holds for its person
            // until her setting lets it write.
            using (Supersource.Seam.SeamEdit.As(AgentName(), Supersource.Seam.SeamWriter.Agent))
                code = run(argv);
        }
        catch (Exception error)
        {
            ok = false;
            return error.Message;
        }
        finally
        {
            Console.SetOut(outWas);
            Console.SetError(errWas);
        }

        ok = code == 0;
        string said = into.ToString();
        return said.Length == 0 ? (ok ? "done" : "failed") : said;
    }

    // ---- the format's own tools ---------------------------------------------------------

    /// <summary>
    /// The verbs answered as tools: every verb but `roundtrip`, `upgrade` and `merge`, which the
    /// command line still answers.
    /// </summary>
    public static McpTool[] Tools()
    {
        McpParam file = McpParam.At("file", "path to the .ss file");
        McpParam node = McpParam.At("node", "a node, as `n12` or `12`");
        McpParam text = McpParam.Option("text", "the text, as source.cat prints it");
        text.Required = true;

        return new[]
        {
            McpTool.Read("source.stat", "Counts, payload sizes, and how much of it this build can interpret.",
                new[] { "stat" }, file),
            McpTool.Read("source.cat",
                "The graph as text, or the subtree under one node: a line per node with its kind, "
                + "its payload as its schema reads it and its id, then the rows of a table payload "
                + "(`| 1, 1.5, true`), its references (`--relation data--> n12`) and its children, "
                + "indented. source.put reads this text back.",
                new[] { "cat" }, file, McpParam.At("node", "only the subtree under this node, as `n12`", false)),
            McpTool.Read("source.node", "One node, its children and its references.",
                new[] { "node" }, file, node),
            McpTool.Read("source.validate", "Structural integrity only; source.rules checks the rest.",
                new[] { "validate" }, file),
            McpTool.Read("source.rules", "Source rules and schema conformance.", new[] { "rules" }, file),
            McpTool.Read("source.missing", "Unbound and dangling references. A valid state, not an error.",
                new[] { "missing" }, file),
            McpTool.Read("source.refs", "What references a node.", new[] { "refs" }, file, node),
            McpTool.Read("source.kinds", "The kind schemas the source carries.", new[] { "kinds" }, file),
            McpTool.Read("source.find", "Nodes by local kind name, and optionally by payload text, each with the line that matched and where it stands.",
                new[] { "find" }, McpParam.At("path", "a source, or a folder for every source under it"),
                McpParam.At("kind", "a local kind name, or any"),
                McpParam.At("text", "words the text holds, whatever their case", false)),
            McpTool.Read("source.sections", "Section sizes, and sections this build did not understand.",
                new[] { "sections" }, file),
            McpTool.Read("source.verify", "Whether the stored digest matches.", new[] { "verify" }, file),
            McpTool.Read("source.diff", "What changed between two states of one source.",
                new[] { "diff" }, McpParam.At("before", "path to the earlier state"),
                McpParam.At("after", "path to the later state")),
            McpTool.Read("source.fingerprint",
                "A tree's SHA-256: the root's, or the tree under one node. Two states give the same "
                + "fingerprint exactly when the tree reads the same in both, so two states compare "
                + "without reading either. A renamed kind keeps it.",
                new[] { "fingerprint" }, file, McpParam.At("node", "the tree's root, as `n12`", false),
                McpParam.Switch("children", "also each direct child's fingerprint, a line each")),
            McpTool.Read("source.deps", "External references, and whether they resolve against the libraries given.",
                new[] { "deps" }, file,
                McpParam.Rest("libs", "paths to the sources to resolve against, separated by spaces")),

            McpTool.Write("source.new",
                "Create a source with a root of the named kind: one seeded from the source `kinds` "
                + "names, or else a plain name, which becomes a kind of the new source's own with a "
                + "text payload.",
                new[] { "new" },
                McpParam.At("file", "path to write the .ss file to"),
                McpParam.Option("root", "the root node's kind"),
                McpParam.Option("label", "UTF-8 payload for the root, if its kind carries text"),
                McpParam.Option("kinds", "a source whose embedded schemas to seed the table from"),
                McpParam.Option("identity", "\"mint\" (the default) or 32 hex digits"),
                McpParam.Switch("force", "replace the destination if it exists")),

            McpTool.Write("source.put",
                "Write text as source.cat prints it back into the source. This is how to edit a "
                + "source's nodes. Each outermost line names a node already there by id, and the "
                + "subtree under it becomes what the text says: a line with an id restates that "
                + "node (kind, payload, rows, references, place), a line without one adds a node "
                + "(`@name` at its end lets a reference point at it), and a node the text leaves "
                + "out of a restated subtree is deleted. A line `...` among a node's children keeps "
                + "the children the text leaves out where they are: lines before it go first and "
                + "lines after it last. External references are written as source.cat prints them, "
                + "a `dependency` and an `external-ref` with `--of-->` to it. Unchanged text is no "
                + "change; a changed row is a splice of that row.",
                new[] { "put" }, file,
                text,
                McpParam.Option("kinds", "a source whose embedded schemas to seed kind names from"),
                McpParam.Switch("dry-run", "report the operations and write nothing"),
                McpParam.Option("expect-hash", "refuse unless the file's sha256 matches"),
                McpParam.Option("why", "a line saying why, which a live project keeps with the change in its history"),
                McpParam.Option("branch", "a branch of a live project to work in, made by its first write; `live` for the live state. Without it everyone works live, agents too")),
        };
    }
}
