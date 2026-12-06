//! The replaceable, offline fixture adapter. It never opens the archive.
use crate::service::{days, IngestRange, LocalError, DATASET};

pub(crate) struct Observation {
    pub symbol: &'static str,
    pub day: &'static str,
    // None means the date was observed and returned no row.
    pub value: Option<i64>,
}

const FIXTURE_SYMBOL: &str = "ALPHA";
const FIXTURE: [(&str, Option<i64>); 3] = [
    ("2025-01-02", Some(120)),
    ("2025-01-03", None),
    ("2025-01-04", Some(135)),
];

pub(crate) fn collect<'a>(
    dataset: &str,
    range: Option<(&'a str, &'a str)>,
) -> Result<(IngestRange<'a>, Vec<Observation>), LocalError> {
    if dataset != DATASET {
        return Err(LocalError::NotFound);
    }
    let start = FIXTURE[0].0;
    let end = FIXTURE[FIXTURE.len() - 1].0;
    let (from, to) = range.unwrap_or((start, end));
    days(from, to)?;
    if from < start || to > end {
        return Err(LocalError::Input);
    }
    let observations = FIXTURE
        .into_iter()
        .filter(|(day, _)| (from..=to).contains(day))
        .map(|(day, value)| Observation {
            symbol: FIXTURE_SYMBOL,
            day,
            value,
        })
        .collect();
    Ok((IngestRange { from, to }, observations))
}
