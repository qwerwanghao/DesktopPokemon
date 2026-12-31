#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args().any(|arg| arg == "--uninstall-purge-credentials") {
        #[cfg(windows)]
        {
            let store = pet_security::SecretStore::new(std::sync::Arc::new(
                pet_platform::Win32PlatformAdapter::default(),
            ));
            let code = if store.purge_all_app_secrets().is_ok() {
                0
            } else {
                1
            };
            std::process::exit(code);
        }
        #[cfg(not(windows))]
        std::process::exit(0);
    }
    desktop_pokemon_pet::run();
}
