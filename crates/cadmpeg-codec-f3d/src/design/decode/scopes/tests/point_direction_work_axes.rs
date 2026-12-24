// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;

use crate::bytes::reference_fields::ReadField;
use crate::design::decode::scopes::point_data::POINT_DATA_TYPE_GUID;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::work_axes::{DesignWorkAxisConstruction, DesignWorkAxisSource};
use crate::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID;
use crate::test_support::indexed_header;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::names::{Base64Bytes, NativeNameValue};
use cadmpeg_ir::design::selection::{PickTarget, Picks};

const CARRIER: u32 = 40;
const FIRST_INPUT: u32 = 41;
const SECOND_INPUT: u32 = 42;
const RECIPE_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";
const DIRECT_SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
/// A `refType` to which the decoder assigns no construction rule.
const UNASSIGNED_RULE: u32 = 7;

enum Input {
    Plain(u32),
    Typed(u32),
    Classed(u32, &'static str),
    CrossSegment(u32),
    Null,
}

struct Carrier {
    class_tag: [u8; 3],
    leading: u8,
    version: u32,
    value_count: u32,
    values: [f64; 8],
    reference_type: u32,
    inputs: Vec<Input>,
}

impl Carrier {
    fn new(values: [f64; 8], reference_type: u32) -> Self {
        Self {
            class_tag: *b"421",
            leading: 0,
            version: 1,
            value_count: 8,
            values,
            reference_type,
            inputs: vec![Input::Plain(FIRST_INPUT), Input::Plain(SECOND_INPUT)],
        }
    }

    fn write(&self, bytes: &mut Vec<u8>) -> usize {
        let start = bytes.len();
        indexed_header(bytes, self.class_tag, CARRIER);
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&[self.leading, 0]);
        bytes.extend_from_slice(&self.value_count.to_le_bytes());
        for value in self.values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&self.reference_type.to_le_bytes());
        if self.version == 4 {
            bytes.push(0);
        }
        if self.version != 1 {
            for value in [-1.0_f64; 3] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.extend_from_slice(
            &u32::try_from(self.inputs.len())
                .expect("fixture input count fits u32")
                .to_le_bytes(),
        );
        for input in &self.inputs {
            if matches!(input, Input::Null) {
                bytes.push(0);
                continue;
            }
            bytes.push(1);
            match input {
                Input::Plain(target) => {
                    bytes.extend_from_slice(&u64::from(*target).to_le_bytes());
                }
                Input::Typed(target) => {
                    bytes.extend_from_slice(&u64::from(*target).to_le_bytes());
                    bytes.extend_from_slice(&36u32.to_le_bytes());
                    bytes.extend_from_slice(RECIPE_GUID.as_bytes());
                }
                Input::Classed(target, class) => {
                    bytes.extend_from_slice(&u64::from(*target).to_le_bytes());
                    bytes.extend_from_slice(&36u32.to_le_bytes());
                    bytes.extend_from_slice(class.as_bytes());
                }
                Input::CrossSegment(target) => {
                    bytes.extend_from_slice(&u64::from(*target).to_le_bytes());
                    bytes.extend_from_slice(&[0, 1]);
                    bytes.extend_from_slice(&7u32.to_le_bytes());
                    continue;
                }
                Input::Null => panic!("written above"),
            }
            bytes.extend_from_slice(&[0, 0]);
        }
        bytes.extend_from_slice(&[0, 0, 1, 0, 0, 0]);
        indexed_header(bytes, *b"260", CARRIER);
        start
    }
}

fn write_point_data(bytes: &mut Vec<u8>, record_index: u32, point: [f64; 3]) -> usize {
    indexed_header(bytes, *b"433", record_index);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&[0; 16]);
    bytes.push(0);
    let point_at = bytes.len();
    for value in point {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&10u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&77u64.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    indexed_header(bytes, *b"260", record_index);
    point_at
}

fn work_axis_scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:test/BulkStream.dat:work-axis#1",
        DesignFeatureKind::WorkAxis,
        1,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![
                CARRIER,
                FIRST_INPUT,
                SECOND_INPUT,
            ]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}

fn carrier_types(version: u32) -> crate::design::decode::meta::StreamTypes<'static> {
    crate::design::decode::meta::StreamTypes::from_iter([(
        u64::from(CARRIER),
        (POINT_DIRECTION_TYPE_GUID, version),
    )])
}

struct ReadAxis {
    evidence: DesignWorkAxisConstruction,
    stated: crate::design::datum::axis::Axis,
    ir: cadmpeg_ir::CadIr,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    fidelity: cadmpeg_ir::SourceFidelity,
}

/// The work axis that the design states: none where the scope stores neither
/// a line nor a reference.
struct StatedAxis<'a>(&'a crate::design::datum::axis::Axis);

impl<'a> StatedAxis<'a> {
    fn origin(&self) -> Option<&'a cadmpeg_ir::units::FinitePoint3> {
        self.0.line.as_ref().map(|line| &line.origin)
    }
    fn direction(&self) -> Option<cadmpeg_ir::math::Vector3> {
        self.0.line.as_ref().map(|line| *line.direction.as_raw())
    }
    fn geometry(&self) -> Option<&'a cadmpeg_ir::design::construction::AxisValue> {
        self.0.line.as_ref()
    }
    fn inputs(&self) -> &'a [cadmpeg_ir::design::construction::ConstructionInput] {
        &self.0.inputs
    }
}

impl ReadAxis {
    fn axis(&self) -> Option<StatedAxis<'_>> {
        (self.stated.line.is_some() || !self.stated.inputs.is_empty())
            .then_some(StatedAxis(&self.stated))
    }
    fn has_loss(&self, code: F3dLossCode) -> bool {
        self.losses.iter().any(|loss| loss.code == code.kind())
    }
}

