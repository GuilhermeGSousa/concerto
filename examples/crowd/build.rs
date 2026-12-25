//! Tells the example whether `model/` holds a trained model, so it builds without one.

use std::path::Path;

const FILES: [&str; 4] = [
    "decompressor.onnx",
    "stepper.onnx",
    "projector.onnx",
    "model.toml",
];

fn main() {
    println!("cargo::rustc-check-cfg=cfg(trained)");
    println!("cargo::rerun-if-changed=model");
    let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("model");
    if FILES.iter().all(|file| model.join(file).is_file()) {
        println!("cargo::rustc-cfg=trained");
    }
}
