# The file, byte by byte

This page is enough to write a reader or a writer of a source in any language. It covers version 1.0. The words are
those of [VOCABULARY.md](VOCABULARY.md), and `tests/files` holds files with what each of them reads as, so an
implementation can be checked against them.

Reading a source takes SHA-256 (FIPS 180-4) and Deflate (RFC 1951), and nothing else from outside.

## The shape of it

**A file is blocks and an index of them.** A block is a run of bytes with a hash. Some blocks hold nodes, some hold a piece of
one large payload, one holds what the kinds are, and the index says where each lies.

```text
header          144 bytes, with two slots that name the newest head
blocks …        in any order, with dead ones between them
pages           the index, cut into blocks of its own
head            the source's identity, and where the pages are
```

Four rules make the rest follow.

- **A block of nodes stands alone.** It says which kinds it uses by their identity, so it reads the same in any file, on the
  wire and in a store.
- **A block is named by the hash of its bytes before compression.** One block compressed and uncompressed is one block, and two
  parts with the same bytes are stored once.
- **Where a source is cut into blocks follows from its nodes alone.** Two programs that save one state write the same blocks.
- **Bytes in a file are never changed,** except the two slots of the header. A save adds blocks and then moves the header to the
  new head, so a save that is cut short leaves the file as it was.

## Numbers and text

Every fixed number is little-endian.

| Written | Is |
|---|---|
| `u8` `u16` `u32` `u64` | a number of that many bits |
| `uvar` | a number of up to 64 bits, seven bits a byte from the lowest up, with the top bit set in every byte but the last. It takes the fewest bytes it can, and a reader refuses a longer one |
| `svar` | a signed number as a `uvar`: 0, -1, 1, -2, 2 are written 0, 1, 2, 3, 4 |
| `text` | a `uvar` length, then that many bytes of UTF-8 |
| `id` | 16 bytes, a source's identity, as its 32 hexadecimal digits read |
| `hash` | 32 bytes, a SHA-256 |
| `list` of something | a `uvar` count, then that many of it |

A node's id is at most 2^63 - 2. Where an `svar` may name no node, -1 says so.

## The header

| At | Bytes | Holds |
|---|---|---|
| 0 | 8 | `8F 53 53 52 43 0D 0A 1A`, which is a byte no text begins with, `SSRC`, a line's end and an end of file |
| 8 | 2 | the major version, 1 |
| 10 | 2 | the minor version, 0 |
| 12 | 4 | zero |
| 16 | 64 | a slot |
| 80 | 64 | a slot |

A slot names a head:

| At | Bytes | Holds |
|---|---|---|
| 0 | 8 | its generation, from 1 up. Zero is an empty slot |
| 8 | 8 | where the head lies in the file |
| 16 | 8 | the head's length |
| 24 | 32 | the head's hash |
| 56 | 8 | the first 8 bytes of a SHA-256 of the 56 bytes before it |

**The newest head is the one in the slot with the highest generation** whose own check is right, that lies inside the file and whose
bytes have the hash it gives. When the newest slot fails any of these, a reader takes the other. A file where both fail is
damaged.

A save that appends writes its blocks, pages and head after everything in the file and flushes them to the disk. It then
writes the slot that does not hold the newest generation, with the next one, and flushes again.

One program saves at a time, while others read on. Before it writes, it looks whether the newest slot is still the one it read. When
it is another, the file holds work that this program has not seen, and it writes nothing.

## A place

A head and a page name other blocks by a place:

```text
place    uvar offset · uvar length · uvar stored · hash
```

- `offset` is where the block lies in the file, or 0 when **this copy does not hold it**.
- `length` is the length of the block's bytes, and `hash` their SHA-256.
- `stored` is 0 when the bytes lie as they are. Otherwise the block is compressed by raw Deflate, and `stored` is how many bytes it
  takes in the file.

