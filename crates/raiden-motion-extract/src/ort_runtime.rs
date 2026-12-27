//! Shared process-wide ONNX Runtime environment, runtime library lookup and
//! execution-provider selection for offline 3D pose extraction (#108).
//!
//! `ort` allows exactly one environment per process and never clears its global
//! slot. Both the live camera pose pipeline (`raiden-app::pose::engine`) and
//! this offline video extraction crate create sessions in the same process, so
//! they must share one environment. Keeping it here lets every session reuse
//! the single `onnxruntime.dll` loaded via `ort::init_from` (`load-dynamic`).
//!
//! GPU acceleration is opt-in at runtime, never downloaded:
//!
//! 1. `RAIDEN_ORT_DYLIB` points at an explicit `onnxruntime.dll`;
//! 2. `RAIDEN_ORT_RUNTIME_DIR` points at an external runtime directory holding
//!    `onnxruntime.dll` (plus optional `DirectML.dll` /
//!    `onnxruntime_providers_*.dll` companions);
//! 3. `%APPDATA%\raiden-health\onnxruntime\onnxruntime.dll` (per-user external
//!    runtime, e.g. the official MIT-licensed `Microsoft.ML.OnnxRuntime.DirectML`
//!    or `onnxruntime-win-x64-gpu` package copied by the user);
//! 4. `%LOCALAPPDATA%\raiden-health\onnxruntime\onnxruntime.dll`;
//! 5. the executable directory, executable `runtime/` and `assets/runtime/`;
//! 6. the working directory and the checkout's `assets/runtime/`.
//!
//! `RAIDEN_POSE3D_EP` selects the execution-provider strategy:
//! `auto` (default; CUDA -> DirectML -> CPU), `cuda`, `dml`/`directml`, or
//! `cpu`. Unknown values deterministically fall back to CPU with a Chinese
//! status message. GPU session creation failures and inference-time GPU
//! failures (OOM/device loss) fall back to CPU instead of crashing.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use ort::environment::Environment;
use ort::ep::{CUDA, DirectML, ExecutionProvider};
use ort::session::Session;
use tracing::{info, warn};

static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();
static ENVIRONMENT_INIT: Mutex<()> = Mutex::new(());

#[cfg(windows)]
static PRELOADED_RUNTIME_DLLS: OnceLock<Mutex<Vec<libloading::os::windows::Library>>> =
    OnceLock::new();

/// Environment variable selecting the execution-provider strategy.
pub const EP_ENV: &str = "RAIDEN_POSE3D_EP";
/// Environment variable pointing directly at `onnxruntime.dll`.
pub const DYLIB_ENV: &str = "RAIDEN_ORT_DYLIB";
/// Environment variable pointing at an external runtime directory.
pub const RUNTIME_DIR_ENV: &str = "RAIDEN_ORT_RUNTIME_DIR";
/// Directory below `%APPDATA%` / `%LOCALAPPDATA%` for the external runtime.
pub const USER_RUNTIME_DIR: &str = "raiden-health/onnxruntime";
/// File name of the ONNX Runtime dynamic library.
pub const RUNTIME_LIBRARY_FILE: &str = "onnxruntime.dll";
/// Preferred GPU memory arena limit for the CUDA EP (4 GiB) so the offline
/// extractor does not starve the Bevy renderer sharing the same GPU.
pub const CUDA_ARENA_LIMIT_BYTES: usize = 4 * 1024 * 1024 * 1024;

/// Raw `RAIDEN_POSE3D_EP` preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExecutionProviderPreference {
    /// Try GPU providers in order (CUDA, DirectML) and fall back to CPU.
    #[default]
    Auto,
    /// Prefer the NVIDIA CUDA execution provider.
    Cuda,
    /// Prefer the cross-vendor DirectML execution provider.
    DirectMl,
    /// Force CPU inference.
    Cpu,
}

impl ExecutionProviderPreference {
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Auto => "自动",
            Self::Cuda => "CUDA",
            Self::DirectMl => "DirectML",
            Self::Cpu => "CPU",
        }
    }
}

