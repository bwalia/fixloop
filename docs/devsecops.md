# Fixloop for developers, QA and DevSecOps

This guide covers using Fixloop as a gate: on a developer's machine, in CI, and in team chat. For setting up a model and the GitHub App, see [Getting started](getting-started.md).

## Git hooks (developers)

```sh
fixloop hook install                     # pre-commit: secret scan of staged lines
fixloop hook install --pre-push-review   # also: model review before each push
fixloop hook uninstall
```

The pre-commit hook needs no model and no network. Fixloop never overwrites a hook it did not write (pass `--force` to replace one). Skip once with `git commit --no-verify`.

## Secret scanning

```sh
fixloop scan secrets                     # every tracked and untracked (not ignored) file
fixloop scan secrets --staged            # only lines added in staged changes
fixloop scan secrets --base origin/main  # only lines this branch adds
fixloop scan secrets --exclude 'testdata/**'
```

Fixloop detects private keys, GitHub, GitLab, Slack, Stripe, Google, AWS, OpenAI and Anthropic credentials, JWTs, credentials embedded in URLs, and assigned passwords or tokens. To allow one line (a test fixture or documented example value), add `fixloop:allow-secret` to it, usually in a comment.

Any secret fails the scan (exit code 3). After removing one, revoke and rotate it: it stays in git history.

## Reports and gates (QA and CI)

`fixloop review` and `fixloop scan` share these options:

| Option | Meaning |
|---|---|
| `--format text\|json\|sarif\|markdown` | `sarif` is SARIF 2.1.0 for GitHub code scanning, GitLab, Azure DevOps and most security dashboards; `markdown` suits PR comments and `$GITHUB_STEP_SUMMARY` |
| `--output FILE`, `-o FILE` | Write the report to a file. With `text`, the file gets Markdown and the terminal still gets text |
| `--fail-on SEVERITY` | Exit 3 if any finding is at or above `info`, `low`, `medium`, `high` or `critical`; `never` disables the gate. Defaults: `high` for `review`, `low` (any secret) for `scan secrets` |

Exit codes: `0` passed, `3` the gate failed, `1` an error (bad config, git failure), `2` the command is not implemented yet.

SARIF results carry a `security-severity` score, so GitHub ranks alerts. They also carry a stable `partialFingerprints` value, so the same finding is not re-alerted when lines shift.

## Chat notifications

```sh
export FIXLOOP_NOTIFY_URL=https://hooks.slack.com/services/...   # keep it out of shell history
fixloop review --notify-on-fail-only
```

The payload is chosen from the URL's host: Slack, Microsoft Teams (incoming webhooks and Workflows), Discord, or any other HTTP endpoint, which receives the JSON report. Force a payload shape with `--notify-channel slack|teams|discord|webhook`. All outbound text is passed through secret redaction, and Discord messages cannot ping anyone. If the endpoint is down, Fixloop prints a warning, and the gate result is unchanged.

## CI

A complete GitHub Actions workflow is in [examples/github-actions/fixloop.yml](../examples/github-actions/fixloop.yml). It runs a secret scan uploaded to code scanning and a model review written to the job summary.

GitLab CI, in short:

```yaml
fixloop-secrets:
  script:
    - fixloop scan secrets --base "origin/$CI_MERGE_REQUEST_TARGET_BRANCH_NAME" --format sarif -o gl-secrets.sarif
  artifacts:
    when: always
    paths: [gl-secrets.sarif]
```

## What's next

See [Fixloop vs Google Stitch Loop](competitive/stitch-loop.md) for the developer, QA and DevSecOps feature plan: dependency and IaC scanning, accessibility and latency loops, priorities, and post-merge verification.
