//! Folders, hash selection, and appearance remembered between sessions in the user's app-data folder.

use std::env;
use std::fs;
use std::io;
use std::path::PathBuf;

use gpui::SharedString;
use serde::{Deserialize, Serialize};

use crate::manifest::HashAlgorithm;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub source: SharedString,
    pub update_tree: SharedString,
    pub hash_algorithm: HashAlgorithm,
    pub dark_theme: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            source: SharedString::default(),
            update_tree: SharedString::default(),
            hash_algorithm: HashAlgorithm::default(),
            dark_theme: true,
        }
    }
}

/// The platform config folder, or a process-local override for isolated profiles.
fn file() -> io::Result<PathBuf> {
    let config = env::var_os("PATCH_BUILDER_CONFIG_DIR")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(dirs::config_dir)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no app-data folder for this user"))?;
    Ok(config.join("Patch Builder").join("settings.json"))
}

pub fn deploy_file() -> io::Result<PathBuf> {
    Ok(file()?.with_file_name("deploy.dat"))
}

/// Saved settings; a first run, or a file this version cannot read, uses defaults.
pub fn load() -> Settings {
    file().and_then(fs::read).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub fn save(settings: &Settings) -> io::Result<()> {
    let file = file()?;
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(file, serde_json::to_vec_pretty(settings)?)
}

#[cfg(test)]
#[path = "../tests/unit/settings.rs"]
mod tests;
