# Fixloop vs Google Stitch Loop

Status: living document · Last checked: 2026-12-13

Google Labs launched [Stitch Loop](https://stitch.google.com/loop/) in November 2026 ([announcement](https://blog.google/innovation-and-ai/models-and-research/google-labs/stitch-loop/)). It is the closest product to Fixloop, so this page tracks what it does, where Fixloop is already ahead, and what we build to stay ahead for developers, QA and DevSecOps teams.

Everything below about Stitch Loop comes from its public landing page and launch coverage. It is a waitlist-only experiment, so we have not used it.

## What Stitch Loop does

Stitch Loop is "a product agent that connects to your codebase and live metrics" and works in four steps: watch a metric, decide what to build, prototype a solution, deploy code (as a PR).

| Area | Stitch Loop (public claims) |
|---|---|
| Built-in loops | **Security** (finds and fixes live vulnerabilities, hardens the app, uses Gemini and CodeMender), **Latency** (slow pages, p95 across every PR), **Accessibility** (violations across pages, re-checked every deploy) |
| Custom loops | Any metric with a goal: SEO, conversion, NPS, CLS, support tickets, onboarding drop-off, top errors, failed payments, repeated community requests |
| Inputs | GitHub plus a live URL on day one; 180–200+ integrations (Sentry, PostHog, Search Console, Core Web Vitals, Lighthouse, Intercom, Linear, Slack, Discord, Stripe, Jira, GitLab, Bitbucket, …), custom MCP servers, CLI uploads |
| Execution | Builds code in an isolated cloud sandbox, opens a PR, **never merges automatically** |
| Outcome tracking | After merge, checks whether the metric moved, "reflects", and re-ranks what it tries next |
| Surfaces | Web UI (evidence, fix preview, PRs), Slack digest of prioritised suggestions, CLI (`loop init`, `loop priorities --top 3`, `loop pull <loop> \| claude`, `loop status --metrics`), send to Jira or Linear in one click |
| Access | Waitlist; Google AI Ultra users first; Google-hosted only; Gemini only |

## Where Fixloop is already ahead

| | Fixloop | Stitch Loop |
|---|---|---|
| Licence and hosting | Apache-2.0, self-hosted, one binary, Kubernetes manifests | Closed, Google-hosted, waitlist |
| Models | Anthropic, OpenAI, Gemini, Azure, Bedrock, Vertex **and** fully offline (Ollama, vLLM, llama.cpp, NIM) | Gemini |
| Data control | Per-repo `data_egress: local-only`; secrets redacted before any model call | Code and metrics go to Google |
| Review of human PRs | Inline review comments, suggestions, check runs, `/fixloop review` | Not offered; it opens its own PRs |
| Works offline / air-gapped | Yes | No |
| Safety defaults | Never pushes to the default branch, never merges, untrusted-input prompt isolation (ADR-0005) | Never merges |

## Feature plan by persona

Legend: ✅ shipped · 🆕 shipped in this change · 📅 planned (roadmap phase) · ➕ new item added to the roadmap by this analysis.

### Developers

| Feature | Status | Notes |
|---|---|---|
| Review local changes before push | ✅ | `fixloop review` |
| Review PRs automatically and on demand | ✅ | GitHub App, `/fixloop review` |
| Git hooks: pre-commit secret scan, pre-push review | 🆕 | `fixloop hook install [--pre-push-review]` |
| Reports in JSON / SARIF / Markdown | 🆕 | `--format`, `--output` on `review` and `scan` |
| Fix PRs from findings and issues, test-gated | 📅 4 | Fixer and Bug Fixer in a sandbox |
| `fixloop priorities --top N` (ranked work across findings, issues and signals) | ➕ | Matches `loop priorities` |
| `fixloop pull <id>`: spec, evidence and acceptance criteria piped to any coding agent (Claude Code, Cursor, Codex) | ➕ | Matches `loop pull … \| claude`, but agent-neutral |
| MCP server so coding agents can call Fixloop | 📅 5 | |
| IDE / GitHub Action without hosting | 📅 9 | Action needs release binaries |

### QA

| Feature | Status | Notes |
|---|---|---|
| Test-gap findings in reviews | ✅ | `test-gap` category |
| CI quality gate with a configurable threshold | 🆕 | `--fail-on info\|low\|medium\|high\|critical\|never`, exit code 3 |
| Markdown summary for CI job pages | 🆕 | `--format markdown -o "$GITHUB_STEP_SUMMARY"` |
| Fixes must pass build, tests, lint and a second review | 📅 4 | |
| **Accessibility loop**: axe-core / Lighthouse scan of preview URLs, findings, fix PRs, re-check each deploy | ➕ | Matches Stitch's accessibility loop |
| **Latency loop**: Lighthouse / Core Web Vitals budgets per route, regression findings on PRs | ➕ | Matches Stitch's latency loop |
| Flaky-test detection from CI logs | ➕ | Uses the planned `CiSource` trait |
| Post-merge verification: did the metric or error rate move? | ➕ | Matches "learns from every loop" |

### DevSecOps

| Feature | Status | Notes |
|---|---|---|
| Secrets never reach a model; committed secrets are critical findings | ✅ | |
| Standalone secret scan (tree, staged, or branch) with allow marker | 🆕 | `fixloop scan secrets`, `fixloop:allow-secret` |
| SARIF upload to GitHub code scanning | 🆕 | security-severity scores for alert ranking |
| Chat alerts: Slack, Teams, Discord, generic webhook | 🆕 | `--notify` / `FIXLOOP_NOTIFY_URL`, redacted |
| Issue filing with dedupe (GitHub Issues, Jira, Linear) | 📅 3 | Stitch: "send to Jira or Linear" |
| Sentry error ingestion → Bug Fixer | 📅 3–4 | Stitch: "squash top errors" |
| **Dependency scan (SCA)** via OSV, with fix PRs that bump versions | ➕ | |
| **IaC and container scan** (Dockerfile, Kubernetes, Terraform misconfigurations) | ➕ | |
| Secret scan of git history | ➕ | |
| SSO, RBAC, hash-chained audit log, budgets | 📅 8 | |
| Signed images, SBOM, Helm, operator | 📅 9 | |

### Loops (outcome-driven work)

Stitch Loop's main idea is a recurring job that watches a metric and keeps opening PRs until a goal is met. Fixloop already has the parts (durable job queue, scheduler role, sandbox, fix PRs). The new **Loops** track adds:

1. A `loop` definition in `.fixloop.yaml`: signal source, metric, goal, schedule, allowed paths, and budget.
2. Signal adapters behind a `SignalSource` trait: Lighthouse/CWV, axe, Sentry, PostHog, Prometheus queries and generic HTTP JSON. Self-hosted sources come first, so loops also work offline.
3. Loop runs: pick a candidate, open a fix PR, re-measure after merge, record the outcome, and re-rank the next candidates.
4. Daily digest to Slack/Teams (built on `fixloop-notify`).

The track depends on Phases 3–4 (issues and the Fixer) and is listed in [ROADMAP.md](../../ROADMAP.md).

## Shipped in this change

- `fixloop scan secrets`: whole tree, `--staged`, or `--base <ref>`; `--exclude` globs; `fixloop:allow-secret` marker; no model, no network.
- `fixloop hook install|uninstall`: pre-commit secret scan and optional pre-push review. Never overwrites hooks Fixloop did not write.
- `--format text|json|sarif|markdown`, `--output`, `--fail-on`, `--notify`, `--notify-channel`, `--notify-on-fail-only` on `review` and `scan`.
- `fixloop-notify`: Slack, Teams, Discord and generic webhook notifiers. Outbound text is redacted, and Discord mentions are disabled.
- An example GitHub Actions workflow: [examples/github-actions/fixloop.yml](../../examples/github-actions/fixloop.yml).
- A guide: [docs/devsecops.md](../devsecops.md).
