using System;
using System.Collections.Generic;
using System.Buffers.Binary;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading.Tasks;
using Supersource.Compare;
using Supersource.Format;
using Supersource.Kinds;
using Supersource.Seam;
using Supersource.Timeline;
using Xunit;

namespace Supersource.Format.Tests;

/// <summary>
/// The seam's tool side (Quire docs/sessions.md, "Outside tools write through the session"): a
/// lease beside a file, the frames a tool sends and reads, and a write sent as one journal entry
/// that the session replays onto the source it sent.
/// </summary>
public class Spec_Seam : IDisposable
{
    static readonly SourceId Library = SourceId.Mint();
    readonly string dir = Path.Combine(Path.GetTempPath(), "ss-seam-" + Guid.NewGuid().ToString("n"));

    public Spec_Seam() => Directory.CreateDirectory(dir);

    public void Dispose() => Directory.Delete(dir, true);

    static SourceFile Chapter(out KindId paragraph)
    {
        var file = SourceFile.Create(64);
        KindId chapter = KindTable.Intern(ref file.Table, new QualifiedName(Library, "chapter"));
        paragraph = KindTable.Intern(ref file.Table, new QualifiedName(Library, "paragraph"));
        KindTable.DefineSchema(ref file.Table, chapter, StructuralFact.ChildOrderSignificant, PayloadFormat.Text, default);
        KindTable.DefineSchema(ref file.Table, paragraph, StructuralFact.None, PayloadFormat.Text, default);
        SourceBuild.MintIdentity(ref file.Src);
        NodeId root = SourceBuild.AddRoot(ref file.Src, chapter);
        SourceBuild.SetPayload(ref file.Src, root, Encoding.UTF8.GetBytes("a chapter"));
        NodeId first = SourceBuild.AddNode(ref file.Src, paragraph);
        SourceBuild.SetPayload(ref file.Src, first, Encoding.UTF8.GetBytes("the first paragraph"));
        SourceBuild.AppendChild(ref file.Src, root, first);
        return file;
    }

    [Fact]
    public void A_lease_reads_back_as_written_and_one_expired_or_misspelt_is_none()
    {
        var lease = new Lease("Ada's Super Studio", 51234, new byte[] { 0x0f, 0xa0, 0x33 }, 1_900_000_000_000);
        Assert.True(Lease.TryRead(lease.Text(), out Lease read));
        Assert.Equal(lease.Holder, read.Holder);
        Assert.Equal(lease.Port, read.Port);
        Assert.Equal(lease.Token, read.Token);
        Assert.Equal(lease.Expires, read.Expires);
        Assert.Contains("token 0fa033\n", lease.Text());

        string source = Path.Combine(dir, "held.ss");
        File.WriteAllText(Lease.PathOf(source), lease.Text());
        Assert.True(Lease.Find(source, out _));
        File.WriteAllText(Lease.PathOf(source), (lease with { Expires = 1 }).Text());
        Assert.False(Lease.Find(source, out _));
        Assert.False(Lease.TryRead(lease.Text().Replace("superscript-lease 1", "superscript-lease 2"), out _));
        Assert.False(Lease.TryRead(lease.Text().Replace("token 0fa033", "token 0FA033"), out _));
        Assert.False(Lease.TryRead(lease.Text().Replace("holder ", "owner "), out _));
    }

    [Fact]
    public void A_source_of_a_folder_project_is_held_by_the_lease_beside_its_project_source_and_named_by_its_path()
    {
        var lease = new Lease("Super Studio", 51235, new byte[] { 1, 2 }, 1_900_000_000_000);
        string project = Path.Combine(dir, "folder");
        Directory.CreateDirectory(Path.Combine(project, "lib"));
        File.WriteAllText(Path.Combine(project, "project.ss"), "");
        string source = Path.Combine(project, "lib", "a.ss");
        Assert.False(Lease.Find(source, out _));

        File.WriteAllText(Lease.PathOf(Path.Combine(project, "project.ss")), lease.Text());
        Assert.True(Lease.Find(source, out Lease found));
        Assert.Equal("lib/a.ss", found.Source);
        Assert.Equal(51235, found.Port);
        Assert.True(Lease.Find(Path.Combine(project, "project.ss"), out Lease own));
        Assert.Equal("project.ss", own.Source);

        // A lease beside the source's own file is that one source's, and comes first.
        File.WriteAllText(Lease.PathOf(source), (lease with { Port = 51236 }).Text());
        Assert.True(Lease.Find(source, out Lease beside));
        Assert.Null(beside.Source);
        Assert.Equal(51236, beside.Port);
        File.Delete(Lease.PathOf(source));

        // An expired project lease holds nothing, and a folder further up is not looked at.
        File.WriteAllText(Lease.PathOf(Path.Combine(project, "project.ss")), (lease with { Expires = 1 }).Text());
        File.WriteAllText(Path.Combine(dir, "project.ss"), "");
        File.WriteAllText(Lease.PathOf(Path.Combine(dir, "project.ss")), lease.Text());
        Assert.False(Lease.Find(source, out _));
    }

