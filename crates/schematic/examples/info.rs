//! Prints what a schematic file holds: `cargo run -p rdk-schematic --example info -- FILE`.
fn main() -> anyhow::Result<()> {
    for arg in std::env::args().skip(1) {
        let s = rdk_schematic::read(std::path::Path::new(&arg))?;
        let v = &s.volume;
        println!(
            "{arg}: {:?} size {:?}, data version {}, {} blocks, {} block entities",
            s.name,
            v.area.size(),
            s.data_version,
            v.count_solid(),
            v.block_entities.len()
        );
        for (st, n) in v.counts().into_iter().take(12) {
            println!("  {n:6} {st}");
        }
    }
    Ok(())
}
