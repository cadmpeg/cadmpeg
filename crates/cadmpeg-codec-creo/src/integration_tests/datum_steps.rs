// SPDX-License-Identifier: Apache-2.0
use crate::loss::CreoLossCode;
use crate::test_support::datum_steps::{
    coordinate_entity, curve_group, datum_row, plane_table, positional_coordinate_entity, XY,
};
use crate::test_support::{build_prt, decode_prt, test_design as design};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::CadIr;

const ROTATED: [f64; 12] = [0., 1., 0., 0., 0., 1., 1., 0., 0., 1., 2., 3.];
const XZ: [f64; 12] = [0., 1., 0., 0., 0., 1., 1., 0., 0., 0., 0., 0.];

fn charges(result: &DecodeResult, code: CreoLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|note| note.code == code.kind())
}

fn coordinate_frame(result: &DecodeResult) -> Option<&FrameValue> {
    let FeatureOperation::Datum(datum) = &design::feature(result.ir(), 3).definition.operation
    else {
        panic!("coordinate-system datum");
    };
    let DatumElement::Frame(frame) = &datum.element else {
        panic!("frame");
    };
    frame.resolved.as_ref()
}

#[test]
fn act_entity_places_an_unnamed_coordinate_system_and_charges_only_asymmetric_axes() {
    let forms: [fn([f64; 12]) -> Vec<u8>; 2] = [coordinate_entity, positional_coordinate_entity];
    for entity in forms {
        for (values, assumed) in [(XY, false), (ROTATED, true)] {
            let result = decode_prt(&build_prt(
                "c",
                &[
                    ("AllFeatur", datum_row(3, 979)),
                    ("ActEntity", entity(values)),
                ],
            ));
            let frame = coordinate_frame(&result).expect("a placed frame");
            assert_eq!(frame.origin.as_raw().x, values[9]);
            assert_eq!(
                charges(&result, CreoLossCode::FeatureCoordinateSystemAxesAssumed),
                assumed
            );
            assert!(charges(&result, CreoLossCode::FeatureDatumDefinitionUnread));
        }
    }
}

#[test]
fn a_native_datum_curve_names_its_unread_definition() {
    let result = decode_prt(&build_prt(
        "c",
        &[
            ("AllFeatur", datum_row(3, 949)),
            ("ActEntity", curve_group(3)),
        ],
    ));
    assert!(matches!(
        design::feature(result.ir(), 3).definition.operation,
        FeatureOperation::Native { .. }
    ));
    assert!(charges(&result, CreoLossCode::FeatureDatumDefinitionUnread));
}

/// Sections that each name `feature` as their owner and hold two segments and
/// one dimension.
fn owned_sections(feature: u8, count: usize) -> Vec<u8> {
    let mut section = b"\xe0\x01feat_id\0".to_vec();
    section.push(feature);
    section.extend_from_slice(
        b"\xe0\x00ref_model_info\0\xe1\
          segtab_ptr\0\xf8\x02\xf7\x01\xfb\xe2schema\xf2\xf7\x01\xe2",
    );
    for row in [[2, 0, 0, 0, 7, 8], [25, 0, 0, 0, 8, 9]] {
        section.extend_from_slice(&row);
        section.extend_from_slice(&[0xf6, 0, 0, 0xf6, 0xf6, 42, 0xe2, 0xe3]);
    }
    section.extend_from_slice(
        b"dimtab_ptr\0\xf8\x01\xf7\x58\xfb\xe2\
          \xe0\x01type\0\x02\xe0\x01value\0\xe4\
          \xe0\x01direct\0\x00\xe0\x01aux_value\0\x0f\
          \xe0\x01ext_id\0\x2a\xe0\x00relat_ptr\0",
    );
    [b"feat_defs_949\0".to_vec(), section.repeat(count)].concat()
}

