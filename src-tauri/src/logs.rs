use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum LogsError {
    #[error("no log file has been written yet")]
    NoLogFile,
    #[error("failed to read log file: {0}")]
    Io(#[from] std::io::Error),
}

pub struct LogDir(pub PathBuf);

/// `tracing-appender` rolls a new file per day inside `dir`; find whichever
/// one was written to most recently rather than assuming today's filename.
fn latest_log_file(dir: &Path) -> Result<PathBuf, LogsError> {
    std::fs::read_dir(dir)?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_file())
        .max_by_key(|entry| {
            entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
        })
        .map(|entry| entry.path())
        .ok_or(LogsError::NoLogFile)
}

pub fn tail(dir: &Path, max_lines: usize) -> Result<Vec<String>, LogsError> {
    let path = latest_log_file(dir)?;
    let content = std::fs::read_to_string(path)?;
    let mut lines: Vec<String> = content
        .lines()
        .rev()
        .take(max_lines)
        .map(String::from)
        .collect();
    lines.reverse();
    Ok(lines)
}
