# Using Pell

[Run the desktop app](../README.md#try-it-from-source) or start with an
existing file. The gallery is a separate app for trying controls with sample
data. Its examples do not describe what is stored on your computer.

Choose **More** (… at the top right) → **Settings**, even with no tabs.
You can also press `⌘,` on macOS or `Ctrl+,` on Windows and Linux. Search for
a setting, choose a value or confirm **Reset all** to reset the settings
available on this system. Escape steps back through open choices and closes
Settings. In a narrow window, use the page menu above the settings. On
small touch screens, choices open in a sheet at the bottom. Use the close
button to dismiss Settings. With a mouse, you can also press and release
on the dimmed area outside the panel. If a list is open, the first click
outside it closes just the list.

Each change takes effect after Pell saves it. If another writer has changed
the file or is still saving, choose **Reload** and make the change again.
If a reload fails, Pell keeps your last working settings. Pell shows known
values from a protected file and leaves it untouched. After repairing the
file, choose **Reload** to read it again.

If you dismiss Settings while a change is saving, closing the window waits
for that save. Reopening Settings cancels the pending close. If the save
fails, the window stays open. Open Settings to review the error and reload.

Transparency is available only on macOS. Resetting on other systems preserves
that choice.

At startup, Pell reads your saved theme, contrast, transparency, line spacing
and folder grouping in the background. Until the settings arrive, or if they
cannot be read, Pell uses its defaults. Line spacing scales with zoom in the
editable text view. Neither changes the file.

By default, the macOS window shows a faint tint of what’s behind it. The same
tint continues behind the window buttons. Text scrolling behind them fades as it
gets close, so the buttons stay easy to see. macOS controls the blur strength.
Turn on **Reduce transparency** or **Increase contrast** in Accessibility →
Display to make the window opaque. **Increase contrast** also draws solid
outlines around fields, filled buttons, menus and floating surfaces. Allow about a
second for a change to appear. Pell does not follow the contrast settings of
Windows or Linux yet.
In the editable text view, text and selections scrolling behind the tabs,
history buttons and status can show as soft, blurred shapes. The labels stay
sharp. Files does the same when it covers the text as a sheet or fills the
window. Beside the text it shows a little of the window's own blur, until you
scroll a long line sideways. The text then passes behind Files and out at the
window's edge. Typing or moving the cursor
brings it back beside Files. They keep this look while a
menu is open. The menu itself is solid. Everything that floats has the same small
shadow. These surfaces can switch to opaque fills for complex text, very large
windows and notices.
Read-only inspection and dialogs keep opaque controls.
Windows, Linux and the gallery use opaque backgrounds.

## Write and navigate

Start Pell without a file to type in a blank note right away. You can pass
several paths on the command line. Pell opens them in order as tabs in one
window. On Windows and Linux another launch starts a separate process.
On macOS, files sent to the running app open in its window. Pell accepts
local file URLs only. A missing file leaves a message and the others still
open. Requests wait during Save or a close question and when eight reads
are busy. If a queue fills at 1,024 waiting paths, try smaller groups.

If your desktop lists Pell under **Open With**, choose it for local
`.txt`, `.csv` or `.tsv` files. Double-click follows your desktop's default.
The [local staging script](../CONTRIBUTING.md#stage-a-local-desktop-package)
does not set that default or add menu entries itself. The desktop may group
other plain text files with these types or launch each file separately.

When you start with a file, its name appears in the window title. The
window stays blank until the file arrives. Pell ignores typing and paste during that wait.
After a short delay, **Opening…** appears. Once **Cancel** appears, click it
or press Escape to stop opening the file. You can also use the New or Open
shortcut while you wait.

On Linux with X11, if you press a key while the file is opening, Pell waits
before showing the file. Release all keys, then choose **Continue**. You can
press Tab to reach **Cancel**, then Tab again to reach **Continue** and
Enter or Space to confirm. The New and Open shortcuts also let the file
open while you start a note or choose another file.

If you cancel or the file fails to open, focus moves to **Open…** beside
**New note**. Escape clears a failure message.

**Start writing…** marks the first line of any empty text. It is only a hint,
so it is never saved, counted or selected, and it disappears
with the first character, including one still being composed.
The note's name appears in a tab at the top of the window, even when it is the
only one. A dot marks unsaved edits, a save Pell could not confirm or an
[unavailable original](#save-and-check-for-changes). It can stay after
Undo and while you work in another tab. Use **+** after the tabs to create
another note or open a file. Choose **Files** at the left to
[browse a folder](#browse-a-folder) beside the note.
When tabs run out of room, the arrow beside **+** opens a list of every open
tab below it. It counts the hidden tabs if there is space
beside the title.
Each tab keeps its own place, selection and edit history. When two files share
a name, their tabs include the parent folder where available. Hover over a tab
with a shortened file name to see its full name and path. For an unsaved
draft, the hint says **No saved destination**.
Opening the same recognized file again activates its tab.

Closing the last tab leaves the window open with **New note** and **Open…**.
If the tab has a dot, Pell asks first. **Cancel** returns to the note.
Choose a button or use its shortcut to continue. A file that is still opening
or could not be opened shows a message there, and Escape clears a failure. The
middle of a long file name is left out.
Files is hidden until you have a note again. It then returns as you left it,
with the same width and search. Press Ctrl+W or ⌘W again to close the empty
window, even while a file is opening. That file is then not opened. Holding the
keys down after closing the last tab does not close the window. The window's
own close button still closes the whole window. Pell asks about each marked tab
before closing any of them. **Cancel** keeps all the tabs open and returns to
the tab you started from. Any saves you completed along the way still count.

Tabs with the same file name also show the folder. If the folders have the same
name too, the ones around them appear until the tabs differ. When there is too little room,
the folder is cut after the first letters that differ. If that is not enough, the
middle of the file name is left out, so its ending stays readable. Folders that
start alike can lose their middle instead.

Drag a tab onto another to put it in that place. The tabs between them move
along. Press Escape before letting go to leave the order alone. Switching to
another app or tab also cancels the move. From the keyboard, press Tab until a
tab in the header has focus, then hold Alt and press Left or Right. If the tab
moves out of view, focus continues on the arrow that lists every tab. Moving a
tab does not switch notes, and the order lasts until the window closes. Tabs
stay put while a menu or close decision is open.

Type beside the magnifier to filter that list. Every word must appear in the name or the
folder shown beside it. Files with the same name show enough of their path to
tell them apart, and matching drafts show their tab position. Press Enter to
choose the highlighted tab, or use the arrow keys to pick another. Escape
closes the list and returns to the button you used, or to the note if that
button is gone.

The **File** icon at the right shows the current name, folder and save state,
followed by Save, Save As, **File details** and Close tab. Details shows the full
path and [what Pell knows about the file](#check-file-details). A dot on the
icon matches the tab's dot unless an exclamation mark takes its place. That means
Pell [found the file changed or missing on
disk](#save-and-check-for-changes). On Windows, File is hidden in full
screen and when the system draws the title bar. Use **More** or **+** for Save,
Save As and File details there. Back from the details opens the rest of the File
menu.

**More**, the three dots at the far right, is always there. Choose **All
actions** to see everything the current note or file supports, including Undo,
**Document overview** and the lists of [tabs and recent
files](#find-a-tab-or-recent-file). Actions that cannot run now are left out.
For example, Save As and Close tab return once files finish opening. An open
menu updates as the window or its files change. When the window gets too narrow
for the active title, inactive tabs hide first. File then moves into More,
followed by **+**. More lists the commands of each hidden button, and keyboard
shortcuts keep working. The tab still shows its dot and a file that changed on
disk still shows its message.
Escape closes the menu and returns to More. Undo and Redo return to the text.

You can open another file while the first loads. Keep typing or switch
tabs and the incoming files will open in the background. Up to eight
files can load at once. Wait for them to finish before saving or closing a tab.
If you cancel a window close, Pell retries any pending requests to open the
file you launched Pell with or files sent by the system. They open in the
background in the order they arrived. If a file you chose in the file picker
or the **Files** sidebar was still loading, open it again.
You can also switch tabs during a regular save. The save stays with the
original tab.

| Task | Windows and Linux | macOS |
| --- | --- | --- |
| New note | Ctrl+N | ⌘N |
| Open | Ctrl+O | ⌘O |
| Save | Ctrl+S | ⌘S |
| Save As | Ctrl+Shift+S | ⇧⌘S |
| Undo / Redo | Ctrl+Z / Ctrl+Shift+Z | ⌘Z / ⇧⌘Z |
| Next / previous tab | Ctrl+Tab / Ctrl+Shift+Tab | Ctrl+Tab / Ctrl+Shift+Tab |
| Move the focused tab | Alt+Left / Alt+Right | ⌥← / ⌥→ |
| Close tab, or the empty window | Ctrl+W | ⌘W |

### Jump to a heading

Choose **More**, then **Document overview**. It is also in All actions. It
lists lines that start with one to six `#` signs, a space and a heading. For
example, type `## Packing list` at the start of a line, then choose that heading
to jump back. This works on plain text too. Deeper headings are indented, and
screen readers hear their level.

Use the arrow keys, Home and End to move through the list and Enter to jump.
Tab goes from the headings to **All actions**. Jumping moves only the cursor.
It adds no Undo step and leaves file messages alone. Escape or a press outside
closes the list and puts you back where you were. If Files covers the note,
jumping shows the note again and closing the list leaves Files as it was.

The list is made when you open it. The line at the top says when Pell is still
looking, or that there are no headings. It shows up to 1,000 headings and says
**First 1,000 headings** when there are more. Very long headings end in **…**.
If Pell is too busy to read the note, choose **Try again**. If the note changes
while the list is open, choosing a heading updates the list instead of jumping.

### Find a tab or recent file

Three lists open from the header. **All actions**, in More, links to each of them.

- **Open tabs** lists every tab in order and marks the one you are in. The
  arrow beside **+** opens it too.
- **Recent** remembers up to 20 files opened or saved in this window. **+** shows
  the latest three, and links to the list when there are more.
- **Unsaved tabs** lists every tab with a dot, including files that need a check
  before closing. It is also in **+**.

Neither **Recent** nor **Unsaved tabs** restores discarded work after the app
closes. If you see a prompt to discard changes, choose **Cancel** to return to
the draft.

Type to narrow a list. It matches names and the folder shown beside them, not
the text of your notes. Each visit starts with an empty filter. Enter opens the
highlighted row. In Recent, type something first or move to a row with the arrow
keys. Escape closes the list, even with text in the filter.

Point at a row to see its full name and path, or move to it with the arrow keys
and wait a moment. The next key, scrolling or moving the pointer hides it again.
If a path is too long for the space beside the row, press Page Down and Page Up
to read the rest. Its last line shows where you are. The pointer's version leaves
out the middle of such a path instead.
Screen readers get the full path as the row's description.

### Browse a folder

**Files** opens a sidebar beside the note when the window is at least 735
pixels wide at 100% scale. In a narrower window it opens as a sheet over the
note. Files starts closed in each new window. Choose it again to close it.

Choose **Browse folders…** and pick a folder to see what it contains. Cancel
leaves things as they were. The folder is forgotten when the window closes.
Files cannot create, rename, move or delete files.

Press a file to open it in a tab. If you already have it open, Pell returns to
that tab with your edits and Undo history intact. While the file loads, focus
stays in the list. If you move to another row or start searching, Pell opens
the file in a background tab only if it isn't already open. Your current tab
stays selected.
Otherwise the document takes focus and a sheet or full sidebar gives way.

A row shows a name. If another file takes that name before Pell opens it,
Pell reads the file there now. If the name disappears, Pell reports the
problem and refreshes the list. **An earlier version is open** means a
read-only tab still holds the previous file. Close that tab and try again.

Press a folder to open or close it. Entries are sorted by name, with folders and
files together by default. With **Folders first**, folders come before other
entries and each group stays in name order. A link is shown but never followed.
Other entries, such as devices, are marked as unavailable. Point at a shortened
name to read it in full. Pell refreshes open folders after **Save As** and when
you return to a window with Files visible and no folder read in progress.

Right-click a file or folder to open its menu beside the pointer. On macOS,
you can also Control-click. From the keyboard, focus a row and press Shift+F10.
**Copy path** copies the full path. **Copy relative path** starts inside the
folder you picked. **Reveal in Finder** on macOS and **Reveal in File Explorer**
on Windows select the item in the file manager. Reveal is unavailable on
Linux and for links on Windows.

Right-click the folder name above the search box for **Refresh** and
**Collapse all**.

- **Sort and browse**, beside the search, has **Browse folders…**. It lists the
  folder you picked and, when you are inside it, the one you are browsing, which
  is marked. Choose the picked folder to return to it, or **Open folder…** to pick
  another. The current one stays until the new one is ready. Before you have
  picked a folder, **Browse folders…** opens the picker directly.
- **Full sidebar**, in **Sort and browse**, widens Files across the window, over
  the note. **Restore sidebar** takes its place there and brings back the usual
  width.
- **Folder options**, the dots that appear when you point at a folder, has
  **Browse folder**, which shows only that folder. A long folder name wraps
  above it, and scrolls when the window is too short for all of it.
- **Previous location** appears once you have browsed another folder and goes
  back, up to eight times. The folder's name beside it opens the same list as
  **Browse folders…**. The name stays while you are inside the picked folder, even
  with nothing left to go back to.

**Search files** matches names in the folders you have opened in this location,
including ones you have closed again. It does not look inside files or in folders
that have not been read. Folders around a match stay open while you search.
Clearing the search brings back the folders as you left them.

An open folder with nothing in it says **Empty folder** below its name. If a
folder cannot be read, its row turns to the warning color and gives the reason
there instead, such as **Folder access denied**. Point at a closed one for the
reason. Close and open that folder to try again. A problem with the folder you are browsing appears in the list, or as a
message by the note when earlier rows are still shown. If a newly picked folder
cannot be opened, a message says why and the current one stays. **Folder changed ·
Choose it again** means another folder now has that place, so pick it again.
Some drives cannot be browsed.

Your search, place and open folders stay while Files is closed. A thin bar at the
right edge shows your place while the pointer is over a long list. It cannot be
dragged.

From the keyboard, Down moves from the search into the list. Enter in the
search field does not open a result.

| Key in the list | What it does |
| --- | --- |
| Up / Down | Move by one row |
| Home / End | Go to the first or last row |
| Right | Open a folder, then move into it |
| Left | Close a folder, or move to the one around it |
| Enter or Space | Open a file on key release, or open or close a folder |
| Shift+F10 | Show the folder's options |

An open menu in Files keeps the keyboard. The arrow keys and Tab move through
it, and Escape closes it. Page Up and Page Down scroll a folder name that is too
long for the window. Ctrl+Tab and the shortcuts for New, Open, Save and
Close tab do nothing until then.

Tab crosses the rows in one step, then continues to the rest of the window. While
Files covers the note, Tab moves between Files and the row of buttons at the top
and skips the note.

In the search, Escape clears the text and stays there, even when it is already
empty. Anywhere else in Files, Escape closes Files, goes to its button and keeps
the search for next time. In a narrow window Escape also closes Files from the
buttons at the top. While you type in a note beside the sidebar, it leaves Files
open.

Showing or closing the sidebar with the pointer keeps you typing in the note.
Opening the sheet moves you to its search instead.
If the window becomes too narrow while you are using the sidebar, it turns into
a sheet. Otherwise it folds away and comes back when there is room. A sheet that
you close stays closed when the window widens. So does one that a file picker or
a question about a file replaces. Messages about a changed file or failed save
stay visible beside the sheet, or inside it when it leaves too little room. A
file that finishes opening while you work in Files opens in the background.

The full sidebar covers the note but not the row of buttons above it. Your folders,
search, place and chosen width stay the same, and messages about files appear
inside it. It stays full when you resize the window. **Restore sidebar** then goes
back to a sidebar or a sheet, whichever fits. Its edge cannot be dragged.

A sheet and the full sidebar both leave the buttons at the top working:

- One press on a tab, even the current one, shows its note. In a wide window the
  sidebar goes back to its usual width. In a narrow one Files closes. A new note,
  a file from **Recent** and a command that changes the note do the same.
- The menus of **+**, **File** and **More** open over Files, and closing one leaves
  Files as it was.
- In a narrow window, a press on the uncovered part of the note closes Files. In a
  wide one, a press on the margin around the full sidebar does nothing.
- **Save** to a file that already has a place leaves Files open. A file picker, as
  in **Open…** and **Save As**, or a question about a file takes the full sidebar or
  sheet away.

Drag the right edge of the sidebar or sheet to choose where it ends, between 210
and 420 pixels from the left of the window. Double-click the edge to restore the
original width. A small window can show less than you chose. The rest returns
when there is room, and your choice lasts until the window closes. Moving the
edge in a small window makes a new choice, starting from the width you can see.
Press Escape while dragging to stop at the current width. Switching to another
app or resizing the window also stops it. Dragging keeps you typing in the note.

From the keyboard, press Tab past the list to reach the edge. Left and Right
change the width in steps, Home and End choose the narrowest and widest, and
Enter restores the original width.

## Decide whether a file can be edited

| What you see | What it means | What to do |
| --- | --- | --- |
| Editable note | Pell read the complete text and checked a matching writable version. | Edit normally and use Save. |
| Read-only with **Edit a copy** | The text fits, but direct editing of the original is unavailable. [File details](#check-file-details) says why. | Edit a separate copy and use Save As with a new name. |
| Read-only pages | The file is too large, or contains bytes that cannot be edited safely. Even a small file can span several pages. | Next and Previous are available only when there is a page in that direction. Offsets count bytes from the start of the file. |
| Open failed | Pell could not obtain a usable read. | Check the path and access, then reopen. |

The editor accepts up to **131,072 UTF-8 bytes**. A leading byte order mark
(BOM) uses three of them. Tabs, carriage returns and line feeds are allowed.
Other control characters or invalid UTF-8 can lead to inspection. On pages
with raw bytes, each row starts with its byte offset in the file. Quoted
text and hexadecimal bytes appear in file order. The offsets stay visible
as you scroll sideways. An extension hint such as CSV describes the filename only.

If another program changes the file during inspection, **close the
read-only tab first**, then open the file again. Choosing Open while the
tab is still there takes you back to that tab without rereading the file.
Length and modification checks cannot detect every change.

### Read a CSV or TSV table

A complete, safe `.csv` or `.tsv` file within the edit limit opens in
**Table** when Pell can identify the columns. The extension can use any
capitalization. Pell checks CSV files for commas and can recognize
consistent semicolon-separated records. TSV files use tabs only. A single
column, ambiguous separators or an unclosed quote can leave the file in
**Source**. Larger files stay paged and unsafe bytes stay in read-only
inspection.

Turn off **Row numbers** in **Pin first columns** to narrow the left
margin. You can still drag rows and insert rows along the edge.

The first row starts as data under numbered columns. Click a cell or use the arrow
keys to move. Use the table tools to treat the first row as headings, pin
columns, change row spacing, sort or filter. These choices leave the file
and Undo history unchanged. A read-only table lets you explore the rows
but has no Source switch, row moves or Save.

In an editable table, choose **View Source** in the header or **More** to
edit the text. A selected field includes its surrounding quotes in Source.
Choose **View Table** to return to the grid. In a narrow window the view
button may move into **More** to keep the active tab visible. If the button
had keyboard focus, focus moves to **More**. Switching views leaves the
document unchanged.

Click a cell once and type to replace its contents. Double-click to place
the caret inside the text. Return commits the edit and moves down. Tab
moves right, Shift+Tab moves back and Escape cancels the edit. Use
Option+Return on Mac or Alt+Enter elsewhere to insert a line break.
Click empty space around the table to clear the selection.

Drag across cells to select a range. Shift+click or Shift+Arrow extends it.
Hold Command on Mac or Ctrl elsewhere to add a range or toggle a cell.
Click a row number to select the whole row. Dragging it moves the row
without selecting it. Existing selections follow their data. Select All selects the data
without the headings. Typing replaces only the active cell.

Right-click a cell, selection, row number or heading for commands that
apply there. Copy joins columns with tabs and leaves gaps blank. Paste
fills a selection with one value or places a grid at its top left. If
the grid does not fit, nothing changes. Cut, Clear and Paste each take
one Undo step. If Save reports that it is busy during a move or clipboard
operation, wait for the change to finish and save again.

Click a heading arrow to sort ascending, descending and then in file
order. Numbered headings also sort when you click the number. Empty
values stay last. Click a heading name to select it or double-click to
edit it. Option+Shift+Up or Down on Mac (Alt+Shift elsewhere)
sorts the active column. The reset arrow above the row numbers restores
file order without clearing the filter. Edits keep rows in place. If
the arrow turns grey, click it to apply the same sort again.

Row numbers follow the file, starting at 0. With headings, the first data
row is 1.

Drag the right edge of a heading to resize a column. Double-click the
edge to fit the content. Escape cancels a drag. For an exact width,
right-click a heading or open **Rows and columns** in the toolbar. You can
also press Shift+F10 or Control+Return on Mac. Enter a width from 40 to
800 and press Return. The arrow keys adjust it by one, or ten with Shift.
Reset restores automatic sizing. Widths belong to the open view and also
work in read-only tables.

Point just above a column boundary or to the left of the row numbers
between two rows. A plus and a line show where the new column or row
will go. Release on that boundary to insert, or move away to cancel.
Point at the outer edges to append to the file. The menu also offers
**Add above**, **Add below**, **Add left** and **Add right**.

With sorting or filtering active, a gap inserts before the next visible
record in the file. **Add above** and **Add below** use the file row
shown in the menu. The inserted row stays visible for typing until the
order or filter changes. Applying a filter again can hide it.

Use the menu to delete a row or column. Confirm a second time if it
contains values. Column counts include values in hidden rows. Turn off
the header to remove its row. The file must keep at least one row and
one column. Deleting a column used for sorting or filtering clears both
settings. Undo restores them. Each addition, deletion and committed edit
has its own Undo step. To edit values longer than 1,024 UTF-8 bytes, use Source.

To move a row, clear sorting and filtering, then drag its row number or
press Alt+Up or Alt+Down (Option on Mac). A fixed heading stays in place.
A faint strip marks the drop position. The floating row shows its new number
as you drag, unless row numbers are hidden. On supported Macs, the floating row
softens the text behind it. Reduce Transparency keeps the row opaque, and
Reduce Motion skips the lift, tilt and landing animations.
A move changes the document. Both views share Undo, Redo and
[Save](#save-and-check-for-changes).

### Style a table

Choose the paintbrush (**Table styles**) in the table view. Pick a style
or click part of the table to change it. Click a number to adjust number
formatting. The table scrolls while you style it. Choose **Done** to return
to your selection. Changes to case and decimal places affect only the
display. Editing, copying and sorting use the original values.

Use **Total row** in the table tools to mark the last row in the file
as a total. Sorting or filtering temporarily hides its special formatting.
With no columns pinned, **Preview on the first column** lets you see
pinned formatting without pinning a column.

Changes apply to this file and stay private on this device. They leave the
file contents and document Undo history unchanged. Use **Undo** in the
panel to step back during the current session. After editing a style,
choose **Save as new style** to reuse it. **Save** updates an existing
style everywhere it is used. Deleting a saved style keeps the appearance
of tables that used it.

**Set default** applies the current appearance to this file type or to
**All tables**. Pell checks for a file choice first, then a CSV or TSV
default, then **All tables**. If none applies, it uses Plain.
Setting a default clears this file’s choice.
Setting it for all tables also clears the current type’s default. Open the
style name at the top to return to the inherited style or clear a default.

Semicolon-separated CSV files use the CSV default. **Save As** looks up
styles for the new name and file type once the save succeeds. Saving as
`.txt` or an unknown type leaves the current grid available in Plain and
removes the paintbrush. Reopening the file uses the usual checks for its
new name. If the save fails, the original style and paintbrush stay in place.

If you close the window while Pell is saving a style, it waits for the
last choice. If the write fails, the window stays open and the preview
returns to the last saved appearance. Use **Reload styles** if offered.
If you already chose **Done**, the notice names the affected file.
Reopen **Table styles** for that file to reload, then try the change again.

### Check File details

Choose **File**, then **File details**. Scroll with Page Up and Page Down. Back
keeps the focus, so Enter or Space returns to the menu.
You can keep reading and go back while a save finishes. If it fails, the reason
appears here too. A file that changed or went missing opens the comparison instead.

| Detail | What it reports |
| --- | --- |
| Format | New notes and safe `.txt` files show Plain text. A confirmed [CSV or TSV table](#read-a-csv-or-tsv-table) keeps that label in Source. Without confirmation, CSV and TSV are hints from the final extension only. Other safe text files show Unknown file type. Save As updates the format when the save succeeds. |
| Encoding | UTF-8, and whether the text starts with a BOM. Shows Not determined unless the whole file was read as text. |
| Size | UTF-8 bytes in the open text, including any BOM and unsaved edits. A read-only file shows More than until you reach its last page. |
| Edit limit | The most bytes the editor accepts. |
| Writing | Whether to use Save or Save As, or what keeps the file read-only. |

Writing can report both an exceeded edit limit and unsafe bytes. Pell checks
the whole file through the limit. For larger files it checks the first 8,192
bytes when opening and can find more raw bytes as you page through the file.

When a file offers **Edit a copy**, Writing gives the reason that the original
stays read-only.

| Writing says | What to know |
| --- | --- |
| Not writable now | The system refused write access. Pell does not know whether the file, its folder or the disk is the cause. |
| Links or metadata | The file or a folder in its path can be a link, or the file has extra hard links or metadata that a save could lose. These share one message. |
| This kind of path | Pell does not save there. On Windows this includes network paths without a drive letter. |
| Changed or moved | The file on disk no longer matched the text that Pell had read. Close the tab and open the file again. |
| Could not check | The check failed without a clear reason. |

The copy starts with the text on screen, even if the file has changed since.
Making or editing it never writes to the original. Pell checks once, when the file opens. To check
again, close the tab and open the file.

Size counts committed text. It can differ from the file on disk while you
have unsaved edits or after another program changes the file.

## Find in the current document

Choose **Find** from **More** or **All actions** in Source or Table. Press
⌘F on macOS or Ctrl+F on Windows and Linux to open the row or select the
query again. Type to highlight matches and select the first one from your
starting position. An empty query clears the highlights. A miss leaves your
selection in place.

| Move | In the query | From the query or document on macOS | On Windows and Linux |
| --- | --- | --- | --- |
| Next match | Enter | ⌘G | F3 |
| Previous match | Shift+Enter | Shift+⌘G | Shift+F3 |

Both directions wrap. Press Escape in the query or choose **Close Find** to
return to the document at the selection. You can edit while Find stays open.
Switching tabs keeps the query and searches the new tab. Edits and view
changes refresh the count without moving your selection. Closing the last
tab closes Find. Find leaves document bytes and Undo alone. If you have an
unfinished cell edit, Pell must accept it before opening Find. The edit has
its own Undo step. Finish composing text before using Find shortcuts.

**Source** counts literal matches. **Table** counts matching cells in display
order, including read-only tables. A cell counts once even if the text occurs
several times or lies beyond the visible preview. Search uses the cell value,
so search for `say "hi"` to match a cell stored as `"say ""hi"""`. Matches
cannot cross cell boundaries. The heading row counts once. Generated labels,
totals and rows hidden by a filter are skipped. The count shows how many
rows the filter hides. A partial index limits the search to indexed records.

The query takes one line of up to 1,024 UTF-8 bytes, with no tabs or other
control characters. Find uses simple Unicode case folding. **Filter rows**
lowercases text, so the two can differ for some characters. Find does not
normalize text, so a single `é` differs from `e` followed by a combining
accent, and `ss` does not match `ß`. A match may cover part of a displayed
character. Find has no regular expressions, whole-word option, replacement
or cross-file results. Paged read-only text and byte views, including files
over 128 KiB or with unsafe bytes, omit Find. The shortcut explains why.

## Edit, select and count

Undo reverses an edit. Redo restores it until you make a different edit.
Scrolling, selecting and zooming leave the saved bytes alone. During input
method composition, the marked text is provisional until committed. On some
systems, clicking anywhere in the window finishes it. If that changed the
document, one Undo reverses it. If it replaced text with the same text, there is
no new step and Undo reverses your previous edit instead.

A thin bar at the right edge shows your place when the text does not fit the
height of the window. It cannot be dragged. Scroll or use the keyboard to move.

Document counts sit at the lower right. Selecting text adds its counts above
the document counts. In **Settings** → **Reading** → **Status bar counts**,
choose **Words and characters** (the default), **Words** or **Hidden** for
both rows. Counts can give way to messages in a narrow window. Hiding counts
keeps messages and the **Document details** button available.

Choose that status, or **Document details** in All actions, to see what is
behind it. The card shows current messages in full, the document and selection
counts, an estimated reading time, and the format, encoding, size and edit
limit. Choose **File details** in it for the path and save state. Scroll with
Page Up, Page Down, Home and End. Escape or a press outside closes the card.
Focus returns to the status if you opened it there from the keyboard, to
**More** if you came from All actions, and otherwise to the note. Your text,
selection and place stay as they were.

Reading time divides the word count by 210 words per minute (wpm) and rounds up to
whole minutes. A note without words has no estimate. It is a rough guide, and
a poor one for tables, code and languages written without spaces.

**No recovery** means unsaved text is lost if Pell stops unexpectedly. A
temporary copy also reminds you to use Save As. The status stays quiet about
size until 8,192 bytes or fewer remain, then shows **Near 131,072 byte limit**.
An edit that would pass the limit is refused and the reason appears there.

A word is a run of non-whitespace characters. Character counts use Unicode
scalar values, including whitespace. A CRLF line ending counts as two.
A visible character can contain several scalars and take several UTF-8 bytes,
so the character count cannot tell you how much space remains. Compare Size
with Edit limit in [File details](#check-file-details).

Copy and paste use plain text where the platform supports it. Cut removes
the selection only after Pell verifies the clipboard contents. If an
operation is refused, check the selection and size limit before retrying.

## Save and check for changes

Use **Save** for the current destination. An untitled note needs a file name.
Use **Save As** to choose a different destination. Picking an existing file
can require a separate replacement decision. If you edit the note while the file
picker is open, Pell asks you to choose again and saves nothing.

Pell checks the file when you save. It also looks at the file behind the tab in
front when you return to the window or switch to that tab. If another program
changed, replaced or removed the file, a message says **Changed on disk** or
**Missing on disk**. This check only reads. Your text, Undo and unsaved edits stay
as they were, and nothing opens or asks for an answer.

Pell does not keep checking while you work. It also checks files when you
close a tab or window. A check that cannot read the file, or finds only its
permissions or other metadata changed, leaves the message as it was. The message
goes away when a later check finds the same file with the same content again. If a
save found a change on disk, that warning stays until a save succeeds.

When there is too little space, access is denied, the file is in use or Pell
cannot replace it safely, your edits stay open. Check **File** for the reason.
**Save As** now suggests a new name in the same folder when possible. You can
choose another folder. This attempt only creates a new file, even if the
system picker offers **Replace**. If the name is taken, choose another one.
Cancel keeps the draft open. Canceling a close request does not stop a write
that has already started.

If a save is interrupted, a file whose name starts with .pell-save- can stay
beside the note. It may be hidden on macOS and Linux. It can contain note
text. Pell never removes it later. Check it before you delete it.

### Check before closing

When you close a tab, Pell checks its original file even if you made no edits.
Closing a window includes the tabs in the background. Pell skips read-only
inspections and notes that already need a close question. The check takes up
to two seconds. If **Checking open files…** appears, choose **Cancel** or
press Escape to keep everything open. Typing also stops the close.
If you're still composing text with an input method when Pell receives Close,
Pell keeps that text and asks you to finish entering it. A click can end the
composition first. The text then counts as an ordinary edit.

If the original changed, was replaced, went missing or could not be checked,
Pell asks before closing. Choose **Save As** to keep a new copy, **Discard**
to close without saving, or **Cancel** to keep all the tabs open. Pell cannot
notice a file disappearing between its check and the close. On Windows and
Linux, quitting the app does not run this check.

On macOS, Pell checks your open notes before it quits. If something is unsaved
or a file cannot be checked, Pell stays open and asks. Pell ignores repeated
quit requests while macOS finishes handling the first request. You can still
use the window’s close button. An unanswered question can also stop a
logout, restart or shutdown. Force Quit and power loss cannot be caught.

If the tab still has a dot after saving or undoing your edits, check the files
listed in the close question. Scroll long names and lists with Page Up and Page
Down. Screen readers get the full paths and the reason for each one.

- **Pell couldn't confirm whether your changes were saved.** Check the file
  before relying on it. If it still holds the version Pell started with, a
  successful **Save** there can clear this warning, even with no new edits.
- **Pell wrote the file but couldn't confirm it was safely stored.** The text
  matched when Pell checked it. The disk still needs to confirm the save.
  Choose **Try again** to save the current text to that file. If the text
  already matches, Pell can verify it again without rewriting it. A disk that
  cannot confirm saves can leave the dot in place every time. On Windows,
  confirmation does not guarantee that the file will survive a power loss.
- **The original file is unavailable.** The open tab may hold the last copy.
  A different file at that path, even with identical text, does not clear
  this warning. Reconnect the disk or put the original back so Pell can check
  it again. A successful save to the original or a new file also resolves
  this part of the warning.

**Try again** is available when the note has a file it can save to. For any of
these warnings, **Save As** only creates a new file. If a name is taken, choose
another. The new file becomes the destination for **Save**, even if the disk
has yet to confirm it. A copy cannot confirm an earlier save to another file
or give Pell permission to replace it. If a file still needs checking after
a save, Pell asks again with the note's current name.

**Cancel** keeps the note open. **Discard** gives up unsaved edits and the
reminders for that tab. Pell keeps no recovery copy and leaves the listed files
alone.

### Other save questions

- **Modified after saving?** If you kept typing while a save ran, the file
  contains the earlier draft. Save again to include the newer edits.
- **File changed on disk?** Compare the disk version with your draft.
  Cancel leaves your edits open. Use Save As with a fresh name to keep both.
  To load the disk version instead, close the tab without saving and open the
  file again. A change to the file's permissions alone counts too. If both
  versions have the same text, the comparison says so. Pell does not tell you
  what else about the file changed. See
  [what differs](#see-what-differs) for how to read the comparison.
- **Missing on disk?** If the old name is free, Save As can create the file
  again there. If a save found the file missing, the disk message can remain
  until you save even after a check finds the original and clears the dot.
- **Cannot compare that file?** Save As found a file that is too large or is not
  plain UTF-8 text. Pell leaves it alone. Choose another name.
- **Cannot save over that item?** The name belongs to a link, a folder or another
  item Pell does not replace. Choose another name.
- **Open in another tab, or this tab's own file?** You cannot save over a file
  that is already open, even if it was renamed. Choose another name.
- **Read-only file or folder?** The save fails and your edits stay open. Restore
  access and save again, or use Save As in another folder.
- **Busy?** Wait briefly and retry. A refused edit was not applied. A refused
  save leaves the draft in memory.
- **Closing with unsaved edits?** Save the current text or cancel. While saving,
  Pell names the destination if it differs from the open file and adds its
  folder if that differs too. If another open file has the same name, or the two
  folders do, the folders around them appear until they differ.

Choosing Open for a file that is already open returns to its tab with your edits
and Undo intact. This works after a rename and through a link to the file. It
does not cover files that opened read-only, which are matched by their path.

On supported local Mac disks, if another copy of Pell is already saving
changes to the same note, Pell says the file is in use and keeps your edits.

Pell checks the file again just before it replaces it. If another program
saves in the instant after that check, its version can be lost. Avoid saving
the same note from two programs at the same time.

### See what differs

The comparison shows the disk version and your draft side by side, or one above
the other in a narrow window. Changed words have a colored background and heavier
text in both versions. Text that exists in only one version is marked only there.

The comparison opens at the first change, or at the top if that change already
shows there. The file's path stays in view while you scroll. A path too long for
one line is shortened in the middle, and appears in full above the two versions.

A mark cannot show a changed line break or hidden character. If a change consists
only of these, a sentence says so. Hidden characters are also reported when visible
text changed, and a word that contains one is marked so you can find it. A line
break added or removed right beside a changed word may not be mentioned, but the
word is still marked.

In very large or very different texts,
one mark can cover a whole area, including words that did not change.

Screen readers get the full path and both texts. Each version's description also
reads its first five changes, shortened if they are long. A change made only of
spaces or tabs is read as a count of each, because speech would skip it.

## Try the workspace samples

The separate gallery app's workspace scene uses built-in documents and simulated
operations. Desktop opens real files and has its own Files sidebar and
[Document overview](#jump-to-a-heading). Spaces, the Git panel, draft recovery,
cross-file Find results and the heading ruler described here are gallery
samples. Desktop [Find](#find-in-the-current-document) searches the active
document only.

Choose **Many documents** to explore the workspace. **Switch space** offers
**No space**, **Coastal survey** and **Winter journal**, including through
**More** when the header is narrow. Each space remembers its tabs and active
document. A pinned tab appears at the end in every space. Edits to the same
sample document follow it across spaces.

**Files** shows folders, collections and sample files for the current space.
Its filter finds names inside closed folders and keeps their parents visible.
Choose a file to open a sample tab. The missing Storm log reference offers
**Reconnect…** to point it at another sample. Files docks when there is room
and opens as a sheet in a narrow window. **Full sidebar** in the gallery Files
header covers the document. **Restore sidebar** brings back the usual panel.

In the Coastal survey tree, **Git** shows a simulated branch, changed files
and counts for incoming and outgoing commits. Open it to stage individual
files or use **Stage all** and **Unstage all**. A commit needs staged files and
a message. Unsaved document edits are excluded. The other spaces can show
**Not a Git repository**. These controls operate entirely on sample state.

**Recovery**, in **Sample commands**, offers simulated drafts. **Restore as copy**
opens a new unsaved tab and keeps the original draft available. Copies can have
independent edits.
Discarding a draft asks for confirmation and leaves any restored copy available.

### Find sample text and headings

Use **Find** or Ctrl+F (⌘F on macOS) to search the current sample. Use Enter
and Shift+Enter in the search field to step through matches. **All results**
groups matches by file and includes sample files in the current tree and
open tabs. Choosing a result can open its sample file and keeps the query.
While **All results** is active, the ruler marks only matches included in
those results. The cross-file search limits the results it collects, so
some matches in the current document may have no mark. **Close Results**
restores the current document's search and its local ruler marks.

Results take the place of Files. They dock beside the document at 735 pixels
and above at 100% scale, and open as a sheet below that width. Choosing a
match or editing the sample hides results when they would cover the text.
Use **All results** to show them again. Closing Find before navigating or
editing restores the previous Files arrangement, including Full sidebar.
After a jump or edit, closing Find leaves the destination or edit visible.
Files can remain docked in a wide window.

Open the winter seabird survey and choose **More** then **Document overview**
to list its sample headings and jump to one. The ruler appears at the right
edge when a scrollable sample has multiple headings and enough room. Point
at a stroke to see nearby headings, or click to jump. With the ruler focused,
use Up, Down, Home and End to browse, and Enter to jump and focus Reading.
Return focus to the ruler before using its shortcuts again. Search for
`north point` to see which sections have matches. Shift-click a marked
stroke or press Shift+Enter on a marked heading to open its section matches.
Choose the heading or a match to jump. Escape returns to the ruler.

**Large** is a separate sample with a cancellable search. **Cancel search**
stops scanning and leaves partial results available. **Restart search** runs
it again.

[How files are handled](architecture.md#file-operations) ·
[Report a sensitive problem privately](../SECURITY.md)
