# Pickle Pic

Open **Pickle Pic** from the application picker and press **Ctrl + O**, or select it from
**Open With** in the file manager. In **Settings → Default Apps**, choose each image type
individually. Restore the previous selection from the same page. Installing the viewer does
not edit the account's MIME defaults.

| Action | Shortcut |
| --- | --- |
| Fit, actual pixels, zoom in or out | **0**, **1**, **+** or **−**, or the scroll wheel |
| Pan a zoomed picture | Drag in view mode or use the middle button |
| Previous or next image | **Left** and **Right**, or **Page Up** and **Page Down** |
| Set as wallpaper | **Ctrl + B**, then confirm |
| Move original to Trash | **Delete**, then confirm |
| Rotate clockwise | **R** |
| Leave or enter fullscreen | **F11** |
| Switch between **Edit** and **Done** | **M** |
| Undo or redo a drawing operation | **Ctrl + Z**, **Ctrl + Shift + Z** or **Ctrl + Y** |
| Copy the flattened PNG | **Ctrl + C** |
| Copy the source file path | **Ctrl + Shift + C** |
| Save a separate PNG | **Ctrl + Shift + S** |
| Close the window | **Ctrl + W** |

## Annotate a screenshot

Select **Markup** in a saved screenshot notification, or use **Ctrl + Shift + Print** to
save a region and start drawing immediately. The original stays in `~/Pictures/Screenshots`.
For an existing picture, click the pencil marked **Edit** or press **M**.
Drag to circle a detail. Open the **Circle** menu to switch to a rectangle, arrow,
freehand pen, highlighter or **Crop**. Choose a color and set the stroke width in
original-image pixels. For text, type in the annotation box and click the picture.
Undo and redo also work after cropping or rotating.

Click **Done** (the checkmark) to hide the tools and keep your changes in the
viewer. Use **Copy** to paste them into another app or **Save As** to write a new PNG.
**Done** alone does not save a file.

**Redact** paints a solid black rectangle, including partial edge pixels. The eraser removes
annotations but keeps the redaction. Use Undo to remove it. **Highlight** is translucent and
cannot hide private information. Always share the flattened copy. The original file and earlier
clipboard entries may still contain sensitive content.

**Copy** sends a PNG to PickleDE and creates no file. The clipboard limit is 16 MiB. For larger
exports use **Save As**, which requires a new local name ending in `.png`. It never overwrites
an existing file or symbolic link. Export decodes the original again at full resolution and
refuses a changed source. Color conversion and flattening can change image metadata and color
profiles. Use a dedicated editor for color-critical work.

## Browse and manage pictures

The header can move a floating window. Hover over the title to read a long filename.
In a narrow tile, Open, Save As and Copy remain in the menu. Below 200 pixels
the pencil and checkmark appear without text. Hover for a hint or press **M**.
The fit percentage follows the space available to the picture. After the first
navigation, the status line shows the current position and number of pictures
in the folder index.

When you open a picture from Pickle File Manager or with **Ctrl + O**, you can browse
while it loads. The arrow keys, **Page Up**, **Page Down** and toolbar buttons
start from the file you just chose.

During the first folder scan the current photo can still accept edits.
If you start drawing, rotate, use Undo or Redo, or open Save As, Pic
stays on that photo. You can use the arrows again when you are ready.
The folder list stays available. Wait until you see the next photo if
that is the one you want to change.

The first navigation request indexes the current folder in filename order, skipping hidden siblings,
directories and symbolic links. It uses the file manager's ascending Name order, including
numeric sequences such as 1, 2 and 10. The file manager's active filter and custom sort apply
only to its own view. Reopen a picture to refresh the list. The viewer indexes up to
100,000 entries with an 8 MiB path budget. Rapid navigation keeps one active decode and the
latest request. JPEG and PNG decoders receive a target based on the picture area.
When only the desktop and viewer bars reduce a full-width picture, Pic can keep a whole
screen of detail for **Actual Size**. Zooming in requests more detail as needed.
For a rotated JPEG the first 32 KiB can provide an EXIF orientation hint for the decoder's
requested dimensions. The JPEG loader still applies the actual rotation. Very late metadata
can leave a scaled preview softer. Full-resolution export uses the original.
Other supported formats may need a full frame before scaling.

**Set as Wallpaper** uses the original local JPEG, PNG or WebP for both light and dark themes with
zoom fill. It needs a matching system image loader and writable background preferences. Choose
**Settings → Wallpaper → Use system wallpaper** first if a desktop override is active. Save edits
to a new PNG and reopen it before setting wallpaper. Keep that file in place. The desktop limits
wallpapers to 32 MiB, 8,192 pixels per side and 16,777,216 pixels overall.

If an image cannot open, the canvas shows its name and the error, even in fullscreen.
If the tools are open, use **Done**, **M** or **Esc** to hide them. In fullscreen,
press **Esc** once to return to the window first. Use the arrows to continue
browsing or **Ctrl + O** to choose another file. Copy, Save As, Set as Wallpaper
and Trash cannot act on the previous picture. The viewer leaves fullscreen to
show file dialogs and confirmation prompts.

**Move to Trash** closes the picture and discards unsaved edits only after confirmation and a
successful move. If the file changed or Trash is unavailable, the viewer leaves the file in place.

## Supported files and limits

PNG, JPEG, BMP, WebP and GIF open locally. GIF and animated WebP show the first frame.
Image files must be at most 64 MiB, 16,384 pixels on a side and 32 million pixels total.
The drawing history holds up to 1,024 operations with at most 65,536 sampled freehand points.
No image viewer or drawing service runs at login.
