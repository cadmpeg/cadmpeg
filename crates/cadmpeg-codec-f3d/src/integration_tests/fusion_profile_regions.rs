// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves whose Extrudes select regions through nested
//! profile-region selections. Fusion reported the selected profiles of each.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, picks, rows, wire};
use crate::F3dCodec;

/// The decoded IR of a corpus file as JSON, after checking that the neutral
/// model validates.
fn decoded(bytes: &[u8]) -> serde_json::Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    wire(result.ir())
}

/// The hole count of each region that the Extrude named `name` selects.
fn region_holes(bytes: &[u8], name: &str) -> Vec<usize> {
    let ir = decoded(bytes);
    let extrude = operation(feature(&ir, name), "extrude");
    picks(&extrude["profile"])
        .iter()
        .map(|pick| {
            let target = &pick["target"];
            assert_eq!(target["kind"], "sketch_region", "{name}: {pick}");
            rows(&target["value"]["region"]["holes"]).len()
        })
        .collect()
}

#[test]
fn each_selected_profile_of_a_fusion_extrude_is_one_region() {
    let cases: [(&[u8], &str, &[usize]); 4] = [
        // One region that is one face of the sketch arrangement.
        (
            include_bytes!("../../../../corpus/f3d/region_A.f3d"),
            "Extrude1",
            &[0],
        ),
        // One selected region of two arrangement faces: Fusion selects two profiles.
        (
            include_bytes!("../../../../corpus/f3d/region_B.f3d"),
            "Extrude1",
            &[0, 0],
        ),
        // Two separate regions.
        (
            include_bytes!("../../../../corpus/f3d/region_D.f3d"),
            "Extrude1",
            &[0, 0],
        ),
        // Three of the five profiles of one sketch.
        (
            include_bytes!("../../../../corpus/f3d/strip_cut.f3d"),
            "Extrude2",
            &[0, 0, 0],
        ),
    ];
    for (bytes, name, holes) in cases {
        assert_eq!(region_holes(bytes, name), holes, "{name}");
    }
}

/// The design leaves this pick native; resolve its retained records to check
/// the selected region and its hole.
#[test]
fn a_selected_region_with_a_hole_keeps_its_hole() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(include_bytes!("../../../../corpus/f3d/region_C.f3d")),
            &DecodeOptions::default(),
        )
        .expect("decode the corpus file");
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    crate::test_support::with_decode_context(|ctx| {
        let scopes = &native.design_parameter_scopes;
        let timelines = &native.design_feature_timelines;
        let features = crate::design::features::read(
            scopes,
            &crate::design::features::ordinals(scopes, timelines),
            &native.design_sketch_placements,
            &mut Vec::new(),
        );
        let foot = std::collections::BTreeSet::new();
        let tolerance = result.ir().tolerances.linear.get();
        let mut sketches = crate::design::sketches::read(
            ctx,
            &crate::design::sketches::Sources {
                features: &features,
                placements: &native.design_sketch_placements,
                foot_origin: &foot,
                points: &native.sketch_points,
                curves: &native.sketch_curve_identities,
                texts: &native.sketch_texts,
                surfaces: &native.sketch_surfaces,
                relations: &native.sketch_relations,
                parameters: &native.design_parameters,
                owners: &native.design_parameter_owners,
                companions: &native.design_parameter_companions,
                pairs: &native.design_dimension_locus_pairs,
                null_pairs: &native.design_dimension_null_locus_pairs,
                groups: &native.design_dimension_locus_groups,
                annotation_frames: &native.design_dimension_annotation_frames,
                presentation_frames: &native.design_dimension_presentation_frames,
                recipe_records: &native.design_dimension_recipe_records,
                linear_tolerance: tolerance,
            },
            &mut Vec::new(),
        )
        .unwrap();
        crate::design::sketch_project::close_profiles(
            ctx,
            &mut sketches.planar,
            &sketches.entities,
            tolerance,
        )
        .unwrap();
        let mut extrusions = crate::design::extrusions::read(
            ctx,
            scopes,
            &crate::design::extrusions::Sources {
                timelines,
                groups: &native.design_construction_operand_groups,
                faces: &native.design_face_operands,
                placements: &native.design_sketch_placements,
                owners: &native.design_parameter_owners,
                parameters: &native.design_parameters,
            },
        )
        .unwrap();
        let curve_resolution = crate::design::profile_select::SketchCurveSelectionResolution {
            scopes,
            profile_curves: &native.design_profile_curve_selections,
            groups: &native.design_construction_operand_groups,
            operands: &native.design_entity_selection_operands,
            placements: &native.design_sketch_placements,
            curve_identities: &native.sketch_curve_identities,
            sketches: &sketches.planar,
            sketch_entities: &sketches.entities,
            spatial_sketches: &sketches.spatial,
            spatial_sketch_entities: &sketches.spatial_entities,
        };
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let history = std::collections::HashMap::new();
        crate::design::profile_select::bind_extrude_profile_selections(
            &mut extrusions,
            &crate::design::profile_select::ExtrudeBindInputs {
                groups: &native.design_extrude_selection_groups,
                members: &native.design_extrude_selection_members,
                sketches: &sketches.planar,
                curve_resolution: &curve_resolution,
                resolution: crate::design::profile_select::ExtrudeProfileResolution {
                    entities: &sketches.entities,
                    spatial_sketches: &sketches.spatial,
                    spatial_entities: &sketches.spatial_entities,
                    histories: &native.asm_histories,
                    scope_histories: &history,
                    linear_tolerance: tolerance,
                    angular_tolerance: result.ir().tolerances.angular.get(),
                    profile_work: &work,
                    ctx,
                },
            },
        )
        .unwrap();
        let [extrude] = extrusions.as_slice() else {
            panic!("one extrusion")
        };
        assert_eq!(
            feature(&wire(result.ir()), "Extrude1")["id"],
            extrude.feature.as_str()
        );
        let crate::design::profiles::ProfileRef::Planar(
            crate::design::profiles::PlanarProfileRef::SketchRegions { regions, .. },
        ) = &extrude.profile
        else {
            panic!("a sketch region: {:?}", extrude.profile);
        };
        let [crate::design::profiles::SketchProfileRegion::Trimmed {
            hole_boundaries, ..
        }] = regions.as_slice()
        else {
            panic!("one trimmed region: {regions:?}");
        };
        assert_eq!(hole_boundaries.len(), 1);
    });
}
