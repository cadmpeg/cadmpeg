// SPDX-License-Identifier: Apache-2.0
//! End-to-end contracts over synthesized F3D and F3Z archives.

mod act_links;
mod align;
mod archive_session;
mod archive_states;
mod attribute_colors;
mod body_appearances;
mod body_display;
mod body_map_selectors;
mod body_reference_tails;
mod cam;
mod cc0_controller;
mod component_insert_moved;
mod component_insert_tail_forms;
mod component_properties;
mod configuration_parameters;
pub(crate) mod configuration_wire;
mod definition_incomplete;
mod design_containment;
mod design_parameters;
mod design_v11;
mod document_identity;
mod emboss_operands;
mod encode_sets;
mod external_derive;
mod external_placement;
mod extrude_through_all;
mod f30_placements;
mod face_appearances;
mod feature_input_geometry;
mod fillet_set_laws;
mod flange_heights;
mod fold_line_angles;
mod full_native;
mod fusion_assembly_constraints;
mod fusion_base_feature_names;
mod fusion_body_to_component;
mod fusion_boundary_fill;
mod fusion_box_primitives;
mod fusion_chamfer_sides;
mod fusion_circular_patterns;
mod fusion_coils;
mod fusion_combine_middle_lists;
mod fusion_combine_patterns;
mod fusion_combine_producers;
mod fusion_combine_tools;
mod fusion_component_mirrors;
mod fusion_component_patterns;
mod fusion_component_reedit;
mod fusion_copy_paste;
mod fusion_cut_paste_rolled_back;
mod fusion_cut_taper;
mod fusion_cylinder_489;
mod fusion_cylinder_primitives;
mod fusion_datum_picks;
mod fusion_double_tags;
mod fusion_drafts;
mod fusion_edge_flange_width;
mod fusion_edge_recipe_nodes;
mod fusion_emboss;
mod fusion_extrude_cylinder_sides;
mod fusion_extrude_distance_sign;
mod fusion_extrude_extents;
mod fusion_extrude_face_side;
mod fusion_extrude_other_component;
mod fusion_extrude_root_sketch;
mod fusion_extrude_start_offset;
mod fusion_extrude_to_object;
mod fusion_feature_owners;
mod fusion_folds;
mod fusion_gated_occurrence_carriers;
mod fusion_hidden_contained;
mod fusion_hole_on_edge;
mod fusion_hole_participants;
mod fusion_join_participants;
mod fusion_joint_record_lanes;
mod fusion_joint_tail;
mod fusion_linked_items;
mod fusion_mesh_operations;
mod fusion_mirror_combine;
mod fusion_mirror_component;
mod fusion_mirror_remove;
mod fusion_mirror_root_plane;
mod fusion_motion_links;
mod fusion_occurrence_placements;
mod fusion_occurrence_states;
mod fusion_path_patterns;
mod fusion_patterns;
mod fusion_pipes;
mod fusion_profile_regions;
mod fusion_removed_component_body;
mod fusion_reverse_normal;
mod fusion_revolve_root_sketch;
mod fusion_rib_web_curves;
mod fusion_rigid_as_built;
mod fusion_section_edges;
mod fusion_sheet_metal_convert;
mod fusion_sheet_metal_rule;
mod fusion_sheet_metal_seams;
mod fusion_shell_removed_faces;
mod fusion_silhouette_split;
mod fusion_sketch_origins;
mod fusion_split_face_curves;
mod fusion_surface_loft;
mod fusion_surface_revolve;
mod fusion_surface_selectors;
mod fusion_surface_stitch;
mod fusion_tessellate;
mod fusion_text_profiles;
mod fusion_thicken_corner;
mod fusion_thin_extrude;
mod fusion_timeline_state;
mod fusion_torus_primitives;
mod fusion_trim_pieces;
mod fusion_two_sided_extrude;
mod grounded_occurrences;
mod history_deltas;
mod history_scale;
mod inconsistent_records;
mod inline_mesh;
mod measured_geometry;
mod merged_history_rows;
mod mesh_current_bodies;
mod modeling_history_slice;
mod module_layering;
mod occurrence_appearances;
mod optional_payloads;
mod patch_session;
mod pcurve_uv_offset;
mod placement_frames;
mod placement_history;
mod position;
mod procedural_support;
mod product_owners;
mod profile_region_selection;
mod reference_rows;
mod roster_owners;
mod ruled_surface_controls;
mod saved_cadir;
mod scan;
mod scene;
mod sheet_contour_flange;
mod sheet_rule_values;
mod sheet_seams;
mod sidecarless_routes;
mod sketch_derivation_sources;
mod sketch_regions;
mod split_face_secondary_proof;
mod state_picks;
mod superseded_poses;
mod sweep_guide_rails;
mod tracking_path_headers;
mod treatment_losses;

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::{wire, EditableDecodeResult};

