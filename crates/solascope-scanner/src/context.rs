//! Bounded context reads. Validate the whole file before returning any source.
use super::{binary, Policy};
use solascope_config::Config;
use solascope_core::{
    validate_relative_path, ContextLimitKind, ContextLine, ContextStopReason, Error, Result,
    SourceHasher,
};
use std::{
    io::Read,
    path::Path,
    time::{Duration, Instant},
};

pub struct ContextReadOptions {
    pub start_line: usize,
    pub end_line: usize,
    pub max_bytes: usize,
    pub max_lines: Option<usize>,
    pub expected_revision: Option<String>,
}

#[derive(Debug)]
pub struct ContextSource {
    pub relative_path: String,
    pub source_revision: String,
    pub total_lines: usize,
    pub lines: Vec<ContextLine>,
    pub stop_reason: Option<ContextStopReason>,
    pub first_omitted_line_bytes: Option<usize>,
}

fn limit(kind: ContextLimitKind, detail: impl Into<String>) -> Error {
    Error::ContextLimit {
        kind,
        detail: detail.into(),
    }
}

/// Hash and validate in fixed-size blocks; retain only bounded page candidates.
/// Cancellation/timeout are cooperative and cannot interrupt blocked kernel IO.
pub fn read_context(
    config: &Config,
    relative_path: &str,
    options: ContextReadOptions,
    cancelled: impl Fn() -> bool,
) -> Result<ContextSource> {
    let started = Instant::now();
    let check = || {
        if cancelled() {
            return Err(Error::Cancelled);
        }
        if started.elapsed() >= Duration::from_millis(config.context.read_timeout_ms) {
            return Err(limit(
                ContextLimitKind::ReadTimeout,
                "read_timeout_ms exceeded",
            ));
        }
        Ok(())
    };
    check()?;
    validate_relative_path(relative_path)?;
    let normalized = relative_path.replace('\\', "/");
    let relative = Path::new(&normalized);
    let policy = Policy::new(config)?;
    if !policy.allowed(relative, false, false)? {
        return Err(Error::Privacy(
            "requested source path is excluded or sensitive".into(),
        ));
    }
    let canonical = std::fs::canonicalize(policy.root.join(relative))?;
    let target = canonical
        .strip_prefix(&policy.root)
        .map_err(|_| Error::Privacy("source escaped project root".into()))?;
    let preliminary = policy.directory.metadata(target)?;
    if !preliminary.is_file() {
        return Err(Error::Privacy(
            "requested source is not a regular file".into(),
        ));
    }
    if preliminary.len() > config.context.max_scan_bytes {
        return Err(limit(
            ContextLimitKind::ScanBudget,
            format!(
                "file requires {} scan bytes; context.max_scan_bytes is {}",
                preliminary.len(),
                config.context.max_scan_bytes
            ),
        ));
    }
    let mut file = policy.directory.open(target)?;
    let before = file.metadata()?;
    if !before.is_file() {
        return Err(Error::Privacy(
            "requested source is not a regular file".into(),
        ));
    }
    if before.len() > config.context.max_scan_bytes {
        return Err(limit(
            ContextLimitKind::ScanBudget,
            "file exceeds context.max_scan_bytes",
        ));
    }
    check()?;
    let mut hasher = SourceHasher::default();
    let mut utf8 = Utf8Check::default();
    let mut sensitive = SensitiveLine::default();
    let mut buffer = [0_u8; 8192];
    let mut scanned = 0_u64;
    let mut line_number = 1_usize;
    let mut line_bytes = 0_usize;
    let mut line_encoded_bytes = 0_usize;
    let mut line_ends_cr = false;
    let mut total_lines = 0_usize;
    let mut retained_bytes = 0_usize;
    let mut line_buffer = Vec::new();
    let mut lines = Vec::new();
    let mut stop_reason = None;
    let mut first_omitted_line_bytes = None;
    loop {
        check()?;
        let read = file.read(&mut buffer)?;
        check()?;
        if read == 0 {
            break;
        }
        scanned = scanned
            .checked_add(read as u64)
            .ok_or_else(|| limit(ContextLimitKind::ScanBudget, "scan byte count overflow"))?;
        if scanned > config.context.max_scan_bytes {
            return Err(limit(
                ContextLimitKind::ScanBudget,
                "file exceeds context.max_scan_bytes",
            ));
        }
        let chunk = &buffer[..read];
        hasher.update(chunk);
        if binary(chunk) {
            return Err(Error::Privacy(
                "requested source contains binary/control bytes".into(),
            ));
        }
        utf8.update(chunk)?;
        for segment in chunk.split_inclusive(|byte| *byte == b'\n') {
            let newline = segment.last() == Some(&b'\n');
            let text = if newline {
                &segment[..segment.len() - 1]
            } else {
                segment
            };
            sensitive.update(text)?;
            line_bytes = line_bytes.checked_add(text.len()).ok_or_else(|| {
                limit(ContextLimitKind::ScanBudget, "source line length overflow")
            })?;
            let encoded = text
                .iter()
                .map(|byte| match byte {
                    b'"' | b'\\' | b'\t' | b'\r' => 2,
                    0x0c => 6,
                    _ => 1,
                })
                .sum::<usize>();
            line_encoded_bytes = line_encoded_bytes.checked_add(encoded).ok_or_else(|| {
                limit(ContextLimitKind::ScanBudget, "encoded line length overflow")
            })?;
            if let Some(last) = text.last() {
                line_ends_cr = *last == b'\r';
            }
            // A trailing CR may be removed by the following LF, including
            // across blocks. Defer its charge until its role is known; EOF's
            // bare CR is retained and accounted exactly by Engine.
            let encoded_content =
                line_encoded_bytes.saturating_sub(if line_ends_cr { 2 } else { 0 });
            // JSON line object plus a comma. Even empty lines consume budget.
            let line_cost = encoded_content.saturating_add(20 + line_number.ilog10() as usize + 1);
            let selected = line_number >= options.start_line && line_number <= options.end_line;
            if selected && stop_reason.is_none() {
                if options.max_lines.is_some_and(|max| lines.len() >= max) {
                    stop_reason = Some(ContextStopReason::LineBudget);
                } else if retained_bytes
                    .checked_add(line_cost)
                    .is_none_or(|bytes| bytes > options.max_bytes)
                {
                    stop_reason = Some(ContextStopReason::ResponseBudget);
                    line_buffer.clear();
                } else {
                    line_buffer.extend_from_slice(text);
                }
            }
            if newline {
                if selected && stop_reason.is_none() {
                    if line_buffer.last() == Some(&b'\r') {
                        line_buffer.pop();
                    }
                    let text = String::from_utf8(std::mem::take(&mut line_buffer))
                        .map_err(|_| Error::Privacy("requested source is not UTF-8".into()))?;
                    retained_bytes += line_cost;
                    lines.push(ContextLine {
                        line: line_number,
                        text,
                    });
                } else if selected && first_omitted_line_bytes.is_none() {
                    first_omitted_line_bytes = Some(line_bytes);
                }
                total_lines = line_number;
                line_number = line_number
                    .checked_add(1)
                    .ok_or_else(|| Error::InvalidInput("source line count overflow".into()))?;
                line_bytes = 0;
                line_encoded_bytes = 0;
                line_ends_cr = false;
                sensitive = SensitiveLine::default();
            }
        }
    }
    utf8.finish()?;
    if line_bytes > 0 {
        total_lines = line_number;
        if line_number >= options.start_line && line_number <= options.end_line {
            if stop_reason.is_none() {
                let text = String::from_utf8(line_buffer)
                    .map_err(|_| Error::Privacy("requested source is not UTF-8".into()))?;
                lines.push(ContextLine {
                    line: line_number,
                    text,
                });
            } else if first_omitted_line_bytes.is_none() {
                first_omitted_line_bytes = Some(line_bytes);
            }
        }
    }
    if !policy.allowed(relative, false, false)? {
        return Err(Error::Privacy(
            "requested source became excluded or sensitive".into(),
        ));
    }
    let after = policy.directory.metadata(target)?;
    let opened_after = file.metadata()?;
    if before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
        || before.len() != opened_after.len()
        || before.modified().ok() != opened_after.modified().ok()
        || scanned != before.len()
    {
        return Err(Error::SourceChanged(normalized));
    }
    let source_revision = hasher.finish();
    if options
        .expected_revision
        .as_ref()
        .is_some_and(|expected| expected != &source_revision)
    {
        return Err(Error::SourceChanged(normalized));
    }
    check()?;
    Ok(ContextSource {
        relative_path: normalized,
        source_revision,
        total_lines,
        lines,
        stop_reason,
        first_omitted_line_bytes,
    })
}

