# How `compare` decides

`compare` takes several runs of main and several of a change and says, for each metric, one of: **faster**, **slower**,
**no real difference**, or **can't tell**. This is the rule and why.

## The data

- Few runs: 3 to 20 of each side is what a CI job can afford. `compare` reads at most 20 of each.
- Noisy, and not normal: times have a long tail on the slow side, machines run at one of two speeds, an unlucky run
  takes twice as long. A mean and a standard deviation are moved by one such run, and a t-test assumes what isn't so.
- Taken alternately (main, change, main, change, ...), so slow drift of the machine falls on both sides. The test does
  not use the order of the runs.
- Several metrics at once, so some will look different by chance.

## Candidates

| Rule | Runs it needs | Why not, or why |
| --- | --- | --- |
| Welch t-test on means | 2 per side, but wrong for skewed data and outliers | One outlier moves a mean and the variance; it assumes a distribution |
| Bootstrap interval of the difference of medians | roughly 15 or more per side before a percentile interval covers as often as it says; with 5 runs it is known to be too narrow, which calls noise real | Needs random numbers (a fixed seed makes it repeatable, but the answer is a function of the generator and of the platform's maths) and takes a long time for 256 metrics |
| Mann-Whitney U test, normal approximation | roughly 8 per side before the approximation is good; ties break it | An approximation where an exact answer is cheap |
| **Mann-Whitney U test, exact permutation** | **4 per side for one metric** (see below) | Chosen |

The rank test is exact: it counts how many of all the ways to deal the pooled runs into a main group and a change
group have a rank sum as far from the middle as the real one. That count is the p-value, as a fraction of two whole
numbers. Ties get the mean of their ranks (doubled, to stay whole). It assumes only that the runs are exchangeable if
nothing changed. It uses ranks, so an outlier counts as one rank however far out it is. There is no random number and
no approximation. The decision uses no floating-point arithmetic either: the runs are ordered by their value, and the
medians and spreads of rules 2 and 3 are worked out as exact whole numbers (every finite `f64` is a whole number of
its lowest bit, so the sum, difference and halving of medians are exact in 128-bit integers). The answer is the same
on every machine, for every order of the files and in any unit that scales by a power of two. A number is the `f64`
nearest to what the file says, so 2% that is exact in decimal but not in binary (0.1 to 0.102) is decided on the
binary values. The medians printed are rounded to `f64` and take no part in the decision. If the values of one metric
span more than 100 bits, from the top bit of the largest to the lowest bit set in any (a ratio of 1e15 between the
largest and the smallest is fine, with digits to the end of an `f64`), 128 bits do not hold them: that is exit code 2,
not a guess.

A rank test says that the two sides differ, not by how much. The estimate that goes with it is the **shift**: the
median of the differences of every run of the change from every run of main (the Hodges-Lehmann estimate; 20 runs
against 20 are 400 differences). It is what the rank test tests: at least half the pairs differ the way the shift
does, so the shift never leans against the side the rank sum leans to. A difference is only named when the shift is
also large:

## The rule

A metric is **faster** or **slower** when all three hold:

1. The exact rank test is real after the correction for the number of metrics (below), at 1 chance in 20 that any
   metric of the comparison is called real when none changed.
2. The shift is at least **2%** of main's median (the smallest difference worth naming; if main's median is 0, any
   difference is). A change that is certain but smaller is "no real difference".
3. The shift is more than main's own spread, the median absolute deviation of main's runs: the difference is larger
   than the noise main shows by itself.

Faster and slower mean better and worse for the direction the report gives (`better`: `lower` or `higher`). The
direction is the rank test's. The percentage printed is the median of the ratios of every pair, less 1. A ratio is
over 1 when the difference is over 0, so it leans the way the shift does. It is nearly the shift as a share of main's
median, which rule 2 uses, and can differ from it in the last digits.

### The range

Beside the percentage stands its 95% interval: the ratios of the pairs from the k-th smallest to the k-th largest,
with k counted from the exact distribution of the rank test (14 of 64 for 8 runs each). Those are the ratios by which
main's runs could be multiplied without the test, at 1 in 20, telling them from the change's. It takes 4 runs of each,
or 3 and 5. It is for each metric alone, without Holm's correction, so with many metrics one can leave out 0% and
still not be real. With ties it is wider than it need be.

An earlier version took the interval of the differences and divided it by main's median, as if the median of a few
runs were the true one. For a change that doubles a time, at 8 runs, it held the true change only 89% (normal) and 86%
(skewed) of the time, in 1000 draws.