use cadmpeg_core::container::ContainerRole;

use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::EncodeInput;
use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::codec::write::Encoder;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};

use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::native_fixture::{add_empty_f3d_native, f3d_native};
use crate::test_support::smbh_curves_fixture::synthetic_geometry_with_helix_curve_smbh;
use crate::test_support::smbh_geometry_fixture::{
    synthetic_geometry_smbh, synthetic_geometry_with_history_smbh,
};
use crate::test_support::smbh_pcurves_fixture::{
    synthetic_geometry_with_rational_pcurve_smbh, with_plane_pcurve_offset_vertices,
};
use crate::test_support::smbh_surfaces_fixture::{
    synthetic_compound_loft_smbh, synthetic_cyl_spl_sur_smbh, synthetic_profile_first_sweep_smbh,
};
use crate::test_support::zip_fixture::{
    f3d_with_configuration, f3d_with_smbh, f3d_with_smbh_and_manifest_version,
    f3d_with_smbh_and_protein,
};
use crate::F3dCodec;

fn corpus_decode(bytes: &'static [u8]) -> Arc<cadmpeg_ir::codec::DecodeResult> {
    type Entry = Arc<OnceLock<Arc<cadmpeg_ir::codec::DecodeResult>>>;
    static CACHE: LazyLock<Mutex<HashMap<&'static [u8], Entry>>> = LazyLock::new(Mutex::default);
    let entry = CACHE.lock().unwrap().entry(bytes).or_default().clone();
    entry
        .get_or_init(|| Arc::new(crate::test_support::native_fixture::decode_full(bytes)))
        .clone()
}
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

#[allow(clippy::needless_pass_by_value)]
fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(crate::test_support::native_fixture::decode_full(&bytes))
}

#[test]
fn fusion_documents_and_archives_leave_legacy_design_arenas_empty() {
    use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
    let child =
        crate::test_support::zip_fixture::f3d_with_smbh_and_protein_with_generated_sketch_dimension(
            &crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_history_smbh(),
        );
    let root = f3d_without_brep("root", "root.f3d", &[("child.f3d", XREF_ROLE)]);
    let archive = f3z_archive("root.f3d", &[("root.f3d", &root), ("child.f3d", &child)]);
    for (case, source) in [child, archive].into_iter().enumerate() {
        let decoded = decode(source);
        assert!(
            !decoded.ir().design.features.is_empty(),
            "case {case} has no design features"
        );
    }
}

fn assert_valid(result: &EditableDecodeResult) {
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn f3d_pipeline_aligns_detection_inspection_container_roles_and_decode() {
    let bytes = f3d_with_smbh(&synthetic_geometry_smbh());
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&F3dCodec, &bytes),
        Confidence::High
    );
    let summary = F3dCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("F3D inspection");
    assert_eq!(summary.format(), "f3d");
    assert_eq!(summary.container_kind, "zip");
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.role == ContainerRole::BrepSmbh));

    let result = decode(bytes);
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(!result.source_fidelity().retained_records().is_empty());
    assert_valid(&result);
}

