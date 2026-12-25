// SPDX-License-Identifier: Apache-2.0
//! Work planes of one selection and one `RotateAngle` value.

use super::super::super::body::tests::Document;
use super::super::*;
use crate::design_v11::parameters::OwnerPlace;
use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use crate::records::feature::path_features::pipe::{PERSISTENT_GUID, RECIPE_GUID, SELECTION_BASE};
use crate::records::feature::scope::{
    DesignWorkPlaneInput, DesignWorkPlaneInputSelection, DesignWorkPlaneReference,
    DesignWorkPlaneSketchCurveInput,
};
use crate::records::placement_construction::PlacementReference;
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint2;

const OWNER: u32 = 408;
const SELECTION: u32 = 410;
const EXTRA: u32 = 427;
const SKETCH: u32 = 100;
const CURVE: u64 = 11;
const ORIGIN: u64 = 600;

/// The type of the one selection.
#[derive(Clone, Copy)]
enum Selection {
    Entity,
    Recipe,
    Other,
}

/// The order of the reference table after its `RotateAngle` owner.
#[derive(Clone, Copy)]
enum Table {
    PlacementFirst,
    SelectionFirst,
    /// The selection, the placement, and the `ExtraOffset` owner.
    Extra,
    /// Two selections before the placement.
    PlacementLast,
}

/// The one stored fact a case changes from the rule's form.
#[derive(Clone, Copy, PartialEq)]
enum Alter {
    Nothing,
    Flip,
    PlaneReferences,
    EdgeReferences,
    FrameReference,
    NoValue,
    OtherValueTarget,
    OtherExtraTarget,
    NamedExtra,
    NonzeroExtra,
    NoAngle,
}

fn local(record: u32) -> PlacementReference {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&u64::from(record).to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    PlacementReference::new(0, bytes).unwrap()
}

/// The plane inputs and losses of a work plane with `ref_type`.
fn stated(
    ref_type: u32,
    selection: Selection,
    table: Table,
    alter: Alter,
) -> (Vec<ConstructionInput>, Vec<LossNote>) {
    outcome(&document(ref_type, selection, table, alter))
}