#[test]
fn a_datum_curve_is_a_sketch_step_only_with_one_section_of_its_own() {
    use cadmpeg_ir::design::parameter::ParameterOwner;
    for count in [1, 2] {
        let result = decode_prt(&build_prt(
            "c",
            &[
                ("AllFeatur", datum_row(3, 949)),
                ("ActEntity", curve_group(3)),
                ("FeatDefs", owned_sections(3, count)),
            ],
        ));
        let ir = result.ir();
        let step = design::feature(ir, 3);
        let sketched = count == 1;
        assert_eq!(ir.design.sketches.len(), count);
        if sketched {
            let sketch = ir.design.sketches.first().expect("one sketch");
            assert_eq!(
                step.definition.operation,
                FeatureOperation::Sketch(sketch.id.clone())
            );
            assert_eq!(sketch.owner, step.id);
            assert_eq!(ir.design.features.len(), 1);
            assert!(!ir.design.parameters.is_empty());
            for parameter in &ir.design.parameters {
                assert_eq!(
                    parameter.owner,
                    Some(ParameterOwner::Feature(step.id.clone()))
                );
            }
        } else {
            assert!(matches!(
                step.definition.operation,
                FeatureOperation::Native { .. }
            ));
            assert_eq!(ir.design.features.len(), 1 + count);
        }
        for code in [
            CreoLossCode::FeatureDatumDefinitionUnread,
            CreoLossCode::FeatureNativeSemantics,
        ] {
            assert_eq!(charges(&result, code), !sketched);
        }
        assert_eq!(
            cadmpeg_test_support::wire::coverage_count(
                result.report(),
                crate::coverage::TRANSFERRED_NATIVE_FEATURE_COUNT.as_str(),
            ),
            usize::from(!sketched)
        );
    }
}

#[test]
fn an_unnamed_coordinate_system_refuses_duplicate_entity_frames() {
    let entity = coordinate_entity(XY);
    let result = decode_prt(&build_prt(
        "c",
        &[
            ("AllFeatur", datum_row(3, 979)),
            ("ActEntity", [entity.clone(), entity].concat()),
        ],
    ));
    assert_eq!(coordinate_frame(&result), None);
    assert!(charges(&result, CreoLossCode::FeatureDatumDefinitionUnread));
    assert!(!charges(
        &result,
        CreoLossCode::FeatureCoordinateSystemAxesAssumed
    ));
}

#[test]
fn a_datum_definition_row_admits_and_places_an_unnamed_plane() {
    let result = decode_prt(&build_prt(
        "c",
        &[
            ("AllFeatur", datum_row(5, 923)),
            ("FeatDefsDtm", plane_table(5, XZ, &[(514, 0., None)])),
        ],
    ));
    let plane = design::datum_plane(design::feature(result.ir(), 5)).expect("a placed plane");
    let normal: [f64; 3] = cadmpeg_ir::math::Vector3::from(plane.normal).into();
    assert_eq!(normal, [0., 1., 0.]);
    assert!(!charges(
        &result,
        CreoLossCode::FeatureDatumDefinitionUnread
    ));
    assert!(!charges(&result, CreoLossCode::FeatureDatumPlaneUnplaced));
}

#[test]
fn a_datum_sketch_row_owns_points_and_axes_too() {
    for entity_type in [1, 11, 41] {
        let mut group = curve_group(3);
        let at = group.iter().rposition(|byte| *byte == 41).expect("a type");
        group[at] = entity_type;
        let result = decode_prt(&build_prt(
            "c",
            &[("AllFeatur", datum_row(3, 949)), ("ActEntity", group)],
        ));
        assert!(
            design::find_feature(result.ir(), 3).is_some(),
            "entity type {entity_type}"
        );
    }
}

#[test]
fn a_datum_row_without_a_record_of_its_class_and_feature_is_not_a_step() {
    let plane = |feature| plane_table(feature, XZ, &[(514, 0., None)]);
    for (class, section, body) in [
        (923, "FeatDefsDtm", plane(6)),
        (949, "FeatDefsDtm", plane(3)),
        (923, "ActEntity", curve_group(3)),
        (949, "ActEntity", curve_group(5)),
        (949, "ActEntity", coordinate_entity(XY)),
        (979, "ActEntity", curve_group(3)),
    ] {
        let result = decode_prt(&build_prt(
            "c",
            &[("AllFeatur", datum_row(3, class)), (section, body)],
        ));
        assert!(
            design::find_feature(result.ir(), 3).is_none(),
            "class {class} beside {section}"
        );
    }
}

pub(super) fn nist_ctc_01_lists_every_datum_row(ir: &CadIr) {
    for plane in [
        1, 3, 5, 42, 104, 327, 334, 404, 611, 619, 2081, 2224, 2234, 3546, 3647,
    ] {
        assert!(
            design::datum_plane(design::feature(ir, plane)).is_some(),
            "plane {plane}"
        );
    }
    for other in [7, 41, 326, 610, 2223, 3545] {
        assert!(design::find_feature(ir, other).is_some(), "datum {other}");
    }
}

