using System;
using System.Collections.Generic;
using Supersource.Format;
using Supersource.Kinds;

namespace Supersource.Cli;

/// <summary>
/// `graft`: some subtrees of one state of a source written into another state of it, under the ids
/// they have where they come from. Each node named is the root of one: where the state it comes from
/// holds it, its subtree there replaces the one here, or is added under the same parent after the
/// nearest sibling both hold; where it does not, the one here is deleted. Everything else stays as
/// it is here.
///
/// So a part of a working file goes onto its last commit with the same ids, and a reference that
/// another source makes to it by id means the same in the commit as in the file. Nothing is written
/// when an id the graft brings already names another node here, when a parent is missing, or when a
/// reference would dangle afterwards: a grafted node naming one only the other state has, or a node
/// that stays naming one the graft took away.
/// </summary>
public static class Graft
{
    public const string UsageLine =
        "  graft <into> <from> <out> <n>...     write <into> to <out> with the subtrees under each n as <from> has them, under the same ids";

    public static int Run(string[] args)
    {
        if (args.Length < 5) return Usage();
        string intoPath = args[1], fromPath = args[2], outPath = args[3];
        var roots = new List<NodeId>();
        for (int i = 4; i < args.Length; i++) roots.Add(Program.ParseNode(args[i]));

        SourceFile into = SourceRead.FromFile(intoPath);
        SourceFile from = SourceRead.FromFile(fromPath);
        try
        {
            if (into.Src.Identity != from.Src.Identity)
            {
                Console.Error.WriteLine("graft refused: these are two sources, not two states of one: "
                    + into.Src.Identity + " and " + from.Src.Identity);
                return 3;
            }

            SourceFile result = SourceFile.Clone(in into);
            Declaring.Seed(ref result.Table, in from.Table);
            KindRemap.Apply(ref from.Src, in from.Table, ref result.Table);

            var problems = new List<string>();
            for (int a = 0; a < roots.Count; a++)
            {
                if (!result.Src.IsLive(roots[a]) && !from.Src.IsLive(roots[a]))
                    problems.Add(roots[a] + " is in neither state");
                for (int b = 0; b < roots.Count; b++)
                {
                    if (a == b) continue;
                    if (roots[a] == roots[b] && a < b) problems.Add(roots[a] + " is named twice");
                    else if (Inside(in from.Src, roots[b], roots[a]) || Inside(in result.Src, roots[b], roots[a]))
                        problems.Add(roots[b] + " is inside " + roots[a] + ", which brings it along");
                }
            }
            if (Refused(problems)) return 3;

            var brought = new HashSet<long>();
            var taken = new HashSet<long>();
            var said = new List<string>();
            foreach (NodeId root in roots)
            {
                bool here = result.Src.IsLive(root);
                bool there = from.Src.IsLive(root);
                int was = 0;
                if (here)
                {
                    foreach (long id in Subtree(in result.Src, root)) { taken.Add(id); was++; }
                    SourceBuild.Delete(ref result.Src, root);
                }
                if (!there)
                {
                    said.Add(root + " deleted, " + was + " node(s)");
                    continue;
                }

                NodeId parent = SourceWalk.Parent(in from.Src, root);
                if (parent.IsNone || !result.Src.IsLive(parent))
                {
                    problems.Add(root + " sits under " + parent + ", which this state does not hold");
                    continue;
                }
                Removed captured = SourceBuild.Capture(in from.Src, root);
                if (!captured.Whole)
                {
                    problems.Add(root + " holds a payload too large to copy");
                    continue;
                }
                bool free = true;
                foreach (RemovedNode node in captured.Nodes)
                {
                    if (result.Src.IsLive(node.Id))
                    {
                        problems.Add(node.Id + " under " + root + " names another node in this state");
                        free = false;
                        break;
                    }
                }
                if (!free) continue;

                int index = After(in from.Src, in result.Src, root, parent);
                SourceBuild.Restore(ref result.Src, captured);
                SourceBuild.InsertChild(ref result.Src, parent, index, root);
                foreach (RemovedNode node in captured.Nodes)
                {
                    brought.Add(node.Id.Index);
                    taken.Remove(node.Id.Index);
                }
                said.Add(root + (here ? " replaced, " : " added, ") + captured.Nodes.Length + " node(s)");
            }
            if (Refused(problems)) return 3;

            // What the grafted nodes name has to be here, and what was taken away named by nothing
            // that stays. A reference that dangled where it came from may dangle here too.
            foreach (long id in brought)
            {
                NodeId node = new NodeId(id);
                foreach (Ref edge in SourceWalk.References(in result.Src, node))
                {
                    if (edge.Target.IsNone || result.Src.IsLive(edge.Target)) continue;
                    if (!from.Src.IsLive(edge.Target)) continue;
                    problems.Add(node + " names " + edge.Target + ", which this state does not hold");
                }
            }
            if (taken.Count > 0)
            {
                for (long i = 0; i < result.Src.NodeCount; i++)
                {
                    NodeId node = new NodeId(i);
                    if (!result.Src.IsLive(node)) continue;
                    foreach (Ref edge in SourceWalk.References(in result.Src, node))
                    {
                        if (edge.Target.IsSome && taken.Contains(edge.Target.Index))
                            problems.Add(node + " names " + edge.Target + ", which the graft takes away");
                    }
                }
            }
            if (Refused(problems)) return 3;

            SourceWrite.ToFile(in result, outPath);
            foreach (string line in said) Console.WriteLine(line);
            return 0;
        }
        finally
        {
            SourceFile.Close(ref into);
            SourceFile.Close(ref from);
        }
    }

