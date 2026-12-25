//! Finds the times a benchmark prints, without knowing the benchmark: every number with a unit of time, named by
//! the text before it. Two printers whose lines need more than that are known by their form: Criterion's
//! `time: [low middle high]` and libtest's `bench: 1,234 ns/iter (+/- 56)`.

use std::collections::{BTreeMap, BTreeSet};

use crate::child::Stop;

/// The units read, what the report calls them, and the power of ten of a second.
const UNITS: &[(&str, &str, i32)] = &[
    ("ps", "ps", -12),
    ("ns", "ns", -9),
    ("us", "us", -6),
    // The micro sign and the Greek letter.
    ("\u{b5}s", "us", -6),
    ("\u{3bc}s", "us", -6),
    ("ms", "ms", -3),
    ("nanoseconds", "ns", -9),
    ("microseconds", "us", -6),
    ("milliseconds", "ms", -3),
    ("seconds", "s", 0),
    ("second", "s", 0),
    ("secs", "s", 0),
    ("sec", "s", 0),
    ("s", "s", 0),
];

/// A time as it was printed. The digits are kept, so that another unit only moves the decimal point.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Time {
    pub(crate) name: String,
    digits: String,
    unit: &'static str,
    power: i32,
}

/// The unit of each name, from the first time it was seen: a benchmark prints 999 µs in one run and 1.01 ms in
/// the next, and one metric has one unit.
#[derive(Default)]
pub(crate) struct Units(BTreeMap<String, (&'static str, i32)>);

impl Units {
    /// The time in its name's unit, and that unit.
    pub(crate) fn convert(&mut self, time: &Time) -> (f64, &'static str) {
        // The report has no picoseconds.
        let own = if time.unit == "ps" { ("ns", -9) } else { (time.unit, time.power) };
        let (unit, power) = *self.0.entry(time.name.clone()).or_insert(own);
        let value = format!("{}e{}", time.digits, time.power - power).parse().expect("digits and a power of ten");
        (value, unit)
    }
}

/// Longer units, which aren't read.
const LONGER: [&str; 6] = ["minutes", "minute", "mins", "hours", "hour", "h"];
/// Units of minutes that are also other words, as in `fib 20 min 3 ms`: a unit only with seconds after them.
const MINUTES: [&str; 2] = ["min", "m"];
const SECONDS: [&str; 5] = ["seconds", "second", "secs", "sec", "s"];

/// How many bytes after a number belong to a time of more than one part, or of minutes or hours: `1m 10s`, `2 min 3 s`,
/// `1:02.5 s`, `2 hours`. One part of it can't stand for the whole.
fn longer_time(after: &str) -> Option<usize> {
    let is_number = |c: char| c.is_ascii_digit() || c == '.';
    let unit_of = |text: &str, units: &[&str]| {
        let ends = |rest: &str| !rest.starts_with(|c: char| c.is_alphabetic() || c == '_');
        units.iter().find(|unit| text.strip_prefix(**unit).is_some_and(ends)).map(|unit| unit.len())
    };
    if after.strip_prefix(':').is_some_and(|rest| rest.starts_with(is_number)) {
        let unit = after.trim_start_matches(|c| is_number(c) || c == ':').trim_start();
        return unit_of(unit, &SECONDS).map(|length| after.len() - unit.len() + length);
    }
    let first = after.trim_start();
    let word = unit_of(first, &LONGER);
    let mut rest = &first[word.or_else(|| unit_of(first, &MINUTES))?..];
    let mut is_time = word.is_some();
    loop {
        let number = rest.trim_start_matches([' ', ',']);
        let unit = number.trim_start_matches(is_number).trim_start();
        let units = [&LONGER[..], &MINUTES, &SECONDS].concat();
        match unit_of(unit, &units) {
            Some(length) if number.starts_with(is_number) => rest = &unit[length..],
            _ => return is_time.then_some(after.len() - rest.len()),
        }
        is_time = true;
    }
}

/// A time found in a line, and the bytes it takes.
struct Found {
    start: usize,
    end: usize,
    digits: String,
    unit: &'static str,
    power: i32,
}

/// `digits` without its commas, which must each have three digits after them: `1,5` is one and a half in some
/// places, and not 15.
fn without_commas(digits: &str) -> Option<String> {
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, "0"));
    let mut groups = whole.split(',');
    let first = groups.next().unwrap_or_default();
    let grouped = !whole.contains(',') || ((1..=3).contains(&first.len()) && groups.all(|group| group.len() == 3));
    let plain = digits.replace(',', "");
    (grouped && !fraction.contains(',') && plain.parse::<f64>().is_ok()).then_some(plain)
}

