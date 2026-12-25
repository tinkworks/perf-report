//! The report a test writes: one run's numbers and the machine they were taken on.
//!
//! The format is documented in `docs/report.md` and `docs/report.schema.json`.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize};

/// The only version of the format that exists.
pub(crate) const VERSION: u64 = 1;
/// A report larger than this is not one a test wrote.
pub(crate) const MAX_BYTES: u64 = 1 << 20;
pub(crate) const MAX_METRICS: usize = 256;
pub(crate) const MAX_NAME: usize = 200;
const MAX_UNIT: usize = 32;
/// Units of time: a value in one of them can't be negative.
const TIME_UNITS: [&str; 4] = ["ns", "us", "ms", "s"];

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Better {
    Lower,
    Higher,
}

impl Better {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Lower => "lower",
            Self::Higher => "higher",
        }
    }
}

/// What makes two machines the same kind: runs on different kinds are not compared.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Machine {
    pub(crate) os: String,
    pub(crate) arch: String,
    pub(crate) cpu: String,
    pub(crate) cpus: u32,
    pub(crate) memory_gib: u32,
    /// Free text, such as a runner's name. Not part of the kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
}

impl Machine {
    /// The fields that make a kind, as written in the report.
    pub(crate) const KIND_FIELDS: &'static str = "os, arch, cpu, cpus, memory_gib";

    /// The fields in which the two differ, each with both values.
    pub(crate) fn differences(&self, other: &Self) -> Vec<String> {
        let mut out = Vec::new();
        let mut field = |name: &str, a: String, b: String| {
            if a != b {
                out.push(format!("{name} ({a} vs {b})"));
            }
        };
        field("os", self.os.clone(), other.os.clone());
        field("arch", self.arch.clone(), other.arch.clone());
        field("cpu", self.cpu.clone(), other.cpu.clone());
        field("cpus", self.cpus.to_string(), other.cpus.to_string());
        field("memory_gib", self.memory_gib.to_string(), other.memory_gib.to_string());
        out
    }

    pub(crate) fn describe(&self) -> String {
        format!("{} {} {}, {} cpus, {} GiB", self.os, self.arch, self.cpu, self.cpus, self.memory_gib)
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Metric {
    pub(crate) name: String,
    pub(crate) value: f64,
    pub(crate) unit: String,
    pub(crate) better: Better,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Report {
    pub(crate) version: u64,
    /// `None` only for another tool's file, which doesn't name it: a report without one is refused.
    #[serde(deserialize_with = "named")]
    pub(crate) machine: Option<Machine>,
    pub(crate) metrics: Vec<Metric>,
}

fn named<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Machine>, D::Error> {
    Machine::deserialize(from).map(Some)
}

#[derive(Deserialize)]
struct VersionOnly {
    version: serde_json::Value,
}

impl Report {
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        check_size(bytes, "a report")?;
        let VersionOnly { version } = serde_json::from_slice(bytes).map_err(|e| format!("not a report: {}", plain(&e.to_string())))?;
        if version.as_u64() != Some(VERSION) {
            return Err(format!("version {version} is unknown, only {VERSION} is read"));
        }
        let mut report: Self = serde_json::from_slice(bytes).map_err(|e| format!("not a report: {}", plain(&e.to_string())))?;
        report.check()?;
        Ok(report)
    }

    pub(crate) fn check(&mut self) -> Result<(), String> {
        if let Some(m) = &self.machine {
            for (field, text) in [("os", &m.os), ("arch", &m.arch), ("cpu", &m.cpu)] {
                check_text(&format!("machine.{field}"), text, MAX_NAME)?;
            }
            if m.cpus == 0 {
                return Err("machine.cpus is 0".into());
            }
        }
        if self.metrics.is_empty() {
            return Err("no metrics: a report with nothing in it says nothing".into());
        }
        if self.metrics.len() > MAX_METRICS {
            return Err(format!("{} metrics, at most {MAX_METRICS}", self.metrics.len()));
        }
        for (i, metric) in self.metrics.iter().enumerate() {
            check_text(&format!("metrics[{i}].name"), &metric.name, MAX_NAME)?;
            check_text(&format!("metrics[{i}].unit"), &metric.unit, MAX_UNIT)?;
            let name = &metric.name;
            if !metric.value.is_finite() {
                return Err(format!("metric {name:?}: the value is not a finite number"));
            }
            if metric.value < 0.0 && TIME_UNITS.contains(&metric.unit.as_str()) {
                return Err(format!("metric {name:?}: a time of {} {} is negative", metric.value, metric.unit));
            }
            if self.metrics[..i].iter().any(|earlier| earlier.name == *name) {
                return Err(format!("metric {name:?} appears twice"));
            }
        }
        for metric in &mut self.metrics {
            // -0 and 0 are one value.
            metric.value += 0.0;
        }
        Ok(())
    }
}

/// The bytes of the file at `path`, at most one more than [`MAX_BYTES`], for [`check_size`] to refuse.
pub(crate) fn read_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("{}: can't open: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).map_err(|e| format!("{}: can't read: {e}", path.display()))?;
    Ok(bytes)
}

pub(crate) fn check_size(bytes: &[u8], what: &str) -> Result<(), String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("larger than the limit of 1 MiB ({MAX_BYTES} bytes), so not {what}"));
    }
    Ok(())
}

