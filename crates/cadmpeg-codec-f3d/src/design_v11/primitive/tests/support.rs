// SPDX-License-Identifier: Apache-2.0
//! The plane that the placement of a cylinder or box is built on (`f3d.md`
//! §3.1, "The support selection of a cylinder").

use super::{length, placement, primitive, scope};
use crate::design_v11::body::tests::{
    datum, names, picks, reference, referring, work_plane, Document,
};
use crate::test_support::origin_types::{component_row, origin_design_types};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::primitives::{
    DesignBoxPrimitive, DesignCylinderBodies, DesignCylinderConstruction, DesignCylinderPrimitive,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut, DesignWorkPlaneInputSelection,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ops::swept::PrimitiveShape;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};

const META_STREAM: &str = "f3d:Design/MetaStream.dat";
const SELECTION: u32 = 100;
const PLACEMENT: u32 = 104;
/// The first of the six origin entities: three axes, then XY, XZ and YZ.
const ORIGIN: u64 = 40;
const NATIVE: PickTarget = PickTarget::Native { within: None };
const XZ: PickTarget = PickTarget::Principal {
    entity: PrincipalEntity::XzPlane,
    container: None,
};

/// The frame of the XZ plane with its origin at (10, `y`, 30) mm.
fn on_xz(y: f64) -> SketchPlacementMatrix {
    [
        [0.0, 1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0, y / 10.0],
        [1.0, 0.0, 0.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
    .try_into()
    .unwrap()
}

fn support_placement(frame: SketchPlacementMatrix) -> DesignPlacementConstruction {
    let mut placement = placement();
    placement.record_index = u64::from(PLACEMENT);
    placement.fields.matrix.as_mut().unwrap().value = frame;
    placement
}

fn support_selection(primary_identity: u64) -> DesignWorkPlaneInputSelection {
    DesignWorkPlaneInputSelection {
        record_index: SELECTION,
        primary_identity,
        primary_identity_offset: 0,
    }
}

fn cylinder(identity: u64, frame: SketchPlacementMatrix) -> DesignParameterScope {
    let mut cylinder = scope(DesignFeatureKind::CylinderPrimitive);
    if let DesignScopePayloadMut::CylinderPrimitive(slot) = cylinder.payload_mut() {
        *slot = Some(DesignCylinderPrimitive {
            height: cadmpeg_ir::scalar::NonZeroReal::new(2.0).unwrap(),
            height_record_index: 41,
            height_offset: 0,
            diameter: cadmpeg_ir::scalar::PositiveReal::new(1.0).unwrap(),
            diameter_record_index: 42,
            diameter_offset: 0,
            construction: Some(DesignCylinderConstruction {
                placement_record_index: PLACEMENT,
                bodies: Some(DesignCylinderBodies::default()),
                local_frame: None,
            }),
            support_selection: Some(support_selection(identity)),
            transform: Some(Located {
                value: frame,
                offset: 72,
            }),
            operation: DesignExtrudeOperation::NewBody,
            operation_offset: 22,
        });
    }
    cylinder
}

/// A primitive on a placement with the frame `frame`, in a stream with one
/// component.
fn document(
    primitive: DesignParameterScope,
    frame: SketchPlacementMatrix,
    planes: impl IntoIterator<Item = DesignParameterScope>,
) -> Document {
    let mut scopes = vec![primitive];
    scopes.extend(planes);
    let mut document = Document::new(scopes);
    document
        .records
        .design_placement_constructions
        .push(support_placement(frame));
    document.records.design_types = origin_design_types(META_STREAM, ORIGIN);
    document
        .records
        .design_types
        .push(component_row(META_STREAM, [1]));
    document
}

/// The target of the one placement pick, and the record that it names.
fn support(document: &Document) -> (PickTarget, i64) {
    let stated = document.stated();
    let placement = primitive(&stated).placement.as_ref().unwrap();
    assert!(placement.resolved.is_some());
    let selection = reference(&placement.inputs[0]);
    let [pick] = picks(selection) else {
        panic!("expected one pick")
    };
    (pick.target.clone(), names(selection)[0])
}

#[test]
fn a_cylinder_names_the_origin_plane_that_its_placement_lies_in() {
    let read = |identity, y| {
        let frame = on_xz(y);
        support(&document(cylinder(identity, frame), frame, []))
    };
    assert_eq!(read(ORIGIN + 4, 0.0), (XZ, i64::from(SELECTION)));
    // An origin axis, an unregistered entity, a plane with another normal, and
    // a frame off the plane.
    for (identity, y) in [
        (ORIGIN + 1, 0.0),
        (999, 0.0),
        (ORIGIN + 3, 0.0),
        (ORIGIN + 4, 5.0),
    ] {
        assert_eq!(
            read(identity, y),
            (NATIVE, i64::from(SELECTION)),
            "identity={identity} y={y}"
        );
    }
}

#[test]
fn a_box_names_the_origin_plane_that_its_placement_lies_in() {
    let mut stored: DesignBoxPrimitive = json::from_value(cadmpeg_core::json!({
        "length":2.0,"length_record_index":61,"length_offset":0,
        "width":3.0,"width_record_index":62,"width_offset":0,
        "height":4.0,"height_record_index":63,"height_offset":0,
        "offset_x":0.0,"offset_x_record_index":64,"offset_x_offset":0,
        "offset_y":0.0,"offset_y_record_index":65,"offset_y_offset":0,
        "operation":"new_body","operation_offset":0
    }))
    .unwrap();
    stored.transform = Some(Located {
        value: SketchPlacementMatrix::IDENTITY,
        offset: 72,
    });
    stored.support_selection = Some(support_selection(ORIGIN + 4));
    let mut scope = scope(DesignFeatureKind::BoxPrimitive);
    if let DesignScopePayloadMut::BoxPrimitive(slot) = scope.payload_mut() {
        *slot = Some(stored);
    }
    let scope = referring(scope, &[SELECTION, PLACEMENT, 61, 62, 63, 64, 65, 66]);
    for (y, target) in [(0.0, XZ), (5.0, NATIVE)] {
        let document = document(scope.clone(), on_xz(y), []);
        assert_eq!(support(&document), (target, i64::from(SELECTION)), "y={y}");
        assert_eq!(
            primitive(&document.stated()).shape,
            PrimitiveShape::Box {
                size: [length(20.0), length(30.0), length(40.0)],
            }
        );
    }
}

#[test]
fn a_support_with_two_equal_placement_records_stays_native() {
    let frame = on_xz(0.0);
    let mut document = document(cylinder(ORIGIN + 4, frame), frame, []);
    document
        .records
        .design_placement_constructions
        .push(support_placement(frame));
    assert_eq!(support(&document), (NATIVE, i64::from(SELECTION)));
}

#[test]
fn a_cylinder_names_a_work_plane_that_precedes_it_alone() {
    const PLANE: u32 = 60;
    let plane = work_plane(PLANE);
    let level = SketchPlacementMatrix::IDENTITY;
    let mut document = document(
        cylinder(u64::from(PLANE - 1), level),
        level,
        [plane.clone()],
    );
    let feature = crate::record_ids::neutral_feature_id(&plane);
    let cylinder = document.id();
    for (members, expected) in [
        ([&feature, &cylinder], (datum(&plane), i64::from(PLANE))),
        ([&cylinder, &feature], (NATIVE, i64::from(SELECTION))),
    ] {
        document.ir.design.containers = vec![Container::Ordered {
            id: ContainerId::mint("f3d:design:timeline#root").unwrap(),
            kind: OrderedKind::Timeline,
            members: members.map(|id| Member::Feature(id.clone())).to_vec(),
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            name: None,
            placement: None,
        }];
        assert_eq!(support(&document), expected);
    }
}