/// Actual inference backend used by a pose session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AccelerationBackend {
    Cuda,
    DirectMl,
    Cpu,
}

impl AccelerationBackend {
    /// Short badge shown in progress/UI such as `GPU · DirectML` or `CPU`.
    pub const fn badge_zh(self) -> &'static str {
        match self {
            Self::Cuda => "GPU · CUDA",
            Self::DirectMl => "GPU · DirectML",
            Self::Cpu => "CPU",
        }
    }

    pub const fn is_gpu(self) -> bool {
        !matches!(self, Self::Cpu)
    }
}

/// Resolved accelerator status carried by progress events, logs and stats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccelerationStatus {
    /// Actual backend, or `Cpu` while still probing (`ready == false`).
    pub backend: AccelerationBackend,
    /// Raw preference requested through `RAIDEN_POSE3D_EP`.
    pub requested: ExecutionProviderPreference,
    /// Clear Chinese status sentence for logs and the import page.
    pub message_zh: String,
    /// Whether provider probing/session creation has completed.
    pub ready: bool,
}

impl AccelerationStatus {
    /// Status before the estimator has resolved its execution provider.
    pub fn pending() -> Self {
        Self {
            backend: AccelerationBackend::Cpu,
            requested: ExecutionProviderPreference::Auto,
            message_zh: "正在检测可用 GPU 加速后端…".to_string(),
            ready: false,
        }
    }

    /// Badge text; `检测中` until session creation resolves the backend.
    pub fn badge_zh(&self) -> &'static str {
        if self.ready {
            self.backend.badge_zh()
        } else {
            "检测中"
        }
    }

    /// Whether the session actually runs on a GPU provider.
    pub fn is_gpu(&self) -> bool {
        self.ready && self.backend.is_gpu()
    }

    /// Default deterministic status used by mock test estimators.
    pub fn cpu_for_tests() -> Self {
        Self {
            backend: AccelerationBackend::Cpu,
            requested: ExecutionProviderPreference::Cpu,
            message_zh: "测试模拟推理器（CPU）".to_string(),
            ready: true,
        }
    }
}

/// Result of parsing `RAIDEN_POSE3D_EP`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpPreferenceResolution {
    pub preference: ExecutionProviderPreference,
    /// Chinese notice when the value was unrecognized (already falls back CPU).
    pub notice_zh: Option<String>,
}

/// Parses `RAIDEN_POSE3D_EP` (case-insensitive, whitespace-tolerant).
///
/// Unset or blank means `auto`. Invalid values are reported and deterministically
/// fall back to CPU so a typo never silently enables an unexpected backend.
pub fn parse_ep_preference(raw: Option<&str>) -> EpPreferenceResolution {
    let Some(raw) = raw else {
        return EpPreferenceResolution {
            preference: ExecutionProviderPreference::Auto,
            notice_zh: None,
        };
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return EpPreferenceResolution {
            preference: ExecutionProviderPreference::Auto,
            notice_zh: None,
        };
    }
    let lower = trimmed.to_ascii_lowercase();
    let preference = match lower.as_str() {
        "auto" => ExecutionProviderPreference::Auto,
        "cuda" => ExecutionProviderPreference::Cuda,
        "dml" | "directml" => ExecutionProviderPreference::DirectMl,
        "cpu" => ExecutionProviderPreference::Cpu,
        _ => {
            return EpPreferenceResolution {
                preference: ExecutionProviderPreference::Cpu,
                notice_zh: Some(format!(
                    "无法识别的 RAIDEN_POSE3D_EP 值「{trimmed}」，已回退 CPU（可选值：auto、cuda、dml、cpu）"
                )),
            };
        }
    };
    EpPreferenceResolution {
        preference,
        notice_zh: None,
    }
}

/// Resolved preference read from the process environment.
pub fn ep_preference_from_env() -> EpPreferenceResolution {
    let raw = std::env::var(EP_ENV).ok();
    parse_ep_preference(raw.as_deref())
}

