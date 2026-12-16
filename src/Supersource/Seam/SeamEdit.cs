using System;
using System.Collections.Generic;
using System.IO;
using Supersource.Compare;
using Supersource.Format;
using Supersource.Kinds;
using Supersource.Timeline;

namespace Supersource.Seam;

/// <summary>
/// One verb's visit to the session that holds a source: the source as it stands, which the verb
/// reads, or edits as it would edit the file, and the edit sent back as one journal entry (Quire
/// docs/sessions.md, "Outside tools write through the session"). A verb opens one when it finds a
/// live signpost beside the file, and works on the file itself when it finds none.
/// </summary>
public sealed class SeamEdit : IDisposable
{
    /// <summary>The signpost the verb found.</summary>
    public readonly Signpost Signpost;

    /// <summary>The session's revision the source was read at, which a write is made against.</summary>
    public readonly long Revision;

    /// <summary>The source as the session sent it, as v5 bytes.</summary>
    public readonly byte[] Bytes;

    /// <summary>
    /// Where the tool's new nodes take ids from, when a live project said to read the file and gave
    /// a block past the file's own ids; -1 when the source's own next id serves.
    /// </summary>
    public readonly long IdsFrom;

    /// <summary>Whether the session gave this reader the project's last good state, read from the file the project keeps it in, rather than the live state.</summary>
    public readonly bool Good;

    /// <summary>The branch read and written, or null for the live state (Quire docs/live-project.md, phase 6).</summary>
    public readonly string Branch;

    // The session's kinds and relations in its own order, as section bodies, when the source is
    // read from the file; empty otherwise. Whether a live project said to read the file.
    readonly byte[] kindNames, relationNames;
    readonly bool fromFile;

    readonly SeamClient client;

    SeamEdit(Signpost signpost, SeamClient client, in SeamState state, byte[] bytes, string branch)
    {
        Signpost = signpost;
        Branch = branch;
        this.client = client;
        Revision = state.Revision;
        Bytes = bytes;
        IdsFrom = state.IdsFrom;
        Good = state.Path != null;
        kindNames = state.KindNames;
        relationNames = state.RelationNames;
        fromFile = state.Source == null;
    }

    /// <summary>
    /// The session holding the file at a path, with the source as it stands there, or false when
    /// no live signpost holds the file. A live project may answer that the file holds the session's
    /// revision, and then the source is the file's bytes. A live project that holds no session of
    /// the source says so by giving no names and no block, and then the file is all there is: a read
    /// works on the file as with no signpost. A write, which <paramref name="writes"/> says this is, still
    /// goes to the project, made against the file at revision 0 with every kind and relation named,
    /// and the project loads the source before it takes the write, so the write lands, or is held
    /// back, as every other write does (Quire docs/live-project.md, phases 1 and 2). A project of
    /// one file, whose signpost is beside the file, answers as a project does, so a write reaches it
    /// the same way (Quire docs/proposals/601, "Where everyone is"). A write that
    /// finds no session starts the project's in the background first, through
    /// <see cref="Starting"/>, and goes through it once it holds the source. A signpost whose session
    /// cannot be reached, or that refuses the ask, throws, since writing the file under a live signpost
    /// would race the session.
    /// </summary>
    public static bool Open(string path, out SeamEdit edit, bool writes = false)
    {
        edit = null;
        if (!Signpost.Find(path, out Signpost signpost) && !(writes && Started(path, wait: true) && Signpost.Find(path, out signpost))) return false;
        SeamClient client = SeamClient.Connect(signpost);
        try
        {
            var reader = Reader();
            string branch = signpost.Source == null ? null : BranchOf(reader);
            SeamState state = client.State(reader.Name, reader.Kind, branch);
            // Only a project's session, of a folder or of one file, answers with no bytes.
            if (state.Source == null && state.IdsFrom < 0 && state.KindNames.Length == 0 && state.RelationNames.Length == 0 && state.Path == null
                && !writes)
            {
                client.Dispose();
                return false;
            }
            // A reader given the project's last good state reads the file the project keeps it in.
            string read = state.Path == null || signpost.Folder == null ? path : System.IO.Path.Combine(signpost.Folder, state.Path.Replace('/', System.IO.Path.DirectorySeparatorChar));
            edit = new SeamEdit(signpost, client, in state, state.Source ?? File.ReadAllBytes(read), branch);
            return true;
        }
        catch
        {
            client.Dispose();
            throw;
        }
    }

