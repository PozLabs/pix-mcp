//! Replay-once cache for pixtool event-list exports.
//!
//! Exporting an event list replays the complete capture, which can take
//! minutes for large engine frames. Paging, filtering, frame triage, and
//! comparisons of the same capture therefore share one validated CSV per
//! export configuration instead of replaying for every request.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result};
use tempfile::{Builder as TempFileBuilder, TempDir};

use super::analysis::{
    ANALYSIS_TIMEOUT, MAX_INLINE_PROCESS_OUTPUT_BYTES, inspect_event_csv_file_async,
    public_process_output, truncate_utf8, validate_artifact_command_output,
};
use crate::pix::PixTool;
use crate::pix::pixtool::{
    PixtoolLane, ReplayOptions, open_capture_command, push_value_option, run_pixtool_command,
};

const MAX_CACHED_EXPORTS: usize = 6;
const CACHE_DIRECTORY_PREFIX: &str = "pix-mcp-events-";
const STALE_CACHE_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// pixtool options that change the content of `save-event-list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub(super) struct EventExportSpec {
    /// `--counters=<pattern>`
    pub counters: Option<String>,
    /// `--queue-name=<name>`
    pub queue_name: Option<String>,
    pub replay: ReplayOptions,
}

/// A capture is identified by its canonical path and file metadata, so a
/// rewritten capture at the same path is exported again.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    capture: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
    spec: EventExportSpec,
}

/// A validated event-list CSV owned by the cache. The private directory is
/// removed when the last reader releases the export after eviction.
pub(super) struct EventExport {
    _directory: TempDir,
    path: PathBuf,
    pub total_events: usize,
    pub header: String,
    /// Sanitized, bounded stdout of the pixtool export.
    pub pixtool_output: String,
}

impl EventExport {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

pub(super) struct ExportOutcome {
    pub export: Arc<EventExport>,
    /// Whether the export was served without replaying the capture.
    pub cached: bool,
}

#[derive(Default)]
struct CacheState {
    /// Least recently used first.
    entries: VecDeque<(CacheKey, Arc<EventExport>)>,
    /// Per-key gates so concurrent requests share one replay.
    gates: HashMap<CacheKey, Arc<tokio::sync::Mutex<()>>>,
}

static CACHE: LazyLock<Mutex<CacheState>> = LazyLock::new(Default::default);

fn lock_cache() -> std::sync::MutexGuard<'static, CacheState> {
    // The state is a plain LRU list; recovering it after a panic is safe.
    CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lookup(key: &CacheKey) -> Option<Arc<EventExport>> {
    let mut state = lock_cache();
    let index = state.entries.iter().position(|(entry, _)| entry == key)?;
    let (entry_key, export) = state.entries.remove(index)?;
    if !export.path.is_file() {
        // Another process (or a stale-cache sweep) removed the file.
        return None;
    }
    state.entries.push_back((entry_key, export.clone()));
    Some(export)
}

fn insert(key: CacheKey, export: Arc<EventExport>) {
    let mut state = lock_cache();
    state.entries.retain(|(entry, _)| entry != &key);
    state.entries.push_back((key, export));
    while state.entries.len() > MAX_CACHED_EXPORTS {
        state.entries.pop_front();
    }
}

fn gate(key: &CacheKey) -> Arc<tokio::sync::Mutex<()>> {
    let mut state = lock_cache();
    state
        .gates
        .retain(|entry, gate| entry == key || Arc::strong_count(gate) > 1);
    state.gates.entry(key.clone()).or_default().clone()
}

/// Drop every cached export and remove its files. Called on shutdown because
/// statics are never dropped.
pub fn clear() {
    let entries = std::mem::take(&mut lock_cache().entries);
    drop(entries);
}

/// Remove cache directories left behind by server processes that were
/// terminated before they could clean up.
pub fn sweep_stale_directories() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let is_cache_directory = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(CACHE_DIRECTORY_PREFIX))
            && entry.file_type().is_ok_and(|kind| kind.is_dir());
        let is_stale = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > STALE_CACHE_AGE);
        if is_cache_directory
            && is_stale
            && let Err(error) = std::fs::remove_dir_all(entry.path())
        {
            tracing::debug!(%error, "Could not remove a stale event-list cache directory");
        }
    }
}

