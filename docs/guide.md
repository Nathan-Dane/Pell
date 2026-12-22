# Using Pell

[Run the desktop app](../README.md#try-it-from-source) or start with an
existing file. The gallery is a separate app for trying controls with sample
data. Its examples do not describe what is stored on your computer.

## Write and navigate

Start typing in the blank note. **Start writing…** marks the first line of any
empty text. It is only a hint, so it is never saved, counted or selected, and
it disappears with the first character, including one still being composed.
The note's name appears in a tab at the top of the window, even when it is the
only one. A dot marks unsaved edits. Use **+** after the tabs to create another
note or open a file. Choose **Files** at the left to show
[your tabs and recent files](#find-a-tab-or-recent-file) beside the note.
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
with the same width and filter. Press Ctrl+W or ⌘W again to close the empty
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
icon marks unsaved edits, or a file that changed on disk in the
warning color. On Windows, File is hidden in full screen and when the system
draws the title bar. Use **More** or **+** for Save, Save As and File details
there. Back from the details opens the rest of the File menu.

**More**, the three dots at the far right, is always there. Choose **All
actions** to see everything the current note or file supports, including Undo,
**Document overview** and links to each list in Files. Actions that cannot run now are left out.
For example, Save As and Close tab return once files finish opening. An open
menu updates as the window or its files change.
When the window gets too narrow for the active title, inactive tabs hide first.
File then moves into More, followed by **+**. More lists the commands of each
hidden button, and keyboard shortcuts keep working. The dot on File is hidden
with it, but the tab still marks unsaved edits and a file that changed on disk
still shows its message. Escape closes the menu and returns to More. Undo and
Redo return to the text.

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
closes the list and puts you back where you were.

The list is made when you open it. The line at the top says when Pell is still
looking, or that there are no headings. It shows up to 1,000 headings and says
**First 1,000 headings** when there are more. Very long headings end in **…**.
If Pell is too busy to read the note, choose **Try again**. If the note changes
while the list is open, choosing a heading updates the list instead of jumping.

### Find a tab or recent file

**Files** opens a sidebar beside the note when the window is at least 735
pixels wide at 100% scale. In a narrower window it opens as a sheet over the
note. Files starts closed in each new window. Choose it again to close it.

- **Open tabs** lists every tab in order and marks the one you are in.
- **Recent** remembers up to 20 files opened or saved in this window.
- **Unsaved** lists open tabs with unsaved changes. Menus call it
  **Unsaved tabs**.

Neither **Recent** nor **Unsaved** restores discarded work after the app
closes. If you see a prompt to discard changes, choose **Cancel** to return to
the draft. **New note** and **Open…** at the bottom work as they do in **+**.

Type in the filter to narrow any of the three lists. It matches names and the
folder shown beside them, not the text of your notes. Your filter and place in
each list stay when you close Files or use another menu. Enter opens the
highlighted row. In Recent and Unsaved, type something first or move to a
row with the arrow keys.

Point at a row to see its full name and path, or move to it with the arrow keys
and wait a moment. The next key, scrolling or moving the pointer hides it again.
If a path is too long for the space beside the row, press Page Down and Page Up
to read the rest. Its last line shows where you are. The pointer's version leaves
out the middle of such a path instead.
Screen readers get the full path as the row's description.

A long list shows a thin bar at
its right edge for your place, which cannot be dragged. In the sidebar, a line
also marks the top or bottom of the list when more rows continue that way.

Up and Down move through the filter, buttons and rows. Tab crosses the rows in
one step. From the sidebar it continues to the rest of the window, while the
sheet keeps it inside. Escape clears the filter first. Press it again to go from
the sidebar to the note, or to close the sheet. Closing the sheet this way or by
pressing outside it returns to the **Files** button if you opened it there, and
otherwise to the note. Choosing a file always goes to that file. In a read-only
file, the arrow and Page keys work as soon as you return to it.

Showing or closing the sidebar with the pointer keeps you typing in the note.
Opening the sheet moves you to its filter instead.
If the window becomes too narrow while you are using the sidebar, it turns into
a sheet. Otherwise it folds away and comes back when there is room. Messages
about a changed file or failed save stay visible beside the sheet.
A file that finishes opening while you work in Files opens in the background.
The sidebar does not browse folders.

Drag the sidebar's right edge to make it between 210 and 420 pixels wide. The
note keeps at least 430 pixels, so a small window can show less than you chose.
Your width returns when there is room, and lasts until the window closes.
Press Escape while dragging to stop at the current width. Switching to another
app or resizing the window also stops it. Dragging keeps you typing in the note.

From the keyboard, press Tab past **Open…** to reach the edge. Left and Right
change the width in steps, Home and End go to the narrowest and widest, and
Enter restores the original width. The sheet cannot be resized. In a very small
window it stays narrow enough to leave room for messages.

## Decide whether a file can be edited

| What you see | What it means | What to do |
| --- | --- | --- |
| Editable note | Pell read the complete text and checked a matching writable version. | Edit normally and use Save. |
| Read-only with **Edit a copy** | The text fits, but direct editing of the original is unavailable. | Edit a separate copy and use Save As with a new name. |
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

Choose **File**, then **File details**. Scroll with Page Up and Page Down.
You can keep reading and go back while a save finishes. If it fails, the reason
appears here too. A file that changed on disk opens the comparison instead.

| Detail | What it reports |
| --- | --- |
| Format | Plain text for anything you can edit. A CSV or TSV hint comes from the extension only. After Save As with a different extension, close the tab and open the file again to refresh the hint. |
| Encoding | UTF-8, and whether the text starts with a BOM. Shows Not determined unless the whole file was read as text. |
| Size | UTF-8 bytes in the open text, including any BOM and unsaved edits. A read-only file shows More than until you reach its last page. |
| Edit limit | The most bytes the editor accepts. |
| Writing | Whether to use Save or Save As, or what keeps the file read-only. |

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
can require a separate replacement decision.

- **Modified after saving?** If you kept typing while a save ran, the file
  contains the earlier draft. Save again to include the newer edits.
- **File changed on disk?** Compare the disk version with your draft.
  Cancel leaves your edits open. Use Save As with a fresh name to keep both.
- **Busy?** Wait briefly and retry. A refused edit was not applied. A refused
  save leaves the draft in memory.
- **Closing with unsaved edits?** Save and confirm that it succeeded, or
  cancel. Discard gives up the unsaved changes.

Save checks the destination again before replacement. Avoid simultaneous
writes from other programs. A change between the last check and the rename
can still race the save.

[How files are handled](architecture.md#file-operations) ·
[Report a sensitive problem privately](../SECURITY.md)
