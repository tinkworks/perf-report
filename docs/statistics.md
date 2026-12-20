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
medians and spreads of rules 2 and 3 are worked out as exact whole numbers (every finite `f64` is a whole number of its
lowest bit, so the sum, difference and halving of medians are exact in 128-bit integers). The answer is the same on every
machine, for every order of the files and in any unit that scales by a power of two. A number is the `f64` nearest to
what the file says, so 2% that is exact in decimal but not in binary (0.1 to 0.102) is decided on the binary values.
The medians printed are rounded to `f64` and take no part in the decision. If the values of one metric span more than
100 bits, from the top bit of the largest to the lowest bit set in any (a ratio of 1e15 between the largest and the
smallest is fine, with digits to the end of an `f64`), 128 bits do not hold them: that is exit code 2, not a guess.

A rank test says that the two sides differ, not by how much. So a difference is only named when it is also large:

## The rule

A metric is **faster** or **slower** when all three hold:

1. The exact rank test is real after the correction for the number of metrics (below), at 1 chance in 20 that any
   metric of the comparison is called real when none changed.
2. The median moved by at least **2%** of main's median (the smallest difference worth naming; if main's median is 0,
   any difference is). A change that is certain but smaller is "no real difference".
3. The median moved by more than main's own spread, the median absolute deviation of main's runs: the difference is
   larger than the noise main shows by itself.

Faster and slower mean better and worse for the direction the report gives (`better`: `lower` or `higher`).

Otherwise the metric is **no real difference**, unless the runs could not have decided, when it is **can't tell**.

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

At the fewest runs only complete separation counts, so a real but small shift is often missed. The README has how often
a 10% shift is found at 4 and at 8 runs. "No real difference" at 4 runs means no difference that is large compared
with the noise; it doesn't rule out a small one. The table is for values that are all different: a metric with many equal values can need more runs than it says.

A metric in the runs of only one side is not compared and is named in the report as `NOT COMPARED`. It does not count
in the number of metrics.

## What it doesn't do

- It doesn't use the order of the runs, so it can't see a drift that is the same in both sides' runs, or tell a drift
  from a change when the runs were not alternated.
- It compares medians; a change in only the tail, such as a worse worst case, is not "faster" or "slower" unless
  the median moves.
- Counts that never vary, such as allocations, are ties. All values equal on both sides is "no real difference" once
  there are enough runs (above); a count that takes few distinct values may be "can't tell" however many runs there are
  up to 20, if the ties leave the best deal too weak; a count that differs on every run by the same step is "faster"
  or "slower" if the median moves by the amounts above.
