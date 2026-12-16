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
/// signpost beside a file, the frames a tool sends and reads, and a write sent as one journal entry
/// that the session replays onto the source it sent.
/// </summary>
public class Spec_Seam : IDisposable
{
    static readonly SourceId Library = SourceId.Mint();
    readonly string dir = Path.Combine(Path.GetTempPath(), "ss-seam-" + Guid.NewGuid().ToString("n"));
    readonly string keysWere = Environment.GetEnvironmentVariable(Signpost.KeysVariable);
    int sessions;

    public Spec_Seam() => Directory.CreateDirectory(dir);

    public void Dispose()
    {
        Environment.SetEnvironmentVariable(Signpost.KeysVariable, keysWere);
        Directory.Delete(dir, true);
    }

    // A folder of this test's own that tools read session keys from, in place of the person's.
    string Keys()
    {
        string keys = Path.Combine(dir, "keys");
        Directory.CreateDirectory(keys);
        Environment.SetEnvironmentVariable(Signpost.KeysVariable, keys);
        return keys;
    }

    // A session holding a source, as its server marks it: its signpost beside the file, under a new
    // id, and its key in this test's folder of keys.
    Signpost Hold(string source, string holder, int port, byte[] key, long expires)
    {
        var signpost = new Signpost(holder, port, (++sessions).ToString("x16"), expires);
        File.WriteAllText(Signpost.KeyFile(Keys(), signpost.Session), Convert.ToHexString(key).ToLowerInvariant() + "\n");
        File.WriteAllText(Signpost.PathOf(source), signpost.Text());
        return signpost;
    }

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
    public void A_signpost_names_the_session_with_no_secret_and_reads_back_as_written_and_one_expired_or_misspelt_is_none()
    {
        var signpost = new Signpost("Super Studio", 53211, "3f9a0c1d22e4b6a8", 1_900_000_000_000);
        string text = signpost.Text();
        Assert.Equal("superscript-session 1\nholder Super Studio\naddress 127.0.0.1:53211\nsession 3f9a0c1d22e4b6a8\nexpires 1900000000000\n", text);
        Assert.True(Signpost.TryRead(text, out Signpost read));
        Assert.Equal(("Super Studio", 53211, "3f9a0c1d22e4b6a8", 1_900_000_000_000L), (read.Holder, read.Port, read.Session, read.Expires));
        Assert.Empty(read.Key);
        Assert.False(Signpost.TryRead(text.Replace("superscript-session 1", "superscript-session 2"), out _));
        Assert.False(Signpost.TryRead(text.Replace("session 3f9a0c1d22e4b6a8", "session 3f9a"), out _));
        Assert.False(Signpost.TryRead(text.Replace("session 3f9a0c1d22e4b6a8", "session 3F9A0C1D22E4B6A8"), out _));
        Assert.False(Signpost.TryRead(text.Replace("holder ", "owner "), out _));
        Assert.False(Signpost.TryRead(text + "token 0fa0\n", out _));
        Assert.False(Signpost.TryRead("superscript-lease 1\nholder Ada\naddress 127.0.0.1:51234\ntoken 0fa0\nexpires 1900000000000\n", out _));

        string source = Path.Combine(dir, "held.ss");
        File.WriteAllText(Signpost.PathOf(source), text);
        Assert.True(Signpost.Find(source, out _));
        File.WriteAllText(Signpost.PathOf(source), (signpost with { Expires = 1 }).Text());
        Assert.False(Signpost.Find(source, out _));
    }

