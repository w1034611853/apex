use std::path::PathBuf;
fn main() {
    let maps = PathBuf::from("../../packs/s2026-ranked/maps");
    println!("cargo:rerun-if-changed={}", maps.display());
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    for name in ["storm_point", "e_district", "worlds_edge"] {
        let src = maps.join(format!("{name}.png"));
        let dst = out.join(format!("{name}.jpg"));
        if src.exists() {
            image::open(src)
                .unwrap()
                .thumbnail(1536, 1536)
                .to_rgb8()
                .save(dst)
                .unwrap();
        } else {
            std::fs::write(dst, []).unwrap();
        }
    }
}
