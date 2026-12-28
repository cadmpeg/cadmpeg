// SPDX-License-Identifier: Apache-2.0
//! End-to-end contracts over synthesized IGES card streams.

use crate::test_support::decode;
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::EditableDecodeResult;

use super::{IgesCodec, IgesVersion};
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

use crate::loss::IgesLossCode;
use crate::test_support::detect_and_decode;
use crate::test_support::test_curves_and_surfaces::{
    circular_arc_file, conic_arc_file, copious_data_file, direction_file,
    function_offset_line_file, line_file, linear_offset_line_file,
    mixed_analytic_composite_curve_file, nurbs_curve_file, parametric_spline_curve_file,
    parametric_spline_surface_file, point_file, rational_nurbs_curve_file,
    uniform_offset_circle_file,
};
use crate::test_support::test_drawing_and_trimming::test_surface_domains::nested_transformed_point_file;
use crate::test_support::test_drawing_and_trimming::{
    associativity_definition_file, bounded_associativity_forms_file,
    connected_network_subfigure_file, dimension_forms_file, explicit_cylinder_seam_file,
    explicit_multi_pcurve_loop_file, flow_associativity_forms_file,
    legacy_dimension_and_label_forms_file, multi_pcurve_boundary_file, nested_subfigure_file,
    network_subfigure_file, recalculable_dimension_associativity_file,
    symbol_and_sectioned_area_file, text_display_template_forms_file, text_font_definition_file,
    trimmed_plane_with_inner_loop_file, units_data_file, view_list_associativity_file,
};
use crate::test_support::test_owned::{
    explicit_void_solid_file, owned_test_file_with_global, OwnedTestEntity,
};
use crate::test_support::test_solids_and_structure::test_annotation_variants::leader_forms_file;
use crate::test_support::test_solids_and_structure::{
    attribute_definition_forms_file, attribute_instance_forms_file,
    colored_explicit_vertex_loop_file, dimension_property_forms_file,
    drawing_metadata_property_forms_file, drawing_with_properties_file,
    explicit_non_manifold_open_shell_file, explicit_open_shell_file,
    explicit_tetrahedron_solid_file, explicit_tetrahedron_solid_with_boolean_file,
    explicit_vertex_loop_file, external_reference_forms_file, grid_property_file, group_forms_file,
    parametrically_bounded_plane_file, patterned_instance_file, primitive_solids_file,
    procedural_and_boolean_solids_file, product_property_file, scalar_property_forms_file,
    segmented_view_visibility_file, solid_assembly_file, solid_instance_file, text_annotation_file,
    variable_schema_property_forms_file, view_forms_file, view_visibility_forms_file,
};
use crate::test_support::test_surface_fixtures::{
    bounded_plane_with_significance_gap_file, nurbs_surface_file, offset_plane_file,
    placed_surface_of_revolution_file, ruled_surface_file, surface_of_revolution_file,
    tabulated_cylinder_file,
};

mod conic_pcurves;
mod global_attributes;
mod measured_geometry;
mod placed_surfaces;
mod shell_groups;
mod subset_carriers;
mod truncated_fixed_ascii;
mod unbounded_lines;
mod write_assemblies;
mod write_targets;

fn assert_valid(result: &EditableDecodeResult) {
    let validation =
        cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
    assert!(result.ir().native.namespace_any("iges").is_some());
}

