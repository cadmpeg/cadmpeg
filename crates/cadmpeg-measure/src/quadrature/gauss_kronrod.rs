// SPDX-License-Identifier: Apache-2.0
//! The Gauss–Kronrod 7/15 rule and global adaptive subdivision.
//!
//! The interval estimate is `|K15 − G7|` per component. The subdivision
//! bisects the interval with the largest ratio of estimate to target until
//! the summed estimate meets the target, the interval count reaches its cap,
//! or the work slice runs out. Values are summed left to right with Neumaier
//! compensation, so equal inputs give equal bits.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::failure::Measure;
use crate::tolerance::{
    INNER_QUADRATURE_RELATIVE_TARGET, QUADRATURE_ACCEPTANCE_RELATIVE, QUADRATURE_RELATIVE_TARGET,
};

/// Kronrod abscissae of QUADPACK `qk15`, as the nearest doubles; the last is
/// the centre.
const XGK: [f64; 8] = [
    0.991_455_371_120_812_6,
    0.949_107_912_342_758_5,
    0.864_864_423_359_769_1,
    0.741_531_185_599_394_5,
    0.586_087_235_467_691_1,
    0.405_845_151_377_397_2,
    0.207_784_955_007_898_48,
    0.0,
];

/// Kronrod weights matching [`XGK`].
const WGK: [f64; 8] = [
    0.022_935_322_010_529_224,
    0.063_092_092_629_978_56,
    0.104_790_010_322_250_19,
    0.140_653_259_715_525_92,
    0.169_004_726_639_267_9,
    0.190_350_578_064_785_42,
    0.204_432_940_075_298_89,
    0.209_482_141_084_727_82,
];

/// Gauss weights at `XGK[1]`, `XGK[3]`, `XGK[5]` and the centre.
const WG: [f64; 4] = [
    0.129_484_966_168_869_7,
    0.279_705_391_489_276_64,
    0.381_830_050_505_118_9,
    0.417_959_183_673_469_4,
];

/// Integrand evaluations of one 15-point rule application.
pub(crate) const NODES: usize = 15;

/// Integrand evaluations of one 7-point Gauss–Kronrod rule application.
pub(crate) const NODES_GK7: usize = 7;

/// Positive abscissae of the 7-point Gauss–Kronrod rule extending 3-point
/// Gauss–Legendre (`XGK7[1] = sqrt(3/5)` and `0.0`), ordered outward in.
const XGK7: [f64; 4] = [
    0.960_491_268_708_020_3,
    0.774_596_669_241_483_4,
    0.434_243_749_346_802_54,
    0.0,
];

/// Kronrod weights matching [`XGK7`].
const WGK7: [f64; 4] = [
    0.104_656_226_026_467_26,
    0.268_488_089_868_333_45,
    0.401_397_414_775_962_25,
    0.450_916_538_658_474_14,
];

/// 3-point Gauss–Legendre weights at `XGK7[1]` and the centre.
const WG3: [f64; 2] = [5.0 / 9.0, 8.0 / 9.0];

/// The 15 Kronrod nodes of `[a, b]`, ordered from `a` to `b`.
pub(crate) fn nodes(a: f64, b: f64) -> [f64; NODES] {
    let center = a.midpoint(b);
    let half = (b - a) / 2.0;
    std::array::from_fn(|index| match index {
        0..=6 => center - half * XGK[index],
        7 => center,
        _ => center + half * XGK[14 - index],
    })
}

/// The 7 Kronrod nodes of `[a, b]`, ordered from `a` to `b`.
pub(crate) fn nodes_gk7(a: f64, b: f64) -> [f64; NODES_GK7] {
    let center = a.midpoint(b);
    let half = (b - a) / 2.0;
    [
        center - half * XGK7[0],
        center - half * XGK7[1],
        center - half * XGK7[2],
        center,
        center + half * XGK7[2],
        center + half * XGK7[1],
        center + half * XGK7[0],
    ]
}

/// Intervals of one integral.
// resource-cap: MAX_QUADRATURE_INTERVALS = 4
const MAX_QUADRATURE_INTERVALS: usize = 1 << 12;

/// The target of one integral: per component, the scale `scale^d` the
/// relative target and the acceptance limit apply to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Target<const N: usize> {
    pub(crate) scale: [f64; N],
    /// The estimate goal relative to `max(|value|, scale)`.
    pub(crate) relative: f64,
    /// The components whose estimates drive the subdivision and the
    /// acceptance. The others are integrated on the same panels, with no
    /// goal of their own.
    pub(crate) active: [bool; N],
}

