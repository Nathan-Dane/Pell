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

Run `cargo run --locked -p pell-ui --features native-checks --example native-checks -- <name>` once per check. Require exit 0 and one `PASS <name>` line within 60 seconds after building.

## Stage a local desktop package

Use Python 3 on the target system with an existing native desktop build.
Run from the repository root with a new directory under a private, existing
parent. For example, with Cargo's usual output directory, run

```sh
python3 -B packaging/test_stage.py
python3 packaging/stage.py target/debug/pell-desktop target/pell-local
```

On Windows use `python` and add `.exe` to the input binary name. The first
command checks temporary fixtures. On macOS it uses Clang and codesign to
test a small executable without running it. The second creates the new
directory and prints the main files in its `ready` folder. If
staging stops later, there is no `ready` folder. Ignore what it left and
start again with another new directory.
The script does not install or register Pell, change defaults or start the app.

By default the app folder and its archive are named
`Pell-<version>-<system>-<architecture>`. Both hold the app with its
[license notice](LICENSE) and both license texts. The version is the workspace
version in `Cargo.toml`, which the script reads through Cargo. Set `CARGO` if
Cargo is not on your path. The system and architecture come from the
executable, so stage it on the system it was built for. `SHA256SUMS` covers
the archive and the packaged executable. Record the revision and the input
executable's SHA-256 when you build. The script cannot infer the revision.

On macOS the script checks the private copy against the input, then ad hoc
signs only the staged app with `/usr/bin/codesign`, preserving entitlements.
It checks the signature with `--verify --strict` on both the staged app and
a fresh extraction. It compares file names, modes and bytes before promoting
the package. This local seal uses no signing identity and provides no
notarization or publisher verification. Keep the default package local.

Compare the build record's digest with `ready/BUILD-SHA256` on macOS.
Signing can change the executable, so its entry in `SHA256SUMS` covers the
signed copy. On Windows and Linux compare the build record directly with
the executable entry in `SHA256SUMS`. On every system verify the archive
digest before extraction, then check the extracted executable's digest
against `SHA256SUMS` and confirm its executable permissions.

The names below identify local tests only. Keep the output in place because
the Windows and Linux declarations include the resolved executable path.
They stay outside the archive for the same reason.

| System | App files in the named folder | Open With declaration |
| --- | --- | --- |
| macOS | `Pell.app/Contents/MacOS/Pell`, `Pell.app/Contents/Info.plist` and `Pell.app/Contents/_CodeSignature/CodeResources` | `io.github.nathan-dane.PellLocal` is an alternate editor for existing plain text, CSV and TSV types. |
| Windows | `PellLocal.exe` | `OpenWith.reg.txt` in `ready` is inert registry text under `HKEY_CURRENT_USER\Software\Classes\Applications\PellLocal.exe` only. Inspect the display name, `SupportedTypes`, `shell\open` and its `command`. Leave it unimported. |
| Linux | `bin/pell-local` | `share/applications/io.github.nathan_dane.PellLocal.desktop` in `ready` is one desktop entry for X11 and Wayland. It passes local paths as separate arguments with `%F`. |

The Windows list must match `.txt` plus the extensions in the adapters'
`format.toml` files. The macOS and Linux types are separate names, so update
all three when you offer another file type. The macOS minimum version follows
the shader target in GPUI and does not mean Pell was tested there.
Release builds on Windows have no console, so startup errors are not visible.

Avoid `%` in the Windows staging path because the Shell interprets command
placeholders. Linux executable paths cannot contain `=` and staging also
rejects tabs and line breaks there. These limits concern the package path.
The script does not bundle runtime dependencies or check system discovery.

### Stage an Apple silicon preview

The public layout is opt-in. Staging it does not authorize distribution.
On Apple silicon, use a clean native arm64 release build from the exact
reviewed commit. Record the commit, version, Cargo features, offline Metal
shader provenance and input executable SHA-256. Check for private paths
in the build before packaging.

```sh
python3 packaging/stage.py --public target/release/pell-desktop target/pell-preview
```

This mode accepts only a macOS arm64 executable on macOS. It creates
`Pell-Preview-<version>-macos-arm64.zip` with a matching folder containing
`Pell.app` and the license files. Both modes check the extracted app's
`Info.plist` and ad hoc seal against the expected bundle identifier.
The preview uses `io.github.nathan-dane.Pell`. It is ad hoc sealed without
Developer ID signing or Apple notarization.

Keep the staging directory, `BUILD-SHA256` and `SHA256SUMS` private.
Record the sealed executable and archive digests. Copy just the ZIP and
its adjacent `.zip.sha256` file to an empty directory and verify there.
For version 0.0.1, run

```sh
shasum -a 256 -c Pell-Preview-0.0.1-macos-arm64.zip.sha256
```

Before distribution, review third-party notices and confirm access to the
exact corresponding source. Test the same ZIP in a fresh login without
PellLocal. Download it through Safari from a loopback-only server on the
test Mac. Confirm quarantine and the archive digest before testing install,
first launch, Open With, file preservation and offline launch. Leave system
protections enabled. Document observed steps and tested macOS versions on
Apple silicon. The declared minimum is a build floor.

After approval of the commit and archive digest, distribute only the
verified ZIP and its archive checksum as package files. Repeat the digest
and first-launch checks on the actual download. Rebuilding or resealing
requires repeating the package checks.

### Check file delivery

Use a disposable login or VM for delivery checks, including direct launches.
Keep staging and extraction private to that environment. Start with no Pell
profile or other PellLocal copy and use synthetic files. A temporary `HOME`
alone cannot isolate desktop discovery. Record defaults and **Open With**
lists before and after the checks.

Report staging and delivery separately. Inspect the files in the table above
and record what the script produced. On macOS, Finder or a launch may cause
the system to list the staged `Pell.app` in **Open With** automatically.

