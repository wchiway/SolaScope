use solascope_core::{project_id, Error, Result};
use std::path::Path;

/// Keep the original identity (also embedded in chunk/entity IDs) when the
/// same Windows directory is opened through WSL's default drive mounts.
pub(super) fn resolve_id(recorded: Option<&(String, String)>, root: &Path) -> Result<String> {
    let Some((id, recorded_root)) = recorded else {
        return Ok(project_id(root));
    };
    if id != &project_id(Path::new(recorded_root))
        || !roots_match(recorded_root, &root.to_string_lossy())
    {
        return Err(Error::Storage(
            "this index belongs to another project root".into(),
        ));
    }
    Ok(id.clone())
}

fn roots_match(recorded: &str, current: &str) -> bool {
    if recorded == current {
        return true;
    }
    match (drive_path(recorded), drive_path(current)) {
        (Some((left, _)), Some((right, current_wsl))) => {
            if left == right {
                return true;
            }
            if left.as_bytes()[0] != right.as_bytes()[0] {
                return false;
            }
            // Case-sensitive Windows/DrvFs directories exist. Do not fold
            // ASCII or Unicode case: verify the translated owner path denotes
            // the same directory on the current filesystem instead.
            let alias = if current_wsl {
                format!("/mnt/{}/{}", &left[..1], &left[3..])
            } else {
                format!(r"\\?\{}", left.replace('/', r"\"))
            };
            same_file::is_same_file(alias, current).unwrap_or(false)
        }
        _ => false,
    }
}

/// Only recognize absolute drive paths and /mnt/<letter> mounts. Never treat
/// arbitrary Unix paths, UNC shares, or custom mount points as drive aliases.
fn drive_path(path: &str) -> Option<(String, bool)> {
    let wsl = path.starts_with("/mnt/");
    let normalized;
    let path = if wsl {
        path.strip_prefix("/mnt/")?
    } else {
        normalized = path.replace('\\', "/");
        normalized.strip_prefix("//?/").unwrap_or(&normalized)
    };
    let bytes = path.as_bytes();
    if !bytes.first()?.is_ascii_alphabetic() || (wsl && !bytes[0].is_ascii_lowercase()) {
        // /mnt/C can be an unrelated Linux directory, not the default C mount.
        return None;
    }
    let tail = if wsl {
        if bytes.len() == 1 {
            ""
        } else {
            path.strip_prefix(&path[..1])?.strip_prefix('/')?
        }
    } else {
        path.get(1..)?.strip_prefix(":/")?
    };
    let tail = tail.strip_suffix('/').unwrap_or(tail);
    if !tail.is_empty()
        && tail.split('/').any(|part| {
            part.is_empty() || part == "." || part == ".." || part.contains([':', '\\'])
        })
    {
        return None;
    }
    Some((
        format!("{}:/{tail}", char::from(bytes[0]).to_ascii_lowercase()),
        wsl,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_and_default_wsl_drive_roots_share_the_recorded_identity() {
        for (left, right) in [
            ("/mnt/c/work/app", r"C:\work\app"),
            ("/mnt/d/work/app", r"\\?\D:\work\app"),
            ("/mnt/c/Work/App", r"c:\Work\App"),
            ("/mnt/c/含 空格/app", r"C:\含 空格\app"),
            ("/mnt/c", r"C:\"),
            ("/mnt/c/", "C:/"),
            (r"C:\work\app", "c:/work/app/"),
            (r"\\?\C:\work\app", r"C:\work\app"),
        ] {
            for (recorded_root, current) in [(left, right), (right, left)] {
                let recorded_id = project_id(Path::new(recorded_root));
                let recorded = (recorded_id.clone(), recorded_root.to_owned());
                assert_eq!(
                    resolve_id(Some(&recorded), Path::new(current)).unwrap(),
                    recorded_id,
                    "{recorded_root} -> {current}"
                );
            }
        }
    }

    #[test]
    fn unrelated_and_ambiguous_roots_are_rejected() {
        for (left, right) in [
            ("/mnt/c/work/app", r"D:\work\app"),
            ("/mnt/c/work/app", r"C:\work\other"),
            ("/mnt/c/work/app", r"C:\work\app-copy"),
            ("/mnt/c/work/app", r"C:work\app"),
            ("/mnt/c/work/app", r"C:\work\x\..\app"),
            ("/mnt/c/work/app", r"C:\work\\app"),
            ("/mnt/c/work/app", r"\\server\c\work\app"),
            ("/mnt/c/work/app", r"\\?\UNC\server\c\work\app"),
            ("/mnt/c/work/app", r"\\.\C:\work\app"),
            ("/mnt/c/work/app", "/mnt/c/Work/app"),
            ("/mnt/c/work/App", r"C:\work\app"),
            (r"\\?\C:\work\App", r"C:\work\app"),
            ("/mnt/c/work/École", r"C:\work\école"),
            ("/mnt/c/work/app", "/home/work/app"),
            ("/custom/c/work/app", r"C:\work\app"),
            ("/mnt/c/work/app", "/mnt/cc/work/app"),
            ("/mnt/C/work/app", "/mnt/c/work/app"),
            ("/mnt/C/work/app", r"C:\work\app"),
        ] {
            for (recorded_root, current) in [(left, right), (right, left)] {
                let recorded = (
                    project_id(Path::new(recorded_root)),
                    recorded_root.to_owned(),
                );
                assert!(
                    resolve_id(Some(&recorded), Path::new(current)).is_err(),
                    "{recorded_root} -> {current}"
                );
            }
        }
    }

    #[test]
    fn native_roots_keep_their_identity_and_corrupt_ids_are_rejected() {
        for root in ["/home/work/app", "/mnt/c/work/app", r"\\server\share\app"] {
            let id = project_id(Path::new(root));
            assert_eq!(resolve_id(None, Path::new(root)).unwrap(), id);
            let mut recorded = (id.clone(), root.to_owned());
            assert_eq!(resolve_id(Some(&recorded), Path::new(root)).unwrap(), id);
            recorded.0 = "wrong-id".into();
            assert!(resolve_id(Some(&recorded), Path::new(root)).is_err());
        }
    }
}
