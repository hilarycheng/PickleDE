use resvg::{tiny_skia, usvg};
use std::{env, fs, path::PathBuf};

fn main() {
    // Rasterize the bundled illustrations once. No SVG engine or font database runs in the compositor.
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for name in [
        "nightfall",
        "daybreak",
        "starlight",
        "milkyway",
        "aurora",
        "moonlight",
        "chillhills",
        "oceanbreeze",
    ] {
        let path = format!("session/{name}.svg");
        println!("cargo:rerun-if-changed={path}");
        let scene =
            usvg::Tree::from_data(&fs::read(path).unwrap(), &usvg::Options::default()).unwrap();
        let size = scene.size().to_int_size();
        assert_eq!((size.width(), size.height()), (1920, 1080));
        let mut pixels = tiny_skia::Pixmap::new(size.width(), size.height()).unwrap();
        resvg::render(
            &scene,
            tiny_skia::Transform::default(),
            &mut pixels.as_mut(),
        );
        // The illustrations are opaque. Omit alpha throughout decoding and display.
        let mut rgb = Vec::with_capacity(pixels.data().len() / 4 * 3);
        for pixel in pixels.data().chunks_exact(4) {
            assert_eq!(pixel[3], 255);
            rgb.extend_from_slice(&pixel[..3]);
        }
        let file = fs::File::create(output.join(format!("{name}.png"))).unwrap();
        let mut encoder = png::Encoder::new(file, size.width(), size.height());
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&rgb).unwrap();
        writer.finish().unwrap();
    }
}
