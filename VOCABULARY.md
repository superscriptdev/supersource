# Vocabulary

The words Supersource uses, one meaning each. A word that needs a qualifier to be understood is two words, and the second
meaning gets an entry of its own.

Supersource is a file format for graphs, and a filesystem for what is stored in them. These are the words for what it stores,
how a stored thing is identified, and how it lies on disk. Words for what is built on top, such as a language, a document or an
editor, belong to those. The ones most often taken for the format's are listed at the end.

## The model

**source**: A graph of nodes with one identity. It is what is opened, saved and shared, and it lies in one file.

**file**: The bytes a source lies in. Moving, renaming or copying the file leaves the source it holds the one it is.

**state**: A source as it is at one moment. Two files that read as the same nodes hold the same state, however they were saved.

**node**: One element of a source: a kind, a payload, ordered children and ordered references, named by its id. What a node stands
for, such as a paragraph, a mesh or a table row, is for whoever defines its kind to say.

**root**: The node a source starts from. Every other node is under it.

**child, parent**: Containment. A node has one parent at most, and its children are in an order. Containment is a tree, and says
what is part of what.

**tree**: A node with everything under it.

**reference**: An edge from one node to another. References cross the tree and make it a graph, and they say what is about what.
A reference is an entry in its node's ordered list with no identity of its own, so anything that has to be pointed at is a node.

**relation**: What a reference means, such as `about` or `calls`. It is identified as a kind is.

**data**: The bytes a reference carries, such as which row of a table it means. Its relation says how they read.

**unbound**: A reference that has no target yet. Its data says what it waits for, such as a name. Storing one is fine.

**dangling**: A reference whose target is gone. Deleting a node never touches the references to it, and what one that dangles means
is for the application to decide.

**payload**: A node's own bytes. Its kind's record says how to read them. A payload of more than 64 KB is **large** and lies in
chunks of 1 MB, which are read when they are asked for.

## Identity

**id**: The number that names a node in its source. Each is given out once, so it names one node or none, ever. It is written as
`n12`.

**next id**: The id the next new node gets. One below it with no node was deleted.

**source id**: 128 bits, made when a source is created. A copied file holds the same source, and giving the copy another identity is
a deliberate act.

**state's hash**: A SHA-256 of a state. The source id says which source, and the state's hash which version of it.

**tree's hash**: A SHA-256 of a node and all that is under it, the same wherever the tree lies and whatever ids it has inside. It
tells in one comparison whether anything in it changed.

## Kinds and records

**kind**: What a node is. A kind points at the record or the enum that its payload is. A node can be given another kind and stays the
node it is.

**identity of a kind**: The source id of the library that declares it and a number there. A rename keeps it. Relations, records,
enums, cases and fields have one too.

**name**: What a kind or a relation is called. Two kinds may have one name, and their identities tell them apart.

**library**: A source that declares kinds. Any source can.

**record**: What the bytes of a payload or of a reference's data are: fields, each with a name, a type and a place.

**field**: One value of a record. It lies **in place** in the record's bytes, or it is the record's **body**, or it is **apart**, a
node of its own whose kind is the field.

**body**: The one field that lies after the others and goes on to the end of the payload: a text, bytes or a list.

**enum**: A value that is one of some **cases**, such as `none` or `far`. A case may hold fields of its own.

**shape**: The word of [FORMAT.md](FORMAT.md) and the library for either, a record or an enum.

**layout**: Where the bytes of a record or an enum lie. Two with one layout read the same bytes alike, whatever they say of them beside
that, and a layout has a hash.

**default**: What a field is where nobody says. A new field has it in the nodes that were there before it.

**unset**: A field of a record whose fields may be missing, when it is. So a record can say one field of another alone.

**fact**: A yes or no that a kind says of its nodes: that the order of their children counts, that a node
holds one at most, or that they are for the editor alone.

## Beyond one source

**dependency**: A node that says once which other source this one names, in which state, and where to look for it.

**external**: A node that stands for one node of a dependency. References point at it as at any other node.

**locator**: Where to look for a dependency. The source id and the state's hash say whether what is found is it.

**pinned**: Said of a dependency that names one state.

**build**: A source made from an edited one for those who read it, play it or run it, without what only its editing needs.

## On disk

**block**: A run of bytes with a hash. Nodes, chunks of large payloads, the index and what the kinds are lie in blocks.

**chunk**: What a file is read and saved by: a block of nodes that lie near each other, or a megabyte of a large payload. The index says
what is in each and where it lies, so a source can be read a chunk at a time.

**index**: The list of every chunk. It is enough to show what a source holds, and to ask for the rest.

**head**: The block that says what a file holds now. A save writes a new one, and two **slots** at the start of the file say which is
the newest.

**copy**: A file of the same state, which may lack some of the chunks and knows which.

**dead**: Said of bytes in a file that no head names, since a save wrote others in their place. Compacting a file leaves them out.

**described**: How much a file says of its kinds: the hash of each layout (**sealed**), that and the state of its library, its whole
record or enum, or that with notes and units.

## Change

**change**: One thing done to a source: add, delete, move, retype, set, splice, connect, disconnect, or say what a kind is.

**splice**: Some bytes of a payload put in the place of others.

**step**: Changes that are made together or not at all. Making one answers the step that takes it back.

**merge**: Two states that came from one, put together. What both sides changed is a **decision**, and where they can't both stand it
is a **conflict**.

**graft**: A tree as one state has it, put into another state under the same ids.

**rewrite**: A tree read again from something without ids, put in the place of the one that was there. The nodes that are the same are
**matched** and keep their ids.

**foreign file**: A file of another program that holds a state of a source, such as a picture it was read from or is written to.

## Not the format's words

These belong to what is built on Supersource. A source can hold any of them, and the format has no opinion on what they mean.

- **history, journal, commit, branch, version control**: which steps and states are worth keeping is for an application to say. The
  format supplies identities, hashes and nodes to keep them in, and the library steps and merging.
- **who**: who made a change, and who may.
- **prefab, instance, override**: an original and what follows it. They are nodes with references, and what following means is for
  the application.
- **colour, icon, layout on a screen**: how a kind looks.
- **document, program, scene, paragraph, function**: kinds, which libraries declare.
- **scope, declaration, binding**: what a name means is a language's question. The format says whether a reference is bound, unbound
  or dangling.
