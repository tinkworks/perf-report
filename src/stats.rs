//! Which differences are real. The rule and the reasons for it are in `docs/statistics.md`.
//!
//! The decision is made with whole numbers: ranks, counts of permutations, comparisons of fractions
//! by multiplying, and medians and spreads as exact whole multiples of the smallest bit of the
//! values. No random numbers and no function of the platform's maths library are used, so the
//! answer is the same on every machine. The medians and spreads that are printed are rounded to
//! `f64` and take no part in it.

use std::cmp::Ordering;

use crate::report::Better;

/// The most runs of either side. The exact test counts permutations in time that grows with the
/// cube of this.
pub(crate) const MAX_RUNS: usize = 20;
/// One chance in this many of calling a change real when there is none, for all metrics together.
pub(crate) const ALPHA_ONE_IN: u128 = 20;
/// The smallest difference of medians worth naming, as a percentage of main's median.
pub(crate) const MIN_EFFECT_PERCENT: i128 = 2;
/// The values of one metric must fit in this many bits, from the highest bit of the largest to the
/// lowest bit set in any of them, so that the exact arithmetic fits in 128 bits.
const MAX_SPAN_BITS: i32 = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Faster,
    Slower,
    NoRealDifference,
    CantTell,
}

impl Verdict {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Faster => "faster",
            Self::Slower => "slower",
            Self::NoRealDifference => "no real difference",
            Self::CantTell => "can't tell",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Summary {
    pub(crate) median: f64,
    /// Median absolute deviation from the median.
    pub(crate) spread: f64,
}

pub(crate) struct Samples<'a> {
    pub(crate) main: &'a [f64],
    pub(crate) change: &'a [f64],
    pub(crate) better: Better,
}

/// What it would take to tell, when the answer is "can't tell".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum More {
    /// This many runs of main and of the change, neither fewer than there are: the fewest in all, and of
    /// those the most even. `tied` if the count allows for the ties of these values, which can need more
    /// than values that are all different.
    Runs { main: usize, change: usize, tied: bool },
    /// More than [`MAX_RUNS`] of each, for values that are all different.
    BeyondMax,
    /// Values this tied can't decide at any number of runs up to [`MAX_RUNS`] of each: `same` of the
    /// `of` runs have one value.
    TooTied { same: usize, of: usize },
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Decision {
    pub(crate) verdict: Verdict,
    pub(crate) main: Summary,
    pub(crate) change: Summary,
    /// How much more a run of the change typically is than a run of main, in percent. For positive values,
    /// the median of the ratios of every pair; otherwise the shift as a share of main's median, if that isn't 0.
    pub(crate) percent: Option<f64>,
    /// The difference of the medians.
    pub(crate) medians: Share,
    /// The 95% interval of that difference, for this metric alone. `None` with too few runs for one.
    pub(crate) range: Option<Range>,
    /// The medians moved the other way from the verdict: the runs fall in groups that moved
    /// differently, such as a cache hit that got slower and a miss that got faster.
    pub(crate) other_way: bool,
    /// For "can't tell", what it would take to tell.
    pub(crate) more: Option<More>,
}

/// A 95% interval, from its low to its high end. For printing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Range {
    /// Of the ratio of the change to main, as the percentage more. For positive values.
    Percent(f64, f64),
    /// Of the difference, in the metric's unit. A percentage would need main's true median, which the runs don't
    /// give, and values that can be 0 or less have no ratio.
    Difference(f64, f64),
}

/// A difference as a share of main's median, kept as two whole numbers in one unit, so that values near
/// the largest `f64` have a share too. Positive is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Share {
    by: i128,
    of: i128,
}

impl Share {
    /// For printing. `None` if main's median is 0.
    pub(crate) fn percent(self) -> Option<f64> {
        #[expect(clippy::cast_precision_loss, reason = "rounded to be printed")]
        let (by, of) = (self.by as f64, self.of.abs() as f64);
        (self.of != 0).then_some(by / of * 100.0)
    }
}

/// A p-value as a fraction: `extreme` of `total` equally likely assignments are at least as extreme.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PValue {
    extreme: u128,
    total: u128,
}

impl PValue {
    fn cmp(self, other: Self) -> Ordering {
        (self.extreme * other.total).cmp(&(other.extreme * self.total))
    }

    /// Whether the p-value is at most alpha divided by `by`.
    fn within_alpha_over(self, by: usize) -> bool {
        self.extreme * ALPHA_ONE_IN * by as u128 <= self.total
    }
}

/// What the rank test says about one metric.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Test {
    /// The p-value of the runs as they are.
    p: PValue,
    /// The smallest p-value any arrangement of these same values could have, with the same number
    /// on each side: the values dealt as far apart as the ties allow. If even that is too large, no
    /// outcome of the runs could have been real.
    best: PValue,
    /// The side the change leans to: `Some(true)` if its rank sum is above the middle, `Some(false)`
    /// if below, `None` if at it.
    up: Option<bool>,
}

/// The exact two-sided permutation test on the sum of the ranks of the change's values.
/// Ties share the mean of their ranks, which is doubled to keep whole numbers.
fn rank_test(main: &[f64], change: &[f64]) -> Test {
    let n = change.len();
    let all = main.len() + n;
    let mut items: Vec<(f64, bool)> = main.iter().map(|&v| (v, false)).chain(change.iter().map(|&v| (v, true))).collect();
    items.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut scores = vec![0_usize; all];
    let mut start = 0;
    while start < all {
        let mut end = start;
        while end < all && items[end].0.total_cmp(&items[start].0).is_eq() {
            end += 1;
        }
        scores[start..end].fill(start + 1 + end);
        start = end;
    }
    let sum_all = all * (all + 1);
    let observed: usize = items.iter().zip(&scores).filter(|(item, _)| item.1).map(|(_, s)| s).sum();

    // ways[k][s]: the ways to pick k of the values with scores adding to s.
    let mut ways = vec![vec![0_u64; sum_all + 1]; n + 1];
    ways[0][0] = 1;
    let mut reach = 0;
    for (i, &score) in scores.iter().enumerate() {
        reach += score;
        for k in (1..=n.min(i + 1)).rev() {
            for s in score..=reach {
                ways[k][s] += ways[k - 1][s - score];
            }
        }
    }
    // How far a sum is from the middle, times `all`, to stay with whole numbers.
    let distance = |s: usize| (s * all).abs_diff(n * sum_all);
    // The farthest apart the values can be dealt is all of the lowest scores to one side.
    let lowest: usize = scores[..n].iter().sum();
    let highest: usize = scores[all - n..].iter().sum();
    let farthest = distance(lowest).max(distance(highest));
    let at_least = distance(observed);
    let (mut extreme, mut best, mut total) = (0, 0, 0);
    for (s, &count) in ways[n].iter().enumerate() {
        total += u128::from(count);
        if distance(s) >= at_least {
            extreme += u128::from(count);
        }
        if distance(s) >= farthest {
            best += u128::from(count);
        }
    }
    let up = match (observed * all).cmp(&(n * sum_all)) {
        Ordering::Greater => Some(true),
        Ordering::Less => Some(false),
        Ordering::Equal => None,
    };
    Test { p: PValue { extreme, total }, best: PValue { extreme: best, total }, up }
}

/// The number of ways to choose `n` of `n + m` runs.
fn choices(n: usize, m: usize) -> u128 {
    let k = n.min(m);
    (1..=k).fold(1_u128, |acc, i| acc * (n + m + 1 - i) as u128 / i as u128)
}

/// Whether `n` and `m` runs of all-different values could ever give a p-value small enough, when
/// `metrics` are compared at once. The smallest p-value there is, 2 in `choices`, is for complete
/// separation.
fn can_decide(n: usize, m: usize, metrics: usize) -> bool {
    2 * ALPHA_ONE_IN * metrics as u128 <= choices(n, m)
}

