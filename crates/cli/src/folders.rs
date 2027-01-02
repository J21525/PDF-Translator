//! Where the program keeps its files.

use std::env;
use std::path::PathBuf;

use crate::Result;

/// The program's folder inside the user's data folder.
pub fn data() -> Result<PathBuf> {
    let variable = |name: &str| {
        env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        variable("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        variable("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        variable("XDG_DATA_HOME").or_else(|| variable("HOME").map(|home| home.join(".local/share")))
    };
    base.map(|base| base.join("PDF Translator"))
        .ok_or_else(|| "your data folder was not found. Use --models-dir to choose a folder".into())
}
