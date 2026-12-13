use std::fs;
use std::io::{self, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
};

use crate::settings;

#[derive(Serialize, Deserialize, Default)]
pub struct Profile {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub destination: String,
    pub password: String,
    pub key_path: String,
    pub passphrase: String,
    pub fingerprint: String,
}

impl Profile {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.host.is_empty()
            || self.host.contains(char::is_whitespace)
            || self.host.contains('/')
        {
            return Err("Enter a server IP address or hostname.");
        }
        if self.port == 0 {
            return Err("Enter a port between 1 and 65535.");
        }
        if self.user.is_empty() {
            return Err("Enter the SSH username.");
        }
        if self.destination.is_empty() || self.destination.contains(['\\', '\0', '\r', '\n']) {
            return Err("Enter a Linux folder path using / separators.");
        }
        if self.key_path.is_empty() {
            if !self.passphrase.is_empty() {
                return Err("Choose a private key or clear its passphrase.");
            }
            if self.password.is_empty() {
                return Err("Enter a password, choose a private key, or provide both.");
            }
        }
        Ok(())
    }

    pub fn address(&self) -> String {
        format!(
            "{}@{}:{}  →  {}",
            self.user, self.host, self.port, self.destination
        )
    }

    pub fn load() -> io::Result<Option<Self>> {
        Self::read(&settings::deploy_file()?)
    }

    fn read(path: &Path) -> io::Result<Option<Self>> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        #[cfg(windows)]
        let bytes = dpapi(&bytes, false)?;
        Ok(Some(serde_json::from_slice(&bytes)?))
    }

    pub fn save(&self) -> io::Result<()> {
        self.write(&settings::deploy_file()?)
    }

    fn write(&self, path: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self)?;
        #[cfg(windows)]
        let bytes = dpapi(&bytes, true)?;
        let dir = path
            .parent()
            .expect("profile is inside the config directory");
        fs::create_dir_all(dir)?;
        // NamedTempFile is private (0600 on Unix); replace the previous profile in one step.
        let mut file = NamedTempFile::new_in(dir)?;
        file.write_all(&bytes)?;
        file.persist(path)?;
        Ok(())
    }

    pub fn forget() -> io::Result<()> {
        fs::remove_file(settings::deploy_file()?)
    }
}

// Protect the endpoint and pinned host key together with the credentials: changing
// the destination on disk must not redirect a saved password to another server.
#[cfg(windows)]
fn dpapi(bytes: &[u8], protect: bool) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into().map_err(io::Error::other)?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let null = std::ptr::null();
    // SAFETY: input is live and read-only throughout the call. DPAPI owns the
    // returned buffer until we copy its reported bytes and free it with LocalFree.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                null,
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                null,
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(result)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn deploy_profile_protects_secrets_and_rejects_tampering() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deploy.dat");
        let profile = Profile {
            password: "test-password".into(),
            passphrase: "key-passphrase".into(),
            fingerprint: "SHA256:pinned".into(),
            ..Profile::default()
        };
        profile.write(&path).unwrap();
        let saved = Profile::read(&path).unwrap().unwrap();
        assert_eq!(saved.password, profile.password);
        assert_eq!(saved.passphrase, profile.passphrase);
        assert_eq!(saved.fingerprint, profile.fingerprint);
        let mut bytes = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains(&profile.password));
        assert!(!String::from_utf8_lossy(&bytes).contains(&profile.passphrase));
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(&path, bytes).unwrap();
        assert!(Profile::read(&path).is_err());
    }
}
