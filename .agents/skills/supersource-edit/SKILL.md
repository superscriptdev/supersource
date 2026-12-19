---
name: supersource-edit
description: Change a Supersource file (.ss) by writing back the text that `supersource cat` prints - add, change, move and delete nodes, payloads, tables and references, declare records and kinds, and start a new source. Use whenever something in a source has to change and no program with a text form of its own writes that content.
---

# Change a source as text

The command is `supersource`. `cargo build --release` in the Supersource repository makes it as `target/release/supersource`. Where a
program has a text of its own for its content, such as a language's notation, write through that.

## The loop

```sh
supersource find a.ss table prices           # which node it is
supersource cat a.ss n4 > n4.txt             # that node and what is under it
supersource put a.ss n4.txt --dry-run        # what your edit of the text would change
supersource put a.ss n4.txt                  # and changes it
```

`--text '<text>'` gives a short text in place of a file, and `-` reads it from standard input. Print the node you mean to change and no
more. When `put` says a node has changed since it was shown, print it again and make your edit in that. `--force` would put the older
text over the newer work.

## What the text means

An outermost line names a node that is there, by its id. That node becomes what the text says, with everything under it.

- **Change a value** where it stands. A field that is left out has its default.
- **Add a node** as a line without an id, where it should go. End the line with `@name` to point at it from elsewhere in the text, as
  `--about--> @name`. Whether a part gets a node of its own or stays in a payload is in [DOCS.md](../../../DOCS.md), "One node or several".
- **Move a node** by moving its line, with its id and what is under it.
- **Give it another kind** by changing the first word and keeping the id.
- **Delete a node** by leaving its line out. What is under it goes too, and `put` says how many references are left without it.
- **Keep what you leave out** with a line `...` among the children. Lines before it go first and lines after it last, so this adds a
  paragraph at the end of a long document:

  ```text
  doc  n0
    ...
    paragraph  "First draft"
      --about--> n7
  ```

- **Keep a long payload** by leaving `<200 bytes>` as it is printed.
- **A line without a payload** leaves the payload there is, and `raw 0x` empties it.

`put` gives a new node its id, so leave it out, and let each id stand on one line. Text has JSON's escapes. A name that is no single word stands in
double quotes.

## Kinds from another source

`--kinds library.ss` lets the text use kinds that this source has no node of. What a source declares itself is there without it, and
`supersource kinds library.ss --declared` shows each with its fields.

A node of another source is named by two nodes, and everything points at the second:

```text
  dependency  {source 0x0000000000000000000000000000beef} "library.ss"   @library
  external  {node 5}   @far
    --of--> @library
```

## Declare records

```sh
supersource new library.ss --root library
supersource put library.ss records.txt
supersource kinds library.ss --declared
```

```text
library  n0
  ...
  record  {} "Room"   @room
    field  {holds f32} "width"
      unit  "metres"
    field  {holds text, body true} "name"
    field  {holds text, lists 1} "notes"
    field  {holds reference, lists 1} "opens to"
      --holds--> @of_room
  kind  {} "room"   @of_room
    --holds--> @room
```

A field holds `i8` to `f64`, `bool`, `text`, `bytes`, `raw` with how many bytes, `record` with `--holds-->` to a record or an enum, or
`reference`, with `--holds-->` to a kind when its nodes are of one. `lists 1` makes it a list. A text or a list that is not the `body` is a node of its own, whose kind has the field's name, and a reference stands
under the node as `--"opens to"--> n5`. DOCS.md,
"Kinds and records", has the rest.

Rename and change a declaration by its id, so it stays the one it is. `supersource migrate a.ss library.ss` then puts the payloads of a
source into the records as they are declared now, or names each value that has no place in them and changes nothing.

## After it

`put` refuses a text whole or makes it whole, and names the line that is wrong. A payload outside what its kind allows is refused too. It
ends with 1 for a wrong call, 2 when a file can't be read or written, and 3 when the text is refused or another program has saved into
the file meanwhile. Print the node again to see what it became.