Test delivery on a disposable desktop using an existing **Open With** entry,
including an automatically discovered one. Record its name and path. Keep the
original default and other applications intact. If no entry exists, mark the
delivery steps unverified. Do not manually register the staged files to create
one. Repeat on macOS, Windows, X11 and Wayland and record unavailable cases
separately. Mark Finder, Explorer and menu integration unverified unless you
exercised it through that entry. A missing entry leaves only discovery and
menu delivery unverified. You can still check direct arguments in step 3.
On Windows you can also use a disposable account to browse to the staged
executable from **Open With**. Choose **Just once** and record it as browsing.

1. With Pell stopped after a fresh boot, choose Pell for `Blå 100%.txt`,
   `日本 %20.csv` and `A & B.tsv` individually. Use different content in each.
   Check the exact file and first keystroke, undo and compare the disk bytes.
   Repeat with a warm cache and with Pell running. Check double-click only
   where Pell is already the user's choice.
2. Select several files together. Check each arrives once, in delivery order
   within each invocation. The staged Windows command uses a quoted `"%1"`
   per document. Windows may open separate windows. On macOS repeat while a close
   question is open, cancel the close and check the queued files and original draft.
3. Invoke the staged executable directly with three separate quoted
   arguments, one path per argument, with a missing path between two existing
   ones. Expect a message, both good files and no new file. This is the only
   step that supports claims about argument handling. It does not verify
   Finder events, file manager delivery or menu discovery.

## Check desktop workflows

On macOS, launch the built executable with a disposable home directory.
Use a physical path so that a temporary directory alias cannot redirect writes.

```sh
profile_home=$(mktemp -d)
HOME=$(cd "$profile_home" && pwd -P) target/debug/pell-desktop
```

Choose **More** → **Settings** with the pointer and keyboard. Check the cog
beside the menu entry and the shortcut announced by a screen reader. Escape
should return focus to **More**. With no tabs, check that **More** offers
only **Settings**, Escape cancels the menu and the file picker blocks both
entry routes. Try `⌘,` on macOS or `Ctrl+,` elsewhere from the editor and
check that focus returns to the editor after dismissal. Try a
narrow window, an empty window and an edited note with marked text. Drag the
top 44 pixels, traverse with Tab, search with an input method and check that
the note receives no input. Request a system file open during Settings.
Dismiss the panel and verify delivery. Repeat without a queued file and
check focus returns to the previous control. A window close request should
dismiss Settings first.

Compare Settings at client widths of 820, 819, 600 and 599 logical pixels.
The rail narrows, then gives way to a page menu below 600. On touch, check
the bottom sheet at 519 and the anchored list at 520. Resize with a list
open and check that the list and help hints stay clear of native buttons.
Use a screen reader to expand the page selector and collapse its list.

In the default Controls gallery open **Markdown icons** above the inline
samples. Repeat the rail and menu checks. In both dialogs, try dragging
between the card, caption and dimmed area in each direction. Switch windows
mid-press. None should dismiss the dialog. A fresh click on the dimmed area
should close only the top layer. Check Tab stays inside and Escape returns
focus to the launcher after any open menu closes.

Check that opening the panel creates no settings file. Change the theme,
then inspect `Library/Application Support/Pell/settings.toml` in the temporary
home. Change the file externally, try another setting and verify that the
external bytes survive. Reload before retrying. Check that Cancel during
**Reset all** leaves the file alone. Arm it again, switch windows and return.
The next click must ask for confirmation again.

In the temporary home, replace a working file with malformed TOML before
reloading after a conflict. Check that the last applied theme stays selected.
Repair the file and verify that modified Enter leaves Reload idle and plain
Enter reads it. Repeat with a protected file containing a comment.

With a delayed settings write in a disposable build, dismiss the panel and
request window close twice. Success should run the normal close checks once.
Repeat with a dirty note and verify the save prompt. In a separate run change
the settings file externally during the delay. Verify the window stays open,
the external bytes survive and the failure notice leaves focus in place.
Reopen Settings and reload.

Select text in a narrow window and try all three **Status bar counts** choices.
Check both rows, the persistent notice and the full counts in **Document
details**. Set a theme opposite to the system and hover over a tab with a
shortened file name and its entry in the open tabs list. Both hints
should follow the saved theme.
With Table Styles open, try the Settings shortcut. Repeat during the closing
animation. Settings should open only after Table Styles has finished closing.

With no argument, type into an untitled note. Try Save (Ctrl+S or ⌘S)
with a new name. Choose Open…, type and save again. Edit
the file separately on disk and try Save. Compare the versions, cancel
and check that the external edit and your draft both survive. Use Save As
(Ctrl+Shift+S or ⇧⌘S) to choose a different, disposable file. Cancel
replacement in Pell, verify the file is unchanged, then repeat and confirm.
Use temporary examples for these checks.

Delete the open file and try Save. It should say the file is missing, and Save As
with the same name should create it. Repeat with a renamed file, which should keep
its bytes, then move it back and Save. Rename it again, let Save fail and close
the window. Move the file back and press Save in the question. The window should
close with your edits in the file. Closing only the last tab instead leaves an
empty window. Make the file read-only and Save. Your edits
should stay, and Save should work once access returns.

Rename the open file first, then close its tab with unsaved edits. The question
offers Save and has no Save As button. Press Ctrl+Shift+S or ⇧⌘S, or choose Save
and then Save As in the comparison. Pick the file's own new name. The whole
reason should be readable at the smallest window size.