fn read(bytes: &[u8], types: &crate::design::decode::meta::StreamTypes<'_>) -> ReadAxis {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, source) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut scope = work_axis_scope();
    let mut parts = Vec::new();
    let carrier_version = types.get(&u64::from(CARRIER)).map_or(1, |(_, v)| *v);
    let point_version = types.get(&u64::from(FIRST_INPUT)).map_or(1, |(_, v)| *v);
    let classes = HashMap::from([
        (421, (POINT_DIRECTION_TYPE_GUID, carrier_version)),
        (443, (POINT_DIRECTION_TYPE_GUID, carrier_version)),
        (433, (POINT_DATA_TYPE_GUID, point_version)),
    ]);
    let evidence = super::super::work_axes::decode_work_axis(
        &ctx,
        source,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        &scope,
        "test/BulkStream.dat",
        super::super::work_axes::WorkAxisRegistrations {
            entities: types,
            classes: &classes,
        },
        &mut parts,
    )
    .unwrap();
    if let crate::records::feature::scope::DesignScopePayloadMut::WorkAxis(slot) =
        scope.payload_mut()
    {
        *slot = Some(evidence.clone());
    }
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut native = crate::native::F3dNative::default();
    let mut fidelity = cadmpeg_ir::SourceFidelity::for_root(source);
    let mut losses = Vec::new();
    let stated = crate::design::datum::axis::read(&ctx, &scope, &mut losses).unwrap();
    native.design_parameter_scopes.push(scope);
    native
        .store(
            &ctx,
            ir.native.namespace_any_mut(cadmpeg_ir::codec_id!("f3d")),
        )
        .unwrap();
    for part in parts {
        losses.push(part.commit(&ctx, &mut ir, &mut fidelity).unwrap());
    }
    ctx.finish_session().unwrap();
    ReadAxis {
        evidence,
        stated,
        ir,
        losses,
        fidelity,
    }
}

fn unassigned_rule_values() -> [f64; 8] {
    [1.5, -2.0, 3.25, 0.6, 0.0, 0.8, 0.0, 0.0]
}

#[test]
fn point_direction_carrier_supplies_the_solved_axis_of_an_unassigned_rule() {
    for class_tag in [*b"421", *b"443"] {
        let mut bytes = Vec::new();
        Carrier {
            class_tag,
            ..Carrier::new(unassigned_rule_values(), UNASSIGNED_RULE)
        }
        .write(&mut bytes);
        let read = read(&bytes, &carrier_types(1));
        let axis = read.axis().unwrap();
        let origin = axis.origin().unwrap().get();
        assert!(
            (origin.x - 15.0).abs() < 1.0e-12
                && (origin.y + 20.0).abs() < 1.0e-12
                && (origin.z - 32.5).abs() < 1.0e-12
        );
        assert!(read.has_loss(F3dLossCode::FeatureWorkAxisRuleUnassigned));
        assert_eq!(axis.inputs().len(), 2);
        assert!(axis.inputs().iter().all(|input| input.role.is_none()));
        let source = &read.evidence.candidates[0].source;
        assert!(
            matches!(source, Some(DesignWorkAxisSource::PointDirection {reference_type: ReadField::Value(UNASSIGNED_RULE), inputs, ..}) if inputs.references.len() == 2 && inputs.references[0].local().unwrap().0 == u64::from(FIRST_INPUT))
        );
    }
}