impl<const N: usize> Target<N> {
    /// An outer integral's target.
    pub(crate) const fn outer(scale: [f64; N]) -> Self {
        Self {
            scale,
            relative: QUADRATURE_RELATIVE_TARGET,
            active: [true; N],
        }
    }

    /// A generic inner integral's target.
    pub(crate) const fn inner(scale: [f64; N]) -> Self {
        Self {
            scale,
            relative: INNER_QUADRATURE_RELATIVE_TARGET,
            active: [true; N],
        }
    }

    /// The target with only the `active` components driving it.
    pub(crate) const fn with_active(mut self, active: [bool; N]) -> Self {
        self.active = active;
        self
    }

    /// The target with `relative` as its relative estimate goal.
    pub(crate) const fn with_relative(mut self, relative: f64) -> Self {
        self.relative = relative;
        self
    }
}

/// The result of one integral.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Integral<const N: usize> {
    pub(crate) value: [f64; N],
    pub(crate) error: [f64; N],
    /// Whether every component's estimate is within its acceptance limit.
    pub(crate) converged: bool,
}

#[derive(Debug, Clone, Copy)]
struct Panel<const N: usize> {
    a: f64,
    b: f64,
    value: [f64; N],
    error: [f64; N],
}

fn rule<const N: usize>(
    f: &mut dyn FnMut(f64) -> Measure<[f64; N]>,
    a: f64,
    b: f64,
) -> Measure<Panel<N>> {
    let center = a.midpoint(b);
    let half = (b - a) / 2.0;
    let mid = f(center)?;
    let mut kronrod: [f64; N] = std::array::from_fn(|k| WGK[7] * mid[k]);
    let mut gauss: [f64; N] = std::array::from_fn(|k| WG[3] * mid[k]);
    for (index, (&x, &weight)) in XGK.iter().zip(WGK.iter()).take(7).enumerate() {
        let left = f(center - half * x)?;
        let right = f(center + half * x)?;
        for k in 0..N {
            let sum = left[k] + right[k];
            kronrod[k] += weight * sum;
            if index % 2 == 1 {
                gauss[k] += WG[index / 2] * sum;
            }
        }
    }
    let value = kronrod.map(|value| value * half);
    let error = std::array::from_fn(|k| ((kronrod[k] - gauss[k]) * half).abs());
    Ok(Panel { a, b, value, error })
}

fn rule_gk15_values<const N: usize>(a: f64, b: f64, values: &[[f64; N]; NODES]) -> Panel<N> {
    let half = (b - a) / 2.0;
    let mid = values[7];
    let mut kronrod: [f64; N] = std::array::from_fn(|k| WGK[7] * mid[k]);
    let mut gauss: [f64; N] = std::array::from_fn(|k| WG[3] * mid[k]);
    for (index, &weight) in WGK[..7].iter().enumerate() {
        let left = values[index];
        let right = values[14 - index];
        for k in 0..N {
            let sum = left[k] + right[k];
            kronrod[k] += weight * sum;
            if index % 2 == 1 {
                gauss[k] += WG[index / 2] * sum;
            }
        }
    }
    let value = kronrod.map(|value| value * half);
    let error = std::array::from_fn(|k| ((kronrod[k] - gauss[k]) * half).abs());
    Panel { a, b, value, error }
}

fn rule_gk7<const N: usize>(
    f: &mut dyn FnMut(f64) -> Measure<[f64; N]>,
    a: f64,
    b: f64,
) -> Measure<Panel<N>> {
    let center = a.midpoint(b);
    let half = (b - a) / 2.0;
    let mid = f(center)?;
    let mut kronrod: [f64; N] = std::array::from_fn(|k| WGK7[3] * mid[k]);
    let mut gauss: [f64; N] = std::array::from_fn(|k| WG3[1] * mid[k]);
    for (index, (&x, &weight)) in XGK7.iter().zip(WGK7.iter()).take(3).enumerate() {
        let left = f(center - half * x)?;
        let right = f(center + half * x)?;
        for k in 0..N {
            let sum = left[k] + right[k];
            kronrod[k] += weight * sum;
            if index == 1 {
                gauss[k] += WG3[0] * sum;
            }
        }
    }
    let value = kronrod.map(|value| value * half);
    let error = std::array::from_fn(|k| ((kronrod[k] - gauss[k]) * half).abs());
    Ok(Panel { a, b, value, error })
}

