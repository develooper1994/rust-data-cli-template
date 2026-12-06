use serde::Serialize;
use std::{error::Error, fmt, path::PathBuf};

pub const DATASET: &str = "examples";
pub const API_VERSION: &str = "v1";
pub const READ_SOURCE: &str = "local";
const MAX_DAYS: i64 = 3_660;

pub struct LocalService {
    pub(crate) db: PathBuf,
}

#[derive(Serialize)]
pub struct Capabilities {
    product: &'static str,
    api_version: &'static str,
    read_source: &'static str,
    datasets: &'static [&'static str],
    operations: &'static [&'static str],
}

#[derive(Serialize)]
pub struct Example {
    id: &'static str,
    label: &'static str,
}

#[derive(Debug, Clone, Copy)]
pub enum LocalError {
    Input,
    NotFound,
    MissingArchive,
    Archive,
    RowLimit,
}

impl LocalError {
    pub fn problem(self) -> (u16, &'static str, &'static str) {
        match self {
            Self::Input => (400, "Invalid dataset query or date range", "invalid_query"),
            Self::NotFound => (404, "Dataset not found", "not_found"),
            Self::MissingArchive => (
                503,
                "Local archive not found; initialize it with the update command",
                "archive_missing",
            ),
            Self::Archive => (500, "Local archive could not be used", "archive_error"),
            Self::RowLimit => (422, "Too many rows; narrow the date range", "row_limit"),
        }
    }
}

impl fmt::Display for LocalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (_, detail, code) = self.problem();
        write!(f, "{code}: {detail}")
    }
}

impl Error for LocalError {}

impl From<rusqlite::Error> for LocalError {
    fn from(_: rusqlite::Error) -> Self {
        // Avoid putting internal paths and SQL in user or HTTP errors.
        Self::Archive
    }
}

#[derive(Serialize)]
pub struct Query<'a> {
    symbol: String,
    from: &'a str,
    to: &'a str,
}

impl<'a> Query<'a> {
    pub fn new(
        dataset: &str,
        symbol: &str,
        from: &'a str,
        to: &'a str,
    ) -> Result<Self, LocalError> {
        if dataset != DATASET {
            return Err(LocalError::NotFound);
        }
        if !(1..=16).contains(&symbol.len())
            || !symbol
                .bytes()
                .all(|b| b.is_ascii_alphabetic() || b.is_ascii_digit() || b == b'-' || b == b'_')
        {
            return Err(LocalError::Input);
        }
        days(from, to)?;
        Ok(Self {
            symbol: symbol.to_ascii_uppercase(),
            from,
            to,
        })
    }

    pub fn fields(&self) -> (&str, &str, &str) {
        (&self.symbol, self.from, self.to)
    }

    pub fn days(&self) -> i64 {
        days(self.from, self.to).expect("validated Query dates")
    }
}

pub fn days(from: &str, to: &str) -> Result<i64, LocalError> {
    let n = date_ordinal(to).ok_or(LocalError::Input)?
        - date_ordinal(from).ok_or(LocalError::Input)?
        + 1;
    (1..=MAX_DAYS)
        .contains(&n)
        .then_some(n)
        .ok_or(LocalError::Input)
}

fn date_ordinal(s: &str) -> Option<i64> {
    let raw = s.as_bytes();
    if raw.len() != 10
        || !raw.iter().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return None;
    }
    let year: i64 = s[..4].parse().ok()?;
    let month: usize = s[5..7].parse().ok()?;
    let day: i64 = s[8..].parse().ok()?;
    if year == 0 || !(1..=12).contains(&month) {
        return None;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let months = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=months[month - 1]).contains(&day) {
        return None;
    }
    let prior_years = year - 1;
    Some(
        prior_years * 365 + prior_years / 4 - prior_years / 100
            + prior_years / 400
            + months[..month - 1].iter().sum::<i64>()
            + day,
    )
}

#[derive(Serialize)]
pub(crate) struct IngestRange<'a> {
    pub from: &'a str,
    pub to: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum IngestOutcome {
    Current,
    Updated,
    Partial,
    Failed,
}

#[derive(Serialize)]
pub struct IngestReceipt<'a> {
    dataset: &'static str,
    outcome: IngestOutcome,
    requested_range: Option<IngestRange<'a>>,
    changed_rows: Option<usize>,
    newly_covered_days: Option<usize>,
}

