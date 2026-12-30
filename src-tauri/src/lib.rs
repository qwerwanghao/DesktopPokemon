use pet_core::{AppConfig, AppInfo};

#[tauri::command]
fn app_info(app: tauri::AppHandle) -> AppInfo {
    let package = app.package_info();
    let config = AppConfig::default();
    AppInfo {
        name: package.name.clone(),
        version: package.version.to_string(),
        config_version: config.config_version,
        allow_paid_fallback: config.allow_paid_fallback,
        crates: pet_agent::DOMAIN_DEPENDENCIES
            .iter()
            .copied()
            .chain([pet_agent::CRATE_NAME])
            .map(String::from)
            .collect(),
    }
}

pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![app_info])
        .run(tauri::generate_context!())
        .expect("failed to run DesktopPokemonPet");
}
