using System;
using System.Collections.Generic;
using System.IO;
using System.Text;

namespace Supersource.Seam;

/// <summary>
/// Who an agent is, as the tools tell a project's session (Quire docs/proposals/615, "An agent's
/// identity"): the key that stays the same for one agent session across the command line and the MCP
/// tools, the family that made its model, the model in words, the name a person calls it and the goal
/// it works towards now. The format gives none of them a meaning: they travel as text a person reads.
/// </summary>
public sealed record AgentIdentity(string Key, string Family, string Model, string Name, string Goal)
{
    /// <summary>The variable naming the agent session a process acts for; `none` says it acts for none, as a
    /// test run does, so only an agent the agent variable names acts.</summary>
    public const string IdVariable = "SUPERSOURCE_AGENT_ID";

    /// <summary>The variable naming the family of the agent's model, such as Claude.</summary>
    public const string FamilyVariable = "SUPERSOURCE_AGENT_FAMILY";

    /// <summary>The variable naming the agent's model.</summary>
    public const string ModelVariable = "SUPERSOURCE_AGENT_MODEL";

    /// <summary>The variable giving the agent's goal.</summary>
    public const string GoalVariable = "SUPERSOURCE_AGENT_GOAL";

    /// <summary>The variable naming the folder the identities are kept in, in place of the user's own.</summary>
    public const string FolderVariable = "SUPERSOURCE_AGENTS";

    /// <summary>The session id Claude Code gives every command and MCP server it starts.</summary>
    public const string ClaudeSession = "CLAUDE_CODE_SESSION_ID";

    /// <summary>The value of <see cref="IdVariable"/> that says a process acts for no agent, as a test run does.</summary>
    public const string NoAgent = "none";

    /// <summary>
    /// The agent the current process acts for, or null for a tool: one with a key, from
    /// <see cref="IdVariable"/> or Claude Code's session id, or one the agent variable names. What its
    /// file holds comes first, then the variables, and an agent that has not named itself is called by
    /// its family and the first four characters of its key.
    /// </summary>
    public static AgentIdentity Current() => Of(Environment.GetEnvironmentVariable);

    /// <summary>The agent the variables a function gives describe, as <see cref="Current"/> says.</summary>
    public static AgentIdentity Of(Func<string, string> variable)
    {
        string id = Some(variable(IdVariable));
        string session = id == null ? Some(variable(ClaudeSession)) : null;
        string key = id == NoAgent ? null : id ?? session;
        string named = Some(variable(SeamEdit.AgentVariable));
        if (key == null && named == null) return null;
        Dictionary<string, string> kept = key == null ? new() : Read(FileOf(key, variable(FolderVariable)));
        string model = Kept(kept, "model") ?? ModelWords(Some(variable(ModelVariable)));
        string family = Kept(kept, "family") ?? Some(variable(FamilyVariable)) ?? FamilyOf(model)
            ?? (session != null ? "Claude" : null);
        string name = Kept(kept, "name") ?? named ?? (family ?? "Agent") + " " + Short(key);
        string goal = Kept(kept, "goal") ?? Some(variable(GoalVariable));
        return new AgentIdentity(key ?? "", family ?? "", model ?? "", name, goal ?? "");
    }

    /// <summary>
    /// This identity with what is given in place of its own: a field given as null stays, and one
    /// given empty is cleared, except the name, which falls back to the family and the key. A model
    /// id names the family when none is known.
    /// </summary>
    public AgentIdentity With(string family = null, string model = null, string name = null, string goal = null)
    {
        string f = family ?? (Family.Length > 0 ? Family : FamilyOf(model) ?? "");
        string n = name == null ? Name : name.Length > 0 ? name : (f.Length > 0 ? f : "Agent") + " " + Short(Key);
        return new AgentIdentity(Key, f, model == null ? Model : ModelWords(model), n, goal ?? Goal);
    }