/// `line` without the escape sequences that color it or clear a progress bar.
fn without_colors(line: &str) -> String {
    let mut parts = line.split("\u{1b}[");
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        out.push_str(
            part.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';')
                .strip_prefix(|c: char| c.is_ascii_alphabetic())
                .unwrap_or(part),
        );
    }
    out
}

/// The times in `line`, and what looks like a time and can't be read. A time is digits, with commas
/// and a fraction or not, then a unit of time. Not a part of a longer word or number, not a rate such as `3 s/MB` (but `ns/iter` and `ns/op` are times), and not a spread (`± 3 ms`).
fn times_in(line: &str) -> (Vec<Found>, Vec<String>) {
    let (mut found, mut unread) = (Vec::new(), Vec::new());
    let mut at = 0;
    while let Some(start) = line[at..].find(|c: char| c.is_ascii_digit()).map(|i| at + i) {
        let number = line[start..].find(|c: char| !c.is_ascii_digit() && c != '.' && c != ',').map_or(line.len(), |i| start + i);
        at = number;
        let before = line[..start].trim_end_matches(' ');
        let glued = line[..start].ends_with(|c: char| c.is_alphanumeric() || "_-.+".contains(c));
        let rest = line[number..].trim_start();
        if !glued && let Some(length) = longer_time(&line[number..]) {
            at = number + length;
            unread.push(line[start..at].to_string());
            continue;
        }
        let Some(&(text, unit, power)) = UNITS.iter().find(|(text, ..)| {
            rest.strip_prefix(text).is_some_and(|after| {
                !after.starts_with(|c: char| c.is_alphanumeric() || c == '_')
                    && (!after.starts_with('/') || after.starts_with("/iter") || after.starts_with("/op"))
            })
        }) else {
            continue;
        };
        let end = line.len() - rest.len() + text.len();
        at = end;
        if glued || before.ends_with('±') || before.ends_with("+/-") {
            continue;
        }
        let Some(digits) = without_commas(&line[start..number]) else {
            // `1.2.3 ms` is no number at all.
            if line[start..number].contains(',') {
                unread.push(line[start..end].to_string());
            }
            continue;
        };
        found.push(Found { start, end, digits, unit, power });
    }
    (found, unread)
}

/// `text` as a name: without what is in parentheses, runs of spaces, and the punctuation around it.
fn name(text: &str) -> String {
    let mut depth = 0_usize;
    let kept: String = text
        .chars()
        .filter(|&c| {
            depth += usize::from(c == '(');
            let keep = depth == 0;
            depth = depth.saturating_sub(usize::from(c == ')'));
            keep
        })
        .collect();
    let punctuation = |c: char| c.is_whitespace() || ":;,=|[]()~-".contains(c);
    kept.split_whitespace().collect::<Vec<_>>().join(" ").trim_matches(punctuation).to_string()
}

