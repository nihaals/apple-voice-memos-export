use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags, Row};

/// Seconds between the Core Data reference date (2001-01-01T00:00:00Z)
/// and the Unix epoch (1970-01-01T00:00:00Z).
const CORE_DATA_EPOCH_OFFSET_SECS: i64 = 978_307_200;

/// Every column we expect in `ZCLOUDRECORDING` and its declared SQLite type.
///
/// This is intentionally a full, exact schema check: if Apple adds, removes,
/// renames, or retypes a column, we fail loudly instead of silently reading
/// the wrong data.
const EXPECTED_CLOUD_RECORDING_COLUMNS: &[(&str, &str)] = &[
    ("Z_PK", "INTEGER"),
    ("Z_ENT", "INTEGER"),
    ("Z_OPT", "INTEGER"),
    ("ZFLAGS", "INTEGER"),
    ("ZSHAREDFLAGS", "INTEGER"),
    ("ZFOLDER", "INTEGER"),
    ("ZDATE", "TIMESTAMP"),
    ("ZDURATION", "FLOAT"),
    ("ZEVICTIONDATE", "TIMESTAMP"),
    ("ZLOCALDURATION", "FLOAT"),
    ("ZCUSTOMLABEL", "VARCHAR"),
    ("ZCUSTOMLABELFORSORTING", "VARCHAR"),
    ("ZENCRYPTEDTITLE", "VARCHAR"),
    ("ZPATH", "VARCHAR"),
    ("ZUNIQUEID", "VARCHAR"),
    ("ZAUDIODIGEST", "BLOB"),
    ("ZAUDIOFUTURE", "BLOB"),
    ("ZAUDIOFUTUREUUIDS", "BLOB"),
    ("ZSILENCEREMOVERENABLED", "INTEGER"),
    ("ZPLAYBACKRATE", "FLOAT"),
    ("ZPLAYBACKPOSITION", "FLOAT"),
    ("ZMTLAYERMIX", "FLOAT"),
    ("ZMTAUDIOFUTURE", "BLOB"),
];

#[allow(dead_code)]
#[derive(Debug)]
pub struct VoiceMemo {
    pub name: String,
    pub path: PathBuf,
    pub recording_started_at: jiff::Timestamp,
    pub duration: Duration,
}

impl VoiceMemo {
    pub fn recording_started_at_system_time(&self) -> Result<SystemTime> {
        SystemTime::try_from(self.recording_started_at).with_context(|| {
            format!(
                "Recording {} started at {}, which cannot be represented as a SystemTime",
                self.name, self.recording_started_at,
            )
        })
    }
}

pub fn get_voice_memos() -> Result<Vec<VoiceMemo>> {
    let recordings_dir = recordings_directory()?;
    let db_path = recordings_dir.join("CloudRecordings.db");

    let connection = Connection::open_with_flags(&db_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .with_context(|| {
            format!(
                "Failed to open Voice Memos database read-only at {}",
                db_path.display(),
            )
        })?;

    validate_schema(&connection, &db_path)?;

    let mut statement = connection
        .prepare(
            "SELECT Z_PK, ZDATE, ZDURATION, ZENCRYPTEDTITLE, ZPATH
             FROM ZCLOUDRECORDING
             WHERE ZPATH IS NOT NULL
             ORDER BY ZDATE DESC, Z_PK DESC",
        )
        .context("Failed to prepare voice memo query")?;

    let mut rows = statement
        .query([])
        .context("Failed to execute voice memo query")?;

    let mut voice_memos = Vec::new();
    let mut row_number = 0usize;

    while let Some(row) = rows.next().context("Failed to read next voice memo row")? {
        row_number += 1;
        voice_memos.push(read_voice_memo(row, row_number, &recordings_dir)?);
    }

    Ok(voice_memos)
}

fn recordings_directory() -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .context("Cannot locate Voice Memos database: HOME environment variable is not set")?;

    Ok(PathBuf::from(home)
        .join("Library")
        .join("Group Containers")
        .join("group.com.apple.VoiceMemos.shared")
        .join("Recordings"))
}

fn validate_schema(connection: &Connection, db_path: &Path) -> Result<()> {
    let mut statement = connection
        .prepare("PRAGMA table_info(ZCLOUDRECORDING)")
        .with_context(|| {
            format!(
                "Failed to inspect ZCLOUDRECORDING schema in {}",
                db_path.display()
            )
        })?;

    let mut actual_columns = HashMap::new();
    let mut rows = statement
        .query([])
        .context("Failed to read ZCLOUDRECORDING schema")?;

    while let Some(row) = rows
        .next()
        .context("Failed to read ZCLOUDRECORDING schema row")?
    {
        let name: String = row
            .get(1)
            .context("Failed to read ZCLOUDRECORDING column name from schema")?;
        let declared_type: String = row
            .get(2)
            .context("Failed to read ZCLOUDRECORDING column type from schema")?;
        actual_columns.insert(name, declared_type);
    }

    if actual_columns.is_empty() {
        bail!(
            "ZCLOUDRECORDING table not found (or has no columns) in {}",
            db_path.display()
        );
    }

    let mut problems = Vec::new();

    for (expected_name, expected_type) in EXPECTED_CLOUD_RECORDING_COLUMNS {
        match actual_columns.get(*expected_name) {
            None => problems.push(format!(
                "missing expected column {expected_name} ({expected_type})"
            )),
            Some(actual_type) => {
                if !actual_type
                    .trim()
                    .eq_ignore_ascii_case(expected_type.trim())
                {
                    problems.push(format!(
                        "column {expected_name} has declared type {actual_type:?}, expected {expected_type:?}"
                    ));
                }
            }
        }
    }

    for actual_name in actual_columns.keys() {
        if !EXPECTED_CLOUD_RECORDING_COLUMNS
            .iter()
            .any(|(expected_name, _)| expected_name == actual_name)
        {
            problems.push(format!("unexpected column {actual_name}"));
        }
    }

    if !problems.is_empty() {
        bail!(
            "ZCLOUDRECORDING schema does not match the expected Voice Memos schema \
             (Apple may have changed the database format) in {}:\n  - {}",
            db_path.display(),
            problems.join("\n  - ")
        );
    }

    Ok(())
}

