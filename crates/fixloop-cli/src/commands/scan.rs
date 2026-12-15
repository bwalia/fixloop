//! `fixloop scan`: model-free checks for CI and git hooks.
//!
//! `fixloop scan secrets` finds committed credentials in the whole tree, in
//! staged changes (pre-commit) or in a branch's changes (CI on a PR). No
//! code leaves the machine.

use std::path::{Path, PathBuf};
use std::process::Command;

use clap::{Args, Subcommand};
use fixloop_agents::report::ReportMeta;
use fixloop_agents::secret_scan;
use fixloop_core::domain::{Finding, Severity};
use globset::{Glob, GlobSet, GlobSetBuilder};

use super::output::{GATE_EXIT, OutputArgs};
use crate::CliError;

/// `fixloop scan` subcommands.
#[derive(Debug, Subcommand)]
pub(crate) enum ScanCommand {
    /// Find credentials (API keys, tokens, private keys) in code.
    /// Add `fixloop:allow-secret` to a line to allow it.
    Secrets(SecretsArgs),
}

/// Arguments for `fixloop scan secrets`.
#[derive(Debug, Args)]
pub(crate) struct SecretsArgs {
    /// Repository or directory to scan.
    #[arg(long, default_value = ".")]
    path: PathBuf,

    /// Only lines added in staged changes (for a pre-commit hook).
    #[arg(long, conflicts_with = "base")]
    staged: bool,

    /// Only lines added since the branch left this ref (for PR pipelines),
    /// e.g. `origin/main`.
    #[arg(long)]
    base: Option<String>,

    /// Glob of paths to skip; repeat for more, e.g. `--exclude 'testdata/**'`.
    #[arg(long)]
    exclude: Vec<String>,

    #[command(flatten)]
    out: OutputArgs,
}

pub(crate) fn run(cmd: &ScanCommand) -> Result<(), CliError> {
    match cmd {
        ScanCommand::Secrets(args) => {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(|e| CliError::new(format!("could not start async runtime: {e}"), None))?;
            let failed = runtime.block_on(secrets(args))?;
            if failed {
                std::process::exit(GATE_EXIT);
            }
            Ok(())
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn exclude_set(globs: &[String]) -> Result<GlobSet, CliError> {
    let mut b = GlobSetBuilder::new();
    for g in globs {
        b.add(
            Glob::new(g)
                .map_err(|e| CliError::new(format!("bad --exclude pattern `{g}`: {e}"), None))?,
        );
    }
    b.build()
        .map_err(|e| CliError::new(format!("bad --exclude patterns: {e}"), None))
}

/// Files to scan: tracked and untracked-but-not-ignored in a git repo, else
/// a directory walk that skips common build and dependency folders.
fn list_files(root: &Path) -> Vec<PathBuf> {
    if let Some(out) = git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
    ) {
        return out
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect();
    }
    let mut files = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&rel)) else {
            continue;
        };
        for e in entries.filter_map(Result::ok) {
            let name = e.file_name();
            let n = name.to_string_lossy();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !matches!(
                    n.as_ref(),
                    ".git" | "target" | "node_modules" | "vendor" | ".venv"
                ) {
                    stack.push(rel.join(&name));
                }
            } else if ft.is_file() {
                files.push(rel.join(&name));
            }
        }
    }
    files.sort();
    files
}

async fn secrets(args: &SecretsArgs) -> Result<bool, CliError> {
    let dir = &args.path;
    if !dir.is_dir() {
        return Err(CliError::new(
            format!("{} is not a directory", dir.display()),
            None,
        ));
    }
    let excluded = exclude_set(&args.exclude)?;
    let in_git = git(dir, &["rev-parse", "--show-toplevel"]);
    let root = in_git
        .as_deref()
        .map(|s| PathBuf::from(s.trim()))
        .unwrap_or_else(|| dir.clone());

    let (mut findings, scanned, scope): (Vec<Finding>, usize, String) =
        if args.staged || args.base.is_some() {
            if in_git.is_none() {
                return Err(CliError::new(
                    "--staged and --base need a git repository",
                    Some("run inside a repository, or drop the flag to scan all files".into()),
                ));
            }
            let (diff, scope) = if args.staged {
                (
                    git(
                        &root,
                        &[
                            "diff",
                            "--cached",
                            "--no-color",
                            "--no-ext-diff",
                            "--unified=0",
                        ],
                    ),
                    "staged changes".to_owned(),
                )
            } else {
                let base = args.base.clone().unwrap_or_default();
                let mb = git(&root, &["merge-base", &base, "HEAD"]).ok_or_else(|| {
                    CliError::new(
                        format!("cannot compare with `{base}`"),
                        Some("fetch it first, e.g. `git fetch origin main`".into()),
                    )
                })?;
                (
                    git(
                        &root,
                        &[
                            "diff",
                            "--no-color",
                            "--no-ext-diff",
                            "--unified=0",
                            mb.trim(),
                        ],
                    ),
                    format!("changes since `{base}`"),
                )
            };
            let diff = diff.ok_or_else(|| CliError::new("git diff failed", None))?;
            let files = fixloop_agents::diff::parse(&diff).len();
            (secret_scan::scan_diff(&diff), files, scope)
        } else {
            let files = list_files(&root);
            let mut found = Vec::new();
            let mut scanned = 0;
            for rel in &files {
                if excluded.is_match(rel) {
                    continue;
                }
                let Ok(bytes) = std::fs::read(root.join(rel)) else {
                    continue;
                };
                if bytes.len() > secret_scan::MAX_FILE_BYTES {
                    continue;
                }
                let text = String::from_utf8_lossy(&bytes);
                scanned += 1;
                found.extend(secret_scan::scan_text(
                    &rel.to_string_lossy().replace('\\', "/"),
                    &text,
                ));
            }
            (found, scanned, "all files".to_owned())
        };
    findings.retain(|f| !excluded.is_match(&f.path));

    if args.out.wants_text() {
        for f in &findings {
            println!(
                "{}:{}  {} {}  {}",
                f.path,
                f.line,
                f.severity.as_str().to_uppercase(),
                f.category.as_str(),
                f.title
            );
        }
        if findings.is_empty() {
            println!("No secrets found in {scope} ({scanned} file(s)).");
        } else {
            println!(
                "\n{} possible secret(s) in {scope} ({scanned} file(s)). Remove, then revoke and rotate each one; it stays in git history.",
                findings.len()
            );
        }
    }
    let meta = ReportMeta {
        kind: "secret-scan".into(),
        files_scanned: Some(scanned),
        ..ReportMeta::default()
    };
    let title = format!(
        "Fixloop secret scan: {} finding(s) in {}",
        findings.len(),
        root.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| root.display().to_string())
    );
    // Any secret fails by default: they are all critical.
    args.out
        .emit(&findings, &meta, &title, None, Some(Severity::Low))
        .await
}
