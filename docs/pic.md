# Pickle Pic

Open **Pickle Pic** from the application picker and press **Ctrl + O**, or select it from
**Open With** in the file manager. In **Settings → Default Apps**, choose each image type
individually. Restore the previous selection from the same page. Installing the viewer does
not edit the account's MIME defaults.

| Action | Shortcut |
| --- | --- |
| Fit, actual pixels, zoom in or out | **0**, **1**, **+** or **−**, or the scroll wheel |
| Pan a zoomed picture | Drag in view mode or use the middle button |
| Rotate clockwise | **R** |
| Leave or enter fullscreen | **F11** |
| Toggle drawing tools | **M** |
| Undo or redo a drawing operation | **Ctrl + Z**, **Ctrl + Shift + Z** or **Ctrl + Y** |
| Copy the flattened PNG | **Ctrl + C** |
| Copy the source file path | **Ctrl + Shift + C** |
| Save a separate PNG | **Ctrl + Shift + S** |
| Close the window | **Ctrl + W** |

## Annotate a screenshot

Choose **Markup**, then drag to circle a detail. Use the tool menu to draw a rectangle, arrow,
freehand stroke or highlight. Choose the stroke color and set its width in original-image pixels.
For text, type in the annotation box and click the picture. **Done** hides the tools without
losing the drawing. Cropping and rotating also work through the undo list.

**Redact** paints a solid black rectangle, including partial edge pixels. The eraser removes
annotations but keeps the redaction. Use Undo to remove it. **Highlight** is translucent and
cannot hide private information. Always share the flattened copy. The original file and earlier
clipboard entries may still contain sensitive content.

**Copy** sends a PNG to PickleDE and creates no file. The clipboard limit is 16 MiB. For larger
exports use **Save As**, which requires a new local name ending in `.png`. It never overwrites
an existing file or symbolic link. Export decodes the original again at full resolution and
refuses a changed source. Color conversion and flattening can change image metadata and color
profiles. Use a dedicated editor for color-critical work.

## Supported files and limits

PNG, JPEG, BMP, WebP and GIF open locally. GIF and animated WebP show the first frame.
Image files must be at most 64 MiB, 16,384 pixels on a side and 32 million pixels total.
The drawing history holds up to 1,024 operations with at most 65,536 sampled freehand points.
No image viewer or drawing service runs at login.
