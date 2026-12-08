#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-system-configs-backup: real tar(1)-based system config
//! backup/restore (etcbackup/tar-snapshot style).
//!
//! Profiles declare the paths to capture (default: /etc). `create`
//! makes `<store>/<name>.tar.gz` via `tar -czpf` (preserves perms,
//! dereferences nothing) plus a `.manifest` sidecar listing members.
//! `restore` extracts to a destination (default: a scratch dir —
//! in-place restore requires `--in-place` and root).
//! `verify` runs `gzip -t` + member count; `list`/`show`/`delete`
//! manage the store.
//!
//! Binaries: `tar`, `gzip -t` via tar itself. Env overrides:
//! `SIGMAOS_TAR`, `SIGMAOS_BACKUP_STORE`, `SIGMAOS_BACKUP_NOW`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

/// A backup profile: name → absolute paths to capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// Profile name.
    pub name: String,
    /// Absolute paths included in the archive.
    pub paths: Vec<String>,
    /// Exclusion patterns passed to tar --exclude.
    pub excludes: Vec<String>,
}

/// Default profile covering /etc minus volatile bits.
pub fn default_profile() -> Profile {
    Profile {
        name: "etc".to_string(),
        paths: vec!["/etc".to_string()],
        excludes: vec![
            "etc/ld.so.cache".to_string(),
            "etc/.pwd.lock".to_string(),
            "etc/mtab".to_string(),
            "etc/resolv.conf".to_string(),
        ],
    }
}

fn tar_bin() -> String {
    std::env::var("SIGMAOS_TAR").unwrap_or_else(|_| "tar".to_string())
}

/// Store dir: $SIGMAOS_BACKUP_STORE or XDG data dir.
pub fn store_dir() -> PathBuf {
    if let Ok(d) = std::env::var("SIGMAOS_BACKUP_STORE") {
        return PathBuf::from(d);
    }
    std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|_| std::env::var("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|_| PathBuf::from("/tmp"))
        .join("sigmaos/system-configs-backup")
}

/// Archive path for a backup name.
pub fn archive_path(name: &str) -> PathBuf {
    store_dir().join(format!("{name}.tar.gz"))
}

/// Manifest sidecar path.
pub fn manifest_path(name: &str) -> PathBuf {
    store_dir().join(format!("{name}.manifest"))
}

/// Validate backup name (no traversal, tar-safe).
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
}

/// Timestamp name `YYYYMMDD-HHMMSS` (civil-from-epoch, UTC).
pub fn timestamp() -> String {
    if let Ok(t) = std::env::var("SIGMAOS_BACKUP_NOW") {
        return t;
    }
    let secs = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    civil(secs)
}

fn civil(secs: u64) -> String {
    let days = secs / 86400;
    let rem = secs % 86400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = if mo <= 2 { y + 1 } else { y };
    format!("{yr:04}{mo:02}{d:02}-{h:02}{m:02}{s:02}")
}

/// List archive member paths via `tar -tzf`.
pub fn list_members(archive: &Path) -> io::Result<Vec<String>> {
    let out = Command::new(tar_bin())
        .args(["-tzf"])
        .arg(archive)
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "tar -t failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim_end_matches('/').to_string())
        .filter(|l| !l.is_empty())
        .collect())
}

/// Create a backup of `profile` named `name`.
/// Returns (archive_path, member_count).
pub fn create(profile: &Profile, name: &str) -> io::Result<(PathBuf, usize)> {
    if !valid_name(name) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("bad backup name: {name:?}"),
        ));
    }
    for p in &profile.paths {
        if !Path::new(p).exists() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("profile path missing: {p}"),
            ));
        }
    }
    let dir = store_dir();
    fs::create_dir_all(&dir)?;
    let archive = archive_path(name);
    let tmp = archive.with_extension("tmp");

    let mut args: Vec<String> = vec![
        "-czpf".to_string(),
        tmp.display().to_string(),
        "--warning=no-file-changed".to_string(),
    ];
    for ex in &profile.excludes {
        args.push("--exclude".to_string());
        args.push(ex.clone());
    }
    args.extend(profile.paths.iter().cloned());

    let out = Command::new(tar_bin()).args(&args).output()?;
    if !out.status.success() {
        let _ = fs::remove_file(&tmp);
        return Err(io::Error::other(format!(
            "tar failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    fs::rename(&tmp, &archive)?;

    // manifest sidecar: member list + profile + timestamp
    let members = list_members(&archive).unwrap_or_default();
    let manifest = format!(
        "name\t{name}\nprofile\t{}\ncreated\t{}\nmembers\t{}\npaths\t{}\n",
        profile.name,
        timestamp(),
        members.len(),
        profile.paths.join(",")
    );
    fs::write(manifest_path(name), manifest)?;
    Ok((archive, members.len()))
}

/// Restore archive `name` into `dest` (created if missing).
/// Returns member count extracted.
pub fn restore(name: &str, dest: &Path) -> io::Result<usize> {
    let archive = archive_path(name);
    if !archive.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no backup {name}"),
        ));
    }
    fs::create_dir_all(dest)?;
    let members = list_members(&archive)?;
    let out = Command::new(tar_bin())
        .args(["-xzpf"])
        .arg(&archive)
        .arg("-C")
        .arg(dest)
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "tar extract failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(members.len())
}