Open two notes and leave both unchanged. In another program, change the file of
the tab in front, then return to the window. **Changed on disk** should appear
without a question, and the text, selection, focus and Undo should stay as they
were. Put the same bytes back in the same file and return again. The message
should go. Repeat with a copy moved over the file, which should warn even with the
same bytes, and with a renamed file, which should say **Missing on disk**. Change
the file behind the other tab. Nothing should show until you switch to it. Change
only a file's permissions and return. The message should not change. Compose text
while you switch away and back. Then edit, change the file outside and Save. After
you cancel the comparison, restoring the file should not clear the message until
Save succeeds. Put a file on a drive that stops responding and return to the
window. Typing, switching tabs and saving a file elsewhere should still work.

Change only the permissions of an open, unedited file and Save. The comparison
should say that both versions have the same text. Cancel, then check that one
warning stays visible while you type, open Files, fill the window with it, switch
tabs and back, and enter full screen. Save As with a new name should clear it.

Open a read-only file, a symbolic link and a file with a second hard link. Each
should offer Edit a copy, and File details should say why under Writing. Edit the
copy and check that the original keeps its bytes. Save As over a file that is
not UTF-8 text should leave it alone and ask for another name. So should Save As
over a symbolic link, with a message about the link and not about open tabs.

At 430 × 390 px, choose **File**, then **File details**, for a note and for a
read-only file with a long path. Press Page Down, Page Up, End and Home. The text
should scroll, and Back should keep its focus ring after each key. Enter should
then return to the **File details** row without another Tab. Repeat with Space,
and after opening the details with the pointer. In a File menu too tall for its
window, Page Down should still move focus off the rows, so that Enter does nothing
until Tab.

Where the file picker leaves the window usable, choose Save As, type in the note
behind it, then choose a name. Nothing should be written, a message should ask you
to check the destination, and focus should stay in the note. Repeat with Open…,
while composing text, and with Cancel, which should show no message.

Pass a path or use + → Open… to edit an eligible UTF-8 note up to 128 KiB.
Open a second note, switch back with Ctrl+Tab, and check that Undo still works.
Reopen the first file to check it activates its existing tab. Close with
Ctrl+W or ⌘W.

Open a Markdown note with headings at several levels and choose More →
**Document overview**. Repeat from All actions. Scroll the note and select some
text first, then close the list with Escape and by pressing outside. The scroll
position, selection and focus should stay as they were. Choose a heading with
Enter, Space and the pointer. The heading should come into view, typing should
start there, and one Undo should reverse only your last edit. Hold Enter on
**Document overview** in More, and then on a heading. Each press should act once
and type nothing. Repeat with a changed file or a refused edit and check that
its message remains. Compose text with an input method, then open the list.
Composed text should appear once if the press finished it, and never in the
list. Try an empty note, one without headings and one with 1,001 headings. In
the long list, use Up, Down, Home, End, Tab and Shift+Tab, then scroll the
focused row away and press Down. Resize the window to 430 × 390 px with a row
focused. The row and **All actions** should stay visible. With a screen reader,
check that the status, each heading's level and its position are read.
Cover the note with Files, as a sheet in a narrow window and as the full sidebar
in a wide one. Open the list and close it with Escape. Files should stay. Open it
again and choose a heading. The note should show at that heading and take typing.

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
and light, dark and high contrast. Dock Files at a custom width with a search
before closing the last tab. Both should return with the next note.

For the Files sidebar, compose text with an input method and press Files with
the pointer while the window is wide enough to dock. Focus stays in the note and
the text is entered once. On some systems the press finishes the composition. If
it changed the note, one Undo then reverses it. Replacing text with the same
text adds no Undo step. If the composition continues, finish it afterwards and
check the same. In a narrow window, opening the sheet moves focus to the search
and cancels a composition the press did not finish. No composed text should
reach the search. Compose in the search too, then press a folder. A row that
moves when the text is entered must not open a different folder. Search, scroll,
then close and reopen Files. The text and place should survive. Drag the window
across 735 px with focus in the search, in the tree and in the note. Use Tab and
Shift+Tab to move between the sidebar and the note. Over a sheet they should go
round Files and the header and never stop in the note. Focus the last visible
row and shorten the window. The whole row should stay visible, and scrolling
away from it afterwards should hold. Resize the window with the sheet open, then
close it and check that the text, caret and clicks still line up. Close the
sheet with Escape from the tree and from a header button, and by pressing the
note beside it. Focus should return to **Files**, and widening the window should
not bring Files back. Start a slow Open and type in the search while it
finishes. Change the file on disk and let a save fail with the sheet open. Undo
afterwards to check that the note itself never changed.

Compose in the note, then press the sidebar's edge and drag it. The press can
finish the composition here too. The text should appear once, focus should stay
in the note, and Escape during the drag should leave the text alone. If the
composition continues, its candidate window should follow the text. Go down to
210 px and check that the search and sort button stay on one row and the tree
does not jump. Double-click the edge and check that it returns to 274 px from
the left of the window. Repeat the drag and double click in the sheet at 430 ×
390 px. Neither should close it, and Escape during a drag should only end the
drag. Press Escape, right-click, switch apps or release outside the window
during a drag. Later moves should do nothing. Choose 420 px, narrow the window
to 735 px, then click the edge without moving it. Widen the window and check
that 420 px returns. Narrow it again and press Right on the edge. It should stay
at 330 px, then show 342 px in a wider window. With the edge at 330 px, check
that the header, history and status fit in the note without touching.