/// A document of one work plane with `ref_type`.
fn document(ref_type: u32, selection: Selection, table: Table, alter: Alter) -> Document {
    use crate::design::decode::placement_construction::work_planes::bind;

    let mut placement = crate::test_support::work_plane::placements().remove(0);
    placement.fields.ref_type.value = ref_type;
    placement.fields.values.count.value = u32::from(alter != Alter::NoValue);
    placement.fields.values.members = match alter {
        Alter::NoValue => Vec::new(),
        Alter::OtherValueTarget => vec![local(999)],
        _ => vec![local(OWNER)],
    };
    placement.fields.extra_offset = match alter {
        Alter::NamedExtra => Some(local(EXTRA)),
        Alter::OtherExtraTarget => Some(local(999)),
        _ => None,
    };
    if alter == Alter::PlaneReferences {
        placement.fields.plane_references.count.value = 1;
    }
    if let Some(edges) = placement.fields.edge_references.as_mut() {
        edges.count.value = u32::from(alter == Alter::EdgeReferences);
    }
    let own = placement.record_index;
    let (owner, chosen, extra) = (u64::from(OWNER), u64::from(SELECTION), u64::from(EXTRA));
    let members = match table {
        Table::PlacementFirst => vec![owner, own, chosen],
        Table::SelectionFirst => vec![owner, chosen, own],
        Table::Extra => vec![owner, chosen, own, extra],
        Table::PlacementLast => vec![owner, chosen, chosen + 1, own],
    };
    let mut scopes = vec![crate::test_support::work_plane::scope_referencing(&members)];
    assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
    if alter == Alter::FrameReference {
        scopes[0].work_plane_frame_mut().unwrap().reference = Some(DesignWorkPlaneReference {
            work_plane_reference: 99,
            work_plane_reference_offset: 0,
        });
    }
    if alter == Alter::Flip {
        placement.fields.z_flip.value = 1;
    }
    let list = (
        crate::ids::native_stream(&scopes[0].id).unwrap().to_owned(),
        scopes[0].record_index,
    );
    let mut document = Document::new(scopes);
    document
        .records
        .design_placement_constructions
        .push(placement);
    let (guid, version) = match selection {
        Selection::Entity => (PERSISTENT_GUID, 1),
        Selection::Recipe => (RECIPE_GUID, 3),
        Selection::Other => ("69EE2FA7-BCC7-449E-9CA9-976CEFDFED44", 1),
    };
    document.records.design_types = vec![SegmentType::try_new(
        "f3d:Design/MetaStream.dat:design-type#0".to_owned(),
        SegmentTypeData {
            byte_offset: 0,
            type_guid: guid.to_owned().try_into().unwrap(),
            type_guid_offset: 0,
            base_type_guid: BaseTypeGuid::Guid {
                value: SELECTION_BASE.to_owned().try_into().unwrap(),
                offset: 0,
            },
            version,
            version_offset: 0,
            module: "Fusion".into(),
            entities: crate::records::identity::ReferenceRun::unlocated(vec![chosen]),
        },
    )
    .unwrap()];
    let angle_role = if alter == Alter::NoAngle {
        "Other"
    } else {
        "RotateAngle"
    };
    let extra_value = if alter == Alter::NonzeroExtra {
        1.0
    } else {
        0.0
    };
    let owners = [
        (OWNER, angle_role, 0.5, Quantity::ANGLE),
        (EXTRA, "ExtraOffset", extra_value, Quantity::LENGTH),
    ];
    for (ordinal, (record, role, value, quantity)) in owners.into_iter().enumerate() {
        let number = FiniteReal::new(value).unwrap();
        document = document.parameter(
            role,
            ValueKind::Quantity(quantity),
            ParameterValue::Number(number),
        );
        let native = format!("f3d:Design/BulkStream.dat:design-parameter#{record}");
        document.parameters[ordinal].native_ref =
            cadmpeg_ir::native::native_record_id(native.clone());
        document.places.insert(
            native,
            OwnerPlace {
                list: list.clone(),
                ordinal: u32::try_from(ordinal).unwrap(),
                owner_index: record,
                evaluated: number,
            },
        );
    }
    document
}

/// The plane inputs and losses of the work plane of `document`.
fn outcome(document: &Document) -> (Vec<ConstructionInput>, Vec<LossNote>) {
    let stated = document.stated();
    let FeatureOperation::Datum(datum) = stated.operation else {
        panic!("a work plane")
    };
    let DatumElement::Plane(plane) = datum.element else {
        panic!("a plane")
    };
    (plane.inputs, stated.losses)
}

/// The record that the first pick of `input` names.
fn named_record(input: &ConstructionInput) -> Option<i64> {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        return None;
    };
    let Picks::Named(members) = &selection.picks else {
        return None;
    };
    members
        .as_slice()
        .iter()
        .find_map(|pick| match &pick.native.as_ref()?.value {
            NativeNameValue::Integers(values) => values.first().copied(),
            _ => None,
        })
}