A reader checks the hash of the bytes after it decompresses them, and refuses a length that Deflate can't make of the bytes there
(1,032 for each stored byte, and 64 beside them). A block of nodes, a page and the kinds are at most 2^30 bytes.

## The head

```text
u8 3
id source · svar root · uvar next id
u8 described
hash state
place of the kinds
list of pages:   place
list of others:  uvar type · place
```

- **The root** is the node every other lies under. A source with no node has -1.
- **The next id** is above every id the source holds or has held. A program that adds a node gives it this id or a higher one.
- **Described** is how much the file says about its kinds: 0 sealed, 1 by reference, 2 shapes, 3 everything
  ([the kinds](#the-kinds)).
- **The state** is the hash in [What a state's hash is](#what-a-states-hash-is).
- **Others** are blocks of other types, each once. Type 1 is [the files of other programs](#files-of-other-programs). A reader keeps
  one whose type it doesn't know, and a save carries it over with its bytes unchanged.

### Files of other programs

A state of a source may lie in a file of another program too, such as a picture that it was read from or is written to. One block of
type 1 lists those files:

```text
u8 7
list of files:   hash state · hash of the file's bytes · text where to look for it · text what read or wrote it
```

A source whose state is another has changed since that file was written, and a file whose bytes have another hash was changed by
somebody else. What read or wrote it names the program with its version, since another may make other nodes of the same bytes. The
list is no part of the source's state.

## Cutting a source into blocks

Every node has a **weight**: 16, and 8 for each reference, and the bytes of its references' data, and the bytes of its payload. A
[large payload](#large-payloads) counts 32 for each of its pieces.

A node that has children is **open** when it and everything under it weigh more than 65,536 together. An open node lies in a block
apart from its children. Any other node lies in one block with all that is under it.

The children of an open node are put into **groups**, in their order, and each group is a block. A group that has a child ends before
the next one when one of these holds:

- the group weighs more than 65,536 with the child in it. A child that is open counts its own weight alone
- the group weighs at least 16,384 without the child, and the child's id times `9E3779B97F4A7C15` (hexadecimal, in 64 bits that
  wrap) is below 2^61

The second rule lets the cut find its way back to the same places after a node is added, so an edit changes the blocks near it and
leaves the others.

The root is a group of its own, with no parent.

## A block of nodes

A block holds one group: the nodes in it, called its **tops**, and under each that is not open everything it holds. The nodes are in
order: a top, then its first child with all that is under that, then its second child, and so on, and then the next top. A node's
**place** is how many come before it. So each node says with its number of children which of those after it are its own, and one that is
nobody's child is a top.

Every list that a place below points into is the block's own.

```text
u8 1
svar parent                       the node the tops lie under, -1 for the root
uvar tops                         how many there are
list of libraries:   id
list of kinds:       uvar library · u64 number · uvar size
list of relations:   uvar library · u64 number
list of others:      uvar, the id of a node outside the block that a reference here names, less the one before it (0 before the first), rising
uvar nodes                        how many the block holds
ids                               for each node: svar, its id less the id before it (0 before the first)
nodes                             for each node:
    uvar  its place in the list of kinds
    uvar  its number of children · 2, or 1 when it is open
    uvar  its number of references
    for each reference: uvar, relation · 4 + (data ? 2 : 0) + (unbound ? 1 : 0)
targets                           for each reference that is bound: uvar, its target's place among the block's nodes · 2,
                                  or its place in the list of others · 2 + 1
data                              for each reference with data: uvar length, and the bytes
lengths                           for each node whose kind's size is 0: uvar, the length of its payload · 2 + (large ? 1 : 0)
payloads                          kind by kind as the list has them, and node by node within each: the bytes, or a large one's hashes
```

- **A kind and a relation are listed** in the order they are first met, going through the nodes. **A library is listed** in the order
  the list of kinds and then the list of relations first name it.
- **A kind's size** is one more than the length of its payloads when all of them in this block are as long as each other and none is
  large. A kind whose payloads are empty has the size 1. Otherwise it is 0, and each length is written.
- **The payloads of one kind lie together,** so a reader can copy them into a table of that kind at once.
- **An open node is written with 1** in place of its number of children. Its children are the tops of the blocks whose parent it is,
  in the order the index has them.
- Data of no bytes is written as no data. A reference's data is at most 65,535 bytes.

### Large payloads

A payload of more than 65,536 bytes is large. It is cut into pieces of 1,048,576 bytes, the last one shorter, and each piece is a
block of nothing but those bytes. In the payload's place the node's block has the hash of each piece, 32 bytes each, in order. The
length that the block writes is the payload's own, so a payload of 1,500,000 bytes has that length and 64 bytes of hashes.

The pieces of one payload that the index lists for the first time lie one after another in a file that is written whole and not
compressed, so a program can map such a payload and read it as one run.

## The index

The index lists every block of nodes, which is a **part** of the source, in the order of the source: a parent's before those of its
children, and the children of an open node straight after the part it lies in, each followed by what is under its own open nodes.

The index is cut into **pages**. A page ends before a part when the parts in it take at least 32,768 bytes, or at least 8,192 bytes
with a part whose first top has an id that ends a group by the second rule [above](#cutting-a-source-into-blocks).

```text
u8 2
list of parts, each:
    place
    svar parent
    list of tops:             svar id less the id of the top before it (0 before the first) · uvar kind · uvar weight · u8 labelled · text
    uvar nodes
    list of kinds in it:      uvar, each less the one before it, rising
    list of relations in it:  uvar, the same way
    list of runs of ids:      uvar, the run's start less the end of the run before it · uvar length
    list of pieces:           place, of each piece of the large payloads in it, in the order of its nodes and each once
```

- **A kind and a relation here are places in the [kinds](#the-kinds)** of this file.
- **A top's weight** is what it counts in its group by [the cut](#cutting-a-source-into-blocks), so a program can cut the source again
  without reading the parts that did not change.
- **A top's label** is there when its kind holds text and nothing else, and the text is at most 256 bytes: 1 and then the text.
  Otherwise `labelled` is 0 and no text follows.
- **A run of ids** goes from an id in the block to a later one with no id of another block between them. So the block that holds
  a node is found from its id without reading any block, and an id in no run belongs to no node.

A reader that has the pages knows every part of the source by its id, its kind and its label, knows what lies in what down to the
open nodes' children, and can say of any reference whether its target is read, waits in the file, lies in a block this copy lacks, or is gone.

### A copy that holds some of it

A file may lack the block of any part and any piece, with a place whose offset is 0, and still have the whole index. It says which
state it is of, what is in every part and which hashes to ask another copy for. A block that arrives is added at the end of the file,
with pages that say where it lies.

A save to such a copy keeps the places of the parts that did not change, held or not, so a source is changed and saved without the
parts nobody read.

## The kinds

One block says what the kinds and relations are called and how their bytes read.

```text
u8 4
list of libraries:   id · u8 pinned · hash, when it is pinned
list of shapes
list of kinds:       uvar library · u64 number · text label · u16 facts · u8 has · …
list of relations:   uvar library · u64 number · text label · u8 has · …
```

The list holds the kinds that a node of this source has and the relations that a reference has, and no other.

`has` is 0, with no more after it, when nothing is said of its bytes. It is 1 when the hash of its [layout](#what-a-layouts-hash-is)
follows, and 2 when a `uvar` follows, which is the place of its shape in the list of this block.

| `described` | Every kind and relation has |
|---|---|
| 0, sealed | a layout's hash |
| 1, by reference | a layout's hash, and its library is pinned to the state that declares it |
| 2, shapes | its shape |
| 3, everything | its shape, with the notes and the units of its fields |

A kind whose shape nobody knows has 0 at every level.

| A kind's facts | |
|---|---|
| 4 | what is inside its nodes is bytes to keep, and that is declared |
| 8 | the order of its nodes' children means something |
| 16 | its nodes are about the node they lie in |
| 32 | its nodes matter while the source is edited, and a build leaves them out |
| 64 | a node holds one of it at most |

The other bits are zero.

### A shape

A shape is a record, which has fields, or an enum, which is one of some cases. A kind says which shape its payload has.

```text
record   u8 1 · identity · text name · u8 facts · uvar size · u8 align · list of fields
field    identity · text name · type · uvar offset · uvar count · uvar says · …
enum     u8 2 · identity · text name · u8 tag · uvar size · u8 align · uvar room · list of cases
case     identity · text name · svar value · uvar record
identity uvar library + 1 · uvar number, or 0 alone for none
```

| `type` | |
|---|---|
| 1 to 12 | `i8` `i16` `i32` `i64` `u8` `u16` `u32` `u64` `f16` `f32` `f64` `bool` |
| 16 · `uvar` size | that many bytes nothing is said of |
| 17 · `uvar` shape | a shape in the list |
| 18 | text |
| 19 | bytes |
| 20 · `type` | a list of that type |

**A record's fields lie at their offsets,** inside its `size` bytes. A record that a program lays out puts each number at a multiple of
its own size and is as long as a multiple of the largest, which `align` gives. One made for another program's bytes may put them
anywhere, with an `align` of 1. A field with a `count` above 1 is that many side by side.

**One field may be the record's body,** which is a text, bytes or a list whose items have a fixed size. It lies after the `size` bytes
and goes on to the end of the payload. Which field it is stays as it was first declared.

**Any other field of text, bytes or a list is a node of its own,** a child of the record's node, and so is one that says it. A record or
an enum with such fields, or with a body, lies in no other, so a field that holds one is a node too. The node's kind is the field,
since a field and a kind are both known by a library and a number. Its payload is the value: a text, bytes or a list as the body of a
record that has nothing else, and a record or an enum as it is. A list whose items have no fixed size, or take no bytes, is a node of the
field for each item, in their order.

**An enum's** `tag` is the number type of its value. Where its cases hold fields, they are a record that starts at `room`, and a
case names the record by its place in the list plus one, or 0 when it holds none.

What a field `says` beyond that is a set of bits, and what each brings follows in their order:

| Bit | | Follows |
|---|---|---|
| 1 | it is the body | |
| 2 | its number stands for 0 to 1, or -1 to 1 when it has a sign | |
| 4 | its usual value | the bytes of one, as many times as its `count` |
| 8 | its least value | the bytes of one |
| 16 | its greatest value | the bytes of one |
| 32 | its sides, for a list that is a grid read row by row | a list of fields of this record, each a `uvar` |
| 64 | it has to be there | |
| 128 | it is no longer used | |
| 256 | its unit | `text` |
| 512 | a note about it | `text` |
| 1024 | its number in another system | `uvar` |
| 2048 | it is a node of its own, which text, bytes and a list that are not the body are without it | |

The bytes of one are as many as a number takes, as a type of 16 says, or as the `size` of a record or an enum, and for a list those of
an item. A text and bytes have no such value.

A record's `facts` are two bits.

- **1: its fields change as one,** so a merge takes it whole.
- **2: any of its fields may be unset.** The record begins with a bit for each of its fields, in their order and from the lowest bit of
  the first byte up, which is 1 when the field is set. Its fields lie after those bytes. The bytes of an unset field are zero. The bit
  of a field that is a node of its own is zero, since the node is there or isn't. So a record that changes one field of another says
  that field alone.

A flat field names a shape that comes before its own record in the list, so no record lies inside itself. A list may name any
shape.

### What a layout's hash is

Two shapes that lay their bytes out alike have one hash. It is the SHA-256 of this, with only those fields of a record that lie in
the payload, since a field that is a node of its own has no place in the bytes:

```text
record   u8 1 · u8 may be unset · uvar size · list of fields:  text name · type · uvar offset · uvar count · u8 (body ? 1 : 0) + (0 to 1 ? 2 : 0)
enum     u8 2 · u8 tag · uvar size · uvar room · list of cases:  text name · svar value · the hash of its record's layout, or 32 zeros
type     as above, with the hash of the shape's layout after 17 in place of its number
```

**Bytes of a record that no field covers are zero,** and so are those that an enum's case leaves free. Two records that say the same
are then the same bytes. An empty payload of a kind whose record has fields is a node nobody has given a value yet.

## Supersource's own kinds

Supersource declares some kinds itself, in the library whose id is the 16 letters `Supersource kind`. A source that uses them lists
them as it does any other. With them a source declares the records of its own kinds as nodes, and names nodes of other sources.

| Number | Kind | Its payload |
|---|---|---|
| 1 | `record` | `size` u64 at 0 · `align` u8 at 8 · `together` bool at 9 · `partial` bool at 10 · 5 zeros · its name |
| 2 | `enum` | `size` u64 at 0 · `room` u64 at 8 · `align` u8 at 16 · `tag` u8 at 17 · 6 zeros · its name |
| 3 | `field` | `offset` i64 at 0 · `count` u64 at 8 · `raw` u64 at 16 · `elsewhere` i64 at 24 · `holds` u8 at 32 · `lists` u8 at 33 · `body` bool at 34 · `normalised` bool at 35 · `required` bool at 36 · `retired` bool at 37 · `apart` bool at 38 · a zero · its name |
| 4 | `case` | `value` i64 at 0 · its name |
| 5 | `kind` | `closed`, `ordered`, `about`, `editing` and `one`, a bool each from 0 on · what it is called |
| 6 | `relation` | what it is called |
| 7 | `note` | text about the node it lies in |
| 8 | `unit` | the unit of the field it lies in, as text |
| 9, 10, 11 | `usual`, `least`, `greatest` | a value of the field it lies in |
| 12 | `dependency` | `source` 16 bytes at 0 · `state` 32 bytes at 16 · where to look for it |
| 13 | `elsewhere` | `node` u64 at 0 |

A field has a `usual` value of -1 for `offset` and `elsewhere` and of 1 for `count`. Every other number and truth of the kinds 1, 2, 3 and
5 is usually 0.

| Number | Relation | From | To |
|---|---|---|---|
| 1 | `holds` | a field, a kind or a relation | the record or the enum it holds |
| | | a record | one whose fields it begins with |
| 2 | `side` | a field that is a grid | a field with the length of a side, the rows first |
| 3 | `of` | an `elsewhere` node | the dependency its node is in |
| 4 | `built from` | the root of a build | a dependency on the state it was made from |

### A record declared as nodes

The fields of a record are its children in their order, the cases of an enum are its children, and the fields a case holds are the
case's. The identity of a kind, a relation, a record, an enum, a case and a field is the id of the source that declares it with the
number of its node, so a rename or a move leaves it the one it is.

A field that is a node of its own is a kind of that identity too, called what the field is. A node holds one of it at most, unless it
is a list with a node for each item.

A field's `holds` is the number of its type, where 17 is the record or the enum its reference `holds` names. `lists` is how many
lists it is in, `raw` how many bytes a type of 16 has, and `elsewhere` its number in another system, or -1.

A kind or a relation without the reference `holds` has no bytes. Where that reference is unbound, nothing is said of them.

**Where nothing is given, this rule says it:**

- A field with an `offset` of -1 lies at the next multiple of what its type aligns to, after the field before it. The first one lies
  after the bits of a record whose fields may be unset. A number aligns to its size, a record and an enum to their `align`, and
  anything else to 1.
- A field that is a node of its own has no offset. One that holds a record or an enum with such fields is one without saying so.
- A record with an `align` of 0 aligns to the most that a field in its bytes does, its body's items included, and one with a `size` of
  0 ends at the next multiple of that after its last field.
- An enum with a `tag` of 0 has the first of `u8`, `i8`, `u16`, `i16`, `u32`, `i32` and `i64` that has every value. With a `size` of 0,
  its cases' fields start at the next multiple of the most it aligns to after the tag, and it ends at one after the largest of them.

### A node of another source

A `dependency` says once which source it is, the state it is pinned to or 32 zeros, and where to look for it. The id and the state say
whether what is found there is it. One whose id is zeros is a file of another program, and its `state` is the hash of the file's
bytes.

An `elsewhere` node stands for the node of that number there. A reference to a node of another source is one to the node that stands
for it here. Moving to another state changes one dependency.

### A build

A build is a source made from an edited one for those who read it, play it or run it. It leaves out every node whose kind has the fact
32, with what is in it and the references to it. Every other node keeps its id. The build's own id is the first 16 bytes of the SHA-256
of `supersource build 1` and the id of the source it is made from, so one state makes one build.

## What a state's hash is

A state's hash names one exact version of a source, however it lies in a file. It is the SHA-256 of:

```text
"supersource state 1"             19 bytes
id source · svar root
the hash of each block of nodes, in the order of the index
for each kind a node has, by library and number:          id library · u64 number · the hash of its layout, or 32 zeros
for each relation a reference has, the same way
```

The kinds are in the order of their library's 16 bytes, compared from the first, and within a library in that of their numbers. One
that no node has any more is not among them.

It follows from the index and the kinds alone, so a copy that holds some of a source's blocks still says which state it is of.
Compression, how much a file says about its kinds, labels, notes and dead blocks leave it as it is.

## What a tree's hash is

A tree is a node with everything in it. Its hash is the same in two states exactly when it reads the same in both, wherever it lies
and whatever ids its nodes have. It is the SHA-256 of `supersource tree 1` and then each node of the tree, a parent before its children
and those in their order:

```text
id library · u64 number                  of its kind
uvar length · the payload                with the hash of each piece in place of a large one's bytes
uvar references, each:
    id library · u64 number              of its relation
    u8 0                                 it is unbound
    u8 1 · uvar place                    its target is the node at that place in the tree, from 0 on
    u8 2 · uvar id                       its target lies outside the tree
    uvar length · data
uvar children
```

## A step

A step is changes to a source that are made together or not at all. It names kinds and relations by their identity, so it means the
same in every copy of the source.

```text
u8 5
uvar length · the kinds           what the step says of kinds and relations, as the block in [the kinds](#the-kinds), or no bytes
list of libraries:   id
list of kinds:       uvar library · u64 number
list of relations:   uvar library · u64 number
uvar note                         0, or a kind's place in the list + 1 and then a payload
list of changes
```

A **payload** here is a `uvar` length and the bytes. A **place** is 0 for the end, or 1 more than the number of children, or of
references, that come before it. Where there are fewer than that, it is the end. A **note** says what the step was, for whoever made it, in a kind of theirs.

Each change begins with its number, as `u8`. Then comes the node it is about, as a `svar` less the node of the last change that had one (0
before the first). Changes 11 and 12 are about no node and have none. Another node in a change, such as a parent or a target, is written
as a `svar` less the change's own node.

| | Change | Follows |
|---|---|---|
| 1 | a new node | `svar` parent · place · `uvar` kind · payload |
| 2 | a new root | `uvar` kind · payload |
| 3 | the node goes, with everything under it | |
| 4 | it moves under another node, or to another place | `svar` parent · place, once it is taken out of where it was |
| 5 | it gets another kind | `uvar` kind |
| 6 | it gets another payload | payload |
| 7 | some of its bytes become others | `uvar` at · `uvar` how many go · payload |
| 8 | a new reference | place · `uvar` relation · `svar` target · payload |
| 9 | a new reference that is unbound | place · `uvar` relation · payload |
| 10 | a reference goes | `uvar` how many come before it |
| 11 | something else is said of a kind | `uvar` kind, which the step's kinds describe |
| 12 | something else is said of a relation | `uvar` relation, which the step's kinds describe |

A program that makes a step stops at a change it can't make, such as one about a node that is gone, and takes back those before it.

**The step's kinds** are read with their own list of shapes. A kind that the source lacks is taken over from there with its shape. One that
it has stays as the source has it, until a change 11 says otherwise.

A kind that the reader of a step may not know is described in the step. In [a file of changes](#a-file-of-changes) the reader knows the
kinds and relations that the nodes and references of the state it stands on have, and those of the steps before.

## A file of changes

Steps that stand on one state of a source lie in a file of their own. It holds the work since a save, work that was done apart from the
others, or a proposal.

```text
header   8F 53 53 43 48 0D 0A 1A · u16 1 · u16 0 · u32 0
frames   the first is what the steps stand on, and each after it is a step
frame    u64 length · the first 8 bytes of the SHA-256 of the bytes · the bytes
```

What the steps stand on is:

```text
u8 6 · id source · hash state · u8 from a file
when it is from a file:   hash of the file's bytes · text where to look for it · text what read it
```

The state's hash is [a state's hash](#what-a-states-hash-is), and the steps are made in the source only when it is in that state. **A state
that was read from another program's file,** such as a picture, lies in no source. The file's hash then says which bytes it was, and
what read it says which program, with its version, makes that state of them.

A step is added after the last, and nothing before it changes. A reader stops at the first frame that is cut short or fails its check,
and a program that adds a step there cuts the file to that place first. So a program that stops while it writes loses the step it was
writing and none before it.

## Reading bytes from anyone

A reader bounds what it takes by the bytes there are.

- A count is checked against the bytes left before memory is taken for it. A node takes 4 bytes at least.
- A block is **damaged** when its hash is wrong, when it ends past the file's end, or when it is compressed and doesn't come out as its
  length says. A reader that reads a source whole says which blocks are, and reads the others. A file whose header, head, pages or kinds
  are damaged is refused, once the other slot's head is too.
- These are refused: a node in two blocks or twice in one, a block whose parent is not an open node of a block before it, tops
  that differ from what the index says, an id at or above the next id, text that is not UTF-8, bytes left over at the end of a block,
  and a block that another program would have written with other bytes, such as a number in more bytes than it takes.

## Test files

`tests/files` has sources to try a reader on. Beside each `name.ss` is `name.txt`, with what it reads as.

| File | What it tries |
|---|---|
| `nothing` | a source with no node |
| `small` | text, a record, bytes nothing is said of, and a reference that is bound, dangling and unbound |
| `sealed` | the same source, compressed, with the hashes of its layouts in place of the shapes |
| `records` | Supersource's own kinds, and records with an enum, a run of numbers, a grid, unset fields and fields that are nodes |
| `many` | more nodes than one block takes, with an open node |
| `large` | payloads in pieces, one of them twice |
| `saved` | two saves after the first, and a file of another program |
| `torn` | the same with a damaged newest head, so it reads as the save before |
| `some` | a copy of `many` that lacks every second part |
| `part` | `many` with one damaged block of nodes, so the others are read |
| `version-2`, `other-magic`, `damaged`, `cut` | files that a reader refuses. The last byte of `damaged` is in its only head |

### What a test file reads as

A text has the single line `refused`, or `state ` with the hash of the state and then a line for each node the copy holds, by rising id:

```text
n4 in n0 is 5a5a…5a/12623238218068545508/bytes 00ff10 n7 n9 [5a5a…5a/13795673743684659838/about n2 0700]
```

That is its id, `in` and the node it lies in or `none`, `is` and its kind as the library, the number and the label, its payload as
hexadecimal digits, the ids of its children in their order, and its references. A payload of more than 64 bytes is written as its
length, `bytes` and its SHA-256. An empty one leaves its place empty, so two spaces follow the kind where a child comes after it. A
reference has its relation, its target or `none`, and its data, each with a space between them.

`work.ssch` is a file of changes that stands on `small`. `work.txt` has the state before its first step and after each.
