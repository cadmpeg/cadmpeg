// SPDX-License-Identifier: Apache-2.0
use crate::design::sketches::{SketchConstraintDefinition, SketchEntity, SketchGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Length, PositiveLength};
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

fn entity(id: &str, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id).unwrap(),
        SketchId::mint("generated:test:sketch#0").unwrap(),
        geometry,
    )
}

fn ellipse(id: &str, center: Point2) -> SketchEntity {
    entity(
        id,
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            center: FinitePoint2::new(center).unwrap(),
            major: UnitVector2::new([1.0, 0.0]).unwrap(),
            radii: [
                PositiveLength::new(4.0).unwrap(),
                PositiveLength::new(2.0).unwrap(),
            ],
            range: None,
        }),
    )
}

#[test]
fn a_linear_annotation_with_an_ellipse_radius_mask_states_that_radius() {
    use crate::design::decode::parameters::parse_design_parameter_record;
    use crate::design::test_support::parameter_record;
    use crate::records::dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
        DesignDimensionAnnotationOperand,
    };
    let ellipse = ellipse("generated:test:ellipse#first", Point2::new(1.0, 2.0));
    let circle = entity(
        "generated:test:circle#second",
        SketchGeometry::circle(Point2::new(1.0, 2.0), Length::new(4.0).unwrap()).unwrap(),
    );
    let parameter = |source_kind: &str, unit: &str, centimetres: f64| {
        parse_design_parameter_record(&parameter_record(
            Some(44),
            "value",
            source_kind,
            Some(unit),
            "d1",
            centimetres,
        ))
        .expect("generated dimension parameter is canonical")
    };
    let parameter_id = cadmpeg_ir::design::ids::ParameterId::mint("generated:test:parameter#0")
        .expect("identity grammar");
    let raw_frame = |annotation_bytes: Vec<u8>, records: &[u32]| {
        let annotation_at = 24
            + 15 * cadmpeg_core::decode::u64_from_index(records.len())
            + cadmpeg_core::decode::u64_from_index(
                crate::layout::dimension_annotation_genesis_metadata::LEN,
            );
        let owner_reference_at =
            annotation_at + cadmpeg_core::decode::u64_from_index(annotation_bytes.len()) + 1;
        let operand = |index: u32, at: u64| DesignDimensionAnnotationOperand {
            geometry_record_index: std::num::NonZeroU32::new(index),
            geometry_reference_offset: at + 1,
            role: 4,
            role_offset: at + 11,
        };
        DesignDimensionAnnotationFrame::try_new(DesignDimensionAnnotationFrameDraft {
            id: "f3d:Design/BulkStream.dat:design-dimension-annotation-frame#0".into(),
            companion_record_index: None,
            governing_companion_record_index: 15,
            byte_offset: 0,
            class_tag: "256".to_owned().try_into().unwrap(),
            record_index: 14,
            frame_length: 300,
            operands: records
                .iter()
                .zip((0..).map(|ordinal: u64| 24 + 15 * ordinal))
                .map(|(record, at)| operand(*record, at))
                .collect(),
            entity_genesis: Some(0),
            metadata_absent: false,
            annotation_bytes,
            annotation_byte_offset: annotation_at,
            governing_owner_record_index: 13,
            governing_owner_reference_offset: owner_reference_at,
            return_members: records
                .iter()
                .filter_map(|record| std::num::NonZeroU32::new(*record))
                .zip((0..).map(|ordinal: u64| owner_reference_at + 15 + 11 * ordinal))
                .map(|(value, offset)| crate::records::identity::Located { value, offset })
                .collect(),
            paired_class_tag: "257".to_owned().try_into().unwrap(),
            paired_byte_offset: 300,
            owner_reference: 100,
            owner_reference_offset: 320,
        })
        .unwrap()
    };
    let frame = |mask: u64, records: &[u32]| {
        let mut annotation_bytes = vec![0; 44];
        annotation_bytes.extend_from_slice(&mask.to_le_bytes());
        raw_frame(annotation_bytes, records)
    };
    let state_with = |frame: &DesignDimensionAnnotationFrame,
                      entity: &SketchEntity,
                      (kind, unit, centimetres): (&str, &str, f64),
                      tolerance: f64| {
        crate::design::dimensions::annotation_ellipse_radius_definition(
            frame,
            entity,
            (&parameter(kind, unit, centimetres), &parameter_id),
            tolerance,
        )
    };
    let state =
        |frame: &DesignDimensionAnnotationFrame,
         entity: &SketchEntity,
         kind: &str,
         centimetres: f64| { state_with(frame, entity, (kind, "mm", centimetres), 0.0) };
    let major = frame(0x100_0000, &[0, 10]);
    let minor = frame(0x200_0000, &[0, 10]);
    assert!(matches!(
        state(&major, &ellipse, "Linear Dimension-2", 0.4),
        Some(SketchConstraintDefinition::MajorRadius { entity, parameter })
            if entity == *ellipse.id() && parameter == parameter_id
    ));
    assert!(matches!(
        state(&minor, &ellipse, "Linear Dimension-2", 0.2),
        Some(SketchConstraintDefinition::MinorRadius { entity, .. }) if entity == *ellipse.id()
    ));
    assert!(state(&major, &ellipse, "Linear Dimension-2", 0.2).is_none());
    assert!(state(&minor, &ellipse, "Linear Dimension-2", 0.4).is_none());
    assert!(state(&major, &circle, "Linear Dimension-2", 0.4).is_none());
    assert!(state(&major, &ellipse, "Radius Dimension-2", 0.4).is_none());
    assert!(state(
        &frame(0x800_0000_0000, &[0, 10]),
        &ellipse,
        "Linear Dimension-2",
        0.4
    )
    .is_none());
    assert!(state(
        &frame(0x100_0000, &[9, 10]),
        &ellipse,
        "Linear Dimension-2",
        0.4
    )
    .is_none());
    assert!(state(
        &frame(0x100_0000, &[10, 0]),
        &ellipse,
        "Linear Dimension-2",
        0.4
    )
    .is_none());
    assert!(state(
        &frame(0x100_0000, &[0, 0, 10]),
        &ellipse,
        "Linear Dimension-2",
        0.4
    )
    .is_none());
    assert!(state(
        &raw_frame(vec![0; 7], &[0, 10]),
        &ellipse,
        "Linear Dimension-2",
        0.4
    )
    .is_none());
    assert!(state_with(&major, &ellipse, ("Linear Dimension-2", "deg", 0.4), 0.0).is_none());
    for tolerance in [f64::NAN, -1.0] {
        assert!(state_with(
            &major,
            &ellipse,
            ("Linear Dimension-2", "mm", 0.4),
            tolerance
        )
        .is_none());
    }
    assert!(state_with(&major, &ellipse, ("Linear Dimension-2", "mm", 0.41), 0.2).is_some());
    assert!(state_with(&major, &ellipse, ("Linear Dimension-2", "mm", 0.41), 0.05).is_none());
}