const NORMAL_AT_POINT_LINE: [f64; 8] = [2.0, 2.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// The axis that a `refType` 18 carrier of `version` with `inputs` states,
/// where `points` gives the point-data records that the inputs name.
fn normal_at_point(version: u32, inputs: Vec<Input>, points: &[(u32, [f64; 3])]) -> ReadAxis {
    let mut bytes = Vec::new();
    Carrier {
        version,
        inputs,
        ..Carrier::new(NORMAL_AT_POINT_LINE, 18)
    }
    .write(&mut bytes);
    let mut types = carrier_types(version);
    for (record, point) in points {
        write_point_data(&mut bytes, *record, *point);
        types.insert(u64::from(*record), (POINT_DATA_TYPE_GUID, 1));
    }
    read(&bytes, &types)
}

#[test]
fn normal_to_face_at_point_rule_states_the_face_perpendicular_and_the_point_coincident() {
    use cadmpeg_ir::design::construction::{InputRole, Relation, Subject};
    for (version, inputs, points) in [
        (
            1,
            vec![Input::Plain(FIRST_INPUT), Input::Plain(SECOND_INPUT)],
            vec![],
        ),
        (
            4,
            vec![Input::Plain(FIRST_INPUT), Input::Plain(SECOND_INPUT)],
            vec![],
        ),
        (
            4,
            vec![Input::Typed(FIRST_INPUT), Input::Plain(SECOND_INPUT)],
            vec![],
        ),
        (
            4,
            vec![Input::Plain(FIRST_INPUT), Input::Plain(SECOND_INPUT)],
            vec![(SECOND_INPUT, [2.0, 2.0, 1.0])],
        ),
    ] {
        let read = normal_at_point(version, inputs, &points);
        let axis = read.axis().unwrap();
        assert!((axis.origin().unwrap().get().z - 10.0).abs() < 1.0e-12);
        assert!((axis.direction().unwrap().z - 1.0).abs() < 1.0e-12);
        let roles = axis
            .inputs()
            .iter()
            .map(|input| input.role.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            roles,
            [Relation::Perpendicular, Relation::Coincident].map(|relation| Some(InputRole {
                subject: Subject::Whole,
                relation,
            }))
        );
        assert!(read.has_loss(F3dLossCode::FeatureWorkAxisNormalAtPointRolesAssumed));
        assert!(!read.has_loss(F3dLossCode::FeatureWorkAxisRuleUnassigned));
    }
}

#[test]
fn normal_to_face_at_point_rule_with_contradicting_inputs_keeps_unknown_roles() {
    for (inputs, points) in [
        (vec![Input::Plain(FIRST_INPUT)], vec![]),
        (
            vec![
                Input::Plain(FIRST_INPUT),
                Input::Plain(SECOND_INPUT),
                Input::Plain(FIRST_INPUT),
            ],
            vec![],
        ),
        (vec![Input::Null, Input::Plain(SECOND_INPUT)], vec![]),
        (vec![Input::Plain(FIRST_INPUT), Input::Null], vec![]),
        (
            vec![Input::Plain(FIRST_INPUT), Input::Typed(SECOND_INPUT)],
            vec![],
        ),
        (
            vec![Input::Plain(FIRST_INPUT), Input::Plain(SECOND_INPUT)],
            vec![(FIRST_INPUT, [2.0, 2.0, 1.0])],
        ),
        (
            vec![Input::Plain(FIRST_INPUT), Input::Plain(SECOND_INPUT)],
            vec![(SECOND_INPUT, [5.0, 5.0, 5.0])],
        ),
    ] {
        let read = normal_at_point(4, inputs, &points);
        let axis = read.axis().unwrap();
        assert!(axis.inputs().iter().all(|input| input.role.is_none()));
        assert!(read.has_loss(F3dLossCode::FeatureWorkAxisRuleUnassigned));
        assert!(!read.has_loss(F3dLossCode::FeatureWorkAxisNormalAtPointRolesAssumed));
    }
}

#[test]
fn work_axis_nonzero_leading_block_keeps_the_old_line_with_a_layout_assumption() {
    for leading in [1, 255] {
        let mut bytes = Vec::new();
        Carrier {
            leading,
            ..Carrier::new([0.0, 0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 0.0], UNASSIGNED_RULE)
        }
        .write(&mut bytes);
        let result = read(&bytes, &carrier_types(1));
        let axis = result.axis().unwrap();
        assert!((axis.origin().unwrap().get().z - 20.0).abs() < 1.0e-12);
        assert!((axis.direction().unwrap().z - 1.0).abs() < 1.0e-12);
        assert_eq!(
            result.evidence.candidates[0].prefix.leading_block,
            ReadField::Value(leading)
        );
        assert!(result
            .losses
            .iter()
            .any(|loss| loss.code.to_string()
                == "f3d/feature.work-axis-leading-block-layout-assumed"));
        assert_eq!(result.ir.native_unknowns("f3d").unwrap().len(), 1);
    }
}

#[test]
fn work_axis_missing_competing_carrier_does_not_establish_unique_geometry() {
    let mut bytes = Vec::new();
    Carrier::new(unassigned_rule_values(), 18).write(&mut bytes);
    let mut types = carrier_types(1);
    types.insert(u64::from(FIRST_INPUT), (POINT_DIRECTION_TYPE_GUID, 1));
    let result = read(&bytes, &types);
    assert!(result.axis().is_none());
    assert_eq!(result.evidence.candidates.len(), 2);
    let missing = &result.evidence.candidates[1];
    assert_eq!(missing.record_index, Some(FIRST_INPUT));
    assert_eq!(missing.version, ReadField::Value(1));
    assert!(missing.source.is_none());
    assert_eq!(missing.origin, [ReadField::Unread; 3]);
    assert_eq!(missing.displacement, [ReadField::Unread; 3]);
}

#[test]
fn work_axis_unregistered_or_unsupported_carrier_keeps_metadata_without_geometry() {
    let mut bytes = Vec::new();
    Carrier::new(unassigned_rule_values(), 18).write(&mut bytes);
    let result = read(&bytes, &crate::design::decode::meta::StreamTypes::default());
    assert!(result.axis().is_none());
    assert_eq!(result.evidence.candidates[0].version, ReadField::Value(1));
    assert!(result.evidence.candidates[0].source.is_none());
    let result = read(&bytes, &carrier_types(99));
    assert!(result.axis().is_none());
    assert_eq!(result.evidence.candidates.len(), 1);
    assert_eq!(result.evidence.candidates[0].version, ReadField::Value(99));
    assert!(result.evidence.candidates[0].source.is_none());
}

#[test]
fn point_direction_carrier_projects_a_datum_axis() {
    let mut bytes = Vec::new();
    Carrier::new(unassigned_rule_values(), 16).write(&mut bytes);
    let read = read(&bytes, &carrier_types(1));
    let direction = read.axis().unwrap().direction().unwrap();
    for (actual, expected) in [direction.x, direction.y, direction.z]
        .into_iter()
        .zip([0.6, 0.0, 0.8])
    {
        assert!((actual - expected).abs() < 1.0e-12);
    }
}

#[test]
fn point_direction_carrier_reads_version_four_and_typed_inputs() {
    let mut bytes = Vec::new();
    Carrier {
        version: 4,
        inputs: vec![Input::Typed(FIRST_INPUT)],
        ..Carrier::new(unassigned_rule_values(), 6)
    }
    .write(&mut bytes);
    let read = read(&bytes, &carrier_types(4));
    assert!(read.axis().is_some());
    assert!(
        matches!(&read.evidence.candidates[0].source, Some(DesignWorkAxisSource::PointDirection {tangent_prefix: ReadField::Value(0), inputs, ..}) if inputs.references[0].inline_type_guid.value().map(String::as_str) == Some(RECIPE_GUID))
    );
}

#[test]
fn point_direction_carrier_reads_the_unprefixed_tangent_of_version_two() {
    let mut bytes = Vec::new();
    Carrier {
        version: 2,
        ..Carrier::new(unassigned_rule_values(), 6)
    }
    .write(&mut bytes);
    let read = read(&bytes, &carrier_types(2));
    assert!(read.axis().is_some());
    let candidate = &read.evidence.candidates[0];
    assert!(candidate.complete);
    let Some(DesignWorkAxisSource::PointDirection {
        tangent_prefix,
        tangent,
        inputs,
        ..
    }) = &candidate.source
    else {
        panic!("the carrier has a source");
    };
    assert_eq!(*tangent_prefix, ReadField::Absent);
    assert!(tangent
        .iter()
        .all(|value| value.value().is_some_and(|value| value.get() == -1.0)));
    assert_eq!(inputs.references.len(), 2);
}

#[test]
fn nonzero_parameter_version_four_retains_every_source_value_and_projects_the_stored_line() {
    let mut bytes = Vec::new();
    Carrier {
        version: 4,
        inputs: vec![Input::Plain(FIRST_INPUT)],
        ..Carrier::new([0.0, 0.0, 2.0, 0.0, 0.0, 1.0, -1.5, -1.0], UNASSIGNED_RULE)
    }
    .write(&mut bytes);
    let read = read(&bytes, &carrier_types(4));
    let axis = read.axis().unwrap();
    assert!((axis.origin().unwrap().get().z - 20.0).abs() < 1.0e-12);
    assert!((axis.direction().unwrap().z - 1.0).abs() < 1.0e-12);
    assert!(read.has_loss(F3dLossCode::FeatureWorkAxisNonzeroParametersSolvedAssumed));
    assert!(read.has_loss(F3dLossCode::FeatureWorkAxisRuleUnassigned));
    assert!(
        matches!(&read.evidence.candidates[0].source, Some(DesignWorkAxisSource::PointDirection {point_parameters, tangent_prefix: ReadField::Value(0), tangent, inputs, ..}) if point_parameters[0].value().is_some_and(|v| (v.get() + 1.5).abs() < 1.0e-12) && tangent.iter().all(|v| v.value().is_some_and(|v| (v.get() + 1.0).abs() < 1.0e-12)) && inputs.references.len() == 1)
    );
}

#[test]
fn two_point_rule_reads_the_point_data_endpoints() {
    let mut bytes = Vec::new();
    Carrier::new([2.0, 1.0, -4.0, 0.0, -0.4, 0.0, 0.0, 0.0], 12).write(&mut bytes);
    write_point_data(&mut bytes, FIRST_INPUT, [2.0, 1.0, -4.0]);
    write_point_data(&mut bytes, SECOND_INPUT, [2.0, 0.6, -4.0]);
    let mut types = carrier_types(1);
    types.insert(u64::from(FIRST_INPUT), (POINT_DATA_TYPE_GUID, 1));
    types.insert(u64::from(SECOND_INPUT), (POINT_DATA_TYPE_GUID, 1));
    let read = read(&bytes, &types);
    let axis = read.axis().unwrap();
    assert!(axis.inputs().iter().all(|input| matches!(
        &input.role,
        Some(cadmpeg_ir::design::construction::InputRole {
            subject: cadmpeg_ir::design::construction::Subject::Whole,
            relation: cadmpeg_ir::design::construction::Relation::Coincident
        })
    )));
    assert!(read.evidence.candidates[0]
        .endpoints
        .iter()
        .all(|endpoint| endpoint.readings.len() == 1));
    assert!(matches!(
        read.evidence.candidates[0].source,
        Some(DesignWorkAxisSource::PointDirection {
            reference_type: ReadField::Value(12),
            ..
        })
    ));
}

#[test]
fn qualified_axis_input_keeps_the_solved_axis_and_is_named_by_its_stored_reference() {
    for reference_type in [12, 19] {
        let mut bytes = Vec::new();
        Carrier {
            inputs: vec![Input::Plain(FIRST_INPUT), Input::CrossSegment(SECOND_INPUT)],
            ..Carrier::new([2.0, 1.0, -4.0, 0.0, -0.4, 0.0, 0.0, 0.0], reference_type)
        }
        .write(&mut bytes);
        write_point_data(&mut bytes, FIRST_INPUT, [2.0, 1.0, -4.0]);
        write_point_data(&mut bytes, SECOND_INPUT, [2.0, 0.6, -4.0]);
        let mut types = carrier_types(1);
        types.insert(u64::from(FIRST_INPUT), (POINT_DATA_TYPE_GUID, 1));
        types.insert(u64::from(SECOND_INPUT), (POINT_DATA_TYPE_GUID, 1));
        let read = read(&bytes, &types);
        let axis = read.axis().expect("solved axis with qualified input");
        let direction = axis.direction().unwrap();
        for (actual, expected) in [direction.x, direction.y, direction.z]
            .into_iter()
            .zip([0.0, -1.0, 0.0])
        {
            assert!((actual - expected).abs() < 1.0e-12);
        }
        let [local, qualified_input] = axis.inputs() else {
            panic!("two stated inputs");
        };
        assert!(local.reference.is_some() && local.role.is_none());
        assert!(qualified_input.role.is_none());
        let Some(DesignWorkAxisSource::PointDirection { inputs, .. }) =
            &read.evidence.candidates[0].source
        else {
            panic!("point and direction carrier");
        };
        let qualified = &inputs.references[1];
        assert_eq!(qualified.target, ReadField::Value(u64::from(SECOND_INPUT)));
        assert_eq!(qualified.segment, ReadField::Value(7));
        let Some(InputReference::Picks(selection)) = &qualified_input.reference else {
            panic!("a selection");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("named picks");
        };
        let [pick] = picks.as_slice() else {
            panic!("one pick");
        };
        assert!(matches!(pick.target, PickTarget::Native { within: None }));
        assert!(pick.witness.is_none());
        let mut stored = vec![1];
        stored.extend_from_slice(&u64::from(SECOND_INPUT).to_le_bytes());
        stored.extend_from_slice(&[0, 1]);
        stored.extend_from_slice(&7u32.to_le_bytes());
        assert_eq!(
            pick.native.as_ref().map(|name| &name.value),
            Some(&NativeNameValue::Bytes(Base64Bytes(stored)))
        );
    }
}

#[test]
fn two_point_rule_within_the_endpoint_tolerance_reports_the_assumption() {
    let mut bytes = Vec::new();
    Carrier::new([2.0, 1.0, -4.0, 0.0, -0.5, 0.0, 0.0, 0.0], 12).write(&mut bytes);
    write_point_data(&mut bytes, FIRST_INPUT, [2.0 + 5.0e-10, 1.0, -4.0]);
    write_point_data(&mut bytes, SECOND_INPUT, [2.0, 0.5, -4.0]);
    let mut types = carrier_types(1);
    types.insert(u64::from(FIRST_INPUT), (POINT_DATA_TYPE_GUID, 1));
    types.insert(u64::from(SECOND_INPUT), (POINT_DATA_TYPE_GUID, 1));
    let read = read(&bytes, &types);
    assert!(read.has_loss(F3dLossCode::FeatureWorkAxisEndpointToleranceAssumed));
    assert!(read
        .axis()
        .unwrap()
        .inputs()
        .iter()
        .all(|input| input.role.is_some()));
}

#[test]
fn two_point_rule_with_a_displaced_endpoint_retains_points_without_asserting_the_rule() {
    let mut bytes = Vec::new();
    Carrier::new([2.0, 1.0, -4.0, 0.0, -0.4, 0.0, 0.0, 0.0], 12).write(&mut bytes);
    write_point_data(&mut bytes, FIRST_INPUT, [2.0, 1.0, -4.0]);
    write_point_data(&mut bytes, SECOND_INPUT, [2.0, 0.5, -4.0]);
    let mut types = carrier_types(1);
    types.insert(u64::from(FIRST_INPUT), (POINT_DATA_TYPE_GUID, 1));
    types.insert(u64::from(SECOND_INPUT), (POINT_DATA_TYPE_GUID, 1));
    let read = read(&bytes, &types);
    assert!(read.has_loss(F3dLossCode::FeatureWorkAxisTwoPointConflictSolvedAssumed));
    assert!(read
        .axis()
        .unwrap()
        .inputs()
        .iter()
        .all(|input| input.role.is_none() && input.reference.is_some()));
}

#[test]
fn point_direction_work_axis_requires_the_registered_carrier_type() {
    let mut bytes = Vec::new();
    Carrier::new(unassigned_rule_values(), 18).write(&mut bytes);
    for types in [
        crate::design::decode::meta::StreamTypes::default(),
        crate::design::decode::meta::StreamTypes::from_iter([(
            u64::from(CARRIER),
            (POINT_DATA_TYPE_GUID, 1),
        )]),
        carrier_types(3),
    ] {
        let read = read(&bytes, &types);
        assert!(read.axis().is_none());
    }
}

#[test]
fn an_axis_states_its_stored_line_whole_or_not_at_all() {
    for (values, whole) in [
        ([1.0, 2.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0], false),
        ([f64::MAX, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0], false),
        ([1.0, 2.0, 3.0, f64::MAX, f64::MAX, 0.0, 0.0, 0.0], true),
    ] {
        let mut bytes = Vec::new();
        Carrier::new(values, UNASSIGNED_RULE).write(&mut bytes);
        let read = read(&bytes, &carrier_types(1));
        let axis = read.axis().unwrap();
        assert_eq!(axis.origin().is_some(), whole);
        assert_eq!(axis.direction().is_some(), whole);
        assert_eq!(
            read.has_loss(F3dLossCode::FeatureWorkAxisGeometryUnrepresentable),
            !whole
        );
        assert_eq!(
            read.evidence.candidates[0].origin[0]
                .value()
                .unwrap()
                .get()
                .to_bits(),
            values[0].to_bits()
        );
    }
}

#[test]
fn malformed_scalar_retains_later_fields_and_commits_one_real_unknown_part() {
    let mut bytes = Vec::new();
    Carrier::new(
        [1.0, 2.0, 3.0, f64::NAN, 0.0, 1.0, -1.5, -1.0],
        UNASSIGNED_RULE,
    )
    .write(&mut bytes);
    let read = read(&bytes, &carrier_types(1));
    assert!(read.axis().unwrap().origin().is_none());
    assert!(read.axis().unwrap().direction().is_none());
    assert!(read.has_loss(F3dLossCode::FeatureWorkAxisPartialLineNative));
    assert_eq!(
        read.evidence.candidates[0]
            .origin
            .map(|field| field.value().map(|value| value.get())),
        [Some(1.0), Some(2.0), Some(3.0)],
        "the origin read stays in the scope's native record"
    );
    assert!(
        matches!(&read.evidence.candidates[0].source, Some(DesignWorkAxisSource::PointDirection {point_parameters, reference_type: ReadField::Value(UNASSIGNED_RULE), ..}) if point_parameters[0].value().is_some_and(|value| (value.get() + 1.5).abs() < 1.0e-12))
    );
    assert_eq!(read.ir.native_unknowns("f3d").unwrap().len(), 1);
    assert_eq!(read.fidelity.retained_records().len(), 1);
    let stubs = read.ir.native_unknowns("f3d").unwrap();
    assert_eq!(
        stubs[0]
            .links
            .iter()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .collect::<Vec<_>>(),
        vec![work_axis_scope().id.as_str()]
    );
    let retained = read.fidelity.retained_record(stubs[0].id.as_str()).unwrap();
    let nan = f64::NAN.to_le_bytes();
    let at = bytes.windows(8).position(|part| part == nan).unwrap();
    assert_eq!(retained.offset(), u64::try_from(at).unwrap());
    assert_eq!(retained.byte_len(), 8);
    assert_eq!(retained.stream(), "test/BulkStream.dat");
    assert_eq!(retained.data(), Some(nan.as_slice()));
    assert!(retained
        .untyped()
        .contains(&cadmpeg_core::decode::ArenaClass::Design));

    assert_eq!(
        read.losses
            .iter()
            .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
            .count(),
        1
    );
}

#[test]
fn native_properties_keep_blank_duplicate_keys_and_unsigned_real_lanes() {
    let mut bytes = Vec::new();
    Carrier::new(unassigned_rule_values(), 18).write(&mut bytes);
    let mut properties = vec![0, 1];
    properties.extend_from_slice(&3u32.to_le_bytes());
    for (key, kind, value) in [
        ("", "IntrinsicMetaTypeuint64", u64::MAX.to_le_bytes()),
        ("same", "IntrinsicMetaTypedouble", (-2.5_f64).to_le_bytes()),
        ("same", "IntrinsicMetaTypeuint64", 7u64.to_le_bytes()),
    ] {
        crate::test_support::lp_ascii(&mut properties, key);
        crate::test_support::lp_ascii(&mut properties, kind);
        properties.extend_from_slice(&value);
    }
    bytes.splice(19..21, properties);
    let read = read(&bytes, &carrier_types(1));
    let properties = &read.evidence.candidates[0].prefix.properties;
    assert_eq!(properties.len(), 3);
    assert_eq!(properties[0].key.value().unwrap(), "");
    assert!(matches!(
        properties[0].value,
        ReadField::Value(
            crate::records::feature::work_axes::AxisCarrierPropertyValue::Unsigned(u64::MAX)
        )
    ));
    assert_eq!(properties[1].key, properties[2].key);
    assert!(
        matches!(properties[1].value,ReadField::Value(crate::records::feature::work_axes::AxisCarrierPropertyValue::Real(v)) if v.get()==-2.5)
    );
    assert!(read.axis().unwrap().geometry().is_some());
}

#[test]
fn repeated_operands_remain_separate_and_tiny_directions_keep_the_parent_boundary() {
    let mut bytes = Vec::new();
    Carrier {
        inputs: vec![Input::Plain(FIRST_INPUT), Input::Plain(FIRST_INPUT)],
        ..Carrier::new([0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0], 12)
    }
    .write(&mut bytes);
    write_point_data(&mut bytes, FIRST_INPUT, [0.0, 0.0, 0.0]);
    let mut types = carrier_types(1);
    types.insert(u64::from(FIRST_INPUT), (POINT_DATA_TYPE_GUID, 1));
    let result = read(&bytes, &types);
    assert_eq!(result.axis().unwrap().inputs().len(), 2);
    assert!(result
        .axis()
        .unwrap()
        .inputs()
        .iter()
        .all(|v| v.role.is_none() && v.reference.is_some()));
    let mut bytes = Vec::new();
    Carrier::new([1.0, 2.0, 3.0, 1e-300, 0.0, 0.0, 0.0, 0.0], UNASSIGNED_RULE).write(&mut bytes);
    let read = read(&bytes, &carrier_types(1));
    assert!(read.axis().unwrap().origin().is_none());
    assert!(read.axis().unwrap().direction().is_none());
    assert!(read.has_loss(F3dLossCode::FeatureWorkAxisGeometryUnrepresentable));
    assert_eq!(
        read.evidence.candidates[0].displacement[0]
            .value()
            .unwrap()
            .get(),
        1e-300
    );
}

#[test]
fn repeated_damaged_operands_keep_occurrences_without_duplicate_source_parts() {
    let mut bytes = Vec::new();
    Carrier {
        inputs: vec![Input::Plain(FIRST_INPUT), Input::Plain(FIRST_INPUT)],
        ..Carrier::new([0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0], 12)
    }
    .write(&mut bytes);
    let point_at = write_point_data(&mut bytes, FIRST_INPUT, [f64::NAN, 2.0, 3.0]);
    let mut types = carrier_types(1);
    types.insert(u64::from(FIRST_INPUT), (POINT_DATA_TYPE_GUID, 1));
    let result = read(&bytes, &types);
    assert_eq!(result.axis().unwrap().inputs().len(), 2);
    assert_eq!(result.evidence.candidates[0].endpoints.len(), 1);
    assert_eq!(
        result.evidence.candidates[0].endpoints[0].readings[0].position[1]
            .value()
            .unwrap()
            .get(),
        2.0
    );
    let stubs = result.ir.native_unknowns("f3d").unwrap();
    assert_eq!(stubs.len(), 1);
    let retained = result
        .fidelity
        .retained_record(stubs[0].id.as_str())
        .unwrap();
    assert_eq!(retained.data(), Some(f64::NAN.to_le_bytes().as_slice()));
    assert_eq!(retained.offset(), u64::try_from(point_at).unwrap());
}

#[test]
fn shared_damaged_endpoint_keeps_both_native_scope_owners() {
    let mut bytes = Vec::new();
    Carrier {
        inputs: vec![Input::Plain(FIRST_INPUT)],
        ..Carrier::new(unassigned_rule_values(), UNASSIGNED_RULE)
    }
    .write(&mut bytes);
    write_point_data(&mut bytes, FIRST_INPUT, [f64::NAN, 2.0, 3.0]);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, source) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut types = carrier_types(1);
    types.insert(u64::from(FIRST_INPUT), (POINT_DATA_TYPE_GUID, 1));
    let classes = HashMap::from([
        (421, (POINT_DIRECTION_TYPE_GUID, 1)),
        (433, (POINT_DATA_TYPE_GUID, 1)),
    ]);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut parts = Vec::new();
    let first = work_axis_scope();
    let mut second = first.clone();
    second.id = "f3d:test/BulkStream.dat:work-axis#2".into();
    second.record_index = 2;
    for scope in [&first, &second] {
        super::super::work_axes::decode_work_axis(
            &ctx,
            source,
            &records,
            scope,
            "test/BulkStream.dat",
            super::super::work_axes::WorkAxisRegistrations {
                entities: &types,
                classes: &classes,
            },
            &mut parts,
        )
        .unwrap();
    }
    assert_eq!(parts.len(), 2);
    let parts = cadmpeg_ir::unknown::part::GivenUpPart::coalesce(parts).unwrap();
    assert_eq!(parts.len(), 1);
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut fidelity = cadmpeg_ir::SourceFidelity::for_root(source);
    parts
        .into_iter()
        .next()
        .unwrap()
        .commit(&ctx, &mut ir, &mut fidelity)
        .unwrap();
    let stubs = ir.native_unknowns("f3d").unwrap();
    assert_eq!(
        stubs[0]
            .links
            .iter()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .collect::<Vec<_>>(),
        vec![first.id.as_str(), second.id.as_str()]
    );
    ctx.finish_session().unwrap();
}

