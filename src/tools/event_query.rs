//! Streaming filters, projection, and ordering over an exported event list.
//!
//! Large engine frames easily contain tens of thousands of events. Filtering
//! on the server keeps responses small enough for a model to reason over,
//! without materializing the complete CSV in memory.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{Context, Result};
use csv::{ReaderBuilder, StringRecord, WriterBuilder};

use super::analysis::{MAX_INLINE_EVENT_PAYLOAD_BYTES, csv_record_to_string};

const MAX_PROJECTED_COLUMNS: usize = 64;
const MAX_NAME_FILTER_BYTES: usize = 1024;
const ALWAYS_PROJECTED_COLUMNS: [&str; 3] = ["Global ID", "Queue ID", "Name"];

/// Server-side selection applied to an exported event list.
#[derive(Debug, Clone, Default)]
pub(super) struct EventQuery {
    /// Case-insensitive substring that the event name must contain.
    pub name_contains: Option<String>,
    /// Inclusive Global ID range.
    pub global_id_min: Option<u64>,
    pub global_id_max: Option<u64>,
    /// Extra columns to return; Global ID, Queue ID, and Name are always kept.
    pub columns: Option<Vec<String>>,
    /// Numeric column to order by. Rows without a numeric value sort last.
    pub sort_by: Option<String>,
    pub descending: bool,
}

impl EventQuery {
    pub(super) fn validate(&self) -> Result<()> {
        if let Some(needle) = self.name_contains.as_deref()
            && (needle.trim().is_empty() || needle.len() > MAX_NAME_FILTER_BYTES)
        {
            anyhow::bail!(
                "name_contains must be non-empty and at most {MAX_NAME_FILTER_BYTES} bytes"
            );
        }
        if let (Some(min), Some(max)) = (self.global_id_min, self.global_id_max)
            && min > max
        {
            anyhow::bail!("global_id_min must not be greater than global_id_max");
        }
        if let Some(columns) = self.columns.as_deref() {
            if columns.is_empty() || columns.len() > MAX_PROJECTED_COLUMNS {
                anyhow::bail!("columns must list between 1 and {MAX_PROJECTED_COLUMNS} names");
            }
            if columns.iter().any(|column| column.trim().is_empty()) {
                anyhow::bail!("columns must not contain empty names");
            }
        }
        if self
            .sort_by
            .as_deref()
            .is_some_and(|column| column.trim().is_empty())
        {
            anyhow::bail!("sort_by must not be empty");
        }
        Ok(())
    }

    /// Whether the query returns the export unchanged.
    pub(super) fn is_identity(&self) -> bool {
        self.name_contains.is_none()
            && self.global_id_min.is_none()
            && self.global_id_max.is_none()
            && self.columns.is_none()
            && self.sort_by.is_none()
    }
}

fn column_index(headers: &StringRecord, expected: &str) -> Option<usize> {
    let expected = expected.trim();
    headers
        .iter()
        .position(|header| header.trim().eq_ignore_ascii_case(expected))
}

fn require_column(headers: &StringRecord, expected: &str) -> Result<usize> {
    column_index(headers, expected).ok_or_else(|| {
        let available = headers
            .iter()
            .take(40)
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(", ");
        anyhow::anyhow!(
            "Event list has no column named {expected:?}. Available columns include: {available}"
        )
    })
}

struct ResolvedQuery {
    name_index: usize,
    global_id_index: usize,
    projection: Option<Vec<usize>>,
    sort_index: Option<usize>,
    needle: Option<String>,
    global_id_min: Option<u64>,
    global_id_max: Option<u64>,
    descending: bool,
}