    [Fact]
    public void A_signposts_key_is_read_from_the_persons_own_folder_and_one_it_cannot_read_still_finds_the_session()
    {
        string keys = Keys();
        var signpost = new Signpost("Super Studio", 53211, "3f9a0c1d22e4b6a8", 1_900_000_000_000);
        string project = Path.Combine(dir, "signposted");
        Directory.CreateDirectory(project);
        string held = Path.Combine(project, "project.ss");
        File.WriteAllText(held, "");
        File.WriteAllText(Signpost.PathOf(held), signpost.Text());

        // A live signpost whose key this login cannot read still holds the source, so a tool goes
        // through the session with no key and is answered by its admission, never writing underneath.
        Assert.True(Signpost.Find(Path.Combine(project, "a.ss"), out Signpost keyless));
        Assert.Empty(keyless.Key);

        byte[] key = Enumerable.Range(0, 32).Select(i => (byte)(i * 7 + 1)).ToArray();
        File.WriteAllText(Signpost.KeyFile(keys, "3f9a0c1d22e4b6a8"), Convert.ToHexString(key) + "\r\n");
        Assert.True(Signpost.Find(Path.Combine(project, "a.ss"), out Signpost found));
        Assert.Equal(key, found.Key);
        Assert.Equal(("a.ss", 53211, "3f9a0c1d22e4b6a8"), (found.Source, found.Port, found.Session));

        // A lease file, as servers before the signpost wrote, holds nothing.
        File.Delete(Signpost.PathOf(held));
        File.WriteAllText(held + ".lease", "superscript-lease 1\nholder Ada\naddress 127.0.0.1:51000\ntoken 09\nexpires 1900000000000\n");
        Assert.False(Signpost.Find(held, out _));

        // With no variable, the person's own folder comes first, then each driven window's copy.
        Environment.SetEnvironmentVariable(Signpost.KeysVariable, null);
        string[] folders = Signpost.KeyFolders();
        Assert.EndsWith(Path.Combine("Superscript", "settings", "studio"), folders[0]);
        Assert.All(folders.Skip(1), f => Assert.Contains("superscript-windows", f));
    }

    [Fact]
    public void A_source_of_a_folder_project_is_held_by_the_signpost_beside_its_project_source_and_named_by_its_path()
    {
        var signpost = new Signpost("Super Studio", 51235, "0000000000000001", 1_900_000_000_000);
        string project = Path.Combine(dir, "folder");
        Directory.CreateDirectory(Path.Combine(project, "lib"));
        File.WriteAllText(Path.Combine(project, "project.ss"), "");
        string source = Path.Combine(project, "lib", "a.ss");
        Assert.False(Signpost.Find(source, out _));

        File.WriteAllText(Signpost.PathOf(Path.Combine(project, "project.ss")), signpost.Text());
        Assert.True(Signpost.Find(source, out Signpost found));
        Assert.Equal("lib/a.ss", found.Source);
        Assert.Equal(51235, found.Port);
        Assert.True(Signpost.Find(Path.Combine(project, "project.ss"), out Signpost own));
        Assert.Equal("project.ss", own.Source);

        // A signpost beside the source's own file is that one source's, and comes first.
        File.WriteAllText(Signpost.PathOf(source), (signpost with { Port = 51236 }).Text());
        Assert.True(Signpost.Find(source, out Signpost beside));
        Assert.Null(beside.Source);
        Assert.Equal(51236, beside.Port);
        File.Delete(Signpost.PathOf(source));

        // An expired project signpost holds nothing, and a folder further up is not looked at.
        File.WriteAllText(Signpost.PathOf(Path.Combine(project, "project.ss")), (signpost with { Expires = 1 }).Text());
        File.WriteAllText(Path.Combine(dir, "project.ss"), "");
        File.WriteAllText(Signpost.PathOf(Path.Combine(dir, "project.ss")), signpost.Text());
        Assert.False(Signpost.Find(source, out _));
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
        Hold(path, "Ada", port, token, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000);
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
    public void A_signpost_naming_a_port_this_process_listens_on_is_its_own_and_holds_nothing_for_it()
    {
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        string source = Path.Combine(dir, "own.ss");
        Hold(source, "Super Studio", port, new byte[] { 1 }, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000);
        Assert.True(Signpost.Find(source, out _));
        Signpost.Listening(port);
        Assert.False(Signpost.Find(source, out _));
        Assert.True(Signpost.HeldHere(source));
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

        Hold(Path.Combine(project, "project.ss"), "Super Studio", port, token, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000);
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

        // The ask: the token, the source's path and who reads it, with no branch, since an agent
        // works live unless it names one, as everyone does (Quire docs/live-project.md, decision 2).
        Assert.Equal(37, ask[4]);
        int at = 5;
        Assert.Equal(token, Field(ask, ref at));
        Assert.Equal("a.ss", Encoding.UTF8.GetString(Field(ask, ref at)));
        Assert.Equal("Agent A", Encoding.UTF8.GetString(Field(ask, ref at)));
        Assert.Equal((long)SeamWriter.Agent, Long(ask, ref at));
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
        Hold(Path.Combine(project, "project.ss"), "Super Studio", port, token, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000);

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
            Assert.True(Signpost.Find(source, out Signpost signpost));
            using SeamClient client = SeamClient.Connect(signpost);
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
        Hold(Path.Combine(project, "project.ss"), "Super Studio", port, new byte[] { 3 }, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000);

        // A read works on the file as with no signpost.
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
            Send(tool.GetStream(), 6, w => Bytes(w, Encoding.UTF8.GetBytes("The signpost's token does not match this session's.")));
        });
        string path = Path.Combine(dir, "held.ss");
        long later = DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000;
        Hold(path, "Ada", port, new byte[] { 9 }, later);
        var refused = Assert.Throws<SeamRefusal>(() => SeamEdit.Open(path, out _));
        Assert.Equal("The signpost's token does not match this session's.", refused.Message);
        Assert.True(session.Wait(10000));
        listener.Stop();