    /// <summary>The file an agent's identity is kept in: its key, made safe as a file name, under the folder.</summary>
    public static string FileOf(string key, string folder = null)
    {
        folder = Some(folder) ?? Some(Environment.GetEnvironmentVariable(FolderVariable))
            ?? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "superscript", "agents");
        var safe = new StringBuilder();
        foreach (char c in key) safe.Append(char.IsAsciiLetterOrDigit(c) || c == '-' || c == '_' ? c : '_');
        return Path.Combine(folder, safe + ".txt");
    }

    /// <summary>
    /// Keeps the identity in its key's file, a line for each field a person can read, and removes the
    /// files of agents not heard from in a week. False when it has no key to keep it under.
    /// </summary>
    public bool Save(string folder = null)
    {
        if (string.IsNullOrEmpty(Key)) return false;
        string path = FileOf(Key, folder);
        Directory.CreateDirectory(Path.GetDirectoryName(path));
        var text = new StringBuilder();
        text.Append("key ").Append(Line(Key)).Append('\n');
        text.Append("family ").Append(Line(Family)).Append('\n');
        text.Append("model ").Append(Line(Model)).Append('\n');
        text.Append("name ").Append(Line(Name)).Append('\n');
        text.Append("goal ").Append(Line(Goal)).Append('\n');
        File.WriteAllText(path, text.ToString(), new UTF8Encoding(false));
        Forget(Path.GetDirectoryName(path), path);
        return true;
    }

    /// <summary>The identity in a few lines, as `superscript agent` prints it.</summary>
    public string Words()
    {
        var text = new StringBuilder();
        text.Append("name   ").Append(Name).Append('\n');
        text.Append("family ").Append(Family.Length > 0 ? Family : "(none)").Append('\n');
        text.Append("model  ").Append(Model.Length > 0 ? Model : "(not given)").Append('\n');
        text.Append("goal   ").Append(Goal.Length > 0 ? Goal : "(not given)").Append('\n');
        text.Append("key    ").Append(Key.Length > 0 ? Key : "(none)").Append('\n');
        return text.ToString();
    }

    /// <summary>
    /// A model as words: an id such as `claude-opus-5-5` or `claude-sonnet-4-5-20250929` as "Opus 5.5"
    /// and "Sonnet 4.5", and any other model as given.
    /// </summary>
    public static string ModelWords(string model)
    {
        if (string.IsNullOrEmpty(model)) return model ?? "";
        string id = model.Trim();
        int bracket = id.IndexOf('[');
        if (bracket > 0) id = id.Substring(0, bracket);
        if (!id.StartsWith("claude-", StringComparison.OrdinalIgnoreCase) || id.Contains(' ')) return model.Trim();
        string word = null;
        var numbers = new List<string>();
        foreach (string part in id.Substring(7).Split('-', StringSplitOptions.RemoveEmptyEntries))
        {
            bool digits = part.Length <= 2 && IsDigits(part);
            if (digits) numbers.Add(part);
            else if (!IsDigits(part) && word == null) word = char.ToUpperInvariant(part[0]) + part.Substring(1).ToLowerInvariant();
        }
        if (word == null) return model.Trim();
        return numbers.Count == 0 ? word : word + " " + string.Join(".", numbers);
    }

    /// <summary>The family a model id names by its first word: Claude, GPT or Gemini, or none.</summary>
    public static string FamilyOf(string model)
    {
        if (string.IsNullOrEmpty(model)) return null;
        string first = model.Trim().Split('-', ' ')[0].ToLowerInvariant();
        return first switch
        {
            "claude" => "Claude",
            "opus" or "sonnet" or "haiku" or "fable" => "Claude",
            "gpt" => "GPT",
            "gemini" => "Gemini",
            _ => null,
        };
    }

    static bool IsDigits(string s)
    {
        foreach (char c in s) if (c < '0' || c > '9') return false;
        return s.Length > 0;
    }

    static string Short(string key) => string.IsNullOrEmpty(key) ? "" : key.Length <= 4 ? key : key.Substring(0, 4);

    static string Some(string s) => string.IsNullOrWhiteSpace(s) ? null : s.Trim();

    static string Kept(Dictionary<string, string> kept, string field) => kept.TryGetValue(field, out string v) ? Some(v) : null;

    static string Line(string s) => (s ?? "").Replace('\r', ' ').Replace('\n', ' ');

    static Dictionary<string, string> Read(string path)
    {
        var fields = new Dictionary<string, string>();
        string text;
        try { text = File.ReadAllText(path); }
        catch (IOException) { return fields; }
        catch (UnauthorizedAccessException) { return fields; }
        foreach (string line in text.Split('\n'))
        {
            int space = line.IndexOf(' ');
            if (space <= 0) continue;
            fields[line.Substring(0, space)] = line.Substring(space + 1).TrimEnd('\r');
        }
        return fields;
    }

    // Removes the identities of agents not heard from in a week, past the one just written.
    static void Forget(string folder, string kept)
    {
        try
        {
            DateTime before = DateTime.UtcNow.AddDays(-7);
            foreach (string file in Directory.GetFiles(folder, "*.txt"))
                if (file != kept && File.GetLastWriteTimeUtc(file) < before) File.Delete(file);
        }
        catch (IOException) { }
        catch (UnauthorizedAccessException) { }
    }
}
