//! Offline-only model discovery and pre-flight validation.
//!
//! The 3D pose model (Apache-2.0 RTMW3D-X ONNX, ~352 MiB) is intentionally not
//! committed to the repository. It is resolved from, in priority order:
//!
//! 1. the directory chosen by the user (`setting`);
//! 2. `RAIDEN_POSE3D_DIR`;
//! 3. the per-user config directory `%APPDATA%\raiden-health\pose3d`;
//! 4. `<cwd>/assets/pose3d`;
//! 5. `<executable-dir>/assets/pose3d`;
//! 6. the checkout path recorded at compile time (development `cargo run`).
//!
//! Validation never touches the network. It checks the directory, required
//! file names and minimum sizes before ONNX Runtime tries to load the graph.

use std::path::{Path, PathBuf};

use crate::error::ExtractionError;

/// Directory name used below `assets/` and the user configuration directory.
pub const MODEL_DIR_NAME: &str = "pose3d";
/// Canonical upstream RTMW3D-X ONNX file name.
pub const POSE_MODEL_FILE: &str = "rtmw3d-x_8xb64_cocktail14-384x288-b0a0eab7_20240626.onnx";
/// Friendly alias accepted in user-managed model directories.
pub const POSE_MODEL_ALIAS: &str = "pose3d.onnx";
/// Minimum accepted 3D model size. Real exports are tens to hundreds of MiB;
/// anything below 1 MiB is an LFS pointer, stub or truncated download.
pub const MIN_POSE_MODEL_BYTES: u64 = 1_000_000;
/// Bundled 2D RTMPose-s model used to propose single-person candidate boxes.
pub const TWO_D_POSE_MODEL_FILE: &str = "rtmpose-s_body7_256x192.onnx";
const MIN_TWO_D_POSE_BYTES: u64 = 1_000_000;

/// Model directory provenance, highest priority first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelOrigin {
    Setting,
    Environment,
    UserConfig,
    WorkingDirectory,
    Executable,
    Checkout,
}

impl ModelOrigin {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Setting => "设置中选择的目录",
            Self::Environment => "环境变量 RAIDEN_POSE3D_DIR",
            Self::UserConfig => "用户配置目录",
            Self::WorkingDirectory => "本地模型（当前目录）",
            Self::Executable => "本地模型（安装目录）",
            Self::Checkout => "本地模型（源码目录）",
        }
    }
}

/// One candidate directory to validate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelCandidate {
    pub origin: ModelOrigin,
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

/// Validated 3D model directory and selected pose file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedModel {
    dir: PathBuf,
    pose: PathBuf,
}

impl ValidatedModel {
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn pose_file(&self) -> &Path {
        &self.pose
    }
}

/// Outcome of walking the model candidate list.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelResolution {
    pub model: Option<ValidatedModel>,
    pub origin: Option<ModelOrigin>,
    /// Why an explicit setting directory was rejected, if one was chosen.
    pub setting_error: Option<ExtractionError>,
}

/// Chinese placement guidance shared by missing/invalid model errors and docs.
pub fn model_place_guidance() -> String {
    format!(
        "请将 Apache-2.0 许可的 RTMW3D-X ONNX 文件 `{POSE_MODEL_FILE}`（或兼容别名 \
         `{POSE_MODEL_ALIAS}`）放到 `%APPDATA%\\raiden-health\\{MODEL_DIR_NAME}\\` 或项目 \
         `assets/{MODEL_DIR_NAME}/`，也可以设置环境变量 `RAIDEN_POSE3D_DIR` 指向该文件夹。\
         模型仅在本地离线加载，运行期绝不联网下载。"
    )
}

fn user_config_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("LOCALAPPDATA"))
        .map(|base| {
            PathBuf::from(base)
                .join("raiden-health")
                .join(MODEL_DIR_NAME)
        })
}

/// Builds the priority list as pure data (also used by tests).
pub fn candidate_dirs(
    setting: Option<&Path>,
    env: Option<&Path>,
    user_config: Option<&Path>,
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
    if let Some(dir) = user_config {
        candidates.push(ModelCandidate::new(ModelOrigin::UserConfig, dir));
    }
    if let Some(cwd) = cwd {
        candidates.push(ModelCandidate::new(
            ModelOrigin::WorkingDirectory,
            cwd.join("assets").join(MODEL_DIR_NAME),
        ));
    }
    if let Some(parent) = executable_dir {
        candidates.push(ModelCandidate::new(
            ModelOrigin::Executable,
            parent.join("assets").join(MODEL_DIR_NAME),
        ));
    }
    candidates.push(ModelCandidate::new(ModelOrigin::Checkout, checkout));
    candidates
}

