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
shellcheck and typos. `ci` is the one check to require. `ci/tools.txt` and `ci/tools.sha256` pin repo-rules and
lock-rules, released binaries that `scripts/pinned-binary.sh` downloads and checks; they are copied from the
template, so a bump is made there and copied out, never here.

## Main is red

The run summary lists the merges it covers. Run the failed test alone at a commit in that range
until you find the one that broke it, then fix forward:

```bash
gh workflow run ci.yml -f job=rust -f ref=<full sha> -f test='test(=name)'
```

## Map

- `src/main.rs`: the command line. It must never exit with 0 without having done something.
- `tests/cli.rs`: runs the built binary.
- `mek/pull-request.js`: what [mek](https://github.com/tinkworks/mek) checks on a pull request, beside `ci.yml`.

## Next

From tinkworks/mek#466, in this order:

1. The report a test writes: JSON with a name, a value, a unit, whether lower or higher is better, and the machine. No
   report, or one that can't be read, is exit code 2.
2. `compare`: several runs of a change against several of main, alternating. Report the median, the spread and whether
   the difference is larger than main's own noise. Property test: two samples of one distribution are rarely "changed",
   at a stated rate.
3. Refuse to compare runs from different kinds of machine.
4. `run`: run the named tests a number of times in the release profile, and collect their reports.
5. Counts: allocations, and instructions where the machine allows reading them.
6. Limits per metric, off by default. Then `bench()` in mek, which gives it a quiet machine of a fixed size, then
   releases.
