// SPDX-License-Identifier: Apache-2.0
use crate::feature::maps::BodyDecision;
use crate::feature::operation::{Operation, TrimSide};
use crate::feature::split::tests::property_by_index;
use cadmpeg_ir::design::ids::FeatureId;

use crate::{
    feature::{split, PmDcFeature, PmDcFeatureProperty},
    test_support::split::{plane_trim_fixture, set_version},
};

const PLANE: u32 = 42;

fn plane_id() -> FeatureId {
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "feature"),
        cadmpeg_ir::identity_key!("plane"),
    )
}

fn admit(
    source: &PmDcFeature,
    properties: &[PmDcFeatureProperty],
) -> Result<Operation, split::NativeReason> {
    read(source, properties)
}

fn read(
    source: &PmDcFeature,
    properties: &[PmDcFeatureProperty],
) -> Result<crate::feature::operation::Operation, split::NativeReason> {
    split::noted(
        source,
        property_by_index(properties),
        |ordinal| (ordinal == PLANE).then(plane_id),
        |_| None,
    )
}

#[test]
fn plane_trim_keeps_the_side_the_slot_6_control_selects() {
    for (side, version, keep) in [
        (false, 16, TrimSide::Reverse),
        (false, 19, TrimSide::Reverse),
        (false, 23, TrimSide::Reverse),
        (true, 19, TrimSide::Forward),
    ] {
        let (mut source, properties) = plane_trim_fixture(side);
        set_version(&mut source, version);
        let definition = admit(&source, &properties).expect("plane trim");
        let Operation::TrimAtPlane {
            targets,
            plane,
            keep: actual,
        } = definition
        else {
            panic!("plane trim")
        };
        assert!(
            matches!(targets.decision, BodyDecision::Unread { native } if native == properties[7].id())
        );
        assert_eq!(plane, plane_id());
        assert!(
            matches!(
                (actual, keep),
                (TrimSide::Forward, TrimSide::Forward) | (TrimSide::Reverse, TrimSide::Reverse)
            ),
            "side {side} version {version}"
        );
        let operation = read(&source, &properties).expect("plane trim");
        assert_eq!(split::output_slot(&operation), 7);
    }
}
