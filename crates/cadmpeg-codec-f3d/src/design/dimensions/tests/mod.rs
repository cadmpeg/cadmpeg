// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

mod angular_sector;
mod ellipse_relations;
mod frame_fixtures;
mod linear;
mod offset;
mod offset_group_frame;
mod owner_scoped;
mod recipe;
mod relations;
mod sketch_relation_bounds;
mod tangent;

use crate::design::test_support::millimetre_parameter;

const EPS_DIMENSION_PROJECTION_LINEAR: f64 = 1.0e-6;

fn driving<'a>(
    parameter: &'a cadmpeg_f3d_native::records::parameters::DesignParameter,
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
        &[],
        spatial_sketches,
        spatial_entities,
        EPS_DIMENSION_PROJECTION_LINEAR,
    )
    .constraints
}

fn presentation_frame(
    id: String,
    operands: impl IntoIterator<Item = u32>,
) -> cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame {
    let class = |tag: &str| {
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from(tag.to_owned()).unwrap()
    };
    cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame {
        id,
        byte_offset: 0,
        class_tag: class("289"),
        record_index: 0,
        frame_length: 0,
        operands: operands
            .into_iter()
            .map(|record_index| {
                cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(record_index).unwrap(),
                    geometry_reference_offset: 0,
                    role: 0,
                    role_offset: 0,
                }
            })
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

mod numerical_ranges;

mod container_companions;
mod frames_outside_payloads;
mod spatial_typed_frames;
mod typed_frames;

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

pub(super) fn ellipse(
    id: &str,
    center: cadmpeg_ir::math::Point2,
) -> crate::design::sketches::SketchEntity {
    sketch_entity(
        id,
        crate::design::sketches::SketchGeometry::Curve(
            cadmpeg_ir::design::ops::sketch::PlanarCurve::Ellipse {
                center: cadmpeg_ir::scalar::FinitePoint2::new(center).unwrap(),
                major: cadmpeg_ir::scalar::UnitVector2::new([1.0, 0.0]).unwrap(),
                radii: [
                    cadmpeg_ir::scalar::PositiveLength::new(4.0).unwrap(),
                    cadmpeg_ir::scalar::PositiveLength::new(2.0).unwrap(),
                ],
                range: None,
            },
        ),
    )
}
