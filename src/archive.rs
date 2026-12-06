use crate::service::{LocalError, LocalService, Query, API_VERSION, DATASET, READ_SOURCE};
use crate::source::Observation;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, Transaction};
use serde::Serialize;
use std::{fs, io::ErrorKind, time::Duration};

const SCHEMA_VERSION: i64 = 1;
const MAX_ROWS: usize = 1_000;
#[derive(Serialize)]
pub struct Row {
    symbol: String,
    date: String,
    value: i64,
}

#[derive(Serialize)]
pub struct Coverage {
    state: &'static str,
}

#[derive(Serialize)]
pub struct QueryResult<'a> {
    api_version: &'static str,
    dataset: &'static str,
    source: &'static str,
    query: Query<'a>,
    coverage: Coverage,
    rows: Vec<Row>,
}

#[derive(Serialize)]
pub struct Status {
    api_version: &'static str,
    dataset: &'static str,
    source: &'static str,
    // None means the archive cannot establish a count; zero is evidence.
    coverage_days: Option<i64>,
    last_run: Option<Run>,
}

#[derive(Serialize)]
pub struct Run {
    outcome: String,
    at_utc: String,
}

#[derive(Serialize)]
pub struct Update {
    dataset: &'static str,
    outcome: &'static str,
    changed_rows: usize,
    newly_covered_days: usize,
}

fn archive_initialized(db: &Connection) -> Result<bool, LocalError> {
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
    match version {
        SCHEMA_VERSION => Ok(true),
        0 => {
            let used: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT GLOB 'sqlite_*')",
                [],
                |row| row.get(0),
            )?;
            if used {
                Err(LocalError::Archive)
            } else {
                Ok(false)
            }
        }
        _ => Err(LocalError::Archive),
    }
}

fn init(db: &Transaction<'_>) -> Result<(), LocalError> {
    if !archive_initialized(db)? {
        db.execute_batch(
            "CREATE TABLE example_rows (
                symbol TEXT NOT NULL, day TEXT NOT NULL, value INTEGER NOT NULL,
                PRIMARY KEY(symbol, day)
            );
            CREATE TABLE example_coverage (
                symbol TEXT NOT NULL, day TEXT NOT NULL, PRIMARY KEY(symbol, day)
            );
            CREATE TABLE example_last_run (
                singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
                outcome TEXT NOT NULL, at_utc TEXT NOT NULL
            );
            PRAGMA user_version = 1;",
        )?;
    }
    Ok(())
}

impl LocalService {
    fn reader(&self) -> Result<Connection, LocalError> {
        match fs::metadata(&self.db) {
            Ok(info) if info.is_file() => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Err(LocalError::MissingArchive)
            }
            _ => return Err(LocalError::Archive),
        }
        let db = Connection::open_with_flags(&self.db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(Duration::from_secs(2))?;
        Ok(db)
    }

    pub fn query<'a>(&self, query: Query<'a>) -> Result<QueryResult<'a>, LocalError> {
        let (symbol, from, to) = query.fields();
        let mut db = self.reader()?;
        let tx = db.transaction()?;
        let mut rows: Vec<Row> = Vec::new();
        let mut covered = 0;
        if archive_initialized(&tx)? {
            let mut statement = tx.prepare(
                "SELECT symbol, day, value FROM example_rows
                WHERE symbol = ?1 AND day BETWEEN ?2 AND ?3 ORDER BY day LIMIT ?4",
            )?;
            for row in
                statement.query_map(params![symbol, from, to, MAX_ROWS as i64 + 1], |row| {
                    Ok(Row {
                        symbol: row.get(0)?,
                        date: row.get(1)?,
                        value: row.get(2)?,
                    })
                })?
            {
                if rows.len() == MAX_ROWS {
                    return Err(LocalError::RowLimit);
                }
                rows.push(row?);
            }
            covered = tx.query_row(
                "SELECT COUNT(*) FROM example_coverage WHERE symbol = ?1 AND day BETWEEN ?2 AND ?3",
                params![symbol, from, to],
                |row| row.get(0),
            )?;
        }
        tx.commit()?;
        let state = if covered == 0 {
            "unknown"
        } else if covered == query.days() {
            "covered"
        } else {
            "partial"
        };
        Ok(QueryResult {
            api_version: API_VERSION,
            dataset: DATASET,
            source: READ_SOURCE,
            query,
            coverage: Coverage { state },
            rows,
        })
    }

    pub fn status(&self) -> Result<Status, LocalError> {
        let mut db = self.reader()?;
        let tx = db.transaction()?;
        let (coverage_days, last_run) = if archive_initialized(&tx)? {
            (
                tx.query_row("SELECT COUNT(*) FROM example_coverage", [], |row| {
                    row.get(0)
                })?,
                tx.query_row(
                    "SELECT outcome, at_utc FROM example_last_run WHERE singleton = 1",
                    [],
                    |row| {
                        Ok(Run {
                            outcome: row.get(0)?,
                            at_utc: row.get(1)?,
                        })
                    },
                )
                .optional()?,
            )
        } else {
            (0, None)
        };
        tx.commit()?;
        Ok(Status {
            api_version: API_VERSION,
            dataset: DATASET,
            source: READ_SOURCE,
            coverage_days: Some(coverage_days),
            last_run,
        })
    }

    pub(crate) fn write_observations(
        &self,
        observations: &[Observation],
    ) -> Result<Update, LocalError> {
        let mut db = Connection::open_with_flags(
            &self.db,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )?;
        db.busy_timeout(Duration::from_secs(2))?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        init(&tx)?;
        let mut changed_rows = 0;
        let mut newly_covered_days = 0;
        for observation in observations {
            if let Some(value) = observation.value {
                changed_rows += tx.execute(
                    "INSERT INTO example_rows(symbol, day, value) VALUES (?1, ?2, ?3)
                    ON CONFLICT(symbol, day) DO UPDATE SET value = excluded.value
                    WHERE example_rows.value <> excluded.value",
                    params![observation.symbol, observation.day, value],
                )?;
            }
            newly_covered_days += tx.execute(
                "INSERT INTO example_coverage(symbol, day) VALUES (?1, ?2)
                ON CONFLICT(symbol, day) DO NOTHING",
                params![observation.symbol, observation.day],
            )?;
        }
        let outcome = if changed_rows + newly_covered_days == 0 {
            "current"
        } else {
            "updated"
        };
        tx.execute(
            "INSERT INTO example_last_run(singleton, outcome, at_utc)
             VALUES (1, ?1, strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
             ON CONFLICT(singleton) DO UPDATE SET outcome = excluded.outcome, at_utc = excluded.at_utc",
            [outcome],
        )?;
        tx.commit()?;
        Ok(Update {
            dataset: DATASET,
            outcome,
            changed_rows,
            newly_covered_days,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_serializes_unknown_and_zero_separately() {
        let status = Status {
            api_version: API_VERSION,
            dataset: DATASET,
            source: READ_SOURCE,
            coverage_days: None,
            last_run: None,
        };
        let unknown = serde_json::to_value(&status).unwrap();
        assert_eq!(unknown.get("coverage_days"), Some(&serde_json::Value::Null));
        assert_eq!(unknown.get("last_run"), Some(&serde_json::Value::Null));

        let zero = serde_json::to_value(Status {
            coverage_days: Some(0),
            ..status
        })
        .unwrap();
        assert_eq!(zero["coverage_days"], 0);
    }
}
