use resvg::{tiny_skia, usvg};
use std::{env, fs, path::PathBuf};

fn main() {
    // Rasterize the bundled illustrations once. No SVG engine or font database runs in the compositor.
    let output = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for name in ["nightfall", "daybreak"] {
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
        pixels.save_png(output.join(format!("{name}.png"))).unwrap();
    }
}