/// A single-document archive names its own row, not the F3Z one.
#[test]
fn a_document_archive_reports_the_manifest_row_at_inspect_and_decode() {
    let document = f3d_with_smbh(&synthetic_geometry_smbh());

    let summary = F3dCodec
        .inspect(
            &mut Cursor::new(document.clone()),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .unwrap();
    let inspected = summary
        .dialects()
        .expect("inspect must report exactly one primary F3D layer")
        .primary()
        .clone();
    let inspected_dialects = summary.dialects();
    assert_eq!(inspected.format(), "f3d");
    assert_eq!(inspected.dialect().as_str(), "f3d:manifest-3-2-0-0");
    assert_eq!(
        inspected.declared()["top_level_manifest_version"],
        "3-2-0-0"
    );
    assert_eq!(
        inspected.admission(),
        &cadmpeg_core::dialect::Admission::Admitted
    );

    let decoded =
        EditableDecodeResult::from(crate::test_support::native_fixture::decode_full(&document));
    assert_eq!(decoded.report().dialects(), inspected_dialects);
    let source = decoded.ir().source.as_ref().unwrap();
    assert_eq!(source.dialect(), Some(&inspected));
}

#[test]
fn geometry_pipeline_composes_topology_pcurves_freeform_and_procedural_families() {
    let fixtures = [
        (synthetic_geometry_smbh(), true),
        (
            with_plane_pcurve_offset_vertices(
                synthetic_geometry_with_rational_pcurve_smbh(),
                [-1.0, 2.0],
            ),
            true,
        ),
        (synthetic_geometry_with_helix_curve_smbh(), false),
        (synthetic_cyl_spl_sur_smbh(), true),
        (synthetic_profile_first_sweep_smbh(), true),
        (synthetic_compound_loft_smbh(), true),
    ];
    let mut saw_pcurve = false;
    let mut saw_nurbs = false;
    let mut saw_procedural_curve = false;
    let mut saw_procedural_surface = false;
    for (smbh, geometrically_consistent) in fixtures {
        let result = decode(f3d_with_smbh(&smbh));
        saw_pcurve |= !result.ir().geometry.pcurves.is_empty();
        saw_nurbs |= result.ir().geometry.curves.iter().any(|curve| {
            matches!(
                curve.geometry,
                cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
            )
        }) || result.ir().geometry.surfaces.iter().any(|surface| {
            matches!(
                surface.geometry,
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            )
        });
        saw_procedural_curve |= !result.ir().geometry.procedural_curves.is_empty();
        saw_procedural_surface |= !result.ir().geometry.procedural_surfaces.is_empty();
        if geometrically_consistent {
            assert_valid(&result);
        } else {
            assert!(result.ir().native.namespace_any("f3d").is_some());
        }
    }
    assert!(saw_pcurve && saw_nurbs && saw_procedural_curve && saw_procedural_surface);
}

#[test]
fn design_pipeline_correlates_protein_properties_history_sketches_and_configuration() {
    use crate::test_support::configuration_table::{
        property_target, root_record, string_cell, table_document, with_root_segment, ROOT_RECORD,
    };
    let protein = decode(f3d_with_smbh_and_protein(
        &synthetic_geometry_with_history_smbh(),
    ));
    let native = f3d_native(protein.ir());
    assert!(!native.design_record_headers.is_empty());
    assert!(!native.asm_histories.is_empty());
    assert!(!protein.ir().model.appearances.is_empty());
    assert_valid(&protein);

    let name = "FusionAssetName[Active]/DesignConfigurationTable.integration.dsgcfg";
    let payload = json::to_vec(&table_document(
        "1",
        &[("P", property_target("Part Number"))],
        &[("wide", "Wide", vec![("P", string_cell("W-1"))])],
        &["wide"],
    ))
    .unwrap();
    let configured = decode(with_root_segment(
        f3d_with_configuration(&synthetic_geometry_smbh(), name, &payload),
        root_record(*b"256", ROOT_RECORD, "1", "wide"),
    ));
    let native = f3d_native(configured.ir());
    assert!(native
        .design_configurations
        .iter()
        .any(|table| table.active_row().is_some_and(|row| row.row_id == "wide")));
    assert_eq!(
        configuration_wire::property_cell(configured.ir(), name, "wide", "Part Number").as_deref(),
        Some("W-1")
    );
    assert_valid(&configured);
}

/// A `delta_state` header whose integer is mistagged leaves every state of
/// the history unread, so the history partition is given up over its bytes.
#[test]
fn a_mistagged_delta_state_header_gives_up_the_history_partition() {
    let mut smbh = synthetic_geometry_with_history_smbh();
    let marker = b"\x0d\x0bdelta_state";
    let second = smbh
        .windows(marker.len())
        .enumerate()
        .filter(|(_, window)| *window == marker)
        .nth(1)
        .map(|(at, _)| at)
        .expect("the history holds a second state");
    let tag = second + marker.len();
    assert_eq!(smbh[tag], 0x04, "the state id is an integer");
    smbh[tag] = 0x0c;
    let bytes = f3d_with_smbh(&smbh);

    let decoded = decode(bytes.clone());
    let head =
        "part asm-history stream=\"FusionAssetName[Active]/Breps.BlobParts/Body1.smbh\" offset=";
    crate::test_support::charged_part(
        decoded.ir(),
        &decoded.report().losses,
        (cadmpeg_ir::unknown::part::Cause::Unreadable, head),
        "",
    );
    assert!(f3d_native(decoded.ir()).asm_histories.is_empty());
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    crate::test_support::assert_pinned_refusal(bytes, head);
}

#[test]
fn preserved_source_pipeline_applies_semantic_geometry_edits_without_losing_archive_entries() {
    let source = f3d_with_smbh(&synthetic_geometry_smbh());
    let decoded = decode(source);
    let mut edited = decoded.ir().clone();
    let moved = edited.geometry.points[0].position().get();
    edited.geometry.points[0].set_position(
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(2.5, moved.y, moved.z))
            .expect("a finite position is a point"),
    );
    edited.geometry.faces[0].sense = cadmpeg_ir::topology::Sense::Reversed;
    let mut bytes = Vec::new();
    crate::test_support::plan_inherited_write(&edited, decoded.source_fidelity(), &mut bytes)
        .expect("preserved F3D write");
    let round_trip = decode(bytes);
    assert_eq!(round_trip.ir().geometry.points[0].position().get().x, 2.5);
    assert_eq!(
        round_trip.ir().geometry.faces[0].sense,
        cadmpeg_ir::topology::Sense::Reversed
    );
    assert_valid(&round_trip);
}

