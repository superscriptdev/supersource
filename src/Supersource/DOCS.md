# The C# library

This library and its command line read and write the format of majors 4 to 7, which came before version 1.0 of
[the format](../../FORMAT.md). A file of one is no file of the other. Paths on this page start at the folder with
`Supersource.slnx`, and the words are in the [VOCABULARY.md](VOCABULARY.md) beside it.

Supersource is a file format for graphs, and a filesystem for what is stored in them. A file
holds one source: nodes with an identity, a kind, a payload, ordered children and typed
references to other nodes, together with the schemas that say how each kind's bytes read. It
stores state. It keeps no history and does no version control; an application that wants
either builds it on top.

What a node means belongs to whoever defines its kind. A source could hold a document, a
dataset, a scene, a program, or a project combining several kinds of content, and the format
treats them all the same way: it can store, walk, check, compare and merge any of them, and
it never needs the software that defined a kind to do so.

Node identity lasts for the life of the source. Changing a node's payload, kind or position
leaves every reference to it intact, so an editor can keep a comment attached to a paragraph
while its text changes, and a build tool can record which input a generated part came from.

This repository provides the format implementation and a command-line tool, in .NET 10 with
no external dependencies. It supports stream-based I/O, memory-mapped payloads, incremental
saves when edits can be appended, structural diff and three-way merge.

## Getting started

```bash
dotnet build Supersource.slnx
dotnet test  Supersource.slnx
dotnet run --project src/Supersource.Cli -c Release -- cat tests/fixtures/vec.ss
```

```
source 00000000000000030000000000000003
39 slots, 16 live

module  "math"   n0
  f32  "f32"   n1
  intrinsic  "add"   n2
  module  "vec"   n3
    function  "add"   n4
      parameter  "a"   n5
        --has-type--> n1
      parameter  "b"   n6
        --has-type--> n1
      result   n7
        --has-type--> n1
      body   n8
        return   n9
          call   n10
            --calls--> n2
            use   n11
              --references--> n5
            use   n12
              --references--> n6
    doc  "sums two numbers"   n13
      --about--> n4
```

The CLI prints this from the embedded schemas alone; it knows nothing else about these kinds. The
23 ids that are not live belonged to nodes this source deleted; their ids are never given out
again.

```bash
dotnet run --project src/Supersource.Cli -c Release -- stat tests/fixtures/vec.ss
```

```
nodes            16 live, 23 deleted
kinds            12 named, 12 known by their label alone
relations        5 named, 5 known by their label alone

uninterpretable  0  0.0%  no embedded schema
opaque interior  0  0.0%  declared
opaque payload   0  0.0%  declared

payload bytes    62, 0 opaque (0%)
unread sections  0
```

