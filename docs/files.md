# Pickle File Manager

Press **Super + D** and search for **File Manager**. With keyword search
enabled, **Files**, **FM** and **Pickle FM** work too.
Choose **Pickle File Manager** or run `picklede-fm -- /path/to/folder`.
The Wayland app ID remains `org.picklede.Files` and the desktop file is still
`org.picklede.Files.desktop`.
Choose **Settings → Default Apps → Folders** to make it the handler for directories. The
panel's Files shortcut and **Folder** on a saved screenshot use the selected handler.
Installation registers a choice for this desktop and leaves personal MIME lists alone.

## Browse files

Quick Access includes Home, available personal folders and Trash. Drives shows the local
filesystem and mounted volumes. Click a path segment to return to that folder. Use the
pencil or **Ctrl + L** for a local path. **Ctrl + F** filters the current folder by name.
Press Enter to select the first result, then Enter to open it. **Esc** cancels a search or
address edit. After clearing a search or returning to a parent folder, use the arrow keys
from the restored item. Hold **Shift** to extend that selection. Enter uses the text you
just typed, even before the search preview updates.

In PickleDE, opening a local picture with **Enter**, a double-click or
**Ctrl + O** (Open With) keeps a newly launched Pickle Pic window on File
Manager's current workspace. See [App workspaces](settings.md#app-workspaces)
for other launchers and programs that reuse a window.

If another app saves a file in this folder, File Manager keeps your place
and any address or search edit in progress. Select a photo, scroll away
and open it with **Space**. Saving a marked copy in Pickle Pic leaves the
original selected without scrolling back to it. You can also open another
location while a folder is still loading.

| Action | Keys |
| --- | --- |
| Address or search | **Ctrl + L** or **Alt + D**, **Ctrl + F** |
| Back or forward | **Alt + Left**, **Alt + Right** or mouse history buttons |
| Parent or home | **Alt + Up**, **Alt + Home** |
| Refresh | **F5** or **Ctrl + R** |
| Open or close a tab | **Ctrl + T**, **Ctrl + W** |
| Next or previous tab | **Ctrl + Tab**, **Ctrl + Shift + Tab** or **Ctrl + Page Down / Page Up** |
| Toggle split, switch panes | **F3**, **F6** |
| Details or Icons | **Ctrl + 1**, **Ctrl + 2** |
| Change icon size | **Ctrl + wheel** or **Ctrl + plus / minus** |
| Show hidden files | **Ctrl + H** |
| Select all | **Ctrl + A** |
| Copy, cut and paste | **Ctrl + C**, **Ctrl + X**, **Ctrl + V** |
| File actions | Right click or **Shift + F10** |
| Open With | **Ctrl + O** |
| Copy path as text | **Ctrl + Shift + C** |
| Open Terminal Here | **Ctrl + Shift + T** |
| Properties | **Alt + Enter** |
| New folder or rename | **Ctrl + Shift + N**, **F2** |
| Move to Trash | **Delete**, then confirm |
| Restore a selected Trash item | **Ctrl + Shift + R**, then confirm |
| Delete permanently | **Shift + Delete**, then confirm |
| Preview a local image in [Pickle Pic](pic.md) | **Space** |

Click the Name, Size, Type or Modified heading to sort. Click again to reverse. Folders stay
first. Name order ignores case and treats digit runs as numbers, so Photo 2 comes before
Photo 10. [Pickle Pic](pic.md) uses this order for sibling images. Only explicit view changes are saved, in `$XDG_CONFIG_HOME/picklede/files.json` or
`~/.config/picklede/files.json`. Up to 128 local folders fit within 64 KiB. Changes to
network locations stay in the open pane.

If the list is longer than the pane, its scrollbar stays visible. Drag the
thumb to jump through a long folder. Each side of a split scrolls independently.

In a narrow window File Manager folds Quick Access and secondary buttons. The top-left sidebar
button overrides that choice for this window. Each pane fits its own columns, preserves
filename extensions and shows the current folder when the entire path would not fit.
Hover a shortened name to see it in full. Use **File actions → View and Navigation** to
sort by any column, change views or reach the navigation controls in small panes.

The browser accepts up to 12 tabs, with a 64-step history in each pane. Folder enumeration
runs in batches and stops with a message at 100,000 entries or a 32 MiB budget for entry
structures, names, search keys and URIs. GTK and filesystem allocations are additional.
There is no background indexer. Closing the last tab exits the application.

For local PNG, JPEG, GIF, WebP and BMP files, visible rows request thumbnails after
layout. A single worker uses Pickle Pic's image limits. Changing folders cancels
outstanding requests. Both panes share up to 96 decoded previews of at most 96 × 96 pixels each.
Active widgets and the decoder use additional memory.

Files stores compressed pixel differences and hashed identifiers in a private SQLite cache.
The cache evicts the least recently used previews under pressure and limits the database to 128 MiB.
Entries expire after 30 days without use. A database dump contains no directly viewable image files.
The data is reversible without a secret key. Choose **Clear Thumbnail Cache** to remove cached previews.

## File actions

Choose **Open With → Pickle Text Viewer** to inspect a local file.
Select two local files or two folders and choose **Compare in Pickle Text Viewer** to see differences.

**Open With** lists installed applications for the selected document's MIME type. Choosing
one launches it once. If its activation service is missing, Files reports that error.
To change the default, use **Settings → Default Apps**. **Open
Terminal Here** starts the PickleDE terminal launcher in the current local folder. Install
Ptyra or Alacritty if neither is available.