/// Which GPU execution providers the loaded ONNX Runtime build advertises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EpAvailability {
    pub cuda: bool,
    pub directml: bool,
}

/// Returns the ordered candidate backends for a preference and availability.
///
/// `Auto` tries CUDA, then DirectML, then CPU. Explicit GPU preferences only try
/// that GPU backend before falling back to CPU. CPU is always the final entry.
pub fn candidate_backends(
    preference: ExecutionProviderPreference,
    availability: EpAvailability,
) -> Vec<AccelerationBackend> {
    let mut candidates = Vec::new();
    match preference {
        ExecutionProviderPreference::Auto => {
            if availability.cuda {
                candidates.push(AccelerationBackend::Cuda);
            }
            if availability.directml {
                candidates.push(AccelerationBackend::DirectMl);
            }
        }
        ExecutionProviderPreference::Cuda => {
            if availability.cuda {
                candidates.push(AccelerationBackend::Cuda);
            }
        }
        ExecutionProviderPreference::DirectMl => {
            if availability.directml {
                candidates.push(AccelerationBackend::DirectMl);
            }
        }
        ExecutionProviderPreference::Cpu => {}
    }
    candidates.push(AccelerationBackend::Cpu);
    candidates
}

/// Outcome of trying candidate backends in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateOutcome {
    pub backend: AccelerationBackend,
    /// Failed GPU attempts (and their Chinese/technical reasons), in order.
    pub failure_notes: Vec<String>,
}

/// Tries `candidates` in order, recording failures, until `attempt` succeeds.
/// Returns `Err` with the collected failure notes when every candidate fails.
pub fn run_candidate_fallback(
    candidates: &[AccelerationBackend],
    mut attempt: impl FnMut(AccelerationBackend) -> Result<(), String>,
) -> Result<CandidateOutcome, Vec<String>> {
    let mut failure_notes = Vec::new();
    for backend in candidates {
        match attempt(*backend) {
            Ok(()) => {
                return Ok(CandidateOutcome {
                    backend: *backend,
                    failure_notes,
                });
            }
            Err(detail) => {
                let label = match backend {
                    AccelerationBackend::Cuda => "CUDA 执行后端",
                    AccelerationBackend::DirectMl => "DirectML 执行后端",
                    AccelerationBackend::Cpu => "CPU 执行后端",
                };
                failure_notes.push(format!("{label}初始化失败：{}", truncate(&detail, 140)));
            }
        }
    }
    Err(failure_notes)
}

fn truncate(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let collected: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}

/// Builds the user-facing Chinese accelerator status.
pub fn build_acceleration_status(
    backend: AccelerationBackend,
    preference: ExecutionProviderPreference,
    invalid_notice: Option<&str>,
    failure_notes: &[String],
) -> AccelerationStatus {
    if let Some(notice) = invalid_notice
        && !backend.is_gpu()
    {
        return AccelerationStatus {
            backend,
            requested: preference,
            message_zh: notice.to_string(),
            ready: true,
        };
    }
    let message_zh = match backend {
        AccelerationBackend::Cuda => "已启用 GPU 加速（CUDA）".to_string(),
        AccelerationBackend::DirectMl => "已启用 GPU 加速（DirectML）".to_string(),
        AccelerationBackend::Cpu => {
            if preference == ExecutionProviderPreference::Cpu {
                "已按设置使用 CPU 解析（RAIDEN_POSE3D_EP=cpu）".to_string()
            } else {
                let base = "未检测到可用 GPU 加速，已回退 CPU";
                if failure_notes.is_empty() {
                    format!("{base}（ONNX Runtime 运行时未包含可用 GPU 执行后端）")
                } else {
                    format!("{base}（{}）", truncate(&failure_notes.join("；"), 160))
                }
            }
        }
    };
    AccelerationStatus {
        backend,
        requested: preference,
        message_zh,
        ready: true,
    }
}

