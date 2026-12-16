using System;
using System.Buffers.Binary;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;

namespace Supersource.Seam;

/// <summary>What the session did with an outside tool's write.</summary>
public enum SeamOutcome
{
    /// <summary>The operations applied, at <see cref="SeamAnswer.Revision"/>.</summary>
    Applied,
    /// <summary>They are held as proposal <see cref="SeamAnswer.Proposal"/>, sent to <see cref="SeamAnswer.To"/>, for the reason the sentence gives.</summary>
    Held,
    /// <summary>They were refused, for the reason the sentence gives.</summary>
    Refused,
    /// <summary>
    /// They became a comment, node <see cref="SeamAnswer.Proposal"/>, on the part
    /// <see cref="SeamAnswer.Part"/>, addressed to <see cref="SeamAnswer.To"/>, since the writer's roles
    /// let them comment there and no more (Quire docs/proposals/601, "Roles").
    /// </summary>
    Commented,
}

/// <summary>
/// The source as the session holds it: its revision, and the source as v5 bytes, or no bytes when
/// a live project says the file on disk holds that revision. Then the tool's new nodes take ids
/// from IdsFrom (-1 when the file's own next id serves), and the session's kinds and relations, in
/// the order its journals number them, are KindNames and RelationNames section bodies, both empty
/// when no session holds the source. Path names the file to read instead of the source's own, inside
/// the project's folder with `/` between its parts, when the reader is given the project's last good
/// state (Quire docs/live-project.md, phase 2); null for the source's own file.
/// </summary>
public readonly record struct SeamState(long Revision, byte[] Source, long IdsFrom, byte[] KindNames, byte[] RelationNames, string Path = null);

/// <summary>
/// The session's answer to a write through the seam: what the edit became, at which revision it
/// landed, the proposal or comment it became, the sentence saying why, who a proposal or a comment
/// goes to as names a line each (empty when the session names nobody), and the part it is about, or
/// -1 (Quire docs/proposals/601, "Roles", what an edit becomes).
/// </summary>
public readonly record struct SeamAnswer(SeamOutcome Outcome, long Revision, long Proposal, string Sentence, string To = "", long Part = -1);

/// <summary>What someone in a session is, numbered as the session's wire numbers its participants.</summary>
public enum SeamKind : long
{
    /// <summary>A person at a Studio.</summary>
    Person = 0,
    /// <summary>A model, through the command line, the MCP tools or a Studio of its own.</summary>
    Agent = 1,
    /// <summary>A program such as the command line, or the files a session saves.</summary>
    Tool = 2,
}

/// <summary>
/// One editor someone has open, as their Studio tells the session (Quire docs/proposals/601,
/// "Presence in every editor"): its kind (1 Text, 2 Browser, 3 3D, 0 any other), whether it is the
/// one in front of them, the source or folder it shows inside the project's folder, and its spots,
/// the editor's own presence as it writes it.
/// </summary>
public readonly record struct SeamEditor(long Kind, bool Front, string Shows, byte[] Spots);

/// <summary>
/// Someone taking part in a session, as the session tells who takes part (WHO_SAID, Quire
/// docs/proposals/601, "Where everyone is"): their id, kind, name (given by the session when
/// <see cref="Given"/>), an agent's family, model and goal, the part in front of them, the part an
/// agent last read and the part they last changed, each as a source, a node, the declaration's name
/// and how many milliseconds ago (-1 for never), how long ago they were last heard from, their look
/// (colour and shape, each a palette index from 1 and a shape from 0, then the ring's colour and
/// shape, and the number of their picture), their role's badge by name in Studio's table and its colour as 0xRRGGBBAA (empty and 0
/// for none, 0 alone for the window's accent; 601, "Each person looks unlike any other"), and every
/// editor they have open. Last, the display name they show under, empty where it is <paramref name="Name"/>.
/// </summary>
public sealed record SeamPerson(
    long Id, SeamKind Kind, bool Given, string Name, string Family, string Model, string Goal,
    string Here, long HerePart, string HereLabel, long HereAgo,
    string Read, long ReadPart, string ReadLabel, long ReadAgo,
    string Changed, long ChangedPart, string ChangedLabel, long ChangedAgo,
    long HeardAgo, long Colour, long Shape, long RingColour, long Ring, long Picture, string Badge, long BadgeColour,
    SeamEditor[] Editors, string Display);

