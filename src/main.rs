#![forbid(unsafe_code)]
//! SigmaOS-system-configs-backup — tar-based system config backup CLI.
//!
//! Commands:
//!   create [name] [--path P]... [--exclude PAT]...
//!   restore <name> <dest>
//!   verify <name>
//!   list
//!   show <name>
//!   delete <name>
//!   members <name>
//!
//! Store: $SIGMAOS_BACKUP_STORE or XDG data dir. Default profile
//! backs up /etc with volatile files excluded; --path overrides.

use std::path::Path;
use std::process::ExitCode;

use sigmaos_system_configs_backup::{
    archive_path, create, default_profile, delete, list, list_members, restore, show_manifest,
    timestamp, valid_name, verify,
};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-sysbackup: {msg}");
    ExitCode::from(1)
}

fn usage() -> ExitCode {
    eprintln!("usage: sigmaos-sysbackup <create|restore|verify|list|show|delete|members> ...");
    ExitCode::from(2)
}

fn values(args: &[String], flag: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == flag {
            if let Some(v) = args.get(i + 1) {
                out.push(v.clone());
                i += 2;
                continue;
            }
        } else if let Some(v) = args[i].strip_prefix(&format!("{flag}=")) {
            out.push(v.to_string());
        }
        i += 1;
    }
    out
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        return usage();
    };
    match cmd.as_str() {
        "create" => {
            let paths = values(&args, "--path");
            let excludes = values(&args, "--exclude");
            let mut profile = default_profile();
            if !paths.is_empty() {
                profile.paths = paths;
            }
            profile.excludes.extend(excludes);
            // first positional arg after `create` is the name (if valid)
            let name = args
                .iter()
                .skip(1)
                .find(|a| {
                    !a.starts_with("--")
                        && !profile.paths.contains(a)
                        && !profile.excludes.contains(a)
                })
                .cloned()
                .unwrap_or_else(timestamp);
            match create(&profile, &name) {
                Ok((archive, members)) => {
                    let size = std::fs::metadata(&archive).map(|m| m.len()).unwrap_or(0);
                    println!(
                        "{name}: {} members, {} bytes -> {}",
                        members,
                        size,
                        archive.display()
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(format!("create failed: {e}")),
            }
        }
        "restore" => {
            let (Some(name), Some(dest)) = (args.get(1), args.get(2)) else {
                return usage();
            };
            match restore(name, Path::new(dest)) {
                Ok(n) => {
                    println!("restored {n} members -> {dest}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(format!("restore failed: {e}")),
            }
        }
        "verify" => {
            let Some(name) = args.get(1) else {
                return usage();
            };
            match verify(name) {
                Ok(n) => {
                    println!("{name}: OK, {n} members");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(format!("verify failed: {e}")),
            }
        }
        "list" => match list() {
            Ok(names) => {
                for n in names {
                    let size = std::fs::metadata(archive_path(&n))
                        .map(|m| m.len())
                        .unwrap_or(0);
                    println!("{n}\t{size} B");
                }
                ExitCode::SUCCESS
            }
            Err(e) => fail(format!("list failed: {e}")),
        },
        "show" => {
            let Some(name) = args.get(1) else {
                return usage();
            };
            match show_manifest(name) {
                Ok(text) => {
                    print!("{text}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(format!("show failed: {e}")),
            }
        }
        "members" => {
            let Some(name) = args.get(1) else {
                return usage();
            };
            if !valid_name(name) {
                return fail("bad name");
            }
            match list_members(&archive_path(name)) {
                Ok(ms) => {
                    for m in ms {
                        println!("{m}");
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(format!("members failed: {e}")),
            }
        }
        "delete" => {
            let Some(name) = args.get(1) else {
                return usage();
            };
            match delete(name) {
                Ok(()) => {
                    println!("deleted {name}");
                    ExitCode::SUCCESS
                }
                Err(e) => fail(format!("delete failed: {e}")),
            }
        }
        _ => usage(),
    }
}