#[test]
fn class_registered_endpoint_versions_never_use_an_older_layout_by_analogy() {
    for (version, x) in [(1, 1.0), (99, 1.0), (1, f64::NAN)] {
        let mut bytes = Vec::new();
        Carrier {
            inputs: vec![Input::Plain(FIRST_INPUT)],
            ..Carrier::new(unassigned_rule_values(), UNASSIGNED_RULE)
        }
        .write(&mut bytes);
        write_point_data(&mut bytes, FIRST_INPUT, [x, 2.0, 3.0]);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, source) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .unwrap();
        let types = carrier_types(1);
        let classes = HashMap::from([
            (421, (POINT_DIRECTION_TYPE_GUID, 1)),
            (433, (POINT_DATA_TYPE_GUID, version)),
        ]);
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let mut parts = Vec::new();
        let evidence = super::super::work_axes::decode_work_axis(
            &ctx,
            source,
            &records,
            &work_axis_scope(),
            "test/BulkStream.dat",
            super::super::work_axes::WorkAxisRegistrations {
                entities: &types,
                classes: &classes,
            },
            &mut parts,
        )
        .unwrap();
        let readings = &evidence.candidates[0].endpoints[0].readings;
        assert_eq!(readings.len(), 1);
        assert_eq!(readings[0].version, ReadField::Value(version));
        if version == 99 {
            assert!(readings[0]
                .position
                .iter()
                .all(|value| value == &ReadField::Unread));
            assert!(parts.is_empty());
        } else {
            assert_eq!(readings[0].position[1].value().unwrap().get(), 2.0);
            assert_eq!(parts.len(), usize::from(x.is_nan()));
            assert_eq!(readings[0].complete, !x.is_nan());
        }
        ctx.finish_session().unwrap();
    }
}

