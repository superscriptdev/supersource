# Supersource reference

Supersource is a file format for graphs, and a filesystem for what is stored in them. A file holds one source: nodes with an
identity, a kind, a payload, ordered children and references to other nodes, with the records that say how each kind's bytes read.
It stores a state. Histories, permissions and what the nodes mean belong to the programs on top.

This page is how to use it, from the command line and from Rust. [FORMAT.md](FORMAT.md) has the file byte by byte, for a reader in
another language, and [VOCABULARY.md](VOCABULARY.md) has one meaning for each word.

## Getting started

```sh
cargo build --release
```

That makes `target/release/supersource`, which needs nothing else. A source to begin with:

```sh
supersource new shelf.ss --root shelf
supersource put shelf.ss --text 'shelf  n0
  shelf  "Emma"
  shelf  "Persuasion"'
supersource cat shelf.ss
```

```text
source 9a0b0d4b3c6f5e0f8f1f0a3c2d4e5f60

shelf  ""   n0
  shelf  "Emma"   n1
  shelf  "Persuasion"   n2

// shown n0 1c2b5e0b7d9f3a44
```

`cat` prints text and `put` reads it back, so that text is how a person, a script or an agent edits a source.
`tests/files` has more sources to look at.

## The model

A node's payload is its own content. Its children are what it contains, in order. Its references say what it is about, and may cross
the tree.

```text
document
  paragraph n1  "The west entrance"
  image     n2  <image bytes>
  comment   n3  "Check this description"
    --about--> n1
```

The paragraph, the image and the comment are children of the document. The reference `about` says which node the comment concerns.
The paragraph stays `n1` while its text changes, so the comment stays on it.

### One node or several

A part of some content is a node of its own when any of these holds:

- **It holds other things,** as a layer holds cels and a table row holds cells.
- **People work on it apart from its neighbours.** It has its own history, its own comments or someone's presence on it, or two people
  edit two of them at once and their edits merge cleanly.
- **It is a different kind from its siblings,** as a paragraph stands next to a table in a document.

Otherwise it is part of a payload. Uniform data looked up by an index, such as pixels, samples or vertices, is one node with a typed
payload while the index stays true. A reference that has to reach one element of it, and keep reaching it through edits, carries data
that addresses the element, and the relation moves that address as the payload changes.

### Ids and references

An id names one node for the life of its source. Nothing is ever given the id of a node that was deleted. Two copies of a source that
are edited apart give out different ids when each is told where to number from (`Source::number_from`), and whoever runs them decides
that. A merge gives a new number to a node whose id both sides used.

A reference is **bound** to a node, **unbound** while it waits for one, or **dangling** once its node is gone. All three are saved.
References have an order in their node, and each may carry data.

### Identity of a source

`new` makes an id of 128 bits. A copied file holds the same source, and two states of one source can be compared and merged since their
ids mean the same nodes.

## Kinds and records

Three words say what is in a node:

| | |
|---|---|
| **record** | what some bytes look like: fields, each with a name, a type and a place |
| **enum** | one of some named cases, where a case may have fields of its own |
| **kind** | what a node is. It points at the record or the enum that its payload is, and says a few things of the node |

Two kinds may point at one record, so a size and a margin can both be a pair of numbers and stay two things.

A kind is known by the source that declares it and its number there. The name is what it is called, and a rename changes the name
alone. Every file says how the bytes of its kinds read, so a program that has never heard of a kind can print it, check it, compare it
and merge it field by field.

A payload is a record. Its fields lie one after another as a C compiler would put them, so a list of plain records is the same bytes in
the file, in memory, on a graphics card and in a FlatBuffers struct.

| A field may hold | |
|---|---|
| `i8` to `i64`, `u8` to `u64`, `f16`, `f32`, `f64`, `bool` | a number |
| `raw` | some bytes of a fixed length, such as a hash |
| a record | its fields, in place |
| an enum | one of some cases, each with fields of its own if it needs them |
| text, bytes, a list | in place of the record's end as its **body**, or as a node of its own |
| a reference | another node, and it may say of which kind |

