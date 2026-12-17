//! Capture tool logic: GPU and timing captures via `pixtool.exe`.
//!
//! Captures are taken by `pixtool.exe`, which injects the PIX capturer into the
//! target process. The in-process `pix3.h` capture API is intentionally not
//! used, since it can only capture the process that loads it.
//!
//! `output_path` is optional on the argument types so that a missing value can
//! be resolved via elicitation (or returned as a tool error) rather than a
//! protocol error (SEP-1303). The tool layer resolves it before calling here.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use rmcp::schemars;
use serde::{Deserialize, Serialize};

use super::launch::LaunchInputs;
use crate::pix::PixTool;
use crate::pix::pixtool::{TimingCaptureOptions, TimingExtendedOptions};
use crate::security;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GpuCaptureArgs {
    /// Process ID (PID) of the running DX12 application to capture.
    #[schemars(range(min = 1))]
    pub process_id: u32,
    /// Path to save the capture file (.wpix extension).
    #[serde(default)]
    pub output_path: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GpuCaptureLaunchArgs {
    /// Path to the executable to launch.
    pub exe_path: String,
    /// Command line arguments to pass to the executable.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Path to save the capture file (.wpix extension).
    #[serde(default)]
    pub output_path: Option<String>,
    /// Working directory for the executable.
    #[serde(default)]
    pub working_dir: Option<String>,
    /// Environment variables for the application (pixtool `--setenv`).
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    /// Bound the capture to this many frames (default 1, range 1..=120).
    #[serde(default)]
    #[schemars(range(min = 1, max = 120))]
    pub frames: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgrammaticCaptureArgs {
    /// Path to an executable instrumented to trigger a PIX programmatic capture.
    pub exe_path: String,
    /// Command line arguments to pass to the executable.
    #[serde(default)]
    pub args: Option<Vec<String>>,
    /// Path to save the single programmatic capture (.wpix extension).
    #[serde(default)]
    pub output_path: Option<String>,
    /// Working directory for the executable.
    #[serde(default)]
    pub working_dir: Option<String>,
    /// Environment variables for the application (pixtool `--setenv`).
    #[serde(default)]
    pub env: Option<BTreeMap<String, String>>,
    /// Maximum time to wait for the application's capture trigger. Defaults to
    /// 600 seconds; range 1..=1800. Timeout terminates the managed process tree.
    #[serde(default)]
    #[schemars(range(min = 1, max = 1800))]
    pub timeout_seconds: Option<u32>,
}

/// Documented timing-capture profiles. Individual fields on
/// [`TimingCaptureArgs`] can override a profile.
#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimingCapturePreset {
    /// PIX defaults: CPU samples/callstacks and GPU timings at 1000 samples/s.
    #[default]
    Balanced,
    /// Maximum documented CPU sampling rate with callstacks and GPU timings.
    CpuDetailed,
    /// GPU timings without CPU samples or context-switch callstacks.
    GpuOnly,
    /// CPU samples/callstacks without GPU timings.
    CpuOnly,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimingCaptureArgs {
    /// Process ID (PID) of the running application to capture.
    #[schemars(range(min = 1))]
    pub process_id: u32,
    /// Path to save the capture file (.wpix extension).
    #[serde(default)]
    pub output_path: Option<String>,
    /// Duration in milliseconds (default 100, range 1..=600000).
    #[serde(default)]
    #[schemars(range(min = 1, max = 600000))]
    pub duration_ms: Option<u32>,
    /// Capture profile (default: balanced). Explicit options below override it.
    #[serde(default)]
    pub preset: Option<TimingCapturePreset>,
    /// CPU samples per second (1..=8000). Has no meaning when CPU samples are disabled.
    #[serde(default)]
    #[schemars(range(min = 1, max = 8000))]
    pub sample_rate: Option<u32>,
    /// Include CPU samples. Defaults according to the selected preset.
    #[serde(default)]
    pub include_cpu_samples: Option<bool>,
    /// Include context-switch callstacks. Defaults according to the selected preset.
    #[serde(default)]
    pub include_callstacks: Option<bool>,
    /// Include GPU timings. Defaults according to the selected preset.
    #[serde(default)]
    pub include_gpu_timings: Option<bool>,
    /// Include GPU memory usage (default true; part of the GPU timing stream).
    /// Setting false requires PIX 2612 or newer.
    #[serde(default)]
    pub include_gpu_memory: Option<bool>,
    /// Capture file I/O events (PIX 2612+).
    #[serde(default)]
    pub file_io: Option<bool>,
    /// Capture page fault events (PIX 2612+).
    #[serde(default)]
    pub page_faults: Option<bool>,
    /// Capture VirtualAlloc/VirtualFree events (PIX 2612+).
    #[serde(default)]
    pub virtual_alloc_events: Option<bool>,
    /// Capture heap allocation events (PIX 2612+).
    #[serde(default)]
    pub heap_alloc_events: Option<bool>,
    /// Minimal D3D12 runtime instrumentation: GPU timings for PIX events,
    /// markers, and command list executions only (PIX 2612+, Agility SDK 1.717+).
    #[serde(default)]
    pub minimal_instrumentation: Option<bool>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListCapturesArgs {
    /// Directory to search for capture files (defaults to the current directory).
    #[serde(default)]
    pub directory: Option<String>,
    /// Zero-based result offset (default 0).
    #[serde(default)]
    pub offset: Option<usize>,
    /// Maximum captures to return (default 100, maximum 500).
    #[serde(default)]
    #[schemars(range(min = 1, max = 500))]
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenCaptureArgs {
    /// Path to the capture file to open in the PIX GUI.
    pub capture_path: String,
}

/// Result of a capture operation.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct CaptureReport {
    pub success: bool,
    pub message: String,
    pub output_path: String,
    pub pixtool_output: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct TimingCaptureSettingsReport {
    pub preset: TimingCapturePreset,
    pub duration_ms: u32,
    /// Effective rate, including PIX's documented 1000 samples/s default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    pub cpu_samples: bool,
    pub callstacks: bool,
    pub gpu_timings: bool,
    pub gpu_memory: bool,
    pub file_io: bool,
    pub page_faults: bool,
    pub virtual_alloc_events: bool,
    pub heap_alloc_events: bool,
    pub minimal_instrumentation: bool,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct TimingCaptureReport {
    pub success: bool,
    pub message: String,
    pub output_path: String,
    pub pixtool_output: String,
    pub note: String,
    pub settings: TimingCaptureSettingsReport,
}

/// A single capture file entry.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct CaptureEntry {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    /// Last-modified time as seconds since the Unix epoch.
    pub modified: Option<u64>,
}

/// Result of `pix_list_captures`.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct CaptureListReport {
    pub success: bool,
    pub directory: String,
    /// Total captures found before pagination.
    pub total_count: usize,
    pub offset: usize,
    pub returned: usize,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<usize>,
    /// Number of captures in this response (kept for compatibility).
    pub count: usize,
    pub captures: Vec<CaptureEntry>,
}

/// Generic success message result.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct MessageReport {
    pub success: bool,
    pub message: String,
}

/// Normalize an output with no extension, while rejecting directories and a
/// conflicting extension instead of silently writing to a different path.
pub(super) fn normalize_wpix_output(raw: &str, label: &str) -> Result<PathBuf> {
    if raw.trim().is_empty() {
        return Err(anyhow::anyhow!("{label} must not be empty"));
    }
    let path = PathBuf::from(raw);
    // Relative outputs are written below the capture directory, so check the
    // resolved location rather than the server's working directory.
    let resolved = security::resolve_artifact_path(&path, label)?;
    if resolved.is_dir() {
        return Err(anyhow::anyhow!(
            "{label} must name a file, not a directory: {}",
            path.display()
        ));
    }
    match path.extension().and_then(|extension| extension.to_str()) {
        None => Ok(path.with_extension("wpix")),
        Some(extension) if extension.eq_ignore_ascii_case("wpix") => Ok(path),
        Some(_) => Err(anyhow::anyhow!(
            "{label} must end with .wpix: {}",
            path.display()
        )),
    }
}

/// Resolve a (possibly elicited) output path string, returning an actionable
/// tool error if it is still missing.
fn require_output_path(output_path: Option<String>) -> Result<PathBuf> {
    let raw = output_path.ok_or_else(|| {
        anyhow::anyhow!("output_path is required: provide a path to save the .wpix capture")
    })?;
    normalize_wpix_output(&raw, "output_path")
}

pub async fn handle_pix_gpu_capture(args: GpuCaptureArgs) -> Result<CaptureReport> {
    let output_path = require_output_path(args.output_path)?;
    let result = PixTool::gpu_capture_process(args.process_id, &output_path).await?;

    Ok(CaptureReport {
        success: true,
        message: result.message,
        output_path: result.output_path.to_string_lossy().to_string(),
        pixtool_output: result.stdout,
        note: None,
    })
}

pub async fn handle_pix_gpu_capture_launch(args: GpuCaptureLaunchArgs) -> Result<CaptureReport> {
    let output_path = require_output_path(args.output_path)?;
    let inputs = LaunchInputs::new(&args.exe_path, args.args, args.working_dir, args.env);

    let result = PixTool::gpu_capture_launch(&inputs.spec(), &output_path, args.frames).await?;

    Ok(CaptureReport {
        success: true,
        message: result.message,
        output_path: result.output_path.to_string_lossy().to_string(),
        pixtool_output: result.stdout,
        note: None,
    })
}

pub async fn handle_pix_programmatic_capture(
    args: ProgrammaticCaptureArgs,
) -> Result<CaptureReport> {
    let output_path = require_output_path(args.output_path)?;
    let inputs = LaunchInputs::new(&args.exe_path, args.args, args.working_dir, args.env);

    let result =
        PixTool::programmatic_capture_launch(&inputs.spec(), &output_path, args.timeout_seconds)
            .await?;

    Ok(CaptureReport {
        success: true,
        message: result.message,
        output_path: result.output_path.to_string_lossy().to_string(),
        pixtool_output: result.stdout,
        note: Some(
            "The target application, not pix-mcp, selected the captured region through PIX's programmatic capture API."
                .to_string(),
        ),
    })
}

fn resolve_timing_options(
    args: &TimingCaptureArgs,
) -> Result<(TimingCapturePreset, TimingCaptureOptions)> {
    let preset = args.preset.unwrap_or_default();
    let (preset_sample_rate, preset_cpu_samples, preset_callstacks, preset_gpu_timings) =
        match preset {
            TimingCapturePreset::Balanced => (None, true, true, true),
            TimingCapturePreset::CpuDetailed => (Some(8_000), true, true, true),
            TimingCapturePreset::GpuOnly => (None, false, false, true),
            TimingCapturePreset::CpuOnly => (None, true, true, false),
        };

    let cpu_samples = args.include_cpu_samples.unwrap_or(preset_cpu_samples);
    let sample_rate = match (args.sample_rate, cpu_samples) {
        (Some(rate), _) => Some(rate),
        (None, true) => preset_sample_rate,
        // If an explicit boolean disables CPU sampling, discard the preset's
        // rate rather than passing an option that PIX documents as ineffective.
        (None, false) => None,
    };
    let gpu_timings = args.include_gpu_timings.unwrap_or(preset_gpu_timings);
    if !gpu_timings && args.include_gpu_memory == Some(true) {
        return Err(anyhow::anyhow!(
            "include_gpu_memory requires GPU timings; PIX excludes GPU memory usage when GPU \
             timings are disabled"
        ));
    }
    let options = TimingCaptureOptions::new(
        args.duration_ms,
        sample_rate,
        cpu_samples,
        args.include_callstacks.unwrap_or(preset_callstacks),
        gpu_timings,
    )?
    .with_extended(TimingExtendedOptions {
        gpu_memory: args.include_gpu_memory.unwrap_or(true),
        file_io: args.file_io.unwrap_or(false),
        page_faults: args.page_faults.unwrap_or(false),
        virtual_alloc_events: args.virtual_alloc_events.unwrap_or(false),
        heap_alloc_events: args.heap_alloc_events.unwrap_or(false),
        minimal_instrumentation: args.minimal_instrumentation.unwrap_or(false),
    });
    Ok((preset, options))
}

pub async fn handle_pix_timing_capture(args: TimingCaptureArgs) -> Result<TimingCaptureReport> {
    let (preset, options) = resolve_timing_options(&args)?;
    let output_path = require_output_path(args.output_path)?;
    let result = PixTool::timing_capture_process(args.process_id, &output_path, &options).await?;

    Ok(TimingCaptureReport {
        success: true,
        message: result.message,
        output_path: result.output_path.to_string_lossy().to_string(),
        pixtool_output: result.stdout,
        note: "Timing captures require administrator privileges. pix-mcp does not parse Timing Captures; query this file with PIX's own PixTimingCapturesMcp server (see pix_status companions) or open it in PIX."
            .to_string(),
        settings: TimingCaptureSettingsReport {
            preset,
            duration_ms: options.duration_ms,
            sample_rate: options.effective_sample_rate(),
            cpu_samples: options.cpu_samples,
            callstacks: options.callstacks,
            gpu_timings: options.gpu_timings,
            gpu_memory: options.extended.gpu_memory,
            file_io: options.extended.file_io,
            page_faults: options.extended.page_faults,
            virtual_alloc_events: options.extended.virtual_alloc_events,
            heap_alloc_events: options.extended.heap_alloc_events,
            minimal_instrumentation: options.extended.minimal_instrumentation,
        },
    })
}

pub async fn handle_pix_list_captures(args: ListCapturesArgs) -> Result<CaptureListReport> {
    const MAX_LIMIT: usize = 500;
    let limit = args.limit.unwrap_or(100);
    if limit == 0 || limit > MAX_LIMIT {
        return Err(anyhow::anyhow!("limit must be between 1 and {MAX_LIMIT}"));
    }
    let offset = args.offset.unwrap_or(0);
    let directory = match args.directory {
        Some(directory) if directory.trim().is_empty() => {
            return Err(anyhow::anyhow!("directory must not be empty"));
        }
        Some(directory) => PathBuf::from(directory),
        None => security::capture_directory()?,
    };
    let directory = security::validate_input_directory(&directory, "Capture directory")?;

    let scan_directory = directory.clone();
    let captures = tokio::task::spawn_blocking(move || PixTool::list_captures(&scan_directory))
        .await
        .map_err(|error| anyhow::anyhow!("Capture directory scan task failed: {error}"))??;
    let total_count = captures.len();
    let offset = offset.min(total_count);
    let entries: Vec<CaptureEntry> = captures
        .iter()
        .skip(offset)
        .take(limit)
        .map(|c| CaptureEntry {
            path: c.path.to_string_lossy().to_string(),
            name: c.name.clone(),
            size_bytes: c.size_bytes,
            modified: c
                .modified
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs()),
        })
        .collect();
    let returned = entries.len();
    let next = offset.saturating_add(returned);
    let truncated = next < total_count;

    Ok(CaptureListReport {
        success: true,
        directory: directory.to_string_lossy().to_string(),
        total_count,
        offset,
        returned,
        truncated,
        next_offset: truncated.then_some(next),
        count: returned,
        captures: entries,
    })
}

pub async fn handle_pix_open_capture(args: OpenCaptureArgs) -> Result<MessageReport> {
    if args.capture_path.trim().is_empty() {
        return Err(anyhow::anyhow!("capture_path must not be empty"));
    }
    let capture_path = PathBuf::from(&args.capture_path);
    // Resolve relative IDs against the capture directory, like every other
    // capture-consuming tool, before checking existence.
    let resolved = security::resolve_artifact_path(&capture_path, "Capture path")?;
    if !resolved.is_file() {
        return Err(anyhow::anyhow!(
            "Capture file not found: {}. Use pix_list_captures to find captures.",
            capture_path.display()
        ));
    }

    PixTool::open_capture(&capture_path).await?;

    Ok(MessageReport {
        success: true,
        message: format!("Opened capture in PIX: {}", capture_path.display()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wpix_output_normalization_rejects_directories_and_conflicting_extensions() {
        let directory = tempfile::tempdir().expect("test directory");
        assert!(normalize_wpix_output(&directory.path().to_string_lossy(), "output_path").is_err());
        assert!(normalize_wpix_output("capture.png", "output_path").is_err());
        assert_eq!(
            normalize_wpix_output("capture", "output_path").expect("append extension"),
            PathBuf::from("capture.wpix")
        );
        assert_eq!(
            normalize_wpix_output("capture.WPIX", "output_path").expect("accept extension"),
            PathBuf::from("capture.WPIX")
        );
    }

    fn timing_args() -> TimingCaptureArgs {
        TimingCaptureArgs {
            process_id: 42,
            output_path: Some("capture.wpix".to_string()),
            duration_ms: None,
            preset: None,
            sample_rate: None,
            include_cpu_samples: None,
            include_callstacks: None,
            include_gpu_timings: None,
            include_gpu_memory: None,
            file_io: None,
            page_faults: None,
            virtual_alloc_events: None,
            heap_alloc_events: None,
            minimal_instrumentation: None,
        }
    }

    #[test]
    fn timing_presets_resolve_to_effective_documented_options() {
        let args = TimingCaptureArgs {
            duration_ms: Some(5_000),
            preset: Some(TimingCapturePreset::CpuDetailed),
            include_callstacks: Some(false),
            ..timing_args()
        };
        let (preset, options) = resolve_timing_options(&args).expect("resolve preset");
        assert!(matches!(preset, TimingCapturePreset::CpuDetailed));
        assert_eq!(options.duration_ms, 5_000);
        assert_eq!(options.effective_sample_rate(), Some(8_000));
        assert!(options.cpu_samples);
        assert!(!options.callstacks);
        assert!(options.gpu_timings);
    }

    #[test]
    fn explicit_cpu_disable_drops_a_presets_implicit_sample_rate() {
        let args = TimingCaptureArgs {
            preset: Some(TimingCapturePreset::CpuDetailed),
            include_cpu_samples: Some(false),
            ..timing_args()
        };
        let (_, options) = resolve_timing_options(&args).expect("resolve override");
        assert_eq!(options.effective_sample_rate(), None);
        assert!(!options.cpu_samples);
    }

    #[test]
    fn timing_options_allow_low_overhead_trace_without_samples_or_gpu_timings() {
        let args = TimingCaptureArgs {
            include_cpu_samples: Some(false),
            include_callstacks: Some(false),
            include_gpu_timings: Some(false),
            ..timing_args()
        };
        let (_, options) = resolve_timing_options(&args).expect("resolve low-overhead trace");
        assert!(!options.cpu_samples);
        assert!(!options.callstacks);
        assert!(!options.gpu_timings);
        assert!(
            !options.extended.gpu_memory,
            "GPU memory follows GPU timings"
        );
    }

    #[test]
    fn pix_2612_timing_options_are_opt_in_and_consistent() {
        let (_, defaults) = resolve_timing_options(&timing_args()).expect("defaults");
        assert!(defaults.extended.gpu_memory);
        assert!(!defaults.extended.file_io);

        let args = TimingCaptureArgs {
            include_gpu_memory: Some(false),
            file_io: Some(true),
            page_faults: Some(true),
            ..timing_args()
        };
        let (_, options) = resolve_timing_options(&args).expect("extended options");
        assert!(!options.extended.gpu_memory);
        assert!(options.extended.file_io);
        assert!(options.extended.page_faults);

        let conflicting = TimingCaptureArgs {
            include_gpu_timings: Some(false),
            include_gpu_memory: Some(true),
            ..timing_args()
        };
        assert!(resolve_timing_options(&conflicting).is_err());
    }

    #[tokio::test]
    async fn capture_listing_is_paginated_and_reports_the_total() {
        let directory = tempfile::tempdir().expect("test directory");
        for name in ["one.wpix", "two.wpix", "three.wpix"] {
            std::fs::write(directory.path().join(name), b"capture").expect("write capture");
        }
        std::fs::write(directory.path().join("ignored.txt"), b"not a capture")
            .expect("write ignored file");

        let report = handle_pix_list_captures(ListCapturesArgs {
            directory: Some(directory.path().to_string_lossy().into_owned()),
            offset: Some(1),
            limit: Some(1),
        })
        .await
        .expect("list captures");

        assert_eq!(report.total_count, 3);
        assert_eq!(report.offset, 1);
        assert_eq!(report.returned, 1);
        assert_eq!(report.count, 1);
        assert!(report.truncated);
        assert_eq!(report.next_offset, Some(2));
        assert_eq!(report.captures.len(), 1);
    }
}