/// The fewest runs of each side that can decide when `metrics` are compared at once, or `None` if
/// that is more than [`MAX_RUNS`]. It is for values that are all different: ties can need more.
pub(crate) fn runs_needed(metrics: usize) -> Option<usize> {
    (1..=MAX_RUNS).find(|&runs| can_decide(runs, runs, metrics))
}

/// The fewest runs, `(main, change)`, that `decides` says are enough, neither side with fewer than it
/// has: the fewest in all, and of those the most even. `None` if [`MAX_RUNS`] of each are not enough.
/// Sides that are even stay so.
fn fewest_runs(main: usize, change: usize, decides: impl Fn(usize, usize) -> bool) -> Option<(usize, usize)> {
    if main == change {
        return (main..=MAX_RUNS).find(|&each| decides(each, each)).map(|each| (each, each));
    }
    let mut counts: Vec<(usize, usize)> = (main..=MAX_RUNS).flat_map(|m| (change..=MAX_RUNS).map(move |c| (m, c))).collect();
    counts.sort_by_key(|&(m, c)| (m + c, m.abs_diff(c)));
    counts.into_iter().find(|&(m, c)| decides(m, c))
}

/// [`fewest_runs`] for values that are all different.
fn more_untied(main: usize, change: usize, metrics: usize) -> More {
    fewest_runs(main, change, |m, c| can_decide(m, c, metrics)).map_or(More::BeyondMax, |(main, change)| More::Runs {
        main,
        change,
        tied: false,
    })
}

/// The smallest p-value any deal of values with these ties into `n` and the rest could have, as
/// [`Test::best`], counted without listing the deals. `groups` are the sizes of the groups of equal
/// values, in the order of the values. The most extreme deals put the `n` lowest values on one side,
/// or the `n` highest: within the group the line between them falls in, any of its members will do,
/// and every other deal is nearer the middle.
fn best_of_ties(groups: &[usize], n: usize) -> PValue {
    let all: usize = groups.iter().sum();
    // Each group's doubled mean rank, as in `rank_test`.
    let mut scores = Vec::with_capacity(groups.len());
    let mut start = 0;
    for &size in groups {
        scores.push(2 * start + 1 + size);
        start += size;
    }
    // From the lowest end: the sum of the `n` lowest scores, and the ways to choose them.
    let end = |order: &mut dyn Iterator<Item = (usize, usize)>| {
        let (mut left, mut sum, mut ways) = (n, 0, 1_u128);
        for (size, score) in order {
            let take = left.min(size);
            sum += take * score;
            ways *= choices(take, size - take);
            left -= take;
            if left == 0 {
                break;
            }
        }
        (sum, ways)
    };
    let pairs = || groups.iter().copied().zip(scores.iter().copied());
    let (low, low_ways) = end(&mut pairs());
    let (high, high_ways) = end(&mut pairs().rev());
    let sum_all = all * (all + 1);
    let distance = |s: usize| (s * all).abs_diff(n * sum_all);
    let total = choices(n, all - n);
    let extreme = match distance(low).cmp(&distance(high)) {
        Ordering::Greater => low_ways,
        Ordering::Less => high_ways,
        // Both ends as far out, or all the values equal and every deal the same.
        Ordering::Equal if low == high => total,
        Ordering::Equal => low_ways + high_ways,
    };
    PValue { extreme, total }
}

/// For "can't tell" on values that are not all equal: how many runs of each side it would take.
/// The ties of the runs are carried over to more runs in proportion: a group of equal values keeps
/// its share of the runs, and values seen once stay all different. If no number of runs up to
/// [`MAX_RUNS`] of each could decide with such ties, more runs won't help.
fn more_for_ties(main: &[f64], change: &[f64], metrics: usize) -> More {
    let mut pooled: Vec<f64> = main.iter().chain(change).copied().collect();
    pooled.sort_by(f64::total_cmp);
    let groups: Vec<usize> = pooled.chunk_by(|a, b| a.total_cmp(b).is_eq()).map(<[f64]>::len).collect();
    let untied = more_untied(main.len(), change.len(), metrics);
    if untied == More::BeyondMax || groups.iter().all(|&g| g == 1) {
        return untied;
    }
    let total = pooled.len();
    let decides = |main: usize, change: usize| {
        // Largest remainder: the groups' shares of all the runs, rounded to add up.
        let runs = main + change;
        let quotas: Vec<usize> = groups.iter().map(|&g| g * runs).collect();
        let mut sizes: Vec<usize> = quotas.iter().map(|q| q / total).collect();
        let mut by_remainder: Vec<usize> = (0..groups.len()).collect();
        by_remainder.sort_by_key(|&i| (std::cmp::Reverse(quotas[i] % total), i));
        let short = runs - sizes.iter().sum::<usize>();
        for &i in &by_remainder[..short] {
            sizes[i] += 1;
        }
        let scaled: Vec<usize> =
            groups.iter().zip(&sizes).flat_map(|(&g, &s)| if g == 1 { vec![1; s] } else { vec![s] }).filter(|&s| s > 0).collect();
        best_of_ties(&scaled, change).within_alpha_over(metrics)
    };
    match fewest_runs(main.len(), change.len(), decides) {
        Some((main, change)) => More::Runs { main, change, tied: true },
        None => More::TooTied { same: groups.iter().copied().max().unwrap_or(0), of: total },
    }
}

/// Holm's step-down: which p-values are real, with all of them tested together at alpha.
fn holm(p_values: &[PValue]) -> Vec<bool> {
    let mut order: Vec<usize> = (0..p_values.len()).collect();
    order.sort_by(|&a, &b| p_values[a].cmp(p_values[b]).then(a.cmp(&b)));
    let mut real = vec![false; p_values.len()];
    for (rank, &i) in order.iter().enumerate() {
        if !p_values[i].within_alpha_over(p_values.len() - rank) {
            break;
        }
        real[i] = true;
    }
    real
}

fn median_of_sorted(sorted: &[f64]) -> f64 {
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 { sorted[mid] } else { sorted[mid - 1] / 2.0 + sorted[mid] / 2.0 }
}

/// For printing only: the decision does not use it.
fn summarize(values: &[f64]) -> Summary {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let median = median_of_sorted(&sorted);
    // Near the largest `f64` a difference of two values may not fit: a quarter of it does.
    let scale = if sorted.iter().any(|v| v.abs() > f64::MAX / 4.0) { 0.25 } else { 1.0 };
    let mut deviations: Vec<f64> = sorted.iter().map(|v| (v * scale - median * scale).abs()).collect();
    deviations.sort_by(f64::total_cmp);
    Summary { median, spread: median_of_sorted(&deviations) / scale }
}

/// A finite `f64` as `mantissa * 2^exponent`, the mantissa odd (or zero) and signed.
fn parts(value: f64) -> (i128, i32) {
    let bits = value.to_bits();
    let (mut mantissa, mut exponent) = match i32::try_from((bits >> 52) & 0x7ff).expect("11 bits") {
        0 => (bits & ((1 << 52) - 1), -1074),
        e => ((bits & ((1 << 52) - 1)) | (1 << 52), e - 1075),
    };
    if mantissa == 0 {
        return (0, 0);
    }
    let zeros = mantissa.trailing_zeros();
    mantissa >>= zeros;
    exponent += i32::try_from(zeros).expect("at most 64");
    let signed = i128::from(mantissa);
    (if value < 0.0 { -signed } else { signed }, exponent)
}

