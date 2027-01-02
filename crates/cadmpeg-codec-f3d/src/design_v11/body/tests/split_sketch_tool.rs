// SPDX-License-Identifier: Apache-2.0

use super::*;

pub(super) fn with_sketch_lines(mut document: Document) -> Document {
    use cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FinitePoint2;
    for (ordinal, record, identity, y) in [(0_u8, 101, 800_u64, 0.0), (1, 102, 801, 1.0)] {
        let native_id = format!("{STREAM}:sketch-curve#{record}");
        let mut wire = json::to_value(entity(record, 600, None)).unwrap();
        wire["primary_identity_offset"] = 29.into();
        wire["secondary_identity"] = identity.into();
        wire["secondary_identity_offset"] = 37.into();
        wire["next_byte_offset"] = 45.into();
        wire["group_member_ordinal"] = ordinal.into();
        document
            .records
            .design_entity_selection_operands
            .push(json::from_value(wire).unwrap());
        document
            .records
            .sketch_curve_identities
            .push(SketchCurveIdentity {
                id: native_id.clone(),
                record_index: record,
                owner_reference: Some(600),
                geometry_group: None,
                class_tag: "372".to_owned().try_into().unwrap(),
                byte_offset: 0,
                geometry_offset: 0,
                entity_genesis: None,
                primary_id: identity.try_into().unwrap(),
                secondary_id: 0,
                geometry: None,
                planar_z_noise: None,
                tail_marker: None,
                construction: None,
                fixed: None,
            });
        document.sketches.entities.push(SketchEntity {
            native_ref: cadmpeg_ir::native::native_record_id(&native_id),
            ..SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:sketch-entity#{record}")).unwrap(),
                SketchId::mint("synthetic:test:sketch#tool").unwrap(),
                EntityDefinition::Free(PlanarCurve::Line {
                    start: FinitePoint2::new(Point2::new(0.0, y)).unwrap(),
                    end: FinitePoint2::new(Point2::new(3.0, y)).unwrap(),
                }),
            )
        });
    }
    document
}

#[test]
fn body_split_reads_a_two_member_sketch_curve_tool_group() {
    let document = Document::new([split_scope(true)]).groups([
        group(0, 100, &[101, 102], DesignOperandRole::ROLE_0X21),
        group(3, 103, &[104], DesignOperandRole::BODIES_A),
    ]);
    let stated = with_sketch_lines(document).stated();
    assert!(stated.noted(F3dLossCode::FeatureSplitSketchNormalAssumed));
    assert!(!stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
    let FeatureOperation::Split(split) = stated.operation else {
        panic!("split")
    };
    let SplitMode::ByTools {
        tools: SplitTool::Geometry { tools, extend },
        method,
        kept,
        ..
    } = split.mode
    else {
        panic!("geometry tools")
    };
    assert_eq!(picks(&tools).len(), 2);
    assert!(picks(&tools)
        .iter()
        .all(|pick| matches!(pick.target, PickTarget::SketchEntity(_))));
    assert_eq!(
        method,
        Some(SplitMethod::Project(Box::new(
            ProjectionDirection::SketchNormal
        )))
    );
    assert_eq!(extend, Some(ToolExtension::Extended { method: None }));
    assert_eq!(
        kept,
        Some(Kept::All {
            form: Some(PieceForm::Bodies)
        })
    );
}

fn with_spatial_entities(document: Document) -> Document {
    in_spatial_sketch(with_sketch_lines(document))
}

/// Put the sketch entities of `document` into a spatial Sketch of its feature.
pub(super) fn in_spatial_sketch(mut document: Document) -> Document {
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};
    use cadmpeg_ir::design::ops::sketch::{
        EntityDefinition, SketchEntity, SketchSolve, SpatialCurve, SpatialSketch,
    };
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    let sketch = SpatialSketchId::mint("synthetic:test:spatial-sketch#tool").unwrap();
    document.sketches.spatial = vec![SpatialSketch::new(
        sketch.clone(),
        document.id(),
        SketchSolve::new(EvaluationStatus::Current),
    )];
    for (record, entity) in (101..).zip(std::mem::take(&mut document.sketches.entities)) {
        document.sketches.spatial_entities.push(SketchEntity {
            native_ref: entity.native_ref,
            ..SketchEntity::new(
                SpatialSketchEntityId::mint(format!("synthetic:test:spatial-entity#{record}"))
                    .unwrap(),
                sketch.clone(),
                EntityDefinition::Free(SpatialCurve::Point(
                    FinitePoint3::new(Point3::new(0.0, 0.0, 1.0)).unwrap(),
                )),
            )
        });
    }
    document
}

#[derive(Clone, Copy)]
enum StoredVector {
    Absent,
}

fn face_split(family: u32, projection: u8, direction: StoredVector) -> (Stated, SplitMethod) {
    face_split_of(with_sketch_lines, family, projection, direction)
}