How often the interval has the true typical ratio in it, of 4000 draws for each kind of noise (normal, skewed):

| Change to main | 4 runs of each | 8 | 20 |
| --- | --- | --- | --- |
| **Every run is multiplied**, by any ratio | 97.6%, 96.9% | 95.6%, 95.2% | 95.2%, 95.5% |
| **Runs move, noise as wide as before**: 0.5 | 96.5%, 96.7% | 94.3%, 93.9% | 94.0%, 94.2% |
| 1.1 | 97.5%, 97.3% | 95.0%, 95.1% | 94.9%, 95.1% |
| 2 | 97.0%, 95.9% | 94.3%, 94.3% | 94.5%, 94.2% |
| 4 | 94.6%, 93.5% | 93.1%, 92.8% | 93.7%, 92.7% |

When every run is multiplied, noise and all, the interval holds as often as it says, for any noise: it is the exact
test turned round. When a large change leaves the noise as wide as it was, the two sides have different shapes, and it
holds up to 2.3 points less often. The table is from `cargo test --release rates -- --nocapture`, with a fixed seed; a
test asserts the first row.

Values that aren't all over 0 have no ratio. The interval printed is then of the difference, in the metric's unit, and
the percentage is the shift as a share of main's median.


**When the medians move the other way.** A metric with two modes, such as a cache hit or miss, can move them apart:
main hits at 100 and misses at 200 (11 and 9 of 20 runs), the change hits at 103 and misses at 90. The median rose 3%,
the mean fell 33%, and the change is lower in 70% of the pairs; the rank test says lower (two-sided p = 0.027, counted
exactly with the ties). The verdict is **faster**, by the shift of -10%, and a line under it says the medians moved
the other way, by +3%. Naming the direction from the medians, as an earlier version did, called this slower. Answering
"no real difference" would hide a difference the test showed, and "can't tell" means that no deal of the runs could
have been real, which isn't so here. Neither choice changes how often noise is called a change: that rate is the rank
test's, at most 1 in 20 for all metrics together, and a rule that names fewer can only lower it.

Otherwise the metric is **no real difference**, unless the runs could not have decided, when it is **can't tell**.

**With a limit** (`--within 5`; `run` has it unless told otherwise, `compare` only when asked), "no real difference"
must be shown and not only left standing: both ends of the range must be within 5% of main (of main's median, for
values that aren't all over 0). If they aren't, a change of more than that may be hidden in the noise, and the answer
is **can't tell**. "Faster" and "slower" are not touched, so the limit can't make noise a change.

**A limit per metric** (`compare --limits`) comes after the verdict and changes none: only a metric that is **slower**
can cross its limit. What is held against it is the percentage that is printed, rounded to `f64`, with an allowance for
that rounding, so that 100 to 110 is not over a limit of 10%. It is the typical difference and not the near end of the
range: a true change just under the limit can be measured over it.

## Runs in turn

`run` takes main and the change in turn, so load and slow drift fall on both sides, and chance decides which goes
first in each round. The rank test doesn't use the pairs. Noise that a round shares, as when the machine is busy for
one of them, then makes the range wider than a test of the pairs would, and never makes a false change likelier. A
paired test could find more on a busy machine; it isn't built.

Noise with a rhythm of a few runs is worse: neighboring runs then differ in a fixed way, and not every deal of the
runs is as likely as every other, which is what the test counts on. Any known order has a rhythm that gives one side
all the slow runs, so the order is left to chance. In a simulation of equal builds whose speed swings by 15% either
way, 1000 comparisons for each rhythm, that calls a change real in up to 14% with 8 runs of each and 10% with 20, for
rhythms of 2 to 3.3 runs, and in 5% or less from 4 runs on. That is more than 1 in 20, so repeat a surprising answer.
The numbers are from `cargo test --release rates -- --nocapture`.

## Many metrics: Holm's correction

Compared alone, one metric in 20 looks different by chance at the 1-in-20 level; compared with 100 others, five
will. The p-values of all the metrics compared are sorted, smallest first. The smallest must be at most 1/20 divided
by the number of metrics; if it is, the next must be at most 1/20 divided by the number left, and so on until one
isn't. (Holm's step-down: it keeps the chance of any false "real" among all the metrics at 1 in 20, and finds more than
dividing 1/20 by the number of metrics for each does.) Comparisons are exact fractions, multiplied out in 128-bit whole
numbers.