#[test]
fn source_less_writer_pipeline_emits_a_fresh_valid_archive() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    ir.source = None;
    add_empty_f3d_native(&mut ir);
    let mut bytes = Vec::new();
    F3dCodec
        .plan(EncodeInput::new(&ir, None))
        .and_then(|plan| plan.write_to(&mut bytes))
        .expect("source-less F3D encode");
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&F3dCodec, &bytes),
        Confidence::High
    );
    let round_trip = decode(bytes);
    assert_eq!(round_trip.ir().geometry.bodies.len(), 1);
    assert_eq!(round_trip.ir().geometry.faces.len(), 6);
    assert_valid(&round_trip);
}

#[test]
fn f3z_pipeline_merges_three_levels_of_occurrences() {
    let component = f3d_with_smbh(&synthetic_geometry_smbh());
    let inner = f3d_without_brep(
        "assembly-design",
        "inner.f3d",
        &[("component.f3d", XREF_ROLE)],
    );
    let middle = f3d_without_brep("assembly-design", "middle.f3d", &[("inner.f3d", XREF_ROLE)]);
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("middle.f3d", XREF_ROLE)]);
    let merged = decode(f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", root.as_slice()),
            ("middle.f3d", middle.as_slice()),
            ("inner.f3d", inner.as_slice()),
            ("component.f3d", component.as_slice()),
        ],
    ));
    assert_eq!(merged.ir().geometry.bodies.len(), 1);
    assert!(merged.ir().geometry.bodies[0]
        .id
        .as_str()
        .starts_with("f3d:component.f3d@"));
    assert_valid(&merged);
}