#[derive(Clone, Copy, Debug)]
enum ExpectedArena {
    ModelBodies,
    ModelCoedges,
    ModelCurves,
    ModelLoops,
    ModelPoints,
    ModelPcurves,
    ModelProceduralCurves,
    ModelProceduralSurfaces,
    ModelRegions,
    ModelShells,
    ModelSurfaces,
    Native(&'static str),
}

fn arena_count(result: &EditableDecodeResult, arena: ExpectedArena) -> usize {
    match arena {
        ExpectedArena::ModelBodies => result.ir().geometry.bodies.len(),
        ExpectedArena::ModelCoedges => result.ir().geometry.coedges.len(),
        ExpectedArena::ModelCurves => result.ir().geometry.curves.len(),
        ExpectedArena::ModelLoops => result.ir().geometry.loops.len(),
        ExpectedArena::ModelPoints => result.ir().geometry.points.len(),
        ExpectedArena::ModelPcurves => result.ir().geometry.pcurves.len(),
        ExpectedArena::ModelProceduralCurves => result.ir().geometry.procedural_curves.len(),
        ExpectedArena::ModelProceduralSurfaces => result.ir().geometry.procedural_surfaces.len(),
        ExpectedArena::ModelRegions => result.ir().geometry.regions.len(),
        ExpectedArena::ModelShells => result.ir().geometry.shells.len(),
        ExpectedArena::ModelSurfaces => result.ir().geometry.surfaces.len(),
        ExpectedArena::Native(name) => result
            .ir()
            .native
            .namespace_any("iges")
            .and_then(|namespace| namespace.arenas().get(name))
            .map_or(0, Vec::len),
    }
}

fn arena_ids(result: &EditableDecodeResult, arena: ExpectedArena) -> Vec<&str> {
    match arena {
        ExpectedArena::ModelBodies => result
            .ir()
            .geometry
            .bodies
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::ModelCoedges => result
            .ir()
            .geometry
            .coedges
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::ModelCurves => result
            .ir()
            .geometry
            .curves
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::ModelLoops => result
            .ir()
            .geometry
            .loops
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::ModelPoints => result
            .ir()
            .geometry
            .points
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::ModelPcurves => result
            .ir()
            .geometry
            .pcurves
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::ModelProceduralCurves => result
            .ir()
            .geometry
            .procedural_curves
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::ModelProceduralSurfaces => result
            .ir()
            .geometry
            .procedural_surfaces
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::ModelRegions => result
            .ir()
            .geometry
            .regions
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::ModelShells => result
            .ir()
            .geometry
            .shells
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::ModelSurfaces => result
            .ir()
            .geometry
            .surfaces
            .iter()
            .map(|item| item.id.as_str())
            .collect(),
        ExpectedArena::Native(name) => result
            .ir()
            .native
            .namespace_any("iges")
            .and_then(|namespace| namespace.arenas().get(name))
            .into_iter()
            .flatten()
            .map(cadmpeg_ir::NativeRecord::id)
            .collect(),
    }
}

fn identity_mentions_sequence(identity: &str, sequence: u32) -> bool {
    identity.match_indices('D').any(|(index, _)| {
        matches!(
            identity.as_bytes().get(index.wrapping_sub(1)),
            Some(b'#' | b':')
        ) && identity[index + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse::<u32>()
            .ok()
            == Some(sequence)
    })
}

fn expected_counts(name: &str) -> (usize, usize, usize) {
    match name {
        "line"
        | "circular_arc"
        | "nurbs_curve"
        | "rational_nurbs_curve"
        | "parametric_spline_curve"
        | "mixed_analytic_composite_curve"
        | "uniform_offset_circle"
        | "linear_offset_line"
        | "function_offset_line"
        | "copious_polyline"
        | "segmented_view_visibility"
        | "drawing_with_properties"
        | "nested_transformed_point"
        | "point"
        | "direction"
        | "units_data"
        | "grid_property"
        | "associativity_definition"
        | "view_list_associativity"
        | "recalculable_dimension_associativity"
        | "solid_assembly"
        | "solid_instance"
        | "patterned_instance"
        | "network_subfigure"
        | "connected_network_subfigure"
        | "nurbs_surface"
        | "parametric_spline_surface"
        | "ruled_surface"
        | "tabulated_cylinder"
        | "surface_of_revolution"
        | "placed_surface_of_revolution"
        | "offset_plane"
        | "explicit_vertex_loop" => (1, 1, 1),
        "view_forms" | "attribute_definition_forms" => (3, 3, 3),
        "view_visibility_forms"
        | "attribute_instance_forms"
        | "product_property"
        | "drawing_metadata_property"
        | "group_forms"
        | "nested_subfigure"
        | "text_display_template_forms"
        | "text_font_definition" => (2, 2, 2),
        "text_annotation" => (1, 2, 1),
        "leader_forms" => (12, 12, 12),
        "dimension_forms" => (3, 11, 3),
        "legacy_dimension_and_label_forms" => (1, 8, 1),
        "symbol_and_sectioned_area" => (1, 4, 1),
        "scalar_property_forms" => (15, 15, 15),
        "dimension_property_forms" | "flow_associativity" => (4, 4, 4),
        "bounded_associativity_forms" => (6, 6, 6),
        "external_reference_forms" => (5, 5, 5),
        "primitive_solids" => (1, 8, 1),
        "procedural_and_boolean_solids" => (1, 3, 1),
        "parametrically_bounded_plane"
        | "trimmed_plane_with_inner_loop"
        | "explicit_tetrahedron_solid"
        | "explicit_open_shell"
        | "explicit_non_manifold_open_shell"
        | "explicit_void_solid"
        | "explicit_cylinder_seam" => (1, 1, 1),
        "explicit_multi_pcurve_loop" => (1, 2, 2),
        "multi_pcurve_boundary" => (1, 1, 0),
        _ => panic!("fixture {name} has no exact arena expectation"),
    }
}

fn decode_matrix(
    fixtures: Vec<(&'static str, Vec<u8>, i64, ExpectedArena)>,
) -> Vec<EditableDecodeResult> {
    crate::test_support::with_service_context(&[], |decode_ctx| {
        let matrix_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/iges-envelope-a.toml");
        let source = std::fs::read_to_string(matrix_path).unwrap();
        let matrix = toml::from_str::<toml::Value>(&source).unwrap();
        fixtures
            .into_iter()
            .map(|(name, bytes, subject_type, expected_arena)| {
                assert_matrix_destination(&matrix, subject_type, expected_arena);
                let (expected_subjects, expected_total, expected_associated) =
                    expected_counts(name);
                let scan = crate::card::scan(&bytes).expect("integration fixture cards");
                let (global, _global_losses) =
                    crate::test_support::parse_global(&scan).expect("integration global");
                let (directory, _quarantined) =
                    crate::directory::parse(&scan, global.global_table(), decode_ctx)
                        .expect("integration directory");
                let subject_count = directory
                    .iter()
                    .filter(|entry| entry.entity_type == subject_type)
                    .count();
                let subject_sequences = directory
                    .iter()
                    .filter(|entry| entry.entity_type == subject_type)
                    .map(|entry| entry.sequence)
                    .collect::<Vec<_>>();
                let result = EditableDecodeResult::from(detect_and_decode(bytes));
                let subject_output_count = arena_ids(&result, expected_arena)
                    .into_iter()
                    .filter(|identity| {
                        subject_sequences
                            .iter()
                            .any(|sequence| identity_mentions_sequence(identity, *sequence))
                    })
                    .count();
                assert_eq!(
                    subject_count, expected_subjects,
                    "fixture {name} subject entity count"
                );
                assert_eq!(
                    arena_count(&result, expected_arena),
                    expected_total,
                    "fixture {name} exact arena count for {expected_arena:?}"
                );
                assert_eq!(
                    subject_output_count, expected_associated,
                    "fixture {name} outputs associated with entity type {subject_type}"
                );
                assert_valid(&result);
                result
            })
            .collect()
    })
}

fn matrix_destination(arena: ExpectedArena) -> &'static str {
    match arena {
        ExpectedArena::ModelBodies => "geometry.bodies",
        ExpectedArena::ModelCoedges => "geometry.coedges",
        ExpectedArena::ModelCurves => "geometry.curves",
        ExpectedArena::ModelLoops => "geometry.loops",
        ExpectedArena::ModelPoints => "geometry.points",
        ExpectedArena::ModelPcurves => "geometry.pcurves",
        ExpectedArena::ModelProceduralCurves => "geometry.procedural_curves",
        ExpectedArena::ModelProceduralSurfaces => "geometry.procedural_surfaces",
        ExpectedArena::ModelRegions => "geometry.regions",
        ExpectedArena::ModelShells => "geometry.shells",
        ExpectedArena::ModelSurfaces => "geometry.surfaces",
        ExpectedArena::Native("directions") => "native.iges.entities",
        ExpectedArena::Native("units_data" | "properties") => "native.iges.properties",
        ExpectedArena::Native("primitive_solids" | "procedural_solids") => "native.iges.solids",
        ExpectedArena::Native("solid_assemblies" | "subfigure_definitions") => {
            "native.iges.product"
        }
        ExpectedArena::Native("solid_instances" | "network_definitions" | "network_instances") => {
            "native.iges.product"
        }
        ExpectedArena::Native("rectangular_arrays" | "external_references") => {
            "native.iges.product"
        }
        ExpectedArena::Native("groups" | "associativities") => "native.iges.associativities",
        ExpectedArena::Native("views") => "native.iges.views",
        ExpectedArena::Native("view_visibility" | "segmented_visibility") => {
            "native.iges.associativities"
        }
        ExpectedArena::Native("drawings") => "native.iges.drawings",
        ExpectedArena::Native("annotations") => "native.iges.annotations",
        ExpectedArena::Native("text_templates" | "text_fonts") => "native.iges.presentation",
        ExpectedArena::Native("attribute_table_definitions" | "attribute_table_instances") => {
            "native.iges.properties"
        }
        ExpectedArena::Native("product_properties") => "native.iges.properties",
        ExpectedArena::Native(name) => panic!("matrix destination is not defined for {name}"),
    }
}

fn assert_matrix_destination(matrix: &toml::Value, subject_type: i64, arena: ExpectedArena) {
    let entity = matrix["entity"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entity| entity["type"].as_integer() == Some(subject_type))
        .unwrap_or_else(|| panic!("entity type {subject_type} is absent from the envelope matrix"));
    let destination = entity["destination"].as_str().unwrap();
    let expected = matrix_destination(arena);
    assert!(
        destination.split(',').any(|item| item == expected),
        "entity type {subject_type} destination {destination:?} does not include {expected:?}"
    );
}

#[test]
fn envelope_pipeline_aligns_cards_global_units_directories_transforms_and_inspection() {
    let bytes = nested_transformed_point_file();
    let summary = crate::test_support::inspect_default(&bytes);
    assert_eq!(summary.format(), "iges");
    assert_eq!(summary.container_kind, "fixed-ascii");
    assert!(summary.notes.iter().any(|note| note.contains("5.3")));
    decode_matrix(vec![
        (
            "nested_transformed_point",
            bytes,
            116,
            ExpectedArena::ModelPoints,
        ),
        ("point", point_file(), 116, ExpectedArena::ModelPoints),
        (
            "direction",
            direction_file(),
            123,
            ExpectedArena::Native("directions"),
        ),
        (
            "units_data",
            units_data_file(),
            316,
            ExpectedArena::Native("units_data"),
        ),
    ]);
}

#[test]
fn v4_outside_envelope_records_remain_native_without_neutral_projection() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let result = EditableDecodeResult::from(detect_and_decode(owned_test_file_with_global(
        &[
            OwnedTestEntity::new(110, 1, "LATER-LN", "00000000", "110,0,0,0,1,1,0;"),
            OwnedTestEntity::new(116, 0, "V4-POINT", "00000000", "116,1,2,3,0;"),
        ],
        global_v4,
    )));

    assert!(result.ir().geometry.curves.is_empty());
    assert_eq!(result.ir().geometry.points.len(), 1);
    let native = result.ir().native.namespace_any("iges").unwrap();
    assert_eq!(native.arenas()["entities"].len(), 2);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == IgesLossCode::EntityOutsideEnvelope.kind()
            && loss.message
                == "IGES entity type 110 form 1 is outside the Fixed ASCII mechanical/document envelope"
    }));
}