fn rule_gk7_values<const N: usize>(a: f64, b: f64, values: &[[f64; N]; NODES_GK7]) -> Panel<N> {
    let half = (b - a) / 2.0;
    let mid = values[3];
    let mut kronrod: [f64; N] = std::array::from_fn(|k| WGK7[3] * mid[k]);
    let mut gauss: [f64; N] = std::array::from_fn(|k| WG3[1] * mid[k]);
    for (index, &weight) in WGK7[..3].iter().enumerate() {
        let left = values[index];
        let right = values[6 - index];
        for k in 0..N {
            let sum = left[k] + right[k];
            kronrod[k] += weight * sum;
            if index == 1 {
                gauss[k] += WG3[0] * sum;
            }
        }
    }
    let value = kronrod.map(|value| value * half);
    let error = std::array::from_fn(|k| ((kronrod[k] - gauss[k]) * half).abs());
    Panel { a, b, value, error }
}

/// Value and `|K7 - G3|` error estimate of one 7-point Gauss–Kronrod panel.
pub(crate) fn gk7_panel_value_error<const N: usize>(
    a: f64,
    b: f64,
    values: &[[f64; N]; NODES_GK7],
) -> ([f64; N], [f64; N]) {
    let panel = rule_gk7_values(a, b, values);
    (panel.value, panel.error)
}

/// Neumaier-compensated sum in iteration order.
pub(crate) fn compensated(values: impl Iterator<Item = f64>) -> f64 {
    let mut sum = 0.0_f64;
    let mut compensation = 0.0_f64;
    for value in values {
        let next = sum + value;
        if sum.abs() >= value.abs() {
            compensation += (sum - next) + value;
        } else {
            compensation += (value - next) + sum;
        }
        sum = next;
    }
    sum + compensation
}

/// Candidate panel in the subdivision priority queue.
/// Ordered by largest `ratio`, then smallest `a`, matching left-to-right tie
/// breaking.
#[derive(Clone, Copy)]
struct HeapEntry {
    ratio: f64,
    a: f64,
    index: usize,
    generation: usize,
}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.ratio
            .total_cmp(&other.ratio)
            .then_with(|| other.a.total_cmp(&self.a))
            .then_with(|| self.index.cmp(&other.index))
            .then_with(|| self.generation.cmp(&other.generation))
    }
}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for HeapEntry {}

fn panel_ratio<const N: usize>(panel: &Panel<N>, goal: &[f64; N], active: &[usize]) -> f64 {
    let mut best = 0.0_f64;
    for &k in active {
        let ratio = if goal[k] > 0.0 {
            panel.error[k] / goal[k]
        } else {
            panel.error[k]
        };
        best = best.max(ratio);
    }
    best
}

fn goals_drifted<const N: usize>(goal: &[f64; N], heap_goal: &[f64; N], active: &[usize]) -> bool {
    active.iter().any(|&k| {
        let (current, cached) = (goal[k], heap_goal[k]);
        if current == cached {
            return false;
        }
        if current == 0.0 || cached == 0.0 {
            return true;
        }
        (current - cached).abs() > 1.0e-3 * cached.abs()
    })
}

fn sum_active<const N: usize>(
    panels: &[Panel<N>],
    active: &[usize],
    value: &mut [f64; N],
    error: &mut [f64; N],
) {
    for &k in active {
        value[k] = compensated(panels.iter().map(|panel| panel.value[k]));
        error[k] = panels.iter().map(|panel| panel.error[k]).sum();
    }
}

/// What an integral evaluates ahead of its subdivision.
pub(crate) trait Ahead {
    /// The number of panels, from the worst, whose splits to evaluate ahead
    /// before the subdivision, after `splits` splits, splits `[a, b]`;
    /// `None` to evaluate none.
    fn panels(&mut self, splits: usize, a: f64, b: f64) -> Option<usize>;

    /// Evaluate ahead the nodes of the splits of `panels`, worst first.
    fn evaluate(&mut self, panels: &[[f64; 2]]);
}

/// An integral that evaluates nothing ahead.
struct InOrder;

impl Ahead for InOrder {
    fn panels(&mut self, _: usize, _: f64, _: f64) -> Option<usize> {
        None
    }

    fn evaluate(&mut self, _: &[[f64; 2]]) {}
}

