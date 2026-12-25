fn main() {
    // The app's own commands, each gated by a permission (allow-<name>) so the
    // capabilities can hand the map page only the three it needs.
    let commands = &["known_vaults", "config_path", "create_config", "back_to_map", "open_config", "show_config", "change_folder"];
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(tauri_build::AppManifest::new().commands(commands)))
        .expect("tauri build script failed");
}
