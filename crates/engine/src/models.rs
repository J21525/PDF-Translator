//! The models the user can choose from, and how they get to the computer.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Model {
    /// Hy-MT3 1.8B by Tencent, on the graphics card.
    HyMt3,
    /// OPUS-MT small by the University of Helsinki, on the processor.
    Opus,
}

/// One file of a model. The address names an exact revision, so what is downloaded never changes, and the
/// checksum proves it.
pub struct ModelFile {
    pub name: &'static str,
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

const HY_MT3: &[ModelFile] = &[ModelFile {
    name: "Hy-MT3-1.8B-Q4_K_M.gguf",
    url: "https://huggingface.co/tencent/Hy-MT3-1.8B-GGUF/resolve/02969629feae5b30a9c084179517a5de188f8862/Hy-MT3-1.8B-Q4_K_M.gguf",
    bytes: 1_348_432_160,
    sha256: "bae6e591103654ff43ef0de7d1492f6e6df1f955505f6bb2cc52e86fc399a942",
}];

macro_rules! opus_file {
    ($name:literal, $bytes:literal, $sha256:literal) => {
        ModelFile {
            name: $name,
            url: concat!(
                "https://huggingface.co/CristianRojaas/opus-mt-en-es-ct2-int8/resolve/452971fec59e5a4093f8630e55022909dc5beceb/",
                $name
            ),
            bytes: $bytes,
            sha256: $sha256,
        }
    };
}

const OPUS: &[ModelFile] = &[
    opus_file!(
        "config.json",
        233,
        "72901fbd8abd89fb5cf4a388f26fc681f5c4c58a1e1a88b30b879f107270e7ee"
    ),
    opus_file!(
        "model.bin",
        79_567_635,
        "30c5c2de08329c61860777fbe471e2dd413f64adbde543b2848b5ac3b5d6f865"
    ),
    opus_file!(
        "shared_vocabulary.json",
        1_341_137,
        "5d57da3a8899ca0a45f085eff04c41553d784a981544702996001911b9dd0af1"
    ),
    opus_file!(
        "source.spm",
        801_636,
        "4dd547c24816a335e7b0b2e63376a8f1b3cbfc671eda5ab808dd44fdadaa8791"
    ),
    opus_file!(
        "target.spm",
        825_924,
        "e236ee6d866b635c0142114f8647f39831f9d92534aa2aad75c942f6a78ad0e3"
    ),
];

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("could not download {file}: {why}")]
    Network { file: &'static str, why: String },
    #[error("{file} arrived damaged and was deleted. Try again")]
    Damaged { file: &'static str },
    #[error("not enough space on the disk: {needed_mb} MB are needed and {free_mb} MB are free")]
    NoSpace { needed_mb: u64, free_mb: u64 },
    #[error("could not save the model: {0}")]
    Disk(#[from] io::Error),
}

impl Model {
    pub const ALL: [Model; 2] = [Model::HyMt3, Model::Opus];

    /// The name used in commands, settings and folders.
    pub fn id(self) -> &'static str {
        match self {
            Model::HyMt3 => "hy-mt3",
            Model::Opus => "opus",
        }
    }

    /// One line to help the user choose.
    pub fn description(self) -> &'static str {
        match self {
            Model::HyMt3 => "Best quality. Needs a graphics card. 1.35 GB",
            Model::Opus => "Light. Runs on any computer, without a graphics card. 83 MB",
        }
    }

    pub fn files(self) -> &'static [ModelFile] {
        match self {
            Model::HyMt3 => HY_MT3,
            Model::Opus => OPUS,
        }
    }

    pub fn download_bytes(self) -> u64 {
        self.files().iter().map(|f| f.bytes).sum()
    }

    pub fn dir(self, models_dir: &Path) -> PathBuf {
        models_dir.join(self.id())
    }

    /// Whether every file is there with its full size. Checksums are verified once, when files arrive.
    pub fn is_installed(self, models_dir: &Path) -> bool {
        let dir = self.dir(models_dir);
        self.files()
            .iter()
            .all(|f| fs::metadata(dir.join(f.name)).is_ok_and(|m| m.len() == f.bytes))
    }

    /// Download what is missing. `progress` gets the bytes that are ready and the total. A download that was
    /// interrupted continues where it stopped.
    pub fn download(
        self,
        models_dir: &Path,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(), DownloadError> {
        let dir = self.dir(models_dir);
        fs::create_dir_all(&dir)?;
        let total = self.download_bytes();
        let here: u64 = self.files().iter().map(|f| on_disk(f, &dir)).sum();
        enough_space(total - here, fs4::available_space(&dir)?)?;
        let mut ready = 0;
        for file in self.files() {
            let path = dir.join(file.name);
            if !fs::metadata(&path).is_ok_and(|m| m.len() == file.bytes) {
                fetch(file, &path, &mut |n| progress(ready + n, total))?;
            }
            ready += file.bytes;
            progress(ready, total);
        }
        Ok(())
    }
}