A field can say more: its default, its min and its max, its unit, a note, that it has to be there, that it is deprecated, that a
whole number stands for 0 to 1, which fields are the sides of a grid, and its number in another system.

**A field that can't lie in place is a node of its own,** a child of the record's node whose kind is the field. A title is a node, and a
list of paragraphs is a node for each. One thing is then said once in the declaration, and a person can comment on one paragraph, and two
people can edit two of them.

**A field that holds a reference is a reference of the record's node,** whose relation is the field. A comment that is about a paragraph says
so in its record, so a form can offer the paragraphs, and `check` tells of a comment that is about nothing, about two things or about a
picture. Where two people point one such field at two nodes, ours stands and the merge says so. A relation that no record has is declared
by itself, for what any node may say of any other.

### Declaring them

A source declares its records as nodes, with Supersource's own kinds:

```text
library  n0
  ...
  enum  {} "Binding"   @binding
    case  {value 0} "paper"
    case  {value 1} "cloth"
      field  {holds u16} "threads"
  record  {} "Book"   @book
    field  {holds u32} "pages"
      note  "Without the covers."
      min  0x01000000
    field  {holds record} "binding"
      --holds--> @binding
    field  {holds text, required true} "title"
    field  {holds text, lists 1} "authors"
    field  {holds reference} "sequel of"
      --holds--> @a_book
  kind  {} "book"   @a_book
    --holds--> @book
  relation  "cites"
```

Put into a source, that gives it the kinds `book`, `title` and `authors` and the relations `sequel of` and `cites`:

```text
library  n0
  ...
  book  {pages 320, binding cloth {threads 4}}   @emma
    title  "Emma"
    authors  "Jane Austen"
  book  {pages 280}
    --"sequel of"--> @emma
    title  "Emma, again"
```

Another source uses them with `put --kinds library.ss`. Offsets and sizes follow from a rule, which a declaration can override to fit
another program's bytes. A record that begins with the fields of another says so with `--holds-->`, and one with `partial true` may
leave any of them unset, so it is a change of that record.

| A kind can say | and then |
|---|---|
| `ordered` | a comparison and a merge keep the order of its children |
| `single` | a node holds one of it at most, so two people's are two versions of one thing |
| `editor_only` | a build leaves it out |

### When a declaration changes

`supersource migrate shelf.ss library.ss` makes the kinds of a source what the library declares them as now. Each payload is put into the
new record: fields are matched by identity, so renamed and moved ones keep their values, a new one has its default, and a number may
become a larger type. When a value has no place in the new record, it is told with its node and the source stays as it was.

## Other sources

A `dependency` says which other source this one names, the state it is pinned to, and where to look for it. An `external` node stands for
one node of it, and everything else points at that as at any node:

```text
  dependency  {source 0x0000000000000000000000000000beef, state 0x…} "colours.ss"   @colours
  external  {node 5}   @red
    --of--> @colours
```

Moving to another state of the other source changes the dependency and nothing else. `supersource deps` looks for each one where its
locator says, or among the files given to it, and tells which nodes are gone there.

## A source as text

`cat` prints one line for each node: its kind, its payload and its id. What lies under it is two spaces further in, first the rows of its
payload, then its references, then its children.

```text
doc  ""   n0
  table  {columns 3} [id, x, flag]   n1
    | 1, 1.5, true
    | 2, -2.25, false
  note  "check this row"   n2
    --row-of 1--> n1
    --about--> unbound "the chair"
    --about--> n7 (gone)
```