/// Walks candidates in order and returns the first validated model.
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
                if candidate.origin == ModelOrigin::Setting && setting_error.is_none() {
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

/// Locates the first valid local 3D model directory using process environment
/// and the optional user-chosen setting directory.
pub fn locate_model_dir(setting: Option<&Path>) -> ModelResolution {
    let env = std::env::var_os("RAIDEN_POSE3D_DIR").map(PathBuf::from);
    let user_config = user_config_dir();
    let cwd = std::env::current_dir().ok();
    let executable_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf));
    let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join(MODEL_DIR_NAME);
    resolve_candidates(&candidate_dirs(
        setting,
        env.as_deref(),
        user_config.as_deref(),
        cwd.as_deref(),
        executable_dir.as_deref(),
        &checkout,
    ))
}

/// Resolves a validated 3D model or returns the best Chinese error reason.
pub fn require_model_dir(
    setting: Option<&Path>,
) -> Result<(ValidatedModel, ModelOrigin), ExtractionError> {
    let resolution = locate_model_dir(setting);
    if let (Some(model), Some(origin)) = (resolution.model, resolution.origin) {
        return Ok((model, origin));
    }
    let error = resolution
        .setting_error
        .unwrap_or(ExtractionError::ModelDirNotFound);
    Err(error)
}

/// Validates one explicit directory (also used before persisting a setting).
pub fn validate_model_dir(dir: &Path) -> Result<ValidatedModel, ExtractionError> {
    if !dir.exists() {
        return Err(ExtractionError::ModelDirNotFound);
    }
    if !dir.is_dir() {
        return Err(ExtractionError::ModelNotADirectory);
    }
    let pose = [POSE_MODEL_FILE, POSE_MODEL_ALIAS]
        .into_iter()
        .map(|name| dir.join(name))
        .find(|path| path.is_file())
        .ok_or(ExtractionError::ModelMissingFile {
            file: POSE_MODEL_FILE,
        })?;
    let metadata = std::fs::metadata(&pose).map_err(|_| ExtractionError::ModelMissingFile {
        file: POSE_MODEL_FILE,
    })?;
    if !metadata.is_file() {
        return Err(ExtractionError::ModelMissingFile {
            file: POSE_MODEL_FILE,
        });
    }
    if metadata.len() < MIN_POSE_MODEL_BYTES {
        return Err(ExtractionError::ModelTooSmall {
            file: POSE_MODEL_FILE,
            actual: metadata.len(),
            minimum: MIN_POSE_MODEL_BYTES,
        });
    }
    Ok(ValidatedModel {
        dir: dir.to_path_buf(),
        pose,
    })
}