/// Export (or reuse) the event list of an already validated capture.
pub(super) async fn export_event_list(
    capture: &Path,
    spec: &EventExportSpec,
    refresh: bool,
    operation: &str,
) -> Result<ExportOutcome> {
    let capture_path = capture.to_path_buf();
    let metadata = tokio::task::spawn_blocking(move || std::fs::metadata(capture_path))
        .await
        .context("Capture metadata task failed")??;
    let key = CacheKey {
        capture: capture.to_path_buf(),
        size: metadata.len(),
        modified: metadata.modified().ok(),
        spec: spec.clone(),
    };

    if !refresh && let Some(export) = lookup(&key) {
        return Ok(ExportOutcome {
            export,
            cached: true,
        });
    }
    let gate = gate(&key);
    let _guard = gate.lock().await;
    // Another request may have produced the export while this one waited.
    if !refresh && let Some(export) = lookup(&key) {
        return Ok(ExportOutcome {
            export,
            cached: true,
        });
    }

    let export = Arc::new(run_export(capture, spec, operation).await?);
    insert(key, export.clone());
    Ok(ExportOutcome {
        export,
        cached: false,
    })
}

async fn run_export(
    capture: &Path,
    spec: &EventExportSpec,
    operation: &str,
) -> Result<EventExport> {
    let directory = tokio::task::spawn_blocking(|| {
        TempFileBuilder::new()
            .prefix(CACHE_DIRECTORY_PREFIX)
            .tempdir()
    })
    .await
    .context("Event-list cache preparation task failed")??;
    let csv = directory.path().join("events.csv");

    let pixtool = PixTool::find()?;
    let mut command = open_capture_command(&pixtool, capture, &spec.replay);
    command.arg("save-event-list").arg(&csv);
    if let Some(pattern) = spec.counters.as_deref() {
        push_value_option(&mut command, "--counters", pattern)?;
    }
    if let Some(queue) = spec.queue_name.as_deref() {
        push_value_option(&mut command, "--queue-name", queue)?;
    }

    let output =
        run_pixtool_command(command, PixtoolLane::Analysis, ANALYSIS_TIMEOUT, operation).await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    validate_artifact_command_output(
        output.status.success(),
        output.status.code(),
        &stdout,
        &stderr,
        operation,
    )?;
    let summary = inspect_event_csv_file_async(csv.clone())
        .await
        .map_err(|error| {
            anyhow::anyhow!(
                "Failed to generate a valid event list: {}\nstdout: {}\nstderr: {}",
                error,
                public_process_output(&stdout),
                public_process_output(&stderr)
            )
        })?;
    let (pixtool_output, _) = truncate_utf8(
        &public_process_output(&stdout),
        MAX_INLINE_PROCESS_OUTPUT_BYTES,
    );

    Ok(EventExport {
        _directory: directory,
        path: csv,
        total_events: summary.total_events,
        header: summary.header,
        pixtool_output,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_export(rows: &str) -> Arc<EventExport> {
        let directory = tempfile::tempdir().expect("cache directory");
        let path = directory.path().join("events.csv");
        std::fs::write(&path, rows).expect("write events");
        Arc::new(EventExport {
            _directory: directory,
            path,
            total_events: 1,
            header: "Queue ID,Name,Global ID".to_string(),
            pixtool_output: String::new(),
        })
    }

    fn key(name: &str) -> CacheKey {
        CacheKey {
            capture: PathBuf::from(format!("cache-test-{name}.wpix")),
            size: 1,
            modified: None,
            spec: EventExportSpec::default(),
        }
    }

    #[test]
    fn cache_is_bounded_lru_and_drops_missing_files() {
        let first = key("first");
        insert(
            first.clone(),
            fake_export("Queue ID,Name,Global ID\n0,A,1\n"),
        );
        for index in 0..MAX_CACHED_EXPORTS {
            insert(
                key(&format!("filler-{index}")),
                fake_export("Queue ID,Name,Global ID\n0,A,1\n"),
            );
        }
        assert!(lookup(&first).is_none(), "oldest entry must be evicted");

        let removed = key("removed");
        let export = fake_export("Queue ID,Name,Global ID\n0,A,1\n");
        std::fs::remove_file(export.path()).expect("remove cached CSV");
        insert(removed.clone(), export);
        assert!(
            lookup(&removed).is_none(),
            "missing files must not be served"
        );
    }
}