#[test]
fn curve_pipeline_composes_analytic_conic_spline_composite_copious_and_offset_entities() {
    decode_matrix(vec![
        ("line", line_file(0), 110, ExpectedArena::ModelCurves),
        (
            "circular_arc",
            circular_arc_file(),
            100,
            ExpectedArena::ModelCurves,
        ),
        (
            "nurbs_curve",
            nurbs_curve_file(),
            126,
            ExpectedArena::ModelCurves,
        ),
        (
            "rational_nurbs_curve",
            rational_nurbs_curve_file(),
            126,
            ExpectedArena::ModelCurves,
        ),
        (
            "parametric_spline_curve",
            parametric_spline_curve_file(),
            112,
            ExpectedArena::ModelCurves,
        ),
        (
            "mixed_analytic_composite_curve",
            mixed_analytic_composite_curve_file(),
            102,
            ExpectedArena::ModelProceduralCurves,
        ),
        (
            "uniform_offset_circle",
            uniform_offset_circle_file(),
            130,
            ExpectedArena::ModelProceduralCurves,
        ),
        (
            "linear_offset_line",
            linear_offset_line_file(1),
            130,
            ExpectedArena::ModelProceduralCurves,
        ),
        (
            "function_offset_line",
            function_offset_line_file(),
            130,
            ExpectedArena::ModelProceduralCurves,
        ),
        (
            "copious_polyline",
            copious_data_file(11, b"106,1,2,0,0,0,1,0;", "00000000"),
            106,
            ExpectedArena::ModelCurves,
        ),
    ]);
}

