//! The report: JSON for a machine, HTML for a phone.
//!
//! A selftest is run standing at the machine with a phone in one hand, so the HTML is the one
//! an operator actually reads. Both formats are generated from the same data, and both are
//! single documents: no stylesheet to fetch, no script, nothing that needs the network that
//! the report may be telling them is broken.

use serde::{Deserialize, Serialize};

use crate::checks::{Check, Status};

/// The format to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    Json,
    Html,
}

/// One run, with the context that makes the numbers useful later.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub version: u32,
    /// When the run happened, UNIX seconds.
    pub at: u64,
    /// The machine, so two reports can be told apart.
    pub machine: String,
    pub checks: Vec<Check>,
}

impl Report {
    pub fn new(machine: impl Into<String>, checks: Vec<Check>) -> Self {
        Self {
            version: crate::REPORT_VERSION,
            at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            machine: machine.into(),
            checks,
        }
    }

    /// Whether anything failed. A skipped check is not a failure: a machine without a
    /// controller must still pass.
    pub fn passed(&self) -> bool {
        !self.checks.iter().any(|c| c.status.blocks())
    }

    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let mut pass = 0;
        let mut fail = 0;
        let mut warn = 0;
        let mut skipped = 0;
        for check in &self.checks {
            match check.status {
                Status::Pass => pass += 1,
                Status::Fail => fail += 1,
                Status::Warn => warn += 1,
                Status::Skipped => skipped += 1,
            }
        }
        (pass, fail, warn, skipped)
    }

    /// Render in the chosen format.
    pub fn render(&self, format: ReportFormat) -> String {
        match format {
            ReportFormat::Json => {
                serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
            }
            ReportFormat::Html => self.html(),
        }
    }

    /// A single, self-contained page.
    fn html(&self) -> String {
        let (pass, fail, warn, skipped) = self.counts();
        let verdict = if self.passed() { "PASS" } else { "FAIL" };
        let verdict_class = if self.passed() { "ok" } else { "bad" };

        let mut rows = String::new();
        for check in &self.checks {
            rows.push_str(&format!(
                "<tr class=\"{cls}\"><td class=\"kind\">{kind}</td><td>{name}</td>\
                 <td class=\"status\">{status}</td><td class=\"detail\">{detail}</td>\
                 <td class=\"advice\">{advice}</td><td class=\"took\">{took} ms</td></tr>",
                cls = check.status.as_str(),
                kind = escape(check.kind.as_str()),
                name = escape(&check.name),
                status = check.status.as_str().to_uppercase(),
                detail = escape(&check.detail),
                advice = escape(&check.advice),
                took = check.took_ms,
            ));
        }

        format!(
            "<!doctype html><html lang=\"vi\"><head><meta charset=\"utf-8\">\
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
<title>HS Control — selftest</title><style>{style}</style></head><body>\
<header><strong>HS Control — selftest</strong><span class=\"verdict {verdict_class}\">{verdict}</span></header>\
<p class=\"meta\">{machine} · {at} · {pass} pass · {fail} fail · {warn} warn · {skipped} skipped</p>\
<table><thead><tr><th>Kind</th><th>Check</th><th>Result</th><th>Detail</th><th>Advice</th><th>Took</th></tr></thead>\
<tbody>{rows}</tbody></table>\
<footer>Report v{version}. UDP has no delivery receipt: an OSC check proves the packet left, not that it arrived.</footer>\
</body></html>",
            style = STYLE,
            verdict_class = verdict_class,
            verdict = verdict,
            machine = escape(&self.machine),
            at = self.at,
            pass = pass,
            fail = fail,
            warn = warn,
            skipped = skipped,
            rows = rows,
            version = self.version,
        )
    }
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

/// The page's stylesheet. Inline so the report works on a machine with no network, which is
/// often exactly the machine running the selftest.
const STYLE: &str = "\
:root{color-scheme:dark}body{margin:0;padding:16px;background:#0b0d13;color:#eef2f8;\
font:14px ui-sans-serif,system-ui,-apple-system,sans-serif}\
header{display:flex;justify-content:space-between;align-items:center;gap:12px;margin-bottom:6px}\
.verdict{padding:4px 10px;border-radius:999px;font-weight:700;font-size:12px;letter-spacing:.08em}\
.verdict.ok{background:rgba(74,222,128,.15);color:#4ade80}\
.verdict.bad{background:rgba(248,113,113,.15);color:#f87171}\
.meta{margin:0 0 14px;color:#949cb0;font-size:12px;font-family:ui-monospace,Menlo,monospace}\
table{width:100%;border-collapse:collapse;font-size:13px}\
th,td{text-align:left;padding:8px 10px;border-bottom:1px solid #232b3b;vertical-align:top}\
th{color:#949cb0;font-size:11px;letter-spacing:.08em;text-transform:uppercase;font-weight:600}\
td.kind{color:#6fa8ff;font-family:ui-monospace,Menlo,monospace;font-size:11px}\
td.status{font-weight:700;font-size:11px;letter-spacing:.06em}\
tr.pass td.status{color:#4ade80}tr.fail td.status{color:#f87171}\
tr.warn td.status{color:#facc15}tr.skipped td.status{color:#949cb0}\
tr.fail{background:rgba(248,113,113,.06)}\
td.detail{font-family:ui-monospace,Menlo,monospace;font-size:11px;color:#c9d2e3}\
td.advice{font-size:12px;color:#facc15}td.took{font-family:ui-monospace,Menlo,monospace;font-size:11px;color:#949cb0}\
footer{margin-top:14px;color:#949cb0;font-size:11px}\
@media (max-width:720px){td.advice,th:nth-child(5){display:none}}";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checks::{CheckKind, Status};

    fn check(status: Status) -> Check {
        Check {
            kind: CheckKind::Audio,
            name: "audio out".into(),
            status,
            detail: "a device".into(),
            took_ms: 3,
            advice: String::new(),
        }
    }

    #[test]
    fn a_report_passes_when_nothing_failed() {
        let report = Report::new("mac", vec![check(Status::Pass), check(Status::Skipped)]);
        assert!(report.passed());
        assert_eq!(report.counts(), (1, 0, 0, 1));
    }

    #[test]
    fn one_failure_fails_the_report() {
        let report = Report::new("mac", vec![check(Status::Pass), check(Status::Fail)]);
        assert!(!report.passed());
    }

    #[test]
    fn json_round_trips() {
        let report = Report::new("mac", vec![check(Status::Pass)]);
        let text = report.render(ReportFormat::Json);
        let back: Report = serde_json::from_str(&text).unwrap();
        assert_eq!(back.checks.len(), 1);
        assert_eq!(back.machine, "mac");
    }

    #[test]
    fn the_html_is_one_self_contained_document() {
        let report = Report::new("mac", vec![check(Status::Pass)]);
        let html = report.render(ReportFormat::Html);
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("PASS"));
        assert!(!html.contains("<link"), "no external stylesheet");
        assert!(!html.contains("<script"), "no script");
        assert!(!html.contains("http://"));
    }

    #[test]
    fn html_escapes_hostile_text() {
        let mut check = check(Status::Fail);
        check.detail = "<script>alert(1)</script>".into();
        let html = Report::new("mac", vec![check]).render(ReportFormat::Html);
        assert!(!html.contains("<script>alert"));
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn a_failed_report_says_fail() {
        let html = Report::new("mac", vec![check(Status::Fail)]).render(ReportFormat::Html);
        assert!(html.contains(">FAIL<"));
    }
}