impl ResolvedQuery {
    fn new(headers: &StringRecord, query: &EventQuery) -> Result<Self> {
        let projection = match query.columns.as_deref() {
            Some(columns) => {
                let mut indices = Vec::new();
                for column in ALWAYS_PROJECTED_COLUMNS
                    .iter()
                    .copied()
                    .chain(columns.iter().map(String::as_str))
                {
                    let index = require_column(headers, column)?;
                    if !indices.contains(&index) {
                        indices.push(index);
                    }
                }
                Some(indices)
            }
            None => None,
        };
        Ok(Self {
            name_index: require_column(headers, "Name")?,
            global_id_index: require_column(headers, "Global ID")?,
            projection,
            sort_index: query
                .sort_by
                .as_deref()
                .map(|column| require_column(headers, column))
                .transpose()?,
            needle: query.name_contains.as_deref().map(str::to_lowercase),
            global_id_min: query.global_id_min,
            global_id_max: query.global_id_max,
            descending: query.descending,
        })
    }

    fn matches(&self, record: &StringRecord) -> bool {
        if let Some(needle) = self.needle.as_deref()
            && !record
                .get(self.name_index)
                .is_some_and(|name| name.to_lowercase().contains(needle))
        {
            return false;
        }
        if self.global_id_min.is_some() || self.global_id_max.is_some() {
            let Some(id) = record
                .get(self.global_id_index)
                .and_then(|value| value.trim().parse::<u64>().ok())
            else {
                return false;
            };
            if self.global_id_min.is_some_and(|min| id < min)
                || self.global_id_max.is_some_and(|max| id > max)
            {
                return false;
            }
        }
        true
    }

    fn project(&self, record: &StringRecord) -> StringRecord {
        match self.projection.as_deref() {
            Some(indices) => indices
                .iter()
                .map(|&index| record.get(index).unwrap_or_default())
                .collect(),
            None => record.clone(),
        }
    }

    fn sort_key(&self, record: &StringRecord) -> Option<f64> {
        self.sort_index
            .and_then(|index| record.get(index))
            .and_then(|value| value.trim().parse::<f64>().ok())
            .filter(|value| value.is_finite())
    }
}

fn open_event_csv(path: &Path) -> Result<csv::Reader<BufReader<File>>> {
    let mut file = File::open(path)
        .with_context(|| format!("Cached event list is unavailable: {}", path.display()))?;
    let mut prefix = [0_u8; 3];
    let read = file.read(&mut prefix)?;
    let start = if read == prefix.len() && prefix == [0xEF, 0xBB, 0xBF] {
        3
    } else {
        0
    };
    file.seek(SeekFrom::Start(start))?;
    Ok(ReaderBuilder::new()
        .flexible(false)
        .from_reader(BufReader::new(file)))
}

/// One bounded page of a filtered event list.
#[derive(Debug)]
pub(super) struct FilteredEventPage {
    pub header: String,
    pub total_events: usize,
    pub matched_events: usize,
    pub offset: usize,
    pub rows: Vec<String>,
    pub byte_limited: bool,
}

/// Inline rows share one byte budget with the header and report envelope.
struct PageBudget {
    used: usize,
    rows: Vec<String>,
    byte_limited: bool,
}

impl PageBudget {
    fn new(header: &str) -> Result<Self> {
        let used = 1024usize.saturating_add(serde_json::to_vec(header)?.len());
        if used > MAX_INLINE_EVENT_PAYLOAD_BYTES {
            anyhow::bail!(
                "Event-list header is too large to return inline; select fewer columns or pass \
                 output_path to save the CSV"
            );
        }
        Ok(Self {
            used,
            rows: Vec::new(),
            byte_limited: false,
        })
    }

    /// Returns false once the budget is exhausted.
    fn push(&mut self, row: String, position: usize) -> Result<bool> {
        let encoded = serde_json::to_vec(&row)?.len().saturating_add(1);
        if self.used.saturating_add(encoded) > MAX_INLINE_EVENT_PAYLOAD_BYTES {
            if self.rows.is_empty() {
                anyhow::bail!(
                    "Event-list row {position} is too large to return inline; select fewer \
                     columns or pass output_path to save the CSV"
                );
            }
            self.byte_limited = true;
            return Ok(false);
        }
        self.used += encoded;
        self.rows.push(row);
        Ok(true)
    }
}