Open **Open tabs**, **Recent** and **Unsaved tabs** from **All actions**, and
from the arrow beside **+** or from **+** where they are offered. Recent joins
**+** after a fourth file. Each list should stay under the button whose menu led
to it, start with an empty filter and show its own message when it has no rows.
Its search should look like the one in Files, with a magnifier and a thin edge
while it has focus. Press the magnifier with a row focused, then type. Compose in
it and check that the arrow keys, Enter and Escape stay with the input method.
Escape should close it in one press, even with text in the filter, and return
focus to that button. Hold Enter on a Recent match, open another menu, then
release. Nothing should open. Point at long and duplicate names in all three
lists. The tooltip should show the full name and path, and disappear when the
tab closes. Then use the arrow keys in each list, with the pointer resting on
another row. Only the focused row's hint should appear, after about half a
second, and it should stay on screen near the window's edges. Move on quickly,
scroll, switch apps, open another menu and close the tab with its shortcut. No
old hint should stay or return, and focus should move only where the key sent
it. At 430 × 390 px, repeat with a file inside four folders with 200-character
names, on the first, middle and last visible rows. The hint should stay in the
window and off the focused row. Page Down and Page Up should reach the whole
path without moving focus or the list. Try this at 125% scale too, near the end
of a list of 200 tabs. Switch between 100% and 125% with that row focused at the
top and the bottom. It should stay in view, and scrolling away from it
afterwards should hold. Point at the same rows and at the tab. The tooltip
should fit and show both ends of the path. With either hint open, switch to
another app. It should disappear. With a screen reader, check that each row
reads its full path once, after its name.

Open two long files with the same name from different folders. At 430 × 390 px
and wider, each tab should show where its folder differs and the end of its file
name, without a gap between them. A screen
reader should read the whole name and folder. Repeat at 125% scale, where a title
that fits should not be shortened. Repeat with two folders that share a
name inside different ones. The outer folder should tell the tabs apart.

Open an empty folder and one you have no permission to read. Each should explain
itself below its name without moving focus or the list, also in high contrast and
in a narrow sheet. A screen reader should read the same words after the name.

Browse a folder with more entries than fit and scroll from end to end. The bar
should show while the pointer is over the tree and follow without moving rows or
covering a focused row. A short rest after scrolling should settle the tree on a
whole row, also at 125% scale. Pressing the bar should not resize the sidebar or
show the resize cursor. Point at the edge and Tab to it, and check that its line
leaves the bar visible. Check the sidebar in light, dark and high contrast.

Before a folder is chosen, press **Browse folders…** in Files. Cancel the picker,
then choose a folder. Cancelling should change nothing. Choose **Browse folders…**
from **Sort and browse**. It should list that folder, marked, above a line and
**Open folder…**. Choose **Open folder…** and pick a second folder. The first should
stay until the second is ready. **Previous location** and the folder's name should
then appear above the search. Press the name. The same list should open below it.
Escape should return to the name, or to **Sort and browse** when the list opened
from there. Cancel the picker from both. Nothing should change, and focus should
return to the same button. Repeat all of this from the keyboard. After choosing,
focus should be in the tree. Compare the rows with the system's file manager,
including hidden, duplicate-looking and very long names. Pressing a file, link or
unavailable item should not open it or change a tab.

From the search press Down to enter the tree. Up, Down, Home and End should move
by row, Right and Left should open, enter, leave and close folders, and holding
Enter or Space should act once. Press Shift+F10 on a folder, choose **Browse
folder**, then go back with **Previous location**. The earlier place and open
folders should return. Repeat with the pointer from a row's options. Escape
should close the menu and return to the tree. In the search it should clear the
text and stay, also when the field is already empty. From the tree or a button
it should close Files, focus **Files** and keep the search text, in a dock too.
With focus in the note beside a dock, it should leave Files open. Compose a name
in the search and check that Escape, Enter and the arrow keys stay with the
input method. Search for a name in an open folder and in one that has never been
opened. Only loaded names should match.

Use **Browse folder** on a folder inside the picked one and search for a name. The
list from **Browse folders…** should now have both folders, with only the inner one
marked. Choosing that one should close the list and keep the search. Choosing the
picked folder should clear the search and focus the tree, and **Previous location**
should return to the inner folder. Browse nine folders, each inside the last, and
go back eight times. **Previous location** should go, but the folder's name should
stay, and its list should still lead to the picked folder. Rename the picked folder
in the system's file manager and choose it from the list. Files should say that it
was not found. With another folder in its place, Files should say that it changed.

From a folder inside the picked one, pick a slow folder, such as one on a network
drive, and open the list before it is ready. The list should close when the new
folder appears, with focus on the button it opened from. Go back and repeat, but
choose the picked folder from the list. The slow one should not appear later.

In a folder with at least 40 files, search for the last one, press Down, then
choose **Clear search**. That should focus the search and show the top. Press Down.
Focus should return to that file, in view at the end of the tree. Scroll away with
the pointer. The tree should stay where you left it. Then open a folder inside
another, close the outer one and search for a file in the inner one. Press Down
until you reach the file and clear the search again. Down should now lead to the
outer folder, in view and still closed.

Open **Sort and browse**, the list from **Browse folders…**, then a folder's
options. In each, try Ctrl+Tab, Ctrl+Shift+Tab, and the shortcuts for New, Open,
Save and Close tab. Hold them too. The menu should stay open, with the same tab and
text behind it. Tab, Shift+Tab, Up, Down, Home and End should stay in the menu.
Escape should return to the button, or to the folder in the tree. A press outside
should only close the menu, and resizing the window should close it as well. Close
it and check that Ctrl+Tab switches tabs again.

Name one folder with several long words, one with 200 letters and no space, and one
with Japanese and emoji. Open the options of each at 100%, 125%, 150% and 200%
scale. The whole name should wrap above **Browse folder** without a cut or an extra
line, and the space below it should match that of a short name. Do this on the last
visible row too, where the menu should move up and stay in the window. At 430 × 390
px, use a name too long for the window, such as 84 right-to-left override marks
(U+202E) followed by END. **Browse folder** should stay in view with its focus ring,
and the name should scroll with the pointer. Before scrolling and after each page
key no line should be cut, at any of those scales. Page Down should reach END,
repeating a line from the page before, and Page Up should return to the start. Open
the menu with the pointer and press either key, also at an end. The focus ring
should appear. The focus should not move, and nothing behind the menu should scroll.
Up, Down, Tab, Home and End should still act on the item. Scroll down, press Escape
and open the menu again. It should show the start of the name. Enter should still
browse the folder, also after paging. In a menu whose caption fits, the page keys
should do nothing. A screen reader should be able to read the full name.

