// SPDX-License-Identifier: Apache-2.0
//! A lofted construction surface and its place in the predecessor chain
//! (`docs/formats/solidedge.md` §4.2, §12.1).
#![allow(clippy::unwrap_used)]

use crate::loss::SolidEdgeLossCode;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::swept::{Loft, SectionForm};
use cadmpeg_ir::design::options::{BodyForm, Boolean, NativeOption};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::topology::Unstated;

use crate::feature_list::feature_id;
use crate::feature_list::sketch_id;
use crate::test_support::decode;
use crate::test_support::{
    cluster_and_map, document, part_body, profile_group, type_table, Member2d, Object,
    ProfileFrame, SKETCH_CLASSES,
};

const FLANGE: u32 = 20;
const SURFACE: u32 = 30;
/// The first profile set: section `k` is the group `SET + 10 * k`.
const SET: u32 = 100;

const PART_FORM: u16 = 1;
const OWNER_FORM: u16 = 3;
const DOUBLE_FORM: u16 = 15;
const CONSTRUCTION_FORM: u16 = 16;

fn object(id: u32, form: u16, body: Vec<u8>) -> Object {
    Object {
        id,
        form,
        flags: 0,
        body,
    }
}

/// A `Double Value Object`.
fn double(id: u32, value: f64) -> Object {
    object(id, DOUBLE_FORM, value.to_le_bytes().to_vec())
}

/// The profile object of section `index`.
fn section(index: u32) -> u32 {
    SET + 10 * index + 1
}

/// A lofted feature of `function` through the first `sections` sections, with
/// `words` at their offsets after the section list. Each offset is that of a
/// feature with no section. The operands end 444 bytes after the name.
fn lofted(function: &str, sections: u32, words: &[(usize, u32)]) -> Vec<u8> {
    let span = 20 * usize::try_from(sections).unwrap();
    let mut body = part_body(function);
    let end = body.len();
    body.resize(end + span + 444, 0);
    let mut put = |after: usize, word: u32| {
        body[end + after..end + after + 4].copy_from_slice(&word.to_le_bytes());
    };
    put(60, 0x8000_0010);
    put(64, sections);
    put(68, 0x8000_0000);
    for index in 0..sections {
        put(72 + 20 * usize::try_from(index).unwrap(), section(index));
    }
    // A list of one vertex map, three slots, an empty list, a list of one value,
    // one slot, an empty list, a list of one value, and five slots.
    for list in [72, 196, 264] {
        put(list + span, 0x8000_0010);
        put(list + span + 4, 1);
        put(list + span + 8, 0x8000_0000);
    }
    for empty in [188, 256] {
        put(empty + span, 0x8000_0010);
    }
    for slot in [104, 132, 160, 228, 296, 324, 352, 380, 408] {
        put(slot + span, 0x10);
        put(slot + span + 4, 0x8000_0000);
    }
    put(440 + span, 1);
    for &(after, word) in words {
        put(after + span, word);
    }
    body
}

/// The body of a surface through `sections` sections that names `part`, with
/// both end kinds from object `kind`.
fn surface(sections: u32, kind: u32, part: u32) -> Vec<u8> {
    lofted(
        "JMLoftedSurfaceAssocFunc",
        sections,
        &[
            (112, kind),
            (140, kind),
            (168, 402),
            (208, 404),
            (236, 403),
            (276, 404),
            (416, part),
        ],
    )
}

/// A part owner that states the last built feature `last` (§4.3).
fn owner(id: u32, last: u32) -> Object {
    let mut body = b"JMTransmigrateAssocFunction\0".to_vec();
    let end = body.len();
    body.resize(end + 72, 0);
    for (after, word) in [(60, 16_u32), (64, 0x8000_0000), (68, last)] {
        body[end + after..end + after + 4].copy_from_slice(&word.to_le_bytes());
    }
    object(id, OWNER_FORM, body)
}