/// Each value times 4, as a whole number of the lowest bit set in any value of the metric. Times 4,
/// so that the median and the spread, which halve, stay whole. `None` if they span more than
/// [`MAX_SPAN_BITS`] bits.
fn exact(main: &[f64], change: &[f64]) -> Option<(Vec<i128>, Vec<i128>)> {
    let all: Vec<(i128, i32)> = main.iter().chain(change).map(|&v| parts(v)).collect();
    let nonzero = || all.iter().filter(|(m, _)| *m != 0);
    let low = nonzero().map(|&(_, e)| e).min().unwrap_or(0);
    let top = nonzero().map(|&(m, e)| e + i32::try_from(128 - m.unsigned_abs().leading_zeros()).expect("fits")).max().unwrap_or(0);
    if top - low > MAX_SPAN_BITS {
        return None;
    }
    let scaled: Vec<i128> = all.iter().map(|&(m, e)| if m == 0 { 0 } else { (m << (e - low)) * 4 }).collect();
    let (a, b) = scaled.split_at(main.len());
    Some((a.to_vec(), b.to_vec()))
}

/// The median of whole numbers that are all multiples of 4, exact.
fn exact_median(values: &[i128]) -> i128 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 { sorted[mid] } else { i128::midpoint(sorted[mid - 1], sorted[mid]) }
}

/// The median of the differences of every run of the change from every run of main: the Hodges-Lehmann shift, the
/// estimate that goes with the rank test. Exact: the values are multiples of 4, so the midpoint of two differences is
/// whole.
fn exact_shift(main: &[i128], change: &[i128]) -> i128 {
    let differences: Vec<i128> = change.iter().flat_map(|c| main.iter().map(move |m| c - m)).collect();
    exact_median(&differences)
}

/// How many of the ways to deal all-different values into `n` and `m` have each number of pairs out of order
/// (the null distribution of the Mann-Whitney U): `[u]` for `u` pairs.
fn deals_by_pairs(n: usize, m: usize) -> Vec<u64> {
    let pairs = n * m;
    // ways[k][u]: the ways to deal k of the values so far to the side of n, with u pairs.
    let mut ways = vec![vec![0_u64; pairs + 1]; n + 1];
    ways[0][0] = 1;
    for i in 1..=n + m {
        for k in (1..=n.min(i)).rev() {
            // The i-th value, as the k-th of its side, has this many of the other side below it.
            let below = i - k;
            if below <= m {
                for u in below..=pairs {
                    ways[k][u] += ways[k - 1][u - below];
                }
            }
        }
    }
    ways.pop().expect("n + 1 rows")
}

/// Which of the sorted differences, or ratios, of `n` runs from `m` bound the true one with 95% confidence: this
/// many from each end, counted from 1. Between them are the values that the exact rank test wouldn't refuse at 1
/// in 20, for values that are all different; with ties the interval covers the true one more often than it says.
/// `None` when so few runs bound nothing.
fn interval_rank(n: usize, m: usize) -> Option<usize> {
    let total = choices(n, m);
    let mut tail = 0;
    // One in 40 on each side.
    let rank = deals_by_pairs(n, m).into_iter().take_while(|&ways| {
        tail += u128::from(ways);
        tail * 2 * ALPHA_ONE_IN <= total
    });
    Some(rank.count()).filter(|&rank| rank > 0)
}

fn all_positive(s: &Samples) -> bool {
    s.main.iter().chain(s.change).all(|&v| v > 0.0)
}

/// What [`Decision::range`] is.
fn range(s: &Samples) -> Option<Range> {
    range_at(s, interval_rank(s.main.len(), s.change.len())?)
}

/// The same, from the `rank`-th pair of each end.
fn range_at(s: &Samples, rank: usize) -> Option<Range> {
    let ends = |pair: fn(f64, f64) -> f64| {
        let all = pairs(s, pair);
        (all[rank - 1], all[all.len() - rank])
    };
    if all_positive(s) {
        let (low, high) = ends(|main, change| change / main);
        return Some(Range::Percent((low - 1.0) * 100.0, (high - 1.0) * 100.0));
    }
    let (low, high) = ends(|main, change| change - main);
    // Near the largest `f64` a difference may have none.
    (low.is_finite() && high.is_finite()).then_some(Range::Difference(low, high))
}

/// `pair` of every run of main and every run of the change, sorted.
fn pairs(s: &Samples, pair: fn(f64, f64) -> f64) -> Vec<f64> {
    let mut all: Vec<f64> = s.main.iter().flat_map(|&main| s.change.iter().map(move |&change| pair(main, change))).collect();
    all.sort_by(f64::total_cmp);
    all
}

/// Whether the 95% interval lies within `percent` either way, so that a larger change is ruled out. Decided with
/// whole numbers: an end of the interval is over a limit when enough pairs are. Values that aren't all positive are held
/// against that percentage of main's median. `false` if the values can't be compared exactly.
pub(crate) fn rules_out_more_than(s: &Samples, percent: u8) -> bool {
    let (Some((main, change)), Some(rank)) = (exact(s.main, s.change), interval_rank(s.main.len(), s.change.len())) else {
        return false;
    };
    let limit = i128::from(percent);
    let median = exact_median(&main).abs();
    let positive = all_positive(s);
    let over = |up: bool| {
        let sign = if up { 1 } else { -1 };
        main.iter()
            .flat_map(|&m| change.iter().map(move |&c| (m, c)))
            // The values fit in MAX_SPAN_BITS and a few bits, which leaves room for a percentage.
            .filter(|&(m, c)| (c - m) * sign * 100 > limit * if positive { m } else { median })
            .count()
    };
    over(true) < rank && over(false) < rank
}

/// Whether the shift of [`exact_shift`] is a difference worth naming and larger than main's own
/// noise: at least [`MIN_EFFECT_PERCENT`] of main's median, and more than main's median absolute
/// deviation. All in the exact whole numbers of [`exact`]. Returns the direction too: positive is
/// up.
fn moved(main: &[i128], change: &[i128]) -> Option<bool> {
    let main_median = exact_median(main);
    let shift = exact_shift(main, change);
    let deviations: Vec<i128> = main.iter().map(|v| (v - main_median).abs()).collect();
    let spread = exact_median(&deviations);
    let worth_naming = shift.abs() * 100 >= MIN_EFFECT_PERCENT * main_median.abs();
    (worth_naming && shift.abs() > spread).then_some(shift > 0)
}