    /// <summary>A copy of the source as the session sent it, for the verb to read or edit, its new
    /// nodes taking ids from the block the session kept for the tool.</summary>
    public SourceFile Read()
    {
        SourceFile file = SourceRead.FromBytes(Bytes);
        StartIdsAt(ref file, IdsFrom);
        if (fromFile) NumberAs(ref file, Names(kindNames), Names(relationNames));
        return file;
    }

    /// <summary>
    /// Numbers a source's kinds and relations as a session numbers them, given in the session's
    /// order: each takes the place of its name there, a name the source lacks is declared in it, and
    /// one the session lacks is left unnumbered, so a write naming it carries it beside the journal.
    /// With no names given, as for a source a live project holds no session of yet, every kind and
    /// relation is left unnumbered, so a write names each one it uses and the session, which loads
    /// the source before it takes the write, numbers them by name.
    /// </summary>
    public static void NumberAs(ref SourceFile file, QualifiedName[] kinds, QualifiedName[] relations)
    {
        var kindAt = new KindId[kinds.Length];
        for (int i = 0; i < kinds.Length; i++) kindAt[i] = KindTable.Intern(ref file.Table, kinds[i]);
        var relationAt = new RelationId[relations.Length];
        for (int i = 0; i < relations.Length; i++) relationAt[i] = KindTable.InternRelation(ref file.Table, relations[i]);
        var kindSlot = new int[file.Table.KindCount];
        Array.Fill(kindSlot, -1);
        for (int i = 0; i < kindAt.Length; i++) kindSlot[kindAt[i].Value] = i;
        var relationSlot = new int[file.Table.RelationCount];
        Array.Fill(relationSlot, -1);
        for (int i = 0; i < relationAt.Length; i++) relationSlot[relationAt[i].Value] = i;
        file.KindSlot = kindSlot;
        file.RelationSlot = relationSlot;
    }

    /// <summary>
    /// Moves a source's next id on to next, leaving the ids between unused, as a file whose
    /// identity section gives a next id past its last node reads.
    /// </summary>
    public static void StartIdsAt(ref SourceFile file, long next)
    {
        long from = file.Src.NodeCount;
        if (next <= from) return;
        // Ids never handed out have the entries a new table has, so there is nothing to clear.
        Source.ReserveIds(ref file.Src, next);
        file.Src.NodeCount = next;
    }

    /// <summary>
    /// What starts a project's session in the background when a tool or an agent finds none (Quire
    /// docs/proposals/601, "No session running"): given a source's path, and whether to wait until
    /// the session holds it, it starts the session server the project names and answers whether a
    /// session now holds the source, or holds it soon when not waiting. Null where no session server
    /// is installed, as for the format's own command line, which then reads and writes the file. The
    /// engine's command line sets it, since starting a server runs a program. A write starts one and
    /// waits for it; an agent's read starts one and goes on with the file, so the session is there
    /// for the next call.
    /// </summary>
    public static Func<string, bool, bool> Starting;

    // Whether a session holds the source once the starter has run, false when there is none.
    static bool Started(string path, bool wait)
    {
        Func<string, bool, bool> start = Starting;
        if (start == null) return false;
        try { return start(path, wait); }
        catch (IOException) { return false; }
        catch (UnauthorizedAccessException) { return false; }
    }

    /// <summary>
    /// Who takes part in the session holding the source or the project at a path, and where each one
    /// is (Quire docs/proposals/601, "Where everyone is"), with the signpost that names the session; a
    /// folder is the project above it. Null, and no signpost, when no session holds it, since asking who
    /// is there starts none. A session that predates the question refuses it, which throws its
    /// sentence.
    /// </summary>
    public static SeamPerson[] Who(string path, out Signpost signpost)
    {
        if (Directory.Exists(path)) path = System.IO.Path.Combine(path, Signpost.ProjectSource);
        if (!Signpost.Find(path, out signpost)) return null;
        using SeamClient client = SeamClient.Connect(signpost);
        return client.Who();
    }