Pick a folder with a long name, browse one with a long name inside it and open
**Browse folders…** from both buttons at the same scales. Names should wrap inside
their own rows without a cut line. At 430 × 390 px the list should stay in the
window. Up, Down, Home and End should bring the focused row into view, and End
should reach **Open folder…**. Repeat with a right-to-left name and with two folders
of the same name. Pointing at a row should show its full path. A screen reader
should read the name, the path and which row is chosen, and report each button as
expanded only while its list is open.

Name a folder with several long Hebrew words, such as ראשון שני שלישי רביעי חמישי
שישי שביעי שמיני תשיעי אחרון, and put another long Hebrew name inside it. Browse the
inner one and open **Browse folders…** from both buttons in windows 430, 740 and
1080 px wide. Open the options of each folder too. ראשון should be on the first line
and אחרון on the last, with each line read from right to left. Repeat with one long
Hebrew word, with vowel points and with Arabic. Then mix Hebrew, English, numbers
and brackets, starting once with each language. The lines should follow the name's
order, and a number should stay beside the same words as in a single line. A screen
reader should read each name once and in one piece.

Name a folder مرحبا بكم 2026-12-22 نهاية and compare it in its options, where it fits
on one line, with a longer name in **Browse folders…** where the line breaks just
before the date. The date should run the same way in both. Repeat with 50% and #7,
then with Hebrew and English words instead of Arabic, which keep the date in order.
Try brackets that open on one line and close on the next. The second line of
Report notes and transcripts survey (مرحبا) 2026 final should read 2026 final. In
שלום followed by five dates joined with hyphens, no line should start or end with a
hyphen. No line should show a box
or extra space where its direction changes.

Give both folders names of 235 to 240 letters and make the window 400 px high. Open
**Browse folders…** and press End. **Open folder…** should show whole, with the same
5 px below it as in a menu that fits, from both buttons in windows 430, 740 and
1080 px wide and in the full sidebar. Home should return to the title and the space
above it. Up and Down should bring each row into view, and Escape should return the
focus to the button. Enter on **Open folder…** should open the system's picker.

Dock Files at 420 px, open a few folders, search, scroll and focus a row. Choose
**Full sidebar** from **Sort and browse**. It should come second, between
**Browse folders…** and the line above **Sort by**, with corners that point
outwards. The panel should reach 14 px from each side and the bottom, stay below
the header, and keep its rows, search and place. Focus should be on **Sort and
browse**. The note behind it should not move, and neither typing nor a screen
reader should reach it. Tab and Shift+Tab should go round Files and the header
without stopping at an edge or in the note, and no resize cursor should appear.
Its menu should now offer **Restore sidebar**, with corners that point inwards.
Drag the window across 735 px and back while it is full. It should stay full and
keep its place. Restore it on each side. The dock should return at 420 px where
that fits, and otherwise the sheet.

Go full in a wide window and press the margin beside the panel. Files should stay
full. Press Escape in the tree. Files should close, focus its button and open at
its usual width again. Go full once more, focus a header button and press Escape.
Nothing should close. In a narrow window, that key and a press on the margin should
both close Files, also when it is full. Go full from a dock, narrow the window,
press Escape in the tree and widen the window. Files should stay closed.

Cover the note in both widths, with the full sidebar and with a sheet. Press another
tab once, then repeat with the current tab, Ctrl+Tab and a new note. The note should
show beside the usual dock, or alone in a narrow window. Widening that window should
not bring Files back. Press between two header buttons. Nothing should happen. Drag a
tab to another place, once ending with Escape. Files should stay. With more tabs than
fit, focus the last visible one while another is current and press Alt+Right. Focus
should move to the arrow that lists every tab. Focus **File**, then **+**, and narrow
the window until each folds away. Focus should move to **More**. Open **+**, **File**
and **More**, then press Escape. The menu should open over Files and return to its
button. Choose Undo from **More**. The note should show.

On Windows with a 138 px caption overlay, open several tabs and edit a CSV
with a long name. Focus **View Source** and narrow the window to 430 logical
pixels. Check that the active tab keeps its title, unsaved mark and close
button, and that **View Source**, the paintbrush and **More** remain visible.
Drag on each side of the tab strip. Use **More** to switch to Source and back.

Edit a note that has a file, cover it and press Ctrl+S or ⌘S. The file should be
saved with Files still open, and focus should not move. Repeat with **Save** in the
**File** menu, where focus should go to the search. Let a slow save fail. The message
should be readable inside the full sidebar, below the tree. Save again with the file
changed on disk. The comparison should take the full sidebar or sheet away. Save As,
**Open…** and the first save of a new note should do the same when their picker opens.
Repeat all of this at 430 × 390 px, in light, dark and high contrast, at 125% scale,
in full screen and with a screen reader.

Remove a folder, take away its permissions and disconnect its drive, then open
it or reopen Files. The row or tree should give a reason and never look empty.
Point at the failed row to read it. Restore access, then close and open the
folder. Its entries should return. Do the same to the browsed folder and reopen
Files. Its earlier rows should stay, with the reason in a message by the note.
The message can disappear while the folder is read again. Pick a folder that
cannot be opened. The current one should stay, and the message should clear on
the next attempt. Let both fail together and check that both messages show, in a
dock and in a sheet at 430 × 390 px. On a slow drive, typing in the note should
stay smooth while a large folder loads. Close Files, choose another folder or
close the window during the load. No old rows should return. The note must not
become modified. With a screen reader, check that each row reads its name,
level, place and whether it is open, and that match counts are announced.