pub(super) fn query_event_page(
    path: &Path,
    query: &EventQuery,
    offset: usize,
    limit: usize,
) -> Result<FilteredEventPage> {
    let mut reader = open_event_csv(path)?;
    let headers = reader.headers().context("Invalid CSV header")?.clone();
    let resolved = ResolvedQuery::new(&headers, query)?;
    let header = csv_record_to_string(&resolved.project(&headers))?;
    let mut budget = PageBudget::new(&header)?;

    let mut total_events = 0usize;
    let mut matched_events = 0usize;

    if resolved.sort_index.is_none() {
        for record in reader.records() {
            let record = record
                .with_context(|| format!("Invalid CSV record at data row {}", total_events + 1))?;
            total_events += 1;
            if !resolved.matches(&record) {
                continue;
            }
            let position = matched_events;
            matched_events += 1;
            if position >= offset && budget.rows.len() < limit && !budget.byte_limited {
                let row = csv_record_to_string(&resolved.project(&record))?;
                budget.push(row, position)?;
            }
        }
    } else {
        // First pass: keep only (key, ordinal) for matching rows, then fetch
        // the selected window in a second pass. Memory stays proportional to
        // the number of matches, not to the CSV size.
        let mut keyed = Vec::new();
        for record in reader.records() {
            let record = record
                .with_context(|| format!("Invalid CSV record at data row {}", total_events + 1))?;
            let ordinal = total_events;
            total_events += 1;
            if resolved.matches(&record) {
                keyed.push((resolved.sort_key(&record), ordinal));
            }
        }
        matched_events = keyed.len();
        keyed.sort_by(|(left_key, left), (right_key, right)| {
            let by_key = match (left_key, right_key) {
                (Some(left), Some(right)) if resolved.descending => right.total_cmp(left),
                (Some(left), Some(right)) => left.total_cmp(right),
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            };
            by_key.then_with(|| left.cmp(right))
        });
        let window: HashMap<usize, usize> = keyed
            .iter()
            .skip(offset)
            .take(limit)
            .enumerate()
            .map(|(position, (_, ordinal))| (*ordinal, position))
            .collect();

        let mut selected = vec![None; window.len()];
        let mut reader = open_event_csv(path)?;
        for (ordinal, record) in reader.records().enumerate() {
            if let Some(&position) = window.get(&ordinal) {
                let record = record?;
                selected[position] = Some(csv_record_to_string(&resolved.project(&record))?);
            }
        }
        for (position, row) in selected.into_iter().enumerate() {
            let row = row.ok_or_else(|| {
                anyhow::anyhow!("Cached event list changed while it was being read")
            })?;
            if !budget.push(row, offset + position)? {
                break;
            }
        }
    }

    Ok(FilteredEventPage {
        header,
        total_events,
        matched_events,
        offset: offset.min(matched_events),
        rows: budget.rows,
        byte_limited: budget.byte_limited,
    })
}

