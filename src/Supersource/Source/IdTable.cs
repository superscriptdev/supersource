using System;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace Supersource;

/// <summary>
/// A table with one entry for each id a source has handed out, held in pages of
/// <see cref="PageSize"/> ids. A page none of whose ids holds a node is the one empty page every
/// such page of the table shares, so a source whose edits used many ids and keeps few of them takes
/// memory for the pages its nodes are in. A source keeps the ids of its deleted nodes for good, and
/// the live ones gather in runs, so most of a long-edited source's pages are empty.
///
/// An entry is read and written through the indexer as an array's is. Only an id whose page has
/// been taken with <see cref="Take"/> may be written, since a write to the empty page would show in
/// every id that shares it: <see cref="Source.Take"/> takes the page of an id before it is given a
/// node, and every other write is to an id that holds or held one.
/// </summary>
public sealed class IdTable<T> where T : struct
{
    public const int PageBits = 8;
    public const int PageSize = 1 << PageBits;
    const int Mask = PageSize - 1;

    readonly T[] empty;
    readonly T[][] pages;

    IdTable(T[] empty, T[][] pages)
    {
        this.empty = empty;
        this.pages = pages;
    }

    /// <summary>A table with room for at least <paramref name="ids"/> ids, every page empty.</summary>
    public static IdTable<T> Create(long ids)
    {
        T[] empty = new T[PageSize];
        T[][] pages = new T[PageCount(ids)][];
        Array.Fill(pages, empty);
        return new IdTable<T>(empty, pages);
    }

    static int PageCount(long ids)
    {
        long count = (Math.Max(ids, 1) + Mask) >> PageBits;
        return checked((int)count);
    }

    /// <summary>How many ids the table has room for.</summary>
    public long Length
    {
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        get { return (long)pages.Length << PageBits; }
    }

    /// <summary>The entry of an id. An id past <see cref="Length"/> throws, as an array's does.</summary>
    public ref T this[long id]
    {
        [MethodImpl(MethodImplOptions.AggressiveInlining)]
        get
        {
            T[] page = pages[id >> PageBits];
            return ref Unsafe.Add(ref MemoryMarshal.GetArrayDataReference(page), (int)(id & Mask));
        }
    }

    /// <summary>
    /// A table with room for at least <paramref name="ids"/> ids, sharing this one's pages. It is a
    /// new table, as a resized array is a new array, so whatever keys on the table sees the change.
    /// </summary>
    public IdTable<T> Grown(long ids)
    {
        T[][] more = new T[PageCount(ids)][];
        Array.Copy(pages, more, pages.Length);
        Array.Fill(more, empty, pages.Length, more.Length - pages.Length);
        return new IdTable<T>(empty, more);
    }

    /// <summary>Gives the page of an id entries of its own, so the id can be written.</summary>
    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public void Take(long id)
    {
        ref T[] page = ref pages[id >> PageBits];
        if (ReferenceEquals(page, empty))
        {
            page = new T[PageSize];
        }
    }

    /// <summary>Whether the page holding an id has entries of its own: false for a page no node has used.</summary>
    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public bool Holds(long id)
    {
        return !ReferenceEquals(pages[id >> PageBits], empty);
    }

    /// <summary>The first id of the page after the one holding <paramref name="id"/>.</summary>
    [MethodImpl(MethodImplOptions.AggressiveInlining)]
    public static long NextPage(long id)
    {
        return (id | Mask) + 1;
    }

    /// <summary>How many pages have entries of their own: the table's memory, in pages.</summary>
    public int PagesHeld()
    {
        int held = 0;
        for (int p = 0; p < pages.Length; p++)
        {
            if (!ReferenceEquals(pages[p], empty)) held++;
        }
        return held;
    }

    /// <summary>Every entry back to its default, visiting only the pages with entries of their own, which it keeps.</summary>
    public void Clear()
    {
        for (int p = 0; p < pages.Length; p++)
        {
            if (!ReferenceEquals(pages[p], empty))
            {
                Array.Clear(pages[p]);
            }
        }
    }

    /// <summary>
    /// Whether the empty page is still empty. A write to an id whose page was never taken lands
    /// there, and every id that shares the page would read it, so the tests check this.
    /// </summary>
    public bool EmptyPageIsEmpty()
    {
        ReadOnlySpan<byte> bytes = MemoryMarshal.AsBytes(new ReadOnlySpan<T>(empty));
        return bytes.IndexOfAnyExcept((byte)0) < 0;
    }
}