#[test]
fn a_one_selection_work_plane_states_its_selection_and_its_angle() {
    use Selection::{Entity, Recipe};
    use Table::{Extra, PlacementFirst, SelectionFirst};

    for (ref_type, selection, table, alter, relation) in [
        (
            4,
            Entity,
            SelectionFirst,
            Alter::Nothing,
            Relation::Coincident,
        ),
        (
            4,
            Entity,
            PlacementFirst,
            Alter::Nothing,
            Relation::Coincident,
        ),
        (4, Entity, Extra, Alter::Nothing, Relation::Coincident),
        (4, Entity, Extra, Alter::NamedExtra, Relation::Coincident),
        (
            10,
            Recipe,
            SelectionFirst,
            Alter::Nothing,
            Relation::Tangent,
        ),
        (
            10,
            Recipe,
            PlacementFirst,
            Alter::Nothing,
            Relation::Tangent,
        ),
    ] {
        let (inputs, losses) = stated(ref_type, selection, table, alter);
        let [chosen, angle] = inputs.as_slice() else {
            panic!("one selection and one angle: {losses:?}")
        };
        assert_eq!(chosen.role.as_ref().unwrap().relation, relation);
        assert_eq!(chosen.role.as_ref().unwrap().subject, Subject::Whole);
        assert_eq!(named_record(chosen), Some(i64::from(SELECTION)));
        assert!(chosen.value.is_none());
        assert_eq!(angle.role.as_ref().unwrap().relation, Relation::Angle);
        assert!(matches!(
            &angle.value,
            Some(ScalarDimension::Angle(Dimension::Parameter(_)))
        ));
        assert!(matches!(
            &angle.reference,
            Some(InputReference::Picks(picks)) if matches!(picks.picks, Picks::Unread)
        ));
        let unchecked = F3dLossCode::WorkPlaneInputRolesUnchecked.kind();
        assert!(losses
            .iter()
            .any(|loss| loss.code == unchecked
                && loss.message.contains(&format!("refType {ref_type}"))));
        let unread = F3dLossCode::WorkPlaneConstructionUnread.kind();
        assert!(losses.iter().all(|loss| loss.code != unread));
    }
}

#[test]
fn a_one_selection_work_plane_of_another_form_stays_unread() {
    use Selection::{Entity, Other, Recipe};
    use Table::{Extra, PlacementLast, SelectionFirst};

    const TABLE: &str =
        "its reference table is not the RotateAngle owner, the placement, and one selection";
    const REFERENCES: &str = "its placement names references that the rule does not read";
    const OWNERS: &str = "its table does not name its angle owner and offset owner";
    let plain = |alter| (4, Entity, SelectionFirst, alter);
    for ((ref_type, selection, table, alter), reason) in [
        (
            (4, Other, SelectionFirst, Alter::Nothing),
            "its line input is not one persistent entity selection",
        ),
        (
            (4, Recipe, SelectionFirst, Alter::Nothing),
            "its line input is not one persistent entity selection",
        ),
        (
            (10, Entity, SelectionFirst, Alter::Nothing),
            "its face input is not one recipe selection",
        ),
        ((4, Entity, PlacementLast, Alter::Nothing), TABLE),
        ((10, Recipe, Extra, Alter::Nothing), TABLE),
        (
            plain(Alter::Flip),
            "its placement has no checked solved frame",
        ),
        (plain(Alter::PlaneReferences), REFERENCES),
        (plain(Alter::EdgeReferences), REFERENCES),
        (plain(Alter::FrameReference), REFERENCES),
        (
            plain(Alter::NoValue),
            "its placement names no single RotateAngle owner",
        ),
        (plain(Alter::OtherValueTarget), OWNERS),
        (
            plain(Alter::OtherExtraTarget),
            "its extraOffset names no ExtraOffset parameter of the plane",
        ),
        (plain(Alter::NamedExtra), OWNERS),
        (
            plain(Alter::NonzeroExtra),
            "an ExtraOffset parameter of the plane is not an evaluated zero",
        ),
        (
            plain(Alter::NoAngle),
            "its placement value names no evaluated RotateAngle parameter",
        ),
    ] {
        let (inputs, losses) = stated(ref_type, selection, table, alter);
        assert!(inputs.iter().all(|input| input.role.is_none()), "{reason}");
        let unread = F3dLossCode::WorkPlaneConstructionUnread.kind();
        assert!(
            losses
                .iter()
                .any(|loss| loss.code == unread && loss.message.contains(reason)),
            "{reason}: {losses:?}"
        );
    }
}