/// One filesystem lookup inputs for [`build_runtime_candidates`].
#[derive(Debug, Clone, Default)]
pub struct RuntimeSearchPaths {
    pub explicit_dylib: Option<PathBuf>,
    pub explicit_runtime_dir: Option<PathBuf>,
    pub appdata: Option<PathBuf>,
    pub local_appdata: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub executable_dir: Option<PathBuf>,
    /// Exact checkout `assets/runtime/onnxruntime.dll` path.
    pub checkout_runtime_dll: PathBuf,
}

/// Builds the ordered `onnxruntime.dll` candidate list (pure, unit-testable).
pub fn build_runtime_candidates(paths: &RuntimeSearchPaths) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = &paths.explicit_dylib {
        candidates.push(path.clone());
    }
    if let Some(dir) = &paths.explicit_runtime_dir {
        candidates.push(dir.join(RUNTIME_LIBRARY_FILE));
    }
    if let Some(base) = &paths.appdata {
        candidates.push(base.join(USER_RUNTIME_DIR).join(RUNTIME_LIBRARY_FILE));
    }
    if let Some(base) = &paths.local_appdata {
        candidates.push(base.join(USER_RUNTIME_DIR).join(RUNTIME_LIBRARY_FILE));
    }
    if let Some(cwd) = &paths.cwd {
        candidates.push(cwd.join(RUNTIME_LIBRARY_FILE));
        candidates.push(
            cwd.join("assets")
                .join("runtime")
                .join(RUNTIME_LIBRARY_FILE),
        );
    }
    if let Some(directory) = &paths.executable_dir {
        candidates.push(directory.join(RUNTIME_LIBRARY_FILE));
        candidates.push(directory.join("runtime").join(RUNTIME_LIBRARY_FILE));
        candidates.push(
            directory
                .join("assets")
                .join("runtime")
                .join(RUNTIME_LIBRARY_FILE),
        );
        if let Some(parent) = directory.parent() {
            candidates.push(parent.join(RUNTIME_LIBRARY_FILE));
            candidates.push(parent.join("runtime").join(RUNTIME_LIBRARY_FILE));
            candidates.push(
                parent
                    .join("assets")
                    .join("runtime")
                    .join(RUNTIME_LIBRARY_FILE),
            );
        }
    }
    candidates.push(paths.checkout_runtime_dll.clone());
    candidates
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value: &OsString| !value.is_empty())
        .map(PathBuf::from)
}

/// Locates `onnxruntime.dll`.
///
/// User-managed external GPU runtimes in `%APPDATA%` / `%LOCALAPPDATA%` take
/// priority over the bundled CPU runtime, so dropping an official GPU runtime
/// there enables GPU acceleration without changing the repository or package.
pub fn runtime_library_path() -> Option<PathBuf> {
    let executable_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf));
    let checkout_runtime_dll = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("runtime")
        .join(RUNTIME_LIBRARY_FILE);
    let candidates = build_runtime_candidates(&RuntimeSearchPaths {
        explicit_dylib: env_path(DYLIB_ENV),
        explicit_runtime_dir: env_path(RUNTIME_DIR_ENV),
        appdata: env_path("APPDATA"),
        local_appdata: env_path("LOCALAPPDATA"),
        cwd: std::env::current_dir().ok(),
        executable_dir,
        checkout_runtime_dll,
    });
    candidates.into_iter().find(|path| path.is_file())
}

/// Returns the single process ONNX Runtime environment.
pub fn shared_environment() -> Result<Environment, String> {
    if let Some(result) = ENVIRONMENT.get() {
        return result.clone();
    }
    let _guard = ENVIRONMENT_INIT
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(result) = ENVIRONMENT.get() {
        return result.clone();
    }
    let initialized = initialize_environment();
    let _ = ENVIRONMENT.set(initialized.clone());
    initialized
}

fn initialize_environment() -> Result<Environment, String> {
    let dynamic_library = runtime_library_path().ok_or_else(|| {
        "未找到 onnxruntime.dll；请将 ONNX Runtime 运行时放在程序目录、assets/runtime/ 或 %APPDATA%\\raiden-health\\onnxruntime\\".to_string()
    })?;
    preload_runtime_companions(&dynamic_library);
    let environment = ort::init_from(&dynamic_library)
        .map_err(|error| {
            format!(
                "加载 ONNX Runtime {} 失败：{error}",
                dynamic_library.display()
            )
        })?
        .with_name("raiden-pose")
        .with_telemetry(false)
        .build()
        .map_err(|error| format!("ONNX Runtime 初始化失败：{error}"))?;
    Ok(environment)
}