/// Integrate `f` from `start` to `end` over the panels between consecutive
/// `breaks` inside the interval. `charge` pays one unit per integrand node.
/// An integrand failure ends the integral with that failure.
pub(crate) fn integrate<const N: usize>(
    charge: &mut dyn FnMut(usize) -> Measure<()>,
    f: &mut dyn FnMut(f64) -> Measure<[f64; N]>,
    start: f64,
    end: f64,
    breaks: &[f64],
    target: Target<N>,
) -> Measure<Integral<N>> {
    integrate_ahead(charge, f, &mut InOrder, start, end, breaks, target)
}

/// [`integrate`], with `ahead` told the panels the subdivision splits next
/// before each split. The panels split, and the nodes `f` is called at and
/// their order, do not depend on `ahead`.
pub(crate) fn integrate_ahead<const N: usize>(
    charge: &mut dyn FnMut(usize) -> Measure<()>,
    f: &mut dyn FnMut(f64) -> Measure<[f64; N]>,
    ahead: &mut dyn Ahead,
    start: f64,
    end: f64,
    breaks: &[f64],
    target: Target<N>,
) -> Measure<Integral<N>> {
    integrate_with_rule(
        charge,
        &mut |a, b| rule(f, a, b),
        ahead,
        start,
        end,
        breaks,
        RuleSpec {
            target,
            nodes_per_panel: NODES,
            max_intervals: MAX_QUADRATURE_INTERVALS,
            coarse_acceptance: false,
        },
    )
}

/// Integrate with batched 15-point panel evaluation.
pub(crate) fn integrate_panels<const N: usize>(
    charge: &mut dyn FnMut(usize) -> Measure<()>,
    eval_panel: &mut dyn FnMut(f64, f64) -> Measure<[[f64; N]; NODES]>,
    start: f64,
    end: f64,
    breaks: &[f64],
    target: Target<N>,
) -> Measure<Integral<N>> {
    integrate_with_rule(
        charge,
        &mut |a, b| Ok(rule_gk15_values(a, b, &eval_panel(a, b)?)),
        &mut InOrder,
        start,
        end,
        breaks,
        RuleSpec {
            target,
            nodes_per_panel: NODES,
            max_intervals: MAX_QUADRATURE_INTERVALS,
            coarse_acceptance: false,
        },
    )
}

/// Integrate with the 7-point Gauss–Kronrod rule (3-point Gauss / 7-point
/// Kronrod) up to `max_intervals`, using `target.relative` as the acceptance
/// bound.
pub(crate) fn integrate_gk7<const N: usize>(
    charge: &mut dyn FnMut(usize) -> Measure<()>,
    f: &mut dyn FnMut(f64) -> Measure<[f64; N]>,
    start: f64,
    end: f64,
    breaks: &[f64],
    target: Target<N>,
    max_intervals: usize,
) -> Measure<Integral<N>> {
    integrate_with_rule(
        charge,
        &mut |a, b| rule_gk7(f, a, b),
        &mut InOrder,
        start,
        end,
        breaks,
        RuleSpec {
            target,
            nodes_per_panel: NODES_GK7,
            max_intervals,
            coarse_acceptance: true,
        },
    )
}

/// Integrate with batched 7-point Gauss–Kronrod panel evaluation.
pub(crate) fn integrate_gk7_panels<const N: usize>(
    charge: &mut dyn FnMut(usize) -> Measure<()>,
    eval_panel: &mut dyn FnMut(f64, f64) -> Measure<[[f64; N]; NODES_GK7]>,
    start: f64,
    end: f64,
    breaks: &[f64],
    target: Target<N>,
    max_intervals: usize,
) -> Measure<Integral<N>> {
    integrate_with_rule(
        charge,
        &mut |a, b| Ok(rule_gk7_values(a, b, &eval_panel(a, b)?)),
        &mut InOrder,
        start,
        end,
        breaks,
        RuleSpec {
            target,
            nodes_per_panel: NODES_GK7,
            max_intervals,
            coarse_acceptance: true,
        },
    )
}

#[derive(Clone, Copy)]
struct RuleSpec<const N: usize> {
    target: Target<N>,
    nodes_per_panel: usize,
    max_intervals: usize,
    coarse_acceptance: bool,
}

