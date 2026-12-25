use std::fmt;
use std::path::PathBuf;

use crate::skeleton::BoneRole;

/// Everything that can stop a `.glb` from being used.
///
/// The variants are deliberately user-facing: the app prints
/// [`AvatarError::user_message`] on the demonstration screen and in the log,
/// then continues with the built-in avatar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AvatarError {
    /// The selected path does not exist.
    Missing(PathBuf),
    /// The path exists but cannot be read (permissions, directory, I/O).
    Unreadable(PathBuf),
    /// The file is zero bytes.
    Empty,
    /// The file exceeds the configured size cap.
    TooLarge { size: usize, max: usize },
    /// The bytes are not a GLB container.
    NotGlb,
    /// The GLB container or its JSON is structurally broken.
    MalformedGlb(String),
    /// The glTF version is not 2.x.
    UnsupportedVersion(String),
    /// There is no scene to spawn.
    NoScene,
    /// There is no mesh to display.
    NoMesh,
    /// Humanoid bones required by the squat are absent.
    MissingBones(Vec<BoneRole>),
    /// Mesh primitives carry skin weights, but their nodes lack a usable skin
    /// binding that Bevy can safely render with.
    UnskinnedMesh(Vec<String>),
}

impl AvatarError {
    /// Short Chinese message suitable for the UI.
    pub fn user_message(&self) -> String {
        match self {
            Self::Missing(path) => format!("未找到模型文件：{}", path.display()),
            Self::Unreadable(path) => format!("模型文件无法读取：{}", path.display()),
            Self::Empty => "模型文件为空，无法加载。".to_string(),
            Self::TooLarge { size, max } => format!(
                "模型文件过大（{:.1} MB），上限为 {:.1} MB。",
                *size as f64 / (1024.0 * 1024.0),
                *max as f64 / (1024.0 * 1024.0)
            ),
            Self::NotGlb => "不是有效的 .glb 文件（缺少 glTF 二进制头）。".to_string(),
            Self::MalformedGlb(reason) => format!("模型文件已损坏：{reason}。"),
            Self::UnsupportedVersion(version) => {
                format!("不支持的 glTF 版本：{version}（需要 2.x）。")
            }
            Self::NoScene => "模型中没有可显示的 3D 场景。".to_string(),
            Self::NoMesh => "模型中没有网格，无法显示角色。".to_string(),
            Self::MissingBones(missing) => {
                let labels: Vec<&str> = missing.iter().map(|role| role.label()).collect();
                format!("模型骨骼不匹配，缺少：{}。", labels.join("、"))
            }
            Self::UnskinnedMesh(nodes) => {
                let shown: Vec<&str> = nodes.iter().take(3).map(String::as_str).collect();
                let rest = nodes.len().saturating_sub(shown.len());
                let suffix = if rest > 0 {
                    format!(" 等 {} 个网格", nodes.len())
                } else {
                    String::new()
                };
                format!(
                    "模型网格缺少蒙皮绑定（node.skin）：{}{}。请使用完整蒙皮导出的模型。",
                    if shown.is_empty() {
                        "未命名网格".to_string()
                    } else {
                        shown.join("、")
                    },
                    suffix
                )
            }
        }
    }

    /// Machine-readable category used in logs and tests.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Missing(_) => "missing",
            Self::Unreadable(_) => "unreadable",
            Self::Empty => "empty",
            Self::TooLarge { .. } => "too_large",
            Self::NotGlb => "not_glb",
            Self::MalformedGlb(_) => "malformed_glb",
            Self::UnsupportedVersion(_) => "unsupported_version",
            Self::NoScene => "no_scene",
            Self::NoMesh => "no_mesh",
            Self::MissingBones(_) => "missing_bones",
            Self::UnskinnedMesh(_) => "unskinned_mesh",
        }
    }
}

impl fmt::Display for AvatarError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.user_message())
    }
}

impl std::error::Error for AvatarError {}