    /// <summary>
    /// A source's bytes as a verb reads them: the open session's while a live signpost is beside the
    /// file, else the file's. A live signpost whose session cannot be reached, or refuses the ask,
    /// throws an IOException, since the file may be behind what the session shows.
    /// </summary>
    public static byte[] BytesOf(string path)
    {
        SeamEdit seam;
        try
        {
            if (!Open(path, out seam)) return File.ReadAllBytes(path);
        }
        catch (SeamRefusal refusal)
        {
            throw new IOException("the session holding " + path + " refused to read it: " + refusal.Message);
        }
        using (seam) return seam.Bytes;
    }

    /// <summary>A source as a verb reads it, as <see cref="BytesOf"/> says.</summary>
    public static SourceFile ReadOf(string path)
    {
        if (!Signpost.Find(path, out _)) return SourceRead.FromFile(path);
        return SourceRead.FromBytes(BytesOf(path));
    }

    /// <summary>
    /// Sends what the verb made of the source as one write, under the writer's name, and answers
    /// what the session did with it. An edit that changes nothing sends nothing and answers that it
    /// applied at the revision it was read at.
    /// </summary>
    public SeamAnswer Send(in SourceFile edited, string writer, SeamWriter kind, out int operations)
    {
        SourceFile sent = Read();
        try
        {
            SeamEntry entry = Entry(in sent, in edited, out operations);
            if (operations == 0) return new SeamAnswer(SeamOutcome.Applied, Revision, 0, null);
            AgentIdentity agent = Acting.Value == null ? AgentIdentity.Current() : null;
            var who = Acting.Value ?? (agent == null ? (writer, kind) : (agent.Name, SeamWriter.Agent));
            SeamAnswer answer = client.Write(Revision, who.Name, who.Kind, in entry, Saying.Value, Branch);
            // An agent's write seats it, and then it says who it is, so its bubble shows its model and goal.
            if (who.Kind == SeamWriter.Agent) Told(client, who.Name, AgentAct.Names, null);
            return answer;
        }
        finally
        {
            SourceFile.Close(ref sent);
        }
    }

    /// <summary>
    /// What a write carries: the operations that turn the source the session sent into the one the
    /// verb left, as a journal section's contents numbered by the session's kinds and relations. A
    /// kind or a relation they name that the session's source does not hold takes the next number
    /// after the session's own, in the order the operations first name them, and travels beside the
    /// journal with its schema. The names and schemas are laid out as format major 5 lays them out,
    /// a label for each name and an empty relation list for each schema, which is how a live
    /// project reads them.
    /// </summary>
    public static SeamEntry Entry(in SourceFile sent, in SourceFile edited, out int operations)
    {
        Operation[] ops = null;
        operations = StructuralDiff.Between(in sent.Src, in edited.Src, in edited.Table, ref ops);
        int[] kindSlot = Slots(edited.KindSlot, edited.Table.KindCount, out int kinds);
        int[] relationSlot = Slots(edited.RelationSlot, edited.Table.RelationCount, out int relations);
        var newKinds = new List<int>();
        var newRelations = new List<int>();
        for (int i = 0; i < operations; i++)
        {
            if (JournalCodec.NamesKind(ops[i].Kind) && kindSlot[ops[i].NodeKind.Value] < 0)
            {
                KindId kind = ops[i].NodeKind;
                kindSlot[kind.Value] = kinds + newKinds.Count;
                newKinds.Add(kind.Value);
            }
            if (JournalCodec.NamesRelation(ops[i].Kind)) Number(ops[i].Relation.Value, relationSlot, relations, newRelations);
        }

        using var bytes = new MemoryStream();
        ByteWriter w = ByteWriter.Over(bytes);
        JournalCodec.Write(ref w, ops, operations, kindSlot, relationSlot);
        w.Flush();
        if (newKinds.Count == 0 && newRelations.Count == 0)
            return new SeamEntry(bytes.ToArray(), kinds, relations, Array.Empty<byte>(), Array.Empty<byte>(), Array.Empty<byte>());

        var kindNames = new QualifiedName[newKinds.Count];
        for (int i = 0; i < kindNames.Length; i++) kindNames[i] = KindTable.NameOf(in edited.Table, new KindId(newKinds[i]));
        var relationNames = new QualifiedName[newRelations.Count];
        for (int i = 0; i < relationNames.Length; i++) relationNames[i] = KindTable.RelationNameOf(in edited.Table, new RelationId(newRelations[i]));
        byte[] schemas = SchemaSection.Write(in edited.Table, newKinds.ToArray(), newRelations.ToArray(), kinds, relations, listsRelations: true);
        return new SeamEntry(bytes.ToArray(), kinds, relations, SourceWrite.WriteNames(kindNames, WireMajor), SourceWrite.WriteNames(relationNames, WireMajor), schemas);
    }

