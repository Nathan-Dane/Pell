# 2. One persistent document history

Accepted in [PR #168](https://github.com/Nathan-Dane/Pell/pull/168).

## Problem

A person can keep typing while a save runs, undo earlier work and start
a different edit. The writer still needs the exact bytes it captured.
The editor needs the latest selection and an unambiguous answer to which
revision a command targets.

## Decision

Use the persistent piece tree as the sole production implementation of
[Document](../../crates/document/src/lib.rs). It replaces Ropey. There is
no runtime backend choice. Keep the public contract in UTF-8 byte ranges,
checked conversions, immutable snapshots and directed edit outcomes.

The balanced tree shares immutable UTF-8 blocks and tracks byte and
UTF-16 lengths. Edits reuse unchanged subtrees. Adjacent insertions can share surrounding
structure without combining Undo steps. Undo and Redo move between stored
roots and advance the revision. A different edit after Undo detaches the
unused Redo branch. A reader can keep an earlier root alive independently.

[Actions](../../crates/actions/src/lib.rs) binds edits to sessions and owns
application cleanup. Document offers a reservation callback at an effective
fork and returns the discarded branch as an opaque value. Views captures a
shared reader for a validated save. Storage receives a borrowed snapshot
and the original prefix. Neither file policy nor native scheduling belongs
in the tree.

## Consequences

Snapshots avoid copying the entire note on capture. They can extend the
lifetime of text, and fragmented edits can retain many paths. Releasing
the last owner can be expensive. The application reserves background
cleanup capacity and can refuse an operation before mutation when busy.
This bounds outstanding owners without imposing a byte ceiling on history.

The desktop edit limit and the distinction between editing and inspection
remain unchanged. A wider internal coordinate type does not establish that
larger files are safe to edit. Revisit limits only with evidence for
admission, memory, reader lifetime, save fidelity and interaction latency.

Use the [history trail](../trails.md#edits-and-history) to check changes
against flat text, independent snapshots and public workflows.
