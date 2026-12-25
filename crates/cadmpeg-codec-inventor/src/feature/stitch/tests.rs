// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::maps::BodyForm;
use crate::feature::operation::Operation;
use crate::feature::tests::{
    raw_parameter, reference_list, test_feature, test_projection_index, test_property,
};
use crate::feature::PmDcFeatureProperty;
use crate::test_support::test_fixtures::parse;

fn boolean(ordinal: u32, value: bool) -> PmDcFeatureProperty {
    test_property(
        ordinal,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value,
        },
    )
}

fn body(ordinal: u32) -> PmDcFeatureProperty {
    test_property(
        ordinal,
        PmDcFeaturePropertyKind::SurfaceBody {
            body: crate::feature::tests::reference(9),
        },
    )
}

/// Ordinal 0 is the operand collection, 1 the result, 2 and 3 operands, and
/// 4 and 5 the Booleans.
fn properties(members: &[u32]) -> Vec<PmDcFeatureProperty> {
    vec![
        test_property(
            0,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::ObjectCollection,
                items: reference_list(members),
            },
        ),
        body(1),
        body(2),
        body(3),
        boolean(4, true),
        boolean(5, false),
    ]
}

const SLOTS: [(usize, u32); 5] = [(0, 0), (2, 1), (3, 4), (4, 20), (5, 5)];

fn parameters(centimetres: f64) -> Vec<crate::design::PmDcParameter> {
    let mut payload = (*raw_parameter(20)).clone();
    payload.model_value =
        cadmpeg_ir::scalar::FiniteReal::new(centimetres).expect("synthetic length");
    vec![crate::record_identity::Located::new(
        payload,
        crate::record_identity::RecordTypeId::try_from(
            "264d8790d011f8d10008cabc0663dc09".to_owned(),
        )
        .expect("parameter type"),
        crate::feature::tests::segment(),
        20,
    )]
}

#[test]
fn stitch_projects_operand_wrappers_and_the_result_wrapper() {
    for members in [&[3, 4][..], &[3][..]] {
        let properties = properties(members);
        let source = test_feature(0, 6, &SLOTS);
        let parameters = parameters(0.25);
        let index = test_projection_index(&properties, &parameters, &[], &[], &[], &[], &[], &[]);
        parse(&[], |ctx, _| {
            let result = project(ctx, &source, &index)
                .expect("supported Stitch Surface")
                .expect("project Stitch Surface");
            let ids = members
                .iter()
                .map(|member| properties[usize::try_from(member - 1).expect("ordinal")].id())
                .collect::<Vec<_>>();
            let operation = index.operations.borrow();
            let Operation::Stitch { bodies, gap } =
                operation.get(&source.id()).expect("stitch operation")
            else {
                panic!("stitch")
            };
            match (&bodies.form, ids.as_slice()) {
                (BodyForm::One(actual), [expected]) => assert_eq!(actual, expected),
                (BodyForm::Set { names }, expected) => assert_eq!(names, expected),
                _ => panic!("stitch operands"),
            }
            assert_eq!(*gap, PositiveLength::new(2.5));
            for (property, value) in [(4, true), (5, false)] {
                assert!(
                    matches!(properties[property].kind, PmDcFeaturePropertyKind::Boolean { value: actual, .. } if actual == value)
                );
            }
            assert_eq!(
                result
                    .bodies
                    .iter()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    .collect::<Vec<_>>(),
                [properties[1].id().as_str()]
            );
        });
    }
}
