// SPDX-License-Identifier: Apache-2.0
//! Integration contracts over synthesized STEP Part 21 exchanges.

mod additive_manufacturing;
mod anchors;
mod ap242_editions;
mod assembly_bodies;
mod body_names;
mod closed_faces;
mod configuration_control;
mod context_uncertainties;
mod control_counts;
mod csg_solids;
mod current_product;
mod declared_measures;
mod design_recipes;
mod general_tolerance;
mod harness;
mod header_attributes;
mod item_names;
mod kinematics;
mod laminate;
mod length_units;
mod locally_refined;
mod manufacturing_links;
mod partial_geometry;
mod plant_units;
mod pmi_scope;
mod presentation_units;
mod saved_views;
mod schema_module_edition;
mod spindle_sheets;
mod tessellated_parts;
mod tolerance_zones;
mod user_attributes;

use cadmpeg_test_support::{wire, EditableDecodeResult};

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::examples::unit_cube;

use crate::export::write_step;
use crate::test_support::exchange::decode_source;
use crate::{StepCodec, StepSchema, StepWriteOptions};

mod measured_geometry;
mod nist_pmi_conformance;
mod semantic_text;
mod validation_properties;

fn assert_valid(result: &EditableDecodeResult) {
    crate::test_support::assert_valid(result.ir());
    assert!(result
        .ir()
        .source
        .as_ref()
        .unwrap()
        .attributes
        .keys()
        .any(|key| { key.as_str().starts_with("application_protocol_definition.") }));
}

#[test]
fn writer_pipeline_round_trips_the_full_cube_across_schemas_and_refuses_lossy_strict_output() {
    let ir = unit_cube().expect("unit cube fixture is admitted");
    for schema in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
        StepSchema::Ap242Edition1,
        StepSchema::Ap242Edition2,
        StepSchema::Ap242Edition3,
    ] {
        let options = StepWriteOptions::default();
        let mut bytes = Vec::new();
        write_step(&ir, &mut bytes, schema, &options).expect("STEP cube write");
        let mut repeated = Vec::new();
        write_step(&ir, &mut repeated, schema, &options).expect("repeat STEP cube write");
        assert_eq!(
            bytes, repeated,
            "STEP output must be deterministic for {schema:?}"
        );
        assert_eq!(
            cadmpeg_test_support::detection::confidence(&StepCodec::default(), &bytes),
            Confidence::High
        );
        let result = EditableDecodeResult::from(decode_source(bytes));
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert_eq!(result.ir().geometry.faces.len(), 6);
        assert_valid(&result);

        let mut edited = result.ir().clone();
        edited
            .geometry
            .points
            .first_mut()
            .expect("unit cube has a point")
            .position()
            .get()
            .x += 1.0;
        let expected_geometry = edited.geometry.clone();
        let codec = StepCodec {
            options: options.clone(),
        };
        let plan = codec
            .plan(EncodeInput::new(&edited, Some(result.source_fidelity())))
            .expect("edited STEP document plan");
        assert!(matches!(
            plan.report().write_path(),
            cadmpeg_ir::report::export::WritePath::Synthesized { .. }
        ));
        assert_eq!(
            &wire::field::<cadmpeg_ir::report::export::FidelityResolution>(
                plan.report().write_path(),
                "fidelity"
            ),
            &cadmpeg_ir::report::export::FidelityResolution::NotConsumed {}
        );
        let mut edited_bytes = Vec::new();
        let export = plan
            .write_to(&mut edited_bytes)
            .expect("edited STEP document write");
        assert!(matches!(
            export.write_path(),
            cadmpeg_ir::report::export::WritePath::Synthesized { .. }
        ));
        let edited_result = EditableDecodeResult::from(
            codec
                .decode(&mut Cursor::new(edited_bytes), &DecodeOptions::default())
                .expect("edited STEP document decode"),
        );
        assert_valid(&edited_result);
        assert_eq!(
            edited_result.ir().geometry.bodies.len(),
            expected_geometry.bodies.len()
        );
        assert_eq!(
            edited_result.ir().geometry.faces.len(),
            expected_geometry.faces.len()
        );
        let expected_points = expected_geometry
            .points
            .iter()
            .map(|point| point.position().get())
            .collect::<Vec<_>>();
        let actual_points = edited_result
            .ir()
            .geometry
            .points
            .iter()
            .map(|point| point.position().get())
            .collect::<Vec<_>>();
        assert_eq!(actual_points.len(), expected_points.len());
        let mut matched = vec![false; actual_points.len()];
        for expected in expected_points {
            let actual = actual_points
                .iter()
                .enumerate()
                .find(|(index, actual)| {
                    !matched[*index] && actual.distance_squared(expected) <= 1.0e-18
                })
                .map(|(index, actual)| {
                    matched[index] = true;
                    *actual
                });
            assert!(
                actual.is_some(),
                "edited point was not preserved: {expected:?}"
            );
        }
    }
}

mod dimension_limits;
mod dimension_presentation_check;
mod tolerance_order;

mod near_coincident_edges;
mod reflected_and_visibility;
mod scaled_bodies;
mod scaled_occurrences;

mod tolerant_edges;

mod projection_offsets;

mod revolved_spheres;