fn integrate_with_rule<const N: usize>(
    charge: &mut dyn FnMut(usize) -> Measure<()>,
    eval_panel: &mut dyn FnMut(f64, f64) -> Measure<Panel<N>>,
    ahead: &mut dyn Ahead,
    start: f64,
    end: f64,
    breaks: &[f64],
    spec: RuleSpec<N>,
) -> Measure<Integral<N>> {
    let target = spec.target;
    let (low, high, sign) = if end < start {
        (end, start, -1.0)
    } else {
        (start, end, 1.0)
    };
    if low == high {
        return Ok(Integral {
            value: [0.0; N],
            error: [0.0; N],
            converged: true,
        });
    }
    let mut cuts: Vec<f64> = std::iter::once(low)
        .chain(breaks.iter().copied().filter(|t| *t > low && *t < high))
        .chain(std::iter::once(high))
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let mut panels = Vec::with_capacity(cuts.len());
    for pair in cuts.windows(2) {
        charge(spec.nodes_per_panel)?;
        panels.push(eval_panel(pair[0], pair[1])?);
    }
    let mut active_indices = [0_usize; N];
    let mut active_len = 0_usize;
    for k in 0..N {
        if target.active[k] {
            active_indices[active_len] = k;
            active_len += 1;
        }
    }
    let active = &active_indices[..active_len];

    let mut value = [0.0_f64; N];
    let mut error = [0.0_f64; N];
    sum_active(&panels, active, &mut value, &mut error);
    let mut goal = [0.0_f64; N];
    for &k in active {
        goal[k] = target.relative * value[k].abs().max(target.scale[k]);
    }
    if active.iter().all(|&k| error[k] <= goal[k]) || panels.len() >= spec.max_intervals {
        return Ok(finish(&panels, target, sign, spec.coarse_acceptance));
    }

    let mut sums = ActiveSums { value, error, goal };
    subdivide(
        charge,
        eval_panel,
        ahead,
        &mut panels,
        active,
        &mut sums,
        spec,
    )?;
    Ok(finish(&panels, target, sign, spec.coarse_acceptance))
}

struct ActiveSums<const N: usize> {
    value: [f64; N],
    error: [f64; N],
    goal: [f64; N],
}

fn subdivide<const N: usize>(
    charge: &mut dyn FnMut(usize) -> Measure<()>,
    eval_panel: &mut dyn FnMut(f64, f64) -> Measure<Panel<N>>,
    ahead: &mut dyn Ahead,
    panels: &mut Vec<Panel<N>>,
    active: &[usize],
    sums: &mut ActiveSums<N>,
    spec: RuleSpec<N>,
) -> Measure<()> {
    const RESUM_PERIOD: usize = 512;
    let target = spec.target;

    let mut heap_goal = sums.goal;
    let mut generations = vec![0_usize; panels.len()];
    let mut heap: BinaryHeap<HeapEntry> = panels
        .iter()
        .enumerate()
        .map(|(index, panel)| HeapEntry {
            ratio: panel_ratio(panel, &heap_goal, active),
            a: panel.a,
            index,
            generation: 0,
        })
        .collect();
    let mut splits_since_resum = 0_usize;
    let mut splits = 0_usize;

    loop {
        for &k in active {
            sums.goal[k] = target.relative * sums.value[k].abs().max(target.scale[k]);
        }
        let near_or_due = splits_since_resum >= RESUM_PERIOD
            || (splits_since_resum > 0
                && active
                    .iter()
                    .all(|&k| sums.error[k] <= sums.goal[k] * 1.01 || !sums.error[k].is_finite()));
        if near_or_due {
            sum_active(panels, active, &mut sums.value, &mut sums.error);
            splits_since_resum = 0;
            for &k in active {
                sums.goal[k] = target.relative * sums.value[k].abs().max(target.scale[k]);
            }
        }
        if active.iter().all(|&k| sums.error[k] <= sums.goal[k])
            || panels.len() >= spec.max_intervals
        {
            return Ok(());
        }
        if goals_drifted(&sums.goal, &heap_goal, active) {
            heap_goal = sums.goal;
            heap.clear();
            heap.extend(panels.iter().enumerate().map(|(index, panel)| HeapEntry {
                ratio: panel_ratio(panel, &heap_goal, active),
                a: panel.a,
                index,
                generation: generations[index],
            }));
        }
        let worst = loop {
            let Some(entry) = heap.pop() else {
                return Ok(());
            };
            if entry.generation == generations[entry.index] {
                break entry.index;
            }
        };
        let (a, b) = (panels[worst].a, panels[worst].b);
        if let Some(count) = ahead.panels(splits, a, b) {
            let mut next = vec![[a, b]];
            let mut valid = Vec::new();
            while next.len() < count {
                let Some(entry) = heap.pop() else {
                    break;
                };
                if entry.generation == generations[entry.index] {
                    next.push([panels[entry.index].a, panels[entry.index].b]);
                    valid.push(entry);
                }
            }
            heap.extend(valid);
            ahead.evaluate(&next);
        }
        splits += 1;
        let middle = a.midpoint(b);
        if middle <= a || middle >= b || charge(2 * spec.nodes_per_panel).is_err() {
            return Ok(());
        }
        let left = eval_panel(a, middle)?;
        let right = eval_panel(middle, b)?;
        let old = &panels[worst];
        for &k in active {
            sums.value[k] += (left.value[k] + right.value[k]) - old.value[k];
            sums.error[k] += (left.error[k] + right.error[k]) - old.error[k];
        }
        splits_since_resum += 1;

        panels[worst] = left;
        generations[worst] += 1;
        heap.push(HeapEntry {
            ratio: panel_ratio(&panels[worst], &heap_goal, active),
            a: panels[worst].a,
            index: worst,
            generation: generations[worst],
        });
        let right_index = panels.len();
        panels.push(right);
        generations.push(0);
        heap.push(HeapEntry {
            ratio: panel_ratio(&panels[right_index], &heap_goal, active),
            a: panels[right_index].a,
            index: right_index,
            generation: 0,
        });
    }
}