Tab to the edge and try Left, Right, Home, End and Enter, also with a screen
reader. Narrow the window below 735 px from there. Focus should stay on the
edge, and Tab should go on to the header. At 430 × 390 px, a failed save should
stay readable beside a sheet of the original width. Widen the sheet and check
that the message moves inside it, below the tree, without covering the search.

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
containing raw bytes show a byte offset on each row. Check that quoted text
and hexadecimal bytes appear in file order as you scroll sideways. Try an
empty file and a missing path to compare their messages. Check that a
single-page raw file has no next or previous page.

Change the inspected file externally. Opening the same path should
activate the existing tab. Close that read-only tab, then open the path
again to verify that Pell reads the new contents.
The reader keeps the original handle and checks length and modification time
between reads. These checks cannot detect every concurrent edit.

## Check desktop Find

Use disposable documents in a normal desktop window. Follow the
[Find trail](docs/trails.md#current-document-find) for focused tests.
Run each native check in a graphical session. Require exit 0 and a
`PASS` line naming the check. The grid check follows an accepted cell edit.
The Source check types through the registered input handlers, steps through
matches in both directions and replaces the selection after Escape.

```sh
cargo run --locked -p pell-ui --features native-checks --example native-checks -- find_grid_input
cargo run --locked -p pell-ui --features native-checks --example native-checks -- find_source_input
```

- Open **More** → **Find**, then **All actions** → **Find**. Try ⌘F on
  macOS or Ctrl+F elsewhere. Type `a` then `ab` in a note containing
  `ab ab`. Check the first hit stays selected. Test Enter and Shift+Enter,
  ⌘G and Shift+⌘G on macOS, F3 and Shift+F3 elsewhere, including wrap
  from the document. Escape in the field and Close should restore focus.
  Check a miss, an empty query, tab return, Undo and closing the last tab.
- With an input method, compose in Source, a cell and the query. Check
  that Find leaves marked text alone. Try Tab and Shift+Tab in the marked
  query, then Enter and Escape. Check focus and the final committed text.
  Delay a paste across a sheet and check that the count follows the field
  without a jump.
- On X11, press Ctrl+F while a file is opening. Release all keys before
  choosing **Continue**. Check that Find stays closed until you press
  Ctrl+F again. The native regression seeds the held key directly to test
  repeat suppression. It skips the file launch and **Continue** prompt.
- With VoiceOver and a screen reader on Windows or Linux, check the query
  name and activate Previous, Next and Close. Listen for one polite count
  change and no repeat on repaint. Press Previous, move to Document details
  and release. Neither action should run.
- In an editable CSV and a held read-only table, check decoded quotes,
  sorting, filtered counts, a pinned heading and the first visible cell.
  Narrow the window until the count wraps. Check the entire row clears the
  hit in both views, including a long line at high zoom. Try paged text
  and raw bytes and check the shortcut explains why Find is absent.
- Hold an insertion control, step to the same cell and release. Repeat
  with a pending paste. Check bytes, history and selection. Request Find
  during a changed cell edit, then try a refusal and a queued Save. Verify
  Save takes priority and a refused draft keeps its text. Change focus
  before delivery and check the reply leaves it there. Record platform,
  input method, assistive technology and observed outcomes separately.

## Check window translucency

On macOS put a high-contrast pattern behind the desktop window. Compare light
and dark appearances. The background should look softly tinted, with no sharp
detail from the pattern. macOS determines the blur strength. Scroll text
behind the traffic lights. It should fade as it gets close, with no edge or
rectangle, also in an inactive window. Repeat with a Hebrew or Arabic line and
one that mixes directions. Check for
one continuous tint behind the window buttons, including over a bright
backdrop. Scroll a selection and a read-only listing past that corner. Try
the native buttons and drag the
window. In gallery Note, scroll a task behind the buttons and check that
clicking between them cannot toggle it. In the
`--workspace` gallery at 430 × 390, choose Large and scroll about 75 points.
Check that no text appears behind the traffic lights. In the
editable text view, scroll a selection, ordinary text and emoji under the
header, history and status. Look for soft color moving with the ink and sharp
controls above it. Check blank paper, the typing hint, marked text and caret.
Switch tabs and resize with Files docked. Check for stale color or an offset.
A long line or many distinct glyphs can trigger an opaque fallback.
Open Files as a sheet over text, then let it fill a window of about
1920 × 1080. Look for soft color behind sharp names, and open Sort to check
that the face does not change. Open **+**, the tab list, **More**, File, the
document status and a folder's options over scrolled text. The islands and Files
must look the same before, during and after each menu. Compare the shadow at
the edges and corners of islands, Files and menus. Dock Files over a bright and a dark backdrop.
Check for a faint tint, an even face and a shadow only outside its edge.
With Files docked, type a line longer than the window and scroll it sideways.
Sharp text should show in the margin around Files and soft shapes behind it,
also while you resize it. A press in that margin should do nothing, and
scrolling there should move the text. Press Home and End and compose with an
input method. The caret and candidates should stay beside Files. In
Accessibility Inspector, the text's frame should start at the edge of Files. Open **+** and
check that no sharp text shows through Files. Repeat with a read-only listing.
Open a close decision on an edited note. Check the dimmed document, opaque
dialog and text alignment, then cancel and keep typing.

With the window idle and inactive, toggle Reduce transparency and Increase
contrast in Accessibility → Display. Allow a second or two per change.
Either setting should make the background opaque. Clear both to restore
blur. With Reduce transparency already on, Increase contrast should still add
solid outlines to the header, Files, menus and fields, and clearing it should
remove them. Check both appearances, and that a focused control still stands out.
Repeat in the `--workspace` and `--review` galleries. Repeat across displays with different scales and in full screen.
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
| `--table` | Read a small table or add `--large` for a scrolling sample. Add `--header` to replace column numbers with the first record, `--pin` to pin the first column, or `--compact` for shorter rows. |
| `--workspace` | Explore synthetic documents, library and search states. |

Resize `--table` to check that the small table stays centered while it fits.
Run `cargo run --locked -p pell-gallery -- --table --large --header --pin`.
In Notes, compare the multiline marker in batch 0003, blank field in 0004 and
dotted missing field in 0005. Inspect the full multiline value in the
accessibility tree. Scroll sideways and check that the moving cells and rules
fade at the pinned edge while the first column stays clear. Use the wheel and
Shift-wheel to scroll without moving the selection. Wheel events over native
window buttons should leave the table in place.

Click a cell, including one in the fixed header. Check that the selected
text changes colour without shifting. The row shade should be faint.
Drag across several cells. Add a second region with Command or Ctrl and
check the rounded inside corners. Extend with Shift+Page Down until the
active cell leaves the screen. Type and check that only that cell changes.
Undo and try again with an input method.

Right-click inside and outside a range, then on a heading and a row number.
Check that commands match the target. Right-click the last row of a
multi-row selection and verify that Delete names that row. Cancel the
confirmation. Cut a small rectangle, paste it back and undo twice.
Check that an oversized paste leaves every cell unchanged.

Sort on a heading and edit a value out of order. Check that the rows
stay put, the arrow dims and the next press reapplies the same direction.
Restore file order from the corner with row numbers hidden.
Without `--header`, check the row and column numbers.
Move with the arrows or Page Up and Page Down. Home and End select the first
and last cells in the row. Hold Command or Control with an arrow to jump to
an edge, or with Home or End to reach the first or last cell in the table.
Check that moving back toward the pinned column reveals the selected cell
clear of the fade when space allows.

Try both `--table` and `--table --large` in light and dark. Resize through
760, 759, 631, 630 and 430 points. Check that the tools stay centered
and keep their size. Status should drop details and then disappear when
space runs out. Check focus hints and panels against their buttons at each
width, and pointer hints near the pointer.
Tab from the grid through the enabled tools. Open a panel with Space,
use arrows to change a choice and press Escape to return to its button.
Click outside to dismiss. Scrolling over a panel should leave the grid still.
Save and Save As stay unavailable.

Hover over batch 0002 and scroll without moving the pointer. The grip should
follow the row under the pointer and darken in the number gutter. Drag from
either edge of that gutter down past 0003 and back. Check that the lifted
record shows its prospective number and stays aligned with pinned cells.
Drop below 0003 and undo once. Drag up, reverse direction and hold near the
bottom until the original row scrolls away. Check the first and last slots
and repeat with compact spacing and reduced motion. Scrolling should still
work when transitions are off.

Release over the original slot, outside the window, or after Escape, resize
or switching windows. Each should leave Undo and the order unchanged.
Try Alt+Down while holding a row and two quick Alt+Down presses after release.
Check that a pending move cannot be replaced. Sort or filter the sample and
check that clicking the number selects the row without a warning. A drag
should explain how to restore file order and leave the document unchanged. Repeat in the fitted
three-column sample with and without a header.

With the grid focused, select batch 0002 and press Alt+Down. Check that 0002
moves below 0003 and stays selected in the same column. Press Alt+Up to
move it back. Try Undo and Redo on the toolbar and with Command+Z and
Shift+Command+Z on macOS or Ctrl+Z and Ctrl+Y elsewhere. Check that each
step changes one move and keeps the header, spacing and pins. Try moving
the fixed header, moving the first body row up and moving the last row down.
All three should leave the order and history unchanged. The samples have
no backing file. Relaunch to restore the original order.

Toggle the header and compact spacing. Pin columns, narrow the window and
widen it again to restore the requested count. In the small sample, sort by
Count and filter Pot by Clay. Return focus to the grid and check that
Alt+Down leaves the order unchanged while sorted or filtered. Check that
the fitted columns stay in place.
Turn off the header and enter a value that matches nothing. Clear the filter
and check that the selection returns in the same column. Try composing text
in the field and verify that its arrow keys leave the grid alone.

The Controls page ends with the Markdown icons at every size, at three weights and
on four backgrounds. They are only there to look at.

For an icon change, view each changed icon and weight over light, dark, accent
and mixed backgrounds, including a selected row and text behind a translucent
surface. The background should show through every gap, with no patch or halo.
Check 100, 125, 150 and 200% scale where you can. Then run
`cargo test --locked -p pell-ui --lib icon`. If an approved shape, tool or file
type changed, run it once with `PELL_WRITE_ICONS=1` and commit
[the shared file](tools/icons/icons.json) with the change.

For a native change, record the OS, scale, input method, expected behavior
and what you actually observed. Distinguish keyboard tests, accessibility
tree inspection and screen reader speech.

### Check the gallery workspace

Run `cargo run --locked -p pell-gallery -- --workspace` and choose
**Many documents**. Use only its built-in files. Repeat placement checks at
430 × 390 px and in a wide window. At 100% scale, cross 735 px in both
directions to check the sheet and dock. Record native results separately
from the focused checks in the [gallery trail](docs/trails.md#gallery-and-workspace).

- Switch between **Coastal survey** and **Winter journal**, including from
  **More** when the space button is hidden. Pin a tab, switch away and back,
  and check that each space restores its own active tab and shares the pin.
  In Files, filter for a name inside a closed folder and check that its
  parents remain visible. In Winter journal, cancel **Reconnect…** on the
  missing Storm log, then repeat and choose a sample. Check that the
  reference opens that sample. The offline Field archive should stay listed.
- In Coastal survey, open **Git**, stage one file and check that a blank
  message keeps **Commit** unavailable. Try **Stage all** and **Unstage all**,
  then stage a file and commit with a message. Check the outgoing count
  and remaining changes. Switch to Winter journal and check the non-repository
  state. The repository and all changes are simulated.
- In **Sample commands**, choose **Recovery** and restore the same draft twice.
  Check that both copies are unsaved and their names distinguish them.
  Simulate an edit to one, switch away and back, and Undo. Confirm discard
  of the original draft and check that the copies still open.
- Filter Files, scroll its tree and choose **Full sidebar**. Open **Find**,
  type `tide`, choose **All results**, then close Find without choosing a
  match. Full sidebar, its filter and its scroll position should return.
  Repeat with Files at its usual width. Now choose a result from another file.
  Its tab should show the match and keep the query. Results should stay docked
  in a wide window and hide in a narrow one until requested again. After
  closing Find, the match should stay visible. Repeat without picking a
  match but use **Simulate Harbor edit** with Harbor notes active and Find
  open. Closing Find should leave the edit visible too.
- At 430 px wide, open Find, type `tide` and choose **All results**. With
  the results sheet open, cycle focus with Tab and Shift+Tab. Check that
  the covered **Reading** area is skipped and unavailable in a screen
  reader or accessibility inspector. **Many documents** and
  **Sample commands** should remain visible below the sheet without
  overlap. Verify that both can take focus and be activated. Reopen
  **All results** between activations if needed.
- In a short window, open the seabird survey and check **Document overview**
  from **More**. At 100% scale, open it with Files docked at 735 px, then
  shrink to 734 px while a heading has focus. Immediately press Enter on
  that heading. Check that **Reading** takes focus and the chosen heading
  is visible. Repeat the resize separately, then Tab and Shift+Tab through
  Overview and try pressing covered controls in Files and the document.
  They should receive neither focus nor activation. Dismiss the Overview
  and check that Files stays open. Find `north point`
  and check that marked ruler strokes name their matches. Tab to the ruler,
  browse with Up, Down, Home and End, then jump with Enter. Focus should
  move to Reading. Tab back to the ruler, move to a marked heading and
  press Shift+Enter to open its section matches. Repeat with click and
  Shift-click. Escape should
  return from the match list to the ruler. Check focus and spoken labels,
  then switch to a file without headings and check that the ruler goes away.
- In **Large**, start Find and cancel while the progress count is still
  moving. Check that available matches remain and that **Restart search**
  restarts the scan.

## Check desktop CSV files

After integrating the desktop changes, open a disposable copy of the
[CSV fixture](formats/adapters/csv/fixtures/sample.csv) named `rows.CSV`.
Keep the original for byte comparisons. Repeat with enough rows to scroll,
including a quoted multiline field, a UTF-8 BOM and mixed line endings.

1. Check **CSV table** in File details and numbered columns with the first
   record visible as data. Click the cell containing Orø,DK. Choose View
   Source from the header and check that the selection includes both quotes.
   Put the caret in 0042 and use More → View Table. Check the selected cell,
   leading zeros, clean tab and unchanged Undo history.
2. Move with arrows and Page Down, scroll with the wheel and Tab to the
   tools. Open a panel with Space and return with Escape. Try the same tools
   with the pointer and through All actions. Sort and filter, verify that row
   moves are unavailable and clear both. Check focus, tool names, selection
   and the full multiline value in the accessibility tree and with a screen
   reader. Record OS, scale, keyboard, pointer and speech results separately.
3. Drag a row number and cancel with Escape. Then drop it in another slot.
   Undo once in Source and redo in Table. Try Alt+Up and Alt+Down. Edit text
   in Source and undo in Table. Compare bytes before saving, then use Save
   and check that only the intended record order changed. Try Save As to
   a fresh path and verify both files. Move again, close the tab, cancel the
   unsaved prompt, then close without saving and verify the last saved bytes.
4. Switch to a text tab while a sort or rebuild is pending. Late results
   must leave its focus, content and history alone. Return to the table and
   check the current rows and tools. Close and reopen during another request
   to check that an old result cannot replace the new table.
5. Open a read-only copy and a read-only TSV with two tab-separated columns
   and several consistent rows. Expect Table in both. Check navigation without
   row moves, Save or a Source switch. Try a one-column CSV, a comma-separated
   file named `.tsv` with no tabs and the fixture renamed to TXT. Expect Source.
   Check paged inspection above 131,072 bytes
   and raw byte inspection for invalid UTF-8 named `.csv`. Compare each file
   with its original after closing.

### Check table styles

Use a disposable local account or the [temporary home](#check-desktop-workflows)
on macOS. The private library is separate from Settings. Its directory is
`Library/Application Support/Pell Styles` under the Mac home, `Pell Styles`
under `LOCALAPPDATA` on Windows or `.pell-styles` under the Linux home.

1. Give CSV and TSV different defaults. Check a semicolon CSV, then set a
   file override. Restart and verify precedence, unchanged bytes and a clean
   tab. Use **Save As** to a new TSV name. Check the TSV default even though
   the current grid keeps the original separator. Repeat from CSV to TXT
   and an unknown extension. Switch away and back. Expect Plain and no
   paintbrush. Cancel a separate Save As and check the original appearance.
2. Pick Grid, Heat map and Plain rapidly. Check that old borders disappear,
   text and hit targets follow the latest choice and the final style survives
   reopening. Repeat with reduced motion. Check the last row while scrolling
   beside the panel, then use **Done** and verify keyboard focus.
3. For a conflict, load the same disposable library in two processes.
   Pick a style and pause only the first process’s worker at `Book::apply`.
   Queue another pick, request window close and change the library in the
   second process before resuming the worker. Check rollback, an open window
   and **Reload styles** in the panel. Reload, then repeat with **Done**
   and switch tabs before requesting close. Expect one spoken notice naming
   the original file and no focus change. Reopen its styles to load the
   other process’s choice without a second alert. Repeat without a conflict
   and verify close waits for the final pick.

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
