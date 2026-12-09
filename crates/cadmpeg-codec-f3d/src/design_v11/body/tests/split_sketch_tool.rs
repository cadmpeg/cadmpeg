// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn body_split_reads_a_two_member_sketch_curve_tool_group() {
    use crate::records::sketch_geometry::SketchCurveIdentity;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;
    let mut document = Document::new([split_scope(true)]).groups([
        group(0, 100, &[101, 102], DesignOperandRole::ROLE_0X21),
        group(3, 103, &[104], DesignOperandRole::BODIES_A),
    ]);
    for (ordinal, record) in [101, 102].into_iter().enumerate() {
        let identity = 800 + ordinal as u64;
        let native_id = format!("{STREAM}:sketch-curve#{record}");
        let mut wire = json::to_value(&entity(record, 600, None)).unwrap();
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
            });
        document.sketches.entities.push(SketchEntity {
            id: SketchEntityId::mint(format!("synthetic:test:sketch-entity#{record}")).unwrap(),
            sketch: SketchId::mint("synthetic:test:sketch#tool").unwrap(),
            definition: EntityDefinition::Free(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(0.0, ordinal as f64)).unwrap(),
                end: FinitePoint2::new(Point2::new(3.0, ordinal as f64)).unwrap(),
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
    let stated = document.stated();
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