/// <summary>
/// The operations a write carries, as the session reads them: the journal entry, numbered by the
/// session's kinds and relations, and those it names that the session's source does not hold. They
/// take the numbers from <see cref="FirstKind"/> and <see cref="FirstRelation"/> on, the session's
/// own counts when the tool read it, and their names and schemas are a v5 file's KindNames,
/// RelationNames and Schemas sections holding only them, each empty when there are none.
/// </summary>
public readonly record struct SeamEntry(byte[] Journal, long FirstKind, long FirstRelation, byte[] KindNames, byte[] RelationNames, byte[] Schemas);

/// <summary>Who writes through the seam, numbered as the session's wire numbers its participants.</summary>
public enum SeamWriter : long
{
    /// <summary>A model writing through the MCP tools, whose write is held until the session's person lets it write.</summary>
    Agent = 1,
    /// <summary>A program such as the command line.</summary>
    Tool = 2,
}

/// <summary>What a tool does to a branch of a live project's source, numbered as the project's wire numbers it.</summary>
public enum BranchAct : long
{
    /// <summary>Its parts merge into the live state as one action, and the branch is gone.</summary>
    Land = 0,
    /// <summary>The branch is gone, its work kept in history.</summary>
    Drop = 1,
    /// <summary>Every branch of the source, a line each.</summary>
    List = 2,
    /// <summary>A conflict over a part settled by keeping the branch's version, which lands over the live one.</summary>
    Mine = 3,
    /// <summary>A conflict over a part settled by taking the live version in place of the branch's.</summary>
    Theirs = 4,
}

/// <summary>What a tool does to a lock over a part, numbered as the project's wire numbers it.</summary>
public enum LockAct : long
{
    /// <summary>Takes a lock, or renews one's own.</summary>
    Take = 0,
    /// <summary>Lets go of one's own lock.</summary>
    Release = 1,
    /// <summary>Breaks whoever's lock, which everyone sees.</summary>
    Break = 2,
}

/// <summary>What an agent tells a live project of itself, numbered as the project's wire numbers it (Quire docs/proposals/615).</summary>
public enum AgentAct : long
{
    /// <summary>Who it is, and nothing it did.</summary>
    Names = 0,
    /// <summary>That it read parts of a source, or the whole source when it names no part.</summary>
    Read = 1,
}

/// <summary>The session refused a tool's ask, in a sentence a person or a model can act on.</summary>
public sealed class SeamRefusal : Exception
{
    public SeamRefusal(string sentence) : base(sentence) { }
}

/// <summary>
/// An outside tool's connection to the session that holds a source (Quire docs/sessions.md,
/// "Outside tools write through the session"). `State` reads the source as it stands, and `Write`
/// sends the tool's operations as one journal entry. The connection never joins the session: the
/// session joins a writer as a participant under its name the first time it writes.
///
/// Every message is one frame: four little-endian bytes giving the length of what follows, a byte
/// naming its kind, then its fields, a word as eight little-endian bytes and a byte string as its
/// four-byte length and its bytes. The engine's sockets carry each send as one message with a
/// four-byte little-endian length of its own before it, so a frame goes out inside one such message,
/// and the session's answers are read out of the messages that arrive, a frame split across two of
/// them read whole.
/// </summary>
public sealed class SeamClient : IDisposable
{
    // The frame kinds, as the session numbers them. A live project's ask and write name their
    // source (StateAskIn, ApplyIn), and it answers an ask with StateFile: read the file, which holds
    // the session's revision, and take new ids from a block.
    const byte StateAsk = 1, StateFrame = 2, Apply = 3, Applied = 4, Held = 5, Refused = 6;
    const byte StateAskIn = 37, ApplyIn = 38, StateFile = 39;
    // A piece of a state too large for one message, before the state that then carries no source.
    const byte StatePart = 58;
    // A tool's act on a branch of a source, and the project's answer to it (Quire
    // docs/live-project.md, phase 6). A live project's ask and write name a branch after their
    // other fields when they read or write one.
    const byte BranchIn = 40, BranchSaid = 41;
    // A tool's act on a lock over a part, answered as an act on a branch is (phase 7).
    const byte LockIn = 42;
    // An agent naming itself, or saying what it read, answered as an act on a branch is (Quire
    // docs/proposals/615).
    const byte AgentIn = 43;
    // Where someone is, and the session's answer of who takes part (Quire docs/proposals/601,
    // "Where everyone is").
    const byte WhoIn = 45, WhoSaid = 46;
    const int Header = 5;
    const int FrameLimit = 64 << 20;