fn read_voice_memo(row: &Row<'_>, row_number: usize, recordings_dir: &Path) -> Result<VoiceMemo> {
    let pk: i64 = row.get("Z_PK").with_context(|| {
        format!("Row {row_number}: ZCLOUDRECORDING.Z_PK is missing or not an INTEGER")
    })?;

    let zdate: f64 = row.get("ZDATE").with_context(|| {
        format!("ZCLOUDRECORDING.Z_PK={pk}: ZDATE is missing or not a FLOAT/INTEGER")
    })?;

    let duration_secs: f64 = row.get("ZDURATION").with_context(|| {
        format!("ZCLOUDRECORDING.Z_PK={pk}: ZDURATION is missing or not a FLOAT/INTEGER")
    })?;

    let name: String = row.get("ZENCRYPTEDTITLE").with_context(|| {
        format!("ZCLOUDRECORDING.Z_PK={pk}: ZENCRYPTEDTITLE is missing or not TEXT")
    })?;

    let filename: String = row
        .get("ZPATH")
        .with_context(|| format!("ZCLOUDRECORDING.Z_PK={pk}: ZPATH is missing or not TEXT"))?;
    if filename.is_empty() {
        bail!("ZCLOUDRECORDING.Z_PK={pk}: ZPATH is empty");
    }
    let path = recordings_dir.join(&filename);
    if !path.is_file() {
        bail!(
            "ZCLOUDRECORDING.Z_PK={pk}: ZPATH {filename:?} does not exist or is not a file at {}",
            path.display()
        );
    }

    let recording_started_at = core_data_timestamp(zdate, pk)?;
    let duration = Duration::try_from_secs_f64(duration_secs).with_context(|| {
        format!("ZCLOUDRECORDING.Z_PK={pk}: ZDURATION {duration_secs:?} is not a valid duration")
    })?;

    Ok(VoiceMemo {
        name,
        path,
        recording_started_at,
        duration,
    })
}

fn core_data_timestamp(seconds_since_2001: f64, pk: i64) -> Result<jiff::Timestamp> {
    if !seconds_since_2001.is_finite() {
        bail!("ZCLOUDRECORDING.Z_PK={pk}: ZDATE is not finite: {seconds_since_2001:?}");
    }

    let whole_core_seconds = seconds_since_2001.trunc();
    if whole_core_seconds < i64::MIN as f64 || whole_core_seconds > i64::MAX as f64 {
        bail!("ZCLOUDRECORDING.Z_PK={pk}: ZDATE is out of range: {seconds_since_2001:?}");
    }

    let fractional_seconds = seconds_since_2001.fract();
    let fractional_nanoseconds = (fractional_seconds * 1_000_000_000.0).round() as i64;

    let unix_seconds = (whole_core_seconds as i64)
        .checked_add(CORE_DATA_EPOCH_OFFSET_SECS)
        .with_context(|| {
            format!("ZCLOUDRECORDING.Z_PK={pk}: ZDATE is out of range: {seconds_since_2001:?}")
        })?;

    let unix_nanoseconds =
        i128::from(unix_seconds) * 1_000_000_000 + i128::from(fractional_nanoseconds);

    jiff::Timestamp::from_nanosecond(unix_nanoseconds).with_context(|| {
        format!("ZCLOUDRECORDING.Z_PK={pk}: ZDATE {seconds_since_2001:?} is not a valid timestamp")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_data_epoch_offset_secs_matches_2001_epoch() {
        let core_data_epoch: jiff::Timestamp = "2001-01-01T00:00:00Z".parse().unwrap();

        assert_eq!(CORE_DATA_EPOCH_OFFSET_SECS, core_data_epoch.as_second());
        assert_eq!(core_data_timestamp(0.0, 0).unwrap(), core_data_epoch);
    }

    #[test]
    fn core_data_timestamp_preserves_fractional_seconds() {
        assert_eq!(
            core_data_timestamp(0.5, 0).unwrap().as_nanosecond(),
            978_307_200_500_000_000
        );
        assert_eq!(
            core_data_timestamp(-0.25, 0).unwrap().as_nanosecond(),
            978_307_199_750_000_000
        );
    }
}
