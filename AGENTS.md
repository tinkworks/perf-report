# perf-report

Compares a change's performance numbers with main's, and says which differences are real.

## Rules

- Work on a branch and open a pull request. Never push to `main`.
- A check answers in under a second. Work grows with the change or the named target, never with the
  size of the repository.
- Never report success for work that didn't happen: no match, no input or an unreadable file is an
  error with its own exit code.
- A new dependency needs a reason: `default-features = false`, only the features used, one version
  of every crate (`deny.toml`).
- No `unsafe`.
- Unit tests live in the module. `tests/cli.rs` runs the built binary. Tests write only under
  `CARGO_TARGET_TMPDIR`.
- A number in the README names the machine, the date and the command that reproduces it.

## Validate

```bash
cargo fmt --check && cargo lint && cargo t
```

CI also runs `cargo deny`, repo-rules (`repo-rules.toml`), lock-rules, `cargo shear`, actionlint, zizmor,
shellcheck and typos. On a pull request it also runs nagz, which is advisory: it warns about what the change adds and
never fails the job. `ci` is the one check to require. `ci/tools.txt` and `ci/tools.sha256` pin repo-rules, lock-rules
and nagz, released binaries that `scripts/pinned-binary.sh` downloads and checks; they are copied from the
template, so a bump is made there and copied out, never here.

## Main is red

The run summary lists the merges it covers. Run the failed test alone at a commit in that range
until you find the one that broke it, then fix forward:

```bash
gh workflow run ci.yml -f job=rust -f ref=<full sha> -f test='test(=name)'
```

## Map

- `src/main.rs`: the command line. It must never exit with 0 without having done something.
- `src/report.rs`: reads and checks a report. `docs/report.schema.json` says the same, and a test keeps them in step.
- `src/import.rs`: tells which tool wrote a file, and reads hyperfine's and Criterion's as reports. The fixtures in
  `tests/fixtures` are the tools' real output: never edit one, record it again.
- `src/compare.rs`: `compare`: reads the sides, refuses mixed machines and units and one file twice, prints the verdicts. Exit codes are in the README.
- `src/limits.rs`: reads a limits file, and says whether a verdict crosses a limit. The format is in the README.
- `src/run.rs`: `run`: runs the command for both sides in turn, writes a report of each run, and gives them to `compare`.
- `src/child.rs`: runs a command in a process group of its own, with a time limit, and stops the group.
- `src/program.rs`: which program cargo ran (perf-report is its runner), and a target folder for each side.
- `src/output.rs`: finds the times a benchmark prints. A new harness gets a test with its real output.
- `src/machine.rs`: the machine's kind and its load, from `sysctl` or `/proc`.
- `src/stats.rs`: the rule that decides (exact rank test, Holm, smallest effect) and its rate tests. The reasons are in
  `docs/statistics.md`; change them together.
- `tests/cli.rs`: runs the built binary.
- `mek/pull-request.js`: what [mek](https://github.com/tinkworks/mek) checks on a pull request, beside `ci.yml`.

## Next

From tinkworks/mek#466, in this order. Steps 1 to 4 are done: the report format (`docs/report.md`), `compare`
(`docs/statistics.md`), the refusal of different kinds of machine, and a first `run` (README). `compare` reads
hyperfine's and Criterion's own files too. `run` doesn't yet read files that a benchmark writes, or use the pairs of its
runs.

5. Counts: allocations, and instructions where the machine allows reading them.
6. Limits per metric are done (`compare --limits`, README). Then `bench()` in mek, which gives it a quiet machine of a fixed size, then
   releases.