/// Verify archive integrity: `tar -tzf` must succeed and members>0.
pub fn verify(name: &str) -> io::Result<usize> {
    let archive = archive_path(name);
    if !archive.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no backup {name}"),
        ));
    }
    let members = list_members(&archive)?;
    if members.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "empty archive"));
    }
    Ok(members.len())
}

/// List backup names (sorted, newest last since timestamped).
pub fn list() -> io::Result<Vec<String>> {
    let mut names = Vec::new();
    let dir = store_dir();
    match fs::read_dir(&dir) {
        Ok(entries) => {
            for e in entries.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "gz") {
                    if let Some(stem) = p.file_name().and_then(|s| s.to_str()) {
                        if let Some(name) = stem.strip_suffix(".tar.gz") {
                            names.push(name.to_string());
                        }
                    }
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    names.sort();
    Ok(names)
}

/// Read manifest sidecar.
pub fn show_manifest(name: &str) -> io::Result<String> {
    if !valid_name(name) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad name"));
    }
    fs::read_to_string(manifest_path(name))
}

/// Delete archive + manifest.
pub fn delete(name: &str) -> io::Result<()> {
    if !valid_name(name) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "bad name"));
    }
    let archive = archive_path(name);
    if !archive.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("no backup {name}"),
        ));
    }
    fs::remove_file(&archive)?;
    let _ = fs::remove_file(manifest_path(name));
    Ok(())
}

/// Size of archive on disk.
pub fn archive_size(name: &str) -> io::Result<u64> {
    Ok(fs::metadata(archive_path(name))?.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn setup() -> (PathBuf, PathBuf, Profile) {
        let root = std::env::temp_dir().join(format!(
            "sigmaos-cfgbak-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let etc = root.join("etc");
        let store = root.join("store");
        fs::create_dir_all(etc.join("sub")).unwrap();
        fs::create_dir_all(&store).unwrap();
        fs::write(etc.join("hostname"), "testhost\n").unwrap();
        fs::write(etc.join("sub/conf"), "setting=1\n").unwrap();
        fs::write(etc.join("big"), vec![b'x'; 100_000]).unwrap();
        let prof = Profile {
            name: "testetc".into(),
            paths: vec![etc.display().to_string()],
            excludes: vec![],
        };
        std::env::set_var("SIGMAOS_BACKUP_STORE", &store);
        std::env::set_var("SIGMAOS_BACKUP_NOW", "20240102-030405");
        (etc, store, prof)
    }

    #[test]
    fn name_and_timestamp() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("SIGMAOS_BACKUP_NOW", "20240102-030405");
        assert!(valid_name("2024-01-01_abc"));
        assert!(!valid_name("../x"));
        assert!(!valid_name("a/b"));
        assert_eq!(timestamp(), "20240102-030405");
        std::env::remove_var("SIGMAOS_BACKUP_NOW");
    }

    #[test]
    fn create_restore_verify_e2e() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (etc, store, prof) = setup();
        let dest_root = etc.parent().unwrap().join("restore");

        let (archive, members) = create(&prof, "snap1").unwrap();
        assert!(archive.exists());
        assert!(members >= 3);
        assert_eq!(
            archive_size("snap1").unwrap(),
            fs::metadata(&archive).unwrap().len()
        );

        // verify integrity
        assert!(verify("snap1").unwrap() >= 3);

        // manifest sidecar exists
        assert!(show_manifest("snap1").unwrap().contains("snap1"));

        // restore to scratch and compare
        let n = restore("snap1", &dest_root).unwrap();
        assert_eq!(n, members);
        // tar strips leading / — members are like "tmp/.../etc/hostname"
        // find the etc dir under dest
        let mut found = false;
        for e in fs::read_dir(&dest_root).unwrap().flatten() {
            let p = e.path();
            // could be nested tmp/... path; search recursively for hostname
            let mut stack = vec![p];
            while let Some(d) = stack.pop() {
                if d.is_dir() {
                    for se in fs::read_dir(&d).unwrap().flatten() {
                        let sp = se.path();
                        if sp.is_dir() {
                            stack.push(sp);
                        } else if sp.file_name().unwrap() == "hostname" {
                            assert_eq!(fs::read_to_string(&sp).unwrap(), "testhost\n");
                            found = true;
                        }
                    }
                }
            }
        }
        assert!(found, "restored hostname not found");

        // list + delete
        assert!(list().unwrap().contains(&"snap1".to_string()));
        delete("snap1").unwrap();
        assert!(!list().unwrap().contains(&"snap1".to_string()));
        assert!(!archive.exists());

        std::env::remove_var("SIGMAOS_BACKUP_STORE");
        std::env::remove_var("SIGMAOS_BACKUP_NOW");
        let _ = fs::remove_dir_all(etc.parent().unwrap());
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn excludes_work() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (etc, _store, mut prof) = setup();
        prof.excludes = vec!["*/big".to_string()];
        let (_a, members) = create(&prof, "no-big").unwrap();
        let ms = list_members(&_a).unwrap();
        assert!(
            !ms.iter().any(|m| m.ends_with("/big")),
            "big should be excluded"
        );
        assert!(members >= 2);
        let _ = fs::remove_dir_all(etc.parent().unwrap());
    }
}
