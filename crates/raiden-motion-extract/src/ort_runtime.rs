//! Shared process-wide ONNX Runtime environment and runtime library lookup.
//!
//! `ort` allows exactly one environment per process and never clears its global
//! slot. Both the live camera pose pipeline (`raiden-app::pose::engine`) and
//! this offline video extraction crate create sessions in the same process, so
//! they must share one environment. Keeping it here lets every session reuse
//! the single `onnxruntime.dll` loaded via `ort::init_from` (`load-dynamic`).

use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use ort::environment::Environment;

static ENVIRONMENT: OnceLock<Result<Environment, String>> = OnceLock::new();
static ENVIRONMENT_INIT: Mutex<()> = Mutex::new(());

/// Locates `onnxruntime.dll`.
///
/// `RAIDEN_ORT_DYLIB` wins; then the executable directory, `assets/runtime/`
/// and the checkout used during development.
pub fn runtime_library_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("RAIDEN_ORT_DYLIB") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    let mut candidates = vec![
        PathBuf::from("onnxruntime.dll"),
        PathBuf::from("assets/runtime/onnxruntime.dll"),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/runtime/onnxruntime.dll"),
    ];
    if let Ok(executable) = std::env::current_exe()
        && let Some(directory) = executable.parent()
    {
        candidates.push(directory.join("onnxruntime.dll"));
        candidates.push(directory.join("runtime").join("onnxruntime.dll"));
        candidates.push(directory.join("assets/runtime/onnxruntime.dll"));
        if let Some(parent) = directory.parent() {
            candidates.push(parent.join("onnxruntime.dll"));
            candidates.push(parent.join("runtime").join("onnxruntime.dll"));
            candidates.push(parent.join("assets/runtime/onnxruntime.dll"));
        }
    }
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
        "未找到 onnxruntime.dll；请将 ONNX Runtime 运行时放在程序目录或 assets/runtime/".to_string()
    })?;
    let environment = ort::init_from(&dynamic_library)
        .map_err(|error| {
            format!(
                "加载 ONNX Runtime {} 失败：{error}",
                dynamic_library.display()
            )
        })?
        .with_name("raiden-pose")
        .build()
        .map_err(|error| format!("ONNX Runtime 初始化失败：{error}"))?;
    Ok(environment)
}

use std::path::Path;
