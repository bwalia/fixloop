//! End-to-end tests of the `fixloop` binary.

#![allow(clippy::unwrap_used)] // test-only crate

use assert_cmd::Command;
use predicates::prelude::*;

fn fixloop() -> Command {
    let mut cmd = Command::cargo_bin("fixloop").unwrap();
    cmd.env_remove("FIXLOOP_CONFIG");
    cmd
}

#[test]
fn help_works() {
    fixloop()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicate::str::contains(
            "review, find, file, fix, check, close",
        ))
        .stdout(predicate::str::contains("init"));
}

#[test]
fn init_creates_valid_config_and_refuses_overwrite() {
    let dir = tempfile::tempdir().unwrap();
    fixloop().arg("init").arg(dir.path()).assert().success();
    assert!(dir.path().join(".fixloop.yaml").is_file());
    assert!(
        dir.path()
            .join(".fixloop/rules/example-no-unwrap.md")
            .is_file()
    );

    fixloop()
        .args(["config", "validate-repo"])
        .arg(dir.path())
        .assert()
        .success();

    fixloop()
        .arg("init")
        .arg(dir.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("already exists"))
        .stderr(predicate::str::contains("hint: pass --force"));
}

#[test]
fn invalid_server_config_shows_hint() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("fixloop.yaml");
    std::fs::write(
        &file,
        "llm: { offline: true, providers: { c: { kind: openai } } }",
    )
    .unwrap();
    fixloop()
        .arg("--config")
        .arg(&file)
        .args(["config", "validate"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("llm.providers.c"))
        .stderr(predicate::str::contains("hint:"));
}

#[test]
fn unimplemented_command_exits_2_with_phase() {
    fixloop()
        .args(["fix", "https://github.com/o/r/issues/1"])
        .assert()
        .code(2)
        .stderr(predicate::str::contains("Phase 4"));
}

fn example(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name)
}

#[test]
fn llm_list_shows_offline_local_endpoint_only() {
    fixloop()
        .arg("--config")
        .arg(example("fixloop-local.yaml"))
        .args(["llm", "list"])
        .assert()
        .success()
        .stdout(predicate::str::contains("offline: true"))
        .stdout(predicate::str::contains(
            "allowed endpoints: localhost:11434\n",
        ));
}

#[test]
fn llm_test_unknown_model_is_a_clear_error() {
    fixloop()
        .arg("--config")
        .arg(example("fixloop-local.yaml"))
        .args(["llm", "test", "--model", "nope"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("model `nope`"))
        .stderr(predicate::str::contains("hint:"));
}

#[test]
fn example_configs_are_valid() {
    for name in [
        "fixloop.yaml",
        "fixloop-local.yaml",
        "fixloop-frontier.yaml",
    ] {
        fixloop()
            .arg("--config")
            .arg(example(name))
            .args(["config", "validate"])
            .assert()
            .success();
    }
}

fn git_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .arg("-C")
            .arg(dir.path())
            .args(args)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "git {args:?}");
    };
    run(&["init", "-q"]);
    run(&["config", "user.email", "t@example.com"]);
    run(&["config", "user.name", "t"]);
    std::fs::write(dir.path().join("a.txt"), "ok\n").unwrap();
    run(&["add", "."]);
    run(&["commit", "-qm", "init"]);
    dir
}

// Built at run time so this test file does not trip secret scanners.
fn fake_token() -> String {
    format!("ghp_{}", "c".repeat(36))
}

#[test]
fn scan_secrets_gates_and_writes_sarif() {
    let dir = git_repo();
    std::fs::write(
        dir.path().join("leak.py"),
        format!("key = \"{}\"\n", fake_token()),
    )
    .unwrap();
    fixloop()
        .args(["scan", "secrets", "--path"])
        .arg(dir.path())
        .assert()
        .code(3)
        .stdout(predicate::str::contains("leak.py:1"));

    let sarif = dir.path().join("out.sarif");
    fixloop()
        .args([
            "scan",
            "secrets",
            "--format",
            "sarif",
            "--fail-on",
            "never",
            "--path",
        ])
        .arg(dir.path())
        .arg("-o")
        .arg(&sarif)
        .assert()
        .success();
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&sarif).unwrap()).unwrap();
    assert_eq!(v["version"], "2.1.0");
    assert_eq!(
        v["runs"][0]["results"][0]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        "leak.py"
    );
}

#[test]
fn scan_secrets_staged_only_sees_staged_lines() {
    let dir = git_repo();
    std::fs::write(
        dir.path().join("leak.py"),
        format!("k = \"{}\"\n", fake_token()),
    )
    .unwrap();
    // Not staged yet: clean.
    fixloop()
        .args(["scan", "secrets", "--staged", "--path"])
        .arg(dir.path())
        .assert()
        .success();
    std::process::Command::new("git")
        .arg("-C")
        .arg(dir.path())
        .args(["add", "leak.py"])
        .output()
        .unwrap();
    fixloop()
        .args(["scan", "secrets", "--staged", "--format", "json", "--path"])
        .arg(dir.path())
        .assert()
        .code(3)
        .stdout(predicate::str::contains("\"total\": 1"));
}

#[test]
fn hook_install_is_safe_and_reversible() {
    let dir = git_repo();
    let hook = dir.path().join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\necho mine\n").unwrap();
    fixloop()
        .args(["hook", "install", "--path"])
        .arg(dir.path())
        .assert()
        .failure()
        .stderr(predicate::str::contains("not written by Fixloop"));
    std::fs::remove_file(&hook).unwrap();
    fixloop()
        .args(["hook", "install", "--path"])
        .arg(dir.path())
        .assert()
        .success();
    assert!(
        std::fs::read_to_string(&hook)
            .unwrap()
            .contains("scan secrets --staged")
    );
    fixloop()
        .args(["hook", "uninstall", "--path"])
        .arg(dir.path())
        .assert()
        .success();
    assert!(!hook.exists());
}
