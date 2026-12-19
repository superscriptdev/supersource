# Supersource

Supersource is a file format for graphs, and a filesystem for what is stored in them. Programs keep content in one common form, name its
parts and link them, so one set of tools can search, check, compare and merge all of it.

A source is a graph of nodes. Each has an identity that lasts, a kind, a payload, children in an order and references to other nodes.
What the nodes stand for is up to the programs that use it. They may be a document, a data set, a scene, a program, or all of those in
one source.

```text
doc  "Floor plan"   n0
  room  {width 4.5, height 3} "Kitchen"   n1
  room  {width 2, height 2} "Hall"   n2
  note  "Is the door wide enough?"   n3
    --about--> n2
```

- **Every file says how its own bytes read,** so a program that has never heard of a kind can show it, check it and merge it field by
  field.
- **Work from several people comes together node by node,** word by word in a text, and nothing is lost without being told.
- **A large source opens at once.** Parts are read when they are asked for, a save writes what changed, and a copy can hold some of it.
- **A save that is cut short leaves the file as it was.**
- **A source is text when you want it to be.** `cat` prints it and `put` takes it back, for a person, a script or an agent.

It is one library and one command in Rust, with no dependencies.

## Getting started

```sh
cargo build --release
target/release/supersource help
target/release/supersource cat tests/files/records.ss
```

| | |
|---|---|
| [DOCS.md](DOCS.md) | how to use it, from the command line and from Rust |
| [FORMAT.md](FORMAT.md) | the file byte by byte, for a reader in any language, with files to try it on |
| [VOCABULARY.md](VOCABULARY.md) | what each of its words means |

## Skills for agents

`.agents/skills` has three, which an agent without automatic discovery can read directly:

- [supersource-inspect](.agents/skills/supersource-inspect/SKILL.md): find nodes, follow references, see what a kind holds and what is
  wrong with a file.
- [supersource-edit](.agents/skills/supersource-edit/SKILL.md): change nodes, payloads and references as text, and declare records.
- [supersource-maintain](.agents/skills/supersource-maintain/SKILL.md): compare states, merge them, put a part of one into another, build
  and compact.