fn face_split_of(
    with_tools: fn(Document) -> Document,
    family: u32,
    projection: u8,
    direction: StoredVector,
) -> (Stated, SplitMethod) {
    use cadmpeg_f3d_native::records::feature::split_face::{
        DesignSplitFaceDirectionReference, DesignSplitFaceMethodControl, DesignSplitFaceOperation,
    };
    let mut operation = DesignSplitFaceOperation::unresolved(0);
    operation.control = Some(DesignSplitFaceMethodControl {
        family,
        projection,
        extension: 0,
    });
    operation.direction_reference = match direction {
        StoredVector::Absent => DesignSplitFaceDirectionReference::Null,
    };
    operation.direction = match direction {
        StoredVector::Absent => None,
    }
    .map(|value| Located { value, offset: 0 });
    let mut split = scope(DesignFeatureKind::SplitFace);
    let DesignScopePayloadMut::SplitFace(payload) = split.payload_mut() else {
        panic!("a Split Face payload")
    };
    *payload = Some(operation);
    let document = Document::new([split]).groups([
        group(0, 100, &[101, 102], DesignOperandRole::ROLE_0X21),
        group(3, 103, &[104], DesignOperandRole::ROLE_0X10),
    ]);
    let stated = with_tools(document).stated();
    let FeatureOperation::Split(split) = &stated.operation else {
        panic!("split")
    };
    let SplitMode::ByTools {
        method: Some(method),
        ..
    } = &split.mode
    else {
        panic!("a split method")
    };
    let method = method.clone();
    (stated, method)
}

#[test]
fn a_surface_intersection_cuts_with_the_sweep_of_a_sketch_curve_along_its_sketch_normal() {
    let (stated, method) = face_split(1, 0, StoredVector::Absent);
    let normal = SplitMethod::Project(Box::new(ProjectionDirection::SketchNormal));
    assert_eq!(method, normal);
    assert!(!stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
    assert!(!stated.noted(F3dLossCode::FeatureSplitSketchNormalAssumed));

    let (stated, method) = face_split(1, 1, StoredVector::Absent);
    let closest = SplitMethod::Project(Box::new(ProjectionDirection::SurfaceNormal));
    assert_eq!(method, closest);
    assert!(!stated.noted(F3dLossCode::FeatureSplitSketchNormalAssumed));
    assert!(!stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
}

#[test]
fn a_curve_of_a_spatial_sketch_without_a_read_plane_leaves_the_cut_unread() {
    let (stated, method) = face_split_of(with_spatial_entities, 1, 0, StoredVector::Absent);
    assert_eq!(method, SplitMethod::Intersect);
    assert!(stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
    assert!(!stated.noted(F3dLossCode::FeatureSplitSketchNormalAssumed));

    let (stated, _) = face_split_of(with_spatial_entities, 1, 1, StoredVector::Absent);
    assert!(!stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
}

/// Spatial Sketch curves of the root component as the tool of a Split in a
/// component that a quarter turn about the X axis places.
fn with_curves_of_the_root_component(document: Document) -> Document {
    use crate::design_v11::extrude::tests::profile_place::{
        component, place, turned, turned_place,
    };
    use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
    use cadmpeg_f3d_native::records::sketch_placement::{
        DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
    };
    let mut document = with_spatial_entities(document).occurrences(&["1"]);
    let placement = DesignSketchPlacement {
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: format!("{STREAM}:placement#600"),
        scope_record_index: None,
        entity_id: "0_600".to_owned().try_into().unwrap(),
        visibility: None,
        class_tag: "256".to_owned().try_into().unwrap(),
        record_index: 600,
        paired_class_tag: "257".to_owned().try_into().unwrap(),
        display_name: None,
    };
    let sketch = crate::record_ids::neutral_spatial_sketch_id(&placement);
    document.records.design_sketch_placements.push(placement);
    document.sketches.spatial[0].id = sketch.clone();
    for entity in &mut document.sketches.spatial_entities {
        entity.sketch = sketch.clone();
    }
    document.occurrences[0].prototype = component("n");
    document.occurrences[0].transform = turned();
    document.component = Some(component("n"));
    document.records.design_parameter_scopes[0].operand_places = vec![DesignProfilePlaces {
        group_record_index: 100,
        own: turned_place(&["1"]),
        source: place(&[], 0.0),
    }];
    document
}

/// The normal of the Sketch plane is the Z axis of the root component, which is
/// the Y axis of the turned component.
#[test]
fn the_sweep_of_spatial_curves_of_another_component_lies_in_the_component_of_the_split() {
    let (stated, method) = face_split_of(
        with_curves_of_the_root_component,
        1,
        0,
        StoredVector::Absent,
    );
    assert!(stated.noted(F3dLossCode::FeatureSplitSketchNormalAssumed));
    let SplitMethod::Project(projected) = &method else {
        panic!("a projection: {method:?}")
    };
    let ProjectionDirection::Along(along) = projected.as_ref() else {
        panic!("a direction: {projected:?}")
    };
    let direction = *along.resolved.unwrap().as_raw();
    assert!(
        (direction - Vector3::new(0.0, 1.0, 0.0)).norm() < 1e-12,
        "{direction:?}"
    );
    let FeatureOperation::Split(split) = &stated.operation else {
        panic!("split")
    };
    let SplitMode::ByTools {
        tools: SplitTool::Geometry { tools, .. },
        ..
    } = &split.mode
    else {
        panic!("geometry tools")
    };
    assert_eq!(picks(tools).len(), 2);
    assert!(picks(tools).iter().all(|pick| pick.context.is_some()));
}