#[test]
fn f3z_pipeline_recursively_merges_occurrences_and_reports_reference_cycles() {
    const CHILD_ROLE: &str = "11112222-3333-4444-5555-666677778888";
    let component = f3d_with_smbh(&synthetic_geometry_smbh());
    let middle = f3d_without_brep(
        "assembly-design",
        "middle.f3d",
        &[("component.f3d", CHILD_ROLE)],
    );
    let root = f3d_without_brep("assembly-design", "root.f3d", &[("middle.f3d", XREF_ROLE)]);
    let merged = decode(f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", root.as_slice()),
            ("middle.f3d", middle.as_slice()),
            ("component.f3d", component.as_slice()),
        ],
    ));
    assert!(merged.ir().geometry.bodies[0]
        .id
        .as_str()
        .starts_with("f3d:component.f3d@"));
    assert_valid(&merged);

    let cyclic_middle =
        f3d_without_brep("assembly-design", "middle.f3d", &[("root.f3d", CHILD_ROLE)]);
    let cyclic = decode(f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", root.as_slice()),
            ("middle.f3d", cyclic_middle.as_slice()),
        ],
    ));
    assert!(cyclic
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("reference cycle")));
}

/// A geometry request stops a geometry document, an assembly, and an F3Z
/// archive whose root stops before design intent. A bodyless document that is
/// not an assembly classifies itself by what design intent projects, so it
/// decodes its design, and an archive with that root decodes the design of
/// every member. Each agrees with its full decode.
#[test]
fn geometry_depth_cuts_only_documents_that_agree_without_design_intent() {
    let component = f3d_with_smbh(&synthetic_geometry_smbh());
    let assembly = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("component.f3d", XREF_ROLE)],
    );
    let design = f3d_without_brep("design", "root.f3d", &[("component.f3d", XREF_ROLE)]);
    let archive = |root: &[u8]| {
        f3z_archive(
            "root.f3d",
            &[("root.f3d", root), ("component.f3d", component.as_slice())],
        )
    };
    let inputs = [
        ("standalone", component.clone()),
        ("assembly", assembly.clone()),
        ("bodyless design", design.clone()),
        ("archive", archive(&assembly)),
        ("archive with a bodyless design root", archive(&design)),
    ];
    let delivered = inputs
        .iter()
        .map(|(name, bytes)| {
            let result = crate::test_support::archive_session::decode(
                &mut Cursor::new(bytes),
                &DecodeOptions {
                    demand: cadmpeg_core::decode::DecodeDepth::Geometry.into(),
                    ..DecodeOptions::default()
                },
            )
            .expect("geometry-depth decode");
            (*name, result.report().depth())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        delivered,
        [
            ("standalone", cadmpeg_core::decode::DecodeDepth::Geometry),
            ("assembly", cadmpeg_core::decode::DecodeDepth::Geometry),
            ("bodyless design", cadmpeg_core::decode::DecodeDepth::Design),
            ("archive", cadmpeg_core::decode::DecodeDepth::Geometry),
            (
                "archive with a bodyless design root",
                cadmpeg_core::decode::DecodeDepth::Design
            ),
        ]
    );
    let summary = cadmpeg_test_support::depth::assert_geometry_agrees_with_full(&F3dCodec, &inputs);
    assert_eq!(summary.cut, 3, "{summary:?}");
}

/// Every committed F3Z archive stops before design intent at geometry depth
/// and agrees with its full decode.
#[test]
fn committed_archives_cut_to_geometry_depth() {
    let inputs = [
        (
            "F30a",
            include_bytes!("../../../corpus/f3d/F30a.f3z").to_vec(),
        ),
        (
            "F30b",
            include_bytes!("../../../corpus/f3d/F30b.f3z").to_vec(),
        ),
        (
            "component_insert_moved_by_joint",
            include_bytes!("../../../corpus/f3d/component_insert_moved_by_joint.f3z").to_vec(),
        ),
        (
            "hidden_part_in_linked_design",
            include_bytes!("../../../corpus/f3d/hidden_part_in_linked_design.f3z").to_vec(),
        ),
        (
            "occurrence_carriers_gating_attributes",
            include_bytes!("../../../corpus/f3d/occurrence_carriers_gating_attributes.f3z")
                .to_vec(),
        ),
    ];
    let summary = cadmpeg_test_support::depth::assert_geometry_agrees_with_full(&F3dCodec, &inputs);
    assert_eq!(summary.cut, inputs.len(), "{summary:?}");
}

