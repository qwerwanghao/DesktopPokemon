use super::Win32PlatformAdapter;
use crate::{
    secrets::{validate_target, validate_write},
    DpapiSmokeResult, PlatformError, SecretBackend,
};
use std::{ptr, slice};
use windows::{
    core::{w, HSTRING, PWSTR},
    Win32::{Foundation::ERROR_NOT_FOUND, Security::Credentials::*},
};
use zeroize::{Zeroize, Zeroizing};

// CredReadW owns one record, CredEnumerateW owns an entire pointer array and
// all its records in one allocation. Wipe every blob before the single CredFree.
enum Allocation {
    Single(*mut CREDENTIALW),
    List(*mut *mut CREDENTIALW, usize),
}
impl Allocation {
    fn records(&self) -> &[*mut CREDENTIALW] {
        match self {
            Self::Single(p) => slice::from_ref(p),
            // SAFETY: constructed only on successful enumeration, valid until drop.
            Self::List(p, n) => unsafe { slice::from_raw_parts(*p, *n) },
        }
    }
}
impl Drop for Allocation {
    fn drop(&mut self) {
        // SAFETY: no borrowed blob outlives its containing WinCred allocation.
        unsafe {
            for &p in self.records() {
                let c = &*p;
                if !c.CredentialBlob.is_null() {
                    slice::from_raw_parts_mut(c.CredentialBlob, c.CredentialBlobSize as usize)
                        .zeroize();
                }
            }
            CredFree(match self {
                Self::Single(p) => p.cast(),
                Self::List(p, _) => p.cast(),
            });
        }
    }
}

fn write(target: &str, secret: &[u8], persist: CRED_PERSIST) -> Result<(), PlatformError> {
    validate_write(target, secret)?;
    let mut name: Vec<_> = target.encode_utf16().chain([0]).collect();
    let mut bytes = Zeroizing::new(secret.to_vec());
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_mut_ptr()),
        CredentialBlob: bytes.as_mut_ptr(),
        CredentialBlobSize: bytes.len() as u32,
        Persist: persist,
        ..Default::default()
    };
    // SAFETY: both backing buffers remain live through the synchronous call.
    unsafe { CredWriteW(&credential, 0)? };
    Ok(())
}

impl SecretBackend for Win32PlatformAdapter {
    fn write_secret(&self, target: &str, secret: &[u8]) -> Result<(), PlatformError> {
        // Credential Manager protects the current user's generic credential via
        // DPAPI. LOCAL_MACHINE persists across that user's logons on this PC
        // only, with no domain controller, machine-wide sharing or elevation.
        write(target, secret, CRED_PERSIST_LOCAL_MACHINE)
    }

