use std::{env, fs, path::PathBuf};

fn main() {
    if env::var_os("CARGO_FEATURE_EASY_TIER").is_none() {
        return;
    }
    println!("cargo:rerun-if-env-changed=RPI_NODE_BUILTIN_EASYTIER");
    let output =
        PathBuf::from(env::var_os("OUT_DIR").expect("Cargo OUT_DIR")).join("easytier-ffi.bin");
    if let Some(source) = env::var_os("RPI_NODE_BUILTIN_EASYTIER") {
        println!(
            "cargo:rerun-if-changed={}",
            PathBuf::from(&source).display()
        );
        fs::copy(source, output).expect("embed EasyTier SDK library");
    } else {
        fs::write(output, []).expect("write empty EasyTier SDK artifact");
    }
}