/// Every time `output` prints, each under a name of its own: a name seen before gets ` #2`, ` #3`. With them, what
/// looks like a time and isn't read. An error if `stop` says so before the end.
pub(crate) fn times(output: &str, stop: &Stop) -> Result<(Vec<Time>, Vec<String>), String> {
    let mut all = Vec::new();
    let mut taken = BTreeSet::new();
    // The number to try next for each label: trying from 2 each time is quadratic when one repeats.
    let mut next = BTreeMap::new();
    let mut unread = Vec::new();
    let mut last_line = String::new();
    for line in output.lines().map(without_colors) {
        stop.check()?;
        // How long libtest and rustdoc took is not a benchmark's time.
        if !["test result:", "all doctests ran in"].iter().any(|start| line.trim_start().starts_with(start)) {
            for (label, found) in named(&line, &last_line, &mut unread) {
                let label = if label.is_empty() { "time".to_string() } else { label };
                let mut unique = label.clone();
                if !taken.insert(unique.clone()) {
                    let n = next.entry(label.clone()).or_insert(2_usize);
                    // More than once only when the output has a label such as `lex #2` itself.
                    while !taken.insert(unique.clone()) {
                        unique = format!("{label} #{n}");
                        *n += 1;
                    }
                }
                all.push(Time { name: unique, digits: found.digits, unit: found.unit, power: found.power });
            }
        }
        if !line.trim().is_empty() {
            last_line = line;
        }
    }
    Ok((all, unread))
}

fn named(line: &str, last_line: &str, unread: &mut Vec<String>) -> Vec<(String, Found)> {
    // Criterion: the bounds of the estimate and the estimate, which is the middle one. A long name has the line
    // before to itself.
    if let Some((before, after)) = line.split_once("time:")
        && after.trim_start().starts_with('[')
        && let (mut found, _) = times_in(after)
        && found.len() == 3
    {
        let label = if before.trim().is_empty() { name(last_line) } else { name(before) };
        return vec![(label, found.swap_remove(1))];
    }
    let (mut found, not_read) = times_in(line);
    unread.extend(not_read);
    // libtest's `#[bench]`: what follows the time is its spread.
    if let Some((label, _)) = line.trim_start().strip_prefix("test ").and_then(|rest| rest.split_once(" ... bench:")) {
        found.truncate(1);
        return found.into_iter().map(|time| (name(label), time)).collect();
    }
    // `lex: min 2 ms, median 3 ms` is `lex: min` and `lex: median`.
    let mut out = Vec::new();
    let mut head = String::new();
    let mut from = 0;
    for time in found {
        let text = &line[from..time.start];
        from = time.end;
        let label = if out.is_empty() {
            head = text.rsplit_once(':').map_or_else(String::new, |(head, _)| name(head));
            match text.rsplit_once(':') {
                Some((_, rest)) if !head.is_empty() && !name(rest).is_empty() => format!("{head}: {}", name(rest)),
                _ => name(text),
            }
        } else if name(text).is_empty() {
            // One more time under the same name.
            out.last().map_or_default(|(label, _): &(String, Found)| label.clone())
        } else if head.is_empty() {
            name(text)
        } else {
            name(&format!("{head}: {}", name(text)))
        };
        out.push((label, time));
    }
    out
}