#[test]
fn truncated_reference_keeps_path_prefix_and_an_empty_missing_count_is_reported() {
    let mut bytes = Vec::new();
    Carrier {
        inputs: vec![Input::Plain(FIRST_INPUT)],
        ..Carrier::new(unassigned_rule_values(), UNASSIGNED_RULE)
    }
    .write(&mut bytes);
    let count_at = 11 + 4 + 4 + 2 + 4 + 8 * 8 + 4;
    let paired = bytes.split_off(bytes.len() - 11);
    bytes.truncate(count_at + 4);
    bytes.push(1);
    bytes.extend_from_slice(&u64::from(FIRST_INPUT).to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&paired);
    let result = read(&bytes, &carrier_types(1));
    assert!(result.axis().unwrap().geometry().is_some());
    let Some(DesignWorkAxisSource::PointDirection { inputs, .. }) =
        &result.evidence.candidates[0].source
    else {
        panic!("point-direction evidence")
    };
    assert_eq!(inputs.references.len(), 1);
    assert!(!inputs.complete());
    assert_eq!(
        inputs.references[0].target,
        ReadField::Value(u64::from(FIRST_INPUT))
    );
    assert_eq!(inputs.references[0].cross_document, ReadField::Value(1));
    assert_eq!(inputs.references[0].segment, ReadField::Unread);
    assert_eq!(result.ir.native_unknowns("f3d").unwrap().len(), 1);
    bytes.truncate(count_at);
    bytes.extend_from_slice(&paired);
    let result = read(&bytes, &carrier_types(1));
    assert!(result.axis().unwrap().geometry().is_some());
    let records = result.fidelity.retained_records();
    assert_eq!(records.len(), 1);
    let record = records.values().next().unwrap();
    assert_eq!(record.offset(), u64::try_from(count_at).unwrap());
    assert_eq!(record.byte_len(), 0);
    assert_eq!(
        result
            .losses
            .iter()
            .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
            .count(),
        1
    );
}

