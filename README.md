# perf-report

Compares a change's performance numbers with main's, and says which differences are real.

**Status:** nothing works yet. The command exits with 2 and says so. The plan is in [AGENTS.md](AGENTS.md).

## What it will answer

A benchmark's numbers move with the machine, so one run before and one after a change say little. perf-report will read
the numbers a project's tests write and say:

- which metrics changed, beyond the noise that main's own runs show;
- how large that noise is, for each metric;
- which changes rest on counts, such as allocations or frames drawn, which don't move with the machine as times do;
- that it can't tell, when there are too few runs or the machines differ.

It reports; it fails nothing unless a project sets a limit for a metric. It can't make a busy machine quiet: run the
tests where nothing else runs.

## Build

```bash
cargo build --release
```

## Exit codes

| Code | Means |
| --- | --- |
| 2 | No answer. Today, always, except for `--help` and `--version` |

## License

[FSL-1.1-ALv2](LICENSE-FSL.md)
