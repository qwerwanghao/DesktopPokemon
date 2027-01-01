#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if std::env::args().any(|arg| arg == "--uninstall-purge-credentials") {
        #[cfg(windows)]
        {
            use pet_platform::{SecretBackend, SECRET_PREFIX};
            let backend = pet_platform::Win32PlatformAdapter::default();
            let ok = (|| -> Result<(), pet_platform::PlatformError> {
                for name in backend.list_secret_targets(SECRET_PREFIX)? {
                    if !name.starts_with(SECRET_PREFIX) {
                        return Err(pet_platform::PlatformError::OsFailure(
                            "invalid secret namespace".into(),
                        ));
                    }
                    let _ = backend.delete_secret(&name)?;
                }
                if !backend.list_secret_targets(SECRET_PREFIX)?.is_empty() {
                    return Err(pet_platform::PlatformError::OsFailure(
                        "incomplete credential purge".into(),
                    ));
                }
                Ok(())
            })()
            .is_ok();
            std::process::exit(if ok { 0 } else { 1 });
        }
        #[cfg(not(windows))]
        std::process::exit(0);
    }
    desktop_pokemon::run();
}