/// A document of `features` with no feature navigator. It holds `sections`
/// open line sections on parallel planes and the values that [`surface`] names.
fn stored(sections: u32, features: Vec<Object>) -> DecodeResult {
    let mut objects: Vec<Object> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    for index in 0..sections {
        let step = f64::from(index);
        let frame = ProfileFrame {
            origin: [0.0, 0.0, 0.010 * step],
            normal: [0.0, 0.0, 1.0],
            x_axis: [1.0, 0.0, 0.0],
        };
        let line = [Member2d::Line([0.0, 0.001 * step, 0.050, 0.001 * step])];
        objects.extend(profile_group(
            SET + 10 * index,
            &frame,
            1,
            SET + 10 * index + 5,
            &line,
        ));
    }
    objects.extend([
        double(400, 44.0),
        double(401, 13.0),
        double(402, 1.5),
        double(403, 2.5),
        double(404, 1.0),
    ]);
    objects.extend(features);
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    let mut classes = SKETCH_CLASSES.to_vec();
    classes.extend(["Double Value Object", "CLSID_JMConstruction"]);
    decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMtypetable", type_table(&classes, &[])),
    ]))
}

fn alone(sections: u32, kind: u32) -> DecodeResult {
    let body = surface(sections, kind, 0);
    stored(
        sections,
        vec![object(SURFACE, CONSTRUCTION_FORM, body), owner(7, 0)],
    )
}

/// A lofted flange through two sections and a surface through three that
/// names `part` with one part owner.
fn after_flange(part: u32) -> DecodeResult {
    stored(
        3,
        vec![
            object(FLANGE, PART_FORM, lofted("JMLoftedFlangeAssocFunc", 2, &[])),
            object(SURFACE, CONSTRUCTION_FORM, surface(3, 400, part)),
            owner(7, 0),
        ],
    )
}

fn charges(result: &DecodeResult, code: SolidEdgeLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.note("").code)
}

fn feature(result: &DecodeResult, object: u32) -> &Feature {
    let id = feature_id(object);
    let features = &result.ir().design.features;
    features.iter().find(|feature| feature.id == id).unwrap()
}

fn loft(result: &DecodeResult) -> &Loft {
    match &feature(result, SURFACE).definition.operation {
        FeatureOperation::Loft(loft) => loft,
        other => panic!("expected a loft, found {other:?}"),
    }
}

fn section_targets(loft: &Loft) -> Vec<PickTarget> {
    loft.sections
        .iter()
        .map(|section| {
            let SectionForm::Profile(profile) = &section.form else {
                panic!("expected a profile section");
            };
            let Picks::Named(members) = &profile.picks else {
                panic!("expected a named selection");
            };
            let [pick] = members.as_slice() else {
                panic!("expected one pick");
            };
            pick.target.clone()
        })
        .collect()
}

fn sketches(count: u32) -> Vec<PickTarget> {
    (0..count)
        .map(|index| PickTarget::Sketch(sketch_id(section(index))))
        .collect()
}

fn assert_valid(result: &DecodeResult) {
    let mut ir = result.ir().clone();
    ir.source = None;
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );
}

#[test]
fn a_document_with_one_construction_object_states_a_lofted_sheet() {
    let result = alone(2, 400);
    assert_eq!(result.ir().design.features.len(), 1);
    let loft = loft(&result);
    assert_eq!(section_targets(loft), sketches(2));
    assert!(loft.guides.is_empty());
    assert_eq!(loft.output.body, Some(BodyForm::Sheet));
    assert_eq!(loft.output.boolean, Some(Boolean::NewBody));
    assert_eq!(loft.shape.closed, Some(Dimension::Literal(false)));
    let values: Vec<(&str, f64)> = loft
        .native_options
        .iter()
        .map(|(key, option)| {
            let NativeOption::Real(Dimension::Literal(value)) = option else {
                panic!("expected a real value");
            };
            (key.as_str(), value.get())
        })
        .collect();
    assert_eq!(
        values,
        [
            ("solidedge:loft_first_end_value", 1.5),
            ("solidedge:loft_last_end_value", 2.5),
        ]
    );
    assert_eq!(feature(&result, SURFACE).unstated, None);
    assert!(charges(
        &result,
        SolidEdgeLossCode::FeatureConstructionLoftAssumed
    ));
    assert!(charges(&result, SolidEdgeLossCode::FeatureChainAssumed));
    assert!(!charges(
        &result,
        SolidEdgeLossCode::FeatureConstructionLoftUnread
    ));
    assert!(!charges(&result, SolidEdgeLossCode::FeatureNavigatorAbsent));
    assert!(!charges(&result, SolidEdgeLossCode::FeatureRollbackUnread));
    assert_valid(&result);
}

