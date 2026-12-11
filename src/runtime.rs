//! Locate sidecar dependencies independently of the working directory.
use std::path::{Path, PathBuf};

fn portable_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let root = exe.parent()?;
    root.join("runtime").is_dir().then(|| root.to_path_buf())
}

fn existing_sidecar(root: &Path, name: &str) -> Option<PathBuf> {
    let path = root.join("runtime").join(name);
    path.is_file().then_some(path)
}

pub(crate) fn sdk_path() -> PathBuf {
    if let Some(path) = std::env::var_os("ZWO_SDK") {
        return path.into();
    }
    #[cfg(target_os = "macos")]
    let (name, development) = (
        "libASICamera2.dylib",
        "vendor/zwo/macos-arm64/libASICamera2.dylib",
    );
    #[cfg(target_os = "linux")]
    let (name, development) = (
        "libASICamera2.so",
        "vendor/zwo/linux-arm64/libASICamera2.so",
    );
    #[cfg(target_os = "windows")]
    let (name, development) = ("ASICamera2.dll", "vendor/zwo/windows-amd64/ASICamera2.dll");

    if let Some(root) = portable_root() {
        return root.join("runtime").join(name);
    }
    PathBuf::from(development)
}

pub(crate) fn tool_path(variable: &str, name: &str) -> PathBuf {
    if let Some(path) = std::env::var_os(variable) {
        return path.into();
    }
    let filename = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    if let Some(path) = portable_root().and_then(|root| existing_sidecar(&root, &filename)) {
        return path;
    }
    PathBuf::from(filename)
}

pub(crate) fn config_path(variable: &str, filename: &str) -> PathBuf {
    if let Some(path) = std::env::var_os(variable) {
        return path.into();
    }
    portable_root().map_or_else(|| PathBuf::from(filename), |root| root.join(filename))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_only_existing_runtime_files() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir(root.path().join("runtime")).unwrap();
        assert!(existing_sidecar(root.path(), "ffmpeg").is_none());
        let file = root.path().join("runtime/ffmpeg");
        std::fs::write(&file, b"test").unwrap();
        assert_eq!(existing_sidecar(root.path(), "ffmpeg"), Some(file));
    }
}
