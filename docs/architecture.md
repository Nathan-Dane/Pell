# How Pell fits together

Pell has two hosts. Desktop opens real files. Gallery exercises controls
with sample data. Both use the same Rust editing code and GPUI kit.
See [why GPUI](decisions/0001-desktop.md),
[why one document history](decisions/0002-document.md) and the
[implementation trails](trails.md) for code and checks.

## Ownership map

Follow an edit from UI through Views and Actions into Document. Follow a
save from Views through Actions into Storage.
Actions also runs opt-in draft capture and restores known drafts through Storage.

[Edits](#changes-have-one-owner) · [Input](#input-and-composition) ·
[History](#document-history-and-lifetime) · [Files](#file-operations) ·
[Folders](#folder-browsing) ·
[Native UI](#native-presentation) · [Gallery workspace](#gallery-workspace) ·
[Clipboard](#plain-text-clipboard) ·
[Formats](#extend-a-format) · [Table styles](#table-commands-and-styles) ·
[Checks](#pull-request-gates)

| Package group | Responsibility |
| --- | --- |
| document | Revisioned content and one undo and redo history |
| contracts | Typed command registry, required permissions and discovery order |
| runtime | Single-use window and folder bindings for sidebar size, Refresh and Collapse all |
| intents | Named menu actions, groups, branches, quantities and decision roles |
| interface | Portable interaction, layout and semantics for these declarations |
| host | Sequence input, one pending typed request and its checked outcome |
| trace-renderer | Independent cell output, hit testing and semantic input for adapter tests |
| actions, mcp | Session-bound edits, opt-in draft capture and restore, file jobs, folder reads, checked settings and style changes and admission in Actions, in-process command discovery and grants in MCP |
| storage | Bounded inspection, folder listing, reads of listed files, disk versions, checked file publication and draft journals |
| file-metadata | Platform-specific file metadata checks and Windows folder handles for storage |
| navigation | Source anchors, grapheme movement and literal search with exact or case-insensitive matching |
| settings | Parse and rewrite versioned, sparse TOML preferences and combine contrast choices with system requests |
| layout | Reserved for configurable island layout |
| views | Design intents, portable pane state, intent routing, file lifecycle, the folder each window browses and what tools, file types and icons mean |
| design | Portable tokens and placement rules |
| ui | GPUI controls, measurement, painting, icon shapes and native event translation |
| platform | Activation, window geometry and native capabilities |
| appkit | macOS accessibility focus forwarding and application termination |
| windows-caption, clipboard | Native caption, Windows startup dialog and plain-text clipboard bridges |
| apps/desktop, apps/gallery | Desktop host wiring and isolated production control examples |
| formats/core, families, adapters | Format identity, shared semantics and dialect defaults |

### Core, design intents and interface

Design each interaction in three layers. Use these boundaries when changing
an existing surface, preserving its behavior as decisions move to their owners.

**Core** owns domain state, invariants and effects. It exposes facts,
capabilities, stable typed commands and results. Recheck permissions and
live targets when executing a command. Keep presentation and input devices
out of Core.

**Design intents** describe what a feature offers. In Views, declare the
panel kind, meaningful groups and relationships, labels, content, current
values, capabilities, availability and semantic roles. Bind actions to
checked commands by typed reference. Preserve meaningful domain order,
such as sorted file results, and identify the selected result.

The **interface** interprets those roles consistently for each panel kind.
Its shared policy chooses controls, layout, spacing, focus and selection
order, navigation, keyboard behavior, dismissal and accessibility. Keep
that policy portable so another framework can reproduce the experience
from the same design intents, conventions and runtime context. Native
adapters measure and paint controls, manage physical focus, bridge native
accessibility and translate input into semantic events.

For example, consider **Undo** in **All actions**.

1. Core reports whether Undo is available and rechecks authorization,
   session and revision before applying it.
2. Design intents declare the Undo label, action role, availability and
   typed binding to the checked Undo command.
3. The interface applies the menu's spacing, traversal, shortcut and
   accessibility rules. It routes activation through the binding. On
   success it dismisses the menu and returns focus to the text.

Consider two panels of the same kind. One declares **Save** (execute)
then **Cancel**. The other declares **Cancel** then **Export** (execute).
Both show Cancel on the left and the execution button on the right, with
the same spacing and traversal by role. Execution always goes to the right
of a cancel or null action, regardless of declaration order. Position alone
never grants consent or makes a destructive action the default.

Use the smallest typed model for each surface. Features that use existing
patterns require zero interface changes. Extend the shared interface once
when a genuinely new interaction pattern calls for it.

## Changes have one owner

An actions session owns the document and binds its revision to a session
identity. Document owns the text and history. Views resolves semantic targets
against the current session. Actions checks the expected session identity and
passes the expected revision to document for Replace, Undo and Redo.
For every replacement, actions checks the expected snapshot, the UTF-8 range
and any byte limit before scanning the incoming text for raw controls.
Tabs, carriage returns and line feeds are allowed. Callers authorize access before
dispatch. The pane owns selection, a reading anchor, zoom and transient
composition. Changing views leaves bytes, dirty state and history intact.

Replace, Undo and Redo return the resulting revision, bound to the session
as a snapshot in actions and in-process MCP. A delta describes the full
replacement in half-open UTF-8 byte ranges. Read `old` against the supplied
snapshot and `new` against the result. Insertions have an empty old range,
deletions an empty new range. Undo swaps the ranges and Redo restores their
direction. If an accepted replacement is identical, it returns no delta and
preserves the revision and redo history. Refusals leave text and history unchanged.

## Input and composition

Each editor has a pane. Capture the target for each event, even before a
repaint. It binds the pane instance, selection generation and session
snapshot. Moving away and back invalidates queued input.

| Value | What it carries |
| --- | --- |
| `SourceCapture` | Event target, selection, viewport and any mark, without copying committed text |
| `SourceInput` | Full display projection including the mark and the original capture |
| `SourceWindow` | Requested text with absolute projected coordinates. Selection and mark can extend past its bounds. |

Use the original capture to authorize a command. Native UTF-16 offsets
include preedit. A reading anchor remains in committed UTF-8 bytes.

### Composition and admission

Each source pane can overlay its selection with transient marked text.
Start composition against a captured target and retain the returned handle
for every callback. The mark has its own directed selection in UTF-8 bytes
relative to the mark. Movement, cancellation and effective edits discard it.
Only commit submits the final text through the checked replacement path.
Even an identical commit retires the handle. A restart at the same target
gets a fresh handle, so late callbacks cannot affect the new mark.

The platform can finish a composition before GPUI delivers a pointer press.
That commit is ordinary checked input, whatever was pressed. It adds one undo
step only if it changes document bytes. An identical replacement preserves the
history, so Undo would then reverse an earlier edit.
Controls must not restore, repeat or drop it. A control that leaves focus in the
text, such as Files opening a dock or its splitter, also leaves any mark that
survives the press. Opening a sheet moves focus and cancels one.

`Session::new` preserves the supplied text without imposing a byte limit.
Undo can restore original controls. Both `Session::bounded` and
`try_bound_fresh` check the entire initial text for size and raw controls.
Views configures bounded actions sessions for the sample, untitled notes, opened
notes and temporary copies. A temporary copy reserves the original BOM outside the
editor's byte coordinates. Inspection offers a copy only after the complete
first page matches an admitted session. The presenter checks proposed preedit
and final text against the committed range before changing the pane selection.
Actions enforces the session's byte limit and raw-control admission on
replacement, including through the in-process grant. The application limit
is [defined in Document](../crates/document/src/lib.rs). It applies to the
whole UTF-8 file, including the leading BOM. A standalone Document can
accept other sizes.

## In-process editing grant

[Contracts](../crates/contracts/src/lib.rs) declares each operation once.
The same registration supplies a typed document, folder-visit or window command
and its public discovery entry. Contracts has no dependencies.
[Actions](../crates/actions/src/command.rs) defines the ports and keeps the
existing definition names available. The [MCP client](../crates/mcp/src/lib.rs)
uses Contracts for discovery and Actions for invocation. A command's scope
selects the kind of target. The client still checks the live grant on each
request and delivery. Only an explicit dev-dependency lets its
[integration tests](../crates/mcp/tests/shared_commands.rs) use Views to
check shared undo history and grant isolation across real windows.

The client lists Read, Replace, Undo and Redo without a grant. A host grants
read or edit access to one open item and session. Edit includes reading.
The trusted host builds the `Client` and passes only that client to request
handlers. A raw port already gives full document editing authority without
a grant check.
Revocation, a different target or insufficient access returns `Denied` before
checking the requested revision. Saving stays outside the grant. Desktop and
gallery create no client and there is no listener.

[Window sessions](../crates/views/src/window/edit.rs) bind a fresh port to
the named tab without changing focus. Reads copy at most 128 KiB of committed
text, excluding the BOM and preedit. A closed tab or stale snapshot requires
a fresh target. Inspections and bundled notes without file details cannot
supply a grant. During tab or window close, a pending close decision, a
parked comparison or composition, edits return `Busy` immediately. The port
does not queue them. A save blocks a table edit while Source remains editable.

A host must report `HostInput::Held` on each request while it holds unfinished
input for that document, even in a hidden pane. This includes cell, heading,
filter and width input, pending clipboard work, drags, queued commits or saves,
the Rows and columns menu, file pickers, comparisons and modal decisions.
Reads remain available. Repaint after an accepted change. The editor delivers
each outcome once to the pane and updates table history even in background tabs.
For a passive pane, each outcome must start at the pane's snapshot.
Navigation checks scalar boundaries and maps anchors by byte offset. At an
insertion or inside replaced text, affinity chooses the side. If endpoints
meet or cross, keep one caret at the mapped head. A changed initiating edit ends at the new
range's end. An identical replacement leaves both selections alone.

### Read-only Find

The [Find client](../crates/mcp/src/find.rs) checks document Read access
before capturing `find.search` and again before returning hits to the same
grant. Edit includes Read. Only documents with a session snapshot can use
this route. The host runs the cancellable scan off the input thread. A
cancelled scan returns no partial results. `find.step` consumes a completed scan
once to return the next or previous match from a supplied position, with
optional wrapping. It rechecks the initiating grant and current view before
returning the match, its index and whether it wrapped, without moving the
selection.

[Window sessions](../crates/views/src/window/find.rs) check the named tab,
content and displayed view on delivery. A filter change can retire a scan
even when the document revision is unchanged. Results carry the snapshot
and either Source byte ranges or file record and column pairs in display
order. Search leaves the active tab, selection and history unchanged.
Reveal stays outside MCP because the window cannot check unfinished native
cell input and gestures.

## In-process Files grant

The [Files client](../crates/mcp/src/files.rs) needs a separate Open grant
for one visit to a folder. Returning with Back starts a new visit.
`files.list` checks up to 128 displayed positions from the supplied offset
and skips rows that a refresh has retired. Follow `next_offset` even on
an empty page. Only its absence ends the scan. `files.open_listed` takes the
browser's row token and checks visibility again. Neither command accepts
a path. The completed request returns a tab ID and whether the file was
already open. Reading or editing the document still requires its own grant.

Discovery lists `files.full` and `files.restore` as window commands requiring
View. A folder visit cannot supply a window binding. Within a visit,
`files.collapse_all` requires View and `files.refresh` requires both Open
and View. No MCP grant provides View. The Files client
refuses Collapse all before querying the target. Its port cannot change
expansion or schedule a refresh. Listing cached rows remains Open only.

The [window port](../crates/views/src/window/files.rs) uses the same read
slots, pins and ownership checks as the sidebar. The first file opened in
an empty window becomes active. Later opens stay in the background. Reusing
an existing tab preserves its edits, history and focus. A pending read
blocks closing a tab. A new request returns `Busy` during a close check or
close decision without interrupting either. Window close cancels queued
reads immediately and dispatched reads when their replies arrive.
Cancelling the close does not restart them. Only the initiating grant can
poll the result, and revocation or a change of visit denies further requests.

## Document history and lifetime

Document owns a persistent piece tree and one revisioned history. The tree
shares immutable UTF-8 blocks between revisions. Adjacent insertions can
share a path while each effective edit keeps its own Undo step. Balancing,
block sizes, UTF-16 summaries and insertion packing stay inside Document.
Consumers must tolerate any chunk boundary between Unicode scalars.

Byte ranges preserve the BOM and original line endings. Reject endpoints
inside UTF-8 scalars or UTF-16 surrogate pairs. Streamed construction
requires an explicit byte limit and rejects malformed or excess input.
Read-only file inspection keeps its own admission policy.

Borrow chunks from `Document::content()` for a checked range. A retained
`TextSnapshot` shares storage and carries no session authority. Keep the
Actions snapshot for dispatch. Before borrowing removed chunks, verify both
ends of the session transition. Unrelated edits can have identical ranges.

When an edit would discard Redo, `replace_with_reservation` lets the caller
reserve cleanup capacity before mutation. Refusal leaves history unchanged.
The caller owns the opaque discarded branch and chooses where to release it.
Document has no dependency on a worker, application lifetime or file policy.

Desktop and gallery start the Actions disposal worker before constructing
sessions. An enrolled session, a shared save reader or a detached
branch holds a reservation until destruction finishes. Session admission leaves slots
for saves and branches. The UI kit depends only on Views for these workflows.
Shutdown stops admission and joins the drain when all producers are gone.
A surviving owner keeps the detached drain alive while the process runs.
Reservations bound enrolled owners. History size remains uncapped.
The application has 256 slots. New sessions leave eight available for
captures and discarded branches. A fresh untitled session can retry
enrollment before its first edit.

A host can protect a bounded session with a draft. `Session::protect` returns
the draft worker, and `Session::apply` hands each effective edit to the capture
after it succeeds, so typing, Undo, Redo and the MCP grant share one route.
The host opens the Actions `DraftStore` off the input path and supplies it to
the worker. The store and journal stay private. The worker reports a stable
draft identity once a checkpoint exists.
The first effective edit starts the draft. The input path only sends one
bounded change, offset by the editor's BOM, into a queue of one, and never
waits or touches the disk. After a missed, refused or failed change it sends a
checkpoint before any other edit. A failed checkpoint makes the worker refuse
queued edits until a checkpoint succeeds, even when the journal still holds
the same text. A checkpoint reservation leaves seven of the eight transient
slots, so saves and discarded branches keep priority. Queue or reservation
pressure makes protection lag. Replies are bound to one capture. The session
reports the durable sequence, lag and the last failure as separate facts.
On disconnect it drains pending replies, reports a broken pipe alongside the
last durable sequence and stops reserving checkpoints. Editing continues.
Dropping either side keeps the draft.

Off the input thread, Storage leases the original draft and verifies its
journal. Actions opens the verified text in a bounded session with fresh
history and returns the encoding prefix, display label, verified sequence
and replay diagnostics. Restore releases the lease before returning and
leaves the original intact. It writes no checkpoint, so it works even when
the draft store is full or recovery is off. Session admission can still
fail. The host can protect the modified copy separately.

Views adopts the session as an untitled Source document with the recovered
BOM and first logical newline policy. It starts without a saved baseline,
file binding or edit grant. Even an empty recovery counts as modified and
requires checked Save As. The receipt establishes a baseline for the exact
bytes written, so edits made while saving stay modified. No desktop host
enables draft capture or restore yet.

## File operations

Views owns the portable `FileLifecycle`, including the operation generation,
kind, selected path and retry state. Its pending Close, New or staged Open
decision survives cancellation or failure of a child Save As. The kit owns
focus, press guards and scheduling. Desktop supplies the built-in formats. The kit schedules
file work off the input thread. Actions resolves open targets, converts
inspection pages and submits checked snapshot writes to Storage. Views checks picker and worker
replies against the current operation and source.

Storage reads original bytes at absolute offsets from one held handle.
`Reader::window` returns up to 8,192 bytes without trimming split characters.
`opening` returns the complete file through 131,072 bytes, including unsafe
bytes. Reads that reach the stamped length request one extra byte to
verify EOF, even for an empty file. Unexpected data invalidates the read.
Above the editing limit the opening requests 8,195 bytes once. Only the first 8,192
reach the logical window. The last three resolve the UTF-8 boundary for
page zero, which consumes the pending opening without a second data read.
A 64 KiB logical probe would therefore request 65,539 bytes in eight reads.
`TextCheck` carries incomplete characters between windows and reports the
first unsafe byte in file coordinates. Only verified EOF ends the stream.

Actions exposes the same window shape for a captured session with its
original prefix and for a shared reader. A generation identifies that reader
across pages and jobs. Neither source grants write access. Storage checks
length and modification time around reads and before returning a pending
page. A short read or changed stamp invalidates the result. Replacing a
path leaves the original handle in use. A same-length change with a restored
timestamp can escape these checks.

A picker holds target metadata. Open needs no draft. Direct Save and an
accepted Save As validate the target before capturing a reader. Clones of
`SavedText` share one reservation. Writers borrow the prefix and snapshot
for the duration of a checked write. A busy capture reports failure and
preserves a still-valid comparison for retry. Cancellation has its own path.

Desktop Open stages an editable session only when inspection admits the
complete text and storage can bind the same bytes to a writable file version.
Other readable inputs stay in inspection. Views words the reason from the kind of
error Storage reports, and claims no cause that the kind does not prove. Launch paths use the same eligibility checks as Open.
The Actions workspace owns the ordered open items, the active identity and
the close sequence. Each desktop item contains an editor with its own session
or a read-only inspection. Switching changes which item receives native input.
Closing the last item leaves none active. The kit's `empty` module then offers
New and Open, and a further close request closes the window.
Callers handle the missing item instead of assuming one, and never keep a blank
document in its place. File commands then name an explicit empty source, which
allows only New and Open. Saves refuse without an active item.
The first item added to an empty workspace becomes active, even in the background.
Moving a tab names two open identities. The workspace refuses a retired one or
a move during a close, and keeps the active item and pending jobs unchanged.
The kit keeps the parked viewport and scroll handle keyed by open identity.
During window close, the workspace reviews the active item first and keeps
every item alive until the window closes. Cancel returns to the original
item. Views still validates each individual save or discard. Recent paths are kept only in the current window. Editing a separate copy grants no authority over the source.

Actions issues a process-local OpenId for each open item, including inspections.
The desktop carries it with the screen and resolves it to a tab position only
when an activation arrives. Closing or replacing the item retires that ID.
A checked file can also match its held object after a rename. An Open follows
links to find that object, and a write never does. The match allows activation
only. Conflicting matches stop the operation. An uncertain peer
binding blocks Save As to a new destination. A checked save to the original
path still reaches the version check, even if a peer is offline.

Platform registers for native file URLs before the application runs. The
callback queues local paths and wakes the desktop outside the callback.
Views admits system paths through the same workspace reservation as picker
reads. A system path has no draft dependency. Its origin only determines
focus, even if admission waits for Save, a close decision or a free slot.
The host delivers system replies in request order, keeping the first launch
handoff and each ownership retry ahead of later replies. Each waiting queue
holds at most 1,024 paths. Overflow and invalid events raise a file notice.

Actions tracks up to eight accepted Opens per workspace. Each has a separate generation. Only
the latest request can take focus, and only while its source is still current.
With no active item, the first result to arrive takes focus and later ones stay
in the background. A picker opened then stays valid if a document arrives first.
The kit mounts that document at once and keeps the picker's request. Its later
answer cannot move focus or end a composition in the document. The empty window
has no menu, so failures appear as status messages beside its buttons.
Before a picker reply changes anything, the host asks `FileLifecycle::awaits`
whether its generation and kind are still current. A file chosen after the same
document changed becomes `FileError::Stale`. The host reports it without moving
focus or ending a composition, unless a comparison is waiting or a close question
is open. Those finish the composition and take focus again. A late cancel reports
no error.
If the set of file bindings changes before delivery, the worker checks the
current paths and held versions again before installing any loaded session.
A competing match activates the existing owner or leaves it parked.

Views' `WindowSessions` holds the workspace and parked save comparisons.
It collects the workspace's own file targets before scheduling a job. A
worker receives a single-use request. The host returns the reply without
choosing its recipient. Actions matches the generation and original owner,
then Views checks the receipt against that session. Inspection pages use
their own tickets. The native kit owns focus, scroll and notice placement.

The header menus show one live list at a time: open tabs, recent files or
unsaved tabs. `Page::List` names it, and the list stays under the menu that led
to it. Each visit starts a new list with an empty filter, its own scroll
position and one focus target per open identity or recent path. The menu retires
it when it closes. Row slots are never reused in a window, and only a press on
the list's own rows is cancelled when that list changes. The menu returns lost
focus to the filter. A row's tooltip and keyboard hint keep only its identity
and look up the path each time they draw. Its accessible description uses the
path that `OpenTabs` or `RecentFiles` prepares when a document changes. The last
input decides which hint can show. A keyboard hint belongs to one focus move and
one menu page, and only a visible row can paint it. It fits on one side of the
row's painted bounds, measured in device pixels, and splits a longer path into
pages, so only the lines on screen are shaped. Losing the active window ends it
without waiting for a frame. `viewport::list_cue` paints the scroll position in
the surface's inset, outside the rows and without input. The sidebar's splitter
starts past it, so pressing the bar never resizes.

Files and these lists share one search face in `field::search`. `Fit` takes its
measurements from the search that Design places in Files. The `TextField` inside
keeps the text, focus, input method and accessible node, and each host keeps its
own filter. File names use the bordered field instead.

The UI's `sidebar` module owns whether Files is hidden, docked, a sheet or full.
Design's `placement::browser` decides which form fits and places the panel, its
edge and the document pane together, then everything inside the panel. Design's
`Space` surface role supplies the color, edge and shadow, and `SpaceSheet` the
color over the document. An empty window draws
no sidebar and leaves its form, width, search and place for the next document.
Every change of form starts a new epoch, which retires pointer presses, held
keys and the open menu from the previous one. A sidebar behind a header menu, and
a dock behind a decision, only paint, so nothing moves. Save conflicts, decisions
and native file pickers replace a sheet. A direct Save does not. A finished Open
cannot take focus from either form. A sheet returns lost focus to its search. A
dock does so only for its own controls, so it never takes focus from the text.

Covering the document is separate from holding the window. `modal_open` keeps
input from the document under a menu, panel or sheet. `menu_open` is the narrower
check for the header, so a sheet leaves its controls live. `control_blocked`
chooses between them by intent. The backdrop goes between the document and the
header. The covered document only paints, without focus or an accessible node,
and focus meant for it goes to the search. `header_fallback` comes first: a tab
that moves out of view passes focus to the overflow control, and a folded File or
plus to More. Escape follows `escape`: it clears the
search and stays, or closes Files from any other control in it. A sheet also
closes from the header or by a press on the backdrop. Closing Files returns to its
button. Leaving a sheet in a narrow window closes Files, so no dock returns when it
widens. Only a dock that folded away by itself does.

The full sidebar replaces a dock or a sheet and follows a sheet's rules for input
and messages. `Placement::full` widens the panel and removes its edge, and leaves
the document pane where it was. Neither that nor a resize changes the saved width.
Crossing the docking width changes only what it restores to. A document, decision
or picker takes it away, which leaves the dock in a wide window and closes Files in
a narrow one. A press on its margin closes Files only in a narrow window. Hiding
Files always ends it.

`sidebar::tree` draws the window's [Browser](#one-browser-per-window) and passes
on keys, presses and accessibility actions. It keeps the search field, one
focus handle for the whole tree and the scroll position. Activating a file
requests an open by row. Links and unavailable items have no action. The host
runs each job on a background worker and delivers every reply.

The search field and the browser's filter stay in sync, including when a new
location empties the filter. A keyboard move, a row that moved or a new number
of visible rows brings the focused row into view. Other redraws leave the
scroll position alone.

Views [declares Sort and browse](../crates/views/src/presentation/files/menu.rs).
The selected Name item confirms the existing order. Browse opens the picker
directly or shows the available places. `sidebar::popup` mounts the menus.
It still declares places, row actions and the location menu around the
shared folder options. An open menu takes input from everything
behind it, including window and document shortcuts, and returns focus to the
control or tree it opened from. It closes when the window changes size, when its
folder leaves the tree, when the location changes under its list of folders or
when another surface takes over.

`sidebar::lines` divides a long folder name into lines in reading order, for both
measuring and painting. Each line keeps the order it has in the whole name. Where
shaping it alone would change that, such as for a date after Arabic, the painted
text gets invisible direction marks. They never reach the accessible name.
Assistive technology still gets the name in one piece.

`sidebar::resize` changes the saved width of a dock or a sheet by drag, key or
accessibility action. Each request starts from the visible edge and is saved
within Design's limits, even if this window cannot show it. Narrowing the window
only limits the visible width and keeps the saved one. The width belongs to the
window and is not persisted. A drag remembers the client size and scale it was
measured in. Any change to those or to the form ends it, as do Escape, another
button, lost activation or a menu. Two uninterrupted clicks on the edge restore
the default width on the second release. During a drag a shield blocks the other
controls. The edge stays in front of it, so a quick second press still arrives
before the next frame. The splitter follows the list's controls in focus order
and keeps focus when a dock folds into an open sheet. A sheet that leaves too
little room beside it holds the file messages itself.

Views' `commands::offers` supplies the order, usual location, tool and command
for More and All actions from the active screen and pending file work. The
desktop host maps commands to native actions, folds hidden header controls into
More and keeps focus with surviving rows. A document control carries its original
intent through that mapping. Execution still checks the target and snapshot.

Document overview is a page of the desktop menu. Opening it is the only thing
that starts a heading scan. The kit's `outline` module captures the committed
text once and scans it off the input thread, one scan per window. Closing the
page cancels the scan. A cancelled scan keeps its slot until it returns, and
only the latest request waits behind it. A result counts only for the same
request, menu, `OpenId`, pane binding and revision. `Located` keeps that identity
with the headings and checks it again before moving the caret. If the text changed,
the page scans again and nothing moves. A jump that succeeds also uncovers a
note behind Files. Rows are built only while visible. The
status line holds focus until the scan ends, so a press that began before the
headings arrived cannot open one. A link keeps its press target when headings appear above it.

Document details is a page of the desktop menu. Views' `document_facts` supplies
the counts, estimate and file facts, and the host adds its current file
messages. They are built only while the card is open. The status keeps
its text, size and selection counts behind the card. Design's `StatusCard`
places the card above it. The button beneath the status shares the menu's epoch,
so a press cannot reach another document. File details still owns the path and
save state.

The header and lists compare Views' `OpenState` on each frame. They project file
details again only when a document, its order or its modified state changes.

The shell projects tab labels and tree rows from supplied data. Listing
and filter changes invalidate previous row targets. The tree is exercised
with fixtures and grants no filesystem access.

A window serializes writes against other file operations. A normal save
follows its originating OpenId across tab changes. Its receipt updates that
session's saved baseline, even if a different tab is now active. Close
decisions remain modal. A native picker can leave the window usable, so its
answer is checked against the document again.

Storage owns the file identity and version. Only Actions depends directly on
Storage. Its opaque `DiskVersion` shares a held version and the exact bytes,
including any BOM. Clones identify one capture. A fresh probe creates a
distinct capture even for identical bytes. The in-memory backend is enabled
only for tests via the Actions `test-support` feature.
Views binds it to the saved destination. Save checks that version even when
the bytes need no update. Save As first tries exclusive creation. Replacing
an occupied destination requires a fresh decision for the specific document
revision, path and observed version. A conflict preserves the draft and
offers comparison and Save As. Dismissing a warning grants no write access.

A refused save marks the session as changed or missing on disk until a checked
save succeeds. A later direct Save tries the same held version again and never
adopts a newer one, so it works only if that exact file is back. The close
question offers it too, with Cancel as the safe default. Save As to a
missing original uses exclusive creation. A link or another kind of item in
place of the file or its folder counts as a change. `FileError` keeps apart a
destination that cannot be compared, a link or folder that is never replaced, one
held by this or another tab and one whose owner could not be checked.

When the window becomes active or another tab comes to the front, Views may ask
Storage to compare the front tab's held version with its path. `Rechecks` in the
lifecycle allows one comparison per window. Further requests merge into one,
for whichever tab is in front once the slot is free and no save is running.
Nothing polls. Admitting a save withdraws a running comparison's answer, but the
slot stays taken until its worker returns, because a stalled read cannot be
stopped. The read asks for no write access, takes no save lock and stops one byte
past the held length, so it covers at most `EDITABLE_LIMIT` bytes plus one.

An answer counts only for the request, `OpenId` and exact capture it began with.
A different file, different bytes or a replaced folder is a change, even if the
bytes match. An unreadable file or altered metadata proves nothing and leaves
every warning alone. A recheck keeps its finding apart from that of a refused
save, which is shown first and also limits what a comparison may offer. A match
clears only the recheck's own finding. No answer reaches the text, history,
baseline, write gate, picker or focus.

Storage serializes writes within the process. For changed documents it tries
to lock the verified original before staging and holds it through rename and
settlement. Contention refuses the save immediately. This advisory lock
applies to local macOS volumes and Linux ext2/3/4, XFS, Btrfs, F2FS and
tmpfs. Other volumes, failed volume queries and unsupported locks retain
the existing checks. Storage syncs a sibling temporary file and rechecks
the staged bytes and destination before rename. A writer that ignores the
lock can still change the file between that check and rename. This does
not guarantee directory durability on power loss.

Storage keeps extended attributes exactly on macOS and Linux. It refuses
more than 256 names or more than 1 MiB including names. Linux accepts only
names starting with `user.` and refuses all others, including access lists,
SELinux labels and capabilities. macOS still refuses extended access lists.
Windows requires the default stream and allows one `Zone.Identifier` stream
of up to 16 KiB. Storage copies its bytes exactly through open file handles.
It refuses other streams and unsupported attributes. It compares the owner,
group and DACL with the empty sibling before writing any document data.
Storage alone calls the file-metadata bridge. The bridge also opens
Windows folders for listing and the files listed in them, read-only and relative
to a parent handle, which the stable standard library can only do by path. It
denies unsafe code outside its platform modules.

Only a successful matching delivery yields a single-use receipt for the
captured bytes and destination. An accepted receipt can record those bytes
for the same session after further edits. An older receipt cannot replace a
newer recorded baseline. Resuming a pending decision also requires the exact
captured revision and decision.

## Folder browsing

Storage reads folders, Actions hides how, and Views owns what a window shows.
The desktop's Files sidebar draws the tree and requests an open by row. Actions
checks which item owns the file before Views installs a tab. Save still requires
its own checked destination.
`Tree` in Views' `shell` module is separate. It filters rows supplied by its own
tests and never reads a folder.

### Reading a folder

Storage's `listing` module reads one physical folder level on request. Each
step returns at most 256 entries in native order with their original names. A
child link is reported as a link and its target is never read. The caller keeps
its own request generation, runs the blocking calls off the input thread and
discards late replies. Only a partial batch can continue. Completion, failure
and cancellation close the folder, and a failure keeps the entries read so far
without claiming the folder is complete.

A `Root` is the authority to list and to open listed files for reading. Create it
only from a location the user explicitly chose, never from a listed path. It
remembers that location and the identity of the folder found there, and keeps
nothing open while idle. Every
listing opens the location again, compares the identity on that same handle and
refuses a different folder. It then opens each original child name from the
handle of its parent. A link or Windows reparse point below the root is an
error, so exchanging a folder or an ancestor for one cannot redirect a listing.
Expand a child with a new request, and only if it was reported as a folder.

The identity is the device and inode on Unix, and the volume and full 128-bit
file identifier on Windows. A Windows volume that cannot supply that identifier
cannot be listed. There is no fallback to the older 64-bit identifier, which
different folders on one volume can share.

These checks have limits. A filesystem can reuse the identifier of a deleted
folder, so a new folder at the chosen location could pass for the old one.
Another real folder with the same child name is listed as a new observation.
Network filesystems may resolve names on the server, where these guarantees
depend on that server. An entry's path is for display. Neither it nor a listing
identifies a file for a later action, which needs its own check.

### Reading a listed file

`Root::open_file` opens one regular file by the original names that lead to it. It
checks the root and each folder as a listing does, then opens the file from its
open parent. A link, reparse point, folder or special file in its place is
refused. Unix looks before opening, does not follow a link or wait for a pipe, and
checks the opened object again. Windows checks the opened handle.

The result keeps the parent and the file open and records their identities. Two
results match if they opened the same file, by any name. Holding the file keeps
its identifier from being reused, and a match never permits a write. On Windows
this needs the full identifier described above, so a volume without it refuses
listed files as well. Opening a file through the picker does not need it.

Each reader takes its own length and modification time and reads at its own
offsets, so readers do not disturb each other. A file that is renamed or replaced
by name is still read from the original handle. An edit in place ends the readers
that saw the earlier state, within the limits of comparing length and time. A new
reader from the same result accepts the edit. The file closes when the last result
and reader are gone. Until then Windows refuses to rename the folders above it.

Names cannot show that a real file was exchanged for another between the listing
and the open. The file that has the name at that moment is the one opened.

For an editable open, Storage descends from the checked root again and compares
the reached parent with the held parent. `Version::from_listed` requires write
access and checks the file against the pin before reading the bytes for the
version. Inspection reads from the pin itself. Neither route retries a failed
identity check by opening the displayed path.

### Actions boundary

Actions' `browse` module wraps a `Root` as a `BrowseRoot` and translates entries
and errors, so no storage type reaches Views. A `BrowseRoot` gives the picked
folder itself and accepts no names. Everything below it comes from a
`ListedEntry`, which only a listing creates and nothing can alter. An entry
reported as a folder gives a `ListedFolder`, which can be listed. One reported as
a file gives a `ListedFile`. Neither gives access to its root or a sibling. Links
and special files give nothing.

Each folder holds its own name and shares the ones above it with the folder that
listed it. Entries share their folder, so a row holds no path and no open handle,
and a deep tree keeps each folder name once however many listings it retains. A
long chain is released in a loop. The names are checked and joined for one request
at a time, on the worker that lists the folder or opens the file. A name that is
not a single child is refused there.

`ListedFile` is not evidence that the file still exists. `ListedFile::open` starts
from the root again through `Root::open_file` and returns a `PinnedFile`, which
holds that file for reading. `same_file` compares two pins and only routes to an
open item. [Held owners](#finding-who-holds-a-listed-file) also compares a pin
with the disk version an open item holds. Each `reader` is an independent `PageReader` on the pinned file.
After `ReadError::Changed`, take another reader from the pin to retry. Opening,
reading and dropping the last holder can all block, so do them on a worker. A
`PageReader` made from a path still opens that path as before.

A pin's label, a row's label and a location's path are for display. Never open a
file from one of them. There is no fallback to a path, and scripted folders in
tests give files that always refuse to open.

### Finding who holds a listed file

`HeldOwner::find` in Actions compares a `PinnedFile` with the files that open items
hold. The caller supplies them as pairs of an `OpenId` and a `HeldFile`, which is a
`DiskVersion` or another pin. An item may supply several. For a version, Storage's
`Version::same_listed` queries the identity of the open handle and compares it with
the listed file's. On Windows that is the full 128-bit identifier. Names, paths and
bytes play no part, so a renamed file still matches and an identical copy does not.

| Outcome | What it means |
| --- | --- |
| `Unmatched` | Every supplied file was compared and none is the pinned one |
| `One` | Only this item matched, and every comparison succeeded |
| `Competing` | At least two items hold the file, whatever else failed |
| `Unknown` | A comparison failed and no two items matched, so another owner may exist |

The order of the items does not matter. Several matches from one item still count
as one owner. A failed query is never read as a different file, so one match beside
a failure stays `Unknown`. The scripted versions used in tests always fail this way.

An inspection opened by path also keeps its reader's file open. The handle-only
lookup above does not include that reader or a claim on a destination by name.

`OpenTarget::listed_owner` checks the pin against editable versions and inspection
readers on a worker. An editable item can also claim its destination after a
replacement. Competing owners block the open. If only an earlier inspection
claims the name, the user must close it before opening the replacement.

For a possible spelling alias after replacement, Storage compares the parent
identities. If they differ, it checks that the original parent still occupies
its location. Within one parent it can look for two distinct spellings in up to
65,536 directory entries. If that pass cannot settle the collision, the open
fails without guessing whether the volume distinguishes case.

No outcome admits a file to a tab, names a save destination or grants a write. A
write still needs its own checked destination. This lookup is also separate from
`Resolution`, which starts from a selected path. The answer describes the supplied
files at the time of the call, so compare again if the open items change.

If the open items change while a reply waits, repeat the comparison on a worker.
Keep the pin or the loaded version through every retry, even when an intermediate
reply would have activated an existing tab. This preserves both claims when a
file moves and another item takes its old name.

### One browser per window

`WindowSessions` holds one `Browser`, independent of the open documents. It owns
the location, up to eight earlier ones, expansion, focus, selection and the name
filter. Its only way to a new root is the answer to its own latest folder picker.
The current location stays until the new one has opened. Entering a listed folder
keeps the same root.

The [sidebar](../crates/ui/src/sidebar.rs) owns the window's mode and saved
width. Sort binds Full sidebar from a dock or sheet and Restore sidebar from
Full, even before a folder is picked. A hidden sidebar offers neither.
The window checks the action, menu identity, current mode, folder presence
and input holds before dismissal. Focus returns to Sort before the window
applies the accepted action. Restore uses the current window width to choose
a dock or sheet without changing the saved sidebar width.

Sort and location share a [folder options group](../crates/views/src/presentation/files/menu.rs).
Sort captures the size action and optional folder pair together. The first
release on that lease retires its siblings, even on refusal. A foreign
release leaves the current lease intact. Refresh requests new reads using
the existing browser.
Automatic refresh on sidebar open and after Save As remains separate.
The [popup](../crates/ui/src/sidebar/popup.rs) checks the mounted item and
samples live input before returning focus. The [window](../crates/views/src/window/files.rs)
owns the lease and the only mutable browser. The [gate](../crates/runtime/src/files.rs)
rejects a foreign or replaced binding, held or unknown input and a different
mount. Folder commands also check the visit and listing. A refresh can
retain every key, so a weak reference identifies the listing at both
request and delivery.
Admission and mutation share one exclusive window borrow. Even when no
expansion changes, an admitted collapse cancels Show and retires moves.
Refusal leaves both alone. The result carries the visible focused key.
Only Views imports Runtime, which depends solely on Contracts.

Desktop passes the [host factory](../crates/host/src/lib.rs) into each
window. The [Interface](../crates/interface/src/policy.rs) derives one
visible level, traversal order and semantic roles from declarations.
It limits the tree to 128 nodes and eight nested levels below the root.
Each replacement retires the previous frame, even when keys and counts
match. An adjustment waits for the owner's value and stays open on refusal.
Decision roles place cancellation to the left of execution. A disabled
cancel action never transfers initial focus to execution.

The [native adapter](../crates/ui/src/menu.rs) and
[cell adapter](../crates/trace-renderer/src/lib.rs) consume the same frames.
Only the window owner can take a typed request. The sidebar still translates
the other Files actions while their owners migrate. All items in the popup
use one traversal and layout path. The [Gallery fixture](../apps/gallery/src/lib.rs)
mounts the production options without granting file access.

Visiting a place keeps the same root. `places` names the picked folder and the
current one inside it, never an earlier location or pick. `visit_place` accepts only a target
issued for the current location and starts a new tree from the same root. Storage
checks that root again when it lists, so a replaced folder reports itself. The
current place changes nothing.

`WindowSessions::start_listed_open` resolves a current file target before
reserving one of the window's eight shared read slots. A stale target or a full
queue fails immediately. In the desktop, Enter and Space activate on release.
The window clears the held key before checking the focused row in every layout.
A click during the press cancels activation. Moving away while an open is pending
can leave its result in the background without transferring keyboard focus.

The host takes jobs from `next_work`, runs each on a worker and passes every reply
to `deliver`, even after the window has moved on. A job keeps its slot until then.
Reading, sorting, filtering and releasing large listings all happen in jobs.

One browser runs at most four storage jobs, and two for one picked path. A folder
that is open between batches keeps its slot until it is finished or closed on a
worker, so these numbers also bound its open folders. While two very large folders
load, a third under the same root waits until either frees its slot. Picking a
stalled path again shares its two slots and leaves room for another location. Only
equal paths share them. Different folders on one stalled volume count separately and can fill
all four, because asking which volume holds a path can block as well. The limits
apply to each window, not to the process.

### Rows and late replies

A folder shows its entries in arrival order while it loads and sorts them by
lowercase name once it is complete. When grouping folders first changes the
order, the same worker builds a second index by partitioning the sorted entries.
Switching indexes preserves row keys and rebuilds runs without visiting each
file. Filter replies must still match the displayed order. A refresh keeps the
current rows until the new listing is complete. A stopped or failed first
listing keeps what it read, and a failed refresh keeps the rows it meant to
replace. `FolderState` reports either.

Each row keeps the entry its folder reported. `resolve_file` checks the target
first and then asks that entry for its file, so a stale or foreign target, a folder
or a link gives none.

A row's key survives sorting, collapsing and a refresh that finds the same native
name and kind. Keys are unique in the process and are never reused. A `Target` is
refused while its row is hidden or another location is shown. It works again once
the same entry is displayed, for example after Back or expanding its folder. An entry that is gone stays
refused. `mark_open` is the exception. It also accepts a known entry that is hidden
or belongs to an earlier location still in the history, because a checked Open can
finish after the window has moved on.

Focus moves to a nearby row if its own row disappears. Selection does not move.
Callers can use `mark_open` to record a document separately from both. The
desktop resolves ownership on each open without recording a document on the row.

Each request replaces the earlier one for its folder. A reply applies only if this
browser started the job and the request is still current. Pickers, replies and
targets from another browser are refused.

The filter matches names that are already loaded, including those in collapsed
folders, and keeps the folders that lead to a match. The earlier rows stay until a
worker has matched. A result is refused and matched again if a listing with entries
behind it was replaced or removed. A replaced empty listing contributed no rows, so
it does not refuse the result. The new listing's own delivery asks for another match.
Refresh also lists folders that only the filter holds open. Clearing the filter
restores the expansion. Matching does not normalize Unicode, so a decomposed name can
miss composed text.

## Native presentation

Before building from a prototype, name what it demonstrates and what it
excludes. Only the named scope carries approval. Surrounding placeholders
set no requirements. Resolve material uncertainty before implementation
and verify the boundary in review.

Keep format-specific behavior and code to a minimum. Families supply shared
semantics and adapters supply dialect differences. Pane state determines
relevant content and actions. The common shell, Design and kit controls own
window appearance, islands, layout and resizing behavior. Reuse those rules
unless an explicit product need justifies an exception.

Desktop chooses the per-user settings location and creates private directories
only for the first change. The window host runs reads and checked changes on
a worker. It retains the exact snapshot, including any refusal to rewrite,
across dialog lifetimes. Only proposals from the current panel and revision
can start a change. A failure keeps the last applied values or startup defaults
until an explicit reload. The gallery skips these operations.

Design's [ModalPanel](../crates/design/src/placement.rs) fits the card and
rail below the native caption. The shared [modal shell](../crates/ui/src/modal/panel.rs)
paints those surfaces and the scrim, marks the dialog as modal and checks
backdrop presses. Each owner cancels its own press on focus or layer changes.
The [Controls example](../crates/ui/src/gallery/patterns/panel.rs) owns its
navigation and scroll position independently of Settings.

Settings owns stored keys, wire values and defaults. Views describes pages,
groups, preview content and typed controls. It owns navigation order, search
results, reset scope and the offers for the current layer. Identify a page
or row by its stable key even when headings repeat or the order changes.
The native panel measures and places controls, handles text input, paints
focus and exposes accessibility actions. A disabled option keeps its name
and reason without an action. Reload follows the same offer checks as other
controls. The synthetic catalog uses the Views `test-support` feature through
a development dependency.

While the panel is mounted the host paints passive content and holds system
opens. The first window close dismisses an open panel and restores prior
focus. Once dismissal starts, a close during a change waits for its result.
Reopening cancels that request. Success resumes the ordinary document close
checks once. Failure clears the request and surfaces a notice if the panel
is leaving or gone. Reads never hold a close. A failed reload keeps the last
delivered values and a protected snapshot remains eligible for Reload.

The host combines saved theme and contrast choices with system appearance.
`WindowMaterials` applies any saved opacity restriction together with the live
system requests to both blur layers. Source uses the same line spacing and
zoom for painting, hit testing and input method coordinates.

Desktop launches with an untitled note or an empty workspace awaiting a file.
The host times the opening notice and Cancel. Window sessions route cancellation
to the workspace by request generation. The workspace keeps that worker slot
occupied until the reply arrives and leaves other requests alone.

Gallery supplies isolated example state and uses production controls. Views owns
portable content and intent routing. Its `presentation` module supplies stable IDs,
localized labels, selection and check state, and optional typed activations.
An unavailable control has no activation. Preserve the activation from the
displayed projection. The bundled task sample checks the session and revision before
resolving a unique task marker and submitting one edit through Actions.

Only UI consumes design and platform directly. Design owns tokens and pure
placement calculations. The kit measures content and composes, paints and
handles focus and accessibility using those rules and the platform's native
constraints. Add missing controls to the kit before using them in either app.
The kit consumes portable state and typed intents from the views presentation
API. Never expose native builders, styles or arbitrary child content to
features. The layout crate is reserved for configurable island layout.

Before the application runs, Platform asks the AppKit bridge to add
`accessibilityFocusedUIElement` to GPUIWindow and GPUIPanel on the main thread.
The content view hosts the accessibility adapter. When it returns no focused
element or the view is missing, the superclass answers. Focus installation
never replaces a GPUI method. Installation failures go to stderr and startup
continues.

On macOS the [quit bridge](../crates/platform/appkit/quit.m) also installs
the delegate decision and application termination methods before launch.
Failure stops startup. The sole exception to leaving GPUI methods intact is
`windowShouldClose:` on GPUIWindow and GPUIPanel. Each class must define its
own method. The wrapper forwards unguarded requests to the saved implementation.
The one guarded desktop window is a normal GPUIWindow. Its native close always
returns No and queues the ordinary close outside the GPUI borrow. Repeated
requests coalesce and a pending quit supersedes queued work. This avoids
GPUI accepting a close when it cannot borrow the app. Windows still uses
GPUI's callback and a reentrant close during a borrow remains unverified.

A main run loop timer drives one pending request while
nested termination is suppressed. [Platform](../crates/platform/src/quit.rs)
tracks the guarded window and the host's close check. It releases the registry
before updating GPUI and answers Yes only after observing window removal and
confirming the app is free. The timer stops and clears its pending request
before replying outside GPUI. The [host](../crates/ui/src/close.rs) uses the
ordinary window close walk. Quit can dismiss a menu or Settings and try again,
but never restarts a cancelled check or defers a close behind a preference
write. The two-second file check keeps its own deadline. At 2.5 seconds the
guard must reach the host to stop its own check before replying No. If the
answer is No, the guard continues to suppress termination while AppKit
unwinds. A one-shot timer in default mode releases the guard only after
all forwarded `terminate:` calls return. If the timer cannot run, termination
stays blocked. Ordinary window close remains available during this interval.
After release, Platform activates the app or runs the deferred last-window
quit once, including when the window closed after No.

A host panic is caught inside the update so GPUI can restore
the window and entity. An unwind escaping the update is fatal.

Platform owns window lifetime, caption constraints, geometry and native
capabilities. Each desktop and gallery host owns one `WindowMaterials`. On macOS
it reads Reduce Transparency and Increase Contrast at creation and once a second,
even while inactive. Only a change in effective support updates the GPUI
background. That or a change of contrast requests a redraw. Dropping the host
cancels the timer. `increased_contrast` returns the last sample, and the kit's
window palette turns it into Design's `HighContrast` borders. The gallery's
Controls scene keeps the profile chosen there. GPUI reports no contrast setting,
and Pell has no reader for the Windows or Linux one, so increased contrast
there depends on the saved choice.
The kit paints Design's window tint once on the outer root, below the live
or passive document. Native blur acts behind the window. Local blur has a
separate capability under the same accessibility settings. Platform supplies
the text system from the application’s own platform instance. The UI host owns
one bounded glyph and image cache per window. Each live editor render gives
its shells a fresh shared layer. Only the canvas that adopts the current source
frame can publish its clipped paint list. The last canvas closes that layer.
No document bytes or revision state enter the filter.
The cache can repeat the last frame's faces when its paint list, coverage and
every surface request match exactly. It remembers positions, colors and weak
references to shaped rows, never their text. A frame that was missing, partial
or opaque anywhere is not repeated.

The kit filters glyph coverage and solid fills over the theme’s paper color.
This approximates the unseen window background under ink without sampling
the screen. Blank areas under islands use Design’s protected translucent tint.
The Files sheet and full sidebar use the same layer with their own tint and
limits. Their face sits beside the panel, outside its clip, and blank areas are
opaque. Large surfaces are sampled more coarsely within the same work limits.
`Layer::dock` chooses a dock's face while it paints. Without text in reach it is
a translucent tint over the window's own. Text scrolled beneath it is filtered
like an island's. When the filter is
unavailable the dock turns opaque only if the document is scrolled sideways, so
sharp text never shows through it.
Missing, partial, replayed or over-budget input uses opaque faces. The full-opacity
desktop text path and a dragged table row use separate layers. The row
filters only nearby visible cell previews and rules at their current offsets.
It shares the island limits and falls back to an opaque face when unavailable. Menus, dialog cards and Windows
caption masks stay opaque. A menu paints its card in front of the same text path,
so the shells behind it keep filtering that text. `Above::keeps_ink` in the frame
decides this. A decision or file notice turns the shells opaque.
The gallery and other platforms keep an opaque window.

Design gives every floating surface one pair of drop shadows. Decisions add a
deeper one. GPUI paints a drop shadow beneath the whole shape, so
`surfaces::paint_outside` keeps it out from under translucent faces.

Run `cargo run --locked -p pell-gallery -- --source` and switch to Note.
At minimum window size, toggle one task and use the keyboard to undo it.
When Undo becomes unavailable, Tab should reach Note. Redo the change and
use Shift-Tab to reach the last task. Check that focus stays visible in both
directions, switching windows preserves a focused available control, and
the default gallery skips its unavailable Undo during traversal.

A control accepts state and emits intent. Desktop and gallery route edit
intents from their controls through views to shared actions. The standalone
in-process grant calls actions directly. Consent stays human-controlled. When adding a shortcut, check for conflicts in each context. The gallery should
exercise keyboard focus, screen readers, long labels, high contrast, reduced
motion, narrow layouts and opaque fallback. Externalize English strings from
the first control. English labels live in Views.

### Gallery workspace

The gallery workspace uses built-in text, headings and destinations. Desktop's
real folder browser, save lifecycle and on-demand Document overview are separate.
The workspace models in Views own sample state and issue typed intents. The
gallery UI owns placement, focus, scroll and dispatch.

| Module | Responsibility |
| --- | --- |
| [gallery/documents](../crates/views/src/presentation/gallery/documents.rs) | Per-space tabs and active document, shared pins, sample document identity and recovered copies |
| [gallery/tree](../crates/views/src/presentation/gallery/tree.rs) | Synthetic folders, collections and references, expansion, filtering and reconnects. Its revision follows the set of searchable files. |
| [gallery/git](../crates/views/src/presentation/gallery/git.rs) | Simulated changed files, staging, commit message and commit outcome in memory |
| [gallery/library](../crates/views/src/presentation/gallery/library.rs) and [gallery/patterns](../crates/views/src/presentation/gallery/patterns.rs) | Library row and action targets, sample open completions, recovery choices and draft state |
| [gallery/find/files](../crates/views/src/presentation/gallery/find/files.rs) | Bounded search over supplied sample texts, grouped results and cross-file stepping |
| [gallery/find/sections](../crates/views/src/presentation/gallery/find/sections.rs) | Matches grouped by the preceding sample heading, with leading matches assigned to the first section |
| [workspace/sidebar](../crates/ui/src/gallery/workspace/sidebar.rs) and [workspace/files](../crates/ui/src/gallery/workspace/files.rs) | Files and Git surfaces, shared sidebar geometry, and the dock, sheet and full-width modes |
| [workspace/finder](../crates/ui/src/gallery/workspace/finder.rs) and [workspace/ruler](../crates/ui/src/gallery/workspace/ruler.rs) | Search and results surfaces, reading position, and heading ruler interaction. [Design](../crates/design/src/placement/ruler.rs) fits the strokes. |
| [workspace/context](../crates/ui/src/gallery/workspace/context.rs) | Header menus, space switching, sample file actions and Document overview. The overview and ruler use the same supplied headings. |

The finder gathers files from the current tree and tabs, deduplicates by
document identity and refreshes the results when the query, file sources or
sample text change. Results borrow the Files position. Closing Find restores
the prior arrangement unless a jump or edit needs the document exposed.
Heading, file and search actions are checked against the current projection
before dispatch. The ruler and overview use sample landmarks rather than
scanning real documents.

### Icons

Icons sit on translucent, blurred, selected and themed surfaces, so nothing
can assume the color behind them. Paint only the marks. Leave every gap, hole,
cutout and overlap empty with open strokes, compound paths with holes, or
outlines with the shape subtracted.

Never paint part of an icon in a background, paper, surface or tint color to
suggest a gap, even one read live from the theme. This includes rings around
badges and dots. Cut the icon's path instead. The rule covers existing and
new icons and image assets in every theme, high contrast, state, size and
weight. Give each weight its own correct gaps. Redesign an icon that cannot
be drawn this way.

Views names the icons and decides what they mean. `Icon` lists them. `Tool`
gives each command a label and an icon. `FileType` classifies a name by its
last extension and only chooses an icon, never how a file opens. Rows,
places and file details project their state as an icon too. A surface takes all
of these from Views. It never picks an icon by matching a label or filename.

The kit owns the shapes. `icon::geometry` draws each icon once, without GPUI,
for three sizes and any weight from 500 to 700. Each size has its own drawing,
so never scale one into another. Symbols are 16, 18 and 24 px. Small controls
such as chevrons are 10, 12 and 14 px with heavier lines. `icon.rs` is the
only place that paints icons. It moves an icon's corner to a whole device
pixel and keeps line widths exact.

`tools/icons/icons.json` holds the same shapes, tools and file types for
anything not written in Rust. A test writes and checks it, so never edit it.

### Editor measurement

The kit shares immutable blocks of measured rows. A verified splice can
rebuild just the affected rows. A changed long line can still require
whole-line shaping. A click, drag or native query can reuse compatible
rows with fresh placement for the current bounds. Always validate the live
target separately. On Windows the editor may retain one displaced long
line to help Undo. GPUI still decides whether the layout matches.

### Window composition

The platform selects native decorations and owns the window lifetime. The kit
uses `content::mount` for documents and read-only inspection. It places
the full-size renderer beneath the dock and adds fixed controls as later
siblings outside the scroll transform. A decision backdrop omits the controls.
`content::source` handles editor scrolling, focus tracking, accessible bounds
and frame validity. The editor keeps its measured offset, row layout, text
selection and native input binding. The outer window places
native caption targets above every screen, including confirmation dialogs.

A log, table or code view can supply a different renderer in that same slot.
`Host::document_pane` gives the document's horizontal bounds in the window.
It fills the client until the Files sidebar docks. A sheet does not change it.
`viewport::in_pane` clips history, status and notices to those bounds and adds
their offset. Size its children from the pane width and place them from its left
edge. The renderer always spans the window. `viewport::beneath_dock` mounts it and
keeps presses out of the margin around a dock, while `Insets::leading` moves its
content clear of the dock. The editor paints across its whole canvas, but reveals
the caret, answers presses and reports accessible and input positions only in
`Layout::content_bounds`, beside the dock. The editor and the read-only listing are
elements as wide as the window, so `viewport::report_beside_dock` starts their
accessible frames at the dock's edge. The header, menus, decisions and native
caption exclusions use window coordinates. Only the tab
strip follows the pane, by centering on it.

Include overlay clearance in the scroll extent so the first and
last items can be revealed without shrinking the viewport. Keep document
bytes, history and command validation in the existing session layers.

### Native caption overlays

The kit mounts every renderer across the window. On macOS a transparent hit
shield leaves the root tint continuous behind the traffic lights and keeps
presses from whatever scrolls there. No renderer clips itself around the
buttons. `viewport::ButtonFade` dims glyphs in the editor and byte listings
by their distance from the buttons. Right-to-left and mixed rows dim alike
and no glyph moves. Color emoji, text-only inspection pages and the gallery
Note page pass behind at full strength. The opaque workspace gallery
uses its own scroller and retains a filled shield behind the buttons.
Scroll geometry stays unchanged.
On Windows the platform asks AppWindow to extend the client and draws no buttons.
The system manages their size, tracking and actions. The native window title
remains available to assistive technology even with the title strip hidden.

To enable extended captions on Windows x64 MSVC, run `./crates/platform/windows/prepare.ps1`
in PowerShell before building. It verifies a pinned Microsoft Windows App SDK
InteractiveExperiences package and caches build metadata under LocalAppData.
Cargo invokes C++/WinRT from the Windows 11 SDK offline. The platform alone
calls the caption bridge. Its C++ interface takes and returns values.
The native side validates window thread ownership and catches exceptions.

The Windows desktop reports a resource or window startup failure with a
message from Views and exits unsuccessfully. After a window failure it
drains document resources before reporting. The Windows bridge can call
`MessageBoxW` even without extended captions. It rejects embedded NULs and
keeps both terminated UTF-16 buffers alive through the synchronous call.
The crate denies unsafe Rust except at the two foreign declarations and
the dialog call.

No runtime is installed by the build or the app.
Windows 11 uses the installed 1.8 runtime when available. Builds without the
metadata, machines without the runtime and unsupported backends retain system
decorations. Verify caption hit regions, drag, Snap, resize, DPI changes,
dirty close and the system fallback on a live desktop.

## Plain text clipboard

Views captures a single-use pane target and computes the paste budget after
subtracting retained text and the original BOM. The kit retires pending work on
focus or document changes. Only platform calls the isolated clipboard bridge.
It uses one by-value native declaration and the existing C/C++ build toolchain.
The bridge constructs and checks its by-value packets on a scoped thread
with an 8 MiB stack. The caller joins it before releasing the transfer slot,
so even a single-cell copy keeps large packets off the scheduler stack.
The transfer holds at most 128 KiB of UTF-8. External providers and the OS can
materialize larger data before returning a native handle or data object. Run
that work off the UI thread and check its length before copying.

Windows keeps the clipboard open through Unicode text publication and
readback. macOS checks the pasteboard generation. Cut requires a successful
write, exact readback and the same live selection. Unsupported backends refuse
the exchange. No failure authorizes a deletion.

On Linux, X11 windows use CLIPBOARD only. A dedicated connection serves
the current selection until another application takes ownership or Pell
exits. A second connection requests bounded text and checks the owner before
and after conversion. Accept only plain text targets and selection metadata.
Reject incremental transfers, invalid UTF-8 and timeouts. Wayland windows never use an ambient X display.

## Extend a format

Desktop supplies one static list with the plain text descriptor from Views
and the CSV and TSV defaults. Views uses format core in the open job and
again when recording an accepted save. Only a unique ASCII case-insensitive
match on the final extension counts. Safe text with an unknown name and
recognized plain text both use Source. Raw bytes have no recognized format.
Before page conversion, Views checks built-in signatures against at most
the first 8,192 original bytes and the held file length. Only a unit-test
format has a signature. Without confirmation, the shared text check examines
the complete opening through the edit limit or the first window above it.
A display fallback, unsafe bytes, excess size and a refused write probe are
separate facts. Only a complete safe copy reaches the probe.

Desktop registers CSV and TSV through the same delimited path. Their
adapters supply only defaults. [Desktop registration](../apps/desktop/src/source.rs)
rejects duplicate IDs and extension collisions without regard to ASCII case.
Each format must list at least one extension, and every extension must be
nonempty and contain no dot, forward slash or NUL character.
Each delimited ID must also be a valid style key. Keep it stable across
label changes and dialect detection. Both names retain the table icon
independently of recognition. For a
delimited descriptor, Views uses the tabular family's evidence and scanner
inside the open job. Recognition grants no write access.
Complete safe input with confident evidence gets a table index before the
write probe. Inspection keeps the held file generation. Exact promotion
binds the same index to the session snapshot. Weak evidence keeps Source
and its display reason. Larger files stay paged.

The pane retains one byte offset per complete record and prepares bounded
windows of cells from the matching bytes. After edits, Undo or Redo, only
the front table can request a rebuild. A reply must match the open item,
pane, snapshot, dialect and current request. A hidden tab can accept its
own result without taking focus. Only Desktop depends on the adapters.

Views supplies table tool names and icons, applies pane settings and resubmits
pending sort and filter choices when a setting invalidates the request. These
operations leave document bytes and history alone. The table pane retains
the requested order while its work or reply is live. One worker per pane
takes only the latest replacement. Window sessions route each reply to its
original editable or inspection tab and validate the surface, index and
request before applying it. Hidden tabs update without focus or repaint.
Switching to Source cancels pending work. UI scales the scroll offset
for row height changes. The [table controls](../crates/ui/src/content/table/controls.rs)
retain focus, panels, hints and gesture state. Each event and background
completion borrows the host’s window sessions to check the live pane and use
its document history. The host supplies Save and Save As availability.

For an admitted Table, the desktop mounts the grid on the same content
plane as Source and Inspection. It reserves the toolbar width in the shared
status layout. [Views](../crates/views/src/presentation.rs) projects destinations
in pane order. The editable table header takes the first alternative.
More and All actions take every enabled alternative. Dispatch checks the
original binding and current membership again. Give each new choice a tool
and an action independent of its caption. Inspection
can change presentation but cannot move records or save the held file.

Desktop rebuilds an unindexed active table within the 128 KiB editing
limit. Views flags rebuilds that need background order checks. Desktop
runs those, sort and filter work, and edit planning on workers. A move
completion wakes a blocked rebuild even after its scene retires. One delayed retry also covers capture reservations
and slots released in other windows. A failure stops retries for that binding.
The first active paint consumes any pending selection reveal.

For a second read-only view over a Table, use
[ReadProjection](../crates/views/src/surface/table/order.rs). Share immutable
revision bytes and offsets. Keep the last accepted order and header together
until the matching replacement succeeds. Use the reader’s own key, row count
and absolute column labels. A bounded window can contain fewer rows than
the projection. Its key conveys no editing authority.

Selection, scroll and accepted order belong to the pane. A new index gets
fresh controls and drafts. Only matching drop motion and the tab’s measured
widths can carry over. Views decodes the first 128 file records within the
4096-cell window, independently of display order. UI reuses measured previews
by font, weight and size. An accepted row move keeps column measurements
across its exact revision change. Other new indexes recompute column maxima.
Record zero always reserves heading weight. Scrolling uses 13-point widths.
When a complete, unclipped sample could fit, UI measures the other three
sizes before paint. Design fits using all four and the unfiltered row count.

The gallery opens one pathless sample in those sessions. It owns the presets,
caption layout and disabled file commands. Moving rows changes the sample
without enabling source input, file operations or close prompts.

Use one adapter package per format and group equivalent extensions together.
Start from CSV or TSV. Supply Cargo.toml, format.toml, README.md, src/lib.rs,
tests/contract.rs and a synthetic fixtures/sample file.
`cargo xtask architecture` derives the allowed edges from the validated
directory, format.toml and package name. Another tabular hint adapter needs
no edit in tools/xtask, but a new family or capability does.
Add shared behavior and tests at the family level before enabling new capabilities.
Keep disk writes, independent undo and UI out of adapters.

## Table commands and styles

Views owns the [context menu policy](../crates/views/src/presentation/table_tools/menu.rs).
It orders commands for the selection, binds sort and rename to the target
column and derives disabled reasons and keyboard stops from the live pane.
Column deletion counts include hidden values. UI supplies measured width
limits, owns focus and confirmation timing, and checks the frame, command
and availability again before dispatch. Structural changes and their pane
metadata follow [document history](#document-history-and-lifetime).

[Window sessions](../crates/views/src/window/table_move.rs) decide whether
the originating table still admits an operation. Check again at activation
and asynchronous delivery. A writer or held review on that tab blocks edits
and history. A pending sort or stopped index blocks cell changes but leaves
history available for recovery. The All actions menu binds Undo and Redo
to the table surface. Check the captured edit and window authority when building
or refreshing the menu and again before changing input or focus.
Copy needs no edit permission. Capture
[clipboard data](../crates/views/src/surface/table/clipboard.rs) by sharing
the current row mapping, offsets and bytes. Plan ranges off the input thread.

The [registered format](#extend-a-format) supplies the style kind. A semicolon
CSV keeps the CSV default. Views derives an opaque file key from the kind
and absolute native path. Pathless samples have no saved choice. On a
successful Save As, the new descriptor and path select the target even if
the pane retains its old index. Without a supported target the grid returns
to Plain. A refused save leaves the binding alone.

Desktop supplies a separate per-user styles directory. Actions checks the
library revision and uses Storage for checked creation or replacement.
The library stores opaque file keys and versioned appearances. Actions
checks the file choice, type default, default for all tables and target fallback
in order. Views supplies Plain as the fallback and projects the result
into the panel and grid. Panel Undo belongs to the current style session.
The [preset catalog](../crates/views/src/table_style/presets.rs) binds
stable keys to presets and groups. Target commands and hover by tile
identity, independent of order and translated names. Views projects
[control blocks](../crates/views/src/presentation/styles/layers.rs) with
their inheritance, availability and reset behavior. UI composes the
controls and owns focus, native font measurement and painting.

UI previews picks and runs publication off the input thread. Views keeps
only the latest queued pick and discards it on failure.
A deferred close resumes only if every queued write succeeds. Failure
restores the last accepted appearance and routes recovery to the matching
panel or, after Done, a named window notice for the blocked close.
Keep a required reload tied to its target until that reload succeeds.

UI paints the grid beneath the floating panel or sheet to the window edges.
Input and scrolling use the smaller viewport. Artwork sits beneath selection
and text. A new pick blends from the last presented artwork for 160 ms with
at most eight prior layers. Changing pieces retires incompatible rules.
Rule patterns and thickness, hit geometry and values switch to the target
on the first frame. Removed rules keep their prior geometry while fading
on compatible pieces. Replay both input events and presented frames when
testing an interruption. Input times alone cannot identify the visible blend.
Reduced motion skips the blend.

## Pull request gates

`cargo xtask architecture` checks direct workspace and GPUI dependencies,
including renamed and target-specific declarations. Only UI and platform may
use GPUI, and only platform may use `gpui_platform`.
Run `cargo test -p pell-ui --doc` for the public launch and private styling
examples. Review semantic ownership, layout, indirect third-party dependencies,
build scripts and licensing separately.
[CI](../.github/workflows/verify.yml) checks local Markdown file links
and SVG roots. PRs touching only the listed guides and artwork skip the Rust
matrix. Adapter READMEs fall outside that list. Main pushes, scheduled runs
and manual runs exercise the matrix on all three operating systems. See [performance](performance.md).