fn finish<const N: usize>(
    panels: &[Panel<N>],
    target: Target<N>,
    sign: f64,
    coarse_acceptance: bool,
) -> Integral<N> {
    let (value, error): ([f64; N], [f64; N]) = if panels.len() <= 1 {
        (
            std::array::from_fn(|k| sign * compensated(panels.iter().map(|panel| panel.value[k]))),
            std::array::from_fn(|k| panels.iter().map(|panel| panel.error[k]).sum()),
        )
    } else {
        let mut order: Vec<usize> = (0..panels.len()).collect();
        order.sort_by(|&left, &right| panels[left].a.total_cmp(&panels[right].a));
        (
            std::array::from_fn(|k| {
                sign * compensated(order.iter().map(|&index| panels[index].value[k]))
            }),
            std::array::from_fn(|k| order.iter().map(|&index| panels[index].error[k]).sum()),
        )
    };
    let converged = (0..N).all(|k| {
        if !target.active[k] {
            return true;
        }
        let limit = if coarse_acceptance {
            target.relative * value[k].abs().max(target.scale[k])
        } else {
            QUADRATURE_ACCEPTANCE_RELATIVE * target.scale[k]
        };
        error[k] <= limit
    });
    Integral {
        value,
        error,
        converged,
    }
}

#[cfg(test)]
mod tests {
    use super::{integrate, rule, Target, MAX_QUADRATURE_INTERVALS};
    use crate::failure::Measure;

    fn free() -> impl FnMut(usize) -> Measure<()> {
        |_| Ok(())
    }

    fn one(scale: f64) -> Target<1> {
        Target::outer([scale])
    }

    #[test]
    fn kronrod_is_exact_to_degree_22_and_gauss_to_degree_13() {
        // ∫_0^1 x^d dx = 1/(d+1). The Kronrod sum is exact to degree 22 and
        // the Gauss sum to degree 13, so their difference vanishes up to
        // degree 13 and not beyond.
        for degree in 0..=22 {
            let mut f = |x: f64| -> Measure<[f64; 1]> { Ok([x.powi(degree)]) };
            let panel = rule(&mut f, 0.0, 1.0).unwrap();
            let exact = 1.0 / f64::from(degree + 1);
            assert!(
                (panel.value[0] - exact).abs() < 4.0 * f64::EPSILON,
                "degree {degree}"
            );
            if degree <= 13 {
                assert!(panel.error[0] < 4.0 * f64::EPSILON, "degree {degree}");
            }
        }
        let mut f = |x: f64| -> Measure<[f64; 1]> { Ok([x.powi(14)]) };
        assert!(rule(&mut f, 0.0, 1.0).unwrap().error[0] > 1.0e-10);
    }

