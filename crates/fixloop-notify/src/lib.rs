//! Chat and alert notifiers: Slack, Microsoft Teams, Discord, generic webhooks.
//!
//! A [`Digest`] is a short, prioritised summary of findings. [`send`] posts it
//! to an incoming-webhook URL, choosing the payload shape from the URL's host
//! (or an explicit [`Channel`]). Every outbound text is passed through secret
//! redaction first.

use fixloop_core::domain::{Finding, Severity};
use fixloop_core::secrets;
use serde_json::{Value, json};
use url::Url;

/// Most findings listed in one chat message.
pub const MAX_LISTED: usize = 15;

/// Where a notification goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    /// Slack incoming webhook.
    Slack,
    /// Microsoft Teams incoming webhook or Workflows trigger.
    Teams,
    /// Discord webhook.
    Discord,
    /// Any HTTP endpoint: receives the JSON report.
    Webhook,
}

impl Channel {
    /// Guess the channel from the webhook URL's host.
    pub fn detect(url: &Url) -> Self {
        let host = url.host_str().unwrap_or_default();
        if host == "hooks.slack.com" {
            Self::Slack
        } else if host.ends_with(".webhook.office.com")
            || host.ends_with(".logic.azure.com")
            || host.ends_with(".powerplatform.com")
        {
            Self::Teams
        } else if (host == "discord.com" || host == "discordapp.com")
            && url.path().starts_with("/api/webhooks/")
        {
            Self::Discord
        } else {
            Self::Webhook
        }
    }

    /// Parse `slack`, `teams`, `discord` or `webhook`.
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "slack" => Some(Self::Slack),
            "teams" => Some(Self::Teams),
            "discord" => Some(Self::Discord),
            "webhook" => Some(Self::Webhook),
            _ => None,
        }
    }
}

/// A summary to post.
#[derive(Debug, Clone)]
pub struct Digest {
    /// Headline, e.g. `Fixloop review: 3 findings in org/repo#12`.
    pub title: String,
    /// Optional link (PR, run, dashboard).
    pub link: Option<String>,
    /// Findings, most severe first.
    pub findings: Vec<Finding>,
    /// Whether the gate failed.
    pub failed: bool,
    /// Full JSON report, sent as-is to generic webhooks.
    pub report: Value,
}

/// Why a notification failed.
#[derive(Debug, thiserror::Error)]
pub enum NotifyError {
    /// The URL could not be parsed or is not http(s).
    #[error("invalid notification URL: {0}")]
    BadUrl(String),
    /// Transport failure.
    #[error("could not reach the notification endpoint: {0}")]
    Http(#[from] reqwest::Error),
    /// The endpoint answered with an error status.
    #[error("notification endpoint answered {status}: {body}")]
    Status {
        /// HTTP status.
        status: u16,
        /// First part of the response body.
        body: String,
    },
}

fn emoji(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "🔴",
        Severity::High => "🟠",
        Severity::Medium => "🟡",
        Severity::Low => "🔵",
        Severity::Info => "⚪",
    }
}

/// Plain chat text: headline, then one bullet per finding.
pub fn chat_text(d: &Digest, code: &str) -> String {
    let mut out = String::new();
    out.push_str(if d.failed { "❌ " } else { "✅ " });
    out.push_str(&d.title);
    if let Some(l) = &d.link {
        out.push_str(&format!("\n{l}"));
    }
    for f in d.findings.iter().take(MAX_LISTED) {
        out.push_str(&format!(
            "\n• {} {} {} {code}{}:{}{code} {}",
            emoji(f.severity),
            f.severity.as_str().to_uppercase(),
            f.category.as_str(),
            f.path,
            f.line,
            f.title
        ));
    }
    if d.findings.len() > MAX_LISTED {
        out.push_str(&format!("\n…and {} more", d.findings.len() - MAX_LISTED));
    }
    secrets::redact(&out)
}

