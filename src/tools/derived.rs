//! Tools that derive new artifacts from an existing GPU capture: region
//! recaptures, High Frequency Counter exports, and format upgrades.

use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use csv::ReaderBuilder;
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

use super::analysis::{
    ANALYSIS_TIMEOUT, MAX_INLINE_PROCESS_OUTPUT_BYTES, ReplayArgs, fresh_temp_path_async,
    persist_temp_path_async, public_process_output, replay_options, require_capture_file_async,
    truncate_utf8, validate_artifact_command_output,
};
use super::capture::normalize_wpix_output;
use crate::pix::PixTool;
use crate::pix::pixtool::{
    PendingCaptureOutput, PixtoolLane, open_capture_command, push_value_option, run_pixtool_command,
};
use crate::security;

const MAX_HFC_COUNTER_PATTERNS: usize = 32;
const MAX_HFC_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_HFC_RETURNED_COLUMNS: usize = 200;

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecaptureRegionArgs {
    /// Path to the source .wpix GPU capture.
    pub capture_path: String,
    /// New .wpix file for the recaptured region (must not exist).
    pub output_path: String,
    /// First Global ID to include (inclusive). Find IDs with pix_get_event_list.
    pub start_global_id: u64,
    /// Last Global ID to include (inclusive).
    pub end_global_id: u64,
    /// Capture-replay switches.
    #[serde(default)]
    pub replay: Option<ReplayArgs>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HighFrequencyCountersArgs {
    /// Path to the .wpix GPU capture.
    pub capture_path: String,
    /// CSV destination for the counter samples (replaced if it exists).
    pub output_path: String,
    /// Counter name patterns ('*' wildcards). Omit to let PIX choose its default set.
    #[serde(default)]
    pub counters: Option<Vec<String>>,
    /// Merge timestamps into one column and coalesce counter data (`--merge`).
    #[serde(default)]
    pub merge: Option<bool>,
    /// Capture-replay switches.
    #[serde(default)]
    pub replay: Option<ReplayArgs>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpgradeCaptureArgs {
    /// Path to the .wpix capture saved by an older PIX version.
    pub capture_path: String,
    /// New .wpix destination for the upgraded capture (must not exist). The
    /// source capture is never overwritten.
    pub output_path: String,
}

/// Result of an operation that writes a new capture file.
#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct DerivedCaptureReport {
    pub success: bool,
    pub source_capture: String,
    pub output_path: String,
    pub message: String,
    pub pixtool_output: String,
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct HighFrequencyCountersReport {
    pub success: bool,
    pub capture_path: String,
    pub output_path: String,
    pub row_count: usize,
    pub column_count: usize,
    /// Column names (bounded; see `columns_truncated`).
    pub columns: Vec<String>,
    pub columns_truncated: bool,
    pub pixtool_output: String,
}

fn bounded_stdout(stdout: &str) -> String {
    truncate_utf8(
        &public_process_output(stdout),
        MAX_INLINE_PROCESS_OUTPUT_BYTES,
    )
    .0
}

async fn new_capture_output(raw: &str) -> Result<PendingCaptureOutput> {
    let destination = normalize_wpix_output(raw, "output_path")?;
    tokio::task::spawn_blocking(move || PendingCaptureOutput::new(&destination))
        .await
        .context("Capture output preparation task failed")?
}

pub async fn handle_pix_recapture_region(
    args: RecaptureRegionArgs,
) -> Result<DerivedCaptureReport> {
    if args.start_global_id > args.end_global_id {
        return Err(anyhow::anyhow!(
            "start_global_id must not be greater than end_global_id"
        ));
    }
    let capture = require_capture_file_async(args.capture_path).await?;
    let pending = new_capture_output(&args.output_path).await?;

    let pixtool = PixTool::find()?;
    let mut command =
        open_capture_command(&pixtool, &capture, &replay_options(args.replay.as_ref()));
    command
        .arg("recapture-region")
        .arg(pending.path())
        .arg(format!("--start={}", args.start_global_id))
        .arg(format!("--end={}", args.end_global_id));
    let output = run_pixtool_command(
        command,
        PixtoolLane::Analysis,
        ANALYSIS_TIMEOUT,
        "pixtool region recapture",
    )
    .await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    validate_artifact_command_output(
        output.status.success(),
        output.status.code(),
        &stdout,
        &stderr,
        "region recapture",
    )?;
    let output_path = pending.verify_and_persist()?;

    Ok(DerivedCaptureReport {
        success: true,
        source_capture: capture.to_string_lossy().into_owned(),
        output_path: output_path.to_string_lossy().into_owned(),
        message: format!(
            "Recaptured Global IDs {}..={} into a standalone capture",
            args.start_global_id, args.end_global_id
        ),
        pixtool_output: bounded_stdout(&stdout),
    })
}

pub async fn handle_pix_upgrade_capture(args: UpgradeCaptureArgs) -> Result<DerivedCaptureReport> {
    let capture = require_capture_file_async(args.capture_path).await?;
    let pending = new_capture_output(&args.output_path).await?;

    let pixtool = PixTool::find()?;
    let mut command = Command::new(&pixtool);
    command.arg("upgrade-gpu-capture").arg(&capture);
    push_value_option(&mut command, "--dest", &pending.path().to_string_lossy())?;
    let output = run_pixtool_command(
        command,
        PixtoolLane::Analysis,
        ANALYSIS_TIMEOUT,
        "pixtool capture upgrade",
    )
    .await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    validate_artifact_command_output(
        output.status.success(),
        output.status.code(),
        &stdout,
        &stderr,
        "capture upgrade",
    )?;
    let output_path = pending.verify_and_persist()?;

    Ok(DerivedCaptureReport {
        success: true,
        source_capture: capture.to_string_lossy().into_owned(),
        output_path: output_path.to_string_lossy().into_owned(),
        message: "Upgraded the capture to the installed PIX format; the source was not modified"
            .to_string(),
        pixtool_output: bounded_stdout(&stdout),
    })
}

fn csv_output_path(raw: &str) -> Result<PathBuf> {
    if raw.trim().is_empty() {
        return Err(anyhow::anyhow!("output_path must not be empty"));
    }
    let path = Path::new(raw);
    if !path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
    {
        return Err(anyhow::anyhow!(
            "output_path must end with .csv; refusing to risk overwriting a non-CSV file"
        ));
    }
    security::validate_output_file(path, "High Frequency Counter output path")
}

struct CsvShape {
    columns: Vec<String>,
    rows: usize,
}

/// Validate the counter CSV as a stream and report its shape.
fn inspect_counter_csv(path: &Path) -> Result<CsvShape> {
    let mut file = std::fs::File::open(path)
        .with_context(|| format!("Counter CSV was not created: {}", path.display()))?;
    let length = file.metadata()?.len();
    if length == 0 {
        return Err(anyhow::anyhow!("pixtool produced an empty counter CSV"));
    }
    if length > MAX_HFC_FILE_BYTES {
        return Err(anyhow::anyhow!(
            "Counter CSV is too large ({length} bytes; maximum {MAX_HFC_FILE_BYTES})"
        ));
    }
    let mut prefix = [0_u8; 3];
    let read = file.read(&mut prefix)?;
    let start = if read == prefix.len() && prefix == [0xEF, 0xBB, 0xBF] {
        3
    } else {
        0
    };
    file.seek(SeekFrom::Start(start))?;
    let mut reader = ReaderBuilder::new()
        .flexible(false)
        .from_reader(BufReader::new(file));
    let columns = reader
        .headers()
        .context("Invalid counter CSV header")?
        .iter()
        .map(|column| column.trim().to_string())
        .collect::<Vec<_>>();
    let mut rows = 0usize;
    for record in reader.records() {
        record.with_context(|| format!("Invalid counter CSV record at data row {}", rows + 1))?;
        rows += 1;
    }
    Ok(CsvShape { columns, rows })
}

pub async fn handle_pix_save_high_frequency_counters(
    args: HighFrequencyCountersArgs,
) -> Result<HighFrequencyCountersReport> {
    let patterns = args.counters.unwrap_or_default();
    if patterns.len() > MAX_HFC_COUNTER_PATTERNS {
        return Err(anyhow::anyhow!(
            "At most {MAX_HFC_COUNTER_PATTERNS} counter patterns are supported"
        ));
    }
    if patterns.iter().any(|pattern| pattern.trim().is_empty()) {
        return Err(anyhow::anyhow!("counter patterns must not be empty"));
    }
    let capture = require_capture_file_async(args.capture_path).await?;
    let output_path = csv_output_path(&args.output_path)?;
    let staged = fresh_temp_path_async(".csv", Some(output_path.clone())).await?;

    let pixtool = PixTool::find()?;
    let mut command =
        open_capture_command(&pixtool, &capture, &replay_options(args.replay.as_ref()));
    command
        .arg("save-high-frequency-counters")
        .arg(staged.as_os_str());
    for pattern in &patterns {
        push_value_option(&mut command, "--counters", pattern)?;
    }
    if args.merge.unwrap_or(false) {
        command.arg("--merge");
    }
    let output = run_pixtool_command(
        command,
        PixtoolLane::Analysis,
        ANALYSIS_TIMEOUT,
        "pixtool High Frequency Counter export",
    )
    .await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    validate_artifact_command_output(
        output.status.success(),
        output.status.code(),
        &stdout,
        &stderr,
        "High Frequency Counter export",
    )?;

    let staged_path = staged.to_path_buf();
    let shape = tokio::task::spawn_blocking(move || inspect_counter_csv(&staged_path))
        .await
        .context("Counter CSV validation task failed")??;
    persist_temp_path_async(staged, output_path.clone(), true).await?;

    let column_count = shape.columns.len();
    let columns_truncated = column_count > MAX_HFC_RETURNED_COLUMNS;
    let columns = shape
        .columns
        .into_iter()
        .take(MAX_HFC_RETURNED_COLUMNS)
        .map(|column| truncate_utf8(&column, 1024).0)
        .collect();
    Ok(HighFrequencyCountersReport {
        success: true,
        capture_path: capture.to_string_lossy().into_owned(),
        output_path: output_path.to_string_lossy().into_owned(),
        row_count: shape.rows,
        column_count,
        columns,
        columns_truncated,
        pixtool_output: bounded_stdout(&stdout),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_csv_shape_is_streamed_and_bom_tolerant() {
        let directory = tempfile::tempdir().expect("counter directory");
        let path = directory.path().join("hfc.csv");
        std::fs::write(&path, "\u{feff}Timestamp,SM Occupancy\n0,0.5\n1,0.75\n")
            .expect("write counters");
        let shape = inspect_counter_csv(&path).expect("inspect counters");
        assert_eq!(shape.columns, ["Timestamp", "SM Occupancy"]);
        assert_eq!(shape.rows, 2);

        std::fs::write(&path, "").expect("truncate counters");
        assert!(inspect_counter_csv(&path).is_err());
    }

    #[test]
    fn counter_output_must_be_csv() {
        assert!(csv_output_path("counters.wpix").is_err());
        assert!(csv_output_path("  ").is_err());
    }
}
