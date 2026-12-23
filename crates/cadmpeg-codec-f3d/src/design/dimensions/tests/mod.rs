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
