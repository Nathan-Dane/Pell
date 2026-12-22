# Contributing to Pell

Start with a small example of something you want to do in a file. We welcome
reproductions, documentation, accessibility feedback and code. Use synthetic
examples that you have permission to share. See [security](SECURITY.md) for private reports.

Use the [desktop guide](docs/guide.md) for current behavior and
[implementation trails](docs/trails.md) to find the owner and a focused test.

## First ten minutes

Install [rustup](https://rustup.rs/) and a native linker. Use Xcode Command
Line Tools on macOS, MSVC Build Tools with Windows SDK on Windows or
build-essential on Ubuntu. From the repository root run

```sh
cargo xtask doctor
cargo test --locked -p pell-format-csv --test contract
```

Rustup installs the pinned compiler, rustfmt and Clippy. Doctor checks Cargo
and package ownership. For the native examples use Xcode with the Metal
toolchain, MSVC with the Windows SDK shader compiler, or the Linux packages
listed in [CI](.github/workflows/verify.yml). For the extended Windows
caption path, follow [caption setup](docs/architecture.md#native-caption-overlays).
System decorations are the fallback. Run these commands on a desktop with
a graphical session. Use a disposable copy if you edit the example file.

```sh
cargo run --locked -p pell-desktop
cargo run --locked -p pell-desktop -- formats/adapters/csv/fixtures/sample.csv
cargo run --locked -p pell-gallery
```

## Check desktop workflows

With no argument, type into an untitled note. Try Save (Ctrl+S or ⌘S)
with a new name. Choose Open…, type and save again. Edit
the file separately on disk and try Save. Compare the versions, cancel
and check that the external edit and your draft both survive. Use Save As
(Ctrl+Shift+S or ⇧⌘S) to choose a different, disposable file. Cancel
replacement in Pell, verify the file is unchanged, then repeat and confirm.
Use temporary examples for these checks.

Pass a path or use + → Open… to edit an eligible UTF-8 note up to 128 KiB.
Open a second note, switch back with Ctrl+Tab, and check that Undo still works.
Reopen the first file to check it activates its existing tab. Check the
outline of a Markdown note in More. Close with Ctrl+W or ⌘W.

Close the last tab with its button, from a menu and with the shortcut. The
window should stay, show only **New note** and **Open…**, and focus New. Typed
letters should go nowhere. Hold Ctrl+W or ⌘W on the last tab and check that the
window survives until a fresh press. Repeat with unsaved edits and try Cancel,
Discard and Save. Hold Enter on Discard too. It should not create a note. In the
empty window, cancel Open and check that focus returns to it. Open an unreadable
file, read the message and clear it with Escape. On Linux, repeat at 430 × 390 px
with an unreadable file named with 240 tab characters. The reason and both
buttons should stay visible, and a screen reader should read the whole name.
Start a slow Open and close the window with Ctrl+W or ⌘W. Start a slow Open,
choose Open… again and let the first file arrive behind the picker. Compose
text in it if the picker leaves the window usable, then choose, cancel or fail
the second. The text, composition and focus should stay put. Close during a
composition, then choose New and compose again. Check Tab and Shift+Tab, a
screen reader, dragging the window by its top edge, 430 × 390 px, full screen,
and light, dark and high contrast. Dock Files at a custom width with a filter
before closing the last tab. Both should return with the next note.

For the Files sidebar, compose text with an input method and press Files with
the pointer while the window is wide enough to dock. Focus stays in the note and
the text is entered once. On some systems the press finishes the composition.
If it changed the note, one Undo then reverses it. Replacing text with the same
text adds no Undo step. If the composition continues, finish it afterwards and
check the same. In a narrow window, opening the sheet moves focus to the filter
and cancels a composition the press did not finish. No composed text should
reach the filter. Compose in the filter too, then press a row. A row that moves
when the text is entered must not open a different file. Filter each list, scroll,
then close and reopen Files and visit the overflow list. The filter and place
should survive. Drag the window across 735 px with focus in the filter, on a
row and in the note. Use Tab and Shift+Tab to move between the sidebar and the
note, and check that they stay inside the sheet. Hold Enter on a Recent match,
cross 735 px, then release. Nothing should open. Focus the last visible row
and shorten the window. The whole row should stay visible, and scrolling away
from it afterwards should hold. Resize the window with the sheet open, then
close it and check that the text, caret and clicks still line up. Close the
sheet with Escape and by pressing outside, opened from Files and from a menu,
and check where focus returns. In a read-only file opened from a menu, try
Page Down afterwards. Start a slow Open and type in the filter while it
finishes. Change the file on disk and let a save fail with the sheet open.
Undo afterwards to check that the note itself never changed.

Compose in the note, then press the sidebar's edge and drag it. The press can
finish the composition here too. The text should appear once, focus should stay
in the note, and Escape during the drag should leave the text alone. If the
composition continues, its candidate window should follow the text. Go down to
210 px and check that the three list buttons stay on one row and the list does
not jump. Press Escape, right-click, switch apps or release outside the window during a drag.
Later moves should do nothing. Choose 420 px, narrow the window to 735 px, then
click the edge without moving it. Widen the window and check that 420 px returns.
At 210 px, also check that **New note** and **Open…** fit and that names have more
room than folders. Point at long and duplicate names in all three lists and in
the overflow menu. The tooltip should show the full name and path, and disappear
when the tab closes. Then use the arrow keys in each list and in the overflow
menu, with the pointer resting on another row. Only the focused row's hint should
appear, after about half a second, and it should stay on screen near the window's
edges. Move on quickly, scroll, switch apps, open a menu, cross 735 px and close
the tab with its shortcut. No old hint should stay or return, and focus should
move only where the key sent it. At 430 × 390 px, repeat with a file inside four
folders with 200-character names, on the first, middle and last visible rows. The
hint should stay in the window and off the focused row. Page Down and Page Up
should reach the whole path without moving focus or the list. Try this at 125%
scale too, near the end of a list of 200 tabs in the sheet and the overflow menu.
Switch between 100% and 125% with that row focused at the top and the bottom. It
should stay in view, and scrolling away from it afterwards should hold.
Point at the same rows and at the tab. The tooltip should fit and show both ends of the path. With
either hint open, switch to another app. It should disappear. With a screen
reader, check that each row reads its full path once, after its name.

Fill a list past its height and scroll from end to end. The
bar and edge lines should follow without moving rows or covering a focused row.
Pressing the bar should not resize the sidebar or show the resize cursor. Tab to
the edge and check that its focus line leaves the bar visible. Check the sidebar
in light and dark, and hold a row down to check that its folder stays readable.

Tab to the edge and try Left, Right, Home, End and Enter, also with a screen
reader. Narrow the window below 735 px from there. Focus should move to the
filter. At 430 px, a failed save should stay readable beside the sheet.

Press the document status at the lower right, then close its card with Escape
and by pressing outside. The caret, selection and scroll position should not
move, and typing should continue in the note. Repeat from the keyboard. Focus
should return to the status, and holding Enter or Escape should not act twice.
Compose text and press the status. The card should count only committed text,
and nothing composed should be entered twice. At 430 × 390 px, narrow the
status until its counts disappear and check that it still opens. Try a
temporary copy, a refused edit, a slow or failed save and a file changed on
disk. Each message should stay readable in the card, and the status should not
move while the card is open. Resize the window with it open, beside a docked
sidebar too. Follow **File details** and Back. Repeat at 430 × 390 px during a
slow save. Page Down, End, Enter and Space should work before it finishes, and
Escape should go back to its progress and then to where you started. Let the
save succeed, fail and find a changed file while the details are open, and check
that focus stays on something visible each time. With a screen reader, check that
the status is announced as **Document details** with its counts.

Use raw or larger files to check read-only inspection. Scroll in both axes
to the pane edges behind the floating controls. On a file larger than 128 KiB,
try Next and Previous with Space or Enter. Check the byte offsets. Pages
containing raw bytes show quoted text and separate hexadecimal rows. Try an
empty file and a missing path to compare their messages. Check that a
single-page raw file has no next or previous page.

Change the inspected file externally. Opening the same path should
activate the existing tab. Close that read-only tab, then open the path
again to verify that Pell reads the new contents.
The reader keeps the original handle and checks length and modification time
between reads. These checks cannot detect every concurrent edit.

## Check window translucency

On macOS put a high-contrast pattern behind the desktop window. Compare light
and dark appearances. The background should look softly tinted, with no sharp
detail from the pattern. macOS determines the blur strength. Scroll text
behind the traffic lights and menus. It should stay hidden there. Check for
one continuous tint behind the window buttons, including over a bright
backdrop. Scroll a selection and a read-only listing past that corner. Check
the adjacent text for a doubled seam, try the native buttons and drag the
window. In gallery Note, scroll a task into the caption band and check that
clicking its previous position cannot toggle it while hidden. In the
`--workspace` gallery at 430 × 390, choose Large and scroll about 75 points.
Check that no text appears behind the traffic lights. In the
editable text view, scroll a selection, ordinary text and emoji under the
header, history and status. Look for soft color moving with the ink and sharp
controls above it. Check blank paper, the typing hint, marked text and caret.
Switch tabs and resize with Files docked. Check for stale color or an offset.
A long line or many distinct glyphs can trigger an opaque fallback.
Open a close decision on an edited note. Check the dimmed document, opaque
dialog and text alignment, then cancel and keep typing.

With the window idle and inactive, toggle Reduce transparency and Increase
contrast in Accessibility → Display. Allow a second or two per change.
Either setting should make the background opaque. Clear both to restore
blur. Repeat across displays with different scales and in full screen.
Close the app during a change and check for errors. Check that the empty
window and read-only inspection match the editor, and that the gallery,
Windows and Linux stay opaque. Record the OS, scale and observed results.

On GPUI upgrades compare line baselines, subpixel rounding, dilation, Apple
A8 and straight-alpha BGRA raster sizes against the kit’s glyph sampler.
Recheck canvas order and inherited opacity, both bounds and rounded corners
in `paint_image`, and atlas retirement after dropping the last image handle.
Repeat the scroll check while monitoring frame time and texture memory.

## Try controls in isolation

Run `cargo run --locked -p pell-gallery` with an optional argument after
`--`. Choose one example at a time.

| Argument | Exercise |
| --- | --- |
| None | Default gallery. Compare themes and check keyboard traversal past unavailable controls. |
| `--source` | Sample editor. Try composition, selection and Undo. |
| `--review` | Review a proposed edit and try its decisions. |
| `--workspace` | Explore synthetic documents, library and search states. |

For a native change, record the OS, scale, input method, expected behavior
and what you actually observed. Distinguish keyboard tests, accessibility
tree inspection and screen reader speech.

## Check a format hint

Try reading [the CSV fixture](formats/adapters/csv/fixtures/sample.csv).
The source should retain the leading zeros and quoted comma. CSV and
TSV currently provide hints only. See [architecture](docs/architecture.md)
before extending a format.

## Check documentation

Keep user steps in [the desktop guide](docs/guide.md), ownership rules in
[architecture](docs/architecture.md) and code paths in [the trails](docs/trails.md).
After staging new files, run `python3 tools/docs.py` (or `python tools/docs.py`
on Windows) and `git diff --cached --check`. The checker reads tracked paths.
Follow section links manually and verify examples against the current CLI.

## Submit a change

1. Small fixes and documentation can go straight to a PR. For larger work,
   discuss the outcome first and claim a Ready issue. Open a draft early.
2. Fork and branch from main with a name like fix/csv-quoted-field.
3. Keep changes focused. Include a regression case or explain how to
   reproduce a native behavior. Update the relevant guide.
4. Format with `cargo fmt --all`. Review your diff, commit and push.
   Run the relevant package test alongside CI. Use `cargo xtask architecture`
   for ownership changes and `cargo xtask check` for workspace linting.
5. Explain what changed, how to verify it and what remains uncertain.
   Include keyboard and accessibility evidence for controls and before/after
   measurements for input, rendering or startup changes.

You are responsible for understanding submitted changes, including generated
code. Keep commit text about the work. Preserve authorship and legal credits.
Submit only material you can license under the applicable [project terms](LICENSE).

Read [governance](GOVERNANCE.md) and the [code of conduct](CODE_OF_CONDUCT.md).