## How many runs before it can decide anything

With n runs of main and m of the change there are C(n+m, n) ways to deal them. The smallest p-value there is, when the
values are all different and the two sides don't overlap at all, is 2 / C(n+m, n). If that is more than 1/20 divided
by the number of metrics, no data can make the metric real, and the answer is **can't tell**, however large the
difference. It is not "no real difference": nothing was shown either way, and the report says how many runs would do.

**With ties** the smallest p-value is larger, and it is worked out from the tied ranks themselves: the best any deal
of these same values into the same two sizes could do is all the lowest ranks on one side or all the highest, and the
p-value of that deal is the smallest. If even that is more than 1/20 divided by the number of metrics, no outcome of
these runs could have been real, and the answer is **can't tell**. For example, 100, 100, 100, 100 against 100, 200,
200, 200: the best deal puts the three 200s and one 100 on one side, and 10 of the 70 deals are as extreme, so the
smallest p-value is 1 in 7 and no result of these runs could be real, though the median moved by 100%. It is "no real
difference" only when the runs could have shown one and didn't. The tests check this against every small case, listing
every deal: "can't tell" if and only if no deal of the same values has a p-value of 1 in 20 or less.

**Uneven sides.** With 1 run of main and 20 of the change, "4 runs of each" would ask for nothing the change lacks. The
report then names what each side misses: the fewest runs in all that could decide, and of those the most even, here 1
more of main.

**How many runs ties need.** The count in the table below is for values that are all different. For runs with ties,
the report carries the ties over to more runs in proportion: each group of equal values keeps its share of the runs,
and values seen once stay all different. It names the fewest runs of each side, more than it has, at which such runs
could decide: for 100, 100, 100, 100 against 100, 200, 200, 200, "with ties like these it takes about 5 runs of
each". If none up to 20 can, it says that more runs
won't help, and how many of the runs have one value: 19 runs of 100 and one of 1000 against 20 of 100 is 39 of 40 runs
at one value, and no deal of such runs, at any number up to 20 of each, has a p-value under 1 in 20. The smallest
p-value of a tie pattern is counted without listing the deals: the most extreme deals take all the lowest values to
one side (or all the highest), any members of the group the line falls in will do, and every other deal is nearer the
middle. The tests check this count against listing every deal.

**All values equal**, in both sides together, is a rule of its own: there is nothing to rank, and the two sides are
exactly the same. It is "no real difference" when each side has as many runs as would be needed to tell a difference
between all-different values (the table below), and **can't tell** with fewer: three equal runs say nothing about
the fourth.

| Metrics compared | Runs of each side that can decide |
| --- | --- |
| 1 | 4 (3 and 3 can't: the smallest p-value is 1 in 10; 3 and 5 can) |
| 2 to 3 | 5 |
| 10 | 6 |
| 100 | 8 |
| 1000 | 9 |

At the fewest runs only complete separation counts, so a real but small shift is often missed. The README has how
often a 10% shift is found at 4 and at 8 runs. "No real difference" at 4 runs means no difference that is large
compared with the noise; it doesn't rule out a small one. The table is for values that are all different: a metric
with many equal values can need more runs than it says.

**Heavy tails.** With 8 runs a 10% shift on 3% noise is found at least 80 times in 100 in every kind of noise the
README lists but Cauchy, whose tail is so long it has no mean: there it takes about 12 runs. A rank test whose scores
give the most extreme ranks less weight finds more in such noise, and less in noise without long tails. It isn't used:
the shift printed is what the rank-sum test tests, the counts of the best deal and of the runs that ties need are for
rank sums, and the scores would be chosen for a tail the runs may not have. Neither choice changes how often noise is
called a change: any exact permutation test keeps it at 1 in 20.

A metric in the runs of only one side is not compared and is named in the report as `NOT COMPARED`. It does not count
in the number of metrics.

## What it doesn't do

- It doesn't use the order of the runs, so it can't see a drift that is the same in both sides' runs, or tell a drift
  from a change when the runs were not alternated.
- It compares typical runs; a change in only the tail, such as a worse worst case, is not "faster" or "slower" unless
  the shift moves.
- Counts that never vary, such as allocations, are ties. All values equal on both sides is "no real difference" once
  there are enough runs (above); a count that takes few distinct values may be "can't tell" however many runs there are
  up to 20, if the ties leave the best deal too weak, and the report then says more runs won't help; a count that
  differs on every run by the same step is "faster" or "slower" if the shift is as large as above.
