fn main() {
    // A different S2_BUILD_TAG gives a different binary (cdhash) from the same source: the "rebuild".
    println!("cargo:rerun-if-env-changed=S2_BUILD_TAG");
    tauri_build::build()
}