/// How much of a file is there, finished or not.
fn on_disk(file: &ModelFile, dir: &Path) -> u64 {
    let path = dir.join(file.name);
    [path.with_extension("part"), path]
        .iter()
        .filter_map(|p| fs::metadata(p).ok())
        .map(|m| m.len().min(file.bytes))
        .max()
        .unwrap_or(0)
}

/// Some space has to stay free for everything else the computer does.
fn enough_space(needed: u64, free: u64) -> Result<(), DownloadError> {
    const MB: u64 = 1024 * 1024;
    const SPARE: u64 = 200 * MB;
    if needed > 0 && free < needed + SPARE {
        return Err(DownloadError::NoSpace {
            needed_mb: (needed + SPARE) / MB,
            free_mb: free / MB,
        });
    }
    Ok(())
}

impl fmt::Display for Model {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl FromStr for Model {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Model::ALL
            .into_iter()
            .find(|m| m.id().eq_ignore_ascii_case(s.trim()))
            .ok_or_else(|| format!("unknown model \"{s}\". Choose hy-mt3 or opus"))
    }
}

fn fetch(
    file: &ModelFile,
    path: &Path,
    progress: &mut dyn FnMut(u64),
) -> Result<(), DownloadError> {
    let network = |why: String| DownloadError::Network {
        file: file.name,
        why,
    };
    let part = path.with_extension("part");
    let mut have = fs::metadata(&part).map_or(0, |m| m.len());
    if have > file.bytes {
        fs::remove_file(&part)?;
        have = 0;
    }
    if have < file.bytes {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .build()
            .into();
        let mut request = agent.get(file.url);
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let response = request.call().map_err(|e| network(e.to_string()))?;
        // A server that ignores the range sends the whole file again.
        let resumed = response.status().as_u16() == 206;
        if !resumed {
            have = 0;
        }
        let mut out = File::options()
            .create(true)
            .write(true)
            .append(resumed)
            .truncate(!resumed)
            .open(&part)?;
        // Never more than expected, whatever the server sends.
        let mut body = response
            .into_body()
            .into_reader()
            .take(file.bytes - have + 1);
        let mut buffer = vec![0; 256 * 1024];
        loop {
            let n = body.read(&mut buffer).map_err(|e| network(e.to_string()))?;
            if n == 0 {
                break;
            }
            out.write_all(&buffer[..n])?;
            have += n as u64;
            progress(have);
        }
        out.sync_all()?;
        if have < file.bytes {
            return Err(network("the connection was cut".into()));
        }
    }
    if checksum(&part)? != file.sha256 {
        fs::remove_file(&part)?;
        return Err(DownloadError::Damaged { file: file.name });
    }
    fs::rename(&part, path)?;
    Ok(())
}

fn checksum(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_chosen_by_name() {
        for model in Model::ALL {
            assert_eq!(model.id().parse(), Ok(model));
        }
        assert_eq!(" OPUS ".parse(), Ok(Model::Opus));
        assert!(
            "gpt"
                .parse::<Model>()
                .unwrap_err()
                .contains("hy-mt3 or opus")
        );
    }

    #[test]
    fn a_partial_model_is_not_installed() {
        let root =
            std::env::temp_dir().join(format!("pdf-translator-models-{}", std::process::id()));
        let dir = Model::Opus.dir(&root);
        fs::create_dir_all(&dir).unwrap();
        assert!(!Model::Opus.is_installed(&root));
        for f in Model::Opus.files() {
            File::create(dir.join(f.name))
                .unwrap()
                .set_len(f.bytes)
                .unwrap();
        }
        assert!(Model::Opus.is_installed(&root));
        File::create(dir.join("model.bin"))
            .unwrap()
            .set_len(10)
            .unwrap();
        assert!(!Model::Opus.is_installed(&root));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_full_disk_is_noticed_before_the_download() {
        const GB: u64 = 1024 * 1024 * 1024;
        assert!(enough_space(GB, 2 * GB).is_ok());
        assert!(enough_space(0, 0).is_ok());
        let error = enough_space(GB, GB).unwrap_err().to_string();
        assert!(
            error.contains("1224 MB") && error.contains("1024 MB"),
            "{error}"
        );
    }

    #[test]
    fn a_damaged_file_is_refused() {
        let dir =
            std::env::temp_dir().join(format!("pdf-translator-damaged-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = ModelFile {
            name: "x.bin",
            url: "https://invalid.invalid/",
            bytes: 5,
            sha256: "00",
        };
        // All the bytes are there from an earlier run, so nothing is asked from the network.
        fs::write(dir.join("x.part"), b"wrong").unwrap();
        let result = fetch(&file, &dir.join("x.bin"), &mut |_| {});
        assert!(matches!(result, Err(DownloadError::Damaged { .. })));
        assert!(!dir.join("x.bin").exists() && !dir.join("x.part").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
