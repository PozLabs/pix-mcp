//! Launch tool logic: start executables with PIX attached.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use rmcp::schemars;
use serde::{Deserialize, Serialize};

use crate::pix::PixTool;
use crate::pix::pixtool::LaunchSpec;

/// Owned launch inputs shared by every tool that starts an application.
pub(super) struct LaunchInputs {
    exe_path: PathBuf,
    args: Vec<String>,
    working_dir: Option<PathBuf>,
    env: Vec<(String, String)>,
}

impl LaunchInputs {
    pub(super) fn new(
        exe_path: &str,
        args: Option<Vec<String>>,
        working_dir: Option<String>,
        env: Option<BTreeMap<String, String>>,
    ) -> Self {
        Self {
            exe_path: PathBuf::from(exe_path),
            args: args.unwrap_or_default(),
            working_dir: working_dir.map(PathBuf::from),
            env: env.unwrap_or_default().into_iter().collect(),
        }
    }

    pub(super) fn spec(&self) -> LaunchSpec<'_> {
        LaunchSpec {
            exe_path: &self.exe_path,
            args: &self.args,
            working_dir: self.working_dir.as_deref(),
            env: &self.env,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LaunchArgs {
    /// Path to the executable to launch.
    pub exe_path: String,
    /// Command line arguments to pass to the executable.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Working directory for the executable.
    #[serde(default)]
    pub working_dir: Option<String>,
    /// Environment variables for the application (pixtool `--setenv`). Values
    /// must not contain spaces, quotes, or control characters.
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LaunchAndCaptureArgs {
    /// Path to the executable to launch.
    pub exe_path: String,
    /// Command line arguments to pass to the executable.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Path to save the capture file (.wpix). If omitted, open the capture in PIX.
    #[serde(default)]
    pub capture_file: Option<String>,
    /// Working directory for the executable.
    #[serde(default)]
    pub working_dir: Option<String>,
    /// Environment variables for the application (pixtool `--setenv`).
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
}

/// Result of a launch operation.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct LaunchReport {
    pub success: bool,
    /// Process ID of the pixtool launcher, not the target application. For a
    /// completed capture this launcher may already have exited.
    pub process_id: u32,
    /// Process ID of the launched application when it could be identified.
    /// Pass it to pix_gpu_capture to capture at a moment of your choosing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_process_id: Option<u32>,
    /// Human-readable status message.
    pub message: String,
}

pub async fn handle_pix_launch(args: LaunchArgs) -> Result<LaunchReport> {
    let inputs = LaunchInputs::new(&args.exe_path, args.args, args.working_dir, args.env);
    let result = PixTool::launch(&inputs.spec()).await?;

    Ok(LaunchReport {
        success: true,
        process_id: result.process_id,
        target_process_id: result.target_process_id,
        message: result.message,
    })
}

pub async fn handle_pix_launch_and_capture(args: LaunchAndCaptureArgs) -> Result<LaunchReport> {
    let inputs = LaunchInputs::new(&args.exe_path, args.args, args.working_dir, args.env);
    let capture_file = match args.capture_file {
        Some(path) => Some(super::capture::normalize_wpix_output(
            &path,
            "capture_file",
        )?),
        None => None,
    };

    let result = PixTool::launch_and_capture(&inputs.spec(), capture_file.as_deref()).await?;

    Ok(LaunchReport {
        success: true,
        process_id: result.process_id,
        target_process_id: result.target_process_id,
        message: result.message,
    })
}
