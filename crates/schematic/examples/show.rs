//! Shows a schematic: `cargo run -p rdk-schematic --example show -- FILE [OUT.png]` prints its layers
//! and, given a name, draws it from a corner there and its layers beside it, in `OUT-layers.png`.

use rdk_core::Axis;
use rdk_core::transform::Rotation;
use rdk_schematic::{image, view};
use std::path::Path;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [file, rest @ ..] = &args[..] else { anyhow::bail!("name a schematic file") };
    let v = rdk_schematic::read(Path::new(file))?.volume;
    print!("{}", view::layers(&v, &view::Options::default()));
    if let [out] = rest {
        std::fs::write(out, image::oblique(&v, Rotation::None).png())?;
        let layers = format!("{}-layers.png", out.trim_end_matches(".png"));
        std::fs::write(layers, image::sections(&v, Axis::Y, None).png())?;
    }
    Ok(())
}