#[test]
fn work_axis_damaged_counts_keep_neutral_input_occurrences_and_native_fields() {
    for (declared, reference) in [
        (2u32, vec![0]),
        (u32::MAX, {
            let mut reference = vec![1];
            reference.extend_from_slice(&u64::from(FIRST_INPUT).to_le_bytes());
            reference.extend_from_slice(&[0, 0]);
            reference
        }),
    ] {
        let mut bytes = Vec::new();
        Carrier::new(unassigned_rule_values(), UNASSIGNED_RULE).write(&mut bytes);
        let paired = bytes.split_off(bytes.len() - 11);
        let count_at = 11 + 4 + 4 + 2 + 4 + 8 * 8 + 4;
        bytes.truncate(count_at);
        bytes.extend_from_slice(&declared.to_le_bytes());
        bytes.extend_from_slice(&reference);
        bytes.extend_from_slice(&paired);
        let result = read(&bytes, &carrier_types(1));
        assert!(result.axis().unwrap().geometry().is_some());
        let neutral = result.axis().unwrap().inputs();
        assert_eq!(neutral.len(), usize::from(reference[0]) + 1);
        assert!(matches!(
            neutral.last().and_then(|input| input.reference.as_ref()),
            Some(InputReference::Picks(selection)) if matches!(selection.picks, Picks::Unread)
        ));
        let Some(DesignWorkAxisSource::PointDirection { inputs, .. }) =
            &result.evidence.candidates[0].source
        else {
            panic!("point direction")
        };
        assert_eq!(inputs.declared, ReadField::Value(declared));
        assert_eq!(inputs.references.len(), 1);
        assert_eq!(inputs.references[0].present, ReadField::Value(reference[0]));
        assert!(!inputs.complete());
        assert!(result.has_loss(F3dLossCode::FeatureWorkAxisPartialCarrierSolvedAssumed));
        assert_eq!(result.ir.native_unknowns("f3d").unwrap().len(), 1);
    }
}

