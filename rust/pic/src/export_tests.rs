use super::*;
use crate::shapes::Tool;
use gtk::gdk_pixbuf::{Colorspace, Pixbuf, PixbufLoader};
use gtk::prelude::*;
use std::{fs, path::PathBuf};

fn sample(dir: &Path, alpha: bool) -> (PathBuf, Stamp) {
    let path = dir.join("original.png");
    let image = Pixbuf::new(Colorspace::Rgb, alpha, 8, 120, 90).unwrap();
    image.fill(0xff008080);
    image
        .savev(&path, "png", &[("tEXt::Comment", "Private comment")])
        .unwrap();
    let stamp = fs::metadata(&path).unwrap().into();
    (path, stamp)
}

fn open(data: &[u8]) -> Pixbuf {
    let loader = PixbufLoader::with_type("png").unwrap();
    loader.write(data).unwrap();
    loader.close().unwrap();
    loader.pixbuf().unwrap().add_alpha(false, 0, 0, 0).unwrap()
}

fn op(tool: Tool) -> Mark {
    let mut mark = Mark::new(tool, (12., 15.), 4., [240, 147, 43]);
    mark.update((92., 65.));
    mark
}

fn pixel(pixbuf: &Pixbuf, x: usize, y: usize) -> [u8; 4] {
    let start = y * pixbuf.rowstride() as usize + x * 4;
    pixbuf.read_pixel_bytes()[start..start + 4]
        .try_into()
        .unwrap()
}

#[test]
fn opaque_redaction_stays_flattened_even_across_an_eraser_and_uneven_edges() {
    let temp = tempfile::tempdir().unwrap();
    for alpha in [false, true] {
        let (path, stamp) = sample(temp.path(), alpha);
        let original = fs::read(&path).unwrap();
        let mut mask = op(Tool::Redact);
        mask.from = (91.1, 64.1);
        mask.to = (12.9, 15.8);
        for operations in [
            vec![mask.clone()],
            vec![mask.clone(), op(Tool::Eraser), op(Tool::Highlight)],
        ] {
            let png = flatten(&path, stamp, &operations).unwrap();
            let image = open(&png);
            for x in 12..92 {
                for y in 15..65 {
                    assert_eq!(pixel(&image, x, y), [0, 0, 0, 255]);
                }
            }
            assert_eq!(pixel(&image, 11, 15)[0], 255);
            assert_eq!(pixel(&image, 92, 65)[3], if alpha { 128 } else { 255 });
            assert!(!png.windows(15).any(|b| b == b"Private comment"));
            assert!(image.option("tEXt::Comment").is_none());
            assert_eq!(fs::read(&path).unwrap(), original);
        }
    }
}

#[test]
fn crop_and_rotation_transform_both_source_and_annotations() {
    let temp = tempfile::tempdir().unwrap();
    let (path, stamp) = sample(temp.path(), true);
    let mut mask = op(Tool::Redact);
    mask.to = (20., 23.);
    let marks = [mask, op(Tool::Crop), op(Tool::Rotate)];
    let image = open(&flatten(&path, stamp, &marks).unwrap());
    assert_eq!((image.width(), image.height()), (50, 80));
    assert_eq!(pixel(&image, 49, 0), [0, 0, 0, 255]);
    assert_eq!(pixel(&image, 42, 7), [0, 0, 0, 255]);
    assert_eq!(pixel(&image, 41, 7)[3], 128);
    let layout = Layout::after((120, 90), &marks);
    let view = layout.view((100, 120), Some(2.), (900., 800.));
    assert_eq!(view.pan, (0., 20.));
    let pt = view.image_point((100., 0.));
    assert!((pt.0 - 12.).abs() < 1e-6 && (pt.1 - 15.).abs() < 1e-6);
}

#[test]
fn strokes_text_highlighter_and_eraser_leave_the_original_alone() {
    let temp = tempfile::tempdir().unwrap();
    let (path, stamp) = sample(temp.path(), false);
    let reference = open(&flatten(&path, stamp, &[]).unwrap()).read_pixel_bytes();
    for tool in [
        Tool::Circle,
        Tool::Rectangle,
        Tool::Arrow,
        Tool::Highlight,
        Tool::Text,
        Tool::Pen,
    ] {
        let mut mark = op(tool);
        mark.text = "相片 · 42".into();
        let image = open(&flatten(&path, stamp, &[mark]).unwrap());
        assert!(
            image.read_pixel_bytes() != reference,
            "{tool:?} was not rendered"
        );
    }
    let cleared = open(&flatten(&path, stamp, &[op(Tool::Pen), op(Tool::Eraser)]).unwrap());
    assert!(cleared.read_pixel_bytes() == reference);
    let mut stroke = op(Tool::Pen);
    for n in 1..15000 {
        stroke.update((n as f64, 4.));
    }
    assert_eq!(stroke.points.len(), 8192);
    assert!(std::mem::size_of::<Mark>() * 100 < 1 << 20);
}

#[test]
fn saving_requires_a_new_name_and_consistent_source() {
    let temp = tempfile::tempdir().unwrap();
    let (path, stamp) = sample(temp.path(), true);
    let original = fs::read(&path).unwrap();
    let edited = flatten(&path, stamp, &[op(Tool::Redact)]).unwrap();
    assert!(save(&path, &edited).is_err());
    let link = temp.path().join("link.png");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(save(&link, &edited).is_err());
    assert!(save(&temp.path().join("album.jpeg"), &edited).is_err());
    let destination = temp.path().join("copy.PNG");
    save(&destination, &edited).unwrap();
    assert_eq!(fs::read(destination).unwrap(), edited);
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::write(&path, edited).unwrap();
    assert!(flatten(&path, stamp, &[op(Tool::Circle)]).is_err());
}
