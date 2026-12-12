//! Renders the thumbnail of one STL, 3MF, OBJ, ChiTuBox project or Blender file, for eyeballing the renderer.
//!
//! cargo run -p omo-core --release --example thumbnail -- model.stl out.png

use std::path::Path;
use std::time::Instant;

use omo_core::mesh::{Bounds, Format, blend, ctp, obj, stl, threemf};
use omo_core::render::render;
use omo_core::thumbs::{SUPERSAMPLE, THUMB_SIZE, encode_png};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let [_, input, output] = args.as_slice() else {
        eprintln!("usage: thumbnail <model.stl|model.3mf|model.obj|model.ctp|model.blend> <out.png>");
        std::process::exit(2);
    };
    let data = std::fs::read(input).expect("cannot read input");
    let start = Instant::now();
    let image = match Format::from_path(Path::new(input)) {
        Some(Format::Stl) => {
            let stl = stl::parse(&data).expect("invalid STL");
            let src = stl.as_source();
            render(src, &Bounds::of(src), THUMB_SIZE, SUPERSAMPLE)
        }
        Some(Format::ThreeMf) => {
            let mesh = threemf::parse(&data).expect("invalid 3MF").mesh;
            render(&mesh, &Bounds::of(&mesh), THUMB_SIZE, SUPERSAMPLE)
        }
        Some(Format::Obj) => {
            let mesh = obj::parse(&data).expect("invalid OBJ");
            render(&mesh, &Bounds::of(&mesh), THUMB_SIZE, SUPERSAMPLE)
        }
        Some(Format::Ctp) => {
            let mesh = ctp::parse(&data).expect("invalid ChiTuBox project");
            render(&mesh, &Bounds::of(&mesh), THUMB_SIZE, SUPERSAMPLE)
        }
        Some(Format::Blend) => {
            let mesh = blend::parse(&data).expect("invalid Blender file");
            render(&mesh, &Bounds::of(&mesh), THUMB_SIZE, SUPERSAMPLE)
        }
        None => panic!("unsupported extension"),
    };
    std::fs::write(output, encode_png(&image)).expect("cannot write output");
    println!("rendered in {:?}", start.elapsed());
}
