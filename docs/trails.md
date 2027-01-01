# Implementation trails

Start with the symptom. Each trail follows one operation across its owners
and ends at a focused check. Paths are relative to the repository root.
Read [AGENTS.md](../AGENTS.md) for workflow rules and
[architecture](architecture.md) for the contracts behind the steps.

| Symptom or change | Trail |
| --- | --- |
| Wrong tab, heading, or startup file | [Window and tabs](#window-and-tabs) |
| Unexpected read-only mode, raw bytes or format label | [Open and inspect](#open-and-inspect) |
| Wrong table command, appearance or style save | [Table commands and styles](#table-commands-and-styles) |
| Missing folder entries, followed links or a listing that looks complete too early | [List a folder](#list-a-folder) |
| A listed file that is refused, or one that reads the wrong bytes | [Read a listed file](#read-a-listed-file) |
| A listed file matched to the wrong open item, or to none | [Match a listed file to an open item](#match-a-listed-file-to-an-open-item) |
| Lost folder rows, focus or filter matches, or a folder that never loads | [Browse a folder tree](#browse-a-folder-tree) |
| Wrong caret, composition, selection or pasted text | [Input and clipboard](#input-and-clipboard) |
| Undo, stale commands, corrupted chunks or retained memory | [Edits and history](#edits-and-history) |
| Missed draft edits or stalled checkpoints | [Capture a draft](#capture-a-draft) |
| Restored text or the first Save As | [Restore a draft](#restore-a-draft) |
| Wrong counts, file size, encoding or Modified indicator | [Status and saved state](#status-and-saved-state) |
| Save, conflict, picker, close or file permissions | [Save and close](#save-and-close) |
| Settings read, change or reset refused | [Read and change settings](#read-and-change-settings) |
| Rendering, hit testing, focus, captions or screen readers | [Native presentation](#native-presentation) |
| New component, sample, dependency or CI failure | [Gallery and workspace](#gallery-and-workspace) |

Run one relevant check from the root. For a linked integration test such as
[save_busy.rs](../crates/views/tests/save_busy.rs), use
`cargo test --locked -p pell-views --test save_busy`. Append a test name to
narrow it further. For tests inside a module, use `--lib` and a name filter.
Confirm the intended test actually ran.

## Window and tabs

The window keeps inactive notes alive. Returning to a tab should restore its
history and viewport without accepting input meant for the previous tab.

1. [Local staging](../packaging/stage.py) declares macOS document types,
   a Windows Open With command and a Linux desktop entry. On macOS it signs
   the staged app ad hoc and verifies the seal on both the staged app and
   a fresh extraction. Run `python3 -B packaging/test_stage.py` to check the
   archive inventory, quoting and seal. Follow the
   [staging guide](../CONTRIBUTING.md#stage-a-local-desktop-package) to
   compare build and package checksums before the
   [native checks](../CONTRIBUTING.md#check-file-delivery).
   [Desktop entry](../apps/desktop/src/main.rs) starts document resources
   and accepts paths in argument order. For the first path, [file launch](../crates/ui/src/launch.rs)
   reserves the usual Open before platform startup. The
   [empty window](../crates/ui/src/empty/launch.rs) receives its reply.
   [Native events](../crates/platform/src/urls.rs) buffer file URLs while
   the window is built. Check conversion with
   `cargo test -p pell-platform --lib launch` and ordered delivery with
   `cargo test -p pell-views --test system_open`.
   Check delivery, delays and held keys with
   `cargo test -p pell-ui --lib launch`, late replies with
   `cargo test -p pell-views --test launch`, and reservation lifetime with
   `cargo test -p pell-actions --lib workspace::tests::cancel_open`.
2. [Workspace](../crates/actions/src/workspace.rs) owns open items and sequences
   tab and window close. Run `cargo test -p pell-actions workspace::tests`
   for switch, close and cancellation, then `cargo test -p pell-actions --test workspace`
   for Undo after a cancelled quit. The active item is optional. Run
   `cargo test -p pell-actions empty` for a workspace without one. The [desktop host](../crates/ui/src/desktop.rs)
   restores parked viewports and builds the header menus. Check active input retirement in [editor](../crates/ui/src/editor.rs).
3. For a missing or wrong heading, start at `scan` in
   [heading extraction](../crates/views/src/presentation/desktop.rs), which finds
   UTF-8 byte offsets, and run `cargo test -p pell-views --lib presentation::desktop`.
   If Document overview keeps looking, lists old text or refuses a jump, follow
   `Scans` and `Located` in [outline](../crates/ui/src/desktop/outline.rs) and run
   `cargo test -p pell-ui --lib desktop::outline`. The
   [overview page](../crates/ui/src/desktop/overview.rs) owns rows, keys and
   focus. Use the `desktop::overview` filter for those, then follow the
   manual steps in [Contributing](../CONTRIBUTING.md).
   Check [file operations](../crates/views/tests/operations.rs)
   for pending Open decisions and [save lifecycle](../crates/views/tests/save_lifecycle.rs)
   for aliases of another tab. Follow `resolve_open` in
   [operations](../crates/views/src/operations.rs) through `Workspace::position`.
   Run the `open_identity` filter in pell-views and `desktop::tests` in pell-ui for rename,
   ambiguous ownership and retired targets.
4. For late file replies, trace [job ownership](../crates/actions/src/workspace/jobs.rs),
   [window sessions](../crates/views/src/window.rs) and [delivery](../crates/views/src/operations/lifecycle/coordination.rs)
   before [native feedback](../crates/ui/src/files.rs). Run
   `cargo test -p pell-views --test save_lifecycle concurrent_open` for both
   reply orders, competing aliases, capacity and a save to a parked tab.
   Use the same command with `workspace_` for refused writes, cancelled quit
   and a failed save while the last tab closes, or `empty_window` for Opens
   without a document. If a late picker reply closes a newer one, start at
   `awaits` in [lifecycle](../crates/views/src/operations/lifecycle.rs).
   The [empty window](../crates/ui/src/empty.rs) draws New, Open and file
   messages. `show_empty_window` in the desktop host mounts it after the last
   tab closes. If a picker's answer disturbs a document that arrived behind it,
   start at `PickerReturn` there and run `cargo test -p pell-ui --lib empty`.
   `CloseRoute` in the desktop host decides what the close shortcut ends. If a
   long file name hides a message or a button, start at
   [notice](../crates/ui/src/frame/notice.rs) and run `cargo test -p pell-ui --lib notice`.
5. [Shell projections](../crates/views/src/presentation/shell.rs) qualify duplicate
   tab names and filter supplied listings. Run
   `cargo test -p pell-views --lib presentation::shell` for names and stale row targets.
   If tabs in different folders look the same, start at `tell_apart` there. If a
   crowded title loses too much or leaves a gap, start at `fit_title` in the
   [desktop host](../crates/ui/src/desktop.rs). It cuts only between the graphemes
   that `indices` in [navigation](../crates/navigation/src/grapheme.rs) finds. Run
   `cargo test -p pell-ui --lib duplicate` and `cargo test -p pell-ui --lib crowded`.
   `OpenTabs` there owns the filter and locations in the open tab list, and
   `RecentFiles` those of recent files. The
   [header list](../crates/ui/src/desktop/tab_list.rs) shows open tabs, recent
   files or unsaved tabs, and keeps one focus target for each `OpenId` or recent
   path. `Page::List` in the [desktop host](../crates/ui/src/desktop.rs) opens it.
   If it opens under the wrong button, start at `Trigger::new` there. Run
   `cargo test -p pell-views --test open_tabs` for matching and identity, then
   `cargo test -p pell-ui --lib tab_list` for keyboard order, lost focus, presses
   and list height.
   If a search looks different in Files and in a header list, start at
   [search](../crates/ui/src/field/search.rs) and run
   `cargo test -p pell-ui --lib field::search`.
   The [sidebar](../crates/ui/src/sidebar.rs) decides between a dock and a sheet
   from [its placement](../crates/design/src/placement/browser.rs). If focus
   lands in its search instead of the text, start at `takes_lost_focus`. If it
   leaves a header control that folded or moved out of view, start at `stand_in` in
   the [desktop host](../crates/ui/src/desktop.rs). Run
   `cargo test -p pell-design placement::browser` for breakpoints and limits,
   and `cargo test -p pell-ui --lib sidebar` for transitions and stale presses.
   What it lists follows [another trail](#browse-a-folder-tree).
   If the full sidebar restores to the wrong form or survives closing Files, start
   at `toggle_full` and `settle` there. `Placement::full` sets its bounds.
   If the header stops working over Files, or the covered document takes input, start
   at `control_blocked` and `sidebar_backdrop`. If Escape closes too much or too
   little, start at `escape`. If a dock returns after a sheet closes, start at
   `dismiss_sheet`.
   If a drag sticks, a double-click misses or the chosen width is lost, start at
   [resize](../crates/ui/src/sidebar/resize.rs) and add `::resize` to that filter.
   If a row's tooltip or keyboard hint is wrong, start at `row_hint` and `KeyHint`
   in [hint](../crates/ui/src/desktop/tab_list/hint.rs) and add `::hint` to the
   `tab_list` filter. `Space` there splits a long path and places the hint. For
   its wrapping and the pointer's shorter form, start at `hint_lines` in
   [icon](../crates/ui/src/icon.rs) and run `cargo test -p pell-ui --lib tooltip`.
   The spoken path is `full_path` in `OpenTabs` and `RecentFiles`. For the
   scroll bar, start at `list_cue` in
   [viewport](../crates/ui/src/viewport.rs) and run `cargo test -p pell-ui --lib list_`.
   Then follow the manual steps in [Contributing](../CONTRIBUTING.md).

6. [Header placement](../crates/design/src/placement/shell.rs) centers the tabs
   and plus on the document pane, between Files and the island with File and
   More. It also decides when File and plus fold into More.
   [Chrome](../crates/ui/src/chrome.rs) turns the same bounds into drag regions
   and the desktop host anchors its menus to them.
   Run `cargo test -p pell-design placement::shell` for fitting and
   `cargo test -p pell-ui --lib chrome` for native button clearance.
   [Views](../crates/views/src/commands.rs) supplies `offers` for More and All
   actions. Run `cargo test -p pell-views --lib commands::tests` for order and
   availability during file work. The [desktop host](../crates/ui/src/desktop.rs)
   maps each command to an action and folds hidden controls into `more_actions`.
   Run `cargo test -p pell-ui --lib desktop::tests` for folding and row focus
   and `popup_tracks_its_invoker` for menu anchors. By hand,
   fold a focused File or plus by resizing and check that focus moves to More.
   `follow_commands` updates an open menu. Resize it both ways and let a slow
   save finish behind it, then check that focus stays on a listed action.
   Press End in All actions and shorten the window. The focused row should stay
   visible, and scrolling away from it afterwards should hold. Repeat after
   pressing a row and releasing outside it, with and without a key in between.
7. Tab moves start in [reorder](../crates/ui/src/desktop/reorder.rs), which
   names the source and target by `OpenId`. [Window sessions](../crates/views/src/window.rs)
   pass them to `Workspace::relocate`, the only place that changes the order. Run
   `cargo test -p pell-actions --lib relocation` for order, close and pending jobs, then
   `cargo test -p pell-views --test save_lifecycle moved_tabs` for saves, Opens
   and Undo. `Gesture` in reorder ties a drop to its original press. Run
   `cargo test -p pell-ui --lib reorder` for cancelled drags. Check drag,
   focus return and spoken positions by hand.

## Open and inspect

Reading bytes, offering a temporary copy and authorizing an update to disk
are three different decisions.

1. [Desktop](../apps/desktop/src/source.rs) supplies the built-in list.
   Check registration with `cargo test --locked -p pell-desktop --lib desktop_registration`
   and the [native file contract](../apps/desktop/tests/format_contract.rs)
   for every registered delimited format
   with `cargo test --locked -p pell-desktop --test format_contract`.
   Check [signature and safety order](../crates/views/src/surface/open.rs)
   with `cargo test --locked -p pell-views --lib surface` before following page conversion.
   [PageReader](../crates/actions/src/files/pages.rs) maps [reader pages](../crates/storage/src/inspection/reader.rs)
   into text and raw spans. Check [page boundaries](../crates/storage/src/inspection.rs)
   if bytes disappear at a seam. A reader for a [listed file](#read-a-listed-file)
   starts from an open handle instead of a path and pages the same way.
2. [Inspection](../crates/views/src/presentation/inspection.rs) decides
   whether a complete editable copy is possible. In
   [Files::open_checked](../crates/views/src/presentation/files.rs), trace
   the disk probe and exact match before promotion. `ReadOnlyReason` there turns
   a refused probe into the text under Writing in File details.
3. Follow [byte rows](../crates/views/src/surface/bytes.rs) from the page
   ticket through the [content host](../crates/ui/src/content.rs) to
   [byte drawing and accessible runs](../crates/ui/src/content/bytes.rs).
   Check page navigation with `cargo test --locked -p pell-ui --lib inspection`,
   row order with `cargo test --locked -p pell-ui --lib content` and dock
   clearance with `cargo test --locked -p pell-ui --lib viewport`.
4. Follow [recognition](../crates/views/src/surface/registry.rs) from the
   opening page and from `record_save` after the destination is accepted.
   Run `cargo test --locked -p pell-views --test recognition`. For filename
   hints follow [format core](../formats/core/src/lib.rs) to
   [tabular defaults](../formats/families/tabular/src/lib.rs) and the
   [CSV](../formats/adapters/csv/README.md) or [TSV](../formats/adapters/tsv/README.md)
   adapter. An extension grants no write permission.

For complete delimited input follow [display selection](../crates/views/src/surface/open.rs)
through promotion into the [pane index](../crates/views/src/surface/table/lifetime.rs).
Check both access paths with `cargo test --locked -p pell-views --test table_open`
and late replies with `cargo test --locked -p pell-views --lib table`.

For [resizing and inserting at boundaries](../crates/ui/src/content/table/controls/structure/edges.rs)
see [column placement](../crates/design/src/table/fit.rs). The
[row and column menu](../crates/ui/src/content/table/controls/structure/menu.rs)
uses [value counts](../crates/views/src/surface/table/impact.rs) for deletion.
[Pane history](../crates/views/src/surface/table/structure.rs) follows the
document undo steps. Check interactions with
`cargo test --locked -p pell-ui --lib content::table`.

For [range gestures](../crates/ui/src/content/table/controls/gesture.rs)
follow [display selection](../crates/views/src/surface/table/range.rs) into
[contour geometry](../crates/design/src/table/range.rs) or
[clipboard planning](../crates/views/src/surface/table/clipboard.rs).
The [host](../crates/ui/src/content/table/controls/structure/commands.rs)
checks the captured selection before applying a result.

For [inline input and additions](../crates/ui/src/content/table/controls/edit.rs)
follow [window admission](../crates/views/src/window/table_move.rs) through
[checked delivery](../crates/views/src/presentation/editor/table_move.rs) to
[tabular edits](../formats/families/tabular/src/edit.rs). Check replacement,
projection and shared history with `cargo test --locked -p pell-views --lib table_edit`
and byte preservation with `cargo test --locked -p pell-format-tabular --test edit`.

For editable Table and Source switches follow the [presenter](../crates/views/src/presentation/editor/table_switch.rs)
through the [record index](../crates/views/src/surface/table/index.rs) to
[decoded field offsets](../formats/families/tabular/src/fields.rs). Check raw selections and
caret boundaries with `cargo test --locked -p pell-views --test table_switch` and
`cargo test --locked -p pell-format-tabular --test fields`. For selection and scrolling
across asynchronous rebuilds run `cargo test --locked -p pell-views --lib table_switch`.

For desktop Table dispatch follow [command offers](../crates/views/src/commands.rs)
through the [header and menus](../crates/ui/src/desktop.rs) to the
[grid controls](../crates/ui/src/content/table/controls.rs). For late work
or a stale toolbar follow [history and rebuilds](../crates/ui/src/content/table/controls/history.rs)
through the [window sessions](../crates/views/src/window.rs).
Run `cargo test --locked -p pell-ui --lib desktop_table` for dispatch and
hidden delivery, `cargo test --locked -p pell-ui --lib content::table::controls`
for gestures and history, and `cargo test --locked -p pell-views --lib commands::tests`
for read-only and editable command availability.

For untrimmed bytes trace [byte sources](../crates/actions/src/files/source.rs)
and [streaming safety](../crates/storage/src/inspection/safety.rs). Run
`cargo test --locked -p pell-storage --test windows` for file changes and split
characters, and `cargo test --locked -p pell-actions --features test-support --test windows`
for request counts, delayed reads and session offsets.

For a wrong read-only reason run
`cargo test --locked -p pell-views --test save_lifecycle refused_probe` and
`cargo test --locked -p pell-desktop read_only_file`.
Check [reader](../crates/storage/tests/reader.rs),
[temporary copy](../crates/views/tests/temporary_copy.rs) or
`cargo test --locked -p pell-desktop --test utf8_admission`. Include a BOM,
a scalar crossing a read boundary and a file one byte over the limit.

## Table commands and styles

1. Trace [desktop registration](../apps/desktop/src/source.rs) through
   [Open and inspect](#open-and-inspect) to the [grid](../crates/views/src/surface/table.rs).
   Each decoded grid window holds at most 4,096 cells. Follow file
   coordinates through [order and filtering](../crates/views/src/surface/table/order.rs)
   and [reversible pane changes](../crates/views/src/surface/table/structure.rs).
   Run `cargo test --locked -p pell-views --test table_projection`.
   For a new format, check matching punctuation with different defaults in
   `native_save_as_rebinds_table_defaults_only_on_checked_success`. For a new
   view, follow [mode admission](../crates/views/src/presentation.rs) into
   [command offers](../crates/views/src/commands.rs). Run
   `cargo test --locked -p pell-views --lib extra_destination` for ordering
   and disabled choices.
2. Compare the [portable offers and stops](../crates/views/src/presentation/table_tools/menu.rs)
   with the [live menu checks](../crates/ui/src/content/table/controls/structure/menu/state.rs)
   and [activation](../crates/ui/src/content/table/controls/structure/menu.rs).
   Run `cargo test --locked -p pell-views --lib table_tools::menu` and
   `cargo test --locked -p pell-ui --lib controls::structure`.
   For a stale action, compare [window authority](../crates/views/src/window/table_move.rs)
   at offer and dispatch. Run `cargo test --locked -p pell-views --test table_save`
   and `cargo test --locked -p pell-ui --lib captured_history`.
   For Undo or Redo in All actions, follow `allows_command_control` from
   [Views](../crates/views/src/commands.rs) through `command_rows` and
   `activate_desktop` in the [desktop menu](../crates/ui/src/desktop.rs).
   Run `cargo test --locked -p pell-views --lib all_actions_history`.
3. Follow `record_save` in [file presentation](../crates/views/src/presentation/files.rs)
   to `Target::reconcile` and `Book::panel` in [table styles](../crates/views/src/presentation/styles.rs).
   Check the [desktop directory](../apps/desktop/src/profile.rs), [style library](../crates/actions/src/styles.rs)
   and [checked writes](../crates/storage/src/save.rs). Trace deferred close
   from the [close request](../crates/ui/src/close.rs) through the
   [publication worker](../crates/ui/src/desktop/styles.rs) to the
   [live notice](../crates/ui/src/frame/status.rs). Run
   `cargo test --locked -p pell-actions --test styles`,
   `cargo test --locked -p pell-views --lib presentation::styles` and
   `cargo test --locked -p pell-ui --lib only_style_save_announces`.
4. Follow [pane appearance](../crates/views/src/surface/table/appearance.rs)
   through [style resolution](../crates/views/src/table_style/paint.rs) to
   the [panel and grid stage](../crates/ui/src/desktop/styles/stage.rs),
   [native artwork](../crates/ui/src/content/table/paint/style.rs) and
   [sampled blend](../crates/ui/src/content/table/paint/transition.rs).
   For a new rule, pin its [wire tag](../crates/views/src/table_style/codec.rs),
   check the [portable choice](../crates/views/src/presentation/styles/layers.rs)
   and [control artwork](../crates/ui/src/controls/panel/art.rs), then check
   the actual grid cadence. Run `cargo test --locked -p pell-views --lib row_rule`,
   `cargo test --locked -p pell-ui --lib paint::transition` and
   [check the desktop](../CONTRIBUTING.md#check-table-styles).

## List a folder

Reading one level of a real folder is separate from the
[tree](#browse-a-folder-tree) built from it. The desktop's Files sidebar reaches
this code only through that tree.

1. [Listing](../crates/storage/src/listing.rs) starts from a `Root`, the
   location the user chose. If an unchanged folder is refused, start at
   `Root::list`, which compares the folder's identity and then opens one child
   name at a time. An `Unsupported` error means that the Windows volume does not
   identify its folders.
2. [Unix](../crates/storage/src/listing/unix.rs) and
   [Windows](../crates/storage/src/listing/windows.rs) open children and decide
   each entry's kind. Windows calls the
   [folder bridge](../crates/storage/metadata/src/windows/folder.rs). Check
   these if a link is followed or a special file is reported as something else.
3. `next_batch` decides whether a listing can continue. A read error must end
   as `Failed`, because a native iterator can stop quietly after one.

Run `cargo test --locked -p pell-storage --lib listing` for batch limits,
cancellation and failure. Run `cargo test --locked -p pell-storage --test listing`
for real folders, link loops, denied access and folders exchanged for links.
On Windows run `cargo test --locked -p pell-file-metadata folder` for native
record parsing and folder identity.

## Read a listed file

Start at `activate_file` in the [sidebar tree](../crates/ui/src/sidebar/tree.rs)
for a press, keyboard release or accessibility click. The
[window](../crates/views/src/operations/lifecycle/coordination.rs) resolves the
displayed target in `start_listed_open` and reserves a read. A worker opens
the file and keeps the same pin across ownership retries.

For the in-process route, follow the [Files client](../crates/mcp/src/files.rs)
through the [window port](../crates/views/src/window/files.rs). Run jobs from
`take_listed_work` off the input thread. Deliver through `finish_open`
and run every `Retry` on a worker. Use `fail_open` if a worker fails.
`route_listed` settles the client's request and returns `Ignore` so the
host cannot install a second tab. After delivery, drain
`Browser::next_work` on the host, run each job off-thread and pass replies
to `Browser::deliver` until idle. This releases pins and runs refreshes.
Run
`cargo test --locked -p pell-mcp --test files` for grant isolation,
stale rows, ownership retries, dirty tabs and close handling.

1. [Actions](../crates/actions/src/browse.rs) issues a `ListedFile` only from an
   entry reported as a file. If a row has no file, start at `ListedEntry::file`.
   `ListedFile::open` joins the names for one request and translates the error.
2. `Root::open_file` in [listing](../crates/storage/src/listing.rs) checks the root
   and each folder again. [Unix](../crates/storage/src/listing/unix.rs) and
   [Windows](../crates/storage/src/listing/windows.rs) then open the file from its
   parent. Check these if a link is followed or a pipe blocks the open. On Windows
   an `Unsupported` error can also mean that the volume has no
   [full identifier](../crates/storage/metadata/src/windows/identity.rs).
3. The [open file](../crates/storage/src/listing/file.rs) holds the file and
   its parent. [PinnedFile](../crates/actions/src/browse/pinned.rs) passes it on
   without exposing storage. If a file stays open, look for a remaining pin or
   reader.
4. [PageReader](../crates/actions/src/files/pages.rs) starts a
   [reader](../crates/storage/src/inspection/reader.rs) on that handle for its
   first page. After `Changed`, retry with a new reader from the pin.
5. [Files::load](../crates/views/src/presentation/files.rs) checks the format
   and exact opening bytes for both paths and pins. For an unexpected read-only
   tab, follow `ListedFile::bind` to [Version::from_listed](../crates/storage/src/save/listed.rs).
   It checks the parent reached from the picked root and asks Storage to verify
   the held file before reading any bytes for editing.
6. If focus moves unexpectedly, follow the request generation from
   [apply_open](../crates/ui/src/files.rs) to
   [listed_delivery](../crates/ui/src/sidebar.rs). A background request must
   leave the earlier foreground claim alone in [jobs](../crates/actions/src/workspace/jobs.rs).

Run `cargo test --locked -p pell-storage --test listing activation` for swaps,
links, special files, independent pages and release. The release check runs on Linux
and Windows only. Run
`cargo test --locked -p pell-actions --features test-support --test browse` for
unlisted siblings, stale roots, exact bytes and retry. Without the feature, the
scripted cases are left out. Run `cargo test --locked -p pell-actions --doc` to
check that names and kinds cannot be altered. CI does not run that one. On Windows
run `cargo test --locked -p pell-file-metadata identity` for full identifiers.

## Match a listed file to an open item

1. [OpenTarget::listed_owner](../crates/actions/src/files/resolve.rs) checks
   held versions and inspection readers. An editable tab can also claim its
   destination. An earlier read-only file at that destination can block a new
   open. For an alias, follow `same_entry` and `same_destination` in the
   [pinned file](../crates/storage/src/listing/file.rs).
2. For a late picker or system open, follow [read](../crates/views/src/operations.rs)
   through `loaded_owner`. A path and a loaded object can identify different
   tabs after a rename. [finish_open](../crates/views/src/operations/lifecycle/coordination.rs)
   must retain the loaded object on every retry, even after an activation.
3. [HeldOwner::find](../crates/actions/src/files/owners.rs) compares only the
   handles supplied to it. Its [outcomes](architecture.md#finding-who-holds-a-listed-file)
   alone cannot decide which tab to activate.

Run `cargo test --locked -p pell-desktop --test listed_open -- --nocapture`
for both reply orders, competing claims, replacement and Undo. Check the
reported case sensitivity before counting capitalization coverage.
Run `cargo test --locked -p pell-storage --lib save::listed` for parent and
leaf substitutions and `cargo test --locked -p pell-views --test sidebar`
for background focus and refresh.

## Browse a folder tree

Each window browses one picked folder in its Files sidebar. `Tree` in
[shell](../crates/views/src/presentation/shell.rs) is a different model that only
its own tests fill.

1. [Actions](../crates/actions/src/browse.rs) hides storage behind `BrowseRoot`.
   Start here if an error has the wrong kind or a native name is refused.
   [ListedFolder](../crates/actions/src/browse/folder.rs) shares the names above it
   and joins them for one listing. Start there if deep trees use too much memory.
   A row's file follows [its own trail](#read-a-listed-file).
2. [Browser](../crates/views/src/window/browser.rs) owns the picker, location,
   filter and job limits. If a folder never loads, check that the host delivers
   every reply, then follow `next_job`. If a late reply changes something, start
   at `deliver`. If the list of folders is wrong or a visit is refused, start at
   `places` and `visit_place`.
3. [Tree](../crates/views/src/window/browser/tree.rs) keeps folders, focus and
   the displayed rows. `install` replaces a listing and repairs focus. Keys that
   survive a refresh come from `arrange` in
   [listing](../crates/views/src/window/browser/listing.rs).
4. [Work](../crates/views/src/window/browser/work.rs) runs on a worker. `read`
   takes one batch and `matches` applies the filter. The
   [row types](../crates/views/src/presentation/sidebar.rs) are what a view draws.
5. [The tree in the kit](../crates/ui/src/sidebar/tree.rs) draws the rows, handles
   their keys and runs the jobs. If a reply is lost, start at `run_browser` and
   `deliver_browse`. If the focused row is out of view, start at `hold_row`, or at
   `apply_filter` after a search. If a message is missing, start at `empty_message`
   for the tree, `folder_note` for an open folder's row and `folder_notices` for the
   document.
6. Follow [Sort and browse](../crates/views/src/presentation/files/menu.rs)
   through `mount_popup` and `admit_request` in the
   [popup](../crates/ui/src/sidebar/popup.rs). Full and Restore use
   `capture_sort` and `resize_sidebar` in the [window](../crates/views/src/window/files.rs).
   Check `close_popup` for focus return and `apply_size` in the
   [sidebar](../crates/ui/src/sidebar.rs) for the resulting mode.
   Run `cargo test --locked -p pell-views --test sidebar sort_resize`,
   `cargo test --locked -p pell-ui --lib sidebar::popup::tests::sort_size`
   and `cargo test --locked -p pell-mcp --test files sort_size` for
   admission, changed fit and grant isolation.
   If a menu stays open too long, start at
   `settle_popup`. If a shortcut acts behind one, start at `reaches_window`. If its
   rows, rule or caption are misplaced, start at
   [layout](../crates/interface/src/layout.rs). If the focused item is
   cut off in a low window, start at `resting` there. If a long folder name breaks or
   reads wrongly, start at `wrap` in [its lines](../crates/ui/src/sidebar/lines.rs).
   A press that reaches the wrong row starts at `Target` in
   [modal](../crates/ui/src/modal.rs). If the folder's name above the search is
   missing, start at `location_parts` in [sidebar](../crates/ui/src/sidebar.rs).
7. For Refresh and Collapse all, follow the
   [options declaration](../crates/views/src/presentation/files/menu.rs),
   `mount_popup` and `folder_option` to the
   [window binding](../crates/views/src/window/files.rs) and
   [runtime gate](../crates/runtime/src/files.rs). Check visit, listing and
   menu identity before tracing expansion in `Tree::collapse_all`. Run
   `cargo test --locked -p pell-runtime` for admission,
   `cargo test --locked -p pell-views --test sidebar --test files_show collaps`
   for stale work and focus,
   `cargo test --locked -p pell-views --test sidebar --test files_show refresh`
   for requested listings and
   `cargo test --locked -p pell-mcp --test files open_never_authorizes_collapse`
   for denial with an Open grant.
8. For a wrong stop or dismissal, follow [native input](../crates/ui/src/menu.rs)
   through the [host](../crates/host/src/lib.rs) to
   [interaction policy](../crates/interface/src/policy.rs). Compare
   `cargo test --locked -p pell-host --test menus` and
   `cargo test --locked -p pell-ui --lib menu::tests`.
   Run `cargo test --locked -p pell-gallery --lib` for synthetic options.
   These fixtures do not verify native focus delivery or screen reader output.

Run `cargo test --locked -p pell-ui --lib sidebar::tree` for rows, messages, focus and
the search over real folders, and `cargo test --locked -p pell-ui --lib sidebar::popup`
for menu items and keys. `cargo test --locked -p pell-ui --lib sidebar::lines` covers
long names in either direction, and `cargo test --locked -p pell-ui --lib sidebar::tests`
the name above the search. Follow the manual steps in
[Contributing](../CONTRIBUTING.md) for focus and scrolling in a window.

Run `cargo test --locked -p pell-actions --features test-support --test browse` for
real folders, links, a replaced root and shared names in deep listings. Run
`cargo test --locked -p pell-views --test sidebar` for late replies, refresh,
places, limits, filtering, keyboard movement and the file behind a real row. Run
`cargo test --locked -p pell-views --lib browser` for a very deep tree on a small
stack and for a filter cancelled partway.

## Input and clipboard

The displayed text can include an uncommitted input method mark. A callback
must still refer to the pane, selection and composition that created it.

1. [Native handler](../crates/ui/src/editor/native.rs) supplies UTF-16
   positions. Follow [source windows](../crates/views/src/presentation/input/window.rs)
   and [input routing](../crates/views/src/presentation/input.rs) into
   [pane state](../crates/views/src/source.rs). Window offsets are absolute.
2. [Navigation](../crates/navigation/src/lib.rs) owns anchor mapping.
   Check [graphemes](../crates/navigation/src/grapheme.rs),
   [line movement](../crates/navigation/src/lines.rs) or
   [UTF-16](../crates/navigation/src/utf16.rs) before changing offsets.
   [Find](../crates/navigation/src/find.rs) reuses a cancellable literal
   matcher for exact search or Unicode simple case folding through
   [the fold key](../crates/navigation/src/find/fold.rs). Source ranges use
   original bytes. [Table](../crates/views/src/surface/table/find.rs) searches
   decoded cells in display order and counts hidden rows.
   [Views](../crates/views/src/presentation/find.rs) owns the query episode,
   automatic selection guard and stepping with optional wrap.
   [Window sessions](../crates/views/src/window/find.rs) capture a named tab
   and recheck its surface and table index on delivery. A separate reveal
   checks the content and coordinates without activating the tab.
   For `find.search`, trace the [Read grant](../crates/mcp/src/find.rs)
   through the [document port](../crates/views/src/window/edit.rs) to
   `find_search` and `deliver_find`. Keep the worker reply opaque until
   delivery. Run `cargo test --locked -p pell-mcp --test find` for revocation,
   tab replacement, unchanged selections and filtered tables.
   Check the native routes with `cargo test --locked -p pell-views --lib window::find`
   and `cargo test --locked -p pell-views --lib surface::table::find`.
   Check the engine with `cargo test --locked -p pell-navigation --test find`
   and `cargo test --locked -p pell-navigation --lib find::fold`. Check the
   episode with `cargo test --locked -p pell-views --lib presentation::find` and
   `cargo test --locked -p pell-views --test find_acceptance --test find_busy`.
   A toolchain with a new Unicode version fails the version pin in the fold
   key until its exceptions are checked again.
3. [Go to position](../crates/views/src/presentation/goto.rs) checks the
   active Source target and refuses jumps during composition. It counts
   [logical lines](../crates/views/src/presentation/lines.rs) and grapheme
   insertion positions from one. A tab counts once. Column one is the line
   start, and the position after the last grapheme is valid. An invalid
   position leaves the selection unchanged. Check with
   `cargo test --locked -p pell-views --lib presentation::goto`.
4. For paste or cut follow the [UI request](../crates/ui/src/editor/clipboard.rs),
   [portable checks](../crates/views/src/presentation/clipboard.rs) and
   [platform bridge](../crates/platform/clipboard/src/lib.rs). A late or
   unverified clipboard write must never delete text.
   Run `cargo test --locked -p pell-clipboard --lib small_caller_stack` to
   check packet handling on a small caller stack without native clipboard access.

Check [input](../crates/views/tests/input.rs),
[input windows](../crates/views/tests/input_window.rs) or
[clipboard](../crates/views/tests/clipboard.rs). Try a reversed selection,
a split surrogate and a late callback after switching tabs.

## Edits and history

One session owns mutation. Undo restores text from an earlier root while the
revision advances. A retained text snapshot alone cannot authorize an edit.

1. [Session::apply](../crates/actions/src/lib.rs) checks identity and policy.
   For missing commands check the [registry](../crates/contracts/src/lib.rs),
   [edit bindings](../crates/actions/src/lib.rs) and
   [ports](../crates/actions/src/command.rs). Check discovery order, rights
   and purposes with `cargo test --locked -p pell-mcp discovery_preserves`.
   Follow a request
   from the [in-process client](../crates/mcp/src/lib.rs) to the
   [named tab](../crates/views/src/window/edit.rs). Check grants and revocation
   with `cargo test --locked -p pell-mcp`. Native [menu commands](../crates/views/src/commands.rs)
   take Undo and Redo identities from their history intents. Both routes reach
   [Editor::settle](../crates/views/src/presentation/editor.rs) after applying
   history. Run `cargo test --locked -p pell-views --test shared_commands` for
   background edits, input, close and save admission and table order.
2. [Document](../crates/document/src/lib.rs) publishes outcomes and
   [TextSnapshot](../crates/document/src/text.rs) exposes borrowed reads.
   Keep the following representation details inside this crate.
3. Follow [resident edits](../crates/document/src/pieces/transaction/document.rs)
   to [history](../crates/document/src/pieces/transaction.rs),
   [adjacent typing](../crates/document/src/pieces/typing.rs),
   [resident spans](../crates/document/src/pieces/resident.rs) and
   [tree operations](../crates/document/src/pieces.rs).
4. For a slow close or busy fork, check [owner reservations](../crates/actions/src/resources.rs)
   and [worker disposal](../crates/actions/src/disposal.rs). Trace the
   last reader as well as the session. Return a used slot only after destruction.

Check [history](../crates/document/tests/history.rs),
[flat-text parity](../crates/document/src/pieces/tests/parity.rs),
[splice oracle](../crates/document/tests/splice_oracle.rs) or
`cargo test --locked -p pell-actions --lib resources::tests`.
That check fills every document slot in its process. Put other tests that open
a `Session` in `crates/actions/tests`, or give them their own lane.
Retain an old reader, undo, branch and verify the reader still sees its bytes.

## Capture a draft

1. [Session::protect](../crates/actions/src/lib.rs) opts a bounded session
   into capture. Follow the first effective edit through `Session::apply`.
   A no-op queues nothing. Undo and Redo follow the same path.
2. [Capture](../crates/actions/src/draft.rs) queues a checkpoint first.
   After a missed edit, it must queue another checkpoint before sending
   more changes. Check [checkpoint capacity](../crates/actions/src/resources.rs)
   when a save and a checkpoint compete for the last slot.
3. Open `DraftStore` off the input thread. Follow `Worker::serve_next`
   through the journal write to `Session::refresh_protection`. Check the
   durable sequence, lag and failure separately. A refresh can retry a
   missed checkpoint without another edit.

Check failed checkpoints and worker disconnects with
`cargo test --locked -p pell-actions --lib draft::tests`.
For recovery and save capacity, run
`cargo test --locked -p pell-actions --test draft_capture --test draft_capture_lane`.

## Restore a draft

1. Given a known draft identity, follow
   [DraftStore::restore](../crates/actions/src/draft/restore.rs) on the worker.
   Check the display label, verified sequence and any stopped replay or
   newer journal that recovery could not use. Restore must release the
   lease and leave the original unchanged. With the draft store full or
   recovery off, verify that an admitted copy opens without creating a
   second draft. Protection of the copy is a separate step.
2. [Presenter::restored](../crates/views/src/presentation/editor.rs) takes the
   new session and its encoding prefix. Even an empty copy starts modified
   because it has no saved baseline or destination.
3. Follow [Save As](#save-and-close) through destination review and delivery.
   A late receipt establishes a baseline for the revision written to disk.
   Later edits must still show as modified.

Check with `cargo test --locked -p pell-actions --test draft_restore` and
`cargo test --locked -p pell-views --test restore_session`.

## Status and saved state

A count follows committed text. Modified answers whether the current body
differs from the saved body, even if revisions differ.

1. [Status](../crates/views/src/presentation/status.rs) updates counts
   using a verified transition and the removed chunks. A skipped transition
   requires a recount. Check selection edges and whitespace across chunks.
2. [Editor](../crates/views/src/presentation/editor.rs) tracks the saved
   baseline. A local mismatch proves a change. A possible restoration needs
   exact equality across the body. Keep the original BOM outside this range.
3. [File facts](../crates/views/src/presentation/file_facts.rs) supplies
   format, encoding, size and writing lines for File details. Inspection
   describes only its current page. Check
   [operations](../crates/views/tests/operations.rs) with `file_facts`.
   [Document facts](../crates/views/src/presentation/document_facts.rs) adds
   counts and reading time for Document details. The
   [card](../crates/ui/src/desktop/details.rs) places them above the status and
   repeats current file messages. Run
   `cargo test -p pell-views --test status` for the facts,
   `cargo test -p pell-design status_card` for the room above the status and
   `cargo test -p pell-ui --lib desktop::details` for its route and messages.
   Then follow the manual steps in [Contributing](../CONTRIBUTING.md).
4. Check [status](../crates/views/tests/status.rs) and
   [save lifecycle](../crates/views/tests/save_lifecycle.rs). Restore two
   disjoint edits one at a time and test a save receipt after further typing.

## Save and close

The picker remembers its target. The save job holds the actual bytes.
A successful write can update the baseline even when a pending close is stale.

1. [File UI](../crates/ui/src/files.rs) schedules work and restores focus.
   [Lifecycle](../crates/views/src/operations/lifecycle.rs) owns pending
   decisions. [Operations](../crates/views/src/operations.rs) validates
   generations and destinations before accepting results.
2. [Presenter::draft](../crates/views/src/presentation/files.rs) captures
   one shared reader. Follow its prefix and chunks through the
   [Actions publication job](../crates/actions/src/files.rs) to
   [checked publication](../crates/storage/src/save.rs) and
   [metadata checks](../crates/storage/metadata/src/lib.rs).
   For competing saves, follow the [document lock](../crates/storage/src/save/lock.rs)
   from the writable original through settlement. Run
   `cargo test --locked -p pell-storage --lib document_lock`.
3. Follow a conflict into [review](../crates/ui/src/files/review.rs) or
   a pending decision into [close](../crates/views/src/presentation/close.rs).
   Busy must preserve the draft and any still-valid comparison.
   If a mark is wrong or missing, start at `Comparison::between` in
   `presentation/files/compare.rs` in Views, which also bounds the work and
   supplies `note` and the `spoken` changes. `blank` there counts changed spaces
   and tabs for speech. If the marks are right but the
   comparison opens in the wrong place, follow `reveal_change` and
   `change_offset` in review. For the name and saving text in the close
   question, see `affected_item` and `leave_save_feedback` in the
   [close dialog](../crates/ui/src/close.rs). If its folders do not tell two files
   apart, start at `CloseRequest::locations` in Views. Run
   `cargo test --locked -p pell-views --lib files::compare`,
   `cargo test --locked -p pell-views --lib locations`,
   `cargo test --locked -p pell-ui --lib first_change` and
   `cargo test --locked -p pell-ui --lib close::`.
4. If the disk warning is missing or shows twice, start at `messages` in
   [frame](../crates/ui/src/frame.rs) and `NoticePlace` in the
   [sidebar](../crates/ui/src/sidebar.rs). Run
   `cargo test --locked -p pell-ui --lib warning`.
5. If a change on disk goes unnoticed after returning to the window or a tab,
   follow `recheck_file` in the [file UI](../crates/ui/src/files.rs) to the
   [recheck slot](../crates/views/src/operations/lifecycle/recheck.rs) and the
   [comparison](../crates/storage/src/save/standing.rs). Run
   `cargo test --locked -p pell-views --test save_lifecycle recheck`,
   `cargo test --locked -p pell-storage --lib standing` and
   `cargo test --locked -p pell-desktop recheck`.
6. [WindowSessions::session_end_blocker](../crates/views/src/window.rs)
   checks documents only. The interface owns composition, pending paste,
   unfinished table cell input and unsaved panel settings. Nothing calls this
   check yet. Run `cargo test -p pell-views --test session_end`.

Check [busy retry](../crates/views/tests/save_busy.rs) and
[close](../crates/views/tests/close.rs).
[Target resolution](../crates/actions/src/files/resolve.rs) keeps a held
object match from authorizing a write. See the alias regression in
[save_lifecycle](../crates/views/tests/save_lifecycle.rs), which also covers
typing during a save, a missing file and a late picker answer. The
[desktop source tests](../apps/desktop/src/source.rs) repeat the open routes,
missing originals and incomparable files with real files. Run
`cargo test --locked -p pell-views --test save_lifecycle`,
`cargo test --locked -p pell-desktop source`,
`cargo test --locked -p pell-actions --features test-support --lib files` and
`cargo test --locked -p pell-storage --lib save`.
Use disposable paths and compare exact bytes on success and refusal.

## Check macOS quit

Follow the [AppKit delegate and timer](../crates/platform/appkit/quit.m)
through the [quit attempt](../crates/platform/src/quit.rs) to
[the window close walk](../crates/ui/src/close.rs). Verify that a cancelled
check cannot restart, and that only removal permits a positive reply.
Check both native window delegate wrappers, including ordinary close during
a borrowed update. A detached Open is abandoned by the window close walk.
An existing tab check keeps its scope and cannot start another walk.
Run `cargo test --locked -p pell-platform --lib quit::` on any system.
On macOS run `cargo test --locked -p pell-appkit --lib quit` for the
stand-ins and `cargo test --locked -p pell-platform --test gpui_quit`
for installation on the pinned backend in its own process. Add
`--features native-checks` for explicit before and after method inspection.
Neither test sends a quit event. The [edited-note native check](../crates/ui/src/desktop.rs)
requires an isolated test bundle and a synthetic file. Require its PASS
marker, since premature termination can also exit successfully.

For a refusal, trace the live window, No reply and return from the enclosing
Apple event send or `terminate:` before the default-mode timer releases the
guard. Check overlapping `terminate:` and Apple events separately. Neither may
discard the edit or replay a quit. Check that a later quit asks again. If the
last window closes during the refusal, expect one deferred quit after release
and an unguarded request that terminates immediately.

## Read and change settings

Start at the [desktop profile](../apps/desktop/src/profile.rs) for location
and first-save directory creation. The [window host](../crates/ui/src/desktop/settings.rs)
mounts the [Settings panel](../crates/ui/src/settings.rs), checks the sender
and revision, and applies successful results. Trace a held close back into
[window close checks](../crates/ui/src/close.rs). Compare failure delivery
while Settings is open, fading or gone. Check [More](../crates/ui/src/desktop.rs)
for the Settings command and [chrome](../crates/ui/src/chrome.rs) for drag regions.

For a new control, follow the [catalog](../crates/views/src/preferences/catalog.rs)
through [focus and offers](../crates/views/src/preferences/panel/focus.rs)
to [rows](../crates/ui/src/settings/paint/rows.rs) and
[popup choices](../crates/ui/src/settings/paint/menu.rs). Test the portable
projection and its native control mapping independently. Run
`cargo test --locked -p pell-views --lib preferences::` and
`cargo test --locked -p xtask test_support_is_dev_only`.

For panel size and clearance follow `ModalPanel` in
[placement](../crates/design/src/placement.rs) into the
[shared shell](../crates/ui/src/modal/panel.rs). Compare the
[Settings layout](../crates/ui/src/settings/layout.rs) and
[Controls example](../crates/ui/src/gallery/patterns/panel.rs).
Run `cargo test --locked -p pell-design --lib modal_sizes`,
`cargo test --locked -p pell-ui --lib modal` and
`cargo test --locked -p pell-ui --lib settings::`.

1. Run [settings operations](../crates/actions/src/settings.rs) off the input
   thread. Use the same absolute path in every process. Reserve the file
   and its `<name>.lock` sibling in a dedicated local per-user directory
   with reliable file locks. Network and synced folders are unsupported.
   `read` calls
   [probe_within](../crates/storage/src/save.rs) with the settings byte limit.
   The probe reads at most one extra byte to detect growth. Only `NotFound`
   selects the missing-file defaults.
2. [SettingsDocument](../crates/settings/src/lib.rs) parses the TOML.
   A known choice can still be read when rewriting would lose a comment,
   an unknown key or value, or a newer schema. Both `change` and `reset`
   respect that refusal.
3. Actions validates the generated text before writing. Creation refuses to
   overwrite a file that appeared after the read. For a changed replacement,
   Storage holds the [sibling lock](../crates/storage/src/save/lock.rs)
   through the final version check and rename. Leave the empty lock file in
   place. On `Busy` or `Stale`, reread before retrying. External editors can
   still write between the last check and the rename. Unchanged settings and
   ordinary document saves skip this lock.

Run the relevant check from the repository root.

- `cargo test --locked -p pell-actions --test settings`
- `cargo test --locked -p pell-storage --lib bounded_probe`
- `cargo test --locked -p pell-storage --lib save::lock`
- `cargo test --locked -p xtask session_and_composition_boundaries`

## Native presentation

Views describes the state. Design decides what fits. UI measures, paints
and handles input. Platform supplies native capabilities.

1. Start at [frame](../crates/ui/src/frame.rs), [placement](../crates/design/src/placement.rs)
   and [viewport](../crates/ui/src/viewport.rs). For captions follow
   [platform](../crates/platform/src/lib.rs) to the
   [Windows bridge](../crates/platform/windows/src/lib.rs).
   If text, history, status or notices drift apart sideways, check that
   `document_pane` supplied the width, that `in_pane` moved the controls and that
   `Insets::leading` moved the text by the same amount.
   Run `cargo test --locked -p pell-ui --lib` with the `docked` filter to place
   the same controls in full and offset panes. Then use `shift_once`, which
   compares editor layouts with and without a dock, and `beneath_a_dock` for
   scrolling, presses and the caret. `beside_a_dock` checks accessible frames.
2. For editor scrolling and frame validity follow the [content host](../crates/ui/src/content.rs)
   into [Source](../crates/ui/src/content/source.rs). Run
   `cargo test --locked -p pell-ui --lib shift_redirects_vertical_scroll`.
   For caret or row drift follow [layout](../crates/ui/src/editor/layout.rs)
   through [splice](../crates/ui/src/editor/layout/splice.rs),
   [row blocks](../crates/ui/src/editor/layout/blocks.rs) and
   [glyph lookup](../crates/ui/src/editor/layout/glyphs.rs). Compare against
   a fresh layout at the same bounds, scale, zoom and mark.
3. Check [drag](../crates/ui/src/editor/drag.rs) and native callbacks before
   repaint. For long-line Undo inspect [Windows layout retention](../crates/ui/src/editor/layout/retention.rs).
   Reuse can avoid reshaping a known line. A new line can still be expensive.
4. The blank editor hint is painted from `Layout::hint` at the first row and
   reported as the accessible placeholder. It must never enter the source
   projection or the rows. `scroll_thumb` in [viewport](../crates/ui/src/viewport.rs)
   places the position bar for the editor and File details. Run
   `cargo test --locked -p pell-ui --lib hint_marks`, then use the
   `scroll_thumb` and `scroll_cue` filters. By hand, compose and cancel
   in a blank note and compare the hint with the first typed character.

For macOS accessibility focus, follow [startup](../crates/platform/src/accessibility.rs)
to the [window method](../crates/platform/appkit/focus.m).
Run `cargo test --locked -p pell-appkit --lib focus` for forwarding and
superclass fallback. Run `cargo test --locked -p pell-platform --test gpui_focus`
to check both stock classes in a separate process without opening a window.

For window translucency follow [native materials](../crates/platform/src/materials.rs)
through the [host](../crates/ui/src/lib.rs) to [surface recipes](../crates/ui/src/surfaces.rs).
Check `cargo test --locked -p pell-platform --lib materials` for preference
changes and `cargo test --locked -p pell-ui --lib only_the_window_root` for
the tint and opaque masks. If borders ignore Increase contrast, start at
`native_palette` in the host and run
`cargo test --locked -p pell-ui --lib increased_contrast`. For macOS traffic lights compare the transparent
[hit shield](../crates/ui/src/chrome.rs) with `ButtonFade` in the
[viewport](../crates/ui/src/viewport.rs), which dims text near them. The
[shared line painter](../crates/ui/src/content/line.rs) places those glyphs
for both the editor and byte listings in `dimmed_glyphs`.
Run `cargo test --locked -p pell-ui --lib window_buttons` and `traffic_light`. For the editor islands follow [live paint](../crates/ui/src/editor/layout.rs)
through [local surfaces](../crates/ui/src/surfaces/local.rs) to the
[filter](../crates/ui/src/surfaces/blur.rs) and [glyph admission](../crates/ui/src/surfaces/blur/glyph/cache.rs).
The Files sheet takes its face from `Layer::backdrop` there and a dock from
`Layer::dock`, which also decides when it can show the window's own blur. Both are chosen in `sidebar_layer` in
the [sidebar](../crates/ui/src/sidebar.rs). For their contrast run
`cargo test --locked -p pell-design appearance`.
Run `cargo test --locked -p pell-ui --lib surfaces::` for paint order, coverage,
tile reuse and work limits. For stale color after a change, start with the
[frame identity](../crates/ui/src/surfaces/local/reuse.rs) and add
`local::reuse` to that filter. See [manual checks](../CONTRIBUTING.md#check-window-translucency).

Run `cargo test --locked -p pell-ui --lib editor::layout` or filter on
`native_endpoints_match_projected_ranges`. Check focus, screen reader names,
IME placement and the last visible row on the affected platform.
See [performance review](performance.md) for measurement boundaries.

### Icons and tool names

1. If the wrong icon or name shows, start at [tools](../crates/views/src/tool.rs)
   or [file types](../crates/views/src/file_type.rs). Rows choose theirs in
   `Row::icon` in [sidebar](../crates/views/src/presentation/sidebar.rs), folders
   to browse in `Place::icon` in
   [place](../crates/views/src/window/browser/place.rs), and file states in
   `state_icon` in [files](../crates/views/src/presentation/files.rs).
2. If a shape is wrong, find its entry in `master` in
   [geometry](../crates/ui/src/icon/geometry.rs). If only its place, color or
   sharpness is wrong, start at `element` in [icon](../crates/ui/src/icon.rs).
3. For a new icon, add its name to [the list](../crates/views/src/icon.rs) and
   its drawing to `master`. The build fails until both exist. Follow
   [the icon rule](architecture.md#icons).
4. Pell has no Markdown formatting controls yet. `Tool::MARKDOWN` names the tools
   for them, and [the gallery](../crates/ui/src/gallery/markdown.rs) shows their
   icons. Move their names out of the gallery with the first real control.

Run `cargo test --locked -p pell-ui --lib icon`. If it says the shared file no
longer matches, see [Contributing](../CONTRIBUTING.md#try-controls-in-isolation).

## Gallery and workspace

The gallery isolates controls from real files. Its synthetic workflows let
you test states such as replacement confirmation without risking a document.

- Follow [table samples](../crates/views/src/presentation/gallery/table.rs)
  through the [gallery layout](../crates/ui/src/gallery/table.rs) and
  [table controls](../crates/ui/src/content/table/controls.rs) to
  [native measurement](../crates/ui/src/content/table.rs) and
  [visible cells](../crates/ui/src/content/table/paint.rs).
  [Table layout](../crates/design/src/table.rs) owns fit, scrolling and pin limits.
  [Navigation](../crates/design/src/table/navigation.rs) moves through display
  rows. The renderer maps them to [file records](../crates/views/src/surface/table/order.rs)
  for selection and caches column widths by index and font.
  The [toolbar](../crates/ui/src/content/table/tools.rs) uses
  [placement](../crates/design/src/table/tools.rs) and
  [shared tools](../crates/views/src/tool.rs). Follow settings and pending
  order replacement through [pane choices](../crates/views/src/presentation/table_tools.rs).
  Run `cargo test --locked -p pell-views table_tools`. The
  [gallery host](../crates/ui/src/gallery/table.rs) supplies file command availability.
  Undo and
  Redo follow the history controls from [the presenter](../crates/views/src/presentation.rs).
  [Table interaction](../crates/ui/src/content/table/controls/interaction.rs)
  routes focus and schedules [sort and filter work](../crates/views/src/surface/table/order.rs).
  Follow replies through [window sessions](../crates/views/src/window.rs).
  Run `cargo test --locked -p pell-views --test table_order` for tab switches
  before and after delivery, superseded requests and closed tabs.
  [Gutter presses and drops](../crates/ui/src/content/table/controls/pointer.rs)
  use [row drag geometry](../crates/design/src/table/drag.rs) and share the
  keyboard move guard through delivery. [Visible row motion](../crates/ui/src/content/table/motion.rs)
  samples [transitions](../crates/design/src/table/motion.rs) independently
  of elapsed edge scrolling. Check a drop after the source leaves the viewport,
  cancellation and an overlapping keyboard command before delivery.
  [Keyboard moves and history](../crates/ui/src/content/table/controls/history.rs)
  check painted selections and intents against the current window session.
  Follow [move validation](../crates/views/src/window/table_move.rs) and
  [index delivery](../crates/views/src/surface/table/lifetime.rs). Check
  that Undo during a pending move retries a busy rebuild on slot release,
  a dropped reply cannot restore old rows and filtering uses the new index.
  Follow [file-order sampling](../crates/views/src/surface/table.rs) through
  [preview measurement](../crates/ui/src/content/table.rs) and
  [fit geometry](../crates/design/src/table/fit.rs). Check that filtering
  and resizing preserve scrolling widths and that moving record zero
  remeasures the changed weights. Run
  `cargo test --locked -p pell-design --test table_fit` for fit geometry.
  Run `cargo test --locked -p pell-ui --lib content::table` and
  `cargo test --locked -p pell-ui --lib gallery::table`. Check the single sample
  and disabled file commands before a move, after delivery and after Undo.
- Follow [gallery startup](../apps/gallery/src/main.rs) to
  [portable examples](../crates/views/src/presentation/gallery.rs) and
  [native controls](../crates/ui/src/gallery.rs). Check
  [review](../crates/views/tests/gallery_review.rs) or
  [patterns](../crates/views/tests/patterns.rs).
- For tabs, spaces and pins, start at
  [documents](../crates/views/src/presentation/gallery/documents.rs). For
  which files and references a space exposes, check
  [tree](../crates/views/src/presentation/gallery/tree.rs). For file actions
  and recovery copies, follow
  [library](../crates/views/src/presentation/gallery/library.rs) and
  [patterns](../crates/views/src/presentation/gallery/patterns.rs) into
  [context](../crates/ui/src/gallery/workspace/context.rs) and
  [recovery tests](../crates/ui/src/gallery/workspace/recovery_tests.rs).
- For simulated staging and commit, check
  [git](../crates/views/src/presentation/gallery/git.rs). For the rendered
  Files tree, Git controls and Full sidebar button, follow
  [sidebar](../crates/ui/src/gallery/workspace/sidebar.rs) and
  [files](../crates/ui/src/gallery/workspace/files.rs). The desktop's real
  picker and tree have a [separate trail](#browse-a-folder-tree).
- For an incorrect result, start at `refresh_results` in
  [finder](../crates/ui/src/gallery/workspace/finder.rs) and `Found::update`
  in [find/files](../crates/views/src/presentation/gallery/find/files.rs).
  For results that cover a match or Files that reopens unexpectedly, check
  `shown` in [workspace](../crates/ui/src/gallery/workspace.rs) and
  `settle_files` in the finder.
  `gallery::workspace::finder` covers cancellation, navigation, edits and
  placement at either side of the dock threshold.
- For sample headings, follow `View::outline` in
  [find](../crates/views/src/presentation/gallery/find.rs) into Document
  overview in Context or the [ruler](../crates/ui/src/gallery/workspace/ruler.rs).
  [Find/sections](../crates/views/src/presentation/gallery/find/sections.rs)
  groups matches, and [Design's ruler](../crates/design/src/placement/ruler.rs)
  fits strokes into the free space. For the real document scan follow
  [Window and tabs](#window-and-tabs).
- Run `cargo test --locked -p pell-views --lib presentation::gallery` for
  portable sample behavior and `cargo test --locked -p pell-ui --lib gallery::workspace`
  for workspace routing and placement. See the
  [manual gallery checks](../CONTRIBUTING.md#check-the-gallery-workspace).
- Check [workspace dependencies](../Cargo.toml), [ownership rules](../tools/xtask/src/main.rs)
  and [CI](../.github/workflows/verify.yml) when a package edge changes.
  Run `cargo xtask architecture`. Preferences and configurable layout have
  reserved crates. Current placement belongs to Design.
- For guide changes, stage new files before running
  `python3 tools/docs.py`. The [checker](../tools/docs.py) reads tracked
  files and verifies local file links and SVG roots. Check headings, examples
  and external links separately.
