using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Globalization;
using System.IO;
using System.Text;

namespace Supersource.Seam;

/// <summary>
/// The signpost a server keeps beside a source's file while it holds the source, `<source>.session`
/// (Quire docs/proposals/601, "Outside tools write through the session"): who holds it, the loopback
/// port its server listens on, the session's id, and when it ends unless renewed, in Unix
/// milliseconds. It carries no secret. The key a tool sends is in the person's own folder, in
/// `session-<id>.value`, which only their login reads (<see cref="KeyFolders"/>), and
/// <see cref="Find"/> reads it into <see cref="Key"/>. An expired signpost is ignored, so a server
/// that stops holds the file for no longer than the expiry. The holder is text a person reads, and
/// the format gives it no meaning.
/// </summary>
public readonly record struct Signpost(string Holder, int Port, string Session, long Expires)
{
    /// <summary>The signpost's first line, which names its version.</summary>
    public const string VersionLine = "superscript-session 1";

    /// <summary>The source a folder project keeps its own data in, at its root.</summary>
    public const string ProjectSource = "project.ss";

    /// <summary>
    /// The variable that names the one folder a tool reads session keys from, in place of the
    /// person's own (<see cref="KeyFolders"/>), as a test does.
    /// </summary>
    public const string KeysVariable = "SUPERSOURCE_SESSION_KEYS";

    readonly byte[] key;

    /// <summary>
    /// The key a tool sends the session: no bytes until <see cref="Find"/> reads it from the
    /// person's folder, and none when no folder this login reads holds it, so the tool's frames
    /// carry no key and the session's admission answers them.
    /// </summary>
    public byte[] Key { get => key ?? Array.Empty<byte>(); init => key = value; }

    /// <summary>
    /// The source's path inside its project's folder, with `/` between its parts, when the signpost
    /// is a project's: a tool then names the source in each ask and write. Null for the signpost of
    /// one source, beside its file.
    /// </summary>
    public string Source { get; init; }

    /// <summary>
    /// The folder the signpost is in, which a path the session names, such as the file of a
    /// source's last good state, is inside. Null for a signpost read from text alone.
    /// </summary>
    public string Folder { get; init; }

    /// <summary>
    /// The name of the file a signpost beside one source holds, inside <see cref="Folder"/>: a
    /// project of that one file, which a Studio holds as a project's session (Quire
    /// docs/proposals/601, "Where everyone is"). Null for a project's signpost and a signpost read
    /// from text alone.
    /// </summary>
    public string FileName { get; init; }

    /// <summary>Where the signpost of a source's file is: beside it, named for it.</summary>
    public static string PathOf(string source) => source + ".session";

    /// <summary>
    /// The folders a tool reads a session's key from, in order: the place Super Studio keeps the
    /// person's own settings, `Superscript/settings/studio` in their local application data, then
    /// the settings of each window `superscript window start` runs on a copy of them, in
    /// `superscript-windows/<name>/settings` in their temporary folder. Only the folder
    /// <see cref="KeysVariable"/> names, when it names one.
    /// </summary>
    public static string[] KeyFolders()
    {
        string named = Environment.GetEnvironmentVariable(KeysVariable);
        if (!string.IsNullOrEmpty(named)) return new[] { named };
        var folders = new List<string>
        {
            Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Superscript", "settings", "studio")
        };
        try
        {
            string windows = Path.Combine(Path.GetTempPath(), "superscript-windows");
            if (Directory.Exists(windows))
                foreach (string window in Directory.GetDirectories(windows)) folders.Add(Path.Combine(window, "settings"));
        }
        catch (Exception error) when (error is IOException || error is UnauthorizedAccessException) { }
        return folders.ToArray();
    }

    /// <summary>The file a session's key is kept in, inside a key folder.</summary>
    public static string KeyFile(string folder, string session) => Path.Combine(folder, "session-" + session + ".value");

    /// <summary>
    /// The key of the session an id names, from the first key folder that holds it: hexadecimal
    /// digits of either case, then any white space. No bytes when no folder this login reads holds
    /// it.
    /// </summary>
    public static byte[] KeyOf(string session)
    {
        if (!IsSession(session)) return Array.Empty<byte>();
        foreach (string folder in KeyFolders())
        {
            string file = KeyFile(folder, session);
            try
            {
                if (!File.Exists(file)) continue;
                byte[] key = Hex(File.ReadAllText(file, Encoding.UTF8).Trim().ToLowerInvariant());
                if (key != null && key.Length > 0) return key;
            }
            catch (Exception error) when (error is IOException || error is UnauthorizedAccessException) { }
        }
        return Array.Empty<byte>();
    }

    /// <summary>Whether the signpost still holds at a moment, in Unix milliseconds.</summary>
    public bool LiveAt(long now) => Expires > now;

    // The loopback ports this process listens on, so a signpost naming one is the process's own.
    static readonly ConcurrentDictionary<int, bool> own = new();

    /// <summary>
    /// Notes that this process listens on a port, as a program's listener does once it starts. A
    /// signpost giving that port is the process's own, so a program that hosts a project's session
    /// reads its sources' files as a program in no project does, and never waits on its own answer.
    /// </summary>
    public static void Listening(int port) => own[port] = true;

    /// <summary>
    /// The live signpost that holds a source, with its key: the signpost beside its file, which a
    /// session of that one file keeps, or else the signpost of the project its folder is in, beside
    /// the `project.ss` of the nearest folder above it that holds one. False when neither is there,
    /// cannot be read, is of another version, or has expired, and when the signpost is this
    /// process's own (<see cref="Listening"/>).
    /// </summary>
    public static bool Find(string source, out Signpost signpost)
    {
        if (!Found(source, out signpost)) return false;
        if (!own.ContainsKey(signpost.Port))
        {
            signpost = signpost with { Key = KeyOf(signpost.Session) };
            return true;
        }
        signpost = default;
        return false;
    }

    /// <summary>
    /// Whether the live signpost that holds a source is this process's own: the process hosts the
    /// project, saves each source it holds after every change, and so reads the files as they are.
    /// </summary>
    public static bool HeldHere(string source) => Found(source, out Signpost signpost) && own.ContainsKey(signpost.Port);

    static bool Found(string source, out Signpost signpost)
    {
        signpost = default;
        string full;
        try { full = Path.GetFullPath(source); }
        catch (Exception error) when (error is ArgumentException || error is NotSupportedException || error is PathTooLongException) { return false; }
        if (Beside(source, out signpost))
        {
            signpost = signpost with { Folder = Path.GetDirectoryName(full) };
            // The signpost beside a project's own source is the whole project's.
            if (string.Equals(Path.GetFileName(source), ProjectSource, StringComparison.Ordinal))
                signpost = signpost with { Source = ProjectSource };
            else
                signpost = signpost with { FileName = Path.GetFileName(full) };
            return true;
        }
        for (string dir = Path.GetDirectoryName(full); dir != null; dir = Path.GetDirectoryName(dir))
        {
            string project = Path.Combine(dir, ProjectSource);
            if (!File.Exists(project)) continue;
            if (!Beside(project, out signpost)) return false;
            signpost = signpost with { Source = Path.GetRelativePath(dir, full).Replace('\\', '/'), Folder = dir };
            return true;
        }
        return false;
    }

    /// <summary>The live signpost beside a file, as <see cref="Find"/> reads it.</summary>
    static bool Beside(string source, out Signpost signpost)
    {
        signpost = default;
        string path = PathOf(source);
        string text;
        try
        {
            if (!File.Exists(path)) return false;
            text = File.ReadAllText(path, Encoding.UTF8);
        }
        catch (Exception error) when (error is IOException || error is UnauthorizedAccessException)
        {
            return false;
        }
        return TryRead(text, out signpost) && signpost.LiveAt(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds());
    }

    /// <summary>
    /// A signpost's text read back: its version line, then `holder`, `address 127.0.0.1:port`,
    /// `session` as sixteen lower-case hexadecimal digits and `expires`, one to a line. False when a
    /// line is missing or says something a signpost does not.
    /// </summary>
    public static bool TryRead(string text, out Signpost signpost)
    {
        signpost = default;
        string[] lines = text.Replace("\r\n", "\n").Split('\n');
        if (lines.Length == 0 || lines[0] != VersionLine) return false;
        string holder = null, session = null;
        int port = -1;
        long expires = -1;
        for (int i = 1; i < lines.Length; i++)
        {
            string line = lines[i];
            if (line.Length == 0) continue;
            if (line.StartsWith("holder ", StringComparison.Ordinal)) holder = line.Substring(7);
            else if (line.StartsWith("address 127.0.0.1:", StringComparison.Ordinal))
            {
                if (!int.TryParse(line.AsSpan(18), NumberStyles.None, CultureInfo.InvariantCulture, out port) || port > 65535) return false;
            }
            else if (line.StartsWith("session ", StringComparison.Ordinal))
            {
                session = line.Substring(8);
                if (!IsSession(session)) return false;
            }
            else if (line.StartsWith("expires ", StringComparison.Ordinal))
            {
                if (!long.TryParse(line.AsSpan(8), NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out expires)) return false;
            }
            else return false;
        }
        if (holder == null || port < 0 || session == null || expires < 0) return false;
        signpost = new Signpost(holder, port, session, expires);
        return true;
    }

    /// <summary>The signpost as its file says it, the inverse of <see cref="TryRead"/>, with no key in it.</summary>
    public string Text()
    {
        var b = new StringBuilder();
        b.Append(VersionLine).Append('\n');
        b.Append("holder ").Append(Holder).Append('\n');
        b.Append("address 127.0.0.1:").Append(Port.ToString(CultureInfo.InvariantCulture)).Append('\n');
        b.Append("session ").Append(Session).Append('\n');
        b.Append("expires ").Append(Expires.ToString(CultureInfo.InvariantCulture)).Append('\n');
        return b.ToString();
    }

    // Sixteen lower-case hexadecimal digits, as a session's id is.
    static bool IsSession(string session) => session != null && session.Length == 16 && Hex(session) != null;

    // Pairs of lower-case hexadecimal digits as bytes, or null.
    static byte[] Hex(string digits)
    {
        if (digits.Length % 2 != 0) return null;
        var bytes = new byte[digits.Length / 2];
        for (int i = 0; i < bytes.Length; i++)
        {
            int high = Digit(digits[2 * i]), low = Digit(digits[2 * i + 1]);
            if (high < 0 || low < 0) return null;
            bytes[i] = (byte)(high * 16 + low);
        }
        return bytes;
    }

    static int Digit(char c) => c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : -1;
}