    [Fact]
    public void A_source_read_from_its_file_takes_new_ids_from_the_block_the_project_gave()
    {
        var made = Chapter(out KindId paragraph);
        long before = made.Src.NodeCount;
        SeamEdit.StartIdsAt(ref made, before + 100);
        Assert.Equal(before + 100, made.Src.NodeCount);
        Assert.False(made.Src.IsLive(new NodeId(before)));
        NodeId added = SourceBuild.AddNode(ref made.Src, paragraph);
        Assert.Equal(before + 100, added.Index);
        SeamEdit.StartIdsAt(ref made, 3);
        Assert.Equal(before + 101, made.Src.NodeCount);
        SourceFile.Close(ref made);
    }

    [Fact]
    public void A_write_is_the_journal_entry_that_turns_the_source_sent_into_the_one_edited()
    {
        var made = Chapter(out KindId paragraph);
        byte[] sent = SourceWrite.ToBytes(in made);
        SourceFile.Close(ref made);

        SourceFile before = SourceRead.FromBytes(sent), edited = SourceRead.FromBytes(sent);
        NodeId second = SourceBuild.AddNode(ref edited.Src, paragraph);
        SourceBuild.SetPayload(ref edited.Src, second, Encoding.UTF8.GetBytes("a second paragraph"));
        SourceBuild.AppendChild(ref edited.Src, edited.Src.Root, second);
        SourceBuild.SetPayload(ref edited.Src, new NodeId(1), Encoding.UTF8.GetBytes("the first paragraph, edited"));

        SeamEntry entry = SeamEdit.Entry(in before, in edited, out int operations);
        Assert.True(operations > 0);
        Assert.Equal((2L, 0L), (entry.FirstKind, entry.FirstRelation));
        Assert.Empty(entry.KindNames);
        Assert.Empty(entry.Schemas);
        Source replayed = Replayed(sent, entry);
        Operation[] left = null;
        Assert.Equal(0, StructuralDiff.Between(in replayed, in edited.Src, in edited.Table, ref left));
        Assert.Equal(second, SourceWalk.Children(in replayed, replayed.Root)[1] is long id ? new NodeId(id) : default);
        SourceFile.Close(ref before);
        SourceFile.Close(ref edited);
    }

