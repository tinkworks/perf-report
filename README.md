# perf-report

Compares a change's performance numbers with main's, and says which differences are real.

**Status:** `compare` works on report files. Running the tests (`run`), counts and limits are not built; the plan is in
[AGENTS.md](AGENTS.md).

## What it will answer

A benchmark's numbers move with the machine, so one run before and one after a change say little. perf-report will read
the numbers a project's tests write and say:

- which metrics changed, beyond the noise that main's own runs show;
- how large that noise is, for each metric;
- which changes rest on counts, such as allocations or frames drawn, which don't move with the machine as times do;
- that it can't tell, when there are too few runs or the machines differ.

It reports; it fails nothing unless a project sets a limit for a metric. It can't make a busy machine quiet: run the
tests where nothing else runs.

## Compare

```bash
perf-report compare --main main-1.json main-2.json ... --change change-1.json change-2.json ...
```

Each file is one run's [report](docs/report.md) ([schema](docs/report.schema.json)); give the runs of main and of the
change, 20 of each at most. For each metric it prints the median and the spread (median absolute deviation) of each
side, and a verdict:

- **FASTER** or **SLOWER**: moved in the better or the worse direction (the report says which is better), by a real
  amount that is also larger than main's own noise.
- **NO REAL DIFFERENCE**: enough runs to have found a difference, and none was.
- **CAN'T TELL**: too few runs to decide, however large the difference: no way of dealing these same values between
  the two sides could have been real. It is not "no change", and the line says how many runs it takes at least. This
  depends on how many metrics are compared, and on ties: runs with many equal values can need more.
- **NOT COMPARED**: the metric is in the reports of one side only.

The medians and spreads are printed with all their significant digits. A file named twice is refused, as one run would
count as two.

The rule, the options it was chosen from, and how many runs each needs are in [docs/statistics.md](docs/statistics.md).
The answer doesn't depend on the order of the files, the machine or a random seed.

### How often it is wrong

The tests draw runs from four kinds of noise of 3% around a value of 100, from a fixed seed: a normal, a skewed one
(a normal squared), a two-peaked one and a normal with one run in ten far out. The false rate is how often a metric is
called faster or slower when both sides are the same. It is at most 1 in 20 by construction (an exact test, corrected
for the metrics compared); the tests check it to within three standard errors of the measurement. The found rate is
how often a real 10% slowdown is called slower.

| Noise | No change called real, 8 runs each | A 10% shift found, 8 runs each |
| --- | --- | --- |
| Normal | 173 of 4000 (4.3%) | 4000 of 4000 (100%) |
| Skewed | 99 of 4000 (2.5%) | 3971 of 4000 (99.3%) |
| Two-peaked | 214 of 4000 (5.4%) | 3572 of 4000 (89.3%) |
| With outliers | 184 of 4000 (4.6%) | 3356 of 4000 (83.9%) |

At 4 runs each, the fewest that can decide one metric, with normal noise: 107 of 4000 (2.7%) and 3495 of 4000 (87.4%).
Ten metrics at once, 6 runs each, no change: some metric called real in 49 of 1000 (normal), 28 (skewed), 48
(two-peaked) and 52 (outliers) cases, so 5% at most up to the measurement.

Measured on a 4-cpu Intel Xeon @ 2.20GHz, Linux 6.1, on 2026-12-20, with:

```bash
cargo test --release rates -- --nocapture 2>&1 | grep '^rates'
```

The numbers come from a fixed seed and whole-number counting, so they are the same on any machine. The tests assert at
least 80% found and at most 1 in 20 wrong.

Checking 256 metrics of 20 runs each takes 0.22 s (release build, same machine).

## Build

```bash
cargo build --release
```

## Exit codes

| Code | Means |
| --- | --- |
| 0 | `compare` compared. Read the verdicts: "can't tell" and "not compared" are still 0 |
| 2 | No answer: a report is missing, unreadable, broken (NaN, a negative time, two units for one name, an unknown version), too large, or there are too many or none of them; one file is named twice; the values of one metric are too far apart in size to compare exactly (see [docs/statistics.md](docs/statistics.md)); no metric is in both sides; or the command line is wrong |
| 3 | The runs are from different kinds of machine (`os`, `arch`, `cpu`, `cpus`, `memory_gib` make a kind) |

## License

[FSL-1.1-ALv2](LICENSE-FSL.md)
