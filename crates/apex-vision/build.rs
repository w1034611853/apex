use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=../../packs/ocr/ppocr_v5_mobile_rec.packed.bin");
    println!("cargo:rerun-if-env-changed=APEX_VISION_DISABLE_EMBEDDED_OCR");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("ppocr_v5_mobile_rec.packed.bin");
    let source = PathBuf::from("../../packs/ocr/ppocr_v5_mobile_rec.packed.bin");
    if source.is_file() && env::var_os("APEX_VISION_DISABLE_EMBEDDED_OCR").is_none() {
        fs::copy(source, &out).unwrap();
    } else {
        fs::write(out, []).unwrap();
    }
}