#[test]
fn feat_defs_dtm_steps_keep_all_featur_order_after_one_definition_is_unread() {
    let table = plane_table(5, XZ, &[(514, 0., None)]);
    for bad in [false, true] {
        let mut table = table.clone();
        if bad {
            let label = b"\xe0\x02local_sys\0\xf9\x04\x03";
            let at = table.windows(label.len()).position(|b| b == label).unwrap() + label.len();
            table[at] = 0xf6;
        }
        let result = decode_prt(&build_prt(
            "c",
            &[
                (
                    "AllFeatur",
                    [datum_row(5, 923), vec![0xe3], datum_row(1, 923)].concat(),
                ),
                ("FeatDefsDtm", table),
            ],
        ));
        let [Container::Ordered { members, .. }] = result.ir().design.containers.as_slice() else {
            panic!("one timeline");
        };
        let order = members
            .iter()
            .map(|member| match member {
                Member::Feature(feature) => feature.as_str(),
                member @ Member::Container(_) => panic!("a feature: {member:?}"),
            })
            .collect::<Vec<_>>();
        assert_eq!(order, ["creo:model:feature#5", "creo:model:feature#1"]);
        assert!(design::datum_plane(design::feature(result.ir(), 5)).is_some());
        assert_eq!(charges(&result, CreoLossCode::DatumRecordUnread), bad);
        if bad {
            assert!(charges(&result, CreoLossCode::FeatureDatumDefinitionUnread));
            assert_eq!(design::datum_plane(design::feature(result.ir(), 1)), None);
        }
    }
}

#[test]
fn datum_only_length_units_are_assumed_only_for_a_placed_value() {
    for (unit, scale) in [(None, 1.), (Some(0x36), 25.4)] {
        for placed in [false, true] {
            let mut sections = vec![
                ("AllFeatur", datum_row(3, 979)),
                (
                    "ActEntity",
                    coordinate_entity(if placed { ROTATED } else { [0.; 12] }),
                ),
            ];
            if let Some(unit) = unit {
                let mut body = b"_principal_sys_units_id\0".to_vec();
                body.push(unit);
                sections.push(("BasicData", body));
            }
            let result = decode_prt(&build_prt("c", &sections));
            assert_eq!(
                charges(&result, CreoLossCode::GeometryLengthUnitAssumed),
                unit.is_none() && placed
            );
            assert_eq!(
                coordinate_frame(&result).map(|f| f.origin.as_raw().x),
                placed.then_some(scale)
            );
            let unplaced = cadmpeg_test_support::wire::coverage_count(
                result.report(),
                crate::coverage::TRANSFERRED_UNRESOLVED_DATUM_COORDINATE_SYSTEM_FEATURE_COUNT
                    .as_str(),
            );
            assert_eq!(unplaced, usize::from(!placed));
        }
    }
}

#[test]
fn a_live_datum_parent_must_project_as_a_plane() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::selection::{OrderedSelection, Picks};
    let mut frame = XY;
    *frame.get_mut(11).unwrap() = 3.;
    for class in [923, 979] {
        let mut entity = coordinate_entity(XY);
        *entity.get_mut(1).unwrap() = 1;
        *entity.last_mut().unwrap() = 1;
        let result = decode_prt(&build_prt(
            "c",
            &[
                (
                    "AllFeatur",
                    [datum_row(1, class), vec![0xe3], datum_row(5, 923)].concat(),
                ),
                ("FeatDefsDtm", plane_table(5, frame, &[(503, 3., Some(2))])),
                ("ActEntity", entity),
            ],
        ));
        let FeatureOperation::Datum(datum) = &design::feature(result.ir(), 5).definition.operation
        else {
            panic!("datum plane");
        };
        let DatumElement::Plane(plane) = &datum.element else {
            panic!("plane");
        };
        assert_eq!(plane.resolved.as_ref().unwrap().origin.as_raw().z, 3.);
        assert_eq!(
            matches!(
                plane.inputs.first().and_then(|i| i.reference.as_ref()),
                Some(InputReference::Picks(OrderedSelection {
                    picks: Picks::Unread,
                    ..
                }))
            ),
            class == 979
        );
        assert_eq!(
            charges(&result, CreoLossCode::FeatureDatumDefinitionUnread),
            class == 979
        );
    }
}