    // A file's slots by handle, as long as the table, with how many the file numbers.
    static int[] Slots(int[] read, int count, out int numbered)
    {
        var slots = new int[Math.Max(count, read?.Length ?? 0)];
        Array.Fill(slots, -1);
        numbered = 0;
        for (int i = 0; i < (read?.Length ?? 0); i++)
        {
            slots[i] = read[i];
            if (read[i] >= numbered) numbered = read[i] + 1;
        }
        return slots;
    }

    static void Number(int relation, int[] slots, int numbered, List<int> added)
    {
        if (slots[relation] >= 0) return;
        slots[relation] = numbered + added.Count;
        added.Add(relation);
    }

    /// <summary>
    /// How a session reads a write's journal: its own kinds and relations by the numbers its source
    /// gives them, then the write's extras, which this declares in the source's table with their
    /// schemas and numbers on in its slots. False, with nothing declared, when the extras start
    /// anywhere but at the source's own counts, since then the session's kinds changed after the
    /// tool read them and the tool reads the state again.
    /// </summary>
    public static bool Numbering(ref SourceFile file, in SeamEntry entry, out KindId[] kinds, out RelationId[] relations)
    {
        int[] kindSlot = Slots(file.KindSlot, file.Table.KindCount, out int kindCount);
        int[] relationSlot = Slots(file.RelationSlot, file.Table.RelationCount, out int relationCount);
        kinds = null;
        relations = null;
        if (entry.FirstKind != kindCount || entry.FirstRelation != relationCount) return false;

        QualifiedName[] kindNames = Names(entry.KindNames);
        QualifiedName[] relationNames = Names(entry.RelationNames);
        kinds = new KindId[kindCount + kindNames.Length];
        relations = new RelationId[relationCount + relationNames.Length];
        for (int i = 0; i < kindSlot.Length; i++) if (kindSlot[i] >= 0) kinds[kindSlot[i]] = new KindId(i);
        for (int i = 0; i < relationSlot.Length; i++) if (relationSlot[i] >= 0) relations[relationSlot[i]] = new RelationId(i);
        for (int i = 0; i < kindNames.Length; i++) kinds[kindCount + i] = KindTable.Intern(ref file.Table, kindNames[i]);
        for (int i = 0; i < relationNames.Length; i++) relations[relationCount + i] = KindTable.InternRelation(ref file.Table, relationNames[i]);
        if (entry.Schemas.Length > 0) SchemaSection.Read(ByteReader.Over(entry.Schemas), ref file.Table, kinds, relations, listsRelations: true);

        // The source numbers them from now on, so the next write's extras start after them.
        kindSlot = Slots(kindSlot, file.Table.KindCount, out _);
        relationSlot = Slots(relationSlot, file.Table.RelationCount, out _);
        for (int i = 0; i < kindNames.Length; i++) kindSlot[kinds[kindCount + i].Value] = kindCount + i;
        for (int i = 0; i < relationNames.Length; i++) relationSlot[relations[relationCount + i].Value] = relationCount + i;
        file.KindSlot = kindSlot;
        file.RelationSlot = relationSlot;
        return true;
    }

    static QualifiedName[] Names(byte[] section) =>
        section.Length == 0 ? Array.Empty<QualifiedName>() : SourceRead.ReadNames(ByteReader.Over(section), WireMajor);

    /// <summary>
    /// The format major whose layout the live-project wire gives names and schemas: a live project
    /// names a kind by its library and label, and reads a schema with a relation list.
    /// </summary>
    const ushort WireMajor = 5;

    /// <summary>What a verb says of an answer, in one line.</summary>
    public static string Said(SeamAnswer answer) => Said(answer, null);