**Properties** shows the current folder or selection. For a local directory, choose
**Measure Folder Usage** to count files, folders and allocated bytes without crossing into
other filesystems. Close the window to stop a scan. A multi-selection totals the sizes of
the regular files in the selection without descending into folders.

## Change local files

New Folder and Rename require an unused name in the current folder. F2 initially selects
the name before the extension. A name conflict leaves both files unchanged. Use **F5** if
a file or a folder's contents changed since the last listing.

**Delete** asks GIO to move the selection to Trash. An unavailable Trash stops the operation.
In Trash, select one item and choose **Restore from Trash**. Check its original location
and confirm. The original parent must still exist. A missing or invalid record, a changed
source or an occupied destination stops restoration. You can also copy the file to a
different local folder from the home Trash.

**Shift + Delete** asks separately before permanent removal including nested contents. Both
dialogs default to Cancel. The permanent operation checks file identity, removes symbolic
links themselves and refuses to descend across mounts. Recursive removal needs Linux
`openat2` and stops at 128 levels. Cancelling a batch cannot restore items already removed.

## Copy and move

1. Click **Dual Pane** or press **F3**. The second pane opens in the same
   folder. Open the destination there. **F6** switches focus without closing
   either pane. The compact toolbar keeps the split icon and tooltip. Both
   actions also appear in **File actions → View and Navigation**.
2. To **copy**, select items with Ctrl or Shift and drag them to the other
   listing. The highlighted address and **Copy to** footer show the destination.
   A framed folder receives the files inside it. Empty space or a regular file
   targets the pane's current folder. Moving off the listing clears the hint.
   This works in Details and Icons. On PickleDE, press **Esc** before
   releasing the mouse button to cancel a pending drag. The frame and
   destination hint disappear. Releasing after cancellation copies nothing.
3. To **move** within a filesystem, select the items, press **Ctrl + X**,
   switch to the destination with **F6** and press **Ctrl + V**. Keep the
   source window open until the paste finishes.

File lists use the standard URI list and the copied-files clipboard format, with a
1 MiB and 10,000-item limit. Plain text is never interpreted as a file operation. An external
cut asks before moving any source.
When moving one file from another window, check its name and the destination
before choosing **Move Here**.
If a source changes during confirmation or while **Keep Both** is open,
the transfer stops at that file. Check any completed items, refresh the
source and select it again. External clipboard lists contain paths.
PickleDE can check a source only once it receives the list.

A conflict offers **Cancel**, **Skip** or **Keep Both**. Keep Both adds a number before the
extension. No destination is overwritten. Larger batches show progress and a Cancel button.
Press **Esc** in that window to stop. Completed items remain. Each new local copy is assembled
privately in the destination before its final name appears. Cancellation or a normal error
discards the unfinished item.

Copy supports ordinary files, symbolic links and directory trees up to 128 levels. It includes
hidden children and refuses special files and nested mounts. Use a backup utility for
archives requiring ownership, ACLs, hard links or extended attributes. Moves use a no-replace
rename on one filesystem. To move across drives, copy, verify the result, then use Trash on
the originals.

## Archives and network folders

Install File Roller (`file-roller`) to work with archives. Select local files or folders,
open the file actions menu and choose **Compress**. In Archive Manager type a name ending
in `.zip` or `.tar.gz` and choose **Create**. To unpack, select one ZIP or compressed tar
archive, choose **Extract to New Folder** and give it an unused name. The new folder is
private. Archive Manager handles passwords, progress and cancellation. Check the output
there before removing a source. An interrupted extraction can leave a partial folder.

The optional `gvfs-backends` package provides network support.
GIO handles `smb://server/share` and `sftp://server/path` through available GVfs backends.
Use a mounted location when a service needs separate authentication. Do not put credentials
in an address. When the Trash backend is absent, the sidebar shows the home Trash.

## Interaction references

These products informed the choice of visible controls and drop feedback.
The File Manager keeps its existing copy and conflict rules.

| Reference | Useful cue | Pickle File Manager decision |
| --- | --- | --- |
| [Thunar](https://www.xfce.org/about/tour420/) | Split-pane focus color and keyboard switching | Keep the active path visible and the drop destination distinct. Expose F6 next to F3. |
| [Double Commander](https://doublecmd.github.io/doc/en/help.html) | Frames the destination folder and offers distinct drop actions | Frame folders only. State **Copy to** before release. Keep move explicit. |
| [Dolphin](https://docs.kde.org/stable_kf6/en/dolphin/dolphin/dolphin-view.html) | Dragging applies to the selected group | Preserve the full selection while crossing panes. |
| [Files dual pane](https://files.community/docs/features/dual-pane) and [tabs](https://files.community/docs/features/tabs) | A discoverable folder action opens another pane. An accent outline identifies a tab under a drag. | Expose Dual Pane in the toolbar and menu. Highlight the receiving pane and folder. |
| [Windows File Explorer](https://support.microsoft.com/en-us/windows/deployment/updates-lifecycle/inside-this-update) | Breadcrumbs can be destinations | Keep breadcrumbs as navigation here. The footer names the actual destination. |
| [File Pilot](https://filepilot.tech/) | Panel and tab commands have mouse and keyboard access | Show shortcuts beside menu actions. Keep an icon in compact windows. |

Candidate follow-ups include opening a selected folder in the other pane
and testing deliberate hover on a tab or breadcrumb. Check accidental
activation, cancellation and latency before changing any drag behavior.
