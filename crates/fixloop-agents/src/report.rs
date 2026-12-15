//! Machine-readable and shareable reports of findings: JSON, SARIF 2.1.0
//! (GitHub code scanning, GitLab, Azure DevOps and most security
//! dashboards) and Markdown (PR comments, CI job summaries, chat).
//!
//! The same renderers serve model reviews and secret scans, so CI pipelines
//! get one format for every Fixloop gate.

use std::collections::BTreeMap;

use fixloop_core::domain::{Category, Finding, Severity};
use serde_json::{Value, json};

/// Report format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Human-readable terminal text (rendered by the caller).
    Text,
    /// Fixloop's own JSON.
    Json,
    /// SARIF 2.1.0.
    Sarif,
    /// GitHub-flavoured Markdown.
    Markdown,
}

impl Format {
    /// Parse `text`, `json`, `sarif` or `markdown` (also `md`).
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "text" => Some(Self::Text),
            "json" => Some(Self::Json),
            "sarif" => Some(Self::Sarif),
            "markdown" | "md" => Some(Self::Markdown),
            _ => None,
        }
    }
}

/// What produced the findings, shown in reports.
#[derive(Debug, Clone, Default)]
pub struct ReportMeta {
    /// e.g. `review` or `secret-scan`.
    pub kind: String,
    /// Model name, if a model was used.
    pub model: Option<String>,
    /// Total tokens, if a model was used.
    pub tokens: Option<u64>,
    /// Cost in US dollars, if known.
    pub cost_usd: Option<f64>,
    /// Number of files examined, if known.
    pub files_scanned: Option<usize>,
}

/// Count findings per severity, most severe first.
pub fn counts(findings: &[Finding]) -> BTreeMap<std::cmp::Reverse<Severity>, usize> {
    let mut m = BTreeMap::new();
    for f in findings {
        *m.entry(std::cmp::Reverse(f.severity)).or_insert(0) += 1;
    }
    m
}

/// Whether any finding is at or above `threshold`. `None` never fails.
pub fn gate_fails(findings: &[Finding], threshold: Option<Severity>) -> bool {
    threshold.is_some_and(|t| findings.iter().any(|f| f.severity >= t))
}

/// Parse a `--fail-on` value: a severity name or `never`.
pub fn parse_fail_on(s: &str) -> Result<Option<Severity>, String> {
    Ok(Some(match s.to_ascii_lowercase().as_str() {
        "never" | "none" => return Ok(None),
        "info" => Severity::Info,
        "low" => Severity::Low,
        "medium" => Severity::Medium,
        "high" => Severity::High,
        "critical" => Severity::Critical,
        other => {
            return Err(format!(
                "unknown severity `{other}` (expected info, low, medium, high, critical or never)"
            ));
        }
    }))
}

/// Render `findings` as `format`. [`Format::Text`] returns Markdown, since
/// terminal rendering belongs to the caller.
pub fn render(findings: &[Finding], meta: &ReportMeta, format: Format) -> String {
    match format {
        Format::Json => {
            serde_json::to_string_pretty(&to_json(findings, meta)).unwrap_or_default() + "\n"
        }
        Format::Sarif => {
            serde_json::to_string_pretty(&to_sarif(findings, meta)).unwrap_or_default() + "\n"
        }
        Format::Markdown | Format::Text => to_markdown(findings, meta),
    }
}

/// Fixloop's JSON report.
pub fn to_json(findings: &[Finding], meta: &ReportMeta) -> Value {
    let by_sev: serde_json::Map<String, Value> = counts(findings)
        .into_iter()
        .map(|(s, n)| (s.0.as_str().to_owned(), json!(n)))
        .collect();
    json!({
        "tool": "fixloop",
        "version": env!("CARGO_PKG_VERSION"),
        "kind": meta.kind,
        "model": meta.model,
        "tokens": meta.tokens,
        "cost_usd": meta.cost_usd,
        "files_scanned": meta.files_scanned,
        "summary": { "total": findings.len(), "by_severity": by_sev },
        "findings": findings,
    })
}

fn sarif_level(s: Severity) -> &'static str {
    match s {
        Severity::Critical | Severity::High => "error",
        Severity::Medium => "warning",
        Severity::Low | Severity::Info => "note",
    }
}

/// CVSS-like score GitHub code scanning uses to rank security alerts.
fn security_severity(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "9.5",
        Severity::High => "8.0",
        Severity::Medium => "5.5",
        Severity::Low => "3.0",
        Severity::Info => "0.0",
    }
}

fn rule_id(f: &Finding) -> String {
    format!("fixloop/{}/{}", f.category.as_str(), f.severity.as_str())
}