    /// <summary>What a verb says of an answer to a write into a branch, or the live state when the
    /// branch is null, in one line.</summary>
    public static string Said(SeamAnswer answer, string branch) => answer.Outcome switch
    {
        SeamOutcome.Applied when branch != null => "applied to the branch " + branch + " at its revision " + answer.Revision
            + "; it lands as one action with `superscript branch <file> land " + (branch.Contains(' ') ? "\"" + branch + "\"" : branch) + "`",
        SeamOutcome.Applied => "applied to the open session at revision " + answer.Revision + ", which writes the file when it saves",
        SeamOutcome.Held => "held by the open session as proposal " + answer.Proposal + To(answer) + ": " + answer.Sentence,
        SeamOutcome.Commented => "became a comment" + (answer.Part >= 0 ? " on n" + answer.Part : "") + ", node n" + answer.Proposal + To(answer) + ": " + answer.Sentence,
        _ => "refused by the open session: " + answer.Sentence,
    };

    // Who a proposal or a comment goes to, as a verb says it, or nothing when the session names nobody.
    static string To(SeamAnswer answer)
    {
        if (string.IsNullOrWhiteSpace(answer.To)) return "";
        string[] names = answer.To.Replace("\r", "").Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        if (names.Length == 0) return "";
        string all = names.Length == 1 ? names[0] : string.Join(", ", names, 0, names.Length - 1) + " and " + names[^1];
        return ", sent to " + all;
    }

    /// <summary>
    /// Who writes in place of the verb's own name while a scope is open: the MCP server opens one
    /// with its client's name for each tool call, so an agent's write arrives as the agent's.
    /// </summary>
    public static IDisposable As(string name, SeamWriter kind)
    {
        var before = Acting.Value;
        Acting.Value = (name, kind);
        return new Restore(before);
    }

    // It flows with the call into a thread the call starts, as the command line runs each verb on one.
    static readonly System.Threading.AsyncLocal<(string Name, SeamWriter Kind)?> Acting = new();

    /// <summary>
    /// The line a write carries saying why, while a scope is open: a live project keeps it with the
    /// change in its history (Quire docs/history-model.md, "Every change says why"). A verb opens one
    /// for its `--why`, and an agent gives one with each write.
    /// </summary>
    public static IDisposable Says(string why)
    {
        string before = Saying.Value;
        Saying.Value = why;
        return new Unsay(before);
    }

    static readonly System.Threading.AsyncLocal<string> Saying = new();

    sealed class Unsay : IDisposable
    {
        readonly string before;
        public Unsay(string before) => this.before = before;
        public void Dispose() => Saying.Value = before;
    }

    /// <summary>
    /// The branch a verb reads and writes while a scope is open: a name, or the empty string for the
    /// live state. A verb opens one for its `--branch` or `--live`, and an MCP tool call for its
    /// `branch` or `live`.
    /// </summary>
    public static IDisposable In(string branch)
    {
        string before = Branching.Value;
        Branching.Value = branch;
        return new Unbranch(before);
    }

    static readonly System.Threading.AsyncLocal<string> Branching = new();

    sealed class Unbranch : IDisposable
    {
        readonly string before;
        public Unbranch(string before) => this.before = before;
        public void Dispose() => Branching.Value = before;
    }

    /// <summary>
    /// The branch a reader works in, or null for the live state (Quire docs/live-project.md,
    /// decision 2): the one a scope or the variable names, the empty string or `live` naming the
    /// live state. Everyone else works live, people, tools and agents alike, so an agent's write
    /// shows in the editors open on its part as it lands.
    /// </summary>
    public static string BranchOf((string Name, SeamWriter Kind) reader)
    {
        string named = Branching.Value ?? Environment.GetEnvironmentVariable(BranchVariable);
        if (named != null) return named.Length == 0 || named == "live" ? null : named;
        return null;
    }

    /// <summary>The branch the reader of this process works in, as <see cref="BranchOf"/> says.</summary>
    public static string CurrentBranch() => BranchOf(Reader());

    /// <summary>Who acts through the seam now, as a read or a write names it.</summary>
    public static (string Name, SeamWriter Kind) Actor() => Reader();