A kind or relation known by its label alone has an identity made from that label, as every one a
major-5 file names has and every one a C# library has not renamed. The fixtures were authored by kind
libraries outside this repository; see [Fixture provenance](#fixture-provenance).

## Terms

[VOCABULARY.md](VOCABULARY.md) defines every word this reference uses, one meaning each.

## The model

A node's payload holds its own content. Its children are what it contains, in order. Its
references record relationships that can cross the containment tree.

```text
document
  paragraph n1  "The west entrance"
  image     n2  <image bytes>
  comment   n3  "Check this description"
    --about--> n1
```

The paragraph, image and comment are children of the document. The `about` reference records
which node the comment concerns. Keeping `n1` while changing its text preserves that link. The
application decides whether paragraphs, sentences or some other unit get identities of their own.

### Containment and references

Containment is a tree: a contained node has one parent, and children are ordered. The root has
no parent. A child index that names no node is corruption.

References form a graph over the tree. A reference carries a relation and a target, or no
target: an **unbound** reference, whose edge data is its label: what it is waiting for, such as
a name. A bound reference whose target was deleted is **dangling**. Both are valid states of a
source, and a reader can say which a reference is in (`SourceWalk.StateOf` → `RefState`: bound,
unbound, dangling, or out of range, which only a damaged file holds).

A reference can carry **edge data**: bytes that say which part of its target it addresses, such
as a pixel within an image or a range within a text. The relation's schema declares their format.

`Backrefs` indexes references by target, to answer what points at a node. It is derived from the
stored edges and can be rebuilt from them.

### Identity

A `NodeId` names a node for the life of its source: a 64-bit value biased by one, so that
`default` means none. **Deletion means gone.** A deleted node and its subtree leave the source;
the source keeps its **next id** and never reuses one, so an id names one node or none, ever.
References into a deleted node are left as they were, and dangle.

A source has a `SourceId`, minted when it is created. It survives moving, renaming and copying
the file, so a copied file is the same source until an application gives it a new identity
(`SourceBuild.MintIdentity`). A reference into another source names that identity and a node in
it; see [References into other sources](#references-into-other-sources).

## Kinds and schemas

A kind is known by its **identity**: the `SourceId` of the library that declares it and a number
there, which the library states. Its name is a **label** every file carries beside the identity,
so two libraries can both define `table`, and two nested modules of one source can, without
colliding. Renaming a kind changes its label and keeps the kind: a program with the library shows
the new name, a program without it shows the label the file carries, and the next write by a
program with the library carries the new label. A relation is known the same way. The defining
library is a source like any other; declaring kinds into it is what makes it a **kind library**.

A name can also stand for a kind: `new QualifiedName(library, "table")` is the identity made from
the name, and stands for the kind the library calls `table`. A table that holds the library finds
the kind it states for that name, and one that does not keeps the made identity. A file written
before major 6 names its kinds so, and reads as the identities its libraries state.

A library written in C#, as the language's code and standard kinds are, gives each kind the
identity made from the name it was first given, so every file written before major 6 already holds
it. A kind renamed there is `QualifiedName.Renamed(library, first, name)`: the identity of its first
name with its new label, which files written before the rename hold. A library written as text
states each kind's number: the node of its declaration.

A kind's **schema** says what a reader without the kind's software can know about its nodes: its
structural facts and how its payload reads. A relation's schema says how its edge data reads.
Schemas describe; they do not constrain. Nothing in a schema says which children a node may have
or which relations its links use: a link of any relation may leave a piece of any kind, and what
may go inside or point at what is a check in the family's own code.

| `StructuralFact` | what it tells a reader |
|---|---|
| `InteriorOpaque` | the interior is bytes to keep, not structure to walk, and that is declared |
| `ChildOrderSignificant` | sibling order means something, so diff and merge keep it |
| `Annotation` | nodes of this kind annotate their parent |
| `EditingOnly` | nodes of this kind matter while the source is edited, as comments, guides and notes do, and a build for people who only use the source leaves them out |

Which kinds are declarations and which open a scope is a language's knowledge of its own kinds,
not the format's. Files written before major 5 carried those as fact bits 0 and 1; a reader drops
them.

### Payload formats

A payload format says how a kind's payload bytes, or a relation's edge data, read:

| form | the bytes are |
|---|---|
| `none` | absent |
| `opaque` | present, and undescribed |
| `text` | UTF-8 |
| `text after` *header* | a fixed header, then UTF-8 |
| `one` *T* | exactly one element |
| `many` *T* [`after` *header*] | an optional fixed header, then any number of elements |

An element *T* is either only sized (a reader can count elements but not look inside them), or
described by **fields**: named scalars at offsets, each with an optional fixed repeat. Scalars are
`i8` `i16` `i32` `i64` `u8` `u16` `u32` `u64` `f16` `f32` `f64` `bool`, little-endian. A header is
an element of the same shape. So a vertex buffer can be `many {position f32×3 @0, visible bool @12}
16`, and a reader that has never heard of vertices can still address the fourth position.

A format is stated once, in the schema; a node stores only its bytes. When a format fixes the
length — `none`, or `one` *T* — the file does not store it either.

### What a field means

A field can say what its bytes mean beyond where they lie (`FieldMeaning`), each part optional:

| part | what a reader without the kind's software can do with it |
|---|---|
| its **identity**, the source that declares the field and its node there | match a stored field to the code's after a rename, and tell a field declared again under an old name from the one it replaced |
| **within**, the identities of the record fields it lies inside, outermost first | tell `position.x` from `normal.x`, two fields of one record type, however their holders are renamed or reordered |
| **normalised**: a `u8` or `u16` stands for 0 to 1, an `i8` or `i16` for -1 to 1 | read a colour channel as `unorm8` and convert it exactly, 255 to 1.0 |
| **choices**, the named values it holds, each with its identity | show `Multiply` where the bytes hold 1, and match a choice by identity when the list was reordered |
| a **default**, the bytes it takes when it is missing | fill a field that a newer shape added and an older file lacks |
| a **least** and a **greatest** value | report a value outside them |

A `many` format after a header can also name the header's fields that hold its **dimensions**, so
its elements form a grid read row by row: `many {rgba unorm8×4 @0} 4 by (width, height) after
{width i32 @0, height i32 @4} 8`. The rule `payload-matches-the-schema` reports a value none of a
field's choices names, a value outside its range and a grid whose elements are not its dimensions
multiplied. A field's description, its unit and how a kind looks stay with the kind's software.

### Embedded schemas

Every file carries the schemas of the kinds and relations it names, in its `Schemas` section, so
it reads alone: a reader with none of the libraries that defined its kinds can still walk, check,
diff and merge it. A kind library's file also carries the schemas of the kinds it declares itself
— those whose library is the source's own identity — whether or not any node uses them yet, and of
the relations it declares, whether or not any link uses them. A file names any other relation only
when one of its links uses it.

A kind with no schema is **uninterpretable**: its nodes still read, round-trip and can be edited,
but a reader knows nothing about their bytes. The `every-kind-is-interpretable` rule reports them.

## References into other sources

A reference into another source is two nodes the application places, the way a filesystem holds
links among files:

* a **`dependency`** holds another source's address once: its `SourceId`, the content hash of the
  version it is pinned to, and a locator — a hint where to fetch it. Its payload is `text after
  {source u8×16 @0, hash u8×32 @16} 48`, so the CLI shows it as the hex every tool prints, then
  the locator.
* an **`external-ref`** stands for one node in a dependency. Its payload is that node's id; its
  first reference, `of`, names the dependency.

Ordinary local edges point at external references, so a reference across sources is drawn
exactly like one within a source. However many references go into one version of a source, its
address is stored once, and repinning to a new version is one edit of the dependency's payload.
Two versions of one source are two dependencies. A foreign file that is not a source is a
dependency with no `SourceId`; one with no hash either is told apart by its locator.

`ExternalKinds` encodes and decodes both, finds or makes the dependency for an address
(`DependencyFor`), declares and retargets references. `Externals` queries them: what a source
depends on, which references are unpinned, and whether fetched bytes match a pin.

### Content hashes and pins

A source's **content hash** is a SHA-256 of its *state*: every live node by id, with its kind's
library and label, payload, children and references, then the schemas of the kinds and relations
in use, named rather than numbered (`SourceHash`). Two files that read as the same graph have the
same hash however they were saved — appended to or written in full, in this major or an older one.
The one exception is the relations a major-5 schema listed, which that file's hash covers and a
file of major 6 has no more, so a file rewritten at major 6 takes the hash of its graph without
them. A
**pin** is a content hash in a dependency: it names one exact version. The checksum is a
different thing, a digest of a file's bytes; see [Integrity](#integrity).

### Resolving across sources

`Workspace` holds several loaded sources and resolves references between them. `Workspace.Resolve`
finds the target source and node among those registered; a content hash, when present, selects
the version. Unpinned references can resolve, and the result says so. A missing source, a
missing version, a missing node and two registrations of one identity are explicit outcomes.
Fetching another source is the application's job; `Workspace.Add` takes the identity and hash the
loader supplies without checking them against the bytes.

A registration holds a copy of the `Source` struct, which carries array references and counts.
Editing a source replaces those arrays, so a registration made before an edit keeps answering
from the graph as it stood: a node added afterwards resolves as `NodeMissing`. `Reach` routes the
home source around this, taking the live source from its caller. For every other registered
source, `Workspace.IsStale` reports whether a registration has fallen behind and
`Workspace.Update` refreshes it in place, keeping the identity and hash the loader supplied.

## Rules

`SourceValidate` checks structural integrity: node indices, containment, run bounds. Rules check
what a structurally valid source may still fail. The caller chooses which to run and how severe
each is (`RuleSet`); reading a file runs none of them.

| rule | reports |
|---|---|
| `no-dangling-references` | bound references whose target is not live |
| `no-unbound-references` | references with no target |
| `every-kind-is-interpretable` | nodes whose kind has no schema |
| `payload-matches-the-schema` | payloads whose bytes do not read as their kind's format says |
| `edge-data-matches-the-relation` | edge data that does not read as its relation's format says |

`RelationCheck.Check` reports nodes whose kind has no schema, and unbound and dangling
references. A link of any relation passes, since a kind lists none.

## Edits, diff and merge

### Operations and the log

An edit is an `Operation`: `Insert`, `Delete`, `Move`, `ModifyValue`, `Splice`, `Wrap`, `Unwrap`,
`Reorder`, `Connect`, `Disconnect`, `Retype`. Each names nodes by id and carries what it needs to
be undone: a delete captures the subtree it removed (`Removed`), and undoing it restores that
subtree at the same ids. `Log.Do` applies an operation and records it; `SourceBuild` mutates
directly, without recording. A retype changes what a node is and keeps who it is: its id, its
payload, its children and everything pointing at it.

**A file holds a state, not the edits that produced it.** The log is session state, from when a
source was opened or created. A save that can append writes the entries since the previous save
as a journal; a full write folds them into the graph. Either way, reopening a file starts with an
empty log. Grouping edits, naming states and deciding what undo means belong to the application.

One operation carries at most 2 GB of new bytes, and its capture of what it replaced is limited
the same way: a payload larger than that is built, or changed, by several splices, whose offsets
are 64-bit. An operation that destroys more than 2 GB of one payload — replacing it, splicing that
much out, deleting a subtree that holds it — applies, saves and journals like any other, but is
`Uninvertible`: `Log.Undo` refuses it rather than restore something it could not keep.

`Log.Clone` copies the log with its undone suffix and cursor, which forking a source for draft
editing needs.

### Diff

`StructuralDiff` takes two states of one source and returns operations. There is no matching
step: node n12 in one is node n12 in the other, because ids are never reused. The two states must
share a `SourceId`, otherwise their ids are unrelated numbers.

* only in B → `Insert` at its id; only in A → `Delete`
* a different parent → `Move`; a different kind → `Retype`
* a different child order → `Reorder`, a semantic change only when the kind says
  `ChildOrderSignificant`
* different references → `Connect` / `Disconnect`

Inserted nodes exist before anything refers to them, moves precede deletion, and sibling order is
settled after membership changes. Tests apply each diff to its starting state and compare the
result with the target.

Payloads are compared by their declared format. `PayloadDiff` trims the common prefix and suffix
and describes what is left as a splice: text aligns to code points, elements to whole elements,
so a small change is a small operation. Whole-payload replacement is the fallback.

### Fingerprint

`TreeFingerprint.Of` answers a SHA-256 of a node and everything under it. Two states of a source
give a node the same fingerprint exactly when its tree reads the same in both, so history, version
control and a log learn in one comparison whether a function, a paragraph or a layer changed,
without knowing what it is. The tool reads a source and writes nothing into it, so the format
keeps no view of history.

Each node of the tree is hashed in order, parent before children and children in their order:

* the kind's identity, its library and its number there. Renaming a kind or a relation within its
  library changes only its label, so it changes no fingerprint, as renaming a function changes no
  caller
* the payload's length and its bytes as stored, read in windows, so two payloads that mean the same
  but are stored differently count as a change
* each reference in order: its relation's identity, whether its target is inside the tree, the
  target's place in the tree when inside and its id when outside, and the reference's own data
* the number of children, which closes the node

The ids of the tree's own nodes and the tree's place in its parent stay out. A part written again
as the same text, whose inner nodes have new ids, keeps its fingerprint, and so does a part moved
to another parent. A node that is not live in the state has none. `TreeFingerprint.OfChildren`
answers each direct child's, which is one pass over the source for its root.

### Merge

`Merge.Between` reconciles a common state with "ours" and "theirs", by node and by facet:
existence, kind, payload, containment, child order and references. It returns the merged source
and every decision it made (`MergeNote`: the node, the facet, how it was decided, and why). On a
conflict it keeps ours. Where both sides changed disjoint ranges of a text or an element array, it
keeps both. The merged source holds the merged state and nothing about how it was reached;
presenting and resolving the decisions is the caller's.

A delete takes everything beneath the node, so a delete of theirs over a node we changed, or
changed anything inside, does not stand: the node stays whole and the conflict is noted on it. What
they moved out of a node before they deleted it stays where they moved it.

A child keeps its place. One they added or moved follows the sibling it follows in theirs, or the
nearest one before it that is here, and goes first where none is. Where both sides added at the same
place, ours come first. Their reorder stands beside what either side added, and each added child
stays after the one it followed. Two different reorders of the same children conflict.

Where both sides took one child away and put something else in its place, they wrote two versions of
it. Two versions that read the same are one, and two different ones conflict. A child that is the
only one of its kind under its parent in every state, as a function's body is, stays the only one:
ours stands, theirs is left out with everything in it, and a reference to it names a node that is
gone. The same holds where they replaced it and we changed it. Among several of one kind, as the
layers of a picture are, both stay, ours first. A place means this where the parent's kind says
`ChildOrderSignificant`, and under a parent that holds one child in every state. The children of any
other parent are a collection, in which two new ones are two.

Both sides can give the same new id to different nodes. A node is new on a side when the side holds
it and the common state does not, wherever its id falls, since a session hands out ids in blocks
that may lie below the common state's count. The merge gives their new nodes fresh ids, in the
order of their ids, and remaps the references to them. One whose parent is not here goes last under
the root with its references, noted as unrepresentable. An id they handed out and deleted again holds
no node, so it has no counterpart. Kinds and relations are matched by name, since each side has
its own table numbering. A structural merge does not establish that the result is valid by an
application's own rules.

### Graft

`graft <into> <from> <out> <n>...` writes one state of a source with some subtrees as another state of it has them, under
the ids they have there. Each node named is a root: where `from` holds it, its subtree there replaces the one in `into`, or
joins the same parent after the nearest sibling both hold. Where `from` does not hold it, the one in `into` is deleted.
Everything else is as `into` has it. So a working file's part goes onto an older state of the file with the ids it has, and
what names it by id means the same in both.

A graft lines up states that share their ids, so a node the two hold under one id is one node.
Nothing is written when an id the graft brings names another node in `into`, when a root's parent is not there, when a grafted
node names a node only `from` holds, or when a node that stays names one the graft takes away. The refusal lists each, and
naming the node it names as another root settles the third.

## Creating a source

```sh
dotnet run --project src/Supersource.Cli -- new doc.ss --root article --kinds prose.ss --label "On Formats"
```

`new` mints an identity, adds a root and writes the schemas the source uses. `--root` names a kind
seeded from the source given by `--kinds` by its label, or by `library-id/label` where two seeded
kinds share one, or else is a plain name that becomes a kind of the new source's own, with a text
payload: a source needs no other library's kind to start from. `new` names the kinds it seeded by
their labels, and each keeps the identity its library gave it.
`--identity` takes 32 hex digits instead of minting, for a library its consumers pin. `--label`
sets the root's payload and needs a root whose payload is text.

A source whose own kinds and relations other sources use is a **kind library**: its identity is
the library half of every kind it declares. A library such as `prose.ss` declares its kinds in
text, as Superscript's `kind` and `relation` declarations, and each write derives the schemas
from them. A library written in C# defines its kinds through `KindTable.DefineSchema` and
`DefineRelation`, as `ExternalKinds.Install` defines the format's own. A source writes the
schemas of its own kinds whether or not a node uses them, so a library needs no node for the
kinds it declares.

## Editing a source

The CLI edits a source with `put`, which reads back text as `cat` prints it and makes the
operations the text means. Each operation goes through `Log.Do`, so it keeps node ids and the
inverse data undo needs, and the save appends when it can. A tool that changes a source for its
own reasons, as the engine's `rename` and `comments` do, makes its operations through
`SourceChange` in the CLI's library, which opens, checks, saves and sends as `put` does.

### As text

`cat <file> [n]` prints the graph, or the subtree under one node, one line per node:

```text
source 36ed909f2cfffc8820f1b72c18152022
4 slots, 4 live

doc   n0
  table  {rows 2} [id, x, flag]   n1
    | 1, 1.5, true
    | 2, -2.25, false
  note  "check this row"   n2
    --row-of 1--> n1
  blob  <200 bytes>   n3
```

A node's line is its kind, its payload and its id. Its rows, references and children follow,
indented under it. The payload is written the way its kind's schema reads it:

| format | written |
|---|---|
| `text` | a string in double quotes, with JSON's escapes |
| `text after` *H* | the header, then the string |
| `one` *T* | the element: a bare value for one unnamed scalar, `{name value, …}` for named fields |
| `many` *T* [`after` *H*] | the header and the columns, `[id, x, flag]`, on the node's line, then one row per line under it, `\| 1, 1.5, true`, with values in the order the fields are declared |
| `many u8` | its bytes, `0x…` |
| `opaque` | its bytes, `0x…` |

A field repeated *n* times is `(a b c)`. A run of `u8` is hex, as an id or a digest prints.
Floats print so they read back exactly. A payload that does not read as its format says is
printed as its bytes, `0x…`. More than 64 such bytes print as `<N bytes>`, which `put` reads as
"keep it". A kind or relation whose local name two libraries share is printed qualified, as
`library-id/name`.

A reference is `--relation--> n12`, under the node it leaves from. Its edge data, read as its
relation's format says, comes before the arrow: `--row-of 1--> n1` addresses row 1 of `n1`. An
unbound reference is `--about--> unbound "label"`. One whose target was deleted is
`--about--> n7 (deleted)`.

`put <file> (<text-file> | - | --text <text>)` writes such text back. Each outermost line names a
node already in the source, by id, and the subtree under it becomes what the text says:

* A line with an id restates that node: its kind (a different one is a retype), its payload, its
  references, and where it sits, so a line moved is a node moved.
* A line without an id adds a node. Ending the line with `@name` instead of an id names the new
  node for references elsewhere in the same text: `--about--> @name`.
* A node in a restated subtree that the text leaves out is deleted, with everything under it.
  References to it are left dangling, as any deletion leaves them, and `put` says how many.
* A line `...` among a node's children stands for the children the text leaves out, which stay
  where they are. The lines before it go first and the lines after it go last, so a paragraph is
  added to the end of a document of thousands in four lines:

  ```text
  doc  n0
    ...
    paragraph  "First draft"
      --about--> n7
  ```

`put` knows the format's own kinds, so a reference into another source is written as `cat`
prints one: a `dependency` with the source's address, `{source …, hash …} "locator"`, and an
`external-ref` whose payload names the node there, `{node 42}`, with an `--of-->` reference to its
dependency. Ordinary references then point at the external reference.

Text that comes back as `cat` printed it is no change. A changed payload becomes the smallest
splice that makes it, so changing one row splices that row's bytes. A `source` line that names a
different source is refused, because its ids name that source's nodes. Kinds and relations are
named by their local name or, where two libraries share it, by `library-id/name`, as `cat` prints
them. `--kinds <source.ss>` seeds names from another source, so the text can make a node of a
kind the document has never held.

```sh
dotnet run --project src/Supersource.Cli -c Release -- cat source.ss n1 > n1.txt
dotnet run --project src/Supersource.Cli -c Release -- put source.ss n1.txt --dry-run
dotnet run --project src/Supersource.Cli -c Release -- put source.ss n1.txt --expect-hash <sha256-from-preview>
```

### Validation and saving

The CLI checks the source's structure before editing, applies the text in memory, then checks
the result's structure and the payload and edge formats of the nodes it touched. Incomplete
references are allowed. Text that does not read or check is discarded without saving, and `put`
names the line it could not read.

`--dry-run` goes through the same checks, prints the input's SHA-256 and the operations, and
leaves the file alone. `--expect-hash` refuses the edit if the file's hash has changed since. The
CLI also rechecks the file before saving in place with `SourceWrite.Replace`. These checks detect
a stale input; they do not isolate concurrent writers.

The root cannot be deleted or moved. Exit 1 means the text or its result was refused; exit 3 a
hash mismatch or a refused save; exit 2 a corrupt input or an I/O error. A pre-existing
`<file>.writing` sibling is preserved and refuses the save.

### Through an open session

While a session holds a source, its server keeps a signpost beside the file, `<file>.session`, so that a tool
writes through the session and never underneath it. The signpost is text, and carries no secret:

```
superscript-session 1
holder Ada's Super Studio
address 127.0.0.1:51234
session 3f9a0c1d22e4b6a8
expires 1764000000000
```

The holder is for a person to read, the address is the loopback port the server listens on, the
session is sixteen lower-case hexadecimal digits new each time a session starts, and the expiry is in
Unix milliseconds. The server renews it every few seconds, and a signpost past its expiry is
ignored, so a server that stops holds the file for no longer than that.

The key a tool sends is in the person's own folder, which only their login reads, in
`session-<session>.value`: 32 random bytes as hexadecimal digits, new each time the session
starts. A tool reads it from the place Super Studio keeps the person's settings,
`Superscript/settings/studio` in their local application data, and then from each window that
`superscript window start` runs on a copy of those settings, `superscript-windows/<name>/settings`
in their temporary folder (`Signpost.KeyFolders`). `SUPERSOURCE_SESSION_KEYS` names one folder in
their place, as a test does. A tool that finds a live signpost and no key it can read still goes
through the session, sending no key, and the session's admission answers it, so no tool writes
underneath a session it cannot join.

A project's signpost is `project.ss.session` at its folder, and a source with no `project.ss` above
it is a project of one file, whose signpost is beside it, `b.ss.session`. A verb that writes or
reads that file goes through its session as a folder's verbs do, and an agent's word of what it
read names the file's source whatever name the agent gave it (`Signpost.FileName`).

When `put`, `superscript write` or the engine's `rename` and `comments` find a live signpost, they
connect to its port and ask for the source as it stands. The session answers its revision and the
source as version 5 bytes,
whose next id starts a block of ids kept for this tool, so new nodes need no renumbering. The verb
edits that source in memory as it would edit the file, runs the same checks, and sends the
difference (`StructuralDiff`) as one journal entry, encoded as an appended save encodes it
(`JournalCodec`), with the kind and relation numbers of the source the session sent. The session
applies it at a revision, holds it as a proposal, or refuses it, with a sentence, and the verb says
which:

```
sent 2 edit(s) as 3 operation(s)
applied to the open session at revision 41, which writes the file when it saves
```

A write the session holds names the proposal and whom it was sent to, and a write a role turns into
a comment names the comment, the part it is on and whom it was sent to (`SeamAnswer`):

```
held by the open session as proposal 4, sent to Ada and the art team: the art team owns the folder
became a comment on n12, node n9, sent to Ada: Grace may only comment on the art folder
```

The file is the session's to save, so a verb that went through the session leaves it alone.
`--dry-run` sends nothing. `--expect-hash` names the file's bytes, which are not what the session
holds, so it is refused under a signpost. A kind or a relation the edit names that the session's source
does not hold yet, and a relation such a kind's schema uses, takes the next number after the
session's own, and travels beside the entry as a KindNames, a RelationNames and a Schemas section
holding only them, with the numbers they start from (`SeamEntry`). The session declares them in
that order before it applies the entry, and refuses a write whose numbers start anywhere but at
its own counts, since its kinds changed after the tool read it. `SeamEdit.Numbering` is that
reading for a session written in C#. A live signpost whose server cannot be reached refuses the edit as an I/O
error, since the file may be behind what the session shows.

The read verbs read through the session the same way: `cat`, and `superscript show` and `check`.
A source's dependencies are read from their files, since a pin names saved bytes.

The frames are the session's own. The engine's sockets
carry each send as one message with a four-byte little-endian length of its own before it, so a
tool sends each frame inside one such message, and reads the session's frames out of the messages
that arrive, keeping what has come until a frame is whole.

A write that finds no live signpost starts the project's session through `SeamEdit.Starting`, waits
for its signpost and goes through it, and an agent's read or word of who it is starts one without
waiting. Superscript's command line installs the starter, which starts the session server the
project names. With no starter, or a project that names no server, the verbs read and write the file.

`SeamEdit.Who` asks the session of a folder or a source who takes part: each participant's kind and
name, an agent's family, model and goal, the part in front of them, the part an agent last read and
the part each last changed with how long ago, their look and their role's badge, and every editor
they have open with its own presence (`SeamPerson`). It starts no session, and answers null when
none holds the project.

A tool names itself to the session as it writes. The command line writes as a tool, under the
verb's name. The MCP server writes as an agent, under the agent's own name (`AgentIdentity`), or
the name its client gave when it connected while the agent has none, and a process an MCP server
runs a call in reads that name from `SUPERSOURCE_AGENT`. The session
holds an agent's write for its person until her setting lets it write. The seam's code is
`Supersource.Seam`: `Signpost`, `SeamClient` for the frames, and `SeamEdit` for a verb's visit.

## What this repository is not

The format and its generic tools are open; applications and kind libraries built on them may be
open or closed. This repository does not provide a programming language, name resolution, a
standard library, domain kind libraries, importers or exporters, editors or rendering. Those are
built on Supersource, and the format knows nothing about them: no kind of theirs is the format's,
and no tool here writes a kind of its own into content.

It keeps no history and does no version control. Diff and merge compare and combine states; what
states were worth keeping, and who made them, is for what is built on top.

### APIs with no consumer in this tree

`StructuralDiff`, `Merge`, `RuleSet`, `RelationCheck` and `KindRemap` are CLI verbs; `PayloadDiff`
and `SourceCompact` serve diff, merge and `SourceFile.Clone`; `JournalCodec` serves appended saves.
**`KindRename`** — renaming a kind or relation across a file — has no verb and no caller. It is
kept and supported, but its contract has never met a second caller, so treat it as provisional.

## In-memory storage

```csharp
struct Node {                        // 48 bytes, asserted
    NodeId  Parent;                  // derived from the child runs when a file is read
    long    PayloadOffset;           // which blob segment, and where in it
    long    PayloadLength;           // 64-bit: one payload may be larger than an array
    KindId  Kind;                    // index into the kind table
    int ChildOffset, ChildCount;     // containment, ordered
    int RefOffset,   RefCount;       // typed references out
    NodeFlags Flags;                 // Live: the slot holds a node
}
```

Every kind uses the same layout, and payload bytes are stored apart from it, so storage code
preserves a node without understanding its content. Tests assert the size and field offsets.

`Source` is a table of nodes by id plus four arenas the runs point into: `Children`, `Refs`, `Blob`
and `EdgeData`. Growing a run past its capacity moves it to the end of its arena and abandons the
old span, so an arena carries a high-water mark rather than a live count; `SourceCompact` rebuilds
the arenas and keeps every id. A deleted node's slot is empty: no kind, no payload, no runs.

The tables by id, `Nodes`, `Capacities` and `NodeRevision`, are `IdTable`s: pages of 256 ids, where
every page none of whose ids holds a node is one shared empty page. A source edited for weeks has
handed out many more ids than it holds nodes, and its live nodes gather in runs, so it takes memory
for the pages its nodes are in. SuperGUI held about 160,000 nodes among 1.9 million ids on 30
November 2026, and reading it took 26 MB instead of 188 MB. An entry is read and written as
an array's is, and an id is written only once its page has entries of its own: adding a node and
reading a file take the page (`Source.Take`), `ReserveIds` makes room without taking pages, and
`EnsureNodeCapacity` takes every page below the room it makes. A walk over the live nodes,
`for (i = Source.NextLive(src, 0); i < src.NodeCount; i = Source.NextLive(src, i + 1))`, passes an
empty page whole, as reading, hashing, writing, validating and `Backrefs` do, so each costs in
proportion to the nodes.

The blob is segmented, so total payload storage can exceed one `byte[]`. A payload is addressed by
a 64-bit segment and offset and has a 64-bit length, so one payload has no size limit. An owned
payload larger than one chunk (`Source.ChunkBytes`, 1 GiB by default; not stored) is held in a
segment of its own as equal chunks. `SourceWalk.Payload` returns a payload as one span when it is
one run of memory (`SourceWalk.IsContiguous`); otherwise `ReadPayload` reads it in windows,
`OpenPayload` streams it, `SamePayload` compares two, and `SetPayload` takes a stream. Hashing,
rules, diff and merge read payloads in windows when they must.

A `Source` is a struct of references to arrays. Assigning it shares them; it is not a snapshot.

### Copying a loaded source

`SourceFile.Clone` makes an independent copy: graph, kind table, log and preserved unknown
sections. Node, kind and relation handles keep their meaning in the copy, which a write and a
read do not give, since a reloaded file interns its names in first-use order. The copy owns its
payload bytes and holds no mapping; because `SourceCompact` relocates the arenas, it carries no
saved-digest or append state, and saving it writes a complete file. It keeps the identity it
copied: two files with one identity are two copies of one source, which `Workspace` reports as an
`IdentityCollision` when both are registered.

## File format

```
magic "SSSRC\r\n\x1a"  ·  major (u16) · minor (u16)  ·  section count (u32)
sections, each:  id (u32) · length (u64) · bytes
```

| id | section | holds |
|---|---|---|
| 1 | `Identity` | the source's id (16 bytes), its root (svar), its next id (uvar) |
| 2 | `KindNames` | the kinds the file uses, each library id once, then each kind's number and label |
| 3 | `RelationNames` | the relations, the same way |
| 8 | `Schemas` | the schema of every kind and relation the file names, by name-table slot |
| 9 | `Meanings` | what the schemas' fields mean, by identity, when any schema says more than its layout |
| 4 | `Nodes` | the live nodes, in id order, as runs |
| 6 | `Checksum` | a SHA-256 of the other sections except journals |
| 7 | `Journal` | the operations appended since the previous saved state |

Id 5 was a history section; a reader skips it and a writer drops it. A reader uses section lengths
to skip sections it does not know and writes their bytes back unchanged, so an older reader keeps
what a newer compatible writer added. Sections may be stored in any order and are read in
dependency order: names, then schemas, then nodes.

Inside a section, counts and indices are variable-width. `Nodes` writes only live nodes, as runs of
consecutive ids (a gap from the last run, then a length), so deleted ids cost nothing. A node is
`uvar ((kindSlot+1) << 1 | explicitLength)`, the payload length only when its format does not fix
it, the payload, its children as deltas, and its references, each `uvar ((relationSlot+1) << 1 |
explicitLength)`, the target plus one (zero for unbound), and the edge data. No parent and no
flags are stored: a parent is read off its parent's child list, and everything written is live.

A name table is the libraries it names, each id once, then per name `uvar librarySlot · uvar
number · uvar labelLength · label`. The number is the identity's number in its library, and 0 for
an identity made from the label it carries.

`Schemas` is, per kind, its slot, its facts (u16) and its payload format; then, per relation with
edge data, its slot and format. A format is a form byte
(none 0, opaque 1, text 2, one 3, many 4, text after a header 5) followed by its elements; an
element is a size, a field count, and per field a name, a scalar byte, an offset and a repeat.

`Meanings` names each kind or relation by its identity rather than a slot, so a build of minor 0,
which keeps the section as bytes, may write the name tables in another order without breaking it.
An entry carries the first eight bytes of a SHA-256 of the format it extends as `Schemas` lays it
out, and a reader leaves out an entry whose format has changed since. Then come the grid's header
fields and, per field that means anything, its place, a byte of what follows, and those parts
(`MeaningsSection`). Each entry is framed by its length, so a reader skips what a later build adds
to one. The content hash adds, after the schemas, the entries of the kinds and relations the nodes
use, in the order it names them, and adds nothing for a source whose kinds mean nothing beyond
their layouts, so every other source keeps its hash.

### Streaming I/O

The reader and writer work through buffered streams rather than one array for the whole file, so
I/O buffering is bounded by individual reads; node metadata and owned payloads still take their
memory. Both need a seekable stream: a section's length is written before its content, so eight
bytes are left blank and filled in once the extent is known.

### A source in blocks

Major 7 cuts the nodes into blocks along the source's parts, so a program reads one part without the
rest. A part is a child of the root, as a declaration is of a module. Each part's subtree lies in a
block of its own, small parts share one, and the root with every node outside the parts lies in the
first. Each block holds its nodes as the `Nodes` section does, as runs of ids.

| Section | Holds |
|---|---|
| `Outline` (10) | each part's id, kind, label and block; the label is the part's payload when its kind holds text, as a declaration's name |
| `Block` (11), one for each block | the block's nodes, or a piece of one large payload |
| `Index` (12) | each block's place in the file, its length, the SHA-256 of its stored bytes, whether this copy holds it, how it is stored and its length decompressed, and for a piece, the block of its node, the node and which piece it is; then the hash of the header sections and the size of a piece |
| `Footer` (16), last | where the last index starts, so a reader that fetches by range finds it in one read from the end (`SourceRead.IndexAt`) |

**A payload larger than a block's share** (64 KiB) lies in pieces of its own, of the size the index
gives (`SourceFile.PieceBytes`, 4 MiB unless set), so a block of nodes written again never carries it
along and an edit to it saves only the pieces it changed. Its node's record keeps the length and
leaves the bytes to the pieces, which a block read alone reads with it. A payload larger than a chunk,
stored as it is in a mapped file, stays in the mapping in its pieces (`Source.AddPieces`), and an edit
to it copies one page into memory, as one in a file of major 6 does. Any other is placed in memory.

`SourceRead.FromBytes` reads a source in blocks whole. `SourceRead.OpenBlocks` reads its header
sections, outline and index alone, and `BlockedSource.ReadBlock` reads one block into the source,
answering `NotHeld` for a block the index marks as missing and `Damaged`, with nothing read, for one
whose bytes do not match its hash. A part read alone holds its subtree whole, and a reference out of
it names a node that is read with its own block. `SourceWrite.ToBlocks` writes major 7, and
`ToBytes` writes major 6 until every reader of sources reads 7 (`Spec_Blocks`).

**Saving appends what changed.** `SourceWrite.Replace` on a file in blocks appends each block whose
bytes the file does not hold yet, each header section that changed, and a new index, and then the
header counts the new sections. A block the file holds already stays where it is, found by its hash.
A reader takes the last copy of each section, and reads only the blocks the last index lists, so the
older copies are dead space. When the names the blocks refer to change, the save writes the file
whole in blocks, which drops the dead space too. A save cut short leaves the file as it was, since the
header counts the new sections only once they are on the disk.

**A partial copy is the same file with blocks missing.** `SourceWrite.ToBlocks(file, holds)` leaves
out the blocks `holds` refuses, and the index lists each with its length and hash, marked not held,
while the outline still names every part. Such a copy is read a block at a time, and `ReadBlock`
answers `NotHeld` for a block it lacks. `BlockedSource.BytesOf` gives a block's bytes from a copy
that holds it, and `SourceWrite.AppendBlock` appends them to one that lacks it, refusing bytes whose
hash is not the block's. A copy that holds every block is the whole source.

**How much a file describes itself is the author's choice.** Every file in blocks holds each kind's
and relation's shape hash (section 13, `ShapeHashes`), a SHA-256 of how its payload lays its data
out: its form, its element's and header's sizes, and each field's name, scalar, offset, count and
whether it stands for 0 to 1 (`ShapeHash.Of`). Two shapes with one hash lay their bytes out alike, so
a program whose own type hashes as the file's kind reads the bytes where they lie, and the reader of
sources in Superscript answers the same hash for a type's layout. Identities, choices, defaults,
ranges and facts are what matching, conversion and editing use, and stay out of it.
`SourceFile.Described` says what else a save holds, at one of four levels, each
holding everything the one before it holds:

| Level | The file holds | It suits |
|---|---|---|
| `Sealed` | the shape hashes | a build that ships with the program that reads it |
| `ByReference` | and a pin to the version of each kind library (section 14, `Pins`, from `SourceFile.LibraryVersions`) | the smallest file that programs of other versions open |
| `Shapes` | and the schemas and their meanings, so the file reads alone | editing and sharing, and the default |
| `Everything` | and each field's description and unit (section 15, `Descriptions`, from `SourceFile.Descriptions`) | an archive, or a file handed to anyone |

A reader checks each shape the file holds against its hash. It takes a shape the file holds only by
hash from a `ShapeSource`: the program's own kinds when they hash the same, or else the library at
the version the file pins, which `ShapeSource.Fetch` gets. A kind whose shape is found nowhere is
refused with `ShapeRefusedException`, which names it. The content hash covers the shapes, so one
graph saved at the four levels has one content hash. A save that leaves out a section the file
holds writes the file whole.

**A save takes three settings,** each a field of `SourceFile`: `Described`, the level above;
`Compression`, 0 for none and 1 the fastest to 9 the smallest, which deflates each block alone
(RFC 1951) when that makes it smaller, so a compressed file still reads a part at a time; and
`Compacted`, which writes the file whole with no dead space in place of appending. `SaveSettings`
holds the three together, with the presets `Editing` (Shapes, uncompressed, appended), `Sharing`
(Shapes, compressed, compacted) and `Smallest` (By reference, compressed at 9, compacted) as starting
points, and `SourceFile.Use` sets them. A reader checks a block's stored bytes against its hash
before it decompresses them, and refuses a block that claims more bytes than Deflate makes of it. The
payloads of a compressed block are copied into memory when it is read, so the patches over mapped
payloads apply to uncompressed files.

**Integrity is per block.** A file in blocks carries no `Checksum` section. Its index holds each
block's SHA-256 and one of the header sections, and the file's digest is the SHA-256 of its last
index, so a save that appends needs no pass over the whole file. `verify` checks every block the
index lists and the header.

### Builds

A build is a source of its own, made from an edited one for people who only read, play or run it.
`Builds.Make` copies the source and leaves out every node of a kind with the fact `EditingOnly`,
with what it contains and the edges into it, so comments, guides and notes stay with the edited
source. It calls a kind's `Builds.Export`, where the caller gives one, with each node of that kind,
so a picture can give its layers flattened into one. The build pins the exact state it was made
from with a dependency that its root reaches by `built-from` (`Builds.MadeFrom`), and saves Sealed
unless its settings say otherwise. Its identity follows from the edited source's, so one state
builds to one content hash.

### Memory-mapped payloads

`SourceRead.FromFile` maps the file and registers it as a blob segment, so a node's payload is a
place in the file rather than bytes copied out of it, until something reads it. A mapped payload
has no spare capacity, so the first edit moves it into a segment the source owns; the file is never
written through. A mapped payload larger than one chunk stays in the file when a splice keeps its
length: it gets a segment of its own with pages over the mapping (`Source.PageBytes`, 64 KiB unless
set), and a write copies only the pages it touches. So one pixel changed in a mapped picture of
gigabytes takes one page of memory (`Source.PatchedBytes`), and a save writes the payload as edited.
A splice that changes the length copies the payload into memory. Keep the mapping open while
payloads point into it and close it with
`SourceFile.Close`; `SourceCompact.Compact` copies payloads into memory the copy owns.

### Incremental saves

`SourceWrite.Replace` appends the logged edits since the last save as a `Journal` section when it
can, instead of rewriting the file, and updates the section count in the header. On read, `Nodes`
gives the saved graph and the journals are applied in file order. A journal entry carries only what
replay needs; a delete records the subtree it removed as inserts, so replay rebuilds it.

Before saving, `Replace` compares the digest it read with the file's current one, and refuses if the
file has changed underneath it. Appending also needs: a file already in the current major; a log
that continues forward from the saved position (undoing past it needs a full write); every change
since the save recorded in the log (edits through `SourceBuild` are not); and a kind table that has
not changed, since the name tables and schemas are not rewritten by an append. Otherwise `Replace`
writes the whole source beside the destination and replaces it. A full write folds the journals
into the graph and omits them.

### Integrity

The `Checksum` section holds a SHA-256 of the non-journal sections. `verify` recomputes it, which
catches what structural validation misses, such as altered payload bytes. Each journal carries a
digest of its own bytes, since updating a digest of the whole file would mean reading the whole
file; a file's digest is the checksum with each journal's folded in after it.

The checksum answers whether a file's bytes changed. The [content hash](#content-hashes-and-pins)
answers which state a source holds. They are different on purpose.

### Bytes from strangers

Reading any bytes is safe and costs what they justify. A file that does not read is reported as
corrupt and never crashes the reader (`Fuzz_Format`). Every count a section states, of names, runs,
children, references or bytes, is checked against what is left of the section before memory is
taken for it, so a small file that claims a billion nodes is refused at once. The one cost the bytes
do not bound is the table of ids, about a byte for every eight ids the file says it has handed out,
since a source edited for weeks holds far more ids than nodes. A source holds at most
2,147,483,647 ids (`Spec_ReadingBounds`).

### Versions

The format is at **major 6, minor 1**, whose `Meanings` section a build of minor 0 keeps as bytes. A file says minor 1 only
when it holds that section, so a file without it is written byte for byte as minor 0 wrote it. A minor version adds compatible sections; a major version
changes layout or interpretation in a way an older reader cannot safely preserve, and a reader
refuses a newer major. This build reads majors 1 to 7 and writes 6, and 7 through `ToBlocks`; `upgrade` rewrites a file in the
current major, keeping its content and identities.

Major 6 names each kind and relation by its identity, with its name as a label beside it, and its
schemas list no relations. Reading major 5 gives each name the identity made from it, which a table
holding its library resolves to the identity the library states, and keeps the relations its
schemas listed for the file's content hash alone.

Major 5 moved schemas from nodes into a section, stored each node once (no parent, no flags, no
dead slots, no length a format fixes), put the next id in the identity section, and put each
dependency's address in a node of its own. Reading major 4 converts: schema nodes become the
section, external references become node ids and shared dependencies.

### Compression

Payloads are stored uncompressed, which keeps them mappable and lets journals append without
recompressing anything. Compress a file for transport or archive and decompress it before opening.

## The command line

```bash
dotnet run --project src/Supersource.Cli -c Release -- <verb> <file> [args]
```

| verb | purpose |
|---|---|
| `cat [n]` | the graph, or the subtree under n, as text `put` reads back |
| `node <n>` | one node: its state, parent, payload, indexed references and child ids |
| `stat` | counts, payload sizes and how much of the source is interpretable |
| `find <kind\|any> [text] [--in <path>...]` | nodes of a kind, or of any, whose text holds some words whatever their case: the line that matched, the labels around the node and what it points at first. Given a folder, in every source under it |
| `refs <n>` | what points at node n |
| `missing` | unbound and dangling references: what the source refers to and does not have |
| `kinds` | every schema the file carries |
| `sections` | what is in the file, how big, and what went unread |
| `validate` | structural integrity |
| `rules` | the stock rules |
| `verify` | the file against the digest it carries |
| `roundtrip` | read, write back, compare the bytes |
| `upgrade` | rewrite in the current major |
| `diff <before> <after>` | the operations turning one state into the other |
| `fingerprint [n] [--children]` | the tree's SHA-256, the root's or node n's, and each direct child's on a line of its own |
| `merge <base> <ours> <theirs> <out>` | write a three-way merge and print its decisions |
| `graft <into> <from> <out> <n>...` | write `into` with the subtrees under the nodes named as `from` has them, under the same ids |
| `deps [libs...]` | external references, and whether they resolve against the given libraries |
| `new <file> --root <kind>` | create a source with an identity and a root |
| `put <file> <text>` | write text as `cat` prints it back into the source |

`--help` prints the full argument syntax. Node ids accept `n12` or `12`. `node` shows the selected
node and its immediate children's ids, not their descendants.

Exit 0 means the command completed, not that it found nothing: `missing` and `deps` succeed while
reporting unresolved references, and `rules` succeeds with findings that do not block. Exit 1 is a
usage error, exit 2 an unreadable or corrupt input, exit 3 a failed check, a refused operation or a
contested merge (for `fingerprint`, a node not live in the state), and exit 4 a fault in the tool itself, which it names with the place it was thrown
from on stderr. A fault ends the command and leaves the process running, as a test host or an MCP
server runs many commands in one. `roundtrip` makes and removes a `<file>.roundtrip` sibling and `upgrade` a
`<file>.migrating` one.

## Layers, and the tools each owns

This command line is the bottom of a stack. A layer above contains it: its binary answers every
verb here and adds its own (`Program.Dispatch`, `TryRun` and `VerbLines` are what each layer
composes). **A tool belongs to the layer that owns its concept.** This layer owns nodes, kinds,
schemas, references, dependencies, diff and merge, so it has no verb that knows what a function or
a paragraph is, or what a name refers to.

The same holds for MCP. Each layer publishes a tool table over its own verbs as `McpTool` and
`McpParam` records, named for the layer that answers: `source.*` here, and a prefix of its own for
each layer above. `Mcp.Check` refuses a malformed table, and `Mcp.Argv` turns a call's arguments
into the verb's argv. The engine's `superscript mcp` speaks the protocol over every layer's table,
so the protocol's JSON lives there and not in this layer.

## Layout

```
src/Supersource/            the format
  Source/                   Node, ids, Source, build, walk, reference state, reverse index, compaction
  Kinds/                    KindTable, schemas and payload formats, external references, rename, remap
  Format/                   read, write, schemas section, journals, validation, content hash, older majors
  Resolve/                  workspaces and the relation check
  Rules.cs                  rules and the stock set
  Timeline.cs               operations, application and the log
  Compare/                  diff, payload diff, merge
src/Supersource.Cli/        the `supersource` binary
tests/Supersource.Tests/            the format's own tests
tests/Supersource.Cli.Tests/        the command line
tests/Supersource.StrangerTests/    reading without the libraries that authored a file
tests/fixtures/                     externally authored sources
```

The CLI assembly is named `Supersource.Cli` to tell it apart from the `Supersource` library.

## Conventions

Group closely related types in one file; keep substantial independent components apart. Use
file-scoped namespaces. The implementation favours direct loops, public data fields and explicit
counts, and avoids LINQ, reflection, exceptions for ordinary control flow and allocations on hot
paths. Source APIs take `ref Source` to mutate, `in Source` to read and `out` parameters for
results.

Comments say what they comment: purpose and constraints the code does not show, not history.

## Fixture provenance

The fixtures were authored with code, raster, plan, property and relation libraries outside this
repository. `Supersource.StrangerTests` references only `Supersource` and checks that each file
reads without its authoring libraries, and `Spec_FixturesFresh` that each kind a fixture uses has
an embedded schema. Regenerating them needs those libraries.