#[test]
fn surface_pipeline_composes_nurbs_power_patches_sweeps_revolution_offsets_and_trims() {
    decode_matrix(vec![
        (
            "nurbs_surface",
            nurbs_surface_file(),
            128,
            ExpectedArena::ModelSurfaces,
        ),
        (
            "parametric_spline_surface",
            parametric_spline_surface_file(),
            114,
            ExpectedArena::ModelSurfaces,
        ),
        (
            "ruled_surface",
            ruled_surface_file(),
            118,
            ExpectedArena::ModelProceduralSurfaces,
        ),
        (
            "tabulated_cylinder",
            tabulated_cylinder_file(),
            122,
            ExpectedArena::ModelProceduralSurfaces,
        ),
        (
            "surface_of_revolution",
            surface_of_revolution_file(),
            120,
            ExpectedArena::ModelProceduralSurfaces,
        ),
        (
            "placed_surface_of_revolution",
            placed_surface_of_revolution_file(),
            120,
            ExpectedArena::ModelProceduralSurfaces,
        ),
        (
            "offset_plane",
            offset_plane_file(1.0, 2.0),
            140,
            ExpectedArena::ModelProceduralSurfaces,
        ),
        (
            "parametrically_bounded_plane",
            parametrically_bounded_plane_file(),
            143,
            ExpectedArena::ModelRegions,
        ),
        (
            "trimmed_plane_with_inner_loop",
            trimmed_plane_with_inner_loop_file(),
            144,
            ExpectedArena::ModelRegions,
        ),
    ]);
}

