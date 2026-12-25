// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

mod ellipse_radius;
mod ellipse_relations;
mod frame_fixtures;
mod linear;
mod offset;
mod offset_binding;
mod offset_group_frame;
mod owner_scoped;
mod recipe;
mod relations;
mod sketch_relation_bounds;

const EPS_DIMENSION_PROJECTION_LINEAR: f64 = 1.0e-6;

/// `parameter` with its evaluated value as the measured one.
fn driving<'a>(
    parameter: &'a crate::records::parameters::DesignParameter,
    id: &'a cadmpeg_ir::design::ids::ParameterId,
) -> crate::design::dimensions::MeasuredParameter<'a> {
    crate::design::dimensions::MeasuredParameter {
        parameter,
        id,
        value: parameter.evaluated_value().get(),
    }
}

fn project_dimension_constraints(
    inputs: &crate::design::dimensions::DimensionConstraintInputs<'_>,
    spatial_sketches: &[crate::design::sketches::SpatialSketch],
) -> Vec<crate::design::sketches::SketchConstraint> {
    crate::design::dimensions::project_dimension_constraints(
        inputs,
        &[],
        spatial_sketches,
        EPS_DIMENSION_PROJECTION_LINEAR,
    )
    .0
}

fn project_spatial_dimension_constraints(
    inputs: &crate::design::dimensions::DimensionConstraintInputs<'_>,
    spatial_sketches: &[crate::design::sketches::SpatialSketch],
    spatial_entities: &[crate::design::sketches::SpatialSketchEntity],
) -> Vec<crate::design::sketches::SpatialSketchConstraint> {
    crate::design::dimensions::project_spatial_dimension_constraints(
        inputs,
        spatial_sketches,
        spatial_entities,
        EPS_DIMENSION_PROJECTION_LINEAR,
    )
}

/// A presentation frame over two geometry records, with no presentation bytes
/// and no owner.
fn presentation_frame(
    id: String,
    operands: [u32; 2],
) -> crate::records::dimensions::DesignDimensionPresentationFrame {
    let class =
        |tag: &str| crate::records::references::DesignClassTag::try_from(tag.to_owned()).unwrap();
    crate::records::dimensions::DesignDimensionPresentationFrame {
        id,
        byte_offset: 0,
        class_tag: class("289"),
        record_index: 0,
        frame_length: 0,
        operands: operands
            .into_iter()
            .map(
                |record_index| crate::records::dimensions::DesignDimensionPresentationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(record_index).unwrap(),
                    geometry_reference_offset: 0,
                    role: 0,
                    role_offset: 0,
                },
            )
            .collect(),
        presentation_bytes: Vec::new().into(),
        presentation_byte_offset: 0,
        paired_class_tag: class("291"),
        paired_byte_offset: 0,
        owner_reference: 0,
        owner_reference_offset: 0,
        governing_owner_record_index: 0,
        governing_parameter_record_index: 0,
        governing_companion_record_index: 0,
    }
}

/// Parameter record 20 of stream `f3d:A`: a millimetre dimension that record 21
/// owns.
fn millimetre_parameter(
    source_ordinal: u32,
    source_kind: &str,
    expression: &str,
    name: &str,
    evaluated_value: f64,
) -> crate::records::parameters::DesignParameter {
    use crate::records::identity::{Located, RecordedValue};
    use crate::records::parameters::{
        DesignParameter, DesignParameterDiscriminator, DesignParameterDraft, DesignParameterSource,
    };

    DesignParameter::try_from(DesignParameterDraft {
        id: "f3d:A:design-parameter#20".into(),
        byte_offset: 0,
        class_tag: crate::records::references::DesignClassTag::try_from("305".to_owned()).unwrap(),
        record_index: 20,
        source_ordinal,
        source: DesignParameterSource::new(
            source_kind.into(),
            Some(21),
            Some(Located {
                value: DesignParameterDiscriminator::Code0,
                offset: 22,
            }),
        )
        .unwrap(),
        expression: expression.into(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: Some(RecordedValue {
            value: "mm".into(),
            offset: 70,
        }),
        name: name.into(),
        name_offset: 80,
        evaluated_value,
        evaluated_value_offset: 90,
    })
    .unwrap()
}

mod numerical_ranges;
mod parameter_iteration;

mod container_companions;
mod relation_kinds;
mod typed_frames;

#[test]
fn planar_dimension_output_keeps_unplaced_constraints() {
    let constraint = crate::design::sketches::SketchConstraint {
        id: cadmpeg_ir::design::ids::SketchConstraintId::mint(
            "synthetic:test:id#dimension-limit-constraint",
        )
        .unwrap(),
        sketch: cadmpeg_ir::design::ids::SketchId::mint("synthetic:test:id#dimension-limit-sketch")
            .unwrap(),
        definition: crate::design::sketches::SketchConstraintDefinition::Horizontal {
            entity: cadmpeg_ir::design::ids::SketchEntityId::mint(
                "synthetic:test:id#dimension-limit-line",
            )
            .unwrap(),
        },
        driving: None,
        native_ref: None,
    };
    let output = crate::design::dimensions::retain_planar_dimension_constraints(
        &[],
        &[],
        vec![constraint.clone()],
    );
    assert_eq!(output, [constraint]);
}

/// An entity of the generated test sketch.
pub(super) fn sketch_entity(
    id: &str,
    geometry: crate::design::sketches::SketchGeometry,
) -> crate::design::sketches::SketchEntity {
    crate::design::sketches::SketchEntity::new(
        cadmpeg_ir::design::ids::SketchEntityId::mint(id).unwrap(),
        cadmpeg_ir::design::ids::SketchId::mint("generated:test:sketch#0").unwrap(),
        geometry,
    )
}

/// An ellipse of radii 4 and 2 with its major axis along u.
pub(super) fn ellipse(
    id: &str,
    center: cadmpeg_ir::math::Point2,
) -> crate::design::sketches::SketchEntity {
    sketch_entity(
        id,
        crate::design::sketches::SketchGeometry::Curve(
            cadmpeg_ir::design::ops::sketch::PlanarCurve::Ellipse {
                center: cadmpeg_ir::units::FinitePoint2::new(center).unwrap(),
                major: cadmpeg_ir::units::UnitVector2::new([1.0, 0.0]).unwrap(),
                radii: [
                    cadmpeg_ir::scalar::PositiveLength::new(4.0).unwrap(),
                    cadmpeg_ir::scalar::PositiveLength::new(2.0).unwrap(),
                ],
                range: None,
            },
        ),
    )
}
