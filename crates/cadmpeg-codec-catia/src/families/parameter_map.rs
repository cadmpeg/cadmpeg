// SPDX-License-Identifier: Apache-2.0
//! Rules of a stored map between the parameters of two curves. A record states
//! the map as an affine equation or as paired sites.

use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal};

/// `image = scale · parameter + offset`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families) struct AffineMap {
    pub(in crate::families) scale: NonZeroReal,
    pub(in crate::families) offset: FiniteReal,
}

impl AffineMap {
    pub(in crate::families) fn image(self, parameter: f64) -> f64 {
        self.scale.get().mul_add(parameter, self.offset.get())
    }

    pub(in crate::families) fn preimage(self, image: f64) -> f64 {
        (image - self.offset.get()) / self.scale.get()
    }

    /// Whether the map takes the interval `from` to the interval `to`. A
    /// negative scale pairs the lower end of one with the upper end of the
    /// other.
    pub(in crate::families) fn maps_interval(
        self,
        mut from: [f64; 2],
        to: [f64; 2],
        agrees: impl Fn(f64, f64) -> bool,
    ) -> bool {
        if self.scale.get() < 0.0 {
            from.reverse();
        }
        from.into_iter()
            .zip(to)
            .all(|(parameter, end)| agrees(self.image(parameter), end))
    }
}

/// Whether paired sites are usable: at least two in each lane, and each lane
/// strictly increases or strictly decreases.
pub(in crate::families) fn paired_sites(from: &[FiniteReal], to: &[FiniteReal]) -> bool {
    let monotone = |lane: &[FiniteReal]| {
        lane.windows(2).all(|pair| pair[0] < pair[1])
            || lane.windows(2).all(|pair| pair[0] > pair[1])
    };
    from.len() >= 2 && from.len() == to.len() && monotone(from) && monotone(to)
}

/// Whether each of `values` lies within `limits`, with the rounding `slack`.
pub(in crate::families) fn within(values: &[FiniteReal], limits: [f64; 2], slack: f64) -> bool {
    values
        .iter()
        .all(|value| (limits[0] - slack..=limits[1] + slack).contains(&value.get()))
}

/// The value that is paired with the site at `parameter`.
pub(in crate::families) fn site_image(
    pairs: impl IntoIterator<Item = [f64; 2]>,
    parameter: f64,
) -> Option<f64> {
    const SITE_TOLERANCE: f64 = 1.0e-9;
    let tolerance = SITE_TOLERANCE * (1.0 + parameter.abs());
    pairs
        .into_iter()
        .find(|[site, _]| (site - parameter).abs() <= tolerance)
        .map(|[_, image]| image)
}

/// The value between the two sites around `parameter`, in proportion to the
/// distance from each. The sites increase. A parameter outside of them has no
/// value.
pub(in crate::families) fn interpolated_image(
    pairs: impl IntoIterator<Item = [f64; 2], IntoIter: Clone>,
    parameter: f64,
) -> Option<f64> {
    let pairs = pairs.into_iter();
    let ([from, start], [to, end]) = pairs
        .clone()
        .zip(pairs.skip(1))
        .find(|([from, _], [to, _])| (*from..=*to).contains(&parameter))?;
    let fraction = cadmpeg_ir::scalar::parameter_fraction(parameter, from, to)?.get();
    let image = (end - start).mul_add(fraction, start);
    image.is_finite().then_some(image)
}

#[cfg(test)]
mod tests {
    use super::{interpolated_image, site_image, AffineMap};
    use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal};

    #[test]
    fn a_table_of_sites_has_no_value_outside_of_its_sites() {
        let pairs = [[0.0, 4.0], [1.0, 1.0], [2.0, 0.0]];
        assert_eq!(
            [-0.1, 0.0, 0.5, 1.0, 1.5, 2.0, 2.1].map(|t| interpolated_image(pairs, t)),
            [
                None,
                Some(4.0),
                Some(2.5),
                Some(1.0),
                Some(0.5),
                Some(0.0),
                None
            ]
        );
        assert_eq!(
            [0.0, 0.5, 1.0 + 1.0e-10, 2.1].map(|t| site_image(pairs, t)),
            [Some(4.0), None, Some(1.0), None]
        );
    }

    #[test]
    fn a_negative_scale_pairs_opposite_interval_ends() {
        let map = AffineMap {
            scale: NonZeroReal::new(-2.0).expect("scale"),
            offset: FiniteReal::new(10.0).expect("offset"),
        };
        assert_eq!((map.image(3.0), map.preimage(4.0)), (4.0, 3.0));
        let exact = |left, right| left == right;
        assert!(map.maps_interval([0.0, 5.0], [0.0, 10.0], exact));
        assert!(!map.maps_interval([0.0, 5.0], [10.0, 0.0], exact));
    }
}
