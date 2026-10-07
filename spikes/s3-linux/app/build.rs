fn main() {
    // The pages are embedded at compile time: rebuild when anything under ui/ changes
    // (e.g. the ported skins page dropped over ui/skins.html).
    println!("cargo:rerun-if-changed=../ui");
    tauri_build::build()
}