    fn read_secret(&self, target: &str) -> Result<Option<Vec<u8>>, PlatformError> {
        validate_target(target, false)?;
        let mut p = ptr::null_mut();
        // SAFETY: copy the blob only while the returned allocation is alive.
        unsafe {
            match CredReadW(&HSTRING::from(target), CRED_TYPE_GENERIC, None, &mut p) {
                Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(None),
                Err(e) => Err(e.into()),
                Ok(()) => {
                    let _allocation = Allocation::Single(p);
                    let c = &*p;
                    if c.CredentialBlob.is_null() || c.CredentialBlobSize == 0 {
                        return Err(PlatformError::OsFailure("empty credential".into()));
                    }
                    Ok(Some(
                        slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize)
                            .to_vec(),
                    ))
                }
            }
        }
    }
    fn delete_secret(&self, target: &str) -> Result<bool, PlatformError> {
        validate_target(target, false)?;
        match unsafe { CredDeleteW(&HSTRING::from(target), CRED_TYPE_GENERIC, None) } {
            Ok(()) => Ok(true),
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    fn list_secret_targets(&self, prefix: &str) -> Result<Vec<String>, PlatformError> {
        validate_target(prefix, true)?;
        let mut p = ptr::null_mut();
        let mut count = 0;
        let mut names = Vec::new();
        // SAFETY: fixed non-null filter. WinCred owns the array and its strings.
        unsafe {
            match CredEnumerateW(w!("DesktopPokemon/*"), None, &mut count, &mut p) {
                Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(names),
                Err(e) => return Err(e.into()),
                Ok(()) => {}
            }
            let allocation = Allocation::List(p, count as usize);
            for &record in allocation.records() {
                if (*record).Type != CRED_TYPE_GENERIC {
                    continue;
                }
                let name = (*record)
                    .TargetName
                    .to_string()
                    .map_err(|_| PlatformError::OsFailure("invalid credential name".into()))?;
                validate_target(&name, false)?;
                if name
                    .get(..prefix.len())
                    .is_some_and(|part| part.eq_ignore_ascii_case(prefix))
                {
                    names.push(name);
                }
            }
        }
        names.sort_by_key(|s| s.to_ascii_lowercase());
        Ok(names)
    }
}

pub(super) fn migrate_legacy_credentials() -> Result<usize, PlatformError> {
    let filter = HSTRING::from(format!("{}*", crate::secrets::LEGACY_SECRET_PREFIX));
    let mut p = ptr::null_mut();
    let mut count = 0;
    let mut copied = 0;
    // SAFETY: WinCred owns the returned list and blobs; Allocation zeroizes blobs on drop.
    unsafe {
        match CredEnumerateW(&filter, None, &mut count, &mut p) {
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => return Ok(0),
            Err(e) => return Err(e.into()),
            Ok(()) => {}
        }
        let allocation = Allocation::List(p, count as usize);
        let store = Win32PlatformAdapter::default();
        for &record in allocation.records() {
            let cred = &*record;
            if cred.Type != CRED_TYPE_GENERIC
                || cred.CredentialBlob.is_null()
                || cred.CredentialBlobSize == 0
            {
                continue;
            }
            let Ok(name) = cred.TargetName.to_string() else {
                continue;
            };
            let Some(rest) = name.strip_prefix(crate::secrets::LEGACY_SECRET_PREFIX) else {
                continue;
            };
            if rest.is_empty() || rest.eq_ignore_ascii_case("m1_smoke_probe") {
                continue;
            }
            let new_target = format!("{}{rest}", crate::secrets::SECRET_PREFIX);
            if validate_target(&new_target, false).is_err() {
                continue;
            }
            if store.read_secret(&new_target)?.is_some() {
                continue;
            }
            let blob = Zeroizing::new(
                slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize)
                    .to_vec(),
            );
            if write(&new_target, &blob, CRED_PERSIST_LOCAL_MACHINE).is_ok() {
                copied += 1;
            }
        }
    }
    Ok(copied)
}

pub(super) fn smoke(store: &Win32PlatformAdapter) -> Result<DpapiSmokeResult, PlatformError> {
    static GUARD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = GUARD
        .lock()
        .map_err(|e| PlatformError::OsFailure(e.to_string()))?;
    const TARGET: &str = "DesktopPokemon/m1_smoke_probe";
    if let Some(existing) = store.read_secret(TARGET)? {
        drop(Zeroizing::new(existing));
        return Err(PlatformError::OsFailure(
            "smoke target already exists".into(),
        ));
    }
    let marker = format!(
        "m1-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
    );
    write(TARGET, marker.as_bytes(), CRED_PERSIST_SESSION)?;
    let read = store.read_secret(TARGET).map(|v| v.map(Zeroizing::new));
    // Cleanup even when reading fails.
    if !store.delete_secret(TARGET)? || !read?.is_some_and(|v| v.as_slice() == marker.as_bytes()) {
        return Err(PlatformError::OsFailure(
            "credential probe or cleanup failed".into(),
        ));
    }
    Ok(DpapiSmokeResult {
        target: TARGET,
        matched: true,
        deleted: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires interactive Windows 11 credential manager"]
    fn persistent_crud() -> Result<(), PlatformError> {
        let store = Win32PlatformAdapter::default();
        let target = format!(
            "DesktopPokemon/m4_test/{:x}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        assert!(store.read_secret(&target)?.is_none());
        store.write_secret(&target, b"marker")?;
        let read = store.read_secret(&target);
        let listed = store.list_secret_targets("DesktopPokemon/m4_test/");
        assert!(store.delete_secret(&target)?);
        assert!(listed?.contains(&target));
        assert!(read?.is_some_and(|v| v == b"marker"));
        assert!(!store.delete_secret(&target)?);
        Ok(())
    }
}
