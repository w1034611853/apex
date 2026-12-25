use std::{fs, path::PathBuf};
fn main() {
    let root = "../../templates/apex";
    println!("cargo:rerun-if-changed={root}");
    let mut code = String::from("&[");
    for kind in ["scene", "icons"] {
        for entry in fs::read_dir(format!("{root}/{kind}")).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                let name = path.file_name().unwrap().to_str().unwrap();
                code.push_str(&format!(
                    "(\"{kind}/{name}\",include_bytes!({:?}) as &[u8]),",
                    path.canonicalize().unwrap()
                ));
            }
        }
    }
    fs::write(
        PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("assets.rs"),
        code + "]",
    )
    .unwrap();
}
