// SPDX-License-Identifier: Apache-2.0
//! The knots of a spline in a format that admits no inner multiplicity above
//! the degree.

/// The distinct knots of one direction, their multiplicities, and the ascending
/// indices of the poles that the record leaves out.
///
/// ISO 10303-42 and the OCCT B-rep admit no inner multiplicity above `degree`.
/// A join of a higher multiplicity between two poles that are the same, by
/// `same_pole`, is a join of multiplicity `degree` at one of them. The other
/// poles of a multiplicity above `degree + 1` belong to no span.
pub fn joined_knots(
    knots: &[f64],
    degree: u32,
    periodic: bool,
    same_pole: impl Fn(usize, usize) -> bool,
) -> (Vec<f64>, Vec<usize>, Vec<usize>) {
    let mut runs: Vec<(f64, usize)> = Vec::new();
    for &knot in knots {
        match runs.last_mut() {
            Some((value, multiplicity)) if *value == knot => *multiplicity += 1,
            _ => runs.push((knot, 1)),
        }
    }
    let mut left_out = Vec::new();
    let count = runs.len();
    if let (false, Ok(degree @ 1..), 2..) = (periodic, usize::try_from(degree), count) {
        let mut before = 0;
        for (index, (_, multiplicity)) in runs.iter_mut().enumerate() {
            let stated = *multiplicity;
            if let Some(spare) = stated
                .checked_sub(degree)
                .and_then(|over| over.checked_sub(1))
            {
                let inner = index > 0 && index + 1 < count;
                let joined = inner && same_pole(before - 1, before + spare);
                let dropped = spare + usize::from(joined);
                left_out.extend(before..before + dropped);
                *multiplicity -= dropped;
            }
            before += stated;
        }
    }
    let (values, multiplicities) = runs.into_iter().unzip();
    (values, multiplicities, left_out)
}

#[cfg(test)]
mod tests {
    use super::joined_knots;

    /// The value at `t` by the Cox-de Boor recursion, which has a value for each
    /// multiplicity.
    fn value(knots: &[f64], degree: usize, poles: &[f64], t: f64) -> f64 {
        fn basis(knots: &[f64], index: usize, degree: usize, t: f64) -> f64 {
            if degree == 0 {
                return f64::from(u8::from(knots[index] <= t && t < knots[index + 1]));
            }
            let part = |from: usize, up: bool| {
                let width = knots[from + degree] - knots[from];
                if width == 0.0 {
                    return 0.0;
                }
                let share = (t - knots[from]) / width;
                let share = if up { share } else { 1.0 - share };
                share * basis(knots, from, degree - 1, t)
            };
            part(index, true) + part(index + 1, false)
        }
        let each = poles.iter().enumerate();
        each.map(|(index, pole)| pole * basis(knots, index, degree, t))
            .sum()
    }

    #[test]
    fn a_pole_of_no_span_is_left_out_and_the_curve_keeps_its_values() {
        for (runs, poles, written) in [
            // One spare pole at each end, and a join of the same poles.
            (
                vec![(0.0, 4), (1.0, 3), (2.0, 4)],
                vec![9.0, 1.0, 5.0, 2.0, 2.0, 7.0, 3.0, 9.0],
                vec![3, 2, 3],
            ),
            // Two spare poles between the same poles.
            (
                vec![(0.0, 3), (1.0, 5), (2.0, 3)],
                vec![1.0, 5.0, 2.0, 9.0, 9.0, 2.0, 7.0, 3.0],
                vec![3, 2, 3],
            ),
            // A spare pole inside a jump, which stays.
            (
                vec![(0.0, 3), (1.0, 4), (2.0, 3)],
                vec![1.0, 5.0, 2.0, 9.0, 4.0, 7.0, 3.0],
                vec![3, 3, 3],
            ),
        ] {
            let expand = |values: &[f64], counts: &[usize]| {
                let runs = values.iter().zip(counts);
                runs.flat_map(|(value, count)| vec![*value; *count])
                    .collect::<Vec<_>>()
            };
            let (values, counts): (Vec<_>, Vec<_>) = runs.into_iter().unzip();
            let knots = expand(&values, &counts);
            let (values, counts, left_out) =
                joined_knots(&knots, 2, false, |a, b| poles[a] == poles[b]);
            assert_eq!(counts, written);
            let short = expand(&values, &counts);
            let kept = poles.iter().enumerate();
            let kept = kept
                .filter(|(index, _)| !left_out.contains(index))
                .map(|(_, pole)| *pole)
                .collect::<Vec<_>>();
            assert_eq!(kept.len() + 3, short.len());
            for t in [0.0, 0.25, 0.75, 1.0, 1.5, 1.9] {
                let (left, right) = (value(&knots, 2, &poles, t), value(&short, 2, &kept, t));
                assert!((left - right).abs() < 1.0e-12, "{t}: {left} {right}");
            }
        }
    }
}
