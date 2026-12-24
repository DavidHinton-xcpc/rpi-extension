fn main() {
    println!("cargo:rustc-check-cfg=cfg(rpi_loadout)");
}