/// `text` with control characters written out, for a message that has a name from the file in it: an
/// unknown field's name is whatever the file says, and must not move the cursor or recolour the
/// terminal.
pub(crate) fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { c.escape_default().to_string() } else { c.to_string() }).collect()
}

pub(crate) fn check_text(what: &str, text: &str, max: usize) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err(format!("{what} is empty"));
    }
    if text.chars().count() > max {
        return Err(format!("{what} is longer than {max} characters"));
    }
    if text.chars().any(char::is_control) {
        return Err(format!("{what} has a control character"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MACHINE: &str = r#"{"os":"linux","arch":"x86_64","cpu":"Test CPU","cpus":4,"memory_gib":16}"#;

    fn report(metrics: &str) -> String {
        format!(r#"{{"version":1,"machine":{MACHINE},"metrics":{metrics}}}"#)
    }

    fn metric(value: &str, unit: &str) -> String {
        format!(r#"[{{"name":"parse","value":{value},"unit":"{unit}","better":"lower"}}]"#)
    }

    fn err(text: &str) -> String {
        Report::parse(text.as_bytes()).expect_err("should be refused")
    }

    #[test]
    fn reads_the_documented_example() {
        let report = Report::parse(include_bytes!("../docs/example-report.json")).expect("example");
        assert_eq!(report.metrics.len(), 2);
        assert_eq!(report.machine.expect("machine").cpus, 8);
    }

    #[test]
    fn reads_a_report() {
        let r = Report::parse(report(&metric("12.5", "ms")).as_bytes()).expect("report");
        assert_eq!(r.metrics[0].value.to_bits(), 12.5_f64.to_bits());
        assert_eq!(r.metrics[0].better, Better::Lower);
    }

    #[test]
    fn negative_zero_is_zero() {
        let r = Report::parse(report(&metric("-0.0", "ms")).as_bytes()).expect("report");
        assert_eq!(r.metrics[0].value.to_bits(), 0.0_f64.to_bits());
    }

    #[test]
    fn refuses_what_is_not_json() {
        assert!(err("").contains("not a report"));
        assert!(err("{").contains("not a report"));
    }

    #[test]
    fn refuses_not_a_number() {
        assert!(err(&report(&metric("NaN", "ms"))).contains("not a report"));
        assert!(err(&report(&metric("\"NaN\"", "ms"))).contains("not a report"));
        assert!(err(&report(&metric("1e999", "ms"))).contains("not a report"));
    }

    #[test]
    fn refuses_a_negative_time() {
        for unit in TIME_UNITS {
            assert!(err(&report(&metric("-1", unit))).contains("negative"), "{unit}");
        }
        // A count of something else may be negative: a change in allocations, say.
        Report::parse(report(&metric("-1", "allocations")).as_bytes()).expect("not a time");
    }

    #[test]
    fn refuses_an_unknown_version() {
        for version in ["2", "0", "\"1\"", "1.5", "null"] {
            let text = report(&metric("1", "ms")).replace(r#""version":1"#, &format!(r#""version":{version}"#));
            assert!(err(&text).contains("unknown"), "{version}");
        }
        assert!(err(r#"{"machine":{}}"#).contains("not a report"));
    }

    #[test]
    fn refuses_missing_and_extra_fields() {
        assert!(err(&report(&metric("1", "ms")).replace(r#""cpus":4,"#, "")).contains("cpus"));
        assert!(err(&report(&metric("1", "ms")).replace(r#""cpus":4"#, r#""cpus":4,"gpu":1"#)).contains("gpu"));
        assert!(err(&report(&metric("1", "ms")).replace(&format!(r#""machine":{MACHINE},"#), "")).contains("missing field `machine`"));
        assert!(err(&report(&metric("1", "ms")).replace(MACHINE, "null")).contains("not a report"));
        assert!(err(&report(&metric("1", "ms")).replace(r#""better":"lower""#, r#""better":"sideways""#)).contains("sideways"));
    }

    #[test]
    fn writes_out_an_unknown_field_before_printing_it() {
        let text = report(&metric("1", "ms")).replace(r#""cpus":4"#, r#""cpus":4,"a\u001b[31mb\nc":1"#);
        let message = err(&text);
        assert!(message.contains("unknown field"), "{message}");
        assert!(!message.chars().any(char::is_control), "{message:?}");
        assert!(message.contains("\\u{1b}[31mb\\nc"), "{message}");
    }

    #[test]
    fn refuses_an_empty_or_repeated_metric() {
        assert!(err(&report("[]")).contains("no metrics"));
        let twice = r#"[{"name":"a","value":1,"unit":"ms","better":"lower"},{"name":"a","value":2,"unit":"ms","better":"lower"}]"#;
        assert!(err(&report(twice)).contains("twice"));
    }

    #[test]
    fn refuses_odd_text_and_zero_cpus() {
        assert!(err(&report(&metric("1", "")).replace("parse", " ")).contains("empty"));
        assert!(err(&report(&metric("1", "ms")).replace("parse", "a\\nb")).contains("control"));
        assert!(err(&report(&metric("1", "ms")).replace("Test CPU", &"x".repeat(201))).contains("longer"));
        assert!(err(&report(&metric("1", "ms")).replace(r#""cpus":4"#, r#""cpus":0"#)).contains("cpus is 0"));
    }

    #[test]
    fn refuses_too_many_metrics_and_too_large_a_file() {
        let many: Vec<String> = (0..=MAX_METRICS).map(|i| format!(r#"{{"name":"m{i}","value":1,"unit":"ms","better":"lower"}}"#)).collect();
        assert!(err(&report(&format!("[{}]", many.join(",")))).contains("at most"));
        let big = vec![b' '; usize::try_from(MAX_BYTES).expect("fits") + 1];
        assert!(Report::parse(&big).expect_err("too large").contains("larger"));
    }

    #[test]
    fn machines_differ_in_the_fields_of_a_kind_only() {
        let a = Report::parse(report(&metric("1", "ms")).as_bytes()).expect("report").machine.expect("machine");
        let mut b = a.clone();
        b.label = Some("runner 7".into());
        assert_eq!(a.differences(&b), Vec::<String>::new());
        b.cpus = 8;
        b.cpu = "Other".into();
        assert_eq!(a.differences(&b), ["cpu (Test CPU vs Other)", "cpus (4 vs 8)"]);
    }

    #[test]
    fn the_schema_agrees_with_the_code() {
        let schema: serde_json::Value = serde_json::from_str(include_str!("../docs/report.schema.json")).expect("schema is JSON");
        assert_eq!(schema["properties"]["version"]["const"], VERSION);
        assert_eq!(schema["properties"]["metrics"]["maxItems"], MAX_METRICS);
        assert_eq!(schema["properties"]["metrics"]["items"]["properties"]["better"]["enum"], serde_json::json!(["lower", "higher"]));
        let kind: Vec<&str> = Machine::KIND_FIELDS.split(", ").collect();
        let required = schema["properties"]["machine"]["required"].as_array().expect("required");
        for field in kind {
            assert!(required.iter().any(|r| r == field), "{field}");
        }
    }
}
