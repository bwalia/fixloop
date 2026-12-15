//! Shared report output, CI gate and chat notification options for commands
//! that produce findings (`review`, `scan`).

use std::path::PathBuf;

use clap::Args;
use fixloop_agents::report::{self, Format, ReportMeta};
use fixloop_core::domain::{Finding, Severity};
use fixloop_notify::{Channel, Digest};

use crate::CliError;

/// Exit code when the `--fail-on` gate trips.
pub(crate) const GATE_EXIT: i32 = 3;

/// Output and gate options.
#[derive(Debug, Args)]
pub(crate) struct OutputArgs {
    /// Report format: text, json, sarif (GitHub code scanning) or markdown.
    #[arg(long, default_value = "text", value_parser = parse_format)]
    format: Format,

    /// Write the report to this file instead of stdout. With `--format text`,
    /// the file gets Markdown and the terminal still gets text.
    #[arg(long, short = 'o')]
    output: Option<PathBuf>,

    /// Exit with code 3 when any finding is at or above this severity
    /// (info, low, medium, high, critical, or never).
    #[arg(long, value_parser = parse_fail_on)]
    fail_on: Option<FailOn>,

    /// Post a summary to this Slack, Teams, Discord or generic webhook URL.
    /// Prefer the environment variable: URLs on the command line end up in
    /// shell history and CI logs.
    #[arg(long, env = "FIXLOOP_NOTIFY_URL", hide_env_values = true)]
    notify: Option<String>,

    /// Force the notification payload shape instead of guessing from the URL:
    /// slack, teams, discord or webhook.
    #[arg(long, requires = "notify", value_parser = parse_channel)]
    notify_channel: Option<Channel>,

    /// Only notify when the gate fails.
    #[arg(long, requires = "notify")]
    notify_on_fail_only: bool,
}

/// A parsed `--fail-on` value; `None` inside means `never`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FailOn(Option<Severity>);

fn parse_fail_on(s: &str) -> Result<FailOn, String> {
    report::parse_fail_on(s).map(FailOn)
}

fn parse_format(s: &str) -> Result<Format, String> {
    Format::parse(s).ok_or_else(|| format!("unknown format `{s}` (text, json, sarif, markdown)"))
}

fn parse_channel(s: &str) -> Result<Channel, String> {
    Channel::parse(s)
        .ok_or_else(|| format!("unknown channel `{s}` (slack, teams, discord, webhook)"))
}

impl OutputArgs {
    /// Whether the human-readable text goes to the terminal.
    pub(crate) fn wants_text(&self) -> bool {
        self.format == Format::Text
    }

    /// Write the report, send the notification and evaluate the gate.
    /// `default_fail_on` applies when `--fail-on` is not given. Returns
    /// whether the gate failed.
    pub(crate) async fn emit(
        &self,
        findings: &[Finding],
        meta: &ReportMeta,
        title: &str,
        link: Option<String>,
        default_fail_on: Option<Severity>,
    ) -> Result<bool, CliError> {
        let threshold = self.fail_on.map_or(default_fail_on, |f| f.0);
        let failed = report::gate_fails(findings, threshold);

        let rendered = match self.format {
            Format::Text => self
                .output
                .as_ref()
                .map(|_| report::render(findings, meta, Format::Markdown)),
            f => Some(report::render(findings, meta, f)),
        };
        if let Some(text) = rendered {
            match &self.output {
                Some(path) => std::fs::write(path, text).map_err(|e| {
                    CliError::new(format!("could not write {}: {e}", path.display()), None)
                })?,
                None => print!("{text}"),
            }
        }

        if let Some(url) = &self.notify
            && (failed || !self.notify_on_fail_only)
        {
            let digest = Digest {
                title: title.to_owned(),
                link,
                findings: findings.to_vec(),
                failed,
                report: report::to_json(findings, meta),
            };
            let client = reqwest_client()?;
            match fixloop_notify::send(&client, url, self.notify_channel, &digest).await {
                Ok(c) => eprintln!("Notification sent ({c:?})."),
                // A chat outage must not hide or change the gate result.
                Err(e) => eprintln!("warning: {e}"),
            }
        }
        Ok(failed)
    }
}

fn reqwest_client() -> Result<reqwest::Client, CliError> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent(concat!("fixloop/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| CliError::new(format!("could not create HTTP client: {e}"), None))
}