    [Fact]
    public void A_tool_reads_the_source_through_the_session_and_its_write_arrives_whole_under_its_name()
    {
        var made = Chapter(out KindId paragraph);
        byte[] sent = SourceWrite.ToBytes(in made);
        SourceFile.Close(ref made);
        byte[] token = { 1, 2, 3, 4 };
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        byte[] apply = null;
        Task session = Task.Run(() =>
        {
            using TcpClient tool = listener.AcceptTcpClient();
            NetworkStream s = tool.GetStream();
            byte[] ask = Frame(s);
            Assert.Equal(1, ask[4]);
            Send(s, 2, w => { Word(w, 41); Bytes(w, sent); });
            apply = Frame(s);
            Send(s, 5, w => { Word(w, 7); Bytes(w, Encoding.UTF8.GetBytes("Ada's setting holds an agent's writes for her")); });
        });

        string path = Path.Combine(dir, "held.ss");
        File.WriteAllText(Lease.PathOf(path), new Lease("Ada", port, token, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000).Text());
        Assert.True(SeamEdit.Open(path, out SeamEdit edit));
        SeamAnswer answer;
        using (edit)
        {
            Assert.Equal(41, edit.Revision);
            SourceFile copy = edit.Read();
            NodeId added = SourceBuild.AddNode(ref copy.Src, paragraph);
            SourceBuild.AppendChild(ref copy.Src, copy.Src.Root, added);
            using (SeamEdit.As("Claude Code", SeamWriter.Agent))
            using (SeamEdit.Says("a paragraph for the summary"))
                answer = edit.Send(in copy, "supersource put", SeamWriter.Tool, out int operations);
            SourceFile.Close(ref copy);
        }
        Assert.True(session.Wait(10000));
        listener.Stop();

        Assert.Equal(SeamOutcome.Held, answer.Outcome);
        Assert.Equal(7, answer.Proposal);
        Assert.Equal("held by the open session as proposal 7: Ada's setting holds an agent's writes for her", SeamEdit.Said(answer));
        // The apply: the token, the revision read, the writer's name and kind, the entry, and the
        // writer's line saying why.
        int at = 5;
        Assert.Equal(token, Field(apply, ref at));
        Assert.Equal(41, Long(apply, ref at));
        Assert.Equal("Claude Code", Encoding.UTF8.GetString(Field(apply, ref at)));
        Assert.Equal((long)SeamWriter.Agent, Long(apply, ref at));
        var entry = new SeamEntry(Field(apply, ref at), Long(apply, ref at), Long(apply, ref at),
            Field(apply, ref at), Field(apply, ref at), Field(apply, ref at));
        Assert.Equal("a paragraph for the summary", Encoding.UTF8.GetString(Field(apply, ref at)));
        Assert.Equal(apply.Length, at);
        Assert.Equal(3, SourceWalk.ChildCount(Replayed(sent, entry), new NodeId(0)) + 1);
    }

    [Fact]
    public void A_lease_naming_a_port_this_process_listens_on_is_its_own_and_holds_nothing_for_it()
    {
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        string source = Path.Combine(dir, "own.ss");
        File.WriteAllText(Lease.PathOf(source), new Lease("Super Studio", port, new byte[] { 1 }, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000).Text());
        Assert.True(Lease.Find(source, out _));
        Lease.Listening(port);
        Assert.False(Lease.Find(source, out _));
        Assert.True(Lease.HeldHere(source));
        listener.Stop();
    }

    [Fact]
    public void A_reader_of_a_live_project_says_who_it_is_and_reads_the_last_good_state_from_the_file_the_project_names()
    {
        var made = Chapter(out KindId paragraph);
        byte[] good = SourceWrite.ToBytes(in made);
        long nodes = made.Src.NodeCount;
        SourceFile.Close(ref made);
        string project = Path.Combine(dir, "live");
        Directory.CreateDirectory(Path.Combine(project, ".superscript", "good"));
        File.WriteAllText(Path.Combine(project, "project.ss"), "");
        string source = Path.Combine(project, "a.ss");
        // The source's own file holds the live state, with work held back that does not check.
        File.WriteAllText(source, "not this file");
        File.WriteAllBytes(Path.Combine(project, ".superscript", "good", "a.ss"), good);
        byte[] token = { 5, 6 };
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        byte[] ask = null;
        Task session = Task.Run(() =>
        {
            using TcpClient tool = listener.AcceptTcpClient();
            NetworkStream s = tool.GetStream();
            ask = Frame(s);
            Send(s, 39, w => { Word(w, 12); Word(w, nodes + 50); Bytes(w, Array.Empty<byte>()); Bytes(w, Array.Empty<byte>()); Bytes(w, Encoding.UTF8.GetBytes(".superscript/good/a.ss")); });
        });

        File.WriteAllText(Lease.PathOf(Path.Combine(project, "project.ss")), new Lease("Super Studio", port, token, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000).Text());
        SeamEdit edit;
        using (SeamEdit.As("Agent A", SeamWriter.Agent))
            Assert.True(SeamEdit.Open(source, out edit));
        using (edit)
        {
            Assert.Equal(12, edit.Revision);
            Assert.Equal(good, edit.Bytes);
            Assert.Equal(nodes + 50, edit.IdsFrom);
            Assert.True(edit.Good);
        }
        Assert.True(session.Wait(10000));
        listener.Stop();

        // The ask: the token, the source's path, who reads it, and the branch it works in, an
        // agent's own by default (Quire docs/live-project.md, decision 2).
        Assert.Equal(37, ask[4]);
        int at = 5;
        Assert.Equal(token, Field(ask, ref at));
        Assert.Equal("a.ss", Encoding.UTF8.GetString(Field(ask, ref at)));
        Assert.Equal("Agent A", Encoding.UTF8.GetString(Field(ask, ref at)));
        Assert.Equal((long)SeamWriter.Agent, Long(ask, ref at));
        Assert.Equal("Agent A", Encoding.UTF8.GetString(Field(ask, ref at)));
        Assert.Equal(ask.Length, at);
    }

