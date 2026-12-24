// SPDX-License-Identifier: Apache-2.0

use super::*;

/// `document` with the tool members 101 and 102, each a line of one Sketch.
fn with_sketch_lines(mut document: Document) -> Document {
    use crate::records::sketch_geometry::SketchCurveIdentity;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;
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
            id: SketchEntityId::mint(format!("synthetic:test:sketch-entity#{record}")).unwrap(),
            sketch: SketchId::mint("synthetic:test:sketch#tool").unwrap(),
            definition: EntityDefinition::Free(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(0.0, y)).unwrap(),
                end: FinitePoint2::new(Point2::new(3.0, y)).unwrap(),
            }),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: cadmpeg_ir::native::native_record_id(&native_id),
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

/// [`with_sketch_lines`] with the entities in a spatial Sketch that has no
/// placement.
fn with_spatial_entities(document: Document) -> Document {
    use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, SketchEntity, SpatialCurve};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::units::FinitePoint3;
    let mut document = with_sketch_lines(document);
    for (record, entity) in (101..).zip(std::mem::take(&mut document.sketches.entities)) {
        document.sketches.spatial_entities.push(SketchEntity {
            id: SpatialSketchEntityId::mint(format!("synthetic:test:spatial-entity#{record}"))
                .unwrap(),
            sketch: SpatialSketchId::mint("synthetic:test:spatial-sketch#tool").unwrap(),
            definition: EntityDefinition::Free(SpatialCurve::Point(
                FinitePoint3::new(Point3::new(0.0, 0.0, 1.0)).unwrap(),
            )),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: entity.native_ref,
        });
    }
    document
}

/// The vector of the split direction in the record of a Split Face.
#[derive(Clone, Copy)]
enum StoredVector {
    /// The record has no direction.
    Absent,
    /// The record has a direction whose vector is not read.
    Unread,
    Read([f64; 3]),
}

/// The operation of a Split Face by two lines of a Sketch, with the method that
/// `family`, `projection`, and `direction` store.
fn face_split(family: u32, projection: u8, direction: StoredVector) -> (Stated, SplitMethod) {
    face_split_of(with_sketch_lines, family, projection, direction)
}

/// [`face_split`] by the Sketch entities that `with_tools` adds.
fn face_split_of(
    with_tools: fn(Document) -> Document,
    family: u32,
    projection: u8,
    direction: StoredVector,
) -> (Stated, SplitMethod) {
    use crate::records::feature::split_face::{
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
        StoredVector::Unread | StoredVector::Read(_) => DesignSplitFaceDirectionReference::Local {
            target: Located {
                value: 300,
                offset: 0,
            },
            inline_type_guid: None,
        },
    };
    operation.direction = match direction {
        StoredVector::Absent => None,
        StoredVector::Unread => Some(None),
        StoredVector::Read(vector) => Some(Some(vector.map(real))),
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

#[test]
fn a_projection_along_a_vector_that_is_not_read_is_unstated() {
    const VECTOR: &str = "the vector of the split direction";
    let (stated, _) = face_split(0, 1, StoredVector::Read([0.0, 0.0, 1.0]));
    assert!(!stated.lost(VECTOR));
    let (stated, _) = face_split(0, 1, StoredVector::Unread);
    assert!(stated.lost(VECTOR));
    assert!(!stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
}