    readonly TcpClient tcp;
    readonly NetworkStream stream;
    readonly Signpost signpost;

    SeamClient(TcpClient tcp, Signpost signpost)
    {
        this.tcp = tcp;
        this.signpost = signpost;
        stream = tcp.GetStream();
    }

    /// <summary>
    /// A live project's server may wait for a source to load or to save before it answers, so a
    /// tool waits this long for each step of it.
    /// </summary>
    public const int ProjectTimeoutMs = 120000;

    /// <summary>A connection to the server a signpost names, on loopback. Waits as long as the timeout
    /// for each step, or as long as a live project may take.</summary>
    public static SeamClient Connect(Signpost signpost, int timeoutMs = 10000)
    {
        int stepMs = signpost.Source != null ? Math.Max(timeoutMs, ProjectTimeoutMs) : timeoutMs;
        var tcp = new TcpClient(AddressFamily.InterNetwork) { ReceiveTimeout = stepMs, SendTimeout = stepMs, NoDelay = true };
        try
        {
            if (!tcp.ConnectAsync(IPAddress.Loopback, signpost.Port).Wait(timeoutMs))
                throw new IOException("the session holding the source did not answer on port " + signpost.Port);
        }
        catch (AggregateException error) when (error.InnerException is SocketException socket)
        {
            tcp.Dispose();
            throw new IOException("the session holding the source cannot be reached on port " + signpost.Port + ": " + socket.Message.TrimEnd('.'));
        }
        return new SeamClient(tcp, signpost);
    }

    /// <summary>The source as it stands: the session's revision, and the source as v5 bytes whose
    /// next id starts a block of ids kept for this tool. A live project answers with no bytes
    /// instead when the file holds the session's revision, and gives the start of the tool's block
    /// of ids, or -1 when no session holds the source and the file's own next id serves.</summary>
    public SeamState State() => State("a tool", SeamWriter.Tool);

    /// <summary>The source as it stands, as <see cref="State()"/> says, read by the participant
    /// named reader: a live project gives a reader whose own work it holds back the live state, and
    /// every other reader the last good state.</summary>
    public SeamState State(string reader, SeamWriter readerKind) => State(reader, readerKind, null);