#[derive(Default)]
struct Utf8Check {
    pending: Vec<u8>,
}

impl Utf8Check {
    fn update(&mut self, bytes: &[u8]) -> Result<()> {
        let combined;
        let bytes = if self.pending.is_empty() {
            bytes
        } else {
            combined = [self.pending.as_slice(), bytes].concat();
            &combined
        };
        match std::str::from_utf8(bytes) {
            Ok(_) => self.pending.clear(),
            Err(error) if error.error_len().is_none() => {
                self.pending = bytes[error.valid_up_to()..].to_vec();
            }
            Err(_) => return Err(Error::Privacy("requested source is not UTF-8".into())),
        }
        Ok(())
    }

    fn finish(&self) -> Result<()> {
        if self.pending.is_empty() {
            Ok(())
        } else {
            Err(Error::Privacy("requested source is not UTF-8".into()))
        }
    }
}

#[derive(Default)]
struct SensitiveLine {
    prefix: Vec<u8>,
    tail: Vec<u8>,
}

impl SensitiveLine {
    fn update(&mut self, bytes: &[u8]) -> Result<()> {
        const PREFIX: &[u8] = b"-----BEGIN ";
        const KEY: &[u8] = b"PRIVATE KEY-----";
        let needed = PREFIX.len() - self.prefix.len();
        self.prefix
            .extend_from_slice(&bytes[..needed.min(bytes.len())]);
        if self.prefix == PREFIX {
            let combined = [self.tail.as_slice(), bytes].concat();
            if combined.windows(KEY.len()).any(|window| window == KEY) {
                return Err(Error::Privacy(
                    "requested source contains a private key".into(),
                ));
            }
            self.tail = combined[combined.len().saturating_sub(KEY.len() - 1)..].to_vec();
        }
        Ok(())
    }
}
