use std::path::Path;

fn main() {
    // Tauri needs this folder to compile; without a UI build, `cargo test` gets a placeholder.
    let dist = Path::new("../ui/dist");
    if !dist.join("index.html").exists() {
        std::fs::create_dir_all(dist).expect("create ui/dist");
        std::fs::write(
            dist.join("index.html"),
            "<!doctype html><title>layoutfix</title>Run: npm --prefix ui run build",
        )
        .expect("write the placeholder page");
    }
    // Written by scripts/licenses.mjs before bundling; Tauri wants it to exist for every build.
    if !Path::new("licenses.txt").exists() {
        std::fs::write("licenses.txt", "Run: node scripts/licenses.mjs\n")
            .expect("write licenses.txt");
    }
    println!("cargo:rerun-if-changed=../ui/dist");
    let commands = &["load", "save", "set_autostart", "preview", "record_hotkeys"];
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(commands)),
    )
    .expect("tauri build script");
}