#[test]
fn each_depth_records_the_scope_it_requests() {
    cadmpeg_test_support::depth::assert_each_depth_records_its_scope(
        &F3dCodec,
        &f3d_with_smbh(&synthetic_geometry_smbh()),
    );
}

#[test]
fn container_only_pipeline_retains_native_sections_without_semantic_projection() {
    let bytes = f3d_with_smbh_and_protein(&synthetic_geometry_smbh());
    let result = EditableDecodeResult::from(
        crate::test_support::native_fixture::decode_full_with_options(
            &bytes,
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("container-only F3D decode"),
    );
    assert!(result.report().container_only());
    assert!(!result.report().geometry_transferred());
    assert!(result.ir().geometry.bodies.is_empty());
    assert!(!result.source_fidelity().retained_records().is_empty());
    assert!(result.ir().native.namespace_any("f3d").is_some());
}

#[test]
fn a_version_only_manifest_drift_decodes_as_unverified_and_charges_the_recovery() {
    // The archive differs from the known-version archive in the manifest
    // version field alone, so the whole decode runs the same code the known
    // version runs. What changes is the identity claim: the row is the
    // recovery row, the admission names the strategy applied, and the report
    // charges the dialect-unverified loss.
    let known = decode(f3d_with_smbh(&synthetic_geometry_smbh()));
    let drifted = decode(f3d_with_smbh_and_manifest_version(
        &synthetic_geometry_smbh(),
        "3-3-0-0",
    ));

    assert!(drifted.report().geometry_transferred());
    assert_eq!(
        drifted.ir().geometry.bodies.len(),
        known.ir().geometry.bodies.len()
    );

    let matched = drifted
        .report()
        .dialects()
        .as_ref()
        .expect("the primary layer is classified")
        .primary();
    assert_eq!(matched.dialect().as_str(), "f3d:unknown");
    assert!(matches!(
        matched.admission(),
        cadmpeg_core::dialect::Admission::Unverified { .. }
    ));
    assert_eq!(
        matched.using(),
        Some(cadmpeg_core::dialect_id!("f3d:manifest-3-2-0-0"))
    );
    assert_eq!(matched.declared()["top_level_manifest_version"], "3-3-0-0");

    let expected = crate::loss::F3dLossCode::SourceDialectUnverified.kind();
    assert!(
        drifted
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == expected),
        "the recovery must be charged"
    );
    assert!(
        !known
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == expected),
        "a known version charges no recovery"
    );
}

// --------------------------------------------------------------------------
// Resolution of a write request against the source and target-report honesty
// on every write path.
// --------------------------------------------------------------------------

fn plan(
    result: &EditableDecodeResult,
    fidelity: bool,
    request: TargetRequest<'_>,
) -> Result<cadmpeg_ir::codec::write::ExportPlan, cadmpeg_ir::codec::write::EncodeError> {
    F3dCodec.plan(
        EncodeInput::new(result.ir(), fidelity.then(|| result.source_fidelity()))
            .with_target(request),
    )
}

fn named_target(plan: &cadmpeg_ir::codec::write::ExportPlan) -> String {
    wire::field_or_default::<Option<cadmpeg_core::dialect::DialectId>>(
        plan.report(),
        "identity/target",
    )
    .as_ref()
    .expect("an F3D write always names its dialect")
    .to_string()
}

