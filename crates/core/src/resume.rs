//! Finished translations on the disk, so that a long document can go on where it was stopped.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// One line for each text: `["the text","its translation"]`. Lines are only added, so a crash or a power cut
/// damages the last one at most.
#[derive(Default)]
pub struct Saved {
    path: Option<PathBuf>,
    done: HashMap<String, String>,
}

impl Saved {
    pub fn open(path: Option<&Path>) -> io::Result<Self> {
        let Some(path) = path else {
            return Ok(Saved::default());
        };
        let content = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };
        let done = content
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice::<(String, String)>(line).ok())
            .collect();
        Ok(Saved {
            path: Some(path.to_owned()),
            done,
        })
    }

    pub fn get(&self, text: &str) -> Option<&String> {
        self.done.get(text)
    }

    pub fn add(&mut self, new: Vec<(String, String)>) -> io::Result<()> {
        if let Some(path) = &self.path
            && !new.is_empty()
        {
            // The first line break ends a line that a crash left unfinished.
            let mut lines = String::from("\n");
            for pair in &new {
                lines.push_str(&serde_json::to_string(pair)?);
                lines.push('\n');
            }
            let mut file = File::options().create(true).append(true).open(path)?;
            file.write_all(lines.as_bytes())?;
            file.sync_data()?;
        }
        self.done.extend(new);
        Ok(())
    }

    /// The document is finished: nothing of it stays behind.
    pub fn remove(path: Option<&Path>) {
        if let Some(path) = path {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_saved_survives_a_damaged_last_line() {
        let path =
            std::env::temp_dir().join(format!("pdf-translator-resume-{}", std::process::id()));
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        let mut saved = Saved::open(Some(&path)).unwrap();
        saved.add(vec![pair("one\ntwo", "uno\ndos")]).unwrap();
        let mut file = File::options().append(true).open(&path).unwrap();
        file.write_all(b"[\"cut off").unwrap();
        drop(file);
        let mut again = Saved::open(Some(&path)).unwrap();
        again.add(vec![pair("three", "tres")]).unwrap();
        let last = Saved::open(Some(&path)).unwrap();
        assert_eq!(last.get("one\ntwo").unwrap(), "uno\ndos");
        assert_eq!(last.get("three").unwrap(), "tres");
        assert_eq!(last.done.len(), 2);
        Saved::remove(Some(&path));
        assert!(!path.exists());
    }
}