/// Loads companion provider DLLs from a user-managed runtime directory before
/// `onnxruntime.dll` so `onnxruntime_providers_shared.dll` / `DirectML.dll` /
/// `onnxruntime_providers_cuda.dll` resolve next to the runtime instead of
/// requiring a modified `PATH`. Libraries stay loaded for the process lifetime.
#[cfg(windows)]
fn preload_runtime_companions(ort_dll: &Path) {
    let Some(directory) = ort_dll.parent() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut names: Vec<(u8, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".dll") || lower == RUNTIME_LIBRARY_FILE || lower == "onnxruntime.lib" {
            continue;
        }
        let priority = if lower == "directml.dll" {
            0
        } else if lower.starts_with("onnxruntime_providers_shared") {
            1
        } else if lower.starts_with("onnxruntime_providers_") {
            2
        } else if lower.starts_with("cud")
            || lower.starts_with("cublas")
            || lower.starts_with("curand")
            || lower.starts_with("nvrtc")
        {
            3
        } else {
            continue;
        };
        names.push((priority, path));
    }
    names.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
    if names.is_empty() {
        return;
    }
    let store = PRELOADED_RUNTIME_DLLS.get_or_init(|| Mutex::new(Vec::new()));
    let mut loaded = store.lock().unwrap_or_else(|poison| poison.into_inner());
    for (_, path) in names {
        let lower_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        // SAFETY: the runtime directory is user-managed local software and the
        // handles are intentionally pinned in `loaded` for the process lifetime.
        let result = unsafe {
            libloading::os::windows::Library::load_with_flags(
                &path,
                libloading::os::windows::LOAD_WITH_ALTERED_SEARCH_PATH,
            )
        };
        match result {
            Ok(library) => loaded.push(library),
            Err(error) => {
                warn!("加载 ONNX Runtime 伴随组件 {} 失败：{error}", lower_name);
            }
        }
    }
}

#[cfg(not(windows))]
fn preload_runtime_companions(_ort_dll: &Path) {}

/// Probes which GPU execution providers the loaded runtime advertises.
pub fn probe_ep_availability() -> EpAvailability {
    EpAvailability {
        cuda: CUDA::is_available().unwrap_or(false),
        directml: DirectML::is_available().unwrap_or(false),
    }
}

fn backend_label_zh(backend: AccelerationBackend) -> &'static str {
    match backend {
        AccelerationBackend::Cuda => "CUDA",
        AccelerationBackend::DirectMl => "DirectML",
        AccelerationBackend::Cpu => "CPU",
    }
}

/// Builds and commits an ONNX Runtime session with a specific backend.
fn build_session_for_backend(
    environment: &Environment,
    model_path: &Path,
    threads: usize,
    backend: AccelerationBackend,
) -> Result<Session, String> {
    let builder = Session::builder(environment).map_err(|error| error.to_string())?;
    let builder = builder
        .with_intra_threads(threads.max(1))
        .map_err(|error| error.to_string())?;
    let mut builder = match backend {
        AccelerationBackend::Cpu => builder,
        AccelerationBackend::Cuda => {
            let dispatch = CUDA::default()
                .with_device_id(0)
                .with_memory_limit(CUDA_ARENA_LIMIT_BYTES)
                .build()
                .error_on_failure();
            builder
                .with_execution_providers([dispatch])
                .map_err(|error| error.to_string())?
        }
        AccelerationBackend::DirectMl => {
            let dispatch = DirectML::default()
                .with_device_id(0)
                .build()
                .error_on_failure();
            builder
                .with_execution_providers([dispatch])
                .map_err(|error| error.to_string())?
        }
    };
    builder
        .commit_from_file(model_path)
        .map_err(|error| error.to_string())
}

