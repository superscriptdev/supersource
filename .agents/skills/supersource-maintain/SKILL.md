---
name: supersource-maintain
description: Compare two states of a Supersource file (.ss), merge work that came from one state, put a part of one state into another, make a build for those who only use it, and compact a file. Use for conflicts between two copies of a source, for telling what changed, and when a file has grown with its saves.
---

# Compare, merge and look after sources

The command is `supersource`. `cargo build --release` in the Supersource repository makes it as `target/release/supersource`.

## What changed

```sh
supersource diff before.ss after.ss
supersource hash a.ss n12
```

Both files have to hold states of one source, which `stat` shows by its source id. Likeness of content says nothing of that. `diff` ends
with 0 whether or not there are differences. `hash` of a node is the same in two states when the node and all under it read the same, and
`--children` gives one for each part, so you see which part changed without reading it.

## Merge

```sh
supersource merge common.ss ours.ss theirs.ss merged.ss
supersource check merged.ss
```

`common` is the state that both came from. With another one the merge takes old things for new. The order of ours and theirs matters, since
ours stands where both can't.

It prints what both sides changed and what came of it:

| | |
|---|---|
| `agreed` | both made the same change |
| `both` | both changes are in it |
| `conflict` | two versions of one thing, and ours stands. The line says what theirs was |
| `impossible` | theirs has no place here, such as a move into a node that is gone |
| `renamed` | a new node of theirs has another id here, since ours used its id |

It ends with 3 when there is a conflict or something impossible, **and the merged file is written all the same.** Read those lines, and put
what should stand with [supersource-edit](../supersource-edit/SKILL.md). Tell whoever asked about each one. Keep the three inputs until
that is settled.

## Put a part of one state into another

```sh
supersource graft into.ss from.ss out.ss n12 n40
```

The trees named become what `from` has, with the ids they have there. One that `from` has no more is deleted. It is refused, with every
reason, when something would be left pointing at nothing. Naming that node too is often the answer.

## Builds and size

- `supersource build a.ss game.ss` makes a source without what only editing needs, compressed, with the state it was made from. The edited
  source stays as it is, and the build is no place for further work.
- `supersource compact a.ss` writes the file whole, without what saves left behind. `stat` says how much that is. `--level 6` compresses it
  as well. The state and every id stay the same.
- `supersource changes work.ssch` shows the steps in a file of changes and the state they stand on.

A file that another program has saved into since it was opened is refused with 3. Run the command again, and it works on the newer one.
