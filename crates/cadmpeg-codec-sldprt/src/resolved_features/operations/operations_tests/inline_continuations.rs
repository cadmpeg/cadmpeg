//! Inline extrusion continuation framing.

use super::trailer_lane;
use crate::test_support::history::bare_feature;
use cadmpeg_ir::design::options::BooleanOp as Stated;

fn native_feature(class: Option<&str>) -> crate::records::Feature {
    use crate::records::{Feature, FeatureSource};

    Feature {
        source_id: FeatureSource::from_value(7),
        name: "F".into(),
        kind: "Extrude".into(),
        input_class: class.map(str::to_owned),
        ..bare_feature("native")
    }
}

#[test]
fn a_lane_that_states_the_operation_keeps_it_stated_beside_a_form_code_one_lane() {
    use crate::resolved_features::scalars::FeatureObjectNames;

    let coded_lane = |code: u32| {
        let (mut lane, _) = trailer_lane(7, &[0; 40]);
        let mut payload = vec![0; 4];
        payload.extend(code.to_le_bytes());
        payload.extend(0x8d9a_u16.to_le_bytes());
        payload.extend(&lane.native_payload[2..]);
        lane.native_payload = payload.into();
        lane.names[0].offset = 10;
        lane
    };
    let native = native_feature(Some("moICE_c"));
    for (codes, expected) in [
        ([1, 10], Some((Stated::Cut, false))),
        ([1, 1], Some((Stated::Cut, true))),
    ] {
        let lanes = codes.map(coded_lane);
        let named = lanes
            .iter()
            .map(|lane| (lane, FeatureObjectNames::new(&lane.names)))
            .collect::<Vec<_>>();
        assert_eq!(
            super::super::lane_operation(
                &native,
                &named,
                None,
                false,
                &crate::resolved_features::stream_votes::StreamVotes::default(),
                &crate::resolved_features::stream_votes::StreamVotes::default()
            ),
            expected,
            "{codes:?}"
        );
    }
}