/// Add an earlier planar sketch at `origin` with `x_axis` and `y_axis` whose
/// curve `CURVE` is `curve`, and return the entity.
fn add_sketch(
    document: &mut Document,
    origin: [f64; 3],
    [x_axis, y_axis]: [[f64; 3]; 2],
    curve: PlanarCurve,
) -> SketchEntityId {
    use crate::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};
    use crate::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    use cadmpeg_ir::design::construction::{Construction, FrameValue};
    use cadmpeg_ir::design::ops::sketch::{
        EntityDefinition, Sketch, SketchEntity, SketchPlane, SketchSolve,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

    let unit = |axis: [f64; 3]| UnitVector3::normalized(Vector3::from(axis)).unwrap();
    let placement = DesignSketchPlacement {
        id: format!("f3d:Design/BulkStream.dat:design-sketch-placement#{SKETCH}"),
        scope_record_index: None,
        entity_id: format!("Sketch_{SKETCH}").try_into().unwrap(),
        display_name: None,
        visibility: None,
        class_tag: "400".to_owned().try_into().unwrap(),
        record_index: SKETCH,
        paired_class_tag: "400".to_owned().try_into().unwrap(),
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
    };
    let sketch = crate::record_ids::neutral_sketch_id(&placement);
    document.records.design_sketch_placements.push(placement);
    let normal = Vector3::from(x_axis).cross(Vector3::from(y_axis));
    let owner = document.id();
    document.sketches.records.push(Sketch {
        id: sketch.clone(),
        owner,
        name: None,
        plane: SketchPlane::Placed(Box::new(Construction {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: Some(FrameValue {
                origin: FinitePoint3::new(Point3::from(origin)).unwrap(),
                x_axis: unit(x_axis),
                y_axis: unit(y_axis),
                z_axis: UnitVector3::normalized(normal).unwrap(),
            }),
            resolved_in: BTreeMap::default(),
        })),
        origin: None,
        solve: SketchSolve {
            state: None,
            status: cadmpeg_ir::design::evaluation::EvaluationStatus::Current,
        },
        loops: Vec::new(),
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: None,
    });
    let native = "f3d:Design/BulkStream.dat:sketch-curve-identity#1".to_owned();
    document
        .records
        .sketch_curve_identities
        .push(SketchCurveIdentity {
            id: native.clone(),
            record_index: 1,
            owner_reference: Some(SKETCH),
            geometry_group: None,
            class_tag: "289".to_owned().try_into().unwrap(),
            byte_offset: 1,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(CURVE).unwrap(),
            secondary_id: 0,
            geometry: Some(SketchCurveGeometry::Line {
                start: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                end: FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).unwrap(),
                direction: unit([1.0, 0.0, 0.0]),
                normal: unit([0.0, 0.0, 1.0]),
            }),
            planar_z_noise: None,
            tail_marker: Some(0),
            construction: Some(false),
            fixed: Some(false),
        });
    let entity = SketchEntityId::mint("f3d:model:sketch-entity#11".to_owned()).unwrap();
    document.sketches.entities.push(SketchEntity {
        id: entity.clone(),
        sketch,
        definition: EntityDefinition::Free(curve),
        roles: Vec::new(),
        construction: Some(false),
        centerline: None,
        native: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: cadmpeg_ir::native::native_record_id(native),
    });
    entity
}

/// The target of the one pick of `input`.
fn target(input: &ConstructionInput) -> PickTarget {
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("a picked line")
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("a named line")
    };
    let [pick] = members.as_slice() else {
        panic!("one line")
    };
    pick.target.clone()
}

/// Set the solved frame of the work plane of `document`, with the stored
/// origin in centimeters.
fn set_frame(document: &mut Document, normal_axis: usize, origin: [f64; 3]) {
    let mut rows = [[0.0; 4]; 4];
    for (column, axis) in [(0, normal_axis + 1), (1, normal_axis + 2), (2, normal_axis)] {
        rows[axis % 3][column] = 1.0;
    }
    for (row, value) in origin.into_iter().enumerate() {
        rows[row][3] = value;
    }
    rows[3][3] = 1.0;
    document.records.design_parameter_scopes[0]
        .work_plane_frame_mut()
        .unwrap()
        .work_plane_transform = rows.try_into().unwrap();
}

