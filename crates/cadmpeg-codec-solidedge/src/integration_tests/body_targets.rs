// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::{Boolean, Targets};

use crate::features::{feature_id, Kind, Listed};
use crate::test_support::{extent_document, Member2d, ProfileFrame, Slot, Slots};
use crate::SolidEdgeCodec;

#[test]
fn join_and_cut_targets_use_the_shared_input_body_proof() {
    for cut in [false, true] {
        let function = if cut {
            "JMCutoutFunction"
        } else {
            "JMProtrusionFunction"
        };
        let bytes = extent_document(
            function,
            &ProfileFrame {
                origin: [0.0; 3],
                normal: [0.0, 0.0, 1.0],
                x_axis: [1.0, 0.0, 0.0],
            },
            &[
                Member2d::Line([0.0, 0.0, 0.01, 0.0]),
                Member2d::Line([0.01, 0.0, 0.01, 0.01]),
                Member2d::Line([0.01, 0.01, 0.0, 0.01]),
                Member2d::Line([0.0, 0.01, 0.0, 0.0]),
            ],
            Slots {
                kind: Slot::Double(1.0),
                side: Slot::Double(1.0),
                third: Slot::Double(0.01),
                angle: Slot::Empty,
            },
        );
        let decoded = SolidEdgeCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let mut ir = decoded.ir().clone();
        let feature = &mut ir.design.features[0];
        feature.id = feature_id(1);
        let FeatureOperation::Extrude(op) = &mut feature.definition.operation else {
            panic!("expected extrusion");
        };
        op.output = crate::extents::output(cut);
        let listed = [
            Listed {
                object: 0,
                kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
                suppressed: Some(false),
            },
            Listed {
                object: 1,
                kind: Kind::Function(Some(function.to_owned())),
                suppressed: Some(false),
            },
        ];
        let names = BTreeMap::from([(0, "First".to_owned())]);
        crate::body_targets::project(&listed, Some("First"), &names, &mut ir);
        let FeatureOperation::Extrude(op) = &ir.design.features[0].definition.operation else {
            panic!("expected extrusion");
        };
        assert!(matches!(
            op.output.boolean,
            Some(Boolean::Apply {
                targets: Some(Targets::All),
                ..
            })
        ));
    }
}
