# perf-report

Compares a change's performance numbers with main's, and says which differences are real.

**Status:** `run` times two builds in turn and `compare` works on report files. `compare` can fail on
[limits](#limits). Counts are not built; the plan is in [AGENTS.md](AGENTS.md).

## What it will answer

A benchmark's numbers move with the machine, so one run before and one after a change say little. perf-report will read
the numbers a project's tests write and say:

- which metrics changed, beyond the noise that main's own runs show;
- how large that noise is, for each metric;
- which changes rest on counts, such as allocations or frames drawn, which don't move with the machine as times do;
- that it can't tell, when there are too few runs or the machines differ.

It reports; it fails nothing unless a project sets a limit for a metric. It can't make a busy machine quiet: it says
when the noise hides the answer.

## Run

```bash
perf-report run --main ../before --change . --only "lex and parse: median" -- cargo bench --bench parse
perf-report run --wall --main ../before --change . -- {}/target/release/tool --some-option
```

The same command runs for two builds in turn, and chance decides which goes first each time, so that what else the
machine does meets both. It runs in each side's directory, such as two worktrees; with `{}` in it, it runs where
you are, with the side in place of `{}`. No shell reads it. The first run of each side builds and fills caches, and
doesn't count.

- **What is measured:** the times the command prints on standard output, with no change to the benchmark: every number
  with a unit from `ps` to `s`, named by the text before it. `lex: min 2.3 ms median 2.4 ms` is `lex: min` and
  `lex: median`. Of Criterion's three numbers it takes the middle one, and it reads libtest's `ns/iter`. With `--wall`
  it is how long the command itself took, and a line says when the two builds print different output. What looks like
  a time and can't be read, such as `1,5 ms` or `2 min 3 s`, is named and not guessed.
- **`--runs N`**: runs of each side, 8 if not given, 20 at most. Too few to decide is an error before they are taken.
- **`--only TEXT`**: only times with this in their name. Fewer metrics need fewer runs.
- **`--within PERCENT`**: 5 if not given. "No real difference" is only said when the runs show that it moved by no more
  than this. When the noise could hide more, the answer is CAN'T TELL, with the range it could have moved in.
- **`--out DIR`**: keeps a [report](docs/report.md) of each run, with its place in the order and
  the load average in its label, for `compare`.
- **`--timeout SECONDS`**: the longest a run may take, 1800 if not given.
- **`--exit CODE`**: what the command exits with when all is well, for a tool that exits 1 when it finds something.

To learn a machine's noise, give the same build as both sides.

**Which build ran** is checked for `cargo run`, `cargo bench` and `cargo test`, also from a script, and for a program
given by its path. perf-report makes itself cargo's runner for the time, so cargo tells it each program it runs, and
compares the files:

- When cargo builds both directories in one target folder (`CARGO_TARGET_DIR`, or cargo's config), it can take the
  change for built already and run main's program again. Each side then gets a folder of its own below that one, built
  from nothing. These folders, `perf-report/*`, stay for the next time, a full build for each checkout: delete them
  when the disk matters. If both sides still ran one file, as with `--target-dir` in the command, there is no answer
  (exit code 2).
- If a side runs another program than in its first run, its code was changed and built meanwhile, and `run` stops. It
  also stops when cargo prints `Compiling` after the first run. For a command that builds each time on purpose, give
  cargo `-q`.
- If the two programs are the same byte for byte, a line says so.

A command that is a path, such as `{}/target/release/tool`, is checked the same way, but nothing builds it: build both
first.

**Only programs that cargo or the command itself starts are compared**, not those they start in turn. The report says
so each time. A benchmark that starts `CARGO_BIN_EXE_tool`, or an xtask, measures a program that perf-report doesn't
see. If it was built again midway, only `Compiling` shows it, so don't give such a command `-q`. If both sides start it
from one fixed path, both may measure the same build, and nothing shows it.

**Anything else isn't seen:** a script, `make` or a shell that builds a program and starts it itself, a benchmark in
Python, or a `--target` that isn't this machine's. The report then says "can't tell which program ran". Make sure
yourself that each side builds in a folder of its own, or let the script use `cargo run`.

A runner set in cargo's config files isn't used meanwhile, and a line says so; one in the environment is.

In a build scheduler, put the whole `perf-report run ...` in one grant, not the command inside it: with `--wall`,
waiting for a grant would count as the command's time. The benchmark runs in a process group of its own. When
perf-report gets SIGTERM, SIGINT or SIGHUP, or a run takes too long, it stops that group and nothing else. SIGKILL
gives it no chance to: the benchmark then runs on.

### Against comparisons made by hand

Three finished changes of other tinkworks tools, measured again with `run` on an Apple M3 Max (16 cpus, 128 GiB),
macOS, on 2026-12-21, while other builds ran:

| Change | By hand | `run`, medians | Verdict | Load |
| --- | --- | --- | --- | --- |
| rok #11, lex and parse | 7.20 to 4.2 ms | 7.64 to 4.40 ms (-42%) | FASTER | 12.9 to 15.4 |
| rok #82, the same on one thread | "as on main" | 4.43 to 4.36 ms (-1.7%) | NO REAL DIFFERENCE | 10.8 to 13.9 |
| nagz #65, 1,859 files, 4 threads | 1.23 to 1.12 s (-9%) | 1.27 to 1.13 s (-11%) | FASTER | 12.8 to 13.4 |
| nagz #65, 1,859 files, 1 thread | 4.17 to 3.69 s (-12%) | 4.28 to 3.77 s (-12%) | FASTER | 11.0 to 15.4 |
| nagz #65, 11 files, 4 threads | 31 to 31 ms (0%) | 17.9 to 16.7 ms (-7%) | FASTER | 12.7 |
| nagz #65, 11 files, 1 thread | 57 to 45 ms (-21%) | 39.5 to 34.4 ms (-13%) | FASTER | 12.7 |

The directions agree, except for 11 files on 4 threads: there the time by hand showed nothing, but the same table had
594 to 506 million instructions (-15%), so the improvement was known. On one thread the sizes disagree. The times
themselves differ too: those by hand were taken on another day, at a load of 11 to 17, and through `/usr/bin/time`.

rok: 8 runs of `cargo bench --bench parse` in a checkout of the commit before and one of the change. nagz: 10 runs
with `--wall` of `{}/target/release/nagz DIR --threads N`; the hand runs were 10 of each in turn as well. The same
nagz build as both sides, on the 11 files with 4 threads and `--runs 20`, at load 10.5: 16.3 and 16.4 ms, NO REAL
DIFFERENCE, in 0.8 s for all 42 runs.

## Compare

```bash
perf-report compare --main main-1.json main-2.json ... --change change-1.json change-2.json ...
```

Each file is one run's [report](docs/report.md) ([schema](docs/report.schema.json)); give the runs of main and of the
change, 20 of each at most, in at most 20 files. [hyperfine's and Criterion's own files](#hyperfine-and-criterion) are
read as well. For each metric it prints the median and the spread (median absolute deviation) of each
side, how much more a run of the change typically is than a run of main in percent (the median of every pair's ratio),
the 95% confidence interval of that ([how often it holds](docs/statistics.md#the-range)), and a verdict:

- **FASTER** or **SLOWER**: moved in the better or the worse direction (the report says which is better), by a real
  amount that is also larger than main's own noise. The direction is the rank test's; if the medians moved the other
  way, as when two modes move apart, a line under it says so.
- **NO REAL DIFFERENCE**: enough runs to have found a difference, and none that is large enough to name (2%, and more
  than main's own noise). The interval says how large a one could have been missed; with `--within 5`, one of over 5%
  makes it CAN'T TELL.
- **CAN'T TELL**: too few runs to decide, however large the difference: no way of dealing these same values between
  the two sides could have been real. It is not "no change", and the line says how many runs it takes at least, or how
  many more each side needs when one has more than the other. This
  depends on how many metrics are compared, and on ties: runs with many equal values can need more, and when no
  number up to 20 of each could decide, the line says more runs won't help.
- **NOT COMPARED**: the metric is in the reports of one side only.

The medians and spreads are printed to 12 significant digits. A file named twice is refused, as one run would
count as two.

The rule, the options it was chosen from, and how many runs each needs are in [docs/statistics.md](docs/statistics.md).
The answer doesn't depend on the order of the files, the machine or a random seed.

### hyperfine and Criterion

```bash
hyperfine --runs 10 --command-name tool --export-json main.json ../before/target/release/tool     # and change.json
perf-report compare --main main.json --change change.json

cargo bench --bench parse -- --save-baseline main-1     # then main-2, ..., and change-1, ... with the change
perf-report compare --main target/criterion/*/main-*/estimates.json --change target/criterion/*/change-*/estimates.json
```

- **hyperfine's `--export-json`**, of 1.x and 2.0: each command is a metric in seconds, and each of its runs a run. Give
  it `--runs`: over 20 are refused. A command is named by its text, so give both sides one `--command-name`. A file of
  2.0 made with another first metric in `--metrics` is compared by that one.
- **Criterion's `estimates.json` or `sample.json`**: a benchmark is a metric in nanoseconds, and each file one run of it,
  with the time that Criterion prints in the middle. Its samples aren't runs: they come from one process and share its
  luck. The name is in the `benchmark.json` beside it, so keep that folder whole. A group's benchmarks are in folders
  one level further down.

These files don't name the machine's kind, so perf-report can't refuse two kinds, and says so. Files of two tools are not
compared with each other. When all of main's runs come before the change's, a machine that got busier in between looks
like a slower change: in the test fixtures the same `seq 100000` is SLOWER for that reason. `run` takes the two in turn.

### Limits

Off unless you give a file of them ([example](docs/example-limits.json)):

```bash
perf-report compare --limits limits.json --main main-*.json --change change-*.json
```

```json
{ "version": 1, "limits": [{ "name": "parse_large_file", "percent": 10 }] }
```

`name` is the metric's whole name, and `percent` how much worse it may get: up for a metric where lower is better, down
for one where higher is. 0 allows no real slowdown. When a metric is SLOWER and the percentage printed for it is past its
limit, a line says so and the exit code is 4. If main's median is 0, there is no percentage, and SLOWER is over any limit.

No other verdict crosses a limit. CAN'T TELL never does: a line says that the limit wasn't checked, and the exit code
stays 0, so look for it when too few runs or a noisy machine would hide a slowdown. A limit for a metric that isn't in
the reports of both sides is an error (exit code 2), as it would check nothing. `run` takes no limits: keep its reports
with `--out` and give them to `compare`.

### How often it is wrong

The tests draw runs from six kinds of noise around a value of 100, from a fixed seed: a normal, a skewed one (a normal
squared), a two-peaked one, a normal with one run in ten far out, and two with heavy tails both ways: Student's t with
3 degrees of freedom, and Cauchy (t with 1), whose tail is so long it has no mean. Each is scaled by 3; that is a
standard deviation of 3% for the normal only, and the others are wider. Background load only slows runs, so the skewed
one and the one with outliers are nearest to it. Heavy-tailed runs stop at 30 times the noise, a run 90% off. The
false rate is how often a metric is called faster or slower when both sides are the same. It is at most 1 in 20 by
construction (an exact test, corrected for the metrics compared); a test counts it over every deal of 8 to 12 runs,
and the measured rates must be within three standard errors of the test's own. The found rate is how often a real 10%
slowdown is called slower.

| Noise | No change called real, 8 runs each | A 10% shift found, 8 runs each |
| --- | --- | --- |
| Normal | 183 of 4000 (4.6%) | 4000 of 4000 (100%) |
| Skewed | 74 of 4000 (1.9%) | 3972 of 4000 (99.3%) |
| Two-peaked | 201 of 4000 (5.0%) | 3641 of 4000 (91.0%) |
| With outliers | 201 of 4000 (5.0%) | 3356 of 4000 (83.9%) |
| Heavy tails (t, 3) | 211 of 4000 (5.3%) | 3826 of 4000 (95.7%) |
| Cauchy | 207 of 4000 (5.2%) | 2506 of 4000 (62.7%) |

Cauchy noise is the one a 10% shift is found less than 80 times in 100 with 8 runs; 12 runs each find it about that
often, 3232 times in 4000 (80.8%), with no change called real in 179. The false rates over 5% are within the error of
measuring them (three standard errors is about 1%): the test is exact, and no kind of noise moves its rate.
At 4 runs each, the fewest that can decide one metric, with normal noise: 107 of 4000 (2.7%) and 3495 of 4000 (87.4%).
Ten metrics at once, 6 runs each, no change: some metric called real in 50 of 1000 (normal), 27 (skewed), 49
(two-peaked), 52 (outliers), 42 (heavy tails) and 33 (Cauchy) cases, so 5% at most up to the measurement. Two modes
that move apart, as a cache hit at 100 or a miss at 200 against a hit at 103 or a miss at 90, 12 runs each: called
faster in 404 of 1000 and slower in 1 (the runs drawn ranked higher); the same two modes with no change, called real
in 25 of 1000.

Measured on an Apple M3 Max (16 cpus), macOS 26.6, on 2026-12-21 (heavy tails and Cauchy at 16:36 UTC), with:

```bash
cargo test --release rates -- --nocapture 2>&1 | grep '^rates'
```

The numbers come from a fixed seed and whole-number counting, so they are the same on any machine. Without `--release`
the tests draw 1000 times and not 4000, to keep CI short. They assert at least 80% found at 8 runs for all but Cauchy.

Comparing 256 metrics of 20 runs each took 0.12 s on the same Apple M3 Max on 2026-12-21 (release build).

## Build

```bash
cargo build --release
```

## Exit codes

| Code | Means |
| --- | --- |
| 0 | `compare` or `run` compared, and no limit was crossed. Read the verdicts: "can't tell" and "not compared" are still 0 |
| 2 | No answer: a file is missing, unreadable, broken (NaN, a negative time, two units for one name, an unknown version), of a format that isn't read, or too large; there are too many runs or none; one file or one run of Criterion is named twice; the files are of two tools; the values of one metric are too far apart in size to compare exactly (see [docs/statistics.md](docs/statistics.md)); no metric is in both sides; a run of `run` failed, took too long, printed no time, or printed other names or ran another program than the first; both sides ran one program where they should differ; its runs are too few to decide; the limits file is missing or broken, or names a metric that isn't compared; or the command line is wrong |
| 3 | The runs are from different kinds of machine (`os`, `arch`, `cpu`, `cpus`, `memory_gib` make a kind) |
| 4 | `compare --limits`: a metric is SLOWER by more than its limit. The report is printed as with 0 |

## License

[FSL-1.1-ALv2](LICENSE-FSL.md)
