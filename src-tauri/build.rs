fn main() {
    // tauri_build watches only the config files, so a swapped icon image
    // would not be embedded in the exe again without this.
    println!("cargo:rerun-if-changed=icons");
    tauri_build::build()
}
