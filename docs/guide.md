# Using Pell

[Run the desktop app](../README.md#try-it-from-source) or start with an
existing file. The gallery is a separate app for trying controls with sample
data. Its examples do not describe what is stored on your computer.

On macOS, the desktop window shows a faint tint of what's behind it. The same
tint continues behind the window buttons. Text scrolling behind them fades as it
gets close, so the buttons stay easy to see. macOS controls the blur strength.
Turn on **Reduce transparency** or **Increase contrast** in Accessibility →
Display to make the window opaque. Allow about a second for a change to appear.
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

Start typing in the blank note. **Start writing…** marks the first line of any
empty text. It is only a hint, so it is never saved, counted or selected, and
it disappears with the first character, including one still being composed.
The note's name appears in a tab at the top of the window, even when it is the
only one. A dot marks unsaved edits. Use **+** after the tabs to create another
note or open a file. Choose **Files** at the left to
[browse a folder](#browse-a-folder) beside the note.
When tabs run out of room, the arrow beside **+** opens a list of every open
tab below it. It counts the hidden tabs if there is space
beside the title.
Each tab keeps its own place, selection and edit history. When two files share
a name, their tabs include the parent folder where available. Hover over a tab
for its full name and path. An unsaved draft shows **No saved destination**.
Opening the same recognized file again activates its tab.

Closing the last tab leaves the window open with **New note** and **Open…**.
If that note has unsaved edits, Pell asks first, and Cancel returns to it.
Choose a button or use its shortcut to continue. A file that is still opening
or could not be opened shows a message there, and Escape clears a failure. The
middle of a long file name is left out.
Files is hidden until you have a note again. It then returns as you left it,
with the same width and search. Press Ctrl+W or ⌘W again to close the empty
window, even while a file is opening. That file is then not opened. Holding the
keys down after closing the last tab does not close the window. The window's
own close button still closes the whole window, after asking about unsaved edits.

Drag a tab onto another to put it in that place. The tabs between them move
along. Press Escape before letting go to leave the order alone. Switching to
another app or tab also cancels the move. From the keyboard, press Tab until a
tab in the header has focus, then hold Alt and press Left or Right. If the tab
moves out of view, focus continues on the arrow that lists every tab. Moving a
tab does not switch notes, and the order lasts until the window closes. Tabs
stay put while a menu or close decision is open.

Type in that list to filter it. Every word must appear in the name or the
folder shown beside it. Files with the same name show enough of their path to
tell them apart, and matching drafts show their tab position. Press Enter to
choose the highlighted tab, or use the arrow keys to pick another. Escape
closes the list and returns to the button you used, or to the note if that
button is gone.

The **File** icon at the right shows the current name, folder and save state,
followed by Save, Save As, **File details** and Close tab. Details shows the full
path and [what Pell knows about the file](#check-file-details). A dot on the
icon marks unsaved edits. An exclamation mark in the warning color means that
Pell [found the file changed or missing on
disk](#save-without-losing-either-version). On Windows, File is hidden in full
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
shortcuts keep working. The dot on File is hidden with it, but the tab still
marks unsaved edits and a file that changed on disk still shows its message.
Escape closes the menu and returns to More. Undo and Redo return to the text.

You can open another file while the first loads. Keep typing or switch
tabs and the incoming files will open in the background. Up to eight
files can load at once. Wait for them to finish before saving or closing a tab.
Closing the window cancels pending Opens, even if you then cancel the close.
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
- **Unsaved tabs** lists open tabs with unsaved changes. It is also in **+**.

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
leaves things as they were. Files only shows names. It cannot open, create,
rename, move or delete anything, so use **Open…** in **+** to open a file. The
folder is not remembered after the window closes.

Press a folder to open or close it. Entries are sorted by name, with folders and
files together. A link is shown but never followed, and anything else, such as a
device, is marked as unavailable. Point at a row for its full name. The list
does not follow changes on disk by itself. Close and reopen Files to read the
open folders again.

- **Sort and browse**, beside the search, has **Browse folders…**. It lists the
  folder you picked and, when you are inside it, the one you are browsing, which
  is marked. Choose the picked folder to return to it, or **Open folder…** to pick
  another. The current one stays until the new one is ready. Before you have
  picked a folder, **Browse folders…** opens the picker directly. Name is the only
  order.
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

If a folder cannot be read, its row turns to the warning color. Point at it for
the reason, such as **Folder access denied**. Close and open that folder to try
again. A problem with the folder you are browsing appears in the list, or as a
message by the note when earlier rows are still shown. If a newly picked folder
cannot be opened, a message says why and the current one stays. **Folder changed ·
Choose it again** means another folder now has that place, so pick it again.
Some drives cannot be browsed.

Your search, place and open folders stay while Files is closed. A thin bar at the
right edge shows your place while the pointer is over a long list. It cannot be
dragged.

From the keyboard, Down moves from the search into the list.

| Key in the list | What it does |
| --- | --- |
| Up / Down | Move by one row |
| Home / End | Go to the first or last row |
| Right | Open a folder, then move into it |
| Left | Close a folder, or move to the one around it |
| Enter or Space | Open or close a folder |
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
Other control characters or invalid UTF-8 can lead to inspection. On mixed pages, quoted
text and hexadecimal rows distinguish literal text from raw bytes. An
extension hint such as CSV describes the filename only.

If another program changes the file during inspection, **close the
read-only tab first**, then open the file again. Choosing Open while the
tab is still there takes you back to that tab without rereading the file.
Length and modification checks cannot detect every change.

### Check File details

Choose **File**, then **File details**. Scroll with Page Up and Page Down. Back
keeps the focus, so Enter or Space returns to the menu.
You can keep reading and go back while a save finishes. If it fails, the reason
appears here too. A file that changed or went missing opens the comparison instead.

| Detail | What it reports |
| --- | --- |
| Format | Plain text for anything you can edit. A CSV or TSV hint comes from the extension only. After Save As with a different extension, close the tab and open the file again to refresh the hint. |
| Encoding | UTF-8, and whether the text starts with a BOM. Shows Not determined unless the whole file was read as text. |
| Size | UTF-8 bytes in the open text, including any BOM and unsaved edits. A read-only file shows More than until you reach its last page. |
| Edit limit | The most bytes the editor accepts. |
| Writing | Whether to use Save or Save As, or what keeps the file read-only. |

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

## Edit, select and count

Undo reverses an edit. Redo restores it until you make a different edit.
Scrolling, selecting and zooming leave the saved bytes alone. During input
method composition, the marked text is provisional until committed. On some
systems, clicking anywhere in the window finishes it. If that changed the
document, one Undo reverses it. If it replaced text with the same text, there is
no new step and Undo reverses your previous edit instead.

A thin bar at the right edge shows your place when the text does not fit the
height of the window. It cannot be dragged. Scroll or use the keyboard to move.

Document counts sit at the lower right. Selecting text adds the selection's
own counts above them and leaves the document counts in place. Counts can give
way to other messages in a narrow window.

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

## Save without losing either version

Use **Save** for the current destination. An untitled note needs a file name.
Use **Save As** to choose a different destination. Picking an existing file
can require a separate replacement decision. If you edit the note while the file
picker is open, Pell asks you to choose again and saves nothing.

Pell checks the file when you save. It also looks at the file behind the tab in
front when you return to the window or switch to that tab. If another program
changed, replaced or removed the file, a message says **Changed on disk** or
**Missing on disk**. This check only reads. Your text, Undo and unsaved edits stay
as they were, and nothing opens or asks for an answer.

There is no check while you stay in the same tab and window, and none for tabs
in the background. A check that cannot read the file, or finds only its
permissions or other metadata changed, leaves the message as it was. The message
goes away when a later check finds the same file with the same content again. If a
save was refused, its message stays until a save succeeds.

- **Modified after saving?** If you kept typing while a save ran, the file
  contains the earlier draft. Save again to include the newer edits.
- **File changed on disk?** Compare the disk version with your draft.
  Cancel leaves your edits open. Use Save As with a fresh name to keep both.
  To load the disk version instead, close the tab without saving and open the
  file again. A change to the file's permissions alone counts too. If both
  versions have the same text, the comparison says so. Pell does not tell you
  what else about the file changed.
- **Missing on disk?** The file was moved, renamed or deleted. Save As with the
  same name creates it again, and never replaces a file that has appeared there.
  Moving the original back lets Save work again, also from the question Pell asks
  when you close.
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
- **Closing with unsaved edits?** Save and confirm that it succeeded, or
  cancel. Discard gives up the unsaved changes.

Choosing Open for a file that is already open returns to its tab with your edits
and Undo intact. This works after a rename and through a link to the file. It
does not cover files that opened read-only, which are matched by their path.

Save checks the destination again before replacement. Avoid simultaneous
writes from other programs. A change between the last check and the rename
can still race the save.

[How files are handled](architecture.md#file-operations) ·
[Report a sensitive problem privately](../SECURITY.md)
