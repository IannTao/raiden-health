//! Locate and validate the bundled sherpa-onnx VITS model.
//!
//! The files are committed directly under `assets/tts/` (no Git LFS). At
//! runtime the app resolves a directory from, in order (#37):
//!
//! 1. the directory chosen in 应用设置 → 语音教练 (`voice.vits_dir`);
//! 2. `RAIDEN_TTS_DIR` (developer override / fallback when no directory was
//!    chosen, or when the chosen one is invalid);
//! 3. `<cwd>/assets/tts/vits-icefall-zh-aishell3`;
//! 4. `<executable-dir>/assets/tts/vits-icefall-zh-aishell3`;
//! 5. the checkout path recorded at compile time (dev `cargo run`).
//!
//! The user-facing setting wins over the environment variable: the settings
//! page says the choice is remembered, so it must not be silently overridden
//! by a variable the user cannot see. The environment variable remains the
//! fallback for developers and for a chosen directory that no longer
//! validates. See `docs/adr/0004-offline-chinese-voice-coach.md`.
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
    /// The path is not an existing directory.
    NotADirectory,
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
            Self::NotADirectory => "所选路径不是可用的文件夹".to_string(),
            Self::NotFound => "未找到内置离线语音模型".to_string(),
            Self::MissingFile(name) => format!("离线语音模型缺少文件：{name}"),
            Self::TooSmall(name) => format!("离线语音模型文件不完整：{name}"),
        }
    }
}

/// Where a model directory came from, highest priority first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelOrigin {
    /// 应用设置 → 语音教练 中选择的目录 (`voice.vits_dir`).
    Setting,
    /// `RAIDEN_TTS_DIR`.
    Environment,
    /// `<cwd>/assets/tts/...`.
    WorkingDirectory,
    /// `<executable-dir>/assets/tts/...`.
    Executable,
    /// Checkout root recorded at compile time (dev builds only).
    Checkout,
}

impl ModelOrigin {
    /// Chinese label used by logs and the settings page.
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Setting => "设置中选择的目录",
            Self::Environment => "环境变量 RAIDEN_TTS_DIR",
            Self::WorkingDirectory => "随包模型（当前目录）",
            Self::Executable => "随包模型（安装目录）",
            Self::Checkout => "随包模型（源码目录）",
        }
    }
}

/// One directory to try, with its origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelCandidate {
    /// Where the directory came from.
    pub origin: ModelOrigin,
    /// Directory to validate.
    pub dir: PathBuf,
}

impl ModelCandidate {
    pub fn new(origin: ModelOrigin, dir: impl Into<PathBuf>) -> Self {
        Self {
            origin,
            dir: dir.into(),
        }
    }
}

/// Outcome of walking the candidate list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ModelResolution {
    /// The first candidate that validated, if any.
    pub model: Option<TtsModel>,
    /// Origin of the accepted model.
    pub origin: Option<ModelOrigin>,
    /// Why the user's chosen directory was rejected, if one was chosen.
    pub setting_error: Option<ModelError>,
}

/// Finds the first valid bundled model directory, honouring the settings-page
/// choice first and `RAIDEN_TTS_DIR` second.
pub fn locate_model_dir(setting: Option<&Path>) -> ModelResolution {
    let env = std::env::var_os("RAIDEN_TTS_DIR").map(PathBuf::from);
    let cwd = std::env::current_dir().ok();
    let executable_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf));
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("tts")
        .join(MODEL_DIR_NAME);
    resolve_candidates(&candidate_dirs(
        setting,
        env.as_deref(),
        cwd.as_deref(),
        executable_dir.as_deref(),
        &checkout,
    ))
}

/// The priority list as pure data (also used by tests).
///
/// Explicit candidates (`Setting`, `Environment`) are only included when they
/// exist. Bundled candidates are always included; validation decides whether
/// they can be used.
pub fn candidate_dirs(
    setting: Option<&Path>,
    env: Option<&Path>,
    cwd: Option<&Path>,
    executable_dir: Option<&Path>,
    checkout: &Path,
) -> Vec<ModelCandidate> {
    let mut candidates = Vec::new();
    if let Some(dir) = setting {
        candidates.push(ModelCandidate::new(ModelOrigin::Setting, dir));
    }
    if let Some(dir) = env {
        candidates.push(ModelCandidate::new(ModelOrigin::Environment, dir));
    }
    if let Some(cwd) = cwd {
        candidates.push(ModelCandidate::new(
            ModelOrigin::WorkingDirectory,
            cwd.join("assets").join("tts").join(MODEL_DIR_NAME),
        ));
    }
    if let Some(parent) = executable_dir {
        candidates.push(ModelCandidate::new(
            ModelOrigin::Executable,
            parent.join("assets").join("tts").join(MODEL_DIR_NAME),
        ));
    }
    candidates.push(ModelCandidate::new(ModelOrigin::Checkout, checkout));
    candidates
}