    /// <summary>The source as <see cref="State(string, SeamWriter)"/> says, or, with a branch
    /// named, the branch's state: a live project answers with the branch's file at its revision,
    /// or with the last good state at revision 0 for a branch its first write will make.</summary>
    public SeamState State(string reader, SeamWriter readerKind, string branch)
    {
        var w = new Frame(signpost.Source == null ? StateAsk : StateAskIn);
        w.Bytes(signpost.Key);
        if (signpost.Source != null)
        {
            w.Bytes(Encoding.UTF8.GetBytes(signpost.Source));
            w.Bytes(Encoding.UTF8.GetBytes(reader ?? ""));
            w.Word((long)readerKind);
            if (!string.IsNullOrEmpty(branch)) w.Bytes(Encoding.UTF8.GetBytes(branch));
        }
        Send(w.Finish());
        byte[] frame = Receive();
        // A source larger than one message comes as pieces in order before the state, which then
        // carries none, as a welcome does (Quire docs/proposals/601, "Durability").
        byte[] joined = null;
        long have = 0;
        while (frame[4] == StatePart)
        {
            var piece = new Fields(frame);
            long total = piece.Word();
            long at = piece.Word();
            byte[] bytes = piece.Bytes();
            piece.Whole();
            if (joined == null)
            {
                if (at != 0 || total <= 0 || total > int.MaxValue) throw new IOException("the session's state began with a piece that does not start it");
                joined = new byte[total];
            }
            if (at != have || total != joined.Length || at + bytes.Length > joined.Length) throw new IOException("the session's state arrived in pieces that do not follow each other");
            Buffer.BlockCopy(bytes, 0, joined, (int)at, bytes.Length);
            have += bytes.Length;
            frame = Receive();
        }
        var r = new Fields(frame);
        if (frame[4] == Refused) throw new SeamRefusal(r.Text());
        if (frame[4] == StateFile)
        {
            long at = r.Word();
            long from = r.Word();
            byte[] kinds = r.Bytes();
            byte[] relations = r.Bytes();
            byte[] path = r.Bytes();
            r.Whole();
            return new SeamState(at, null, from, kinds, relations, path.Length == 0 ? null : Encoding.UTF8.GetString(path));
        }
        if (frame[4] != StateFrame) throw new IOException("the session answered an ask for its source with a frame of kind " + frame[4]);
        long revision = r.Word();
        byte[] source = r.Bytes();
        r.Whole();
        if (source.Length == 0 && joined != null)
        {
            if (have != joined.Length) throw new IOException("the session's state ended before all its pieces arrived");
            source = joined;
        }
        return new SeamState(revision, source, -1, Array.Empty<byte>(), Array.Empty<byte>());
    }

    /// <summary>
    /// Sends operations, encoded as one journal entry with the kinds and relations it names beyond
    /// the session's own, as a write of the revision they were made against, with a line saying why
    /// when there is one, and answers what the session did with them. With a branch named, a live
    /// project applies them to that branch of the writer's, made by its first write, and the
    /// revision is the branch's.
    /// </summary>
    public SeamAnswer Write(long revision, string writer, SeamWriter kind, in SeamEntry entry, string why = null, string branch = null)
    {
        var w = new Frame(signpost.Source == null ? Apply : ApplyIn);
        w.Bytes(signpost.Key);
        if (signpost.Source != null) w.Bytes(Encoding.UTF8.GetBytes(signpost.Source));
        w.Word(revision);
        w.Bytes(Encoding.UTF8.GetBytes(writer));
        w.Word((long)kind);
        w.Bytes(entry.Journal);
        w.Word(entry.FirstKind);
        w.Word(entry.FirstRelation);
        w.Bytes(entry.KindNames);
        w.Bytes(entry.RelationNames);
        w.Bytes(entry.Schemas);
        w.Bytes(Encoding.UTF8.GetBytes(why ?? ""));
        if (signpost.Source != null && !string.IsNullOrEmpty(branch)) w.Bytes(Encoding.UTF8.GetBytes(branch));
        Send(w.Finish());
        while (true)
        {
            byte[] frame = Receive();
            var r = new Fields(frame);
            switch (frame[4])
            {
                case Applied: { long at = r.Word(); r.Whole(); return new SeamAnswer(SeamOutcome.Applied, at, 0, null); }
                case Held: return HeldAnswer(ref r);
                case Refused: { string sentence = r.Text(); r.Whole(); return new SeamAnswer(SeamOutcome.Refused, 0, 0, sentence); }
            }
            // A frame meant for everyone joined, such as the writer's arrival, is not this tool's answer.
        }
    }

    /// <summary>
    /// A write held: its proposal and the sentence saying why, then, from a session that says what
    /// an edit became by its writer's roles, whether it became a proposal (1) or a comment (2), who
    /// it goes to, a name a line, and the part it is about. A session that sends only the first two
    /// fields held a proposal to nobody it names.
    /// </summary>
    static SeamAnswer HeldAnswer(ref Fields r)
    {
        long proposal = r.Word();
        string sentence = r.Text();
        if (r.AtEnd) return new SeamAnswer(SeamOutcome.Held, 0, proposal, sentence);
        long became = r.Word();
        string to = r.Text();
        long part = r.Word();
        r.Whole();
        return new SeamAnswer(became == 2 ? SeamOutcome.Commented : SeamOutcome.Held, 0, proposal, sentence, to, part);
    }

