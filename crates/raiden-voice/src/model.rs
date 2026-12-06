//! Locate and validate the bundled sherpa-onnx VITS model.
//!
//! The files are committed directly under `assets/tts/` (no Git LFS). At
//! runtime the app resolves a directory from, in order:
//!
//! 1. `RAIDEN_TTS_DIR` (developer override / user-placed compatible model);
//! 2. `<cwd>/assets/tts/vits-icefall-zh-aishell3`;
//! 3. `<executable-dir>/assets/tts/vits-icefall-zh-aishell3`;
//! 4. the checkout path recorded at compile time (dev `cargo run`).
//!
//! Validation is intentionally cheap: every required file must exist and be
//! non-empty, with conservative minimum sizes for the model and lexicon.
//! That catches LFS pointers, truncated downloads and accidental empty files
//! without loading 30 MB into memory during startup.

use std::path::{Path, PathBuf};

/// Directory name of the bundled model.
pub const MODEL_DIR_NAME: &str = "vits-icefall-zh-aishell3";
/// Files required by the VITS configuration plus Chinese text normalization.
pub const REQUIRED_FILES: [&str; 7] = [
    "model.onnx",
    "lexicon.txt",
    "tokens.txt",
    "phone.fst",
    "date.fst",
    "number.fst",
    "new_heteronym.fst",
];
/// Model files smaller than this are almost certainly LFS pointers or stubs.
const MIN_MODEL_BYTES: u64 = 1_000_000;
const MIN_LEXICON_BYTES: u64 = 1_000;
const MIN_TOKENS_BYTES: u64 = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TtsModel {
    dir: PathBuf,
}

impl TtsModel {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// No candidate directory contained a complete model.
    NotFound,
    /// A required file is missing or is not a regular file.
    MissingFile(&'static str),
    /// A required file exists but is smaller than the safety threshold.
    TooSmall(&'static str),
}

impl ModelError {
    pub fn user_message(&self) -> String {
        match self {
            Self::NotFound => "未找到内置离线语音模型".to_string(),
            Self::MissingFile(name) => format!("离线语音模型缺少文件：{name}"),
            Self::TooSmall(name) => format!("离线语音模型文件不完整：{name}"),
        }
    }
}

/// Finds the first valid bundled model directory.
pub fn locate_model_dir() -> Result<TtsModel, ModelError> {
    for candidate in candidates() {
        if let Ok(model) = validate_model_dir(&candidate) {
            return Ok(model);
        }
    }
    Err(ModelError::NotFound)
}

/// Validates one explicit directory (also used by tests and future
/// user-supplied model folders).
pub fn validate_model_dir(dir: &Path) -> Result<TtsModel, ModelError> {
    for name in REQUIRED_FILES {
        let path = dir.join(name);
        let Ok(metadata) = std::fs::metadata(&path) else {
            return Err(ModelError::MissingFile(name));
        };
        if !metadata.is_file() {
            return Err(ModelError::MissingFile(name));
        }
        let minimum = match name {
            "model.onnx" => MIN_MODEL_BYTES,
            "lexicon.txt" => MIN_LEXICON_BYTES,
            "tokens.txt" => MIN_TOKENS_BYTES,
            _ => 1,
        };
        if metadata.len() < minimum {
            return Err(ModelError::TooSmall(name));
        }
    }
    Ok(TtsModel {
        dir: dir.to_path_buf(),
    })
}

fn candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();

    if let Some(dir) = std::env::var_os("RAIDEN_TTS_DIR") {
        candidates.push(PathBuf::from(dir));
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("assets").join("tts").join(MODEL_DIR_NAME));
    }
    if let Ok(executable) = std::env::current_exe()
        && let Some(parent) = executable.parent()
    {
        candidates.push(parent.join("assets").join("tts").join(MODEL_DIR_NAME));
    }

    // `cargo run` on a dev machine: the checkout root is two levels above
    // `crates/raiden-voice`. This path is not used by packaged builds.
    let manifest_assets = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("tts")
        .join(MODEL_DIR_NAME);
    candidates.push(manifest_assets);

    candidates
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, bytes: usize) {
        std::fs::write(dir.join(name), vec![0u8; bytes]).unwrap();
    }

    fn complete_model(dir: &Path) {
        write(dir, "model.onnx", 1_200_000);
        write(dir, "lexicon.txt", 2_000);
        write(dir, "tokens.txt", 200);
        write(dir, "phone.fst", 10);
        write(dir, "date.fst", 10);
        write(dir, "number.fst", 10);
        write(dir, "new_heteronym.fst", 10);
    }

    #[test]
    fn a_complete_directory_is_accepted() {
        let directory = tempfile::tempdir().unwrap();
        complete_model(directory.path());
        let model = validate_model_dir(directory.path()).expect("valid model");
        assert_eq!(model.dir(), directory.path());
        assert!(model.file("model.onnx").is_file());
    }

    #[test]
    fn missing_and_truncated_files_are_rejected_with_a_named_reason() {
        let directory = tempfile::tempdir().unwrap();
        complete_model(directory.path());
        std::fs::remove_file(directory.path().join("tokens.txt")).unwrap();
        assert_eq!(
            validate_model_dir(directory.path()),
            Err(ModelError::MissingFile("tokens.txt"))
        );

        write(directory.path(), "tokens.txt", 200);
        write(directory.path(), "model.onnx", 128);
        assert_eq!(
            validate_model_dir(directory.path()),
            Err(ModelError::TooSmall("model.onnx"))
        );
    }

    #[test]
    fn the_checked_in_model_is_complete() {
        let directory = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets")
            .join("tts")
            .join(MODEL_DIR_NAME);
        let model = validate_model_dir(&directory)
            .expect("the committed model must be present and complete");
        assert!(model.file("model.onnx").is_file());
    }
}