/// Walks `candidates` in order and returns the first that validates.
///
/// A rejected `Setting` candidate is reported separately so the settings page
/// can say why the chosen folder was not used while the fallback still works.
pub fn resolve_candidates(candidates: &[ModelCandidate]) -> ModelResolution {
    let mut setting_error = None;
    for candidate in candidates {
        match validate_model_dir(&candidate.dir) {
            Ok(model) => {
                return ModelResolution {
                    model: Some(model),
                    origin: Some(candidate.origin),
                    setting_error,
                };
            }
            Err(error) => {
                if candidate.origin == ModelOrigin::Setting {
                    setting_error = Some(error);
                }
            }
        }
    }
    ModelResolution {
        model: None,
        origin: None,
        setting_error,
    }
}

/// Validates one explicit directory (also used by the settings page before it
/// persists a choice).
pub fn validate_model_dir(dir: &Path) -> Result<TtsModel, ModelError> {
    if !dir.is_dir() {
        return Err(ModelError::NotADirectory);
    }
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
    fn a_missing_folder_is_rejected_in_chinese() {
        let directory = tempfile::tempdir().unwrap();
        let gone = directory.path().join("not-there");
        assert_eq!(validate_model_dir(&gone), Err(ModelError::NotADirectory));
        assert!(ModelError::NotADirectory.user_message().contains("文件夹"));

        let file = directory.path().join("model.onnx");
        std::fs::write(&file, b"not a directory").unwrap();
        assert_eq!(validate_model_dir(&file), Err(ModelError::NotADirectory));
    }

    #[test]
    fn the_settings_choice_wins_and_the_environment_is_the_fallback() {
        let chosen = tempfile::tempdir().unwrap();
        let env = tempfile::tempdir().unwrap();
        let checkout = tempfile::tempdir().unwrap();
        complete_model(chosen.path());
        complete_model(env.path());

        // Both are valid: the user's explicit choice wins. A user who picks a
        // folder in the settings page must never be overridden by an invisible
        // environment variable.
        let resolved = resolve_candidates(&candidate_dirs(
            Some(chosen.path()),
            Some(env.path()),
            None,
            None,
            checkout.path(),
        ));
        assert_eq!(resolved.origin, Some(ModelOrigin::Setting));
        assert_eq!(
            resolved.model.as_ref().map(TtsModel::dir),
            Some(chosen.path())
        );
        assert_eq!(resolved.setting_error, None);

        // No choice: RAIDEN_TTS_DIR is used before any bundled location.
        let resolved = resolve_candidates(&candidate_dirs(
            None,
            Some(env.path()),
            None,
            None,
            checkout.path(),
        ));
        assert_eq!(resolved.origin, Some(ModelOrigin::Environment));
        assert_eq!(resolved.model.as_ref().map(TtsModel::dir), Some(env.path()));

        // The documented order is stable data, not an accident of iteration.
        let origins: Vec<ModelOrigin> = candidate_dirs(
            Some(chosen.path()),
            Some(env.path()),
            Some(checkout.path()),
            Some(checkout.path()),
            checkout.path(),
        )
        .iter()
        .map(|candidate| candidate.origin)
        .collect();
        assert_eq!(
            origins,
            vec![
                ModelOrigin::Setting,
                ModelOrigin::Environment,
                ModelOrigin::WorkingDirectory,
                ModelOrigin::Executable,
                ModelOrigin::Checkout,
            ]
        );
    }

    #[test]
    fn an_invalid_choice_falls_back_with_a_reason() {
        let invalid = tempfile::tempdir().unwrap();
        let bundled = tempfile::tempdir().unwrap();
        complete_model(bundled.path());

        let resolved = resolve_candidates(&candidate_dirs(
            Some(invalid.path()),
            None,
            None,
            None,
            bundled.path(),
        ));
        assert_eq!(
            resolved.setting_error,
            Some(ModelError::MissingFile("model.onnx")),
            "the settings page shows why the chosen folder was not used"
        );
        assert_eq!(resolved.origin, Some(ModelOrigin::Checkout));
        assert!(resolved.model.is_some());

        // Nothing valid anywhere: no model, but the reason is still reported.
        let resolved = resolve_candidates(&candidate_dirs(
            Some(invalid.path()),
            None,
            None,
            None,
            invalid.path(),
        ));
        assert!(resolved.model.is_none());
        assert_eq!(resolved.origin, None);
        assert_eq!(
            resolved.setting_error,
            Some(ModelError::MissingFile("model.onnx"))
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
        // The real resolver picks the bundled checkout model when no setting
        // or environment override is present.
        let resolved = resolve_candidates(&candidate_dirs(None, None, None, None, &directory));
        assert_eq!(resolved.origin, Some(ModelOrigin::Checkout));
    }
}