    /// <summary>
    /// Who takes part in the session the signpost names, and where each one is (Quire
    /// docs/proposals/601, "Where everyone is"): the session's answer to a word of where someone is
    /// (WHO_IN) that names nobody, so it places nobody and answers everyone. A session that predates
    /// the frame refuses it, which throws its sentence.
    /// </summary>
    public SeamPerson[] Who()
    {
        var w = new Frame(WhoIn);
        w.Bytes(signpost.Key);
        w.Bytes(Array.Empty<byte>());
        w.Bytes(Array.Empty<byte>());
        w.Word(-1);
        w.Bytes(Array.Empty<byte>());
        Send(w.Finish());
        while (true)
        {
            byte[] frame = Receive();
            var r = new Fields(frame);
            if (frame[4] == Refused) throw new SeamRefusal(r.Text());
            if (frame[4] != WhoSaid) continue;
            r.Word();
            long count = r.Word();
            byte[] people = r.Bytes();
            r.Whole();
            return People(people, count);
        }
    }

    // Everyone WHO_SAID carries, as the session wrote them one after another.
    static SeamPerson[] People(byte[] bytes, long count)
    {
        var people = new System.Collections.Generic.List<SeamPerson>();
        var r = new Fields(bytes, 0);
        for (long i = 0; i < count && !r.AtEnd; i++)
        {
            long id = r.Word(), kind = r.Word(), given = r.Word();
            string name = r.Text(), family = r.Text(), model = r.Text(), goal = r.Text();
            string here = r.Text(); long herePart = r.Word(); string hereLabel = r.Text(); long hereAgo = r.Word();
            string read = r.Text(); long readPart = r.Word(); string readLabel = r.Text(); long readAgo = r.Word();
            string changed = r.Text(); long changedPart = r.Word(); string changedLabel = r.Text(); long changedAgo = r.Word();
            long heardAgo = r.Word(), colour = r.Word(), shape = r.Word(), ringColour = r.Word(), ring = r.Word(), picture = r.Word();
            string badge = r.Text(); long badgeColour = r.Word();
            byte[] presence = r.Bytes();
            string display = r.Text();
            people.Add(new SeamPerson(id, (SeamKind)kind, given != 0, name, family, model, goal,
                here, herePart, hereLabel, hereAgo, read, readPart, readLabel, readAgo,
                changed, changedPart, changedLabel, changedAgo, heardAgo, colour, shape, ringColour, ring, picture,
                badge, badgeColour, Editors(presence), display));
        }
        return people.ToArray();
    }

    // A person's presence: how many editors, then each editor's kind, whether it is in front, what it
    // shows and its spots.
    static SeamEditor[] Editors(byte[] presence)
    {
        if (presence.Length < 8) return Array.Empty<SeamEditor>();
        var r = new Fields(presence, 0);
        long count = r.Word();
        var editors = new System.Collections.Generic.List<SeamEditor>();
        for (long i = 0; i < count && !r.AtEnd; i++)
        {
            long kind = r.Word(), front = r.Word();
            string shows = r.Text();
            byte[] spots = r.Bytes();
            editors.Add(new SeamEditor(kind, front != 0, shows, spots));
        }
        return editors.ToArray();
    }