#[test]
fn a_surface_that_names_the_last_feature_follows_it_and_shares_its_sketches() {
    let result = after_flange(FLANGE);
    let cadmpeg_ir::design::container::Container::Ordered { members, .. } =
        &result.ir().design.containers[0]
    else {
        panic!("expected a timeline");
    };
    let shared = [feature_id(section(0)), feature_id(section(1))];
    assert_eq!(
        *members,
        [
            shared[0].clone(),
            shared[1].clone(),
            feature_id(FLANGE),
            feature_id(SURFACE)
        ]
        .map(cadmpeg_ir::design::refs::Member::Feature)
    );
    assert_eq!(section_targets(loft(&result)), sketches(3));
    let owners: Vec<_> = result
        .ir()
        .design
        .sketches
        .iter()
        .map(|sketch| sketch.owner.clone())
        .collect();
    assert_eq!(
        owners,
        [shared[0].clone(), shared[1].clone(), feature_id(SURFACE)]
    );
    assert!(!charges(&result, SolidEdgeLossCode::SketchUnread));
    assert!(!charges(&result, SolidEdgeLossCode::FeatureRollbackUnread));
    assert_valid(&result);
}

#[test]
fn a_surface_that_names_another_object_has_no_place_in_the_chain() {
    for part in [0, 1] {
        let result = after_flange(part);
        let features = &result.ir().design.features;
        assert_eq!(features.len(), 1);
        assert_eq!(features[0].id, feature_id(FLANGE));
        assert!(charges(&result, SolidEdgeLossCode::FeatureChainAssumed));
        assert!(!charges(
            &result,
            SolidEdgeLossCode::FeatureConstructionLoftAssumed
        ));
    }
}

#[test]
fn an_unknown_end_kind_leaves_the_closed_option_unstated() {
    let result = alone(2, 401);
    assert_eq!(loft(&result).shape.closed, None);
    assert_eq!(feature(&result, SURFACE).unstated, Some(Unstated::Members));
    assert!(charges(
        &result,
        SolidEdgeLossCode::FeatureConstructionLoftUnread
    ));
}