        Hold(path, "Ada", port, new byte[] { 9 }, later);
        Assert.Throws<IOException>(() => SeamEdit.Open(path, out _));
    }

    [Fact]
    public void An_agent_is_known_by_its_key_and_keeps_its_family_model_name_and_goal_in_a_file_of_its_own()
    {
        string folder = Path.Combine(dir, "agents");
        var vars = new Dictionary<string, string> { [AgentIdentity.FolderVariable] = folder };
        string Variable(string name) => vars.TryGetValue(name, out string v) ? v : null;

        // A process no agent runs is a tool.
        Assert.Null(AgentIdentity.Of(Variable));

        // Claude Code's session id makes an agent of the Claude family, called by its family and key.
        vars[AgentIdentity.ClaudeSession] = "8bfd04a1-476c";
        AgentIdentity claude = AgentIdentity.Of(Variable);
        Assert.Equal(new AgentIdentity("8bfd04a1-476c", "Claude", "", "Claude 8bfd", ""), claude);

        // It names itself once, and every later process of the session reads what it kept.
        Assert.True(claude.With(name: "Session presence", model: "claude-opus-5-5", goal: "Show agents in the header").Save(folder));
        Assert.Equal(new AgentIdentity("8bfd04a1-476c", "Claude", "Opus 5.5", "Session presence", "Show agents in the header"), AgentIdentity.Of(Variable));
        Assert.Contains("goal   Show agents in the header", AgentIdentity.Of(Variable).Words());
        // An empty name falls back to the family and the key; an empty goal is cleared.
        Assert.Equal(new AgentIdentity("8bfd04a1-476c", "Claude", "Opus 5.5", "Claude 8bfd", ""), AgentIdentity.Of(Variable).With(name: "", goal: ""));

        // A test run acts for no agent session, yet an agent the agent variable names still acts.
        vars[AgentIdentity.IdVariable] = AgentIdentity.NoAgent;
        Assert.Null(AgentIdentity.Of(Variable));
        vars[SeamEdit.AgentVariable] = "Ada";
        Assert.Equal(new AgentIdentity("", "", "", "Ada", ""), AgentIdentity.Of(Variable));

        // An agent of another family gives its own key and model.
        vars[AgentIdentity.IdVariable] = "run-7";
        vars[AgentIdentity.ModelVariable] = "gpt-5";
        vars[AgentIdentity.GoalVariable] = "Port the parser";
        Assert.Equal(new AgentIdentity("run-7", "GPT", "gpt-5", "Ada", "Port the parser"), AgentIdentity.Of(Variable));

        Assert.Equal("Opus 5.5", AgentIdentity.ModelWords("claude-opus-5-5"));
        Assert.Equal("Sonnet 4.5", AgentIdentity.ModelWords("claude-sonnet-4-5-20250929"));
        Assert.Equal("Opus 5.5", AgentIdentity.ModelWords("claude-opus-5-5[1m]"));
        Assert.Equal("Sonnet 3.5", AgentIdentity.ModelWords("claude-3-5-sonnet-20241022"));
        Assert.Equal("Opus 5.5", AgentIdentity.ModelWords("Opus 5.5"));
        Assert.Equal("gpt-5", AgentIdentity.ModelWords("gpt-5"));
    }

    [Fact]
    public void An_agent_says_who_it_is_and_what_it_read_and_a_project_that_does_not_take_it_is_passed_over()
    {
        string project = Path.Combine(dir, "seen");
        Directory.CreateDirectory(project);
        File.WriteAllText(Path.Combine(project, "project.ss"), "");
        string source = Path.Combine(project, "a.ss");
        byte[] token = { 3, 4 };
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        var frames = new List<byte[]>();
        Task session = Task.Run(() =>
        {
            for (int i = 0; i < 3; i++)
            {
                using TcpClient tool = listener.AcceptTcpClient();
                NetworkStream s = tool.GetStream();
                byte[] frame = Frame(s);
                frames.Add(frame);
                // The third is refused, as a project that predates the frame refuses it.
                if (i < 2) Send(s, 41, w => { Word(w, 1); Bytes(w, Encoding.UTF8.GetBytes(i == 0 ? "Ada is here" : "")); });
                else Send(s, 6, w => Bytes(w, Encoding.UTF8.GetBytes("This live project does not take a frame of kind 43.")));
            }
        });
        Hold(Path.Combine(project, "project.ss"), "Super Studio", port, token, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000);

        Assert.True(Signpost.Find(source, out Signpost signpost));
        var who = new AgentIdentity("k-1", "Claude", "Opus 5.5", "Ada", "Show agents in the header");
        using (SeamClient client = SeamClient.Connect(signpost))
            Assert.Equal((true, "Ada is here"), client.Agent("Ada", SeamWriter.Agent, who, AgentAct.Names));
        using (SeamEdit.As("Ada", SeamWriter.Agent))
        {
            SeamEdit.Saw(source, new long[] { 12, 40 });
            SeamEdit.Saw(source);
        }
        // A tool reading tells nothing.
        SeamEdit.Saw(source, new long[] { 12 });
        Assert.True(session.Wait(10000));
        listener.Stop();

        // Naming itself: the token, no source, the name and kind, the identity, the act and no parts.
        Assert.Equal(43, frames[0][4]);
        int at = 5;
        Assert.Equal(token, Field(frames[0], ref at));
        Assert.Equal("", Encoding.UTF8.GetString(Field(frames[0], ref at)));
        Assert.Equal("Ada", Encoding.UTF8.GetString(Field(frames[0], ref at)));
        Assert.Equal((long)SeamWriter.Agent, Long(frames[0], ref at));
        Assert.Equal("k-1", Encoding.UTF8.GetString(Field(frames[0], ref at)));
        Assert.Equal("Claude", Encoding.UTF8.GetString(Field(frames[0], ref at)));
        Assert.Equal("Opus 5.5", Encoding.UTF8.GetString(Field(frames[0], ref at)));
        Assert.Equal("Show agents in the header", Encoding.UTF8.GetString(Field(frames[0], ref at)));
        Assert.Equal((long)AgentAct.Names, Long(frames[0], ref at));
        Assert.Empty(Field(frames[0], ref at));
        Assert.Equal(frames[0].Length, at);
        // A read: the source the signpost names and the nodes read, as words.
        at = 5;
        Field(frames[1], ref at);
        Assert.Equal("a.ss", Encoding.UTF8.GetString(Field(frames[1], ref at)));
        Assert.Equal("Ada", Encoding.UTF8.GetString(Field(frames[1], ref at)));
        Long(frames[1], ref at);
        for (int i = 0; i < 4; i++) Field(frames[1], ref at);
        Assert.Equal((long)AgentAct.Read, Long(frames[1], ref at));
        byte[] parts = Field(frames[1], ref at);
        Assert.Equal(new long[] { 12, 40 }, new[] { BinaryPrimitives.ReadInt64LittleEndian(parts), BinaryPrimitives.ReadInt64LittleEndian(parts.AsSpan(8)) });
        Assert.Equal(frames[1].Length, at);
        // The whole source read names no part.
        at = frames[2].Length - 4;
        Assert.Equal(0, BinaryPrimitives.ReadInt32LittleEndian(frames[2].AsSpan(at)));
    }

    [Fact]
    public void A_held_write_says_whether_it_became_a_proposal_or_a_comment_and_whom_it_goes_to()
    {
        var made = Chapter(out KindId paragraph);
        byte[] sent = SourceWrite.ToBytes(in made);
        SourceFile.Close(ref made);
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        Task session = Task.Run(() =>
        {
            for (int i = 0; i < 3; i++)
            {
                using TcpClient tool = listener.AcceptTcpClient();
                NetworkStream s = tool.GetStream();
                Frame(s);
                Send(s, 2, w => { Word(w, 5); Bytes(w, sent); });
                Frame(s);
                // A comment, a proposal to two, and a proposal from a session that names nobody.
                if (i == 0) Send(s, 5, w => { Word(w, 9); Bytes(w, Encoding.UTF8.GetBytes("Grace may only comment on the art folder")); Word(w, 2); Bytes(w, Encoding.UTF8.GetBytes("Ada\n")); Word(w, 12); });
                else if (i == 1) Send(s, 5, w => { Word(w, 4); Bytes(w, Encoding.UTF8.GetBytes("the art team owns the folder")); Word(w, 1); Bytes(w, Encoding.UTF8.GetBytes("Ada\nthe art team")); Word(w, 12); });
                else Send(s, 5, w => { Word(w, 3); Bytes(w, Encoding.UTF8.GetBytes("Ada's setting holds an agent's writes for her")); });
            }
        });

        string path = Path.Combine(dir, "held.ss");
        Hold(path, "Ada", port, new byte[] { 1 }, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000);
        var answers = new List<SeamAnswer>();
        for (int i = 0; i < 3; i++)
        {
            Assert.True(SeamEdit.Open(path, out SeamEdit edit, writes: true));
            using (edit)
            {
                SourceFile copy = edit.Read();
                NodeId added = SourceBuild.AddNode(ref copy.Src, paragraph);
                SourceBuild.AppendChild(ref copy.Src, copy.Src.Root, added);
                answers.Add(edit.Send(in copy, "supersource put", SeamWriter.Tool, out _));
                SourceFile.Close(ref copy);
            }
        }
        Assert.True(session.Wait(10000));
        listener.Stop();

        Assert.Equal(new SeamAnswer(SeamOutcome.Commented, 0, 9, "Grace may only comment on the art folder", "Ada\n", 12), answers[0]);
        Assert.Equal("became a comment on n12, node n9, sent to Ada: Grace may only comment on the art folder", SeamEdit.Said(answers[0]));
        Assert.Equal(SeamOutcome.Held, answers[1].Outcome);
        Assert.Equal("held by the open session as proposal 4, sent to Ada and the art team: the art team owns the folder", SeamEdit.Said(answers[1]));
        Assert.Equal(new SeamAnswer(SeamOutcome.Held, 0, 3, "Ada's setting holds an agent's writes for her"), answers[2]);
        Assert.Equal("held by the open session as proposal 3: Ada's setting holds an agent's writes for her", SeamEdit.Said(answers[2]));
    }

    [Fact]
    public void Who_asks_the_session_naming_nobody_and_answers_everyone_with_where_each_one_is()
    {
        string project = Path.Combine(dir, "who");
        Directory.CreateDirectory(project);
        File.WriteAllText(Path.Combine(project, "project.ss"), "");
        byte[] token = Enumerable.Range(0, 32).Select(i => (byte)(255 - i)).ToArray();
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        byte[] asked = null;
        var spots = new MemoryStream();
        foreach (long word in new long[] { 12, 40, 12, 1, 4, 1, 12, 0, 6, 12, 0, 2 }) Word(spots, word);
        var presence = new MemoryStream();
        Word(presence, 2);
        Word(presence, 1); Word(presence, 1); Bytes(presence, Encoding.UTF8.GetBytes("a.ss")); Bytes(presence, spots.ToArray());
        var rows = new MemoryStream();
        Bytes(rows, Encoding.UTF8.GetBytes("a.ss"));
        Bytes(rows, Array.Empty<byte>());
        Word(presence, 2); Word(presence, 0); Bytes(presence, Encoding.UTF8.GetBytes("")); Bytes(presence, rows.ToArray());
        var people = new MemoryStream();
        void Person(long id, long kind, string name, string family, string model, string goal, string here, long herePart, string hereLabel,
            string read, long readPart, string readLabel, byte[] editors)
        {
            Word(people, id); Word(people, kind); Word(people, kind == 0 ? 1 : 0);
            foreach (string s in new[] { name, family, model, goal, here }) Bytes(people, Encoding.UTF8.GetBytes(s));
            Word(people, herePart); Bytes(people, Encoding.UTF8.GetBytes(hereLabel)); Word(people, here.Length > 0 ? 2000 : -1);
            Bytes(people, Encoding.UTF8.GetBytes(read)); Word(people, readPart); Bytes(people, Encoding.UTF8.GetBytes(readLabel)); Word(people, read.Length > 0 ? 40000 : -1);
            Bytes(people, Array.Empty<byte>()); Word(people, -1); Bytes(people, Array.Empty<byte>()); Word(people, -1);
            Word(people, 100); Word(people, 3); Word(people, 2); Word(people, 5); Word(people, kind == 0 ? 4 : 0); Word(people, kind == 0 ? 7 : 0);
            Bytes(people, Encoding.UTF8.GetBytes(kind == 0 ? "crown" : "")); Word(people, kind == 0 ? 0xE0A030FF : 0);
            Bytes(people, editors);
            Bytes(people, Encoding.UTF8.GetBytes(kind == 0 ? "Goldie" : ""));
        }
        Person(1, 0, "Golden Star", "", "", "", "a.ss", 12, "frame", "", -1, "", presence.ToArray());
        Person(4, 1, "Claude 8bfd", "Claude", "Opus 5.5", "Show agents", "", -1, "", "a.ss", 40, "marked", Array.Empty<byte>());
        Task session = Task.Run(() =>
        {
            using TcpClient tool = listener.AcceptTcpClient();
            NetworkStream s = tool.GetStream();
            asked = Frame(s);
            Send(s, 46, w => { Word(w, 0); Word(w, 2); Bytes(w, people.ToArray()); });
        });
        Hold(Path.Combine(project, "project.ss"), "Super Studio", port, token, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000);

        SeamPerson[] who = SeamEdit.Who(project, out Signpost signpost);
        Assert.True(session.Wait(10000));
        listener.Stop();

        // The ask: the token, no key, no source, no part and no presence, so it places nobody.
        Assert.Equal(45, asked[4]);
        int at = 5;
        Assert.Equal(token, Field(asked, ref at));
        Assert.Empty(Field(asked, ref at));
        Assert.Empty(Field(asked, ref at));
        Assert.Equal(-1, Long(asked, ref at));
        Assert.Empty(Field(asked, ref at));
        Assert.Equal(asked.Length, at);

        Assert.Equal("Super Studio", signpost.Holder);
        Assert.Equal(2, who.Length);
        Assert.Equal((1L, SeamKind.Person, true, "Golden Star", "a.ss", 12L, "frame", 2000L), (who[0].Id, who[0].Kind, who[0].Given, who[0].Name, who[0].Here, who[0].HerePart, who[0].HereLabel, who[0].HereAgo));
        Assert.Equal(2, who[0].Editors.Length);
        Assert.Equal((1L, true, "a.ss"), (who[0].Editors[0].Kind, who[0].Editors[0].Front, who[0].Editors[0].Shows));
        Assert.Equal(12 * 8, who[0].Editors[0].Spots.Length);
        Assert.Equal((2L, false), (who[0].Editors[1].Kind, who[0].Editors[1].Front));
        Assert.Equal((SeamKind.Agent, "Claude", "Opus 5.5", "Show agents", "a.ss", 40L, "marked", 40000L, -1L),
            (who[1].Kind, who[1].Family, who[1].Model, who[1].Goal, who[1].Read, who[1].ReadPart, who[1].ReadLabel, who[1].ReadAgo, who[1].HereAgo));
        Assert.Empty(who[1].Editors);
        Assert.Equal((3L, 2L, 5L, 4L, "crown", 0xE0A030FFL), (who[0].Colour, who[0].Shape, who[0].RingColour, who[0].Ring, who[0].Badge, who[0].BadgeColour));
        Assert.Equal(("", 0L), (who[1].Badge, who[1].BadgeColour));
        Assert.Equal((7L, "Goldie", ""), (who[0].Picture, who[0].Display, who[1].Display));

        // With no session, nobody is asked and nothing answers.
        Assert.Null(SeamEdit.Who(dir, out _));
    }

    [Fact]
    public void A_project_of_one_file_takes_a_write_and_an_agents_read_as_a_project_does()
    {
        var made = Chapter(out KindId paragraph);
        string path = Path.Combine(dir, "alone.ss");
        File.WriteAllBytes(path, SourceWrite.ToBytes(in made));
        SourceFile.Close(ref made);
        byte[] token = { 5 };
        var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        int port = ((IPEndPoint)listener.LocalEndpoint).Port;
        var frames = new List<byte[]>();
        Task session = Task.Run(() =>
        {
            using (TcpClient tool = listener.AcceptTcpClient())
            {
                NetworkStream s = tool.GetStream();
                frames.Add(Frame(s));
                // The session holds no session of the file yet: read the file, at revision 0.
                Send(s, 39, w => { Word(w, 0); Word(w, -1); Bytes(w, Array.Empty<byte>()); Bytes(w, Array.Empty<byte>()); Bytes(w, Array.Empty<byte>()); });
                frames.Add(Frame(s));
                Send(s, 4, w => Word(w, 1));
                frames.Add(Frame(s));
                Send(s, 41, w => { Word(w, 1); Bytes(w, Encoding.UTF8.GetBytes("Ada is at work")); });
            }
            using (TcpClient tool = listener.AcceptTcpClient())
            {
                NetworkStream s = tool.GetStream();
                frames.Add(Frame(s));
                Send(s, 41, w => { Word(w, 1); Bytes(w, Encoding.UTF8.GetBytes("")); });
            }
        });
        Hold(path, "Super Studio's background session", port, token, DateTimeOffset.UtcNow.ToUnixTimeMilliseconds() + 60_000);

        Assert.True(Signpost.Find(path, out Signpost found));
        Assert.Equal(("alone.ss", (string)null), (found.FileName, found.Source));
        SeamAnswer answer;
        using (SeamEdit.As("Ada", SeamWriter.Agent))
        {
            Assert.True(SeamEdit.Open(path, out SeamEdit edit, writes: true));
            using (edit)
            {
                SourceFile copy = edit.Read();
                NodeId added = SourceBuild.AddNode(ref copy.Src, paragraph);
                SourceBuild.AppendChild(ref copy.Src, copy.Src.Root, added);
                answer = edit.Send(in copy, "superscript write", SeamWriter.Tool, out _);
                SourceFile.Close(ref copy);
            }
            SeamEdit.Saw(path, new long[] { 1 });
        }
        Assert.True(session.Wait(10000));
        listener.Stop();

        Assert.Equal(new SeamAnswer(SeamOutcome.Applied, 1, 0, null), answer);
        Assert.Equal(new byte[] { 1, 3, 43, 43 }, frames.Select(f => f[4]).ToArray());
        // The agent's read names the file, which the session reads as its one source.
        int at = 5;
        Field(frames[3], ref at);
        Assert.Equal("alone.ss", Encoding.UTF8.GetString(Field(frames[3], ref at)));
        Assert.Equal("Ada", Encoding.UTF8.GetString(Field(frames[3], ref at)));
    }

    [Fact]
    public void A_write_that_finds_no_session_starts_one_and_an_agents_read_starts_one_without_waiting()
    {
        string path = Path.Combine(dir, "started.ss");
        var made = Chapter(out _);
        File.WriteAllBytes(path, SourceWrite.ToBytes(in made));
        SourceFile.Close(ref made);
        var asked = new List<(string Path, bool Wait)>();
        Func<string, bool, bool> before = SeamEdit.Starting;
        try
        {
            // A starter with nothing to start: the write and the read go on with the file.
            SeamEdit.Starting = (at, wait) => { asked.Add((at, wait)); return false; };
            Assert.False(SeamEdit.Open(path, out _, writes: true));
            Assert.False(SeamEdit.Open(path, out _));
            SeamEdit.Saw(path);
            using (SeamEdit.As("Ada", SeamWriter.Agent)) SeamEdit.Saw(path);
        }
        finally
        {
            SeamEdit.Starting = before;
        }
        // A write waits for the session; an agent's read does not, and a tool's read starts nothing.
        Assert.Equal(new[] { (path, true), (path, false) }, asked);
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