    /// <summary>
    /// An act on a branch of the live project's source, as the participant named actor: landing it,
    /// dropping it, listing every branch of the source (no branch named), or settling a conflict over
    /// the part named by keeping the branch's version or taking the live one. Answers whether the
    /// project did it, and what it said, a line a branch for a list.
    /// </summary>
    public (bool Done, string Words) Branch(string actor, SeamWriter actorKind, string name, BranchAct act, string part = null)
    {
        if (signpost.Source == null) throw new SeamRefusal("only a live project keeps branches, and the session holding this source is not one");
        var w = new Frame(BranchIn);
        w.Bytes(signpost.Key);
        w.Bytes(Encoding.UTF8.GetBytes(signpost.Source));
        w.Bytes(Encoding.UTF8.GetBytes(actor ?? ""));
        w.Word((long)actorKind);
        w.Bytes(Encoding.UTF8.GetBytes(name ?? ""));
        w.Word((long)act);
        w.Bytes(Encoding.UTF8.GetBytes(part ?? ""));
        Send(w.Finish());
        return Said();
    }

    /// <summary>
    /// An act on a lock over a part of the live project's source, as the participant named actor:
    /// taking one for lastsMs milliseconds, or renewing one's own, which holds anyone else's change
    /// to the part for the holder; letting go of one's own; or breaking whoever's, which everyone
    /// sees. The part is a declaration's name or a node as `n123`. Answers whether the project did
    /// it, and what it said.
    /// </summary>
    public (bool Done, string Words) Lock(string actor, SeamWriter actorKind, string part, LockAct act, long lastsMs)
    {
        if (signpost.Source == null) throw new SeamRefusal("only a live project keeps locks taken from outside, and the session holding this source is not one");
        var w = new Frame(LockIn);
        w.Bytes(signpost.Key);
        w.Bytes(Encoding.UTF8.GetBytes(signpost.Source));
        w.Bytes(Encoding.UTF8.GetBytes(actor ?? ""));
        w.Word((long)actorKind);
        w.Bytes(Encoding.UTF8.GetBytes(part ?? ""));
        w.Word((long)act);
        w.Word(lastsMs);
        Send(w.Finish());
        return Said();
    }

    /// <summary>
    /// Tells the session who the agent named name is: its key, family, model and goal, which the
    /// session keeps on its participant, seating it the first time it hears from it. With
    /// <see cref="AgentAct.Read"/> it also says the agent read the source the signpost names, the nodes
    /// given or the whole source when none are, which the session shows as where the agent is. A
    /// project of one file is named by its file, which the session reads as its one source. A
    /// session that does not keep who is at work, such as a server of one source, refuses it, which
    /// throws its sentence. Answers whether the session took it, and what it said.
    /// </summary>
    public (bool Done, string Words) Agent(string name, SeamWriter kind, AgentIdentity who, AgentAct act, long[] parts = null)
    {
        var w = new Frame(AgentIn);
        w.Bytes(signpost.Key);
        w.Bytes(Encoding.UTF8.GetBytes(act == AgentAct.Read ? signpost.Source ?? signpost.FileName ?? "" : ""));
        w.Bytes(Encoding.UTF8.GetBytes(name ?? ""));
        w.Word((long)kind);
        w.Bytes(Encoding.UTF8.GetBytes(who?.Key ?? ""));
        w.Bytes(Encoding.UTF8.GetBytes(who?.Family ?? ""));
        w.Bytes(Encoding.UTF8.GetBytes(who?.Model ?? ""));
        w.Bytes(Encoding.UTF8.GetBytes(who?.Goal ?? ""));
        w.Word((long)act);
        var words = new byte[8 * (parts?.Length ?? 0)];
        for (int i = 0; i < (parts?.Length ?? 0); i++) BinaryPrimitives.WriteInt64LittleEndian(words.AsSpan(8 * i, 8), parts[i]);
        w.Bytes(words);
        Send(w.Finish());
        return Said();
    }

    // The project's answer to an act on a branch or a lock: whether it was done, and its words.
    (bool Done, string Words) Said()
    {
        while (true)
        {
            byte[] frame = Receive();
            var r = new Fields(frame);
            if (frame[4] == Refused) throw new SeamRefusal(r.Text());
            if (frame[4] != BranchSaid) continue;
            long done = r.Word();
            string words = r.Text();
            r.Whole();
            return (done != 0, words);
        }
    }

    public void Dispose()
    {
        stream.Dispose();
        tcp.Dispose();
    }

    // What the messages that arrived carry and no frame has taken yet.
    readonly MemoryStream arrived = new();