/// `plan` names `target` and writes `source` back byte for byte.
#[track_caller]
fn assert_replays(
    plan: cadmpeg_ir::codec::write::ExportPlan,
    target: &str,
    source: &[u8],
    case: &str,
) {
    assert!(
        matches!(
            plan.report().write_path(),
            cadmpeg_ir::report::export::WritePath::VerbatimReplay { .. }
        ),
        "{case}"
    );
    assert_eq!(named_target(&plan), target, "{case}");
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    assert_eq!(written, source, "{case}");
}

/// The flagship case: `convert in.f3d -o out.f3d` on an archive that is not the
/// catalog row keeps the archive it was handed, and says so.
///
/// The command line names no target for a same-format conversion, so the
/// request inherits, the resolved dialect is the source's by construction,
/// and the replay law admits preservation. Before resolution the report named no dialect at all,
/// so the bytes went out with the claim unstated.
#[test]
fn inherit_replays_an_off_catalog_dialect_and_names_it() {
    let source = f3d_with_smbh_and_manifest_version(&synthetic_geometry_smbh(), "3-3-0-0");
    let result = decode(source.clone());
    let plan = plan(&result, true, TargetRequest::Unnamed).expect("preservation is available");

    assert_replays(plan, "f3d:unknown", &source, "off-catalog source");
}

/// A dialect this codec reads but cannot generate is written as the catalog
/// default under a request that names no target once its retained image is
/// gone. The report names the default as the target and charges the
/// displacement of the source's dialect.
#[test]
fn inherit_writes_an_off_catalog_source_dialect_with_no_retained_image_as_the_default() {
    let result = decode(f3d_with_smbh_and_manifest_version(
        &synthetic_geometry_smbh(),
        "3-3-0-0",
    ));
    let report = crate::test_support::assert_written_with_loss(
        result.ir(),
        None,
        &cadmpeg_ir::codec::write::target::target_loss_kind(
            cadmpeg_ir::loss_namespace!("f3d"),
            cadmpeg_ir::codec::write::target::SOURCE_DIALECT_DISPLACED,
        )
        .to_string(),
        "f3d:unknown",
    );
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.message.contains("f3d:manifest-3-2-0-0")),
        "{:#?}",
        report.losses
    );
    assert_eq!(
        wire::field_or_default::<Option<cadmpeg_core::dialect::DialectId>>(
            &report,
            "identity/target"
        )
        .as_ref()
        .map(cadmpeg_core::dialect::DialectId::as_str),
        Some(crate::dialect::TARGETS[0].id.as_str()),
        "the report names the row the bytes are written as"
    );
}

/// The replay law's compare, not the presence of an image: an explicit catalog
/// row over a retained archive of a different dialect regenerates rather than
/// replaying bytes it would then have to misname.
#[test]
fn an_explicit_catalog_row_does_not_replay_a_different_dialect() {
    let source = f3d_with_smbh_and_manifest_version(&synthetic_geometry_smbh(), "3-3-0-0");
    let result = decode(source.clone());
    let plan = plan(
        &result,
        true,
        TargetRequest::Explicit("f3d:manifest-3-2-0-0"),
    )
    .expect("the catalog row is synthesizable");

    assert!(matches!(
        plan.report().write_path(),
        cadmpeg_ir::report::export::WritePath::Synthesized { .. }
    ));
    assert_eq!(named_target(&plan), "f3d:manifest-3-2-0-0");
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    assert_ne!(written, source, "the source archive must not be replayed");
}

/// A same-dialect `Inherit` still replays, and an explicit id naming the very
/// dialect the source is still replays: the resolution gates preservation on
/// the dialect compare and on nothing else.
#[test]
fn a_same_dialect_request_replays_under_both_spellings() {
    let source = f3d_with_smbh(&synthetic_geometry_smbh());
    let result = decode(source.clone());
    for request in [
        TargetRequest::Inherit,
        TargetRequest::Explicit("f3d:manifest-3-2-0-0"),
        TargetRequest::Explicit("3-2-0-0"),
    ] {
        let plan = plan(&result, true, request).expect("the source's own dialect is writable");
        assert_replays(
            plan,
            "f3d:manifest-3-2-0-0",
            &source,
            &format!("{request:?}"),
        );
    }
}

