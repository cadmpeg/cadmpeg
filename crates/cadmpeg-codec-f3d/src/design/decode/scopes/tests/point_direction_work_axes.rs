// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::point_data::POINT_DATA_TYPE_GUID;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::work_axes::DesignWorkAxisConstruction;
use crate::records::feature::work_geometry::POINT_DIRECTION_TYPE_GUID;
use crate::test_support::indexed_header;
use std::collections::HashMap;

const CARRIER: u32 = 40;
const FIRST_INPUT: u32 = 41;
const SECOND_INPUT: u32 = 42;
const RECIPE_GUID: &str = "5662F619-2281-4AD9-93DC-1FCFDA1062E7";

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
    let carrier_version = types.get(u64::from(CARRIER)).map_or(1, |(_, v)| v);
    let point_version = types.get(u64::from(FIRST_INPUT)).map_or(1, |(_, v)| v);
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