    [Fact]
    public void A_branch_named_or_the_live_state_goes_with_the_ask_and_an_act_on_a_branch_answers_in_words()
    {
        string project = Path.Combine(dir, "branches");
        Directory.CreateDirectory(Path.Combine(project, ".superscript", "good"));
        File.WriteAllText(Path.Combine(project, "project.ss"), "");
        string source = Path.Combine(project, "a.ss");
        var made = Chapter(out KindId paragraph);
        File.WriteAllBytes(Path.Combine(project, ".superscript", "good", "a.ss"), SourceWrite.ToBytes(in made));
        SourceFile.Close(ref made);
        byte[] token = { 7 };
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        var asks = new List<byte[]>();
        Task session = Task.Run(() =>
        {
            for (int i = 0; i < 3; i++)
            {
                using TcpClient tool = listener.AcceptTcpClient();
                NetworkStream s = tool.GetStream();
                byte[] ask = Frame(s);
                asks.Add(ask);
                if (ask[4] == 40)
                    Send(s, 41, w => { Word(w, 0); Bytes(w, Encoding.UTF8.GetBytes("The branch plus waits for its author to settle what live work changed too: add.")); });
                else
                    Send(s, 39, w => { Word(w, 0); Word(w, 90); Bytes(w, Array.Empty<byte>()); Bytes(w, Array.Empty<byte>()); Bytes(w, Encoding.UTF8.GetBytes(".superscript/good/a.ss")); });
            }
        });
        File.WriteAllText(Lease.PathOf(Path.Combine(project, "project.ss")), new Lease("Super Studio", port, token, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000).Text());

        // An agent working live, as its person let it, names no branch; one naming a branch names it.
        using (SeamEdit.As("Agent A", SeamWriter.Agent))
        {
            using (SeamEdit.In(""))
            {
                Assert.True(SeamEdit.Open(source, out SeamEdit live));
                Assert.Null(live.Branch);
                live.Dispose();
            }
            using (SeamEdit.In("plus"))
            {
                Assert.True(SeamEdit.Open(source, out SeamEdit branched));
                Assert.Equal("plus", branched.Branch);
                Assert.StartsWith("applied to the branch plus at its revision 1", SeamEdit.Said(new SeamAnswer(SeamOutcome.Applied, 1, 0, null), branched.Branch));
                branched.Dispose();
            }
            Assert.True(Lease.Find(source, out Lease lease));
            using SeamClient client = SeamClient.Connect(lease);
            var (done, words) = client.Branch("Agent A", SeamWriter.Agent, "plus", BranchAct.Land);
            Assert.False(done);
            Assert.Contains("settle", words);
        }
        Assert.True(session.Wait(10000));
        listener.Stop();

        int at = 5;
        Field(asks[0], ref at);
        Field(asks[0], ref at);
        Field(asks[0], ref at);
        Long(asks[0], ref at);
        Assert.Equal(asks[0].Length, at);
        at = 5;
        Field(asks[1], ref at);
        Field(asks[1], ref at);
        Field(asks[1], ref at);
        Long(asks[1], ref at);
        Assert.Equal("plus", Encoding.UTF8.GetString(Field(asks[1], ref at)));
        Assert.Equal(asks[1].Length, at);
        // The act: the token, the source, who acts, the branch, the act and the part.
        Assert.Equal(40, asks[2][4]);
        at = 5;
        Assert.Equal(token, Field(asks[2], ref at));
        Assert.Equal("a.ss", Encoding.UTF8.GetString(Field(asks[2], ref at)));
        Assert.Equal("Agent A", Encoding.UTF8.GetString(Field(asks[2], ref at)));
        Assert.Equal((long)SeamWriter.Agent, Long(asks[2], ref at));
        Assert.Equal("plus", Encoding.UTF8.GetString(Field(asks[2], ref at)));
        Assert.Equal((long)BranchAct.Land, Long(asks[2], ref at));
        Assert.Equal("", Encoding.UTF8.GetString(Field(asks[2], ref at)));
        Assert.Equal(asks[2].Length, at);
    }