| A payload is written | |
|---|---|
| a record | `{name value, name value}`, or a value alone where it has one field without a name |
| an enum | the case, with its record after it: `cloth {threads 4}` |
| several of one number in a field | `(3 4)`, and a run of `u8` as `0xff800040` |
| a text | in double quotes with `\n`, `\"` and `\\` |
| a list of records | its columns, `[id, x, flag]`, and a row for each, `\| 1, 1.5, true` |
| a list of numbers | rows of them, `\| 1 2 3`, and one of `u8` as `0x…` |
| bytes, and a kind nobody described | `0x…` |
| bytes that are not what the kind says | `raw 0x…` |
| a long body | `<200 bytes>`, which stands for what is there |

A name that is no single word stands in double quotes. Two kinds with one name are written with their identity, as
`36ed…/12/table`. A field that has its default is left out. `--whole` prints those and long bodies too, and `--depth 1` stops after a
level and writes `...` where it left something out.

`put` makes the source read as a text says:

- **An outermost line names a node by its id,** and that node becomes what the text says, with all that is under it.
- **A line with an id is that node.** Where it stands in the text is where it goes, so a moved line is a moved node, and another kind on
  the line gives it that kind. A line without a payload leaves the payload as it is.
- **A line without an id is a new node.** `@name` in place of an id lets the rest of the text point at it.
- **What is left out is deleted,** unless a line `...` stands among the children. Then everything stays, what comes before that line goes
  first and what comes after it goes last:

  ```text
  doc  n0
    ...
    paragraph  "The end"
  ```

- **A field that is left out of a record has its default,** and the same goes for a column of a list.

The last line that `cat` prints is the hash of what it showed. `put` refuses a text that has it when the node has changed since, so an
older version never goes over a newer one. `--force` puts it all the same.

Nothing is saved when a line can't be read or a payload is not what its kind says. The message has the number of the line.
`--dry-run` says what would change.

## The command line

`supersource help <verb>` shows what a verb takes. A node is written as `n12`.

| | |
|---|---|
| `cat <file> [n...]` | the source as text, or the nodes named with what is under them |
| `node <file> <n>` | one node, what it lies in, what is in it and what points at it |
| `find <file or folder> <kind or any> [words]` | nodes by kind and by the words in them, whatever their case |
| `refs <file> <n>` | everything that points at a node, or at one that is gone |
| `kinds <file>` | every kind with its fields, or with `--declared` those the source declares |
| `check <file>` | reads all of it and tells what is not as its kinds say |
| `deps <file> [source...]` | the other sources it names, and whether their nodes are there |
| `stat <file>` | what it holds and what it takes |
| `hash <file> [n]` | the hash of its state, or of the tree under a node |
| `list <file>` | every node as a line, to compare two programs that read it |
| `diff <before> <after>` | the changes that make one state another |
| `new <file> [--root kind] [--kinds source]` | a new source |
| `put <file> <text file>` | makes it read as a text says |
| `migrate <file> [library...]` | puts every payload into the records that are declared now |
| `merge <common> <ours> <theirs> <out>` | two states as one |
| `graft <into> <from> <out> <n>...` | trees of one state put into another |
| `build <file> <out>` | a source for those who only use it |
| `compact <file> [--level 0-9]` | writes it whole, compressed or not |

It ends with 0 when it is done, 1 for a wrong call, 2 for a file that can't be read or written, and 3 for something refused or not as it
should be. `merge` writes its result and ends with 3 when there is a conflict to look at.

`check` tells of references that dangle or wait, and of things that are missing, without ending in 3, since a source that is being
worked on has them. A payload that is not what its kind says ends in 3, and so does a damaged file.

## From Rust

The library has no dependencies. A source in memory is a table of its nodes with a column for each kind's values.

