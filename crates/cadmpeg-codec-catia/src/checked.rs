// SPDX-License-Identifier: Apache-2.0
//! Checked direction owners and byte-extent overlap for native record invariants.

use std::marker::PhantomData;

use cadmpeg_ir::math::Vector3;
use serde::{Deserialize, Serialize};

pub(crate) trait DeviationTolerance: Copy {
    /// The largest admitted deviation of the measured length from one.
    const TOLERANCE: f64;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct RelaxedDeviation;

impl DeviationTolerance for RelaxedDeviation {
    const TOLERANCE: f64 = 1.0e-9;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ExactDeviation;

impl DeviationTolerance for ExactDeviation {
    const TOLERANCE: f64 = 1.0e-12;
}

/// Whether a measured length is one within `Tolerance`. A direction with a
/// component that is not finite has no finite length and is not admitted.
fn admits_length<Tolerance: DeviationTolerance>(length: f64) -> bool {
    (length - 1.0).abs() <= Tolerance::TOLERANCE
}

pub(crate) trait LengthMeasurement: Copy {
    /// The direction's measured length.
    fn length(value: [f64; 3]) -> f64;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SquaredLength;

impl LengthMeasurement for SquaredLength {
    fn length(value: [f64; 3]) -> f64 {
        value[0] * value[0] + value[1] * value[1] + value[2] * value[2]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct NormLength;

impl LengthMeasurement for NormLength {
    fn length(value: [f64; 3]) -> f64 {
        SquaredLength::length(value).sqrt()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HypotLength;

impl LengthMeasurement for HypotLength {
    fn length(value: [f64; 3]) -> f64 {
        value[0].hypot(value[1]).hypot(value[2])
    }
}

/// A finite direction admitted by `Measurement` of its length deviating from
/// one by at most `Tolerance`. Both the measurement and the tolerance are the
/// record grammar's, so every route into the type — literal construction,
/// derivation and serde — admits exactly the same directions.
///
/// Every measurement and tolerance admits a subset of the IR
/// [`cadmpeg_ir::units::UnitVector3`] set, whose admission is the `hypot`
/// length within `1e-9` of one. A squared length within `1e-9` of one puts
/// the norm within about `5e-10` of one, and the square-root and `hypot`
/// measurements differ from each other by a few units in the last place. The
/// type holds the admitted IR direction, so the conversion into it is total.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[f64; 3]", into = "[f64; 3]")]
pub(crate) struct UnitVector3<Tolerance: DeviationTolerance, Measurement: LengthMeasurement>(
    cadmpeg_ir::units::UnitVector3,
    PhantomData<(Tolerance, Measurement)>,
);

pub(crate) type ExactUnitVector3 = UnitVector3<ExactDeviation, SquaredLength>;

pub(crate) type ExactNormUnitVector3 = UnitVector3<ExactDeviation, NormLength>;

pub(crate) type ExactHypotUnitVector3 = UnitVector3<ExactDeviation, HypotLength>;

pub(crate) type RelaxedUnitVector3 = UnitVector3<RelaxedDeviation, SquaredLength>;

pub(crate) type RelaxedHypotUnitVector3 = UnitVector3<RelaxedDeviation, HypotLength>;

/// A finite planar direction whose `hypot` length is one within `Tolerance`.
///
/// Every tolerance is at most the `1e-9` of the IR
/// [`cadmpeg_ir::units::UnitVector2`] admission, which measures the same
/// `hypot` length. The type holds the admitted IR direction, so its quarter
/// turns and the frames placed from it are the IR's length-preserving routes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[f64; 2]", into = "[f64; 2]")]
pub(crate) struct UnitVector2<Tolerance: DeviationTolerance>(
    cadmpeg_ir::units::UnitVector2,
    PhantomData<Tolerance>,
);

pub(crate) type RelaxedUnitVector2 = UnitVector2<RelaxedDeviation>;

impl<Tolerance: DeviationTolerance> UnitVector2<Tolerance> {
    pub(crate) fn from_hypot(value: [f64; 2]) -> Option<Self> {
        admits_length::<Tolerance>(value[0].hypot(value[1])).then_some(())?;
        cadmpeg_ir::units::UnitVector2::new(value).map(|direction| Self(direction, PhantomData))
    }

    pub(crate) fn get(self) -> [f64; 2] {
        self.0.get()
    }

    #[cfg(test)]
    pub(crate) fn quarter_turn(self) -> Self {
        Self(self.0.quarter_turn(), PhantomData)
    }

    pub(crate) fn reverse_quarter_turn(self) -> Self {
        Self(self.0.reverse_quarter_turn(), PhantomData)
    }
}

impl<Tolerance: DeviationTolerance> TryFrom<[f64; 2]> for UnitVector2<Tolerance> {
    type Error = String;

    fn try_from(value: [f64; 2]) -> Result<Self, Self::Error> {
        Self::from_hypot(value)
            .ok_or_else(|| "planar direction is not a finite unit vector".to_owned())
    }
}

impl<Tolerance: DeviationTolerance> From<UnitVector2<Tolerance>> for [f64; 2] {
    fn from(value: UnitVector2<Tolerance>) -> Self {
        value.0.get()
    }
}

impl<Tolerance: DeviationTolerance, Measurement: LengthMeasurement>
    UnitVector3<Tolerance, Measurement>
{
    pub(crate) fn new(value: [f64; 3]) -> Option<Self> {
        admits_length::<Tolerance>(Measurement::length(value)).then_some(())?;
        cadmpeg_ir::units::UnitVector3::new(Vector3::from(value))
            .map(|direction| Self(direction, PhantomData))
    }

    pub(crate) fn from_scaled(stored: [f64; 3], scale: f64) -> Option<Self> {
        let length = stored[0].hypot(stored[1]).hypot(stored[2]);
        admits_length::<Tolerance>(length / scale).then_some(())?;
        Self::new(stored.map(|component| component / scale))
    }

    pub(crate) fn get(self) -> [f64; 3] {
        (*self.0.as_raw()).into()
    }
}

impl<Tolerance: DeviationTolerance, Measurement: LengthMeasurement>
    From<UnitVector3<Tolerance, Measurement>> for cadmpeg_ir::units::UnitVector3
{
    fn from(value: UnitVector3<Tolerance, Measurement>) -> Self {
        value.0
    }
}

impl<Tolerance: DeviationTolerance, Measurement: LengthMeasurement> TryFrom<[f64; 3]>
    for UnitVector3<Tolerance, Measurement>
{
    type Error = String;

    fn try_from(value: [f64; 3]) -> Result<Self, Self::Error> {
        Self::new(value).ok_or_else(|| "direction is not a finite unit vector".to_owned())
    }
}

impl<Tolerance: DeviationTolerance, Measurement: LengthMeasurement>
    From<UnitVector3<Tolerance, Measurement>> for [f64; 3]
{
    fn from(value: UnitVector3<Tolerance, Measurement>) -> Self {
        value.get()
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct UnitFrame3<Tolerance: DeviationTolerance, Measurement: LengthMeasurement>(
    cadmpeg_ir::units::OrthonormalFrame3,
    PhantomData<(Tolerance, Measurement)>,
);

impl<Tolerance: DeviationTolerance, Measurement: LengthMeasurement>
    UnitFrame3<Tolerance, Measurement>
{
    pub(crate) const X_AXIS_Y_REFERENCE: Self = Self(
        cadmpeg_ir::units::OrthonormalFrame3::X_AXIS_Y_REFERENCE,
        PhantomData,
    );

    /// Admits the frame of `axis` and `reference` when the three admitted
    /// directions form a right-handed orthonormal frame by the IR
    /// right-handed frame route: `reference · binormal` is zero and
    /// `reference × binormal` equals `axis`, each within `1e-12`.
    pub(crate) fn right_handed(
        axis: UnitVector3<Tolerance, Measurement>,
        reference: UnitVector3<Tolerance, Measurement>,
        binormal: UnitVector3<Tolerance, Measurement>,
    ) -> Option<Self> {
        cadmpeg_ir::units::OrthonormalFrame3::right_handed(axis.0, reference.0, binormal.0)
            .map(|frame| Self(frame, PhantomData))
    }

    /// The frame of three directions where `transverse` is the third direction
    /// of a right-handed frame, or its opposite.
    pub(crate) fn either_handed(
        axis: UnitVector3<Tolerance, Measurement>,
        reference: UnitVector3<Tolerance, Measurement>,
        transverse: UnitVector3<Tolerance, Measurement>,
    ) -> Option<Self> {
        [transverse.0, transverse.0.reversed()]
            .into_iter()
            .find_map(|binormal| {
                cadmpeg_ir::units::OrthonormalFrame3::right_handed(axis.0, reference.0, binormal)
            })
            .map(|frame| Self(frame, PhantomData))
    }

    pub(crate) fn axis(self) -> UnitVector3<Tolerance, Measurement> {
        UnitVector3(*self.0.axis(), PhantomData)
    }

    pub(crate) fn reference(self) -> UnitVector3<Tolerance, Measurement> {
        UnitVector3(*self.0.reference(), PhantomData)
    }
}

impl UnitFrame3<RelaxedDeviation, SquaredLength> {
    /// The largest distance of a stored axis from the product of the two
    /// directions across it.
    const AXIS_DEVIATION: f64 = 1.0e-7;

    /// The frame of an axis that is near the product of `reference` and
    /// `transverse`, or near its opposite. An axis within `2e-12` of it stays
    /// as stored, and the product replaces another one.
    pub(crate) fn beside_product(
        axis: RelaxedUnitVector3,
        reference: RelaxedUnitVector3,
        transverse: RelaxedUnitVector3,
    ) -> Option<Self> {
        use cadmpeg_ir::units::OrthonormalFrame3;
        let stored = [transverse.0, transverse.0.reversed()]
            .into_iter()
            .find_map(|binormal| {
                OrthonormalFrame3::right_handed_euclidean(axis.0, reference.0, binormal)
            });
        let frame = stored.or_else(|| {
            let mut frame =
                OrthonormalFrame3::completing_by_largest_component(reference.0, transverse.0)?;
            let axis = *axis.0.as_raw();
            if frame.axis().as_raw().dot(axis) < 0.0 {
                frame.reverse_axis();
            }
            let deviation = *frame.axis().as_raw() - axis;
            (deviation.norm() <= Self::AXIS_DEVIATION).then_some(frame)
        })?;
        Some(Self(frame, PhantomData))
    }
}

impl<Tolerance: DeviationTolerance> UnitFrame3<Tolerance, HypotLength> {
    pub(crate) fn in_xy_plane(axis: UnitVector2<Tolerance>) -> Self {
        Self(
            cadmpeg_ir::units::OrthonormalFrame3::in_xy_plane(axis.0),
            PhantomData,
        )
    }

    pub(crate) fn about_y_axis(reference: UnitVector2<Tolerance>) -> Self {
        Self(
            cadmpeg_ir::units::OrthonormalFrame3::about_y_axis(reference.0),
            PhantomData,
        )
    }
}

impl<Tolerance: DeviationTolerance, Measurement: LengthMeasurement>
    From<UnitFrame3<Tolerance, Measurement>> for cadmpeg_ir::units::OrthonormalFrame3
{
    fn from(value: UnitFrame3<Tolerance, Measurement>) -> Self {
        value.0
    }
}

/// A byte-extent width that reports its own overflow on addition.
pub(crate) trait ByteExtent: Copy + Ord {
    /// The sum, or `None` when the sum leaves the width.
    fn checked_sum(self, other: Self) -> Option<Self>;
}

impl ByteExtent for u64 {
    fn checked_sum(self, other: Self) -> Option<Self> {
        self.checked_add(other)
    }
}

impl ByteExtent for usize {
    fn checked_sum(self, other: Self) -> Option<Self> {
        self.checked_add(other)
    }
}

pub(crate) struct Extents<Extent> {
    starts: Vec<Extent>,
    reach: Vec<Extent>,
}

impl<Extent: ByteExtent> Extents<Extent> {
    pub(crate) fn new(extents: impl IntoIterator<Item = (Extent, Extent)>) -> Self {
        let mut ends = extents
            .into_iter()
            .filter_map(|(start, len)| Some((start, start.checked_sum(len)?)))
            .collect::<Vec<_>>();
        ends.sort_unstable();
        let mut starts = Vec::with_capacity(ends.len());
        let mut reach = Vec::<Extent>::with_capacity(ends.len());
        for (start, end) in ends {
            starts.push(start);
            reach.push(reach.last().map_or(end, |last| end.max(*last)));
        }
        Self { starts, reach }
    }

    fn reach_before(&self, at: Extent) -> Option<Extent> {
        let before = self.starts.partition_point(|start| *start < at);
        self.reach.get(before.checked_sub(1)?).copied()
    }

    pub(crate) fn overlap(&self, start: Extent, len: Extent) -> bool {
        start
            .checked_sum(len)
            .and_then(|end| self.reach_before(end))
            .is_some_and(|reach| start < reach)
    }

    pub(crate) fn hold(&self, start: Extent, len: Extent) -> bool {
        start
            .checked_sum(len)
            .zip(self.reach_before(start))
            .is_some_and(|(end, reach)| end <= reach)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ExactHypotUnitVector3, ExactUnitVector3, Extents, HypotLength, RelaxedDeviation,
        RelaxedHypotUnitVector3, RelaxedUnitVector2, RelaxedUnitVector3, UnitFrame3,
    };
    use cadmpeg_core::serde_erase::json;

    type RelaxedHypotFrame = UnitFrame3<RelaxedDeviation, HypotLength>;

    fn placements(pair: RelaxedUnitVector2) -> [RelaxedHypotUnitVector3; 2] {
        [
            RelaxedHypotFrame::in_xy_plane(pair).axis(),
            RelaxedHypotFrame::about_y_axis(pair).reference(),
        ]
    }

    #[test]
    fn exact_directions_reject_the_relaxed_tolerance_band() {
        let value = [0.0, 0.0, (1.0_f64 + 5.0e-10).sqrt()];
        assert!(RelaxedUnitVector3::new(value).is_some());
        assert!(ExactUnitVector3::new(value).is_none());
        assert!(json::from_value::<ExactUnitVector3>(cadmpeg_core::json!(value)).is_err());
        assert!(json::from_value::<RelaxedUnitVector3>(cadmpeg_core::json!(value)).is_ok());
    }

    #[test]
    fn scaled_directions_reject_a_rounded_length_that_hides_a_nonunit_result() {
        let smallest = f64::from_bits(1);
        assert!(ExactHypotUnitVector3::from_scaled([smallest, smallest, 0.0], smallest).is_none());
        assert_eq!(
            ExactHypotUnitVector3::from_scaled([smallest, 0.0, 0.0], smallest)
                .map(ExactHypotUnitVector3::get),
            Some([1.0, 0.0, 0.0])
        );
        for scale in [0.0, f64::NAN, f64::INFINITY, -1.0] {
            assert!(ExactHypotUnitVector3::from_scaled([1.0, 0.0, 0.0], scale).is_none());
        }
    }

    #[test]
    fn planar_placements_deserialize_wherever_the_pair_was_admitted() {
        let component = 1.0 + 6.0e-10;
        let pair = RelaxedUnitVector2::from_hypot([component, 0.0]).expect("pair inside the band");
        for placed in placements(pair) {
            let wire = json::to_value(placed).expect("serialize placed direction");
            assert_eq!(
                json::from_value::<RelaxedHypotUnitVector3>(wire)
                    .expect("a placed direction deserializes wherever its pair was admitted"),
                placed
            );
        }
        assert!(RelaxedUnitVector3::new([component, 0.0, 0.0]).is_none());
    }

    #[test]
    fn admitted_directions_convert_to_the_ir_direction_with_the_same_components() {
        fn same_ir_direction(components: [f64; 3], converted: cadmpeg_ir::units::UnitVector3) {
            let raw = *converted.as_raw();
            assert_eq!(
                [raw.x, raw.y, raw.z].map(f64::to_bits),
                components.map(f64::to_bits)
            );
            assert_eq!(
                cadmpeg_ir::units::UnitVector3::new(raw),
                Some(converted),
                "the IR admission accepts every value the codec admission accepts"
            );
        }

        let relaxed_edge = [0.0, 0.0, (1.0_f64 + 9.9e-10).sqrt()];
        let relaxed = RelaxedUnitVector3::new(relaxed_edge).expect("squared length in the band");
        same_ir_direction(relaxed.get(), relaxed.into());
        let exact_edge = [0.0, (1.0_f64 + 9.9e-13).sqrt(), 0.0];
        let exact = ExactUnitVector3::new(exact_edge).expect("squared length in the band");
        same_ir_direction(exact.get(), exact.into());
        let norm =
            super::ExactNormUnitVector3::new([0.6, 0.8 + 9.0e-13, 0.0]).expect("norm in the band");
        same_ir_direction(norm.get(), norm.into());
        let hypot = RelaxedHypotUnitVector3::new([1.0 + 9.9e-10, 0.0, 0.0]).expect("hypot band");
        same_ir_direction(hypot.get(), hypot.into());
        let exact_hypot =
            ExactHypotUnitVector3::new([0.0, 0.0, -1.0 - 9.0e-13]).expect("hypot band");
        same_ir_direction(exact_hypot.get(), exact_hypot.into());
        for constant in [
            RelaxedHypotFrame::X_AXIS_Y_REFERENCE.axis(),
            RelaxedHypotFrame::X_AXIS_Y_REFERENCE.reference(),
        ] {
            same_ir_direction(constant.get(), constant.into());
        }

        let pair = RelaxedUnitVector2::from_hypot([0.6 * (1.0 + 9.9e-10), 0.8 * (1.0 + 9.9e-10)])
            .expect("pair inside the band");
        for turned in [pair, pair.quarter_turn(), pair.reverse_quarter_turn()] {
            for placed in placements(turned) {
                assert_eq!(RelaxedHypotUnitVector3::new(placed.get()), Some(placed));
                same_ir_direction(placed.get(), placed.into());
            }
        }
        let [first, second] = pair.get();
        assert_eq!(pair.quarter_turn().get(), [-second, first]);
        assert_eq!(pair.reverse_quarter_turn().get(), [second, -first]);
        assert_eq!(
            placements(pair)[1].get().map(f64::to_bits),
            [first, 0.0, second].map(f64::to_bits)
        );
    }

    #[test]
    fn right_handed_frames_hold_the_directions_they_admitted() {
        let axis = ExactUnitVector3::new([0.0, 0.0, 1.0]).expect("unit");
        let reference = ExactUnitVector3::new([1.0, 0.0, 0.0]).expect("unit");
        let binormal = ExactUnitVector3::new([0.0, 1.0, 0.0]).expect("unit");
        let reversed = ExactUnitVector3::new([0.0, -1.0, 0.0]).expect("unit");
        let tilted = ExactUnitVector3::new([1.0, 0.0, 2.0e-9]).expect("unit");
        let skewed = ExactUnitVector3::new([2.0e-9, 1.0, 0.0]).expect("unit");
        let frame = UnitFrame3::right_handed(axis, reference, binormal).expect("right-handed");
        assert_eq!((frame.axis(), frame.reference()), (axis, reference));
        assert_eq!(
            cadmpeg_ir::units::OrthonormalFrame3::from(frame),
            cadmpeg_ir::units::OrthonormalFrame3::right_handed(
                axis.into(),
                reference.into(),
                binormal.into(),
            )
            .expect("right-handed")
        );
        assert!(UnitFrame3::right_handed(axis, reference, reversed).is_none());
        assert!(UnitFrame3::right_handed(axis, tilted, binormal).is_none());
        assert!(UnitFrame3::right_handed(axis, reference, skewed).is_none());
    }

    #[test]
    fn an_extent_index_agrees_with_each_pair() {
        let extents = [
            (0, 10),
            (2, 3),
            (5, 0),
            (5, 5),
            (9, 1),
            (usize::MAX - 1, 4),
            (usize::MAX, 0),
        ];
        for count in 0..=extents.len() {
            let owners = &extents[..count];
            let index = Extents::new(owners.iter().rev().copied());
            for start in (0..12).chain([usize::MAX - 1, usize::MAX]) {
                for len in [0, 1, 3, 5, 8, usize::MAX] {
                    let pairs = owners.iter().filter_map(|&(owner, owner_len)| {
                        Some((
                            (owner, owner.checked_add(owner_len)?),
                            (start, start.checked_add(len)?),
                        ))
                    });
                    assert_eq!(
                        index.hold(start, len),
                        pairs
                            .clone()
                            .any(|(owner, other)| owner.0 < other.0 && other.1 <= owner.1),
                        "{owners:?} {start} {len}"
                    );
                    assert_eq!(
                        index.overlap(start, len),
                        pairs
                            .clone()
                            .any(|(owner, other)| owner.0 < other.1 && other.0 < owner.1),
                        "{owners:?} {start} {len}"
                    );
                }
            }
        }
    }
}