/// Record `inputs` as the read selections of the work plane of `document`.
fn record_inputs(document: &mut Document, inputs: Vec<DesignWorkPlaneInput>) {
    document.records.design_parameter_scopes[0]
        .work_plane_frame_mut()
        .unwrap()
        .input_selections = Some(inputs);
}

fn assert_line_note(losses: &[LossNote], expected: &str) {
    let unchecked = F3dLossCode::WorkPlaneInputRolesUnchecked.kind();
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == unchecked && loss.message.contains(expected)),
        "{expected}: {losses:?}"
    );
}

const HELD_NOTE: &str = "its solved frame holds the line";
const APART_NOTE: &str = "does not lie in its solved frame";
const UNRESOLVED_NOTE: &str = "the line that its entity selection names is not resolved";

#[test]
fn a_line_angle_work_plane_names_the_sketch_line_that_its_solved_frame_holds() {
    const FLAT: [[f64; 3]; 2] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    const UPRIGHT: [[f64; 3]; 2] = [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let point = |u: f64, v: f64| FinitePoint2::new(Point2::new(u, v)).unwrap();
    let line = |end: (f64, f64)| PlanarCurve::Line {
        start: point(3.0, 0.0),
        end: point(end.0, end.1),
    };
    // The solved plane is z = 40 mm.
    for (label, origin, axes, curve, times, held, note) in [
        (
            "held",
            [0.0, 0.0, 40.0],
            FLAT,
            line((8.0, 6.0)),
            1,
            true,
            HELD_NOTE,
        ),
        (
            "above",
            [0.0, 0.0, 41.0],
            FLAT,
            line((8.0, 6.0)),
            1,
            false,
            APART_NOTE,
        ),
        (
            "crossing",
            [0.0, 0.0, 40.0],
            UPRIGHT,
            line((3.0, 5.0)),
            1,
            false,
            APART_NOTE,
        ),
        (
            "no length",
            [0.0, 0.0, 40.0],
            FLAT,
            line((3.0, 0.0)),
            1,
            false,
            UNRESOLVED_NOTE,
        ),
        (
            "point",
            [0.0, 0.0, 40.0],
            FLAT,
            PlanarCurve::Point(point(3.0, 0.0)),
            1,
            false,
            UNRESOLVED_NOTE,
        ),
        (
            "twice",
            [0.0, 0.0, 40.0],
            FLAT,
            line((8.0, 6.0)),
            2,
            false,
            UNRESOLVED_NOTE,
        ),
    ] {
        let mut document = document(4, Selection::Entity, Table::PlacementFirst, Alter::Nothing);
        set_frame(&mut document, 2, [2.0, 3.0, 4.0]);
        let entity = add_sketch(&mut document, origin, axes, curve);
        let input = DesignWorkPlaneInput::SketchCurve(DesignWorkPlaneSketchCurveInput {
            record_index: SELECTION,
            sketch_placement_record: u64::from(SKETCH),
            curve_identity: CURVE,
            sketch_placement_offset: 29,
        });
        record_inputs(&mut document, vec![input; times]);
        let (inputs, losses) = outcome(&document);
        let expected = if held {
            PickTarget::SketchEntity(entity)
        } else {
            PickTarget::Native { within: None }
        };
        assert_eq!(target(&inputs[0]), expected, "{label}");
        assert_eq!(named_record(&inputs[0]), Some(i64::from(SELECTION)));
        assert_line_note(&losses, note);
    }
}

#[test]
fn a_line_angle_work_plane_names_the_origin_axis_that_its_solved_frame_holds() {
    use cadmpeg_ir::design::selection::PrincipalEntity;

    let x_axis = PickTarget::Principal {
        entity: PrincipalEntity::XAxis,
        container: None,
    };
    let native = PickTarget::Native { within: None };
    let (x, xy) = (ORIGIN, ORIGIN + 3);
    for (label, identity, normal_axis, origin, expected, note) in [
        ("held", x, 1, [2.0, 0.0, 4.0], &x_axis, HELD_NOTE),
        ("parallel", x, 1, [2.0, 3.0, 4.0], &native, APART_NOTE),
        ("normal", x, 0, [0.0, 0.0, 0.0], &native, APART_NOTE),
        ("plane", xy, 1, [2.0, 0.0, 4.0], &native, UNRESOLVED_NOTE),
        (
            "unknown",
            9999,
            1,
            [2.0, 0.0, 4.0],
            &native,
            UNRESOLVED_NOTE,
        ),
    ] {
        let mut document = document(4, Selection::Entity, Table::PlacementFirst, Alter::Nothing);
        set_frame(&mut document, normal_axis, origin);
        add_origin_types(&mut document);
        record_inputs(
            &mut document,
            vec![DesignWorkPlaneInput::Entity(
                DesignWorkPlaneInputSelection {
                    record_index: SELECTION,
                    primary_identity: identity,
                    primary_identity_offset: 0,
                },
            )],
        );
        let (inputs, losses) = outcome(&document);
        assert_eq!(&target(&inputs[0]), expected, "{label}");
        assert_line_note(&losses, note);
    }
}

/// Register one component origin: the X, Y, and Z axes from `ORIGIN`, then the
/// XY, XZ, and YZ planes.
fn add_origin_types(document: &mut Document) {
    let component = "21F379C8-CAFD-4985-B461-767673A4C502";
    for (offset, guid, base, module, entities) in [
        (
            100,
            "19031004-3AB6-4D13-ABBF-C51EE214688D",
            None,
            "Geometry",
            vec![ORIGIN, ORIGIN + 1, ORIGIN + 2],
        ),
        (
            200,
            "8D424E29-DE23-4B1F-A3AD-84C52A497D1A",
            None,
            "Geometry",
            vec![ORIGIN + 3, ORIGIN + 4, ORIGIN + 5],
        ),
        (
            300,
            "7D5CB2CD-0000-4000-8000-000000000001",
            Some(component),
            "Component",
            vec![1],
        ),
    ] {
        document.records.design_types.push(
            SegmentType::try_new(
                format!("f3d:Design/MetaStream.dat:design-type#{offset}"),
                SegmentTypeData {
                    byte_offset: offset,
                    type_guid: guid.to_owned().try_into().unwrap(),
                    type_guid_offset: 0,
                    base_type_guid: base.map_or(BaseTypeGuid::Absent, |base: &str| {
                        BaseTypeGuid::Guid {
                            value: base.to_owned().try_into().unwrap(),
                            offset: 0,
                        }
                    }),
                    version: 1,
                    version_offset: 0,
                    module: module.into(),
                    entities: crate::records::identity::ReferenceRun::unlocated(entities),
                },
            )
            .unwrap(),
        );
    }
}

#[test]
fn a_work_plane_that_no_rule_reads_names_its_placement_ref_type() {
    for ref_type in [15, 17, 21] {
        let (inputs, losses) = stated(
            ref_type,
            Selection::Recipe,
            Table::SelectionFirst,
            Alter::Nothing,
        );
        assert!(inputs.iter().all(|input| input.role.is_none()));
        let unread = F3dLossCode::WorkPlaneConstructionUnread.kind();
        let reason = format!("no rule reads its placement refType {ref_type}");
        assert!(
            losses
                .iter()
                .any(|loss| loss.code == unread && loss.message.contains(&reason)),
            "{losses:?}"
        );
    }
}

/// Add the `WorkAxis` scope at `record` that references `axis_entity`, whose
/// line runs along `displacement` from `origin` in centimeters, list
/// `identity` as an axis entity, and return the pick of the scope.
fn add_work_axis(
    document: &mut Document,
    identity: u32,
    (record, axis_entity): (u32, Option<u32>),
    origin: [f64; 3],
    displacement: [f64; 3],
) -> PickTarget {
    use crate::bytes::reference_fields::ReadField;
    use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
    use crate::records::feature::work_axes::{DesignWorkAxisCandidate, DesignWorkAxisConstruction};

    let real = |value| ReadField::Value(FiniteReal::new(value).unwrap());
    let mut scope = DesignParameterScope::empty(
        &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{record}"),
        DesignFeatureKind::WorkAxis,
        record,
    );
    let DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() else {
        panic!("axis payload")
    };
    *slot = Some(DesignWorkAxisConstruction {
        axis_entity,
        candidates: vec![DesignWorkAxisCandidate {
            origin: origin.map(real),
            displacement: displacement.map(real),
            complete: true,
            ..Default::default()
        }],
        ..Default::default()
    });
    let feature = crate::record_ids::neutral_feature_id(&scope);
    document.records.design_parameter_scopes.push(scope);
    document.records.design_types.push(
        SegmentType::try_new(
            "f3d:Design/MetaStream.dat:design-type#400".to_owned(),
            SegmentTypeData {
                byte_offset: 400,
                type_guid: "19031004-3AB6-4D13-ABBF-C51EE214688D"
                    .to_owned()
                    .try_into()
                    .unwrap(),
                type_guid_offset: 0,
                base_type_guid: BaseTypeGuid::Absent,
                version: 0,
                version_offset: 0,
                module: "Geometry".into(),
                entities: crate::records::identity::ReferenceRun::unlocated(vec![u64::from(
                    identity,
                )]),
            },
        )
        .unwrap(),
    );
    PickTarget::Datum {
        feature,
        part: None,
    }
}

#[test]
fn a_line_angle_work_plane_names_the_construction_axis_that_its_solved_frame_holds() {
    const AXIS: u32 = 900;
    let native = PickTarget::Native { within: None };
    // The solved plane is z = 40 mm; the axis origin is in centimeters.
    let next = (AXIS + 1, None);
    let away = (AXIS + 4, Some(AXIS));
    let other = (AXIS + 1, Some(AXIS - 3));
    let on = [1.0, 2.0, 4.0];
    for (label, identity, scope, origin, held, note) in [
        ("held", u64::from(AXIS), next, on, true, HELD_NOTE),
        ("referenced", u64::from(AXIS), away, on, true, HELD_NOTE),
        ("other", u64::from(AXIS), other, on, false, UNRESOLVED_NOTE),
        (
            "apart",
            u64::from(AXIS),
            next,
            [1.0, 2.0, 5.0],
            false,
            APART_NOTE,
        ),
        ("no scope", 950, next, on, false, UNRESOLVED_NOTE),
    ] {
        let mut document = document(4, Selection::Entity, Table::PlacementFirst, Alter::Nothing);
        set_frame(&mut document, 2, [2.0, 3.0, 4.0]);
        add_origin_types(&mut document);
        let axis = add_work_axis(&mut document, AXIS, scope, origin, [1.0, 0.0, 0.0]);
        record_inputs(
            &mut document,
            vec![DesignWorkPlaneInput::Entity(
                DesignWorkPlaneInputSelection {
                    record_index: SELECTION,
                    primary_identity: identity,
                    primary_identity_offset: 0,
                },
            )],
        );
        let (inputs, losses) = outcome(&document);
        let expected = if held { &axis } else { &native };
        assert_eq!(&target(&inputs[0]), expected, "{label}");
        assert_eq!(named_record(&inputs[0]), Some(i64::from(SELECTION)));
        assert_line_note(&losses, note);
    }
}
