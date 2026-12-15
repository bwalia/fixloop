//! `fixloop hook`: install git hooks that run Fixloop before code leaves the
//! developer's machine.
//!
//! * `pre-commit`: `fixloop scan secrets --staged` (no model, fast).
//! * `pre-push` (opt-in): `fixloop review`, blocking on high-severity findings.

use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{Args, Subcommand};

use crate::CliError;

/// Marks hooks Fixloop wrote, so it never overwrites or removes anyone else's.
const MARKER: &str = "# Installed by `fixloop hook install`.";

/// `fixloop hook` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum HookCommand {
    /// Add a pre-commit secret scan (and optionally a pre-push review).
    Install(HookArgs),
    /// Remove the hooks Fixloop installed.
    Uninstall(HookArgs),
}

/// Arguments for `fixloop hook`.
#[derive(Debug, Args)]
pub(crate) struct HookArgs {
    /// Repository directory.
    #[arg(long, default_value = ".")]
    path: PathBuf,

    /// Also review changes with a model before each push.
    #[arg(long)]
    pre_push_review: bool,

    /// Replace an existing hook that Fixloop did not write.
    #[arg(long)]
    force: bool,
}

fn hooks_dir(repo: &Path) -> Result<PathBuf, CliError> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["rev-parse", "--path-format=absolute", "--git-path", "hooks"])
        .output()
        .map_err(|e| CliError::new(format!("could not run git: {e}"), None))?;
    if !out.status.success() {
        return Err(CliError::new(
            format!("{} is not a git repository", repo.display()),
            Some("pass --path with a repository".into()),
        ));
    }
    Ok(PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

fn script(body: &str) -> String {
    format!(
        "#!/bin/sh\n{MARKER}\n# Remove with `fixloop hook uninstall`; skip once with `git commit --no-verify`.\ncommand -v fixloop >/dev/null 2>&1 || {{ echo 'fixloop not found on PATH; skipping hook' >&2; exit 0; }}\n{body}\n"
    )
}

fn ours(path: &Path) -> bool {
    std::fs::read_to_string(path).is_ok_and(|t| t.contains(MARKER))
}

fn write_hook(dir: &Path, name: &str, body: &str, force: bool) -> Result<(), CliError> {
    let path = dir.join(name);
    if path.exists() && !ours(&path) && !force {
        return Err(CliError::new(
            format!(
                "{} already exists and was not written by Fixloop",
                path.display()
            ),
            Some("add the Fixloop command to it yourself, or pass --force to replace it".into()),
        ));
    }
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::write(&path, script(body)))
        .map_err(|e| CliError::new(format!("could not write {}: {e}", path.display()), None))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).map_err(|e| {
            CliError::new(
                format!("could not make {} executable: {e}", path.display()),
                None,
            )
        })?;
    }
    println!("Installed {}", path.display());
    Ok(())
}

pub(crate) fn run(cmd: &HookCommand) -> Result<(), CliError> {
    match cmd {
        HookCommand::Install(a) => {
            let dir = hooks_dir(&a.path)?;
            write_hook(
                &dir,
                "pre-commit",
                "exec fixloop scan secrets --staged",
                a.force,
            )?;
            if a.pre_push_review {
                write_hook(
                    &dir,
                    "pre-push",
                    "exec fixloop review --fail-on high",
                    a.force,
                )?;
            }
            Ok(())
        }
        HookCommand::Uninstall(a) => {
            let dir = hooks_dir(&a.path)?;
            for name in ["pre-commit", "pre-push"] {
                let p = dir.join(name);
                if ours(&p) {
                    std::fs::remove_file(&p).map_err(|e| {
                        CliError::new(format!("could not remove {}: {e}", p.display()), None)
                    })?;
                    println!("Removed {}", p.display());
                }
            }
            Ok(())
        }
    }
}