#[test]
fn boundary_vertex_sewing_native_arena_preserves_source_coordinates() {
    let result =
        EditableDecodeResult::from(detect_and_decode(bounded_plane_with_significance_gap_file()));
    let records = &result
        .ir()
        .native
        .namespace_any("iges")
        .expect("IGES native namespace")
        .arenas()["boundary_vertex_sewing"];

    assert!(records.iter().any(|record| {
        record.fields().unwrap()["sewn"] == true
            && record.fields().unwrap()["source_endpoints"]
                .as_array()
                .is_some_and(|endpoints| endpoints.len() > 1)
    }));
    let sewn = records
        .iter()
        .find(|record| record.fields().unwrap()["sewn"] == true)
        .expect("a boundary coordinate gap is recorded as sewn");
    let fields = sewn.fields().unwrap();
    assert_eq!(fields["source_entity"], "iges:entity:directory#13");
    assert_eq!(fields["tolerance"], 0.01);
    let endpoints = fields["source_endpoints"].as_array().unwrap();
    assert_eq!(endpoints.len(), 2);
    assert!(endpoints
        .iter()
        .any(|endpoint| endpoint["position"] == fields["representative"]));
}

#[test]
fn topology_pipeline_composes_manifold_nonmanifold_void_seam_and_boundary_graphs() {
    let (void_solid, _, _, _) = explicit_void_solid_file();
    decode_matrix(vec![
        (
            "explicit_tetrahedron_solid",
            explicit_tetrahedron_solid_file(),
            186,
            ExpectedArena::ModelBodies,
        ),
        (
            "explicit_open_shell",
            explicit_open_shell_file(),
            514,
            ExpectedArena::ModelShells,
        ),
        (
            "explicit_non_manifold_open_shell",
            explicit_non_manifold_open_shell_file(),
            514,
            ExpectedArena::ModelShells,
        ),
        (
            "explicit_vertex_loop",
            explicit_vertex_loop_file(),
            508,
            ExpectedArena::ModelLoops,
        ),
        (
            "explicit_void_solid",
            void_solid,
            186,
            ExpectedArena::ModelBodies,
        ),
        (
            "explicit_multi_pcurve_loop",
            explicit_multi_pcurve_loop_file(),
            508,
            ExpectedArena::ModelPcurves,
        ),
        (
            "explicit_cylinder_seam",
            explicit_cylinder_seam_file(),
            514,
            ExpectedArena::ModelShells,
        ),
        (
            "multi_pcurve_boundary",
            multi_pcurve_boundary_file(),
            141,
            ExpectedArena::ModelCoedges,
        ),
    ]);
}