/// Finds the bundled Apache-2.0 RTMPose-s 2D model used for person proposal.
///
/// Absence is non-fatal: the 3D pose model can still run on a full-frame box.
pub fn locate_two_d_pose_model(model_dir: Option<&Path>) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("RAIDEN_POSE_MODEL") {
        candidates.push(PathBuf::from(path));
    }
    if let Some(dir) = model_dir {
        candidates.push(dir.join(TWO_D_POSE_MODEL_FILE));
    }
    candidates.push(Path::new("assets/pose").join(TWO_D_POSE_MODEL_FILE));
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        candidates.push(directory.join("pose").join(TWO_D_POSE_MODEL_FILE));
        candidates.push(directory.join("assets/pose").join(TWO_D_POSE_MODEL_FILE));
        if let Some(parent) = directory.parent() {
            candidates.push(parent.join("assets/pose").join(TWO_D_POSE_MODEL_FILE));
        }
    }
    candidates.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/pose")
            .join(TWO_D_POSE_MODEL_FILE),
    );
    candidates.into_iter().find(|path| {
        std::fs::metadata(path)
            .map(|metadata| metadata.is_file() && metadata.len() >= MIN_TWO_D_POSE_BYTES)
            .unwrap_or(false)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_model(dir: &Path, name: &str, bytes: usize) {
        std::fs::write(dir.join(name), vec![0u8; bytes]).unwrap();
    }

    #[test]
    fn a_complete_directory_is_accepted_and_alias_works() {
        let directory = tempfile::tempdir().unwrap();
        write_model(directory.path(), POSE_MODEL_FILE, 1_200_000);
        let model = validate_model_dir(directory.path()).expect("valid model");
        assert_eq!(model.dir(), directory.path());
        assert!(model.pose_file().ends_with(POSE_MODEL_FILE));

        let alias_dir = tempfile::tempdir().unwrap();
        write_model(alias_dir.path(), POSE_MODEL_ALIAS, 1_200_000);
        let model = validate_model_dir(alias_dir.path()).expect("valid alias");
        assert!(model.pose_file().ends_with(POSE_MODEL_ALIAS));
    }

    #[test]
    fn missing_small_and_non_directory_paths_are_rejected_in_chinese() {
        let directory = tempfile::tempdir().unwrap();
        let empty = directory.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        assert_eq!(
            validate_model_dir(&empty),
            Err(ExtractionError::ModelMissingFile {
                file: POSE_MODEL_FILE
            })
        );
        write_model(&empty, POSE_MODEL_FILE, 128);
        assert_eq!(
            validate_model_dir(&empty),
            Err(ExtractionError::ModelTooSmall {
                file: POSE_MODEL_FILE,
                actual: 128,
                minimum: MIN_POSE_MODEL_BYTES
            })
        );
        let missing = directory.path().join("gone");
        assert_eq!(
            validate_model_dir(&missing),
            Err(ExtractionError::ModelDirNotFound)
        );
        assert!(
            ExtractionError::ModelDirNotFound
                .guidance_zh()
                .contains("RAIDEN_POSE3D_DIR")
        );

        let file = directory.path().join("not-a-dir.onnx");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(
            validate_model_dir(&file),
            Err(ExtractionError::ModelNotADirectory)
        );
        for error in [
            ExtractionError::ModelDirNotFound,
            ExtractionError::ModelMissingFile {
                file: POSE_MODEL_FILE,
            },
            ExtractionError::ModelTooSmall {
                file: POSE_MODEL_FILE,
                actual: 1,
                minimum: 2,
            },
        ] {
            let message = error.message_zh();
            assert!(
                message.contains("模型") || message.contains("3D"),
                "unexpected message: {message}"
            );
        }
    }

    #[test]
    fn candidate_priority_and_fallback_follow_the_documented_order() {
        let chosen = tempfile::tempdir().unwrap();
        let env = tempfile::tempdir().unwrap();
        let user = tempfile::tempdir().unwrap();
        let checkout = tempfile::tempdir().unwrap();
        for dir in [chosen.path(), env.path(), user.path(), checkout.path()] {
            write_model(dir, POSE_MODEL_FILE, 1_200_000);
        }
        let resolved = resolve_candidates(&candidate_dirs(
            Some(chosen.path()),
            Some(env.path()),
            Some(user.path()),
            Some(checkout.path()),
            Some(checkout.path()),
            checkout.path(),
        ));
        assert_eq!(resolved.origin, Some(ModelOrigin::Setting));
        assert_eq!(resolved.setting_error, None);

        let resolved = resolve_candidates(&candidate_dirs(
            None,
            Some(env.path()),
            Some(user.path()),
            Some(checkout.path()),
            Some(checkout.path()),
            checkout.path(),
        ));
        assert_eq!(resolved.origin, Some(ModelOrigin::Environment));

        let resolved = resolve_candidates(&candidate_dirs(
            None,
            None,
            Some(user.path()),
            Some(checkout.path()),
            Some(checkout.path()),
            checkout.path(),
        ));
        assert_eq!(resolved.origin, Some(ModelOrigin::UserConfig));
    }

    #[test]
    fn invalid_setting_falls_back_with_a_reason_and_nothing_valid_reports_it() {
        let invalid = tempfile::tempdir().unwrap();
        let bundled = tempfile::tempdir().unwrap();
        write_model(bundled.path(), POSE_MODEL_FILE, 1_200_000);
        let resolved = resolve_candidates(&candidate_dirs(
            Some(invalid.path()),
            None,
            None,
            None,
            None,
            bundled.path(),
        ));
        assert_eq!(
            resolved.setting_error,
            Some(ExtractionError::ModelMissingFile {
                file: POSE_MODEL_FILE
            })
        );
        assert_eq!(resolved.origin, Some(ModelOrigin::Checkout));
        assert!(resolved.model.is_some());

        let resolved = resolve_candidates(&candidate_dirs(
            Some(invalid.path()),
            None,
            None,
            None,
            None,
            invalid.path(),
        ));
        assert!(resolved.model.is_none());
        assert_eq!(resolved.origin, None);
        assert!(resolved.setting_error.is_some());
    }
}