    [Fact]
    public void A_source_no_session_of_a_live_project_holds_is_read_from_its_file_and_written_through_the_project()
    {
        var made = Chapter(out KindId paragraph);
        byte[] bytes = SourceWrite.ToBytes(in made);
        SourceFile.Close(ref made);
        string project = Path.Combine(dir, "unheld");
        Directory.CreateDirectory(project);
        File.WriteAllText(Path.Combine(project, "project.ss"), "");
        string source = Path.Combine(project, "a.ss");
        File.WriteAllBytes(source, bytes);
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        // The project holds no session of a.ss: no revision, no block, no names and no file to read.
        Task session = Task.Run(() =>
        {
            for (int i = 0; i < 2; i++)
            {
                using TcpClient tool = listener.AcceptTcpClient();
                NetworkStream s = tool.GetStream();
                Frame(s);
                Send(s, 39, w => { Word(w, 0); Word(w, -1); Bytes(w, Array.Empty<byte>()); Bytes(w, Array.Empty<byte>()); Bytes(w, Array.Empty<byte>()); });
            }
        });
        File.WriteAllText(Lease.PathOf(Path.Combine(project, "project.ss")), new Lease("Super Studio", port, new byte[] { 3 }, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000).Text());

        // A read works on the file as with no lease.
        Assert.False(SeamEdit.Open(source, out _));
        // A write goes to the project, made against the file at revision 0, which the project loads first.
        Assert.True(SeamEdit.Open(source, out SeamEdit edit, writes: true));
        using (edit)
        {
            Assert.Equal(0, edit.Revision);
            Assert.Equal(bytes, edit.Bytes);
            Assert.Equal(-1, edit.IdsFrom);
            Assert.False(edit.Good);
        }
        Assert.True(session.Wait(10000));
        listener.Stop();
    }

    [Fact]
    public void A_kind_and_a_relation_the_session_lacks_travel_beside_the_journal_and_the_session_declares_them()
    {
        var made = Chapter(out KindId paragraph);
        byte[] sent = SourceWrite.ToBytes(in made);
        SourceFile.Close(ref made);

        SourceFile before = SourceRead.FromBytes(sent), edited = SourceRead.FromBytes(sent);
        RelationId cites = KindTable.InternRelation(ref edited.Table, new QualifiedName(Library, "cites"));
        KindId figure = KindTable.Intern(ref edited.Table, new QualifiedName(Library, "figure"));
        KindTable.DefineSchema(ref edited.Table, figure, StructuralFact.None, PayloadFormat.Opaque, new[] { cites });
        NodeId added = SourceBuild.AddNode(ref edited.Src, figure);
        SourceBuild.SetPayload(ref edited.Src, added, new byte[] { 1, 2, 3 });
        SourceBuild.AppendChild(ref edited.Src, edited.Src.Root, added);
        SourceBuild.AddRef(ref edited.Src, added, cites, new NodeId(1));

        SeamEntry entry = SeamEdit.Entry(in before, in edited, out int operations);
        Assert.True(operations > 0);
        Assert.Equal((2L, 0L), (entry.FirstKind, entry.FirstRelation));
        Assert.NotEmpty(entry.KindNames);
        Assert.NotEmpty(entry.RelationNames);

        // The session declares them after its own, with the figure's schema, and replays the edit.
        SourceFile session = SourceRead.FromBytes(sent);
        Assert.True(SeamEdit.Numbering(ref session, in entry, out KindId[] kinds, out RelationId[] relations));
        Assert.Equal(new QualifiedName(Library, "figure"), KindTable.NameOf(in session.Table, kinds[2]));
        Assert.Equal(new QualifiedName(Library, "cites"), KindTable.RelationNameOf(in session.Table, relations[0]));
        Assert.Equal(PayloadForm.Opaque, KindTable.SchemaOf(in session.Table, kinds[2]).Payload.Form);
        Assert.True(JournalCodec.Replay(ByteReader.Over(entry.Journal, 0, entry.Journal.Length - JournalCodec.DigestBytes), ref session.Src, kinds, relations));
        Assert.Equal(kinds[2], session.Src.Nodes[added.Index].Kind);
        Assert.Equal(new byte[] { 1, 2, 3 }, SourceWalk.Payload(in session.Src, added).ToArray());
        Assert.Equal(3, session.KindSlot.Count(s => s >= 0));

        // Once the session holds more kinds than the tool read, the same write's numbers mean
        // something else, and it is read again.
        Assert.False(SeamEdit.Numbering(ref session, in entry, out _, out _));
        SourceFile.Close(ref session);
        SourceFile.Close(ref before);
        SourceFile.Close(ref edited);
    }