mod rule_roles {
    use super::*;
    use cadmpeg_ir::design::construction::{InputRole, Relation, Subject};

    fn roles(read: &ReadAxis) -> Vec<Option<InputRole>> {
        read.axis()
            .unwrap()
            .inputs()
            .iter()
            .map(|input| input.role.clone())
            .collect()
    }

    #[test]
    fn two_planes_edge_and_revolution_rules_state_their_roles() {
        for (reference_type, inputs, relations) in [
            (
                16,
                vec![Input::Plain(FIRST_INPUT), Input::Plain(SECOND_INPUT)],
                vec![Relation::Coincident, Relation::Coincident],
            ),
            (
                16,
                vec![Input::Typed(FIRST_INPUT), Input::Plain(SECOND_INPUT)],
                vec![Relation::Coincident, Relation::Coincident],
            ),
            (
                8,
                vec![Input::Plain(FIRST_INPUT)],
                vec![Relation::Coincident],
            ),
            (
                8,
                vec![Input::Typed(FIRST_INPUT)],
                vec![Relation::Coincident],
            ),
            (6, vec![Input::Plain(FIRST_INPUT)], vec![Relation::AxisOf]),
            (6, vec![Input::Typed(FIRST_INPUT)], vec![Relation::AxisOf]),
        ] {
            let mut bytes = Vec::new();
            Carrier {
                version: 4,
                inputs,
                ..Carrier::new([4.0, 1.5, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0], reference_type)
            }
            .write(&mut bytes);
            let read = read(&bytes, &carrier_types(4));
            assert!(read.axis().unwrap().geometry().is_some());
            assert_eq!(
                roles(&read),
                relations
                    .into_iter()
                    .map(|relation| Some(InputRole {
                        subject: Subject::Whole,
                        relation,
                    }))
                    .collect::<Vec<_>>()
            );
            assert!(read.has_loss(F3dLossCode::FeatureWorkAxisInputRolesUnchecked));
            assert!(!read.has_loss(F3dLossCode::FeatureWorkAxisRuleUnassigned));
        }
    }

    #[test]
    fn a_perpendicular_at_point_rule_states_its_face_perpendicular_at_any_point_parameters() {
        for (version, inputs, parameters) in [
            (4, vec![Input::Plain(FIRST_INPUT)], [0.0, 0.0]),
            (4, vec![Input::Plain(FIRST_INPUT)], [0.0, 0.5]),
            (4, vec![Input::Typed(FIRST_INPUT)], [-1.0, -1.0]),
            (1, vec![Input::Plain(FIRST_INPUT)], [2.0, 1.5]),
        ] {
            let mut bytes = Vec::new();
            Carrier {
                version,
                inputs,
                ..Carrier::new(
                    [2.0, 2.0, 1.0, 0.0, 0.0, 1.0, parameters[0], parameters[1]],
                    19,
                )
            }
            .write(&mut bytes);
            let read = read(&bytes, &carrier_types(version));
            assert!(read.axis().unwrap().geometry().is_some());
            assert_eq!(
                roles(&read),
                [Some(InputRole {
                    subject: Subject::Whole,
                    relation: Relation::Perpendicular,
                })]
            );
            assert!(read.has_loss(F3dLossCode::FeatureWorkAxisInputRolesUnchecked));
            assert!(!read.has_loss(F3dLossCode::FeatureWorkAxisRuleUnassigned));
            assert_eq!(
                read.has_loss(F3dLossCode::FeatureWorkAxisNonzeroParametersSolvedAssumed),
                parameters != [0.0, 0.0]
            );
        }
    }

    #[test]
    fn a_perpendicular_at_point_carrier_outside_the_rule_checks_keeps_unknown_roles() {
        let point = [2.0, 2.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.5];
        for carrier in [
            Carrier {
                version: 4,
                inputs: vec![Input::Plain(FIRST_INPUT)],
                ..Carrier::new([2.0, 2.0, 1.0, 0.0, 0.0, 1.0, 0.0, f64::NAN], 19)
            },
            Carrier {
                version: 4,
                value_count: 7,
                inputs: vec![Input::Plain(FIRST_INPUT)],
                ..Carrier::new(point, 19)
            },
            Carrier {
                version: 4,
                inputs: vec![Input::Classed(FIRST_INPUT, DIRECT_SELECTION_GUID)],
                ..Carrier::new(point, 19)
            },
        ] {
            let mut bytes = Vec::new();
            carrier.write(&mut bytes);
            let read = read(&bytes, &carrier_types(4));
            assert!(roles(&read).iter().all(Option::is_none));
            assert!(read.has_loss(F3dLossCode::FeatureWorkAxisRuleUnassigned));
            assert!(!read.has_loss(F3dLossCode::FeatureWorkAxisInputRolesUnchecked));
        }
    }