/// A SARIF 2.1.0 log with one run.
pub fn to_sarif(findings: &[Finding], meta: &ReportMeta) -> Value {
    let mut rules: BTreeMap<String, Value> = BTreeMap::new();
    for f in findings {
        rules.entry(rule_id(f)).or_insert_with(|| {
            let mut tags = vec![f.category.as_str()];
            if f.category == Category::Security {
                tags.push("security");
            }
            json!({
                "id": rule_id(f),
                "name": format!("{} ({})", f.category.as_str(), f.severity.as_str()),
                "shortDescription": { "text": format!("Fixloop {} finding, {} severity", f.category.as_str(), f.severity.as_str()) },
                "defaultConfiguration": { "level": sarif_level(f.severity) },
                "properties": {
                    "tags": tags,
                    "security-severity": security_severity(f.severity),
                },
            })
        });
    }
    let results: Vec<Value> = findings
        .iter()
        .map(|f| {
            let mut message = format!("{}\n\n{}", f.title, f.rationale);
            if let Some(fix) = &f.suggested_fix {
                message.push_str("\n\nFix: ");
                message.push_str(fix);
            }
            let mut region = json!({ "startLine": f.line.max(1) });
            if let Some(end) = f.end_line {
                region["endLine"] = json!(end.max(f.line.max(1)));
            }
            json!({
                "ruleId": rule_id(f),
                "level": sarif_level(f.severity),
                "message": { "text": message },
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": f.path },
                        "region": region,
                    }
                }],
                "partialFingerprints": { "fixloopFingerprint/v1": f.fingerprint },
                "properties": { "confidence": f.confidence },
            })
        })
        .collect();
    json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": { "driver": {
                "name": "Fixloop",
                "informationUri": "https://fixloop.run",
                "version": env!("CARGO_PKG_VERSION"),
                "rules": rules.into_values().collect::<Vec<_>>(),
            }},
            "automationDetails": { "id": format!("fixloop/{}/", meta.kind) },
            "results": results,
        }],
    })
}

fn md_escape(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

/// A Markdown summary: counts, then a table of findings.
pub fn to_markdown(findings: &[Finding], meta: &ReportMeta) -> String {
    let mut out = format!("### Fixloop {}\n\n", meta.kind);
    if findings.is_empty() {
        out.push_str("No problems found.\n");
    } else {
        let parts: Vec<String> = counts(findings)
            .into_iter()
            .map(|(s, n)| format!("**{n}** {}", s.0.as_str()))
            .collect();
        out.push_str(&format!(
            "{} finding(s): {}\n\n",
            findings.len(),
            parts.join(" · ")
        ));
        out.push_str("| Severity | Category | Location | Finding |\n|---|---|---|---|\n");
        for f in findings {
            out.push_str(&format!(
                "| {} | {} | `{}:{}` | {} |\n",
                f.severity.as_str(),
                f.category.as_str(),
                md_escape(&f.path),
                f.line,
                md_escape(&f.title)
            ));
        }
    }
    let mut foot = Vec::new();
    if let Some(n) = meta.files_scanned {
        foot.push(format!("{n} file(s) scanned"));
    }
    if let Some(m) = &meta.model {
        foot.push(format!("model {m}"));
    }
    if let Some(t) = meta.tokens {
        foot.push(format!("{t} tokens"));
    }
    if let Some(c) = meta.cost_usd.filter(|c| *c > 0.0) {
        foot.push(format!("${c:.4}"));
    }
    if !foot.is_empty() {
        out.push_str(&format!("\n<sub>{}</sub>\n", foot.join(" · ")));
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn finding(sev: Severity, cat: Category) -> Finding {
        Finding {
            title: "Title | with pipe".into(),
            severity: sev,
            category: cat,
            path: "src/a.rs".into(),
            line: 3,
            end_line: Some(5),
            rationale: "why".into(),
            suggested_fix: Some("do x".into()),
            suggestion: None,
            confidence: 0.9,
            fingerprint: "abc".into(),
        }
    }

    #[test]
    fn sarif_has_required_shape() {
        let f = vec![
            finding(Severity::Critical, Category::Security),
            finding(Severity::Low, Category::Style),
        ];
        let v = to_sarif(&f, &ReportMeta::default());
        assert_eq!(v["version"], "2.1.0");
        let run = &v["runs"][0];
        assert_eq!(run["results"].as_array().unwrap().len(), 2);
        assert_eq!(run["results"][0]["level"], "error");
        assert_eq!(run["results"][1]["level"], "note");
        assert_eq!(
            run["results"][0]["locations"][0]["physicalLocation"]["region"]["endLine"],
            5
        );
        let rules = run["tool"]["driver"]["rules"].as_array().unwrap();
        assert_eq!(rules.len(), 2);
        assert!(
            rules
                .iter()
                .any(|r| r["properties"]["security-severity"] == "9.5")
        );
    }

    #[test]
    fn json_summary_counts() {
        let f = vec![
            finding(Severity::High, Category::Bug),
            finding(Severity::High, Category::Bug),
        ];
        let v = to_json(&f, &ReportMeta::default());
        assert_eq!(v["summary"]["total"], 2);
        assert_eq!(v["summary"]["by_severity"]["high"], 2);
    }

    #[test]
    fn markdown_escapes_pipes() {
        let md = to_markdown(
            &[finding(Severity::Medium, Category::Bug)],
            &ReportMeta::default(),
        );
        assert!(md.contains("Title \\| with pipe"));
        assert!(md.contains("`src/a.rs:3`"));
    }

    #[test]
    fn gate() {
        let f = vec![finding(Severity::Medium, Category::Bug)];
        assert!(gate_fails(&f, Some(Severity::Medium)));
        assert!(!gate_fails(&f, Some(Severity::High)));
        assert!(!gate_fails(&f, None));
        assert_eq!(parse_fail_on("never").unwrap(), None);
        assert_eq!(parse_fail_on("HIGH").unwrap(), Some(Severity::High));
        assert!(parse_fail_on("bad").is_err());
    }
}
