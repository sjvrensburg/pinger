//! Files, on the desktop and in a browser (Q329, `docs/web.md`).
//!
//! The game reads its tunables, texts, sounds and clips synchronously while
//! it starts. On the desktop that is `std::fs`. A browser has no file system,
//! so there:
//!
//! * **shipped files**: the page (`web/index.html`) fetches them before it
//!   starts the game and keeps them in `globalThis.pingerFiles` (path →
//!   bytes); [`read`] and [`is_file`] look there. Bevy's asset server
//!   (shaders, fonts, pictures) fetches its own over HTTP.
//! * **the player's files** (settings, campaign save): [`read_user`] and
//!   [`write_user`] keep them in the page's `localStorage`, under the same
//!   relative path ([`USER_DIR`]).

use std::io;
use std::path::{Path, PathBuf};

/// The player's directory in a browser: the prefix of the `localStorage` keys.
pub const USER_DIR: &str = "pinger";

/// The directory that holds `assets/`.
pub fn base_path() -> PathBuf {
    #[cfg(not(target_arch = "wasm32"))]
    return bevy::asset::io::file::FileAssetReader::get_base_path();
    #[cfg(target_arch = "wasm32")]
    PathBuf::new()
}

/// The bytes of the shipped file `path`.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    #[cfg(not(target_arch = "wasm32"))]
    return std::fs::read(path);
    #[cfg(target_arch = "wasm32")]
    crate::web::file(&path.to_string_lossy()).ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// The text of the shipped file `path`.
pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Whether the shipped file `path` is there.
pub fn is_file(path: &Path) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return path.is_file();
    #[cfg(target_arch = "wasm32")]
    crate::web::has_file(&path.to_string_lossy())
}

/// The text of one of the player's files (`NotFound` when there is none yet).
pub fn read_user(path: &Path) -> io::Result<String> {
    #[cfg(not(target_arch = "wasm32"))]
    return std::fs::read_to_string(path);
    #[cfg(target_arch = "wasm32")]
    crate::web::load_text(&path.to_string_lossy()).ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// Write one of the player's files, making its directory. On the desktop
/// through a temporary file beside it, so a crash never leaves half a file.
pub fn write_user(path: &Path, text: &str) -> io::Result<()> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("ron.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, path)
    }
    #[cfg(target_arch = "wasm32")]
    if crate::web::save_text(&path.to_string_lossy(), text) {
        Ok(())
    } else {
        Err(io::Error::other("the browser keeps no data for this page"))
    }
}