    #[test]
    fn a_rule_run_that_does_not_fit_its_rule_keeps_unknown_roles() {
        let line = [2.0, 1.0, -4.0, 0.0, -0.4, 0.0, 0.0, 0.0];
        let shifted = [2.0, 1.0, -4.0, 0.0, -0.4, 0.0, 0.0, 0.5];
        let two = || vec![Input::Plain(FIRST_INPUT), Input::Plain(SECOND_INPUT)];
        for (reference_type, inputs, point, leading, values) in [
            (6, vec![Input::Plain(FIRST_INPUT)], Some(5), 0, line),
            (16, vec![Input::Plain(FIRST_INPUT)], None, 0, line),
            (
                16,
                vec![Input::Plain(FIRST_INPUT), Input::Plain(FIRST_INPUT)],
                None,
                0,
                line,
            ),
            (16, two(), Some(1), 0, line),
            (16, two(), None, 1, line),
            (16, two(), None, 0, shifted),
            (8, two(), None, 0, line),
            (8, vec![Input::CrossSegment(FIRST_INPUT)], None, 0, line),
            (6, vec![Input::Plain(FIRST_INPUT)], Some(1), 0, line),
            (8, vec![Input::Plain(FIRST_INPUT)], None, 0, shifted),
            (6, vec![Input::Plain(FIRST_INPUT)], None, 0, shifted),
            (19, two(), None, 0, shifted),
            (
                19,
                vec![Input::Plain(FIRST_INPUT), Input::Plain(FIRST_INPUT)],
                None,
                0,
                shifted,
            ),
            (19, vec![Input::Plain(FIRST_INPUT)], Some(1), 0, shifted),
            (19, vec![Input::Plain(FIRST_INPUT)], None, 1, shifted),
            (19, vec![Input::CrossSegment(FIRST_INPUT)], None, 0, shifted),
        ] {
            let mut bytes = Vec::new();
            Carrier {
                version: 4,
                leading,
                inputs,
                ..Carrier::new(values, reference_type)
            }
            .write(&mut bytes);
            let mut types = carrier_types(4);
            if let Some(version) = point {
                write_point_data(&mut bytes, FIRST_INPUT, [2.0, 1.0, -4.0]);
                types.insert(u64::from(FIRST_INPUT), (POINT_DATA_TYPE_GUID, version));
            }
            let read = read(&bytes, &types);
            assert!(roles(&read).iter().all(Option::is_none));
            assert!(read.has_loss(F3dLossCode::FeatureWorkAxisRuleUnassigned));
            assert!(!read.has_loss(F3dLossCode::FeatureWorkAxisInputRolesUnchecked));
        }
    }
}

/// Two locators with the poses of
/// [`crate::test_support::direction_frame::located_direction`].
fn write_locators(
    bytes: &mut Vec<u8>,
    types: &mut crate::design::decode::meta::StreamTypes<'static>,
) {
    use crate::test_support::direction_frame::{push_locator, Locator};
    let owner = [
        [1.0, 0.0, 0.0, 5.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let source = [
        [0.0, 0.0, 1.0, 10.0],
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    for (record, pose) in [(140, owner), (141, source)] {
        let locator = Locator {
            prefix: Some(3),
            table: Some(20),
            pose: Some(pose),
        };
        push_locator(bytes, record, 1, locator);
        types.insert(
            u64::from(record),
            ("2E3AC990-483D-4A55-8662-C064B976A957", 5),
        );
    }
    indexed_header(bytes, *b"257", 142);
}

fn locator_pair() -> Vec<u8> {
    let mut pair = Vec::new();
    crate::test_support::push_reference_u64(&mut pair, 140);
    crate::test_support::push_reference_u64(&mut pair, 141);
    pair
}

/// A version-3 point-data record whose tail names the two locators.
fn write_located_point(bytes: &mut Vec<u8>, record_index: u32, point: [f64; 3]) {
    indexed_header(bytes, *b"433", record_index);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 17]);
    for value in point {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    for value in [-1.0_f64; 3] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    crate::test_support::push_reference_u64(bytes, 77);
    bytes.extend_from_slice(&locator_pair());
    bytes.extend_from_slice(&[1, 0, 0, 0]);
    indexed_header(bytes, *b"260", record_index);
}

#[track_caller]
fn assert_line(read: &ReadAxis, origin: [f64; 3], direction: [f64; 3]) {
    let axis = read.axis().unwrap();
    let at = axis.origin().unwrap().get();
    let along = axis.direction().unwrap();
    for (value, expected) in [at.x, at.y, at.z, along.x, along.y, along.z]
        .into_iter()
        .zip(origin.into_iter().chain(direction))
    {
        assert!((value - expected).abs() < 1.0e-9, "{at:?} {along:?}");
    }
}

/// An edge along Z of a component with a quarter turn about Y runs along X of a
/// component with a quarter turn about X.
#[test]
fn an_axis_along_an_edge_of_another_component_has_the_frame_of_its_own() {
    let mut bytes = Vec::new();
    Carrier {
        version: 4,
        inputs: vec![Input::Plain(FIRST_INPUT)],
        ..Carrier::new([0.3, 0.5, 0.7, 0.0, 0.0, 1.4, 0.0, 0.0], 8)
    }
    .write(&mut bytes);
    // The writer ends the carrier with two null references, a word, and the
    // paired header.
    let references = bytes.len() - 17;
    assert_eq!(bytes[references..references + 6], [0, 0, 1, 0, 0, 0]);
    let own = read(&bytes, &carrier_types(4));
    assert_line(&own, [3.0, 5.0, 7.0], [0.0, 0.0, 1.0]);
    bytes.splice(references..references + 2, locator_pair());
    let mut types = carrier_types(4);
    write_locators(&mut bytes, &mut types);
    let located = read(&bytes, &types);
    assert_line(&located, [57.0, -3.0, -5.0], [1.0, 0.0, 0.0]);
    let candidate = &located.evidence.candidates[0];
    assert_eq!(
        candidate.frame,
        crate::test_support::direction_frame::located_direction()
    );
    assert_eq!(candidate.origin, own.evidence.candidates[0].origin);
}

/// The carrier stores the line in the frame of the axis, and each point record
/// stores its point in the frame of the picked vertex.
#[test]
fn the_points_of_another_component_corroborate_a_two_point_axis() {
    let mut bytes = Vec::new();
    Carrier {
        version: 4,
        ..Carrier::new([5.7, -0.3, -0.5, 1.4, -1.0, -1.2, 0.0, 0.0], 12)
    }
    .write(&mut bytes);
    let mut types = carrier_types(4);
    for (record, point) in [
        (FIRST_INPUT, [0.3, 0.5, 0.7]),
        (SECOND_INPUT, [1.3, 1.7, 2.1]),
    ] {
        write_located_point(&mut bytes, record, point);
        types.insert(u64::from(record), (POINT_DATA_TYPE_GUID, 3));
    }
    write_locators(&mut bytes, &mut types);
    let read = read(&bytes, &types);
    let length = 4.4_f64.sqrt();
    assert_line(
        &read,
        [57.0, -3.0, -5.0],
        [1.4 / length, -1.0 / length, -1.2 / length],
    );
    assert!(!read.has_loss(F3dLossCode::FeatureWorkAxisTwoPointConflictSolvedAssumed));
    let axis = read.axis().unwrap();
    assert!(axis.inputs().iter().all(|input| {
        input.role.as_ref().is_some_and(|role| {
            role.relation == cadmpeg_ir::design::construction::Relation::Coincident
        })
    }));
}