impl<'a> IngestReceipt<'a> {
    // Count only committed or explicitly verified work as credited.
    pub(crate) fn from_progress(
        requested_range: Option<IngestRange<'a>>,
        credited: usize,
        unresolved: bool,
        changed_rows: Option<usize>,
        newly_covered_days: Option<usize>,
    ) -> Self {
        let outcome = if unresolved {
            if credited == 0 {
                IngestOutcome::Failed
            } else {
                IngestOutcome::Partial
            }
        } else if changed_rows == Some(0) && newly_covered_days == Some(0) {
            IngestOutcome::Current
        } else {
            IngestOutcome::Updated
        };
        Self {
            dataset: DATASET,
            outcome,
            requested_range,
            changed_rows,
            newly_covered_days,
        }
    }

    pub(crate) fn outcome(&self) -> &'static str {
        match self.outcome {
            IngestOutcome::Current => "current",
            IngestOutcome::Updated => "updated",
            IngestOutcome::Partial => "partial",
            IngestOutcome::Failed => "failed",
        }
    }

    pub(crate) fn exit_status(&self) -> u8 {
        match self.outcome {
            IngestOutcome::Current | IngestOutcome::Updated => 0,
            IngestOutcome::Partial | IngestOutcome::Failed => 1,
        }
    }
}

impl LocalService {
    pub fn new(db: PathBuf) -> Self {
        Self { db }
    }

    pub fn update<'a>(
        &self,
        dataset: &str,
        range: Option<(&'a str, &'a str)>,
    ) -> Result<IngestReceipt<'a>, LocalError> {
        let (requested_range, observations) = crate::source::collect(dataset, range)?;
        self.write_observations(requested_range, &observations)
    }

    pub fn capabilities(&self) -> Capabilities {
        Capabilities {
            product: env!("CARGO_PKG_NAME"),
            api_version: API_VERSION,
            read_source: READ_SOURCE,
            datasets: &[DATASET],
            operations: &[
                "getCapabilities",
                "listExamples",
                "queryExamples",
                "getStatus",
            ],
        }
    }

    pub fn list_examples(&self) -> &'static [Example] {
        &[
            Example {
                id: "alpha",
                label: "Local example A",
            },
            Example {
                id: "beta",
                label: "Local example B",
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::{days, IngestRange, IngestReceipt};
    use serde_json::json;

    #[test]
    fn receipt_reports_progress_and_exit_status_independently_of_nullable_counts() {
        let scope = IngestRange {
            from: "2025-01-02",
            to: "2025-01-04",
        };
        let partial = IngestReceipt::from_progress(Some(scope), 1, true, None, Some(0));
        assert_eq!(partial.exit_status(), 1);
        assert_eq!(
            serde_json::to_value(partial).unwrap(),
            json!({
                "dataset": "examples", "outcome": "partial",
                "requested_range": {"from": "2025-01-02", "to": "2025-01-04"},
                "changed_rows": null, "newly_covered_days": 0
            })
        );

        let failed = IngestReceipt::from_progress(None, 0, true, Some(0), None);
        assert_eq!(failed.exit_status(), 1);
        assert_eq!(
            serde_json::to_value(failed).unwrap(),
            json!({
                "dataset": "examples", "outcome": "failed", "requested_range": null,
                "changed_rows": 0, "newly_covered_days": null
            })
        );

        let updated = IngestReceipt::from_progress(None, 1, false, None, None);
        assert_eq!(updated.exit_status(), 0);
        assert_eq!(serde_json::to_value(updated).unwrap()["outcome"], "updated");
        let current = IngestReceipt::from_progress(None, 1, false, Some(0), Some(0));
        assert_eq!(current.exit_status(), 0);
        assert_eq!(serde_json::to_value(current).unwrap()["outcome"], "current");
    }

    #[test]
    fn inclusive_calendar_days() {
        assert_eq!(days("2024-02-28", "2024-03-01").unwrap(), 3);
        assert_eq!(days("1999-12-31", "2000-01-01").unwrap(), 2);
        for (from, to) in [
            ("1900-02-29", "1900-03-01"),
            ("0000-01-01", "2025-01-02"),
            ("2025-01-32", "2025-02-01"),
            ("2025-1-01", "2025-01-02"),
            ("2025-02-02", "2025-02-01"),
            ("2000-01-01", "2025-02-01"),
        ] {
            assert!(days(from, to).is_err(), "{from}..{to}");
        }
    }
}