    void Send(byte[] frame)
    {
        Span<byte> length = stackalloc byte[4];
        BinaryPrimitives.WriteInt32LittleEndian(length, frame.Length);
        stream.Write(length);
        stream.Write(frame, 0, frame.Length);
    }

    byte[] Receive()
    {
        while (true)
        {
            byte[] have = arrived.GetBuffer();
            int held = (int)arrived.Length;
            if (held >= 4)
            {
                int n = BinaryPrimitives.ReadInt32LittleEndian(have);
                if (n < 1 || n > FrameLimit) throw new IOException("the session sent a frame of " + n + " bytes, which no frame takes");
                if (held >= n + 4)
                {
                    byte[] frame = have.AsSpan(0, n + 4).ToArray();
                    byte[] rest = have.AsSpan(n + 4, held - n - 4).ToArray();
                    arrived.SetLength(0);
                    arrived.Write(rest);
                    return frame;
                }
            }
            arrived.Write(Message());
        }
    }

    // The next message the socket carries, without its length.
    byte[] Message()
    {
        var length = new byte[4];
        ReadExactly(length, 0, 4);
        int n = BinaryPrimitives.ReadInt32LittleEndian(length);
        if (n < 0 || n > FrameLimit + 4) throw new IOException("the session sent a message of " + n + " bytes, which no frame takes");
        var message = new byte[n];
        ReadExactly(message, 0, n);
        return message;
    }

    void ReadExactly(byte[] into, int at, int count)
    {
        while (count > 0)
        {
            int read = stream.Read(into, at, count);
            if (read == 0) throw new IOException("the session closed the connection before it answered");
            at += read;
            count -= read;
        }
    }

    // A frame being written: its length, filled in last, its kind, then its fields.
    sealed class Frame
    {
        readonly MemoryStream bytes = new();

        public Frame(byte kind)
        {
            bytes.Write(stackalloc byte[4]);
            bytes.WriteByte(kind);
        }

        public void Word(long value)
        {
            Span<byte> word = stackalloc byte[8];
            BinaryPrimitives.WriteInt64LittleEndian(word, value);
            bytes.Write(word);
        }

        public void Bytes(byte[] value)
        {
            Span<byte> length = stackalloc byte[4];
            BinaryPrimitives.WriteInt32LittleEndian(length, value.Length);
            bytes.Write(length);
            bytes.Write(value);
        }

        public byte[] Finish()
        {
            byte[] frame = bytes.ToArray();
            BinaryPrimitives.WriteInt32LittleEndian(frame, frame.Length - 4);
            return frame;
        }
    }

    // A whole frame's fields, past its header.
    struct Fields
    {
        readonly byte[] frame;
        int at;

        public Fields(byte[] frame)
        {
            this.frame = frame;
            at = Header;
            if (frame.Length < Header) throw new IOException("the session sent a frame with no kind");
        }

        // Fields laid out one after another from a place, as a byte string inside a frame holds them.
        public Fields(byte[] bytes, int from)
        {
            frame = bytes;
            at = from;
        }

        /// <summary>Whether every field has been read.</summary>
        public bool AtEnd => at >= frame.Length;

        public long Word()
        {
            Need(8);
            long value = BinaryPrimitives.ReadInt64LittleEndian(frame.AsSpan(at, 8));
            at += 8;
            return value;
        }

        public byte[] Bytes()
        {
            Need(4);
            int n = BinaryPrimitives.ReadInt32LittleEndian(frame.AsSpan(at, 4));
            at += 4;
            if (n < 0) throw new IOException("the session sent a frame cut short");
            Need(n);
            byte[] value = frame.AsSpan(at, n).ToArray();
            at += n;
            return value;
        }

        public string Text() => Encoding.UTF8.GetString(Bytes());

        public void Whole()
        {
            if (at != frame.Length) throw new IOException("the session sent a frame longer than its fields");
        }

        void Need(int n)
        {
            if (n > frame.Length - at) throw new IOException("the session sent a frame cut short");
        }
    }
}
