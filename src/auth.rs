//! Persistent web credentials. Only the PHC hash is stored on disk.
use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use rand_core::OsRng;
use std::{
    error::Error,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MAX_PASSWORD: usize = 128;

pub(crate) fn path() -> PathBuf {
    if let Some(path) = std::env::var_os("ZWO_AUTH_CONFIG") {
        return path.into();
    }
    crate::runtime::config_path("ZWO_VIDEO_CONFIG", "video.toml").with_file_name("auth.phc")
}
fn valid(password: &[u8]) -> bool {
    (8..=MAX_PASSWORD).contains(&password.len()) && password.iter().all(u8::is_ascii_graphic)
}
fn hash(password: &[u8]) -> Result<String> {
    if !valid(password) {
        return Err("Password must contain 8–128 printable non-space ASCII characters".into());
    }
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password, &salt)
        .map(|h| h.to_string())
        .map_err(|_| "Cannot hash password".into())
}
fn persist(path: &Path, hash: &str) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    writeln!(tmp, "{hash}")?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

pub(crate) struct AuthStore {
    path: PathBuf,
    hash: String,
}
impl AuthStore {
    pub(crate) fn load(
        path: PathBuf,
        local: bool,
        bootstrap: Option<String>,
    ) -> Result<Option<Self>> {
        let hash = match fs::read_to_string(&path) {
            Ok(text) => {
                let text = text.trim();
                let parsed = PasswordHash::new(text)
                    .map_err(|_| "Invalid stored password hash; use reset-password offline")?;
                if parsed.algorithm.as_str() != "argon2id"
                    || parsed.hash.is_none()
                    || parsed.salt.is_none()
                {
                    return Err("Invalid stored Argon2id hash; use reset-password offline".into());
                }
                text.to_owned()
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let Some(password) = bootstrap else {
                    return if local {
                        Ok(None)
                    } else {
                        Err("Remote control requires an initialized password (ZWO_WEB_PASSWORD or reset-password)".into())
                    };
                };
                let encoded = hash(password.as_bytes())?;
                persist(&path, &encoded)?;
                println!("Web password hash initialized: {}", path.display());
                encoded
            }
            Err(e) => return Err(e.into()),
        };
        Ok(Some(Self { path, hash }))
    }
    pub(crate) fn verify(&self, password: &[u8]) -> bool {
        valid(password)
            && PasswordHash::new(&self.hash)
                .is_ok_and(|hash| Argon2::default().verify_password(password, &hash).is_ok())
    }
    pub(crate) fn change(
        &mut self,
        current: &[u8],
        new: &[u8],
        confirmation: &[u8],
    ) -> std::result::Result<(), &'static str> {
        if !self.verify(current) {
            return Err("securityWrongPassword");
        }
        if !valid(new) {
            return Err("securityInvalidPassword");
        }
        if new != confirmation {
            return Err("securityMismatch");
        }
        if current == new {
            return Err("securitySamePassword");
        }
        let encoded = hash(new).map_err(|_| "securitySaveFailed")?;
        persist(&self.path, &encoded).map_err(|_| "securitySaveFailed")?;
        self.hash = encoded;
        Ok(())
    }
}

pub(crate) fn reset_password() -> Result<()> {
    let password = rpassword::prompt_password("New web password: ")?;
    let confirm = rpassword::prompt_password("Confirm web password: ")?;
    if password != confirm {
        return Err("Passwords differ".into());
    }
    persist(&path(), &hash(password.as_bytes())?)?;
    println!("Web password hash saved. Start the service again.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migration_change_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("auth.phc");
        let mut a = AuthStore::load(p.clone(), false, Some("old-password".into()))
            .unwrap()
            .unwrap();
        assert!(a.verify(b"old-password"));
        assert!(!a.verify(b"wrong-password"));
        assert!(
            a.change(b"old-password", b"new-password", b"different")
                .is_err()
        );
        a.change(b"old-password", b"new-password", b"new-password")
            .unwrap();
        assert!(!a.verify(b"old-password"));
        assert!(a.verify(b"new-password"));
        let disk = fs::read_to_string(&p).unwrap();
        assert!(disk.starts_with("$argon2id$"));
        assert!(!disk.contains("new-password"));
        let b = AuthStore::load(p.clone(), false, Some("old-password".into()))
            .unwrap()
            .unwrap();
        assert!(b.verify(b"new-password"));
        assert!(!b.verify(b"old-password"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
    #[test]
    fn no_auth_only_local_and_corrupt_file_fails_closed() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("auth.phc");
        assert!(AuthStore::load(p.clone(), true, None).unwrap().is_none());
        assert!(AuthStore::load(p.clone(), false, None).is_err());
        fs::write(&p, "bad hash").unwrap();
        assert!(AuthStore::load(p, true, Some("old-password".into())).is_err());
    }
}
