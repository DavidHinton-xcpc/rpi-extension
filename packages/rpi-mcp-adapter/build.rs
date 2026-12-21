fn main() {
    // The companion build uses the unreleased live SDK. The regular workspace
    // stays on its pinned SDK until that version ships.
    println!("cargo:rustc-check-cfg=cfg(rpi_live_tools)");
}
