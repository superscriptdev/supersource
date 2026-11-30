using System;
using System.Globalization;
using System.IO;
using System.Text;

namespace Supersource.Seam;

/// <summary>
/// The lease a server keeps beside a source's file while it holds the source (Quire
/// docs/sessions.md, "Outside tools write through the session"): who holds it, the loopback port
/// its server listens on, the token a tool sends, and when it ends unless renewed, in Unix
/// milliseconds. An expired lease is ignored, so a server that stops holds the file for no longer
/// than the expiry. The holder is text a person reads, and the format gives it no meaning.
/// </summary>
public readonly record struct Lease(string Holder, int Port, byte[] Token, long Expires)
{
    /// <summary>The lease file's first line, which names its version.</summary>
    public const string VersionLine = "superscript-lease 1";

    /// <summary>The source a folder project keeps its own data in, at its root.</summary>
    public const string ProjectSource = "project.ss";

    /// <summary>
    /// The source's path inside its project's folder, with `/` between its parts, when the lease is
    /// a live project's (Quire docs/live-project.md, phase 1): a tool then names the source in each
    /// ask and write. Null for the lease of one source, beside its file.
    /// </summary>
    public string Source { get; init; }

    /// <summary>
    /// The folder the lease is in, which a path the session names, such as the file of a source's
    /// last good state, is inside. Null for a lease read from text alone.
    /// </summary>
    public string Folder { get; init; }

    /// <summary>Where the lease of a source's file is: beside it, named for it.</summary>
    public static string PathOf(string source) => source + ".lease";

    /// <summary>Whether the lease still holds at a moment, in Unix milliseconds.</summary>
    public bool LiveAt(long now) => Expires > now;

    /// <summary>
    // The loopback ports this process listens on, so a lease naming one is the process's own.
    static readonly System.Collections.Concurrent.ConcurrentDictionary<int, bool> own = new();

    /// <summary>
    /// Notes that this process listens on a port, as a program's listener does once it starts. A
    /// lease giving that port is the process's own, so a program that hosts a live project reads
    /// its sources' files as a program in no project does, and never waits on its own answer.
    /// </summary>
    public static void Listening(int port) => own[port] = true;

    /// The live lease that holds a source: the lease beside its file, which a server of that one
    /// source or a live project of that one file keeps, or else the lease of the live project its
    /// folder is in, beside the `project.ss` of the nearest folder above it that holds one. False
    /// when neither is there, cannot be read, is of another version, or has expired, and when the
    /// lease is this process's own (<see cref="Listening"/>).
    /// </summary>
    public static bool Find(string source, out Lease lease)
    {
        if (!Found(source, out lease)) return false;
        if (!own.ContainsKey(lease.Port)) return true;
        lease = default;
        return false;
    }

    /// <summary>
    /// Whether the live lease that holds a source is this process's own: the process hosts the
    /// project, saves each source it holds after every change, and so reads the files as they are.
    /// </summary>
    public static bool HeldHere(string source) => Found(source, out Lease lease) && own.ContainsKey(lease.Port);

    static bool Found(string source, out Lease lease)
    {
        lease = default;
        string full;
        try { full = Path.GetFullPath(source); }
        catch (Exception error) when (error is ArgumentException || error is NotSupportedException || error is PathTooLongException) { return false; }
        if (Beside(source, out lease))
        {
            lease = lease with { Folder = Path.GetDirectoryName(full) };
            // The lease beside a project's own source is the whole project's.
            if (string.Equals(Path.GetFileName(source), ProjectSource, StringComparison.Ordinal))
                lease = lease with { Source = ProjectSource };
            return true;
        }
        for (string dir = Path.GetDirectoryName(full); dir != null; dir = Path.GetDirectoryName(dir))
        {
            string project = Path.Combine(dir, ProjectSource);
            if (!File.Exists(project)) continue;
            if (!Beside(project, out lease)) return false;
            lease = lease with { Source = Path.GetRelativePath(dir, full).Replace('\\', '/'), Folder = dir };
            return true;
        }
        return false;
    }

    /// <summary>The live lease beside a file, as <see cref="Find"/> reads it.</summary>
    static bool Beside(string source, out Lease lease)
    {
        lease = default;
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
        return TryRead(text, out lease) && lease.LiveAt(DateTimeOffset.UtcNow.ToUnixTimeMilliseconds());
    }

    /// <summary>
    /// A lease file's text read back: its version line, then `holder`, `address 127.0.0.1:port`,
    /// `token` in lower-case hexadecimal and `expires`, one to a line. False when a line is missing
    /// or says something a lease does not.
    /// </summary>
    public static bool TryRead(string text, out Lease lease)
    {
        lease = default;
        string[] lines = text.Replace("\r\n", "\n").Split('\n');
        if (lines.Length == 0 || lines[0] != VersionLine) return false;
        string holder = null;
        int port = -1;
        byte[] token = null;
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
            else if (line.StartsWith("token ", StringComparison.Ordinal))
            {
                token = Hex(line.Substring(6));
                if (token == null) return false;
            }
            else if (line.StartsWith("expires ", StringComparison.Ordinal))
            {
                if (!long.TryParse(line.AsSpan(8), NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out expires)) return false;
            }
            else return false;
        }
        if (holder == null || port < 0 || token == null || expires < 0) return false;
        lease = new Lease(holder, port, token, expires);
        return true;
    }

    /// <summary>The lease as its file says it, the inverse of <see cref="TryRead"/>.</summary>
    public string Text()
    {
        var b = new StringBuilder();
        b.Append(VersionLine).Append('\n');
        b.Append("holder ").Append(Holder).Append('\n');
        b.Append("address 127.0.0.1:").Append(Port.ToString(CultureInfo.InvariantCulture)).Append('\n');
        b.Append("token ").Append(Convert.ToHexString(Token).ToLowerInvariant()).Append('\n');
        b.Append("expires ").Append(Expires.ToString(CultureInfo.InvariantCulture)).Append('\n');
        return b.ToString();
    }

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