    /// <summary>
    /// The variable naming the branch a process works in, the task's branch an agent's shell sets
    /// once, or `live` for the live state; a verb's `--branch` and `--live` win over it.
    /// </summary>
    public const string BranchVariable = "SUPERSOURCE_BRANCH";

    /// <summary>
    /// Who reads through the seam: the agent an MCP server acts for, or the agent the process acts
    /// for (<see cref="AgentIdentity.Current"/>), and otherwise a tool that is no participant, which
    /// a live project gives its last good state.
    /// </summary>
    static (string Name, SeamWriter Kind) Reader()
    {
        if (Acting.Value is { } acting) return acting;
        AgentIdentity agent = AgentIdentity.Current();
        return agent == null ? ("a tool", SeamWriter.Tool) : (agent.Name, SeamWriter.Agent);
    }

    /// <summary>
    /// The agent this process reads and writes as, with its identity, or null for a tool. An MCP
    /// server's scope names it; its key, family, model and goal come from the process's own identity.
    /// </summary>
    public static AgentIdentity Agent()
    {
        var reader = Reader();
        if (reader.Kind != SeamWriter.Agent) return null;
        AgentIdentity who = AgentIdentity.Current() ?? new AgentIdentity("", AgentIdentity.FamilyOf(reader.Name) ?? "", "", reader.Name, "");
        return who.Name == reader.Name ? who : who with { Name = reader.Name };
    }

    /// <summary>
    /// Tells the live project holding a source that the agent this process acts for read it: the
    /// nodes given, or the whole source when none are, which the project shows as where the agent
    /// is (Quire docs/proposals/615). A tool tells nothing. A project that cannot be reached or does
    /// not take it is passed over, so a read never fails for it. Where no session holds the source,
    /// the project's starts in the background (<see cref="Starting"/>), and the read is told to it
    /// from the agent's next call on (Quire docs/proposals/601, "No session running").
    /// </summary>
    public static void Saw(string path, IReadOnlyList<long> parts = null)
    {
        if (Reader().Kind != SeamWriter.Agent) return;
        try
        {
            // An agent that finds no session starts the project's, which is there for its next call.
            if (!Signpost.Find(path, out Signpost signpost))
            {
                Started(path, wait: false);
                return;
            }
            using SeamClient client = SeamClient.Connect(signpost);
            Told(client, Reader().Name, AgentAct.Read, parts == null ? null : new List<long>(parts).ToArray());
        }
        catch (IOException) { }
        catch (System.Net.Sockets.SocketException) { }
    }

    /// <summary>
    /// Tells the live project the folder is in who an agent is, as `superscript agent` does once it
    /// keeps the identity. Answers what the project said, or null when no live project holds the
    /// folder; a project that refuses it throws its sentence.
    /// </summary>
    public static string Introduce(string folder, AgentIdentity who)
    {
        if (who == null) return null;
        string project = System.IO.Path.Combine(folder, Signpost.ProjectSource);
        if (!Signpost.Find(project, out Signpost signpost))
        {
            Started(project, wait: false);
            return null;
        }
        if (signpost.Source == null) return null;
        using SeamClient client = SeamClient.Connect(signpost);
        var (_, words) = client.Agent(who.Name, SeamWriter.Agent, who, AgentAct.Names);
        return words;
    }

    // Says who the agent is, and what it read, on a connection, passing over a project that does not
    // take it, such as one that predates the frame.
    static void Told(SeamClient client, string name, AgentAct act, long[] parts)
    {
        AgentIdentity who = Agent();
        if (who == null) return;
        if (who.Name != name) who = who with { Name = name };
        try
        {
            client.Agent(name, SeamWriter.Agent, who, act, parts);
        }
        catch (SeamRefusal) { }
        catch (IOException) { }
    }

    /// <summary>
    /// The variable an MCP server sets, to its client's name, for a process it runs a tool call
    /// in, so a write that process sends goes under the agent's name as one sent in the server would.
    /// </summary>
    public const string AgentVariable = "SUPERSOURCE_AGENT";

    sealed class Restore : IDisposable
    {
        readonly (string, SeamWriter)? before;
        public Restore((string, SeamWriter)? before) => this.before = before;
        public void Dispose() => Acting.Value = before;
    }

    public void Dispose() => client.Dispose();
}