/// Stream matching, projected rows into a new CSV file. Ordering is not
/// supported here because it would require holding the full result.
pub(super) fn write_filtered_csv(
    source: &Path,
    query: &EventQuery,
    destination: &Path,
) -> Result<usize> {
    if query.sort_by.is_some() {
        anyhow::bail!(
            "sort_by is only supported for inline pages; omit it when passing output_path"
        );
    }
    let mut reader = open_event_csv(source)?;
    let headers = reader.headers().context("Invalid CSV header")?.clone();
    let resolved = ResolvedQuery::new(&headers, query)?;
    let mut writer = WriterBuilder::new().from_path(destination)?;
    writer.write_record(&resolved.project(&headers))?;
    let mut matched = 0usize;
    for record in reader.records() {
        let record = record?;
        if resolved.matches(&record) {
            writer.write_record(&resolved.project(&record))?;
            matched += 1;
        }
    }
    writer.flush()?;
    Ok(matched)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENTS: &str = concat!(
        "\u{feff}Queue ID,Name,Global ID,TOP to EOP Duration (ns),Extra\n",
        "0,BasePass,1,900,x\n",
        "0,\"DrawIndexedInstanced(36, 1, 0, 0, 0)\",2,300,x\n",
        "0,\"Dispatch(8, 8, 1)\",3,500,x\n",
        "1,\"DrawInstanced(3, 1, 0, 0)\",4,,x\n",
        "0,\"DrawIndexedInstanced(6, 1, 0, 0, 0)\",5,100,x\n"
    );

    fn events_file() -> (tempfile::TempDir, std::path::PathBuf) {
        let directory = tempfile::tempdir().expect("events directory");
        let path = directory.path().join("events.csv");
        std::fs::write(&path, EVENTS).expect("write events");
        (directory, path)
    }

    #[test]
    fn filters_by_name_and_global_id_and_projects_columns() {
        let (_directory, path) = events_file();
        let query = EventQuery {
            name_contains: Some("draw".to_string()),
            global_id_min: Some(3),
            columns: Some(vec!["top to eop duration (ns)".to_string()]),
            ..EventQuery::default()
        };
        let page = query_event_page(&path, &query, 0, 10).expect("query page");
        assert_eq!(page.total_events, 5);
        assert_eq!(page.matched_events, 2);
        assert_eq!(
            page.header,
            "Global ID,Queue ID,Name,TOP to EOP Duration (ns)"
        );
        assert_eq!(
            page.rows,
            [
                "4,1,\"DrawInstanced(3, 1, 0, 0)\",",
                "5,0,\"DrawIndexedInstanced(6, 1, 0, 0, 0)\",100"
            ]
        );
    }

    #[test]
    fn sorts_numerically_with_missing_values_last_and_pages() {
        let (_directory, path) = events_file();
        let query = EventQuery {
            sort_by: Some("TOP to EOP Duration (ns)".to_string()),
            descending: true,
            columns: Some(vec!["TOP to EOP Duration (ns)".to_string()]),
            ..EventQuery::default()
        };
        let first = query_event_page(&path, &query, 0, 2).expect("first page");
        assert_eq!(first.matched_events, 5);
        assert!(first.rows[0].starts_with("1,0,BasePass"));
        assert!(first.rows[1].starts_with("3,0,"));
        let last = query_event_page(&path, &query, 4, 2).expect("last page");
        assert_eq!(last.rows.len(), 1);
        assert!(last.rows[0].starts_with("4,1,"), "missing values sort last");
    }

    #[test]
    fn unknown_columns_and_invalid_ranges_are_rejected() {
        let (_directory, path) = events_file();
        let query = EventQuery {
            columns: Some(vec!["No Such Counter".to_string()]),
            ..EventQuery::default()
        };
        let error = query_event_page(&path, &query, 0, 1).expect_err("unknown column");
        assert!(error.to_string().contains("Available columns"));
        assert!(
            EventQuery {
                global_id_min: Some(5),
                global_id_max: Some(1),
                ..EventQuery::default()
            }
            .validate()
            .is_err()
        );
        assert!(EventQuery::default().is_identity());
    }

    #[test]
    fn filtered_file_output_streams_matching_rows() {
        let (directory, path) = events_file();
        let destination = directory.path().join("filtered.csv");
        let query = EventQuery {
            name_contains: Some("Dispatch".to_string()),
            ..EventQuery::default()
        };
        assert_eq!(
            write_filtered_csv(&path, &query, &destination).expect("write filtered CSV"),
            1
        );
        let written = std::fs::read_to_string(destination).expect("read filtered CSV");
        assert!(written.starts_with("Queue ID,Name,Global ID,"));
        assert!(written.contains("\"Dispatch(8, 8, 1)\""));
        assert_eq!(written.lines().count(), 2);
    }
}