    static int Usage()
    {
        Console.Error.WriteLine("usage: graft <into.ss> <from.ss> <out.ss> <n>...");
        return 1;
    }

    static bool Refused(List<string> problems)
    {
        if (problems.Count == 0) return false;
        Console.Error.WriteLine("graft refused, nothing written:");
        int shown = Math.Min(problems.Count, 20);
        for (int i = 0; i < shown; i++) Console.Error.WriteLine("  " + problems[i]);
        if (problems.Count > shown) Console.Error.WriteLine("  and " + (problems.Count - shown) + " more");
        return true;
    }

    /// <summary>Whether <paramref name="node"/> lies strictly under <paramref name="root"/> in this state.</summary>
    static bool Inside(in Source src, NodeId node, NodeId root)
    {
        if (!src.IsLive(node) || !src.IsLive(root)) return false;
        for (NodeId at = SourceWalk.Parent(in src, node); at.IsSome; at = SourceWalk.Parent(in src, at))
        {
            if (at == root) return true;
        }
        return false;
    }

    /// <summary>The live subtree under a root, root first.</summary>
    static List<long> Subtree(in Source src, NodeId root)
    {
        var found = new List<long>();
        var stack = new Stack<long>();
        stack.Push(root.Index);
        while (stack.Count > 0)
        {
            long id = stack.Pop();
            found.Add(id);
            foreach (long child in SourceWalk.Children(in src, new NodeId(id))) stack.Push(child);
        }
        return found;
    }

    /// <summary>
    /// Where the root goes among the parent's children here: after the nearest sibling before it
    /// where it comes from that sits under the same parent here, or first.
    /// </summary>
    static int After(in Source from, in Source here, NodeId root, NodeId parent)
    {
        ReadOnlySpan<long> siblings = SourceWalk.Children(in from, parent);
        int at = SourceWalk.IndexInParent(in from, root);
        for (int i = at - 1; i >= 0; i--)
        {
            NodeId sibling = new NodeId(siblings[i]);
            if (here.IsLive(sibling) && SourceWalk.Parent(in here, sibling) == parent)
                return SourceWalk.IndexInParent(in here, sibling) + 1;
        }
        return 0;
    }
}