/// Decides every metric of `samples` together. Each side of each metric has between 1 and
/// [`MAX_RUNS`] values, all finite. `Err` has the position of the first metric whose values span
/// more than [`MAX_SPAN_BITS`] bits, which can't be decided exactly.
pub(crate) fn decide(samples: &[Samples]) -> Result<Vec<Decision>, usize> {
    let tests: Vec<Test> = samples.iter().map(|s| rank_test(s.main, s.change)).collect();
    let p_values: Vec<PValue> = tests.iter().map(|t| t.p).collect();
    let real = holm(&p_values);
    let mut decisions = Vec::new();
    for (i, ((s, test), real)) in samples.iter().zip(&tests).zip(real).enumerate() {
        let (main, change) = exact(s.main, s.change).ok_or(i)?;
        // The direction is the rank test's. The shift can't lean the other way from the rank sum (at least
        // half the pairs lean the way the shift does), and if it ever did, nothing is named.
        let up = if real { moved(&main, &change).filter(|&up| Some(up) == test.up) } else { None };
        let all_equal = s.main.iter().chain(s.change).all(|v| v.total_cmp(&s.main[0]).is_eq());
        let could_decide = if all_equal {
            // Nothing to rank: every run is the same number. That is no difference, once there are
            // as many runs as would be needed to tell a difference of different numbers.
            can_decide(s.main.len(), s.change.len(), samples.len())
        } else {
            test.best.within_alpha_over(samples.len())
        };
        let verdict = match up {
            Some(up) if up == (s.better == Better::Higher) => Verdict::Faster,
            Some(_) => Verdict::Slower,
            None if real || could_decide => Verdict::NoRealDifference,
            None => Verdict::CantTell,
        };
        let main_median = exact_median(&main);
        let median_shift = exact_median(&change) - main_median;
        let other_way = up.is_some_and(|up| median_shift != 0 && (median_shift > 0) != up);
        let more = (verdict == Verdict::CantTell).then(|| {
            if all_equal {
                more_untied(s.main.len(), s.change.len(), samples.len())
            } else {
                more_for_ties(s.main, s.change, samples.len())
            }
        });
        let share = |by: i128| Share { by, of: main_median };
        let percent = if all_positive(s) {
            Some((median_of_sorted(&pairs(s, |main, change| change / main)) - 1.0) * 100.0)
        } else {
            share(exact_shift(&main, &change)).percent()
        };
        decisions.push(Decision {
            verdict,
            main: summarize(s.main),
            change: summarize(s.change),
            percent,
            medians: share(median_shift),
            range: range(s),
            other_way,
            more,
        });
    }
    Ok(decisions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(main: &[f64], change: &[f64]) -> Verdict {
        decide(&[Samples { main, change, better: Better::Lower }]).expect("exact")[0].verdict
    }

    #[test]
    fn counts_the_permutations_exactly() {
        // Three against three, completely apart: 2 of the 20 ways are this extreme.
        let p = rank_test(&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0]).p;
        assert_eq!((p.extreme, p.total), (2, 20));
        // Interleaved: 14 of the 20 ways have a rank sum as far from the middle or further.
        let p = rank_test(&[1.0, 3.0, 5.0], &[2.0, 4.0, 6.0]).p;
        assert_eq!((p.extreme, p.total), (14, 20));
        let p = rank_test(&[1.0, 2.0, 3.0, 4.0], &[5.0, 6.0, 7.0, 8.0]).p;
        assert_eq!((p.extreme, p.total), (2, 70));
    }

    #[test]
    fn all_equal_values_are_all_equally_extreme() {
        let p = rank_test(&[5.0; 4], &[5.0; 4]).p;
        assert_eq!((p.extreme, p.total), (70, 70));
    }

    #[test]
    fn ties_share_ranks() {
        let with_ties = rank_test(&[1.0, 1.0, 2.0, 2.0], &[2.0, 3.0, 3.0, 3.0]).p;
        assert_eq!(with_ties.total, 70);
        assert!(with_ties.extreme < 70);
        // The same values nudged apart are no more extreme than the tied ones are.
        let apart = rank_test(&[1.0, 1.1, 2.0, 2.1], &[2.2, 3.0, 3.1, 3.2]).p;
        assert!(apart.extreme <= with_ties.extreme);
    }

    #[test]
    fn ties_that_allow_no_decision_can_not_tell() {
        // Complete separation is impossible: 10 of 70 deals are as extreme as the best one.
        let test = rank_test(&[100.0; 4], &[100.0, 200.0, 200.0, 200.0]);
        assert_eq!((test.best.extreme, test.best.total), (10, 70));
        assert_eq!(one(&[100.0; 4], &[100.0, 200.0, 200.0, 200.0]), Verdict::CantTell);
        assert_eq!(one(&[100.0, 200.0, 200.0, 200.0], &[100.0; 4]), Verdict::CantTell);
        // Two values only, but enough apart for one side to hold all of one of them: it can decide.
        assert_eq!(one(&[100.0; 4], &[200.0; 4]), Verdict::Slower);
        assert_eq!(one(&[100.0; 4], &[100.0, 100.0, 200.0, 200.0]), Verdict::CantTell);
    }

    #[test]
    fn values_that_are_all_equal_are_no_difference_with_enough_runs() {
        assert_eq!(one(&[7.0; 4], &[7.0; 4]), Verdict::NoRealDifference);
        assert_eq!(one(&[7.0; 5], &[7.0; 4]), Verdict::NoRealDifference);
        assert_eq!(one(&[7.0; 3], &[7.0; 3]), Verdict::CantTell);
        assert_eq!(one(&[7.0; 3], &[7.0; 5]), Verdict::NoRealDifference);
    }

    /// Twice the mean rank of each value, counting ties as half.
    fn ranks2(values: &[f64]) -> Vec<usize> {
        let below = |v: &f64| values.iter().filter(|w| w.total_cmp(v).is_lt()).count();
        let equal = |v: &f64| values.iter().filter(|w| w.total_cmp(v).is_eq()).count();
        values.iter().map(|v| 2 * below(v) + equal(v) + 1).collect()
    }

    /// All multisets of `size` values from `alphabet`, as sorted lists.
    fn multisets(alphabet: &[f64], size: usize) -> Vec<Vec<f64>> {
        if size == 0 {
            return vec![Vec::new()];
        }
        let mut out = Vec::new();
        for (i, &v) in alphabet.iter().enumerate() {
            for rest in multisets(&alphabet[i..], size - 1) {
                out.push(std::iter::once(v).chain(rest).collect());
            }
        }
        out
    }

    /// Whether some way of dealing the same values into the same sizes has a p-value of at most
    /// 1 in 20, found by trying every way, and for each every way again.
    fn some_deal_is_significant(main: &[f64], change: &[f64]) -> bool {
        let values: Vec<f64> = main.iter().chain(change).copied().collect();
        let (all, n) = (values.len(), change.len());
        let ranks = ranks2(&values);
        let middle = n * all * (all + 1);
        // How far from the middle each way of dealing the values is.
        let far: Vec<usize> = (0_u32..(1 << all))
            .filter(|mask| mask.count_ones() as usize == n)
            .map(|mask| (0..all).filter(|i| mask >> i & 1 == 1).map(|i| ranks[i]).sum::<usize>() * all)
            .map(|scaled| scaled.abs_diff(middle))
            .collect();
        far.iter().any(|&f| far.iter().filter(|&&g| g >= f).count() as u128 * ALPHA_ONE_IN <= far.len() as u128)
    }

    /// "No real difference" is only said when some outcome of the same values could have been
    /// real, and "can't tell" only when none could. Every small case, ties included.
    fn check_every_case(alphabet: &[f64], largest: usize) {
        for n in 1..=largest {
            for m in 1..=largest {
                for main in multisets(alphabet, n) {
                    for change in multisets(alphabet, m) {
                        if main.iter().chain(&change).all(|v| v.total_cmp(&main[0]).is_eq()) {
                            continue;
                        }
                        let could = some_deal_is_significant(&main, &change);
                        let verdict = one(&main, &change);
                        assert_eq!(verdict == Verdict::CantTell, !could, "{main:?} {change:?} {verdict:?}");
                    }
                }
            }
        }
    }

    /// The direction named and the shift both agree with the side the rank sum leans to, and the
    /// best p-value counted without listing the deals is the one listed. Every small case.
    fn check_direction_and_best(alphabet: &[f64], largest: usize) {
        for n in 1..=largest {
            for m in 1..=largest {
                for main in multisets(alphabet, n) {
                    for change in multisets(alphabet, m) {
                        let test = rank_test(&main, &change);
                        let (a, b) = exact(&main, &change).expect("fits");
                        let shift = exact_shift(&a, &b);
                        let leans = (shift != 0).then_some(shift > 0);
                        assert!(leans.is_none() || test.up.is_none() || leans == test.up, "{main:?} {change:?}");
                        match one(&main, &change) {
                            Verdict::Slower => assert_eq!(test.up, Some(true), "{main:?} {change:?}"),
                            Verdict::Faster => assert_eq!(test.up, Some(false), "{main:?} {change:?}"),
                            _ => {}
                        }
                        let mut pooled: Vec<f64> = main.iter().chain(&change).copied().collect();
                        pooled.sort_by(f64::total_cmp);
                        let groups: Vec<usize> = pooled.chunk_by(|x, y| x.total_cmp(y).is_eq()).map(<[f64]>::len).collect();
                        assert_eq!(best_of_ties(&groups, m), test.best, "{main:?} {change:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_direction_is_the_rank_tests_and_the_best_deal_is_counted_exactly() {
        check_direction_and_best(&[100.0, 150.0, 200.0], 4);
        check_direction_and_best(&[90.0, 100.0, 103.0, 200.0], 3);
        check_direction_and_best(&[100.0, 200.0], 6);
    }

    /// Issue #12: the hit got 3% slower and the miss much faster. The rank test says lower; it was
    /// called slower, by the medians.
    #[test]
    fn issue_12_two_modes_that_move_apart_are_named_the_way_the_rank_test_leans() {
        let main: Vec<f64> = [100.0; 11].into_iter().chain([200.0; 9]).collect();
        let change: Vec<f64> = [103.0; 11].into_iter().chain([90.0; 9]).collect();
        let test = rank_test(&main, &change);
        assert!(test.p.within_alpha_over(1), "{:?}", test.p);
        assert_eq!(test.up, Some(false));
        let d = decide(&[Samples { main: &main, change: &change, better: Better::Lower }]).expect("exact")[0];
        assert_eq!(d.verdict, Verdict::Faster);
        // The median of the 400 differences is 90 - 100: the change is 10 lower than main's median of 100.
        assert!(d.percent.is_some_and(|p| (p + 10.0).abs() < 1e-9), "{d:?}");
        assert!(d.other_way, "the medians went up by 3");
        // Higher is better: the same runs are slower, never faster.
        let higher = decide(&[Samples { main: &main, change: &change, better: Better::Higher }]).expect("exact")[0];
        assert_eq!(higher.verdict, Verdict::Slower);
    }

    /// Issue #13: 20 runs against 20 with one run different can never decide. It asked for 4 runs.
    #[test]
    fn issue_13_values_too_tied_to_decide_at_any_number_of_runs_say_so() {
        let main: Vec<f64> = [100.0; 19].into_iter().chain([1000.0]).collect();
        let change = [100.0; 20];
        let d = decide(&[Samples { main: &main, change: &change, better: Better::Lower }]).expect("exact")[0];
        assert_eq!(d.verdict, Verdict::CantTell);
        assert_eq!(d.more, Some(More::TooTied { same: 39, of: 40 }));
        // The same share at 5 runs is no better at 20.
        let few: Vec<f64> = [100.0; 4].into_iter().chain([1000.0]).collect();
        assert_eq!(more_for_ties(&few, &[100.0; 5], 1), More::TooTied { same: 9, of: 10 });
    }

    #[test]
    fn ties_that_more_runs_can_break_name_a_count_not_yet_reached() {
        // Three of eight runs at 200: at 5 of each, four of the ten are 200 and the change can hold
        // them all with one 100, as docs/statistics.md says.
        assert_eq!(more_for_ties(&[100.0; 4], &[100.0, 200.0, 200.0, 200.0], 1), More::Runs { main: 5, change: 5, tied: true });
        // Without ties it is the count for values that are all different.
        assert_eq!(more_for_ties(&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0], 1), More::Runs { main: 4, change: 4, tied: false });
        assert_eq!(more_for_ties(&[1.0, 2.0, 3.0], &[4.0, 5.0, 6.0], usize::MAX / 1_000), More::BeyondMax);
        // Every value equal is a rule of its own: enough runs of each, not "too tied".
        let d = decide(&[Samples { main: &[7.0; 3], change: &[7.0; 3], better: Better::Lower }]).expect("exact")[0];
        assert_eq!(d.more, Some(More::Runs { main: 4, change: 4, tied: false }));
    }

    /// Issue #17: 1 run against 20 was told "at least 4 runs of each". One more of the one is enough.
    #[test]
    fn issue_17_uneven_runs_name_what_each_side_needs() {
        let twenty: Vec<f64> = (0..20).map(|i| 100.0 + f64::from(i)).collect();
        assert_eq!(more_for_ties(&[1.0], &twenty, 1), More::Runs { main: 2, change: 20, tied: false });
        assert_eq!(more_for_ties(&twenty, &[1.0], 1), More::Runs { main: 20, change: 2, tied: false });
        assert_eq!(more_for_ties(&[1.0], &[2.0, 3.0, 4.0], 1), More::Runs { main: 4, change: 4, tied: false });
        // All equal, and tied.
        let d = decide(&[Samples { main: &[7.0], change: &[7.0; 20], better: Better::Lower }]).expect("exact")[0];
        assert_eq!(d.more, Some(More::Runs { main: 2, change: 20, tied: false }));
        let More::Runs { main, change, tied: true } = more_for_ties(&[100.0; 2], &[100.0, 200.0, 200.0, 200.0, 200.0], 1) else {
            panic!("a count for ties");
        };
        assert!(main >= 2 && change >= 5 && main + change > 7, "{main} {change}");
        // What is named is enough, and no smaller count in all is.
        for (n, m) in [(1, 20), (1, 3), (2, 7), (3, 4), (5, 2)] {
            for metrics in [1, 3, 40] {
                let More::Runs { main, change, .. } = more_untied(n, m, metrics) else { panic!("a count") };
                assert!(can_decide(main, change, metrics) && main >= n && change >= m);
                let fewer = (n..=MAX_RUNS).flat_map(|a| (m..=MAX_RUNS).map(move |b| (a, b))).filter(|(a, b)| a + b < main + change);
                assert!(fewer.into_iter().all(|(a, b)| !can_decide(a, b, metrics)), "{n} {m} {metrics}");
            }
        }
    }

    /// Issue #17: values near the largest `f64` printed `inf%`.
    #[test]
    fn issue_17_values_near_the_largest_have_a_share_and_a_spread() {
        let (main, change) = ([-1.6e308, -1.5e308, -1.6e308, -1.5e308, -1.6e308], [1.6e308; 5]);
        let d = decide(&[Samples { main: &main, change: &change, better: Better::Higher }]).expect("exact")[0];
        assert_eq!(d.percent.map(f64::round), Some(200.0));
        assert_eq!(d.range, None, "the difference has no `f64`");
        assert_eq!(d.medians.percent().map(f64::round), Some(200.0));
        let s = summarize(&[-1.7e308, -1.7e308, 1.7e308, 1.7e308, 1.0e308]);
        assert!(s.spread.is_finite() && s.median.is_finite(), "{s:?}");
    }

    /// The interval's ranks, against the published table of the two-sided 5% critical values of U: the rank
    /// is one more than the critical value.
    #[test]
    fn the_interval_has_the_ranks_of_the_published_table() {
        assert_eq!(interval_rank(3, 3), None);
        for ((n, m), critical) in [((4, 4), 0), ((5, 5), 2), ((6, 6), 5), ((8, 8), 13), ((10, 10), 23), ((20, 20), 127), ((5, 8), 6)] {
            assert_eq!(interval_rank(n, m), Some(critical + 1), "{n} {m}");
            assert_eq!(interval_rank(m, n), Some(critical + 1), "{m} {n}");
        }
    }

    /// The interval leaves out 0 exactly when the rank test, for one metric without ties, is real.
    #[test]
    fn the_interval_and_the_rank_test_agree() {
        let mut rng = Rng(6);
        for _ in 0..500 {
            let (main, change) = (sample(&mut rng, Noise::Normal, 1.0, 6), sample(&mut rng, Noise::Normal, 1.04, 7));
            let d = decide(&[Samples { main: &main, change: &change, better: Better::Lower }]).expect("exact")[0];
            let Some(Range::Percent(low, high)) = d.range else { panic!("a range: {d:?}") };
            assert_eq!(low > 0.0 || high < 0.0, rank_test(&main, &change).p.within_alpha_over(1), "{main:?} {change:?}");
            assert!(d.percent.is_some_and(|p| low <= p && p <= high), "{d:?}");
        }
    }

    #[test]
    fn both_ends_of_the_range_must_be_within_the_limit() {
        let within = |main: &[f64], change: &[f64]| rules_out_more_than(&Samples { main, change, better: Better::Lower }, 5);
        let main = [100.0; 4];
        // With 4 runs of each the ends are the least and the greatest of the pairs.
        assert!(within(&main, &[95.0, 100.0, 100.0, 105.0]), "exactly 5% is within");
        assert!(!within(&main, &[99.0, 100.0, 100.0, 106.0]), "the high end is not");
        assert!(!within(&main, &[94.0, 100.0, 100.0, 101.0]), "the low end is not");
        assert!(!within(&[100.0; 3], &[100.0; 3]), "too few runs bound nothing");
        // With a 0 there is no ratio.
        assert!(within(&[0.0; 4], &[0.0; 4]) && !within(&[0.0; 4], &[0.0, 0.0, 0.0, 1.0]));
        let range = |main: &[f64], change: &[f64]| range(&Samples { main, change, better: Better::Lower });
        assert_eq!(range(&[0.0; 4], &[0.0, 0.0, 0.0, 1.0]), Some(Range::Difference(0.0, 1.0)));
        assert_eq!(range(&main, &[50.0, 100.0, 100.0, 200.0]), Some(Range::Percent(-50.0, 100.0)));
    }

    /// Equal builds on a machine whose speed swings by 15% either way in a fixed rhythm, main and the change in turn. The
    /// rank test counts on any deal of the runs being as likely as any other, which such noise isn't. With the first of
    /// each round chosen by chance no rhythm makes one side slow for good; with a known order some rhythm always does.
    #[test]
    fn rates_of_calling_a_rhythm_real() {
        let mut rng = Rng(10);
        // 20 runs take too long without `--release`.
        for &runs in if cfg!(debug_assertions) { &[8][..] } else { &[8, 20] } {
            let mut most = 0;
            // In runs, times 10.
            for rhythm in [20, 25, 30, 33, 40, 43, 60, 80, 160] {
                let mut called = 0;
                for _ in 0..TRIALS / 4 {
                    let start = rng.uniform();
                    let mut speed = |at: usize| {
                        let turns = start + f64::from(u32::try_from(at * 10).expect("few")) / f64::from(rhythm);
                        let swing = 4.0 * (turns.fract() - 0.5).abs() - 1.0;
                        100.0 + 15.0 * swing + rng.normal()
                    };
                    let mut first = Vec::new();
                    let mut second = Vec::new();
                    for round in 0..runs {
                        first.push(speed(2 * round));
                        second.push(speed(2 * round + 1));
                    }
                    for (a, b) in first.iter_mut().zip(&mut second) {
                        if rng.uniform() < 0.5 {
                            std::mem::swap(a, b);
                        }
                    }
                    called += usize::from(matches!(one(&first, &second), Verdict::Faster | Verdict::Slower));
                }
                eprintln!(
                    "rates of a rhythm of {:.1} runs, {runs} runs of each: called real {called} of {}",
                    f64::from(rhythm) / 10.0,
                    TRIALS / 4
                );
                most = most.max(called);
            }
            assert!(!at_least_percent(most, TRIALS / 4, 20), "{runs}: {most}");
        }
    }

    /// How often the printed range has the true typical ratio in it: the median of the ratios of all the runs there
    /// could be. When the change multiplies every run, noise and all, that is the rank test's own level, 95% or a
    /// little over. When it moves the runs and their noise stays as wide, it is near that. How large the noise is
    /// makes no difference to the first: it is the same factor on both sides of every comparison.
    #[test]
    fn rates_of_the_range_having_the_true_change() {
        for noise in [Noise::Normal, Noise::Skewed] {
            for ratio in [0.5, 1.1, 2.0, 4.0] {
                let mut rng = Rng(9);
                let mut run = |center: f64, scale: f64| center + (draw(&mut rng, noise, 1.0) - 100.0) * scale;
                let mut ratios: Vec<f64> = (0..50_001).map(|_| run(100.0 * ratio, 1.0) / run(100.0, 1.0)).collect();
                ratios.sort_by(f64::total_cmp);
                let typical = median_of_sorted(&ratios);
                for runs in [4, 8, 20] {
                    let rank = interval_rank(runs, runs).expect("enough runs");
                    let (mut multiplied, mut moved) = (0, 0);
                    for _ in 0..TRIALS {
                        let main: Vec<f64> = (0..runs).map(|_| run(100.0, 1.0)).collect();
                        let mut covers = |scale: f64, truth: f64| {
                            let change: Vec<f64> = (0..runs).map(|_| run(100.0 * ratio, scale)).collect();
                            let range = range_at(&Samples { main: &main, change: &change, better: Better::Lower }, rank);
                            matches!(range, Some(Range::Percent(low, high)) if (low..=high).contains(&((truth - 1.0) * 100.0)))
                        };
                        multiplied += usize::from(covers(ratio, ratio));
                        moved += usize::from(covers(1.0, typical));
                    }
                    eprintln!("rates of the range, {noise:?}, {ratio} times, {runs} runs: {multiplied} and {moved} of {TRIALS}");
                    assert!(at_most_the_tests_level(TRIALS - multiplied, TRIALS, runs), "{noise:?} {ratio} {runs}: {multiplied}");
                    assert!(at_least_percent(moved, TRIALS, 90), "{noise:?} {ratio} {runs}: {moved}");
                }
            }
        }
    }

    #[test]
    fn can_not_tell_exactly_when_no_deal_of_the_values_could_be_real() {
        check_every_case(&[100.0, 150.0, 200.0], 4);
        check_every_case(&[100.0, 200.0], 5);
    }

    #[test]
    fn the_size_of_a_change_is_decided_exactly() {
        let main = [100.0, 100.0, 100.0, 100.0, 100.0, 100.0];
        // 2% of 100 is 2, exactly: that is named, a bit less is not. The spread of main is 0.
        assert_eq!(one(&main, &[102.0; 6]), Verdict::Slower);
        assert_eq!(one(&main, &[101.999_999_999_999_99; 6]), Verdict::NoRealDifference);
        // The same in the other unit: scaling by a power of two changes nothing.
        let (big, small) = (main.map(|v| v * 1024.0), 102.0 * 1024.0);
        assert_eq!(one(&big, &[small; 6]), Verdict::Slower);
        // The shift must also be more than main's spread.
        // Median 100, spread 10: 111 is more, 110 is not more, 109 is less.
        let noisy = [90.0, 110.0, 90.0, 110.0, 90.0, 110.0];
        let up = |change: f64| {
            let (main, change) = exact(&noisy, &[change; 6]).expect("fits");
            moved(&main, &change)
        };
        assert_eq!((up(111.0), up(110.0), up(109.0), up(89.0)), (Some(true), None, None, Some(false)));
    }

    #[test]
    fn values_too_far_apart_in_size_are_not_decided() {
        let wide = [1e-300, 1e300, 1e-300, 1e300];
        assert!(decide(&[Samples { main: &wide, change: &wide, better: Better::Lower }]).is_err());
        let huge = [1e300; 4];
        assert!(decide(&[Samples { main: &huge, change: &huge, better: Better::Lower }]).is_ok());
    }

    #[test]
    fn the_runs_needed_grow_with_the_metrics() {
        assert_eq!(runs_needed(1), Some(4));
        assert_eq!(runs_needed(10), Some(6));
        assert_eq!(runs_needed(1000), Some(9));
        assert_eq!(runs_needed(usize::MAX / 1_000), None);
        assert!(!can_decide(3, 3, 1));
        assert!(can_decide(3, 5, 1));
        assert!(can_decide(4, 4, 1));
        assert!(!can_decide(1, 20, 1));
    }

    #[test]
    fn too_few_runs_can_not_tell_however_large_the_difference() {
        assert_eq!(one(&[1.0, 1.0, 1.0], &[100.0, 100.0, 100.0]), Verdict::CantTell);
        assert_eq!(one(&[1.0], &[1.0]), Verdict::CantTell);
        // And the same few runs with no difference at all are not "no real difference" either.
        assert_eq!(one(&[1.0, 1.0, 1.0], &[1.0, 1.0, 1.0]), Verdict::CantTell);
    }

    #[test]
    fn enough_runs_say_faster_slower_or_no_difference() {
        let main = [100.0, 101.0, 99.0, 100.5, 99.5];
        assert_eq!(one(&main, &[89.0, 90.0, 88.0, 90.5, 89.5]), Verdict::Faster);
        assert_eq!(one(&main, &[110.0, 111.0, 109.0, 110.5, 109.5]), Verdict::Slower);
        assert_eq!(one(&main, &[100.2, 99.0, 101.0, 99.8, 100.4]), Verdict::NoRealDifference);
    }

    #[test]
    fn higher_is_better_flips_the_names() {
        let main = [100.0, 101.0, 99.0, 100.5, 99.5];
        let up = [110.0, 111.0, 109.0, 110.5, 109.5];
        let d = decide(&[Samples { main: &main, change: &up, better: Better::Higher }]).expect("exact");
        assert_eq!(d[0].verdict, Verdict::Faster);
    }

    #[test]
    fn a_difference_too_small_to_name_is_none() {
        let main = [100.0, 100.1, 99.9, 100.05, 99.95];
        let change = [100.5, 100.6, 100.4, 100.55, 100.45];
        assert_eq!(one(&main, &change), Verdict::NoRealDifference);
    }

    #[test]
    fn a_zero_median_has_no_percentage() {
        assert_eq!(one(&[0.0; 5], &[1.0; 5]), Verdict::Slower);
        assert_eq!(one(&[0.0; 5], &[0.0; 5]), Verdict::NoRealDifference);
    }

    #[test]
    fn many_metrics_need_more_runs_before_any_is_decided() {
        let main = [1.0, 1.0, 1.0, 1.0];
        let change = [9.0, 9.0, 9.0, 9.0];
        let sample = || Samples { main: &main, change: &change, better: Better::Lower };
        assert_eq!(decide(&[sample()]).expect("exact")[0].verdict, Verdict::Slower);
        let many: Vec<Samples> = (0..3).map(|_| sample()).collect();
        assert!(decide(&many).expect("exact").iter().all(|d| d.verdict == Verdict::CantTell));
    }

    #[test]
    fn holm_keeps_a_strong_metric_among_weak_ones() {
        let p = |(extreme, total)| PValue { extreme, total };
        // Alpha is 1 in 20: over three metrics 1 in 60, over two 1 in 40, alone 1 in 20.
        assert_eq!(holm(&[p((2, 252)), p((100, 252)), p((200, 252))]), [true, false, false]);
        assert_eq!(holm(&[p((5, 252)), p((100, 252)), p((200, 252))]), [false, false, false]);
        assert_eq!(holm(&[p((5, 252)), p((6, 252)), p((200, 252))]), [false, false, false]);
        assert_eq!(holm(&[p((1, 252)), p((100, 252))]), [true, false]);
        // The second is judged against 1 in 20 once the first is real.
        assert_eq!(holm(&[p((1, 1000)), p((40, 1000))]), [true, true]);
        assert_eq!(holm(&[p((1, 1000)), p((60, 1000))]), [true, false]);
    }

    #[test]
    fn the_median_and_spread_are_robust() {
        let s = summarize(&[1.0, 2.0, 3.0, 4.0, 1000.0]);
        assert_eq!((s.median.to_bits(), s.spread.to_bits()), (3.0_f64.to_bits(), 1.0_f64.to_bits()));
        let s = summarize(&[1.0, 2.0, 3.0, 4.0]);
        assert_eq!(s.median.to_bits(), 2.5_f64.to_bits());
    }

    #[test]
    fn same_answer_with_the_values_in_any_order() {
        let a = [100.0, 130.0, 99.0, 100.5, 99.5, 101.0];
        let b = [120.0, 121.0, 119.0, 150.0, 119.5, 120.5];
        let mut a2 = a;
        let mut b2 = b;
        a2.reverse();
        b2.reverse();
        assert_eq!(one(&a, &b), one(&a2, &b2));
    }

    /// A fixed random generator: the tests below give the same numbers on every machine. It uses
    /// only whole numbers, `+`, `-`, `*` and `/`.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            // SplitMix64.
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn uniform(&mut self) -> f64 {
            f64::from(u32::try_from(self.next() >> 32).expect("32 bits")) / 4_294_967_296.0
        }

        /// Mean 0, variance 1, near enough: twelve uniforms added.
        fn normal(&mut self) -> f64 {
            (0..12).map(|_| self.uniform()).sum::<f64>() - 6.0
        }
    }

    /// Issue #12 drawn at random: main is a cache hit at 100 or a miss at 200, the change hits at 103
    /// and misses at 90. The change is lower in 70% of pairs and its mean falls; its median rises.
    /// It is called slower no more often than the rank test errs that way, and with no change the
    /// two modes are not called real more than 1 in 20.
    #[test]
    fn rates_when_two_modes_move_apart() {
        let mut rng = Rng(5);
        let mut mode = |hit: f64, miss: f64| if rng.uniform() < 0.55 { hit } else { miss } * (1.0 + 0.005 * rng.normal());
        let (trials, runs) = (1000, 12);
        let (mut slower, mut faster, mut false_calls) = (0, 0, 0);
        for _ in 0..trials {
            let main: Vec<f64> = (0..runs).map(|_| mode(100.0, 200.0)).collect();
            let change: Vec<f64> = (0..runs).map(|_| mode(103.0, 90.0)).collect();
            let same: Vec<f64> = (0..runs).map(|_| mode(100.0, 200.0)).collect();
            match one(&main, &change) {
                Verdict::Slower => slower += 1,
                Verdict::Faster => faster += 1,
                _ => {}
            }
            false_calls += usize::from(matches!(one(&main, &same), Verdict::Faster | Verdict::Slower));
        }
        eprintln!(
            "rates two modes apart, {runs} runs: called slower {slower}/{trials}, faster {faster}/{trials}; no change called real {false_calls}/{trials}"
        );
        // Slower only when the runs drawn really do rank higher, which a test at 1 in 20 allows 1 in 40
        // times each way.
        assert!(at_most_one_in(slower, trials, 40), "{slower}");
        assert!(at_least_percent(faster, trials, 30), "{faster}");
        assert!(at_most_one_in(false_calls, trials, 20), "{false_calls}");
    }

    #[derive(Clone, Copy, Debug)]
    enum Noise {
        Normal,
        /// A normal squared: long tail to the slow side, like most times.
        Skewed,
        /// Two modes, as a machine that runs at one of two speeds.
        TwoPeaked,
        /// Normal, and one run in ten takes ten times the noise longer.
        Outliers,
        /// Heavy tails both ways: Student's t with 3 degrees of freedom. (Background load only slows runs;
        /// `Skewed` and `Outliers` are nearer to that.)
        HeavyTails,
        /// Tails as heavy as they come: Cauchy, Student's t with 1 degree of freedom, which has no mean.
        Cauchy,
    }

    /// The kinds of noise a 10% shift is found in at least 80 times in 100 with 8 runs each.
    const NOISES: [Noise; 5] = [Noise::Normal, Noise::Skewed, Noise::TwoPeaked, Noise::Outliers, Noise::HeavyTails];
    /// A run of heavy-tailed noise is at most this many times the noise from 100 (a time 90% off),
    /// so every value is positive.
    const TAIL: f64 = 30.0;
    /// The noise's scale, 3% of the value of 100: what a draw is multiplied by. It is the standard deviation
    /// of the normal kind only; the others are wider, and Cauchy has none.
    const NOISE: f64 = 3.0;

    fn draw(rng: &mut Rng, noise: Noise, scale: f64) -> f64 {
        let z = match noise {
            Noise::Normal => rng.normal(),
            Noise::Skewed => {
                let n = rng.normal();
                (n * n - 1.0) / 1.4
            }
            Noise::TwoPeaked => (if rng.uniform() < 0.5 { -1.5 } else { 1.5 }) + 0.5 * rng.normal(),
            Noise::Outliers => rng.normal() + if rng.uniform() < 0.1 { 10.0 } else { 0.0 },
            // `sqrt` is rounded correctly, like `/`, so these too are the same on every machine.
            Noise::HeavyTails => {
                let (a, b, c) = (rng.normal(), rng.normal(), rng.normal());
                (rng.normal() / ((a * a + b * b + c * c) / 3.0).sqrt()).clamp(-TAIL, TAIL)
            }
            Noise::Cauchy => {
                // The ratio of two normals.
                let d = rng.normal();
                if d == 0.0 { TAIL } else { (rng.normal() / d).clamp(-TAIL, TAIL) }
            }
        };
        (100.0 + NOISE * z) * scale
    }

    fn sample(rng: &mut Rng, noise: Noise, scale: f64, runs: usize) -> Vec<f64> {
        (0..runs).map(|_| draw(rng, noise, scale)).collect()
    }

    /// The numbers in the README are from `--release`. A debug build, as CI's, would take 4 times as long.
    const TRIALS: usize = if cfg!(debug_assertions) { 1000 } else { 4000 };
    const RUNS: usize = 8;
    const SHIFT: f64 = 1.10;

    /// Whether `count` of `trials` is a rate of at most 1 in `one_in`, to within three standard errors
    /// of measuring it: the rate is guaranteed by the test, the margin is for the measurement.
    fn at_most_one_in(count: usize, trials: usize, one_in: usize) -> bool {
        count <= trials / one_in + 3 * (trials * (one_in - 1) / (one_in * one_in)).isqrt()
    }

    /// The same against the rank test's own level with `runs` of each and one metric, which is under 1 in 20:
    /// the share of all deals of all-different values that it calls real.
    fn at_most_the_tests_level(count: usize, trials: usize, runs: usize) -> bool {
        let real = 2 * deals_by_pairs(runs, runs)[..interval_rank(runs, runs).expect("enough runs")]
            .iter()
            .map(|&ways| u128::from(ways))
            .sum::<u128>();
        let expected = (trials as u128 * real).div_ceil(choices(runs, runs));
        count as u128 <= expected + 3 * expected.isqrt()
    }

    /// Whether `count` of `trials` is a rate of at least `percent`.
    fn at_least_percent(count: usize, trials: usize, percent: usize) -> bool {
        count * 100 >= trials * percent
    }

    /// How many of `TRIALS` times one metric is called changed, when change is `scale` times main.
    fn changed(noise: Noise, scale: f64, runs: usize, seed: u64) -> usize {
        let mut rng = Rng(seed);
        (0..TRIALS)
            .filter(|_| {
                let main = sample(&mut rng, noise, 1.0, runs);
                let change = sample(&mut rng, noise, scale, runs);
                matches!(one(&main, &change), Verdict::Faster | Verdict::Slower)
            })
            .count()
    }

    /// The stated rate without measuring: of all the ways to deal the same runs to two sides, at most 1 in 20 is
    /// called real, counted one by one. If nothing changed, every one of them is as likely.
    #[test]
    fn at_most_one_deal_in_twenty_is_called_real() {
        let mut rng = Rng(7);
        for noise in NOISES.into_iter().chain([Noise::Cauchy]) {
            for each in 4..=6 {
                let mut pool = sample(&mut rng, noise, 1.0, 2 * each);
                for ties in [false, true] {
                    if ties {
                        for v in &mut pool {
                            *v = (*v / 4.0).round() * 4.0;
                        }
                    }
                    let (mut deals, mut real) = (0_usize, 0_usize);
                    for mask in (0_u32..1 << (2 * each)).filter(|mask| mask.count_ones() as usize == each) {
                        let side = |bit| (0..2 * each).filter(|i| mask >> i & 1 == bit).map(|i| pool[i]).collect::<Vec<f64>>();
                        deals += 1;
                        real += usize::from(matches!(one(&side(0), &side(1)), Verdict::Faster | Verdict::Slower));
                    }
                    assert_eq!(deals as u128, choices(each, each));
                    assert!(real * 20 <= deals, "{noise:?} {each} {ties}: {real} of {deals}");
                }
            }
        }
    }

    /// Measures both rates and prints them: `cargo test --release rates -- --nocapture`.
    #[test]
    fn rates_of_calling_a_change_real() {
        for noise in NOISES {
            let false_calls = changed(noise, 1.0, RUNS, 1);
            let found = changed(noise, SHIFT, RUNS, 2);
            eprintln!("rates {noise:?}: no change called real {false_calls}/{TRIALS}, a 10% shift found {found}/{TRIALS}");
            assert!(at_most_the_tests_level(false_calls, TRIALS, RUNS), "{noise:?} {false_calls}");
            // A 10% shift on noise of 3%, 8 runs each, is found at least 80 times in 100.
            assert!(at_least_percent(found, TRIALS, 80), "{noise:?} {found}");
        }
    }

    /// Cauchy noise is found less often at 8 runs, and about 80 times in 100 at 12. The bounds leave room
    /// for the draws: 5 points are over 3 standard errors.
    #[test]
    fn rates_with_cauchy_noise() {
        for (runs, at_least, under) in [(RUNS, 55, 70), (12, 75, 87)] {
            let false_calls = changed(Noise::Cauchy, 1.0, runs, 1);
            let found = changed(Noise::Cauchy, SHIFT, runs, 2);
            eprintln!("rates Cauchy, {runs} runs: no change called real {false_calls}/{TRIALS}, a 10% shift found {found}/{TRIALS}");
            assert!(at_most_the_tests_level(false_calls, TRIALS, runs), "{runs} {false_calls}");
            assert!(at_least_percent(found, TRIALS, at_least) && !at_least_percent(found, TRIALS, under), "{runs} {found}");
        }
    }

    #[test]
    fn rates_at_the_fewest_runs() {
        let mut rng = Rng(3);
        let runs = runs_needed(1).expect("a number");
        let (mut false_calls, mut found) = (0, 0);
        for _ in 0..TRIALS {
            let (a, b) = (sample(&mut rng, Noise::Normal, 1.0, runs), sample(&mut rng, Noise::Normal, 1.0, runs));
            false_calls += usize::from(one(&a, &b) != Verdict::NoRealDifference);
            let c = sample(&mut rng, Noise::Normal, SHIFT, runs);
            found += usize::from(matches!(one(&a, &c), Verdict::Slower));
        }
        eprintln!("rates at {runs} runs, normal: no change called real {false_calls}/{TRIALS}, 10% shift found {found}/{TRIALS}");
        assert!(at_most_the_tests_level(false_calls, TRIALS, runs), "{false_calls}");
        assert!(at_least_percent(found, TRIALS, 80));
    }

    #[test]
    fn rates_of_any_of_ten_metrics_called_real_by_chance() {
        for noise in NOISES.into_iter().chain([Noise::Cauchy]) {
            let mut rng = Rng(4);
            let trials = 1000;
            let mut any = 0;
            for _ in 0..trials {
                let sets: Vec<(Vec<f64>, Vec<f64>)> =
                    (0..10).map(|_| (sample(&mut rng, noise, 1.0, 6), sample(&mut rng, noise, 1.0, 6))).collect();
                let samples: Vec<Samples> = sets.iter().map(|(a, b)| Samples { main: a, change: b, better: Better::Lower }).collect();
                any += usize::from(decide(&samples).expect("exact").iter().any(|d| matches!(d.verdict, Verdict::Faster | Verdict::Slower)));
            }
            eprintln!("rates {noise:?}: any of 10 metrics called real by chance {any}/{trials}");
            assert!(at_most_one_in(any, trials, 20), "{noise:?} {any}");
        }
    }
}
