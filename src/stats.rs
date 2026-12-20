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

#[derive(Clone, Copy, Debug)]
pub(crate) struct Decision {
    pub(crate) verdict: Verdict,
    pub(crate) main: Summary,
    pub(crate) change: Summary,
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
    Test { p: PValue { extreme, total }, best: PValue { extreme: best, total } }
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
    let mut deviations: Vec<f64> = sorted.iter().map(|v| (v - median).abs()).collect();
    deviations.sort_by(f64::total_cmp);
    Summary { median, spread: median_of_sorted(&deviations) }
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

/// Whether the median moved by a difference worth naming and larger than main's own noise: at
/// least [`MIN_EFFECT_PERCENT`] of main's median, and more than main's median absolute deviation.
/// All in the exact whole numbers of [`exact`]. Returns the direction too: positive is up.
fn moved(main: &[i128], change: &[i128]) -> Option<bool> {
    let main_median = exact_median(main);
    let shift = exact_median(change) - main_median;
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
        let up = if real { moved(&main, &change) } else { None };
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
        decisions.push(Decision { verdict, main: summarize(s.main), change: summarize(s.change) });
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

    #[derive(Clone, Copy, Debug)]
    enum Noise {
        Normal,
        /// A normal squared: long tail to the slow side, like most times.
        Skewed,
        /// Two modes, as a machine that runs at one of two speeds.
        TwoPeaked,
        /// Normal, and one run in ten takes ten times the noise longer.
        Outliers,
    }

    const NOISES: [Noise; 4] = [Noise::Normal, Noise::Skewed, Noise::TwoPeaked, Noise::Outliers];
    /// Noise is 3% of the value of 100.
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
        };
        (100.0 + NOISE * z) * scale
    }

    fn sample(rng: &mut Rng, noise: Noise, scale: f64, runs: usize) -> Vec<f64> {
        (0..runs).map(|_| draw(rng, noise, scale)).collect()
    }

    const TRIALS: usize = 4000;
    const RUNS: usize = 8;
    const SHIFT: f64 = 1.10;

    /// Whether `count` of `trials` is a rate of at most 1 in `one_in`, to within three standard errors
    /// of measuring it: the rate is guaranteed by the test, the margin is for the measurement.
    fn at_most_one_in(count: usize, trials: usize, one_in: usize) -> bool {
        count <= trials / one_in + 3 * (trials * (one_in - 1) / (one_in * one_in)).isqrt()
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

    /// Measures both rates and prints them: `cargo test --release rates -- --nocapture`.
    #[test]
    fn rates_of_calling_a_change_real() {
        for noise in NOISES {
            let false_calls = changed(noise, 1.0, RUNS, 1);
            let found = changed(noise, SHIFT, RUNS, 2);
            eprintln!("rates {noise:?}: no change called real {false_calls}/{TRIALS}, a 10% shift found {found}/{TRIALS}");
            // The stated rate is 1 in 20 at most.
            assert!(at_most_one_in(false_calls, TRIALS, 20), "{noise:?} {false_calls}");
            // A 10% shift on noise of 3%, 8 runs each, is found at least 80 times in 100.
            assert!(at_least_percent(found, TRIALS, 80), "{noise:?} {found}");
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
        assert!(at_most_one_in(false_calls, TRIALS, 20));
        assert!(at_least_percent(found, TRIALS, 80));
    }

    #[test]
    fn rates_of_any_of_ten_metrics_called_real_by_chance() {
        for noise in NOISES {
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
