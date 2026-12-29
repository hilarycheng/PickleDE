# Pickle FM

Open **Pickle FM** in the application picker or run `picklede-fm -- /path/to/folder`.
Choose **Settings → Default Apps → Folders** to make it the handler for directories. The
panel's Files shortcut and **Folder** on a saved screenshot use the selected handler.
Installation registers a choice for this desktop and leaves personal MIME lists alone.

## Browse files

Quick Access includes Home, available personal folders and Trash. Drives shows the local
filesystem and mounted volumes. Click a path segment to return to that folder. Use the
pencil or **Ctrl + L** for a local path. **Ctrl + F** filters the current folder by name.
Press Enter to select the first result, then Enter to open it. **Esc** cancels a search or
address edit. A folder read in progress can be replaced by opening another location.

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
| New folder or rename | **Ctrl + Shift + N**, **F2** |
| Move to Trash | **Delete**, then confirm |
| Delete permanently | **Shift + Delete**, then confirm |
| Preview a local image in [Pickle Pic](pic.md) | **Space** |

Click the Name, Size, Type or Modified heading to sort. Click again to reverse. Folders stay
first. Only explicit view changes are saved, in `$XDG_CONFIG_HOME/picklede/files.json` or
`~/.config/picklede/files.json`. Up to 128 local folders fit within 64 KiB. Changes to
network locations stay in the open pane.

The browser accepts up to 12 tabs, with a 64-step history in each pane. Folder enumeration
runs in batches and stops with a message at 100,000 entries or a 32 MiB budget for entry
structures, names, search keys and URIs. GTK and filesystem allocations are additional.
There is no background indexer. Closing the last tab exits the application.

## Change local files

New Folder and Rename require an unused name in the current folder. F2 initially selects
the name before the extension. A name conflict leaves both files unchanged. Use **F5** if
a file or a folder's contents changed since the last listing.

**Delete** asks GIO to move the selection to Trash. An unavailable Trash stops the operation.
**Shift + Delete** asks separately before permanent removal including nested contents. Both
dialogs default to Cancel. The permanent operation checks file identity, removes symbolic
links themselves and refuses to descend across mounts. Recursive removal needs Linux
`openat2` and stops at 128 levels. Cancelling a batch cannot restore items already removed.

GIO handles `smb://server/share` and `sftp://server/path` through available GVfs backends.
Use a mounted location when a service needs separate authentication. Do not put credentials
in an address. When the Trash backend is absent, the sidebar shows the home Trash.