#[test]
fn structure_pipeline_composes_csg_products_instances_patterns_groups_and_external_links() {
    decode_matrix(vec![
        (
            "primitive_solids",
            primitive_solids_file(),
            160,
            ExpectedArena::Native("primitive_solids"),
        ),
        (
            "procedural_and_boolean_solids",
            procedural_and_boolean_solids_file(),
            164,
            ExpectedArena::Native("procedural_solids"),
        ),
        (
            "solid_assembly",
            solid_assembly_file(),
            184,
            ExpectedArena::Native("solid_assemblies"),
        ),
        (
            "solid_instance",
            solid_instance_file(),
            430,
            ExpectedArena::Native("solid_instances"),
        ),
        (
            "patterned_instance",
            patterned_instance_file(),
            412,
            ExpectedArena::Native("rectangular_arrays"),
        ),
        (
            "external_reference_forms",
            external_reference_forms_file(),
            416,
            ExpectedArena::Native("external_references"),
        ),
        (
            "group_forms",
            group_forms_file(),
            402,
            ExpectedArena::Native("groups"),
        ),
        (
            "nested_subfigure",
            nested_subfigure_file(),
            308,
            ExpectedArena::Native("subfigure_definitions"),
        ),
        (
            "network_subfigure",
            network_subfigure_file(),
            320,
            ExpectedArena::Native("network_definitions"),
        ),
        (
            "connected_network_subfigure",
            connected_network_subfigure_file(),
            420,
            ExpectedArena::Native("network_instances"),
        ),
    ]);
}

#[test]
fn drawing_pipeline_composes_views_visibility_notes_leaders_dimensions_symbols_and_fonts() {
    decode_matrix(vec![
        (
            "view_forms",
            view_forms_file(),
            410,
            ExpectedArena::Native("views"),
        ),
        (
            "view_visibility_forms",
            view_visibility_forms_file(),
            402,
            ExpectedArena::Native("view_visibility"),
        ),
        (
            "segmented_view_visibility",
            segmented_view_visibility_file(),
            402,
            ExpectedArena::Native("segmented_visibility"),
        ),
        (
            "drawing_with_properties",
            drawing_with_properties_file(),
            404,
            ExpectedArena::Native("drawings"),
        ),
        (
            "text_annotation",
            text_annotation_file(),
            212,
            ExpectedArena::Native("annotations"),
        ),
        (
            "leader_forms",
            leader_forms_file(),
            214,
            ExpectedArena::Native("annotations"),
        ),
        (
            "dimension_forms",
            dimension_forms_file(),
            216,
            ExpectedArena::Native("annotations"),
        ),
        (
            "legacy_dimension_and_label_forms",
            legacy_dimension_and_label_forms_file(),
            202,
            ExpectedArena::Native("annotations"),
        ),
        (
            "symbol_and_sectioned_area",
            symbol_and_sectioned_area_file(),
            230,
            ExpectedArena::Native("annotations"),
        ),
        (
            "text_display_template_forms",
            text_display_template_forms_file(),
            312,
            ExpectedArena::Native("text_templates"),
        ),
        (
            "text_font_definition",
            text_font_definition_file(),
            310,
            ExpectedArena::Native("text_fonts"),
        ),
    ]);
}

#[test]
fn metadata_pipeline_composes_properties_attributes_associativity_and_native_ownership() {
    decode_matrix(vec![
        (
            "attribute_definition_forms",
            attribute_definition_forms_file(),
            322,
            ExpectedArena::Native("attribute_table_definitions"),
        ),
        (
            "attribute_instance_forms",
            attribute_instance_forms_file(),
            422,
            ExpectedArena::Native("attribute_table_instances"),
        ),
        (
            "product_property",
            product_property_file(),
            406,
            ExpectedArena::Native("product_properties"),
        ),
        (
            "scalar_property_forms",
            scalar_property_forms_file(),
            406,
            ExpectedArena::Native("properties"),
        ),
        (
            "grid_property",
            grid_property_file(),
            406,
            ExpectedArena::Native("properties"),
        ),
        (
            "dimension_property_forms",
            dimension_property_forms_file(),
            406,
            ExpectedArena::Native("properties"),
        ),
        (
            "drawing_metadata_property",
            drawing_metadata_property_forms_file(),
            406,
            ExpectedArena::Native("properties"),
        ),
        (
            "associativity_definition",
            associativity_definition_file(),
            302,
            ExpectedArena::Native("associativities"),
        ),
        (
            "bounded_associativity_forms",
            bounded_associativity_forms_file(),
            402,
            ExpectedArena::Native("associativities"),
        ),
        (
            "view_list_associativity",
            view_list_associativity_file(true),
            402,
            ExpectedArena::Native("associativities"),
        ),
        (
            "flow_associativity",
            flow_associativity_forms_file(),
            402,
            ExpectedArena::Native("associativities"),
        ),
        (
            "recalculable_dimension_associativity",
            recalculable_dimension_associativity_file(),
            402,
            ExpectedArena::Native("associativities"),
        ),
    ]);
}