/// The patch path names a dialect too, and it is the source's: patching
/// rewrites members inside the retained archive and never its `Manifest.dat`,
/// so the output is still whatever the source was.
#[test]
fn the_patch_path_names_the_preserved_dialect() {
    let result = decode(f3d_with_smbh_and_manifest_version(
        &synthetic_geometry_smbh(),
        "3-3-0-0",
    ));
    assert!(
        !result.ir().geometry.points.is_empty(),
        "the patch lane needs an editable point"
    );
    let mut edited = result.ir().clone();
    let moved = edited.geometry.points[0].position().get();
    edited.geometry.points[0].set_position(
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x + 1.0,
            moved.y,
            moved.z,
        ))
        .expect("a finite position is a point"),
    );

    let plan = F3dCodec
        .plan(EncodeInput::new(&edited, Some(result.source_fidelity())))
        .expect("an edited archive still preserves its dialect");
    assert!(matches!(
        plan.report().write_path(),
        cadmpeg_ir::report::export::WritePath::Patched { .. }
    ));
    assert_eq!(named_target(&plan), "f3d:unknown");

    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    let redecoded =
        EditableDecodeResult::from(crate::test_support::native_fixture::decode_full(&written));
    assert_eq!(
        redecoded
            .report()
            .dialects()
            .map(cadmpeg_core::dialect::DialectLayers::primary)
            .map(cadmpeg_core::dialect::DialectMatch::dialect)
            .map(cadmpeg_core::dialect::DialectId::as_str),
        Some("f3d:unknown")
    );
}

/// The §8.3 honesty invariant, on the preservation and generation paths:
/// re-decoding the output classifies the host layer into exactly the dialect
/// the report named.
///
/// The assertion is against the bytes, not against the report twice. `target`
/// is a claim about what was written, and the only thing that can check it is
/// reading the bytes back through the classifier the codec uses on any other
/// input. Replay carries the source's own `Manifest.dat` version through, and
/// generation pins the catalog row.
#[test]
fn every_write_path_re_decodes_as_the_dialect_the_report_named() {
    let replayed = decode(f3d_with_smbh_and_manifest_version(
        &synthetic_geometry_smbh(),
        "3-3-0-0",
    ));
    let synthesized = decode(f3d_with_smbh(&synthetic_geometry_smbh()));

    let replay_matches: fn(&cadmpeg_ir::report::export::WritePath) -> bool = |path| {
        matches!(
            path,
            cadmpeg_ir::report::export::WritePath::VerbatimReplay { .. }
        )
    };
    let synthesize_matches: fn(&cadmpeg_ir::report::export::WritePath) -> bool = |path| {
        matches!(
            path,
            cadmpeg_ir::report::export::WritePath::Synthesized { .. }
        )
    };
    for (label, result, fidelity, path_matches) in [
        ("replay", &replayed, true, replay_matches),
        ("synthesize", &synthesized, false, synthesize_matches),
    ] {
        let plan = plan(result, fidelity, TargetRequest::Unnamed)
            .unwrap_or_else(|error| panic!("{label} must plan, got {error}"));
        let path = plan.report().write_path();
        assert!(path_matches(path), "{label}: took the {path} path");
        let claimed = named_target(&plan);
        let mut written = Vec::new();
        plan.write_to(&mut written).unwrap();

        let redecoded = EditableDecodeResult::from(
            F3dCodec
                .decode(&mut Cursor::new(written), &DecodeOptions::default())
                .unwrap_or_else(|error| panic!("{label} output must decode, got {error}")),
        );
        let classified = redecoded
            .report()
            .dialects()
            .unwrap_or_else(|| panic!("{label} output must classify a host dialect"))
            .primary()
            .dialect()
            .clone();
        assert_eq!(
            classified.as_str(),
            claimed,
            "{label}: the report claims {claimed} but the bytes are {classified}"
        );
    }
}

mod dimension_annotations;

mod stale_region_certificate;

mod move_face;

mod form;
mod hem_forms;

mod history_floors;