/// The first package that cargo says it compiles, as `b v0.1.0 (/a/path)`, in what it printed on standard error.
pub(crate) fn compiled(stderr: &str) -> Option<String> {
    // Its progress bar goes back to the start of the line.
    stderr.split(['\n', '\r']).find_map(|line| {
        let line = without_colors(line);
        let package = line.trim().strip_prefix("Compiling ")?.trim();
        package.contains(" v").then(|| package.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_cargo_compiles_is_found_in_color_too() {
        for text in [
            "    Blocking waiting\n   Compiling b v0.1.0 (/x)\n    Finished",
            "\u{1b}[1m\u{1b}[92m   Compiling\u{1b}[0m b v0.1.0 (/x)\n",
            "    Building [==> ] 1/2: b\r\u{1b}[K\u{1b}[1m\u{1b}[38;5;10m   Compiling\u{1b}[0m b v0.1.0 (/x)\r\n",
        ] {
            assert_eq!(compiled(text).as_deref(), Some("b v0.1.0 (/x)"), "{text:?}");
        }
        for text in ["", "    Finished `bench` profile\n     Running b.rs", "Compiling the grammar", "\u{1b}["] {
            assert_eq!(compiled(text), None, "{text:?}");
        }
    }

    fn times(output: &str) -> (Vec<Time>, Vec<String>) {
        super::times(output, &Stop::default()).expect("not told to stop")
    }

    fn read(output: &str) -> Vec<(String, String)> {
        times(output).0.into_iter().map(|t| (t.name, format!("{} {}", t.digits, t.unit))).collect()
    }

    fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
        expected.iter().map(|(a, b)| ((*a).to_string(), (*b).to_string())).collect()
    }

    /// Lines of rok's `cargo bench --bench parse`, a harness of its own.
    #[test]
    fn reads_a_harness_of_its_own() {
        let output = "\
100000 lines, 2178202 bytes, 735548 tokens, 556600 nodes
lex:            min    2.313ms  median    2.352ms  (926 MB/s at the median)
lex and parse:  min    4.110ms  median    4.180ms  (521 MB/s at the median)
 1 threads:     min    4.132ms  median    4.340ms
 2 threads:     min    2.520ms  median    2.620ms
  64 KiB: median on one thread  132.041\u{b5}s, up to 2  130.500\u{b5}s, up to 16  128.000\u{b5}s
formatted text: lex and parse min 4ms  median 5ms; format the tree min 5ms  median 6ms  (1.20 times)
";
        assert_eq!(
            read(output),
            pairs(&[
                ("lex: min", "2.313 ms"),
                ("lex: median", "2.352 ms"),
                ("lex and parse: min", "4.110 ms"),
                ("lex and parse: median", "4.180 ms"),
                ("1 threads: min", "4.132 ms"),
                ("1 threads: median", "4.340 ms"),
                ("2 threads: min", "2.520 ms"),
                ("2 threads: median", "2.620 ms"),
                ("64 KiB: median on one thread", "132.041 us"),
                ("64 KiB: up to 2", "130.500 us"),
                ("64 KiB: up to 16", "128.000 us"),
                ("formatted text: lex and parse min", "4 ms"),
                ("formatted text: median", "5 ms"),
                ("formatted text: format the tree min", "5 ms"),
                ("formatted text: median #2", "6 ms"),
            ])
        );
    }

    /// As criterion 0.8's report prints when it isn't a terminal: a name of up to 23 characters shares the line.
    #[test]
    fn reads_criterions_estimate_and_not_its_bounds() {
        let output = "\
fib 20                  time:   [26.029 \u{b5}s 26.251 \u{b5}s 26.505 \u{b5}s]
                        thrpt:  [3.1 GiB/s 3.2 GiB/s 3.3 GiB/s]
                        change: [-0.4% +0.1% +0.7%] (p = 0.62 > 0.05)
                        No change in performance detected.
Found 11 outliers among 99 measurements (11.11%)

a group with a long name/and a parameter
                        time:   [812.00 ps 1.2000 ns 1.4000 ns]
";
        assert_eq!(read(output), pairs(&[("fib 20", "26.251 us"), ("a group with a long name/and a parameter", "1.2000 ns")]));
    }

    #[test]
    fn reads_libtests_benches_and_not_how_long_the_tests_took() {
        let output = "\
running 2 tests
test tests::it_works ... ignored
test tests::bench_add ... bench:       1,234.56 ns/iter (+/- 78.90)

test result: ok. 0 passed; 0 failed; 1 ignored; 1 measured; 0 filtered out; finished in 2.31s
all doctests ran in 0.30s; merged doctests compilation took 0.24s
";
        assert_eq!(read(output), pairs(&[("tests::bench_add", "1234.56 ns")]));
    }

    #[test]
    fn what_is_not_a_time_is_left_alone() {
        for line in ["v1.2s", "x3 ms", "3 msg", "520 MB/s", "3 s/MB", "± 3 ms", "+/- 3 ms", "12", "1.2.3 ms", "3 items", "-5 ms", ""] {
            assert_eq!(read(line), pairs(&[]), "{line:?}");
        }
        assert_eq!(read("5 ms"), pairs(&[("time", "5 ms")]));
        assert_eq!(read("| lex | 3 ms | 4.5 s |"), pairs(&[("lex", "3 ms"), ("lex #2", "4.5 s")]));
        assert_eq!(read("lex - 3 ms"), pairs(&[("lex", "3 ms")]));
        assert_eq!(read("load in 12 ns/op"), pairs(&[("load in", "12 ns")]));
    }

    /// From the review of #19: a comma for a decimal point was dropped, `1m 10s` was 10 s, and other words for a unit
    /// were passed over without a word.
    #[test]
    fn a_time_that_cant_be_read_is_named_and_not_guessed() {
        assert_eq!(read("a: 1,234,567.5 ns"), pairs(&[("a", "1234567.5 ns")]));
        assert_eq!(read("a: 1.2 seconds, b 3 sec"), pairs(&[("a", "1.2 s"), ("a: b", "3 s")]));
        for (line, unread) in [
            ("a: 1,5 ms", "1,5 ms"),
            ("a: 1m 10s", "1m 10s"),
            ("a: 1m10.5s, done", "1m10.5s"),
            ("a: 2 minutes", "2 minutes"),
            ("took 2 min 3 s", "2 min 3 s"),
            ("a: 2 minutes, 3 seconds", "2 minutes, 3 seconds"),
            ("a: 1h 2m 3s", "1h 2m 3s"),
            ("a: 1:02.5 s", "1:02.5 s"),
        ] {
            assert_eq!(times(line), (Vec::new(), vec![unread.to_string()]), "{line}");
        }
        // A label that ends in a number, and minimum.
        assert_eq!(read("fib 20 min 3 ms"), pairs(&[("fib 20 min", "3 ms")]));
        assert_eq!(times("fib 20 min 3 ms").1, Vec::<String>::new());
        assert_eq!(read("12:30:05 lex 3 ms, 5 m/s, 4 m"), pairs(&[("12:30: 05 lex", "3 ms")]));
    }

    /// From #20: each repeat tried every number before its own, so 10,000 took 14 s and this many would take hours.
    #[test]
    fn a_label_that_repeats_is_numbered_without_trying_every_number_again() {
        let count = 200_000;
        let (all, _) = times(&"lex: 10 ms\n".repeat(count));
        assert_eq!(all.len(), count);
        assert_eq!([&all[0].name, &all[1].name, &all[count - 1].name], ["lex", "lex #2", "lex #200000"]);
    }

    #[test]
    fn a_label_that_looks_like_a_numbered_one_keeps_names_apart() {
        let names: Vec<String> = read("a #2: 1 ms\na: 2 ms\na: 3 ms\na #2: 4 ms\na: 5 ms").into_iter().map(|(name, _)| name).collect();
        assert_eq!(names, ["a #2", "a", "a #3", "a #2 #2", "a #4"]);
    }

    #[test]
    fn parsing_ends_when_told_to_stop() {
        let error = super::times("lex: 10 ms\n", &Stop::told()).expect_err("told to stop");
        assert!(error.contains("told to stop"), "{error}");
    }

    #[test]
    fn colors_and_a_time_in_criterions_name_dont_matter() {
        assert_eq!(read("lex: \u{1b}[1;32m5 ms\u{1b}[0m"), pairs(&[("lex", "5 ms")]));
        let line = "sleep 10 ms             time:   [10.1 ms 10.2 ms 10.3 ms]";
        assert_eq!(read(line), pairs(&[("sleep 10 ms", "10.2 ms")]));
    }

    #[test]
    fn a_name_keeps_the_unit_it_was_first_seen_in() {
        let mut units = Units::default();
        let mut convert = |text: &str| units.convert(&times(text).0[0]);
        assert_eq!(convert("parse 999.5 us"), (999.5, "us"));
        // Moving the decimal point rounds nothing: 1.0012 * 1000 in floating point is 1001.1999999999999.
        assert_eq!(convert("parse 1.0012 ms"), (1001.2, "us"));
        assert_eq!(convert("add 812 ps"), (0.812, "ns"));
    }
}
