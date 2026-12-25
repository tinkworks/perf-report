# The report a test writes

One file per run: the numbers a test measured and the machine it ran on. [The schema](report.schema.json) is the
reference; [an example](example-report.json) is read by a test.

```json
{
  "version": 1,
  "machine": { "os": "linux", "arch": "x86_64", "cpu": "Example CPU 3.0 GHz", "cpus": 8, "memory_gib": 32 },
  "metrics": [{ "name": "parse_large_file", "value": 12.4, "unit": "ms", "better": "lower" }]
}
```

- `version`: 1. Any other value, or none, is refused.
- `machine`: what the run was taken on. `os`, `arch`, `cpu`, `cpus` and `memory_gib` make the **kind** of machine;
  reports of different kinds are not compared. `label` is free text and not part of the kind.
- `metrics`: one to 256, each with a `name` (up to 200 characters, once per report), a `value` (a finite number), a
  `unit` (up to 32 characters) and `better` (`lower` or `higher`).

Unknown fields are refused, so that a misspelt one isn't silently ignored. perf-report also refuses, with exit code 2: a
file that is missing, unreadable, not JSON or larger than 1 MiB; a negative value in a time unit (`ns`, `us`, `ms`,
`s`); a value that is not a finite number (`NaN`, `Infinity` and `1e999` included); a name used twice in one report; and
one name with two units, or two directions of better, across the reports of a comparison.

Two kinds of machine in one comparison are refused with exit code 3.

## Files of other tools

`compare` also reads these as they are. The limits of 1 MiB a file, 256 metrics and 20 runs hold for them too.

| File | Metric | Run | Unit |
| --- | --- | --- | --- |
| hyperfine 1.x, `--export-json` | each command | each of its `times` | `s` |
| hyperfine 2.0 (`schema_version` 2) | each command | each of its `measurements`: the value of `primary_metric` | `s`, `B` or `count` |
| Criterion, `estimates.json` | `full_id` in the `benchmark.json` beside it | the file: `slope`, or `mean` without one | `ns` |
| Criterion, `sample.json` | the same | the file: the same estimate, from its samples | `ns` |

Lower is better for all of them. A `primary_metric` other than `time_wall_clock` is added to the metric's name. The first
value of each metric makes the first run, the second one the second run, and so on. Unknown fields are ignored here, as the
formats aren't perf-report's. Criterion's files don't say so when a benchmark measures something else than time.

Any other file is refused with what it looks like and the formats that are read.