/// Builds a CPU-only session (used for the optional 2D proposal model and for
/// inference-time GPU fallback).
pub fn build_cpu_session(
    environment: &Environment,
    model_path: &Path,
    threads: usize,
) -> Result<Session, String> {
    build_session_for_backend(environment, model_path, threads, AccelerationBackend::Cpu)
}

/// Resolves the requested execution provider with automatic CPU fallback.
///
/// The returned [`AccelerationStatus`] always describes the backend that
/// actually committed. Any GPU initialization/registration failure falls
/// through to the next candidate, ending at CPU; the function only returns
/// `Err` when even the CPU session cannot be created (for example a corrupted
/// model file).
pub fn create_accelerated_session(
    environment: &Environment,
    model_path: &Path,
    threads: usize,
    preference: ExecutionProviderPreference,
    invalid_notice: Option<&str>,
    allow_gpu: bool,
) -> Result<(Session, AccelerationStatus), String> {
    let availability = if allow_gpu && preference != ExecutionProviderPreference::Cpu {
        probe_ep_availability()
    } else {
        EpAvailability::default()
    };
    let candidates = if allow_gpu {
        candidate_backends(preference, availability)
    } else {
        vec![AccelerationBackend::Cpu]
    };
    let mut pre_notes: Vec<String> = Vec::new();
    if allow_gpu && preference != ExecutionProviderPreference::Cpu {
        match preference {
            ExecutionProviderPreference::Cuda if !availability.cuda => {
                pre_notes.push("ONNX Runtime 运行时未包含 CUDA 执行后端".to_string());
            }
            ExecutionProviderPreference::DirectMl if !availability.directml => {
                pre_notes.push("ONNX Runtime 运行时未包含 DirectML 执行后端".to_string());
            }
            ExecutionProviderPreference::Auto if !availability.cuda && !availability.directml => {
                pre_notes.push("ONNX Runtime 运行时未包含 CUDA/DirectML 执行后端".to_string());
            }
            _ => {}
        }
    }
    let mut created: Option<(Session, AccelerationBackend)> = None;
    let outcome = run_candidate_fallback(&candidates, |backend| {
        match build_session_for_backend(environment, model_path, threads, backend) {
            Ok(session) => {
                created = Some((session, backend));
                Ok(())
            }
            Err(detail) => Err(detail),
        }
    });
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(failure_notes) => {
            let mut all = pre_notes;
            all.extend(failure_notes);
            return Err(if all.is_empty() {
                "无法加载 ONNX 模型".to_string()
            } else {
                all.join("；")
            });
        }
    };
    let (session, backend) = created.expect("successful candidate produced a session");
    let mut failure_notes = pre_notes;
    failure_notes.extend(outcome.failure_notes.iter().cloned());
    let status = build_acceleration_status(backend, preference, invalid_notice, &failure_notes);
    if backend.is_gpu() {
        info!("离线 3D 姿态提取将使用 {} 推理", backend_label_zh(backend));
    } else if preference == ExecutionProviderPreference::Cpu {
        info!("{}", status.message_zh);
    } else {
        warn!("{}", status.message_zh);
    }
    Ok((session, status))
}