#[test]
fn repeated_decode_is_canonical() {
    let bytes = explicit_tetrahedron_solid_with_boolean_file();
    let first = EditableDecodeResult::from(
        IgesCodec
            .decode(
                &mut Cursor::new(bytes.as_slice()),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );
    let second = EditableDecodeResult::from(
        IgesCodec
            .decode(
                &mut Cursor::new(bytes.as_slice()),
                &DecodeOptions::default(),
            )
            .unwrap(),
    );

    assert_eq!(
        first.ir().to_canonical_json().unwrap(),
        second.ir().to_canonical_json().unwrap()
    );
    assert_eq!(
        json::to_vec(first.report()).unwrap(),
        json::to_vec(second.report()).unwrap()
    );
    assert_eq!(first.source_fidelity(), second.source_fidelity());
}

#[test]
fn cumulative_l8_domain_fixtures_validate_without_loss() {
    let (void_solid, _, _, _) = explicit_void_solid_file();
    let fixtures = [
        ("point", point_file()),
        (
            "conic",
            conic_arc_file(0, b"104,0.25,0,1,0,0,-1,0,2,0,0,1;"),
        ),
        ("nurbs-curve", rational_nurbs_curve_file()),
        ("spline-surface", parametric_spline_surface_file()),
        ("revolution", surface_of_revolution_file()),
        ("trimmed-sheet", trimmed_plane_with_inner_loop_file()),
        (
            "manifold-solid",
            explicit_tetrahedron_solid_with_boolean_file(),
        ),
        ("void-solid", void_solid),
        (
            "non-manifold-shell",
            explicit_non_manifold_open_shell_file(),
        ),
        ("appearance", colored_explicit_vertex_loop_file()),
        ("csg", primitive_solids_file()),
        ("solid-assembly", solid_assembly_file()),
        ("subfigures", nested_subfigure_file()),
        ("network", connected_network_subfigure_file()),
        ("external-references", external_reference_forms_file()),
        ("attribute-definitions", attribute_definition_forms_file()),
        ("attribute-instances", attribute_instance_forms_file()),
        ("properties", variable_schema_property_forms_file()),
        ("views", view_visibility_forms_file()),
        ("drawing", drawing_with_properties_file()),
        ("text", text_annotation_file()),
        ("symbols", symbol_and_sectioned_area_file()),
        ("associativity", bounded_associativity_forms_file()),
        ("text-font", text_font_definition_file()),
        ("units-data", units_data_file()),
    ];

    for (name, bytes) in fixtures {
        let result = EditableDecodeResult::from(
            IgesCodec
                .decode(
                    &mut Cursor::new(bytes.as_slice()),
                    &DecodeOptions::default(),
                )
                .unwrap_or_else(|error| panic!("{name}: {error}")),
        );
        let loss_codes = result
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .filter(|code| *code != IgesLossCode::NoteWidthNotStated.kind())
            .collect::<Vec<_>>();
        if name == "spline-surface" {
            assert_eq!(
                loss_codes,
                vec![IgesLossCode::SplineHeaderNotTransferred.kind()],
                "{name}: {:#?}",
                result.report().losses
            );
        } else if name == "drawing" {
            assert_eq!(
                loss_codes,
                vec![IgesLossCode::DrawingAnnotationsNotProjected.kind()],
                "{name}: {:#?}",
                result.report().losses
            );
        } else if name == "text" {
            assert_eq!(
                loss_codes,
                vec![
                    IgesLossCode::NoteMirrorNotStated.kind(),
                    IgesLossCode::NoteVerticalTextNotStated.kind(),
                ],
                "{name}: {:#?}",
                result.report().losses
            );
        } else if matches!(name, "manifold-solid" | "csg" | "solid-assembly") {
            assert!(
                loss_codes.iter().all(|code| {
                    *code == IgesLossCode::CsgSolidUnsynthesized.kind()
                        || *code == IgesLossCode::EntityRetainedUnprojected.kind()
                }),
                "{name}: {:#?}",
                result.report().losses
            );
        } else if matches!(name, "subfigures" | "network") {
            assert!(
                loss_codes
                    .iter()
                    .all(|code| *code == IgesLossCode::EntityRetainedUnprojected.kind()),
                "{name}: {:#?}",
                result.report().losses
            );
        } else if name == "associativity" {
            assert!(
                loss_codes.iter().all(|code| {
                    *code == IgesLossCode::ViewScaleUnitAssumed.kind()
                        || *code == IgesLossCode::EntityRetainedUnprojected.kind()
                }),
                "{name}: {:#?}",
                result.report().losses
            );
        } else {
            assert!(
                loss_codes
                    .iter()
                    .all(|code| *code == IgesLossCode::ViewScaleUnitAssumed.kind()),
                "{name}: {:#?}",
                result.report().losses
            );
        }
        let validation = cadmpeg_check::validate::validate_neutral_with_source_fidelity(
            result.ir(),
            result.source_fidelity(),
        )
        .expect("validate the neutral model");
        assert!(validation.is_ok(), "{name}: {:#?}", validation.findings);
    }
}

const WRITER_REPLAY_CRASH: &[u8] = include_bytes!("test_support/fuzz_iges_writer_replay_crash.bin");

#[test]
fn writer_replay_of_degraded_decode_output_reports_open_shell_unjoined() {
    let (control, json) = WRITER_REPLAY_CRASH
        .split_first()
        .expect("fuzzer bytes carry a control byte");
    assert_eq!(*control & 0x80, 0);
    assert_ne!(*control & 0x40, 0);
    let version = match control % 3 {
        0 => IgesVersion::V5_1,
        1 => IgesVersion::V5_2,
        _ => IgesVersion::V5_3,
    };
    let text = std::str::from_utf8(json).expect("fuzzer bytes carry JSON");
    let ir = cadmpeg_ir::document::CadIr::from_json(text).expect("fuzzer JSON parses");
    let plan = Encoder::plan(
        &IgesCodec,
        EncodeInput::new(&ir, None)
            .with_target(TargetRequest::Explicit(version.descriptor().id.as_str())),
    )
    .expect("parsed document plans");
    let mut encoded = Vec::new();
    plan.write_to(&mut encoded)
        .expect("planned document writes");
    let decoded = IgesCodec
        .decode(
            &mut Cursor::new(encoded.as_slice()),
            &DecodeOptions::default(),
        )
        .expect("writer output decodes");
    let (mut decoded_ir, _decode_report, source_fidelity) = decoded.into_parts();
    decoded_ir
        .source
        .as_mut()
        .expect("IGES decode supplies source metadata")
        .attributes
        .insert(
            cadmpeg_core::nonblank_literal!("iges_fuzz_edit"),
            "edited".into(),
        );
    let replay = Encoder::plan(
        &IgesCodec,
        EncodeInput::new(&decoded_ir, Some(&source_fidelity))
            .with_target(TargetRequest::Explicit(version.descriptor().id.as_str())),
    );
    let replay = replay.expect("degraded decode output plans");
    let losses = &replay.report().losses;
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == crate::loss::IgesLossCode::WriterOpenShellUnjoined.kind()),
        "{losses:#?}"
    );
}

#[test]
fn defective_flash_display_keeps_reference_points_and_native_values() {
    for (form, parameters) in [
        (0, "125,1,2,0,0,0,2;"),
        (0, "125,1,2,0,0,0,99;"),
        (0, "125,1,2,0,0,0,-1;"),
        (1, "125,1,2,4,1,0,0;"),
        (2, "125,1,2,4,-2,0,0;"),
        (3, "125,1,2,2,4,0,0;"),
        (4, "125,1,2,2,4,0,0;"),
    ] {
        let input = crate::test_support::test_owned::owned_test_file(&[OwnedTestEntity::new(
            125, form, "FLASH", "00000000", parameters,
        )]);
        let result = EditableDecodeResult::from(decode(input));
        assert_eq!(result.ir().geometry.points.len(), 1);
        assert_eq!(
            result.ir().geometry.points[0].position().get(),
            cadmpeg_ir::math::Point3::new(1.0, 2.0, 0.0)
        );
        assert_eq!(
            result.ir().native.namespace_any("iges").unwrap().arenas()["flashes"].len(),
            1
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::DisplayDataNotProjected.kind()));
        assert_valid(&result);
    }
}