    #[test]
    fn sine_over_half_a_period_integrates_to_two() {
        let mut f = |x: f64| -> Measure<[f64; 1]> { Ok([x.sin()]) };
        let integral = integrate(
            &mut free(),
            &mut f,
            0.0,
            std::f64::consts::PI,
            &[],
            one(1.0),
        )
        .unwrap();
        assert!((integral.value[0] - 2.0).abs() <= integral.error[0] + 1.0e-14);
        assert!(integral.converged);
        let reversed = integrate(
            &mut free(),
            &mut f,
            std::f64::consts::PI,
            0.0,
            &[],
            one(1.0),
        )
        .unwrap();
        assert_eq!(reversed.value[0], -integral.value[0]);
    }

    #[test]
    fn a_square_root_endpoint_singularity_reports_an_estimate_at_least_the_error() {
        let mut f = |x: f64| -> Measure<[f64; 1]> { Ok([x.sqrt()]) };
        let integral = integrate(&mut free(), &mut f, 0.0, 1.0, &[], one(1.0)).unwrap();
        let error = (integral.value[0] - 2.0 / 3.0).abs();
        assert!(integral.error[0] >= error);
        assert!(integral.converged);
    }

    #[test]
    fn the_interval_cap_reports_not_converged() {
        // A square wave of a million periods never meets its target, so the
        // subdivision stops at the interval cap.
        let mut f = |x: f64| -> Measure<[f64; 1]> {
            Ok([if (x * 1.0e6).fract() < 0.5 { 0.0 } else { 1.0 }])
        };
        let mut nodes = 0_usize;
        let mut count = |units: usize| -> Measure<()> {
            nodes += units;
            Ok(())
        };
        let integral = integrate(&mut count, &mut f, 0.0, 1.0, &[], one(1.0)).unwrap();
        assert!(!integral.converged);
        assert_eq!(nodes, (2 * MAX_QUADRATURE_INTERVALS - 1) * super::NODES);
    }

    #[test]
    fn equal_inputs_give_equal_bits() {
        let mut f = |x: f64| -> Measure<[f64; 2]> { Ok([(3.0 * x).cos().exp(), x.sqrt()]) };
        let first = integrate(
            &mut free(),
            &mut f,
            0.0,
            2.0,
            &[0.5],
            Target::outer([1.0; 2]),
        )
        .unwrap();
        let second = integrate(
            &mut free(),
            &mut f,
            0.0,
            2.0,
            &[0.5],
            Target::outer([1.0; 2]),
        )
        .unwrap();
        assert_eq!(first, second);
    }

    #[test]
    fn an_inactive_component_neither_subdivides_nor_refuses() {
        // The square wave of `the_interval_cap_reports_not_converged` rides
        // along an exact quadratic: masked, it adds no panel.
        let mut f = |x: f64| -> Measure<[f64; 2]> {
            Ok([x * x, if (x * 1.0e6).fract() < 0.5 { 0.0 } else { 1.0 }])
        };
        let mut nodes = 0_usize;
        let mut count = |units: usize| -> Measure<()> {
            nodes += units;
            Ok(())
        };
        let target = Target::outer([1.0; 2]).with_active([true, false]);
        let integral = integrate(&mut count, &mut f, 0.0, 1.0, &[], target).unwrap();
        assert!(integral.converged);
        assert_eq!(nodes, super::NODES);
        assert!((integral.value[0] - 1.0 / 3.0).abs() < 1.0e-14);
    }

    #[test]
    fn vector_integrands_share_one_subdivision() {
        let mut evaluations = Vec::new();
        let mut f = |x: f64| -> Measure<[f64; 2]> {
            evaluations.push(x);
            Ok([x * x, (5.0 * x).sin()])
        };
        let integral =
            integrate(&mut free(), &mut f, 0.0, 1.0, &[], Target::outer([1.0; 2])).unwrap();
        assert!((integral.value[0] - 1.0 / 3.0).abs() < 1.0e-14);
        let exact = (1.0 - 5.0_f64.cos()) / 5.0;
        assert!((integral.value[1] - exact).abs() <= integral.error[1] + 1.0e-14);
        assert_eq!(evaluations.len() % super::NODES, 0);
    }