/// Creates a CPU fallback status after an inference-time GPU failure.
pub fn runtime_fallback_status(
    previous: &AccelerationStatus,
    failure_detail: &str,
) -> AccelerationStatus {
    let note = format!(
        "推理期间 GPU 执行失败，已回退 CPU（{}）",
        truncate(failure_detail, 120)
    );
    AccelerationStatus {
        backend: AccelerationBackend::Cpu,
        requested: previous.requested,
        message_zh: format!("{note}；{}", "已释放 GPU 会话并切换 CPU 继续解析"),
        ready: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ep_env_parses_case_insensitively_and_invalid_values_fall_back_to_cpu() {
        assert_eq!(
            parse_ep_preference(None).preference,
            ExecutionProviderPreference::Auto
        );
        assert_eq!(
            parse_ep_preference(Some("  ")).preference,
            ExecutionProviderPreference::Auto
        );
        assert_eq!(
            parse_ep_preference(Some("AUTO")).preference,
            ExecutionProviderPreference::Auto
        );
        assert_eq!(
            parse_ep_preference(Some("CuDa")).preference,
            ExecutionProviderPreference::Cuda
        );
        assert_eq!(
            parse_ep_preference(Some("DirectML")).preference,
            ExecutionProviderPreference::DirectMl
        );
        assert_eq!(
            parse_ep_preference(Some(" dml ")).preference,
            ExecutionProviderPreference::DirectMl
        );
        assert_eq!(
            parse_ep_preference(Some("CPU")).preference,
            ExecutionProviderPreference::Cpu
        );

        let invalid = parse_ep_preference(Some("metal"));
        assert_eq!(invalid.preference, ExecutionProviderPreference::Cpu);
        let notice = invalid.notice_zh.expect("invalid value notice");
        assert!(notice.contains("无法识别"), "{notice}");
        assert!(notice.contains("已回退 CPU"), "{notice}");
    }

    #[test]
    fn auto_candidate_order_prefers_cuda_then_directml_then_cpu() {
        let both = candidate_backends(
            ExecutionProviderPreference::Auto,
            EpAvailability {
                cuda: true,
                directml: true,
            },
        );
        assert_eq!(
            both,
            vec![
                AccelerationBackend::Cuda,
                AccelerationBackend::DirectMl,
                AccelerationBackend::Cpu
            ]
        );
        let dml_only = candidate_backends(
            ExecutionProviderPreference::Auto,
            EpAvailability {
                cuda: false,
                directml: true,
            },
        );
        assert_eq!(
            dml_only,
            vec![AccelerationBackend::DirectMl, AccelerationBackend::Cpu]
        );
        let cpu_only =
            candidate_backends(ExecutionProviderPreference::Auto, EpAvailability::default());
        assert_eq!(cpu_only, vec![AccelerationBackend::Cpu]);
    }

    #[test]
    fn explicit_gpu_preferences_skip_unavailable_or_other_gpu_providers() {
        let avail = EpAvailability {
            cuda: false,
            directml: true,
        };
        assert_eq!(
            candidate_backends(ExecutionProviderPreference::Cuda, avail),
            vec![AccelerationBackend::Cpu]
        );
        assert_eq!(
            candidate_backends(ExecutionProviderPreference::DirectMl, avail),
            vec![AccelerationBackend::DirectMl, AccelerationBackend::Cpu]
        );
        assert_eq!(
            candidate_backends(
                ExecutionProviderPreference::Cpu,
                EpAvailability {
                    cuda: true,
                    directml: true
                }
            ),
            vec![AccelerationBackend::Cpu]
        );
    }

    #[test]
    fn gpu_initialization_failure_falls_back_to_cpu_with_chinese_status() {
        let candidates = [
            AccelerationBackend::Cuda,
            AccelerationBackend::DirectMl,
            AccelerationBackend::Cpu,
        ];
        let outcome = run_candidate_fallback(&candidates, |backend| match backend {
            AccelerationBackend::Cuda => Err("cudart64_13.dll not found".to_string()),
            AccelerationBackend::DirectMl => Err("D3D12 device removed".to_string()),
            AccelerationBackend::Cpu => Ok(()),
        })
        .expect("CPU fallback succeeds");
        assert_eq!(outcome.backend, AccelerationBackend::Cpu);
        assert_eq!(outcome.failure_notes.len(), 2);
        assert!(outcome.failure_notes[0].contains("CUDA 执行后端初始化失败"));
        assert!(
            outcome.failure_notes[1].contains("DirectML 执行后端初始化失败"),
            "{:?}",
            outcome.failure_notes
        );

        let status = build_acceleration_status(
            outcome.backend,
            ExecutionProviderPreference::Auto,
            None,
            &outcome.failure_notes,
        );
        assert_eq!(status.backend, AccelerationBackend::Cpu);
        assert!(
            status
                .message_zh
                .contains("未检测到可用 GPU 加速，已回退 CPU")
        );
        assert!(status.message_zh.contains("DirectML"));
        assert_eq!(status.badge_zh(), "CPU");
    }

    #[test]
    fn all_candidates_failing_reports_accumulated_reasons() {
        let candidates = [AccelerationBackend::DirectMl, AccelerationBackend::Cpu];
        let failure = run_candidate_fallback(&candidates, |_| Err("boom".to_string()))
            .expect_err("all candidates fail");
        assert_eq!(failure.len(), 2);
        assert!(failure[0].contains("DirectML"));
        assert!(failure[1].contains("CPU"));
    }

    #[test]
    fn status_messages_cover_gpu_forced_cpu_and_invalid_env() {
        let gpu = build_acceleration_status(
            AccelerationBackend::DirectMl,
            ExecutionProviderPreference::Auto,
            None,
            &[],
        );
        assert_eq!(gpu.badge_zh(), "GPU · DirectML");
        assert_eq!(gpu.message_zh, "已启用 GPU 加速（DirectML）");
        assert!(gpu.is_gpu());

        let cuda = build_acceleration_status(
            AccelerationBackend::Cuda,
            ExecutionProviderPreference::Cuda,
            None,
            &[],
        );
        assert_eq!(cuda.badge_zh(), "GPU · CUDA");
        assert_eq!(cuda.message_zh, "已启用 GPU 加速（CUDA）");

        let forced = build_acceleration_status(
            AccelerationBackend::Cpu,
            ExecutionProviderPreference::Cpu,
            None,
            &[],
        );
        assert_eq!(forced.badge_zh(), "CPU");
        assert!(forced.message_zh.contains("RAIDEN_POSE3D_EP=cpu"));

        let pending = AccelerationStatus::pending();
        assert!(!pending.ready);
        assert_eq!(pending.badge_zh(), "检测中");

        let fallback = build_acceleration_status(
            AccelerationBackend::Cpu,
            ExecutionProviderPreference::Auto,
            None,
            &[],
        );
        assert!(
            fallback
                .message_zh
                .contains("未检测到可用 GPU 加速，已回退 CPU")
        );

        let runtime = runtime_fallback_status(&gpu, "device lost");
        assert_eq!(runtime.backend, AccelerationBackend::Cpu);
        assert!(runtime.message_zh.contains("已回退 CPU"));
        assert!(runtime.message_zh.contains("device lost"));
    }

    #[test]
    fn runtime_candidates_prioritize_explicit_and_user_runtime_directories() {
        let root = Path::new("root");
        let candidates = build_runtime_candidates(&RuntimeSearchPaths {
            explicit_dylib: Some(root.join("explicit/onnxruntime.dll")),
            explicit_runtime_dir: Some(root.join("env-runtime")),
            appdata: Some(root.join("appdata")),
            local_appdata: Some(root.join("local")),
            cwd: Some(root.join("cwd")),
            executable_dir: Some(root.join("exe")),
            checkout_runtime_dll: root.join("checkout/assets/runtime/onnxruntime.dll"),
        });
        assert_eq!(candidates[0], root.join("explicit/onnxruntime.dll"));
        assert_eq!(candidates[1], root.join("env-runtime/onnxruntime.dll"));
        assert_eq!(
            candidates[2],
            root.join("appdata/raiden-health/onnxruntime/onnxruntime.dll")
        );
        assert_eq!(
            candidates[3],
            root.join("local/raiden-health/onnxruntime/onnxruntime.dll")
        );
        let appdata_index = candidates
            .iter()
            .position(|path| path.ends_with("raiden-health/onnxruntime/onnxruntime.dll"))
            .unwrap();
        let checkout_index = candidates
            .iter()
            .position(|path| path.ends_with("checkout/assets/runtime/onnxruntime.dll"))
            .unwrap();
        assert!(appdata_index < checkout_index);
        assert_eq!(
            candidates.last().unwrap(),
            &root.join("checkout/assets/runtime/onnxruntime.dll")
        );
    }
}