```rust
use supersource::file::{self, File, How};
use supersource::text::{self, Show};
use supersource::{Id, SourceId, Source};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let folder = std::env::temp_dir().join(format!("supersource-docs-{}", std::process::id()));
# std::fs::create_dir_all(&folder)?;
# let path = folder.join("shelf.ss");
let mut shelf = Source::new(SourceId::made());
let identity = supersource::kinds::Identity::made(shelf.id, "shelf");
let kind = shelf.kinds.use_kind(identity, "shelf");
let root = shelf.add_root(kind, &[])?;
let book = shelf.add_last(root, kind, b"Emma")?;
file::create(&path, &shelf, How::default())?;

// Opening reads the index. Each chunk is read when it is asked for.
let (mut file, mut shelf) = File::open(&path)?;
shelf.read_node(book)?;
shelf.set_payload(book, b"Persuasion")?;
file.save(&mut shelf, How::default())?;
assert_eq!(file.state(), file::state(&File::read(&path)?.1)?);

text::cat(&shelf, root, Show::default(), &mut |line| println!("{line}"))?;
# std::fs::remove_dir_all(&folder)?;
# Ok(())
# }
```

| Module | Has |
|---|---|
| `source` | `Source`: the nodes, [finding them](#finding-nodes), its [states](#states), and the edits that are refused or made whole. `Incoming`: what points at each node |
| `kinds` | `Kinds`: the kinds and relations of a source with what each says, the records and enums they point at (`Shape` is either), and a payload put from one record into another |
| `records` | the records, enums and kinds that some nodes declare, the nodes that declare them, and a source whose payloads are put into a changed declaration |
| `file` | `File`: opening, saving, compacting, copies that hold some chunks, and the files of other programs |
| `change` | `Step` and `Change`, the step between two states, a payload put together by parts, merging, grafting, and a tree read again from something without ids |
| `external` | dependencies and the nodes that stand for ones in other sources |
| `check`, `tree`, `build` | what is not as it should be, the hash of a tree, and builds |
| `text` | `cat` and `put`, `print` for one payload, and `fields`, which reads a payload field by field as `print` does, with where each lies |
| `cli` | the command line as a function, for a program with verbs of its own |

### Finding nodes

Nodes lie in tables, a row for each, with the rows of its parent, its children and its references. So the common questions need no walk
through the tree:

| | Answers |
|---|---|
| `Source::of_kind` | every node of a kind |
| `Source::column` | the values of a kind as one run of bytes, in the order of `of_kind`. There is one while they are all as long as each other |
| `Incoming::of`, and `at` on that | what points at a node. It is worked out for the whole source at once, and `is_fresh` says whether the source changed since |
| `Source::changed` | a number that rises when the node or anything under it changes |
| `Source::now`, and `since` with that | the nodes that changed after a moment. It costs what changed, however large the source is |
| `Source::led_to` | which of some nodes a reference still leads to |
| `tree::hash` | whether two trees read the same, also in another run of the program and on another computer |

A source of 529,000 nodes takes these times:

| To find | Going through the source | From the tables |
|---|---|---|
| all 5,600 nodes of one kind | 4.5 ms | 0.003 ms |
| what points at one node | 3.5 ms | 0.003 ms, after 9 ms once for every node |

**What a program made from a part is fresh while the part's number is the same,** so a picture of it, a list of its rows or a check of it asks
one question. When the number has risen, a walk goes only into the children whose own number rose.

### Entities and components

A scene of entities and components is a source as it is:

| In an entity component system | In a source |
|---|---|
| entity | a node |
| component | a child of it with a plain record, whose kind is `single` |
| tag, such as "player" | such a child whose kind has no record |
| parent and child | the tree, which keeps the order of children |
| one entity pointing at another | a reference |
| resource, one for the whole world | a component of the root |
| query | `of_kind` for the rarest of the kinds, and the parent of each |
| system | a function over `column` and `column_mut` |

Two people who add the same component to one entity make two versions of one thing, which a merge tells of. Two who change two fields of one
component both keep their change.

A scene of 100,000 entities, each with a place, a motion, a health and a team:

| | |
|---|---|
| the values alone | 3.7 MB |
| the file, and compressed | 6.2 MB, 3.0 MB |
| reading it whole | 73 ms |
| in memory | 37 MB |
| the place and the motion of every entity, through the tree | 5.7 ms |
| adding motion to place, over their columns | 0.07 ms, and 0.5 ms to say that every place changed |
| a copy of the four columns, for a run that leaves the source as it is | 0.6 ms |
| a [state](#states) of the whole scene, for a run on another thread | 0.08 ms |
| adding a node, changing a place and deleting the node, the first time after a state | 0.3 ms |
| a clone of the source | 6 ms |

After a source is read, the columns of two kinds are in one order where every entity has both. Elsewhere a program makes a list of the pairs
once, which takes 7 ms here, and adding through it takes 0.3 ms.

### States

`Source::state` answers the source as it is at that moment, as a source of its own. The two share their tables, so a state costs next to
nothing however large the source is. Whichever of them is changed afterwards copies what its change writes: the 32 KiB of a table that hold
a row, the list of children it adds to, the place of a value. The values of a kind that are all as long as each other lie in one run, so
the first change to one of them after a state copies the values of that kind. Nothing done to one reaches the other, and a state of a state
is one more of the same.

A state is `Send` and `Sync`. Another thread reads it while the source is edited, and the source reads as fast while states of it are
held. Once every state is let go of, the next change puts the source's tables back into one run each.

`clone` copies every table, for a program that wants a source that shares nothing.

### Changes, undo and merging

```rust
use supersource::change::{between, follow, merge};
use supersource::{Source, SourceId};

# fn main() -> Result<(), Box<dyn std::error::Error>> {
# let mut common = Source::new(SourceId([1; 16]));
# let identity = supersource::kinds::Identity::made(common.id, "note");
# let kind = common.kinds.use_kind(identity, "note");
# let root = common.add_root(kind, b"one two three")?;
# let (mut ours, mut theirs) = (common.clone(), common.clone());
# ours.add_last(root, kind, b"from us")?;
# theirs.add_last(root, kind, b"from them")?;
// A step makes one state of another, and answers the step that takes it back.
let step = between(&mut common, &ours)?;
let mut here = common.state();
let back = step.apply(&mut here)?;
back.apply(&mut here)?;
assert!(between(&mut common, &here)?.is_empty());

// A copy that is kept beside a source follows what is done to it.
let (mut copy, since) = (here.state(), here.now());
here.set_payload(root, b"one two four")?;
let made = follow(&mut copy, &here, since)?;
assert_eq!(made.step.changes.len(), 1);

// What both changed is in `decisions`, with what came of it.
let merged = merge(&common, &ours, &theirs)?;
assert_eq!(merged.source.children(root).len(), 2);
assert!(merged.decisions.is_empty());
# Ok(())
# }
```

An editor keeps the steps it gets back as its undo. How many of them are one press of undo, and whose, is the editor's.
A step names kinds by their place in the source it was made in, so it is for that source and for copies made since. Between others, the
states are compared or merged.

A program that keeps a copy beside a source it edits asks `follow` for the step instead. It looks at what changed since a moment and brings
the copy up to the source, so the next step is found from there.

Comparing matches nothing, since an id names the same node in both states. A text that changed is told word by word, a record field by
field and a list item by item, so a small change of a large payload is a small step.

#### A change of one payload

A payload changes whole (`Set`), by some bytes in place of others (`Splice`), or by parts that put it together from the one before it
(`Arrange`). An arrangement holds how many bytes it makes, the hash of the payload it starts from, and its parts in the order of the bytes
they make:

| Part | Says | For |
|---|---|---|
| `Keep` | so many bytes from a place in the payload before | what stayed, also where it moved to |
| `New` | these bytes | what wasn't there |
| `Add` | so many numbers from a place in the payload before, each with a difference added that wraps. A number has 1, 2, 4 or 8 bytes, and the differences lie in columns, all the first bytes, then all the second, so that packing finds what repeats. A fraction is added as the whole number of its bits, so the result is exact | a picture that faded, sound, points in space |
| `Fill` | these bytes so many times | an area made clear |

**Putting together is exact or refused.** Parts that start from another payload, reach outside it, or make more or fewer bytes than they
say are refused, and the source stays as it was. The length is known before the first byte is made, and one over `parts::MOST` is
refused, so a list from a stranger can't ask for more room than that. The step back finds what was kept or added to where it went and
brings the rest as new bytes, and it is never longer than the payload before.

`between` answers the shortest it finds: some splices, or an arrangement that keeps what moved and brings new bytes. `Add` and `Fill`
come from whoever knows the content. `change::arranged(id, before, after, parts)` tries their parts and answers the change when the parts
make `after`, and nothing when they don't. A merge goes by the two results, field by field and item by item, as for any change.

The set of parts is closed. Every reader of a source knows it, so a change of a kind is put together without the kind's code, and a
format that needs more says its change in a payload of its own, or sends the payload whole. `parts::write` and `parts::read` are the
parts as bytes, as [FORMAT.md](FORMAT.md#a-payload-put-together-by-parts) has them, and `parts::found` and `parts::put_together` do the
same for any run of bytes, such as a file.

A merge decides each thing by itself: whether a node is there, its kind, each field and word of its payload, where it lies, its order
and its references. What one side changed is taken. Where both changed one thing, ours stands and a decision says what theirs was.
**Nothing is lost without a decision.** A node that they changed and we deleted stays. Two new nodes under one id are two nodes, and
`ids` says which number theirs got.

### A tree read again

Text, and a file that another program changed, say what a tree holds and no id in it. `change::rewrite` makes a tree of the source what was
read, and finds which nodes are the ones that were there, so they keep their ids with everything that points at them:

```rust,ignore
// The tree that was read is a source of its own, whose ids begin where this one's end.
let mut read = Source::new(source.id);
read.number_from(source.next_id())?;
let top = my_parser(text, &mut read)?;
let done = change::rewrite(&mut source, id, &read, top)?;
```

It goes by kinds, payloads, references and children, and knows nothing of what they mean. A tree that reads the same is the same one
wherever it went, and what changed is known by its place, its name and what it holds. **When in doubt a node is a new one,** since a
comment on the wrong node is worse than one whose node is gone. Reading the same tree again is no step.

`done.ids` says which node each of those that were read is, and `change::matched` finds the same without changing anything.

### Saving

A save adds the blocks that changed at the end of the file, and then says with one small write which state is the newest. A save that is
cut short leaves the file as it was. Chunks that nobody read are left as they are, so one edit in a file of half a million nodes reads and
writes some tens of kilobytes.

One program saves at a time. A save into a file that another has saved since it was opened is `Failed::Newer`, and writes nothing. Open
it again, merge the work into it, and save that.

Blocks that a save left behind stay in the file until `File::compact` writes it whole. Until then a source that was opened before goes on
reading what it opened.

`How` says how hard the blocks are compressed, and how much the file tells of its kinds:

| `Described` | A reader can | It suits |
|---|---|---|
| `Sealed` | read the bytes of a kind whose layout it has already, and refuse the others | a build that goes with the program that reads it |
| `ByReference` | and fetch the rest from the library, in the state the file names | the smallest file that other programs open |
| `Shapes` | and read, compare, merge and migrate the file alone | editing and sharing. It is the default |
| `Everything` | and show what each field means | an archive, or a file for someone who has nothing else |

A source that is edited says `ByReference` or more. A sealed one whose kinds have changed since can't be migrated, only made again from what it
was built from. However it is compressed and whatever it tells, a source has one state.

### A part of a source

`File::chunks` lists every chunk with the nodes at its top, their names and the kinds in it, without reading any. `Source::read_node` and
`Source::read_tree` read what they need.

`File::copy` writes a copy that holds some of the chunks. The copy knows all of them by their hashes, `File::missing` lists what it lacks,
and `File::add_blocks` takes what arrived, from wherever it came. So a source can be shown before it is all there.

### Builds

Those who read, play or run a source need other content than those who edit it: one flat picture where an editor keeps layers, and no comments
or guides. `supersource build` and `build::build` make a source of its own from the edited one, which stays as it is. Nodes of an
`editor_only` kind are left out, and a program may put something else in the place of each node that is left.

The build names the state it was made from. So it can be traced and made again, and a program that keeps builds makes none for a state that has
one. A build is worth it when it is smaller, when it holds content that is worked out already, or when it keeps drafts back. A program that only
needs a part of a source can read the edited file, a chunk at a time.

### Files of other programs

`File::foreign` lists the files of other programs that hold a state of the source: the hash of their bytes, where to look, and which
program read or wrote them. When the source has the state of one, that file is up to date.

## What to leave to others

- **Who hands out ids** when several people edit at once, and how their steps reach each other.
- **What following an original means.** A prefab, a component's instance and a linked copy are nodes with a reference to the original and
  children that say what differs, which a record with `partial true` is made for.
- **What a source may not hold.** `check` tells what is not as the records say, and a family of kinds has rules of its own.
- **Histories.** A state's hash names a state, and a step is the way between two. Which to keep is a person's choice, and a program that
  keeps its steps, such as the work since the last save, writes them as nodes of its own kinds.

## Beside other formats

| | It is for | Like this one | Unlike it |
|---|---|---|---|
| [FlatBuffers](https://flatbuffers.dev/internals/) | records read where they lie | a plain record is the same bytes as a struct there | a piece has no identity, so two people's edits can't be merged. A field is known by its place or a number, and lengths have 32 bits |
| [Cap'n Proto](https://capnproto.org/encoding.html) | messages read where they lie | little-endian, with plain values side by side | a record is rounded to 8 bytes, a value is stored against its default, and a field is known by a number |
| [Protocol Buffers](https://protobuf.dev/programming-guides/proto3/) | messages between services | records, lists and enums | a field is its number and its value in as few bytes as it takes, so it is read into memory first |
| [Arrow](https://arrow.apache.org/docs/format/Columnar.html) | large tables | numbers packed side by side, as a kind's column is in memory | each field of a record has a column of its own |
| [Kaitai Struct](https://doc.kaitai.io/user_guide.html) | describing files that exist | fields at places, enums and limits | the description lies outside the file |
| [USD](https://openusd.org/release/usdfaq.html) | scenes made of other scenes | an original, and what differs from it | a change names its target by a path, so it is lost when the target is renamed or moved |

Four choices follow from what a source is for:

- **A field is known by the node that declares it.** Formats that know it by a number have people write the numbers, since a name is all else
  they have. A field here has a number only where a file of another system gives it one.
- **Records are declared as nodes, with no language of their own.** A declaration then has an id, notes, and things that point at it, and it is
  compared and merged as everything is. Text is one way to show it.
- **Nodes are packed in the file and are tables in memory.** A node of a program's source takes about 13 bytes in its file and 86 in memory.
  A file that is used where it lies would be several times as large, and a program only has the chunks in memory that it reads.
- **The tree stays.** Layers, pages and statements have an order that means something. What the tables end is walking the tree to find things.

## Layout

```text
src/source/    the nodes in memory
src/kinds/     kinds, records and enums, and a payload put into another record
src/file/      blocks, the index, saving, copies
src/change/    steps, comparing, merging, trees read again
src/text/      a source as text
src/cli/       the command line
src/bytes/     numbers, SHA-256 and Deflate
src/*.rs       records as nodes, other sources, checks, trees, builds
tests/         a file for each of those
tests/files/   sources to try a reader on, each with what it reads as
```

`cargo test` runs them all, and the examples on this page.