    [Fact]
    public void A_session_that_refuses_the_token_says_so_and_a_lease_on_a_closed_port_cannot_be_reached()
    {
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        Task session = Task.Run(() =>
        {
            using TcpClient tool = listener.AcceptTcpClient();
            Frame(tool.GetStream());
            Send(tool.GetStream(), 6, w => Bytes(w, Encoding.UTF8.GetBytes("The lease's token does not match this session's.")));
        });
        string path = Path.Combine(dir, "held.ss");
        long later = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000;
        File.WriteAllText(Lease.PathOf(path), new Lease("Ada", port, new byte[] { 9 }, later).Text());
        var refused = Assert.Throws<SeamRefusal>(() => SeamEdit.Open(path, out _));
        Assert.Equal("The lease's token does not match this session's.", refused.Message);
        Assert.True(session.Wait(10000));
        listener.Stop();

        File.WriteAllText(Lease.PathOf(path), new Lease("Ada", port, new byte[] { 9 }, later).Text());
        Assert.Throws<IOException>(() => SeamEdit.Open(path, out _));
    }

    // The source the session sent, with an apply's entry replayed onto it as the session would.
    static Source Replayed(byte[] sent, in SeamEntry entry)
    {
        SourceFile file = SourceRead.FromBytes(sent);
        Assert.True(SeamEdit.Numbering(ref file, in entry, out KindId[] kinds, out RelationId[] relations));
        byte[] journal = entry.Journal;
        Assert.True(JournalCodec.Replay(ByteReader.Over(journal, 0, journal.Length - JournalCodec.DigestBytes), ref file.Src, kinds, relations), "the entry of " + journal.Length + " bytes, version " + journal[0]);
        return file.Src;
    }

    // A frame as the engine's sockets carry it: one message, with a length of its own before the frame.
    static byte[] Frame(NetworkStream s)
    {
        var length = new byte[4];
        Exactly(s, length, 0, 4);
        int n = BinaryPrimitives.ReadInt32LittleEndian(length);
        var frame = new byte[n];
        Exactly(s, frame, 0, n);
        Assert.Equal(n - 4, BinaryPrimitives.ReadInt32LittleEndian(frame));
        return frame;
    }

    static void Message(NetworkStream s, ReadOnlySpan<byte> bytes)
    {
        var length = new byte[4];
        BinaryPrimitives.WriteInt32LittleEndian(length, bytes.Length);
        s.Write(length);
        s.Write(bytes);
    }

    static void Exactly(NetworkStream s, byte[] into, int at, int count)
    {
        while (count > 0)
        {
            int read = s.Read(into, at, count);
            Assert.True(read > 0);
            at += read;
            count -= read;
        }
    }

    static void Send(NetworkStream s, byte kind, Action<MemoryStream> fields)
    {
        var w = new MemoryStream();
        w.Write(new byte[4]);
        w.WriteByte(kind);
        fields(w);
        byte[] frame = w.ToArray();
        BinaryPrimitives.WriteInt32LittleEndian(frame, frame.Length - 4);
        // In two messages, as a frame longer than a receive's buffer arrives, which the tool reads whole.
        int half = frame.Length / 2;
        Message(s, frame.AsSpan(0, half));
        Message(s, frame.AsSpan(half));
    }

    static void Word(MemoryStream w, long value)
    {
        var b = new byte[8];
        BinaryPrimitives.WriteInt64LittleEndian(b, value);
        w.Write(b);
    }

    static void Bytes(MemoryStream w, byte[] value)
    {
        var b = new byte[4];
        BinaryPrimitives.WriteInt32LittleEndian(b, value.Length);
        w.Write(b);
        w.Write(value);
    }

    static long Long(byte[] frame, ref int at)
    {
        long value = BinaryPrimitives.ReadInt64LittleEndian(frame.AsSpan(at, 8));
        at += 8;
        return value;
    }

    static byte[] Field(byte[] frame, ref int at)
    {
        int n = BinaryPrimitives.ReadInt32LittleEndian(frame.AsSpan(at, 4));
        at += 4;
        byte[] value = frame.AsSpan(at, n).ToArray();
        at += n;
        return value;
    }
}
