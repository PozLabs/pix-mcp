//! Consolidated workflow tool: launch + GPU capture + frame analysis.

use std::collections::BTreeMap;

use anyhow::Result;
use rmcp::schemars;
use serde::{Deserialize, Serialize};

use super::analysis::{FrameAnalysisOptions, FrameInsights, analyze_frame_insights};
use super::launch::LaunchInputs;
use crate::pix::PixTool;
use crate::pix::pixtool::ReplayOptions;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CaptureAndAnalyzeArgs {
    /// Path to the executable to launch and capture.
    pub exe_path: String,
    /// Command line arguments to pass to the executable.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Path to save the capture (.wpix). Resolved via elicitation if omitted.
    #[serde(default)]
    pub output_path: Option<String>,
    /// Working directory for the executable.
    #[serde(default)]
    pub working_dir: Option<String>,
    /// Environment variables for the application (pixtool `--setenv`).
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    /// Also extract a screenshot of the final frame (default: true).
    #[serde(default)]
    pub include_screenshot: Option<bool>,
    /// Bound the capture to this many frames (e.g. 1) so pixtool finishes
    /// promptly and closes the launched app.
    #[serde(default)]
    #[schemars(range(min = 1, max = 120))]
    pub frames: Option<u32>,
}

/// Combined result of launch + capture + analysis.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct CaptureAndAnalyzeReport {
    pub success: bool,
    pub capture_path: String,
    pub capture_message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub insights: Option<FrameInsights>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub screenshot_path: Option<String>,
    /// Non-fatal failures after a capture was successfully saved.
    pub warnings: Vec<String>,
    /// Suggested follow-up tool calls.
    pub next_steps: Vec<String>,
}

pub async fn handle_pix_capture_and_analyze(
    args: CaptureAndAnalyzeArgs,
) -> Result<CaptureAndAnalyzeReport> {
    let raw_output = args.output_path.ok_or_else(|| {
        anyhow::anyhow!("output_path is required: provide a path to save the .wpix capture")
    })?;
    let output_path = super::capture::normalize_wpix_output(&raw_output, "output_path")?;
    let inputs = LaunchInputs::new(&args.exe_path, args.args, args.working_dir, args.env);

    // 1. Launch + capture.
    let capture = PixTool::gpu_capture_launch(&inputs.spec(), &output_path, args.frames).await?;
    let capture_path = capture.output_path.to_string_lossy().to_string();

    // 2. Heuristic frame analysis (with GPU timing counters).
    let mut warnings = Vec::new();
    let insights =
        match analyze_frame_insights(&capture_path, FrameAnalysisOptions::default()).await {
            Ok(insights) => Some(insights),
            Err(error) => {
                warnings.push(format!(
                    "Frame analysis failed after the capture was saved: {error}"
                ));
                None
            }
        };

    // 3. Optional screenshot of the final frame (saved, not embedded).
    let screenshot_path = if args.include_screenshot.unwrap_or(true) {
        let png = output_path
            .with_extension("png")
            .to_string_lossy()
            .to_string();
        match super::analysis::handle_pix_get_screenshot(super::analysis::ScreenshotRequest {
            capture_path: capture_path.clone(),
            output_path: png,
            depth: false,
            marker: None,
            global_id: None,
            rtv_index: None,
            embed_image: false,
            max_dimension: 1280,
            replace_existing: false,
            replay: ReplayOptions::default(),
        })
        .await
        {
            Ok(res) => Some(res.report.output_path),
            Err(e) => {
                tracing::warn!(
                    "screenshot during capture_and_analyze failed: {}",
                    crate::security::sanitize_process_output(&e.to_string())
                );
                warnings.push(format!(
                    "Screenshot extraction failed after the capture was saved: {e}"
                ));
                None
            }
        }
    } else {
        None
    };

    let tool_args = serde_json::json!({ "capture_path": capture_path.clone() });
    let mut next_steps = vec![
        format!("Open in PIX GUI: pix_open_capture {tool_args}"),
        format!("Full event list: pix_get_event_list {tool_args}"),
        format!("Debug-layer validation: pix_run_analysis {tool_args}"),
    ];
    if let Some(column) = insights
        .as_ref()
        .and_then(|insights| insights.timing_column.as_deref())
    {
        // Reuses the cached timing export, so no additional replay is needed.
        let hottest = serde_json::json!({
            "capture_path": capture_path.clone(),
            "counters": super::analysis::GPU_TIMING_COUNTER_PATTERN,
            "sort_by": column,
            "columns": [column],
        });
        next_steps.insert(1, format!("Hottest events: pix_get_event_list {hottest}"));
    }

    Ok(CaptureAndAnalyzeReport {
        // Reaching this point means the primary operation (the no-clobber
        // capture) completed. Analysis and screenshot failures are explicitly
        // non-fatal and are surfaced through `warnings` so clients do not
        // retry into an already-existing capture path.
        success: true,
        capture_path,
        capture_message: capture.message,
        insights,
        screenshot_path,
        warnings,
        next_steps,
    })
}