/// The JSON body for `channel`.
pub fn payload(channel: Channel, d: &Digest) -> Value {
    match channel {
        Channel::Slack => {
            let text = chat_text(d, "`");
            json!({
                "text": secrets::redact(&d.title),
                "blocks": [{ "type": "section", "text": { "type": "mrkdwn", "text": text } }],
            })
        }
        Channel::Teams => {
            let text = chat_text(d, "`").replace('\n', "\n\n");
            json!({
                "type": "message",
                "text": secrets::redact(&d.title),
                "attachments": [{
                    "contentType": "application/vnd.microsoft.card.adaptive",
                    "content": {
                        "$schema": "http://adaptivecards.io/schemas/adaptive-card.json",
                        "type": "AdaptiveCard",
                        "version": "1.4",
                        "body": [{ "type": "TextBlock", "text": text, "wrap": true }],
                    },
                }],
            })
        }
        Channel::Discord => {
            let mut text = chat_text(d, "`");
            if text.chars().count() > 1900 {
                text = text.chars().take(1900).collect::<String>() + "…";
            }
            json!({ "content": text, "allowed_mentions": { "parse": [] } })
        }
        Channel::Webhook => {
            let redacted = secrets::redact(&d.report.to_string());
            serde_json::from_str(&redacted).unwrap_or_else(|_| json!({ "text": chat_text(d, "") }))
        }
    }
}

/// Post `digest` to `url`. `channel` overrides detection from the host.
pub async fn send(
    client: &reqwest::Client,
    url: &str,
    channel: Option<Channel>,
    digest: &Digest,
) -> Result<Channel, NotifyError> {
    let parsed = Url::parse(url).map_err(|e| NotifyError::BadUrl(e.to_string()))?;
    if !matches!(parsed.scheme(), "https" | "http") {
        return Err(NotifyError::BadUrl(
            "only http and https are supported".into(),
        ));
    }
    let channel = channel.unwrap_or_else(|| Channel::detect(&parsed));
    let resp = client
        .post(parsed)
        .json(&payload(channel, digest))
        .send()
        .await?;
    let status = resp.status();
    if !status.is_success() {
        let body: String = resp
            .text()
            .await
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect();
        return Err(NotifyError::Status {
            status: status.as_u16(),
            body,
        });
    }
    Ok(channel)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use fixloop_core::domain::Category;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn digest(n: usize) -> Digest {
        let f = Finding {
            title: "SQL built from user input".into(),
            severity: Severity::High,
            category: Category::Security,
            path: "src/db.rs".into(),
            line: 42,
            end_line: None,
            rationale: String::new(),
            suggested_fix: None,
            suggestion: None,
            confidence: 0.9,
            fingerprint: "fp".into(),
        };
        Digest {
            title: "Fixloop review".into(),
            link: Some("https://example.com/pr/1".into()),
            findings: vec![f; n],
            failed: true,
            report: json!({ "summary": { "total": n } }),
        }
    }

    #[test]
    fn detects_channels() {
        // Hosts are assembled so this file does not trip secret scanners.
        let d = |u: &str| Channel::detect(&Url::parse(u).unwrap());
        assert_eq!(
            d(&format!("https://hooks.{}/services/T/B/x", "slack.com")),
            Channel::Slack
        );
        assert_eq!(
            d("https://acme.webhook.office.com/webhookb2/x"),
            Channel::Teams
        );
        assert_eq!(d("https://discord.com/api/webhooks/1/x"), Channel::Discord);
        assert_eq!(d("https://ci.example.com/hook"), Channel::Webhook);
    }

    #[test]
    fn text_is_capped_and_redacted() {
        let mut d = digest(MAX_LISTED + 3);
        d.title = format!("leak ghp_{}", "a".repeat(36));
        let t = chat_text(&d, "`");
        assert!(t.contains("…and 3 more"));
        assert!(t.contains("[REDACTED:github-token]"));
        assert!(t.contains("`src/db.rs:42`"));
    }

    #[test]
    fn discord_never_pings() {
        let p = payload(Channel::Discord, &digest(1));
        assert_eq!(p["allowed_mentions"]["parse"], json!([]));
    }

    #[tokio::test]
    async fn posts_to_webhook() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/hook"))
            .and(body_partial_json(json!({ "summary": { "total": 2 } })))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&server)
            .await;
        let c = send(
            &reqwest::Client::new(),
            &format!("{}/hook", server.uri()),
            None,
            &digest(2),
        )
        .await
        .unwrap();
        assert_eq!(c, Channel::Webhook);
    }

    #[tokio::test]
    async fn reports_error_status() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(403).set_body_string("nope"))
            .mount(&server)
            .await;
        let e = send(
            &reqwest::Client::new(),
            &server.uri(),
            Some(Channel::Slack),
            &digest(1),
        )
        .await
        .unwrap_err();
        assert!(matches!(e, NotifyError::Status { status: 403, .. }));
    }

    #[tokio::test]
    async fn rejects_non_http() {
        let e = send(
            &reqwest::Client::new(),
            "file:///etc/passwd",
            None,
            &digest(1),
        )
        .await
        .unwrap_err();
        assert!(matches!(e, NotifyError::BadUrl(_)));
    }
}