    #[test]
    fn adaptive_heap_subdivision_converges_on_many_panels_with_mixed_active_mask() {
        // Peak near x = 0.37 requires many local subdivisions while inactive
        // channel 2 carries a high-frequency oscillation.
        let mut f = |x: f64| -> Measure<[f64; 3]> {
            let peak = 1.0 / ((x - 0.37).powi(2) + 1.0e-4);
            let smooth = (3.0 * x).exp();
            let noise = if (x * 1.0e5).fract() < 0.5 { 1.0 } else { -1.0 };
            Ok([peak, smooth, noise])
        };
        let target = Target::outer([1.0; 3]).with_active([true, true, false]);
        let forward = integrate(&mut free(), &mut f, 0.0, 1.0, &[], target).unwrap();
        let reversed = integrate(&mut free(), &mut f, 1.0, 0.0, &[], target).unwrap();
        assert!(forward.converged);
        let exact_peak =
            (((1.0_f64 - 0.37) / 1.0e-2).atan() - ((-0.37_f64) / 1.0e-2).atan()) / 1.0e-2;
        let exact_smooth = (3.0_f64.exp() - 1.0) / 3.0;
        assert!((forward.value[0] - exact_peak).abs() <= forward.error[0] + 1.0e-8);
        assert!((forward.value[1] - exact_smooth).abs() <= forward.error[1] + 1.0e-10);
        assert_eq!(reversed.value[0], -forward.value[0]);
        assert_eq!(reversed.value[1], -forward.value[1]);
    }

    #[test]
    fn gk7_is_exact_to_degree_11_and_gauss3_to_degree_5() {
        use super::{
            integrate_gk7, integrate_gk7_panels, integrate_panels, nodes, nodes_gk7, rule_gk7,
            NODES, NODES_GK7,
        };
        for degree in 0..=11 {
            let mut f = |x: f64| -> Measure<[f64; 1]> { Ok([x.powi(degree)]) };
            let panel = rule_gk7(&mut f, 0.0, 1.0).unwrap();
            let exact = 1.0 / f64::from(degree + 1);
            assert!(
                (panel.value[0] - exact).abs() < 4.0 * f64::EPSILON,
                "degree {degree}"
            );
            if degree <= 5 {
                assert!(panel.error[0] < 4.0 * f64::EPSILON, "degree {degree}");
            }
        }
        let mut f = |x: f64| -> Measure<[f64; 1]> { Ok([x.powi(6)]) };
        assert!(rule_gk7(&mut f, 0.0, 1.0).unwrap().error[0] > 1.0e-5);

        let mut f = |x: f64| -> Measure<[f64; 2]> { Ok([(3.0 * x).cos().exp(), x.sqrt()]) };
        let scalar = integrate(
            &mut free(),
            &mut f,
            0.0,
            2.0,
            &[0.5],
            Target::outer([1.0; 2]),
        )
        .expect("gk15 scalar");
        let batched = integrate_panels(
            &mut free(),
            &mut |a, b| {
                let xs = nodes(a, b);
                let mut out = [[0.0; 2]; NODES];
                for (slot, x) in out.iter_mut().zip(xs) {
                    *slot = f(x)?;
                }
                Ok(out)
            },
            0.0,
            2.0,
            &[0.5],
            Target::outer([1.0; 2]),
        )
        .expect("gk15 panels");
        assert_eq!(scalar.value[0].to_bits(), batched.value[0].to_bits());
        assert_eq!(scalar.value[1].to_bits(), batched.value[1].to_bits());
        assert_eq!(scalar.error[0].to_bits(), batched.error[0].to_bits());
        assert_eq!(scalar.error[1].to_bits(), batched.error[1].to_bits());

        let target7 = Target::outer([1.0; 2]).with_relative(1.0e-3);
        let scalar7 =
            integrate_gk7(&mut free(), &mut f, 0.0, 2.0, &[0.5], target7, 32).expect("gk7 scalar");
        let batched7 = integrate_gk7_panels(
            &mut free(),
            &mut |a, b| {
                let xs = nodes_gk7(a, b);
                let mut out = [[0.0; 2]; NODES_GK7];
                for (slot, x) in out.iter_mut().zip(xs) {
                    *slot = f(x)?;
                }
                Ok(out)
            },
            0.0,
            2.0,
            &[0.5],
            target7,
            32,
        )
        .expect("gk7 panels");
        assert_eq!(scalar7.value[0].to_bits(), batched7.value[0].to_bits());
        assert_eq!(scalar7.value[1].to_bits(), batched7.value[1].to_bits());
        assert_eq!(scalar7.error[0].to_bits(), batched7.error[0].to_bits());
        assert_eq!(scalar7.error[1].to_bits(), batched7.error[1].to_bits());
    }
}