#[test]
fn a_surface_with_one_section_stays_unresolved() {
    let result = alone(1, 400);
    let surface = feature(&result, SURFACE);
    assert!(matches!(
        surface.definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert_eq!(surface.unstated, Some(Unstated::Members));
    assert!(charges(
        &result,
        SolidEdgeLossCode::FeatureConstructionLoftUnread
    ));
    assert!(!charges(
        &result,
        SolidEdgeLossCode::FeatureConstructionLoftAssumed
    ));
}

fn flange_sections() -> Vec<(ProfileFrame, Vec<Member2d>)> {
    [0.0, 0.1]
        .into_iter()
        .map(|z| {
            (
                ProfileFrame {
                    origin: [0.0, 0.0, z],
                    normal: [0.0, 0.0, 1.0],
                    x_axis: [1.0, 0.0, 0.0],
                },
                vec![
                    Member2d::Line([0.0, 0.0, 0.05, 0.0]),
                    Member2d::Line([0.05, 0.0, 0.05, 0.03]),
                ],
            )
        })
        .collect()
}

const FLANGE_SLOTS: [(usize, f64); 5] = [
    (112, 0.002),
    (140, 2.0),
    (168, 0.003),
    (196, 0.33),
    (224, 57.0),
];

fn flange_decode(
    sections: &[(ProfileFrame, Vec<Member2d>)],
    slots: &[(usize, f64)],
    legacy: bool,
) -> DecodeResult {
    decode(crate::test_support::loft::lofted_flange_document(
        sections, slots, legacy,
    ))
}

fn flange_loft(result: &DecodeResult) -> &Loft {
    match &feature(result, 10).definition.operation {
        FeatureOperation::Loft(loft) => loft,
        other => panic!("expected a thin loft, found {other:?}"),
    }
}

#[test]
fn lofted_flange_keeps_sections_thickness_side_and_inside_radius() {
    use cadmpeg_ir::design::options::{CornerRound, Thickness, WallSide};
    for legacy in [false, true] {
        let result = flange_decode(&flange_sections(), &FLANGE_SLOTS, legacy);
        let loft = flange_loft(&result);
        assert_eq!(section_targets(loft), sketches(2));
        assert_eq!(loft.output.boolean, Some(Boolean::NewBody));
        let Some(BodyForm::Thin(wall)) = &loft.output.body else {
            panic!("thin wall");
        };
        let Thickness::OneSide {
            value: Some(Dimension::Literal(thickness)),
            side: Some(WallSide::Right),
        } = &wall.thickness
        else {
            panic!("right thickness");
        };
        let Some(CornerRound::Round(Dimension::Literal(radius))) = &wall.corner_round else {
            panic!("inside radius");
        };
        assert!((thickness.get() - 2.0).abs() < 1e-9);
        assert!((radius.get() - 3.0).abs() < 1e-9);
        let section_length = result
            .ir()
            .design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch_id(101))
            .filter_map(|entity| {
                entity
                    .definition
                    .solved_curve()
                    .and_then(cadmpeg_ir::design::ops::sketch::PlanarCurve::ends)
            })
            .map(|[a, b]| (b.u - a.u).hypot(b.v - a.v))
            .sum::<f64>();
        assert!((section_length - 80.0).abs() < 1e-9);
        let inner = radius.get();
        let outer = inner + thickness.get();
        assert!((inner * std::f64::consts::FRAC_PI_2 - 4.712_388_980_384_69).abs() < 1e-9);
        assert!(
            (std::f64::consts::FRAC_PI_4 * (outer * outer - inner * inner)
                - 12.566_370_614_359_172)
                .abs()
                < 1e-9
        );
        assert_eq!(feature(&result, 10).unstated, None);
        assert!(charges(
            &result,
            SolidEdgeLossCode::SheetMetalLoftedFlangeAssumed
        ));
        assert!(charges(
            &result,
            SolidEdgeLossCode::SheetMetalLoftedFlangeNotTransferred
        ));
        let values = &loft.native_options;
        assert!(values.iter().any(|(key, value)| key.as_str() == "solidedge:neutral_factor" && matches!(value, NativeOption::Real(Dimension::Literal(value)) if (value.get() - 0.33).abs() < 1e-9)));
        assert!(values.iter().any(|(key, value)| key.as_str()
            == "solidedge:lofted_flange_option_code"
            && *value == NativeOption::Integer(Dimension::Literal(57))));
        assert_valid(&result);
    }
}

#[test]
fn lofted_flange_without_required_sections_or_thickness_is_unresolved() {
    let sections = flange_sections();
    let missing = FLANGE_SLOTS[1..].to_vec();
    let mut zero = FLANGE_SLOTS.to_vec();
    zero[0].1 = 0.0;
    for result in [
        flange_decode(&sections[..1], &FLANGE_SLOTS, false),
        flange_decode(&sections, &missing, false),
        flange_decode(&sections, &zero, false),
    ] {
        assert!(matches!(
            feature(&result, 10).definition.operation,
            FeatureOperation::Unresolved {
                family: cadmpeg_ir::design::feature::OperationFamily::SheetMetal,
                ..
            }
        ));
        assert_eq!(feature(&result, 10).unstated, Some(Unstated::Members));
        assert!(charges(
            &result,
            SolidEdgeLossCode::SheetMetalLoftedFlangeUnread
        ));
    }
}

#[test]
fn lofted_flange_with_closed_or_curved_section_keeps_the_radius_as_native() {
    let mut closed = flange_sections();
    closed[0].1.push(Member2d::Line([0.05, 0.03, 0.0, 0.0]));
    let mut curved = flange_sections();
    curved[0].1 = vec![
        Member2d::Line([0.0, 0.0, 0.03, 0.0]),
        Member2d::Arc([0.03, 0.01, 0.01, -std::f64::consts::FRAC_PI_2, 0.0]),
    ];
    for sections in [closed, curved] {
        let result = flange_decode(&sections, &FLANGE_SLOTS, false);
        let loft = flange_loft(&result);
        let Some(BodyForm::Thin(wall)) = &loft.output.body else {
            panic!("thin wall");
        };
        assert_eq!(wall.corner_round, None);
        assert_eq!(feature(&result, 10).unstated, Some(Unstated::Members));
        assert!(charges(
            &result,
            SolidEdgeLossCode::SheetMetalLoftedFlangeUnread
        ));
        assert!(loft.native_options.iter().any(|(key, value)| key.as_str() == "solidedge:inside_bend_radius" && matches!(value, NativeOption::Length(Dimension::Literal(radius)) if (radius.get() - 3.0).abs() < 1e-9)));
    }
}

#[test]
fn lofted_flange_keeps_readable_fields_when_optional_slots_do_not_read() {
    use cadmpeg_ir::design::options::Thickness;
    for slot in [140, 168, 196, 224] {
        let slots = FLANGE_SLOTS
            .into_iter()
            .filter(|(after, _)| *after != slot)
            .collect::<Vec<_>>();
        let result = flange_decode(&flange_sections(), &slots, false);
        let Some(BodyForm::Thin(wall)) = &flange_loft(&result).output.body else {
            panic!("thin wall");
        };
        assert!(
            matches!(&wall.thickness, Thickness::OneSide { value: Some(Dimension::Literal(value)), .. } if (value.get() - 2.0).abs() < 1e-9)
        );
        assert_eq!(feature(&result, 10).unstated, Some(Unstated::Members));
        assert!(charges(
            &result,
            SolidEdgeLossCode::SheetMetalLoftedFlangeUnread
        ));
    }
}

#[test]
fn construction_loft_keeps_section_lengths_and_sheet_area() {
    use cadmpeg_ir::design::ops::sketch::SketchPlane;
    let result = alone(2, 400);
    let mut lines = Vec::new();
    for profile in [101, 111] {
        let sketch = result
            .ir()
            .design
            .sketches
            .iter()
            .find(|sketch| sketch.id == sketch_id(profile))
            .unwrap();
        let SketchPlane::Placed(plane) = &sketch.plane else {
            panic!("placed plane");
        };
        let frame = plane.resolved.as_ref().unwrap();
        let origin = frame.origin.get();
        let x = frame.x_axis.as_raw();
        let y = frame.y_axis.as_raw();
        let entity = result
            .ir()
            .design
            .sketch_entities
            .iter()
            .find(|entity| {
                entity.sketch == sketch.id
                    && entity
                        .definition
                        .solved_curve()
                        .and_then(cadmpeg_ir::design::ops::sketch::PlanarCurve::ends)
                        .is_some()
            })
            .unwrap();
        let [a, b] = entity.definition.solved_curve().unwrap().ends().unwrap();
        assert!(((b.u - a.u).hypot(b.v - a.v) - 50.0).abs() < 1e-9);
        lines.push([
            origin.x + x.x * a.u + y.x * a.v,
            origin.y + x.y * a.u + y.y * a.v,
            origin.z + x.z * a.u + y.z * a.v,
        ]);
    }
    let delta = [
        lines[1][0] - lines[0][0],
        lines[1][1] - lines[0][1],
        lines[1][2] - lines[0][2],
    ];
    assert!((delta[1] - 1.0).abs() < 1e-9);
    assert!((delta[2] - 10.0).abs() < 1e-9);
    let slant = delta[1].hypot(delta[2]);
    assert!((50.0 * slant - 502.493_781_056_044_5).abs() < 1e-9);
}

#[test]
fn construction_loft_keeps_a_closed_end_kind_and_reports_a_missing_end_value() {
    let result = stored(
        2,
        vec![
            object(SURFACE, CONSTRUCTION_FORM, surface(2, 408, 0)),
            double(408, 47.0),
            owner(7, 0),
        ],
    );
    assert_eq!(loft(&result).shape.closed, Some(Dimension::Literal(true)));
    let mut body = surface(2, 400, 0);
    let at = part_body("JMLoftedSurfaceAssocFunc").len() + 40 + 168;
    body[at..at + 4].copy_from_slice(&0_u32.to_le_bytes());
    let result = stored(
        2,
        vec![object(SURFACE, CONSTRUCTION_FORM, body), owner(7, 0)],
    );
    assert_eq!(loft(&result).sections.len(), 2);
    assert_eq!(feature(&result, SURFACE).unstated, Some(Unstated::Members));
    assert!(charges(
        &result,
        SolidEdgeLossCode::FeatureConstructionLoftUnread
    ));
}

#[test]
fn lofted_flange_reads_both_sides_and_moves_slots_after_a_third_section() {
    use cadmpeg_ir::design::options::{Thickness, WallSide};
    let mut sections = flange_sections();
    let mut third = flange_sections().pop().unwrap();
    third.0.origin[2] = 0.2;
    sections.push(third);
    for (value, expected) in [
        (1.0, Some(WallSide::Left)),
        (2.0, Some(WallSide::Right)),
        (3.0, None),
    ] {
        let mut slots = FLANGE_SLOTS;
        slots[1].1 = value;
        let result = flange_decode(&sections, &slots, false);
        let loft = flange_loft(&result);
        assert_eq!(loft.sections.len(), 3);
        let Some(BodyForm::Thin(wall)) = &loft.output.body else {
            panic!("thin wall");
        };
        let Thickness::OneSide { side, .. } = &wall.thickness else {
            panic!("one side");
        };
        assert_eq!(*side, expected);
        assert_eq!(
            charges(&result, SolidEdgeLossCode::SheetMetalLoftedFlangeUnread),
            expected.is_none()
        );
    }
}

#[test]
fn lofted_flange_keeps_unread_slot_for_unreadable_section() {
    let sections = flange_sections();
    let mut bytes =
        crate::test_support::loft::lofted_flange_document(&sections, &FLANGE_SLOTS, false);
    let second_profile = (crate::test_support::loft::LOFT_SET + 11).to_le_bytes();
    let missing_profile = 9999_u32.to_le_bytes();
    let mut patched = 0;
    let mut at = 0;
    while at + 4 <= bytes.len() {
        if bytes[at..at + 4] == second_profile {
            bytes[at..at + 4].copy_from_slice(&missing_profile);
            patched += 1;
            break;
        }
        at += 1;
    }
    assert!(patched > 0);
    let result = decode(bytes);
    let loft = flange_loft(&result);
    assert_eq!(loft.sections.len(), 2);
    let SectionForm::Profile(second) = &loft.sections[1].form else {
        panic!("expected profile section");
    };
    assert_eq!(second.picks, cadmpeg_ir::design::selection::Picks::Unread);
    assert!(charges(
        &result,
        SolidEdgeLossCode::SheetMetalLoftedFlangeUnread
    ));
}
