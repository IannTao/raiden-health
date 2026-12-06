//! Per-run asset cache for the validated avatar.
//!
//! Bevy's asset server loads files relative to a configured asset root. User
//! models can live anywhere on disk, so the app validates the file first and
//! copies the bytes into this cache. Every activation gets a fresh file name,
//! which forces Bevy to reload the scene instead of reusing a cached handle.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Directory under the user's local application data folder.
const CACHE_DIR_NAME: &str = "avatar-cache";

/// Owns the cache directory and hands out unique relative file names.
#[derive(Debug, Clone)]
pub struct AvatarAssetCache {
    directory: PathBuf,
    counter: u64,
}

impl AvatarAssetCache {
    /// Creates (or reuses) the cache, removing stale glTF files from earlier
    /// runs. Returns `None` only when no writable location exists, in which
    /// case the app still starts and reports the problem on the demo screen.
    pub fn prepare() -> Option<Self> {
        let mut candidates = Vec::new();
        if let Some(root) = user_data_root() {
            candidates.push(root.join("raiden-health").join(CACHE_DIR_NAME));
        }
        candidates.push(
            std::env::temp_dir()
                .join("raiden-health")
                .join(CACHE_DIR_NAME),
        );
        candidates.push(
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(".raiden-health-avatar-cache"),
        );

        for directory in candidates {
            let display = cache_dir_display(&directory);
            match Self::prepare_at(directory) {
                Ok(cache) => return Some(cache),
                Err(error) => {
                    eprintln!("无法使用角色缓存目录 {display}：{error}");
                }
            }
        }
        None
    }

    fn prepare_at(directory: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&directory)?;
        cleanup_stale_files(&directory)?;
        Ok(Self {
            directory,
            counter: 0,
        })
    }

    /// Builds a cache rooted at an explicit directory. Used by tests.
    #[cfg(test)]
    pub fn new_at(directory: impl Into<PathBuf>) -> io::Result<Self> {
        Self::prepare_at(directory.into())
    }

    /// The asset root as a lossy string for `AssetPlugin::file_path`.
    pub fn asset_root_string(&self) -> String {
        self.directory.to_string_lossy().into_owned()
    }

    /// Writes `bytes` under a fresh name and returns the relative asset path.
    pub fn write(&mut self, bytes: &[u8]) -> io::Result<String> {
        self.counter = self.counter.saturating_add(1);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis())
            .unwrap_or_default();
        let name = format!("avatar-{stamp}-{}.glb", self.counter);
        fs::write(self.directory.join(&name), bytes)?;
        Ok(name)
    }

    /// Removes a file previously returned by [`Self::write`].
    ///
    /// Unknown names are ignored so this cannot delete unrelated files.
    pub fn remove(&self, name: &str) {
        if name.starts_with("avatar-") && name.ends_with(".glb") && !name.contains(['/', '\\']) {
            let _ = fs::remove_file(self.directory.join(name));
        }
    }
}

fn cache_dir_display(path: &Path) -> String {
    path.display().to_string()
}

fn cleanup_stale_files(directory: &Path) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        let is_avatar = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("avatar-") && name.ends_with(".glb"));
        if is_avatar {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}

fn user_data_root() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("LOCALAPPDATA"))
            .map(PathBuf::from)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn writes_unique_asset_names_and_removes_stale_files() {
        let directory = tempdir().unwrap();
        let mut cache = AvatarAssetCache::new_at(directory.path()).unwrap();
        let first = cache.write(b"one").unwrap();
        let second = cache.write(b"two").unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(directory.path().join(&first)).unwrap(), b"one");
        assert_eq!(fs::read(directory.path().join(&second)).unwrap(), b"two");

        fs::write(directory.path().join("avatar-stale.glb"), b"old").unwrap();
        fs::write(directory.path().join("keep.txt"), b"keep").unwrap();
        let _fresh = AvatarAssetCache::new_at(directory.path()).unwrap();
        assert!(!directory.path().join("avatar-stale.glb").exists());
        assert!(!directory.path().join(&first).exists());
        assert!(directory.path().join("keep.txt").exists());
    }

    #[test]
    fn remove_only_deletes_avatar_cache_files() {
        let directory = tempdir().unwrap();
        let mut cache = AvatarAssetCache::new_at(directory.path()).unwrap();
        let name = cache.write(b"model").unwrap();
        cache.remove(&name);
        assert!(!directory.path().join(&name).exists());

        fs::write(directory.path().join("keep.txt"), b"keep").unwrap();
        cache.remove("keep.txt");
        assert!(directory.path().join("keep.txt").exists());
    }

    #[test]
    fn asset_root_is_absolute_when_created_from_an_absolute_directory() {
        let directory = tempdir().unwrap();
        let cache = AvatarAssetCache::new_at(directory.path()).unwrap();
        assert_eq!(
            cache.asset_root_string(),
            directory.path().to_string_lossy()
        );
    }
}
