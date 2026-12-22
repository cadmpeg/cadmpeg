// SPDX-License-Identifier: Apache-2.0
//! Loss notes derived from coverage counters and undecoded PSB layers.

use crate::container::ContainerScan;
use crate::decode::surfaces::brep::{BrepTransferDiagnostics, FaceAdmissionRejection};
use crate::loss::CreoLossCode;

use super::coverage::torus_parameter_coverage;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};
use cadmpeg_ir::SourceProvenance;
use std::collections::BTreeSet;

pub(super) fn push_report_loss(
    losses: &mut Vec<LossNote>,
    code: CreoLossCode,
    message: impl std::fmt::Display,
) {
    let message = format!("{message}");
    losses.push(code.note(message));
}

struct BrepRejectionDetails<'a>(&'a BrepTransferDiagnostics);

impl std::fmt::Display for BrepRejectionDetails<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut first_reason = true;
        for reason in FaceAdmissionRejection::ALL {
            let (count, samples) = self.0.evidence(reason);
            if count == 0 {
                continue;
            }
            if !first_reason {
                f.write_str(", ")?;
            }
            write!(f, "{}={} (sample faces: ", reason.label(), count)?;
            for (index, detail) in samples.enumerate() {
                if index != 0 {
                    f.write_str(",")?;
                }
                write!(f, "{}", detail.face_id)?;
                if !detail.boundary_half_edges.is_empty() || !detail.vertex_ids.is_empty() {
                    f.write_str("[")?;
                    if !detail.boundary_half_edges.is_empty() {
                        f.write_str("edges:")?;
                        for (index, half_edge) in detail.boundary_half_edges.iter().enumerate() {
                            if index != 0 {
                                f.write_str("|")?;
                            }
                            write!(f, "{}:{}", half_edge.curve_id, half_edge.side)?;
                        }
                    }
                    if !detail.vertex_ids.is_empty() {
                        if !detail.boundary_half_edges.is_empty() {
                            f.write_str(";")?;
                        }
                        f.write_str("vertices:")?;
                        for (index, vertex) in detail.vertex_ids.iter().enumerate() {
                            if index != 0 {
                                f.write_str("|")?;
                            }
                            write!(f, "{vertex}")?;
                        }
                    }
                    f.write_str("]")?;
                }
            }
            f.write_str(")")?;
            first_reason = false;
        }
        if first_reason {
            f.write_str("none")?;
        }
        Ok(())
    }
}

struct ComponentGate<'a>(&'a BrepTransferDiagnostics);

impl std::fmt::Display for ComponentGate<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} admitted component(s), selected body count ",
            self.0.admitted_component_count
        )?;
        match self.0.selected_body_count {
            Some(count) => write!(f, "{count}")?,
            None => f.write_str("unresolved")?,
        }
        f.write_str("; ")?;
        let mut has_reason = false;
        if self.0.body_count_mismatch {
            f.write_str("selected body count mismatch")?;
            has_reason = true;
        }
        if self.0.legacy_body_ownership_ambiguous {
            if has_reason {
                f.write_str(", ")?;
            }
            f.write_str("legacy body ownership ambiguous")?;
            has_reason = true;
        }
        if self.0.empty_component_count != 0 {
            if has_reason {
                f.write_str(", ")?;
            }
            write!(
                f,
                "{} empty admitted component(s)",
                self.0.empty_component_count
            )?;
            has_reason = true;
        }
        if !has_reason {
            f.write_str("passed")?;
        }
        Ok(())
    }
}

struct PcurveMismatchEvidence<'a>(&'a BrepTransferDiagnostics);

impl std::fmt::Display for PcurveMismatchEvidence<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let samples = &self.0.vertex_solve.pcurve.mismatch_samples;
        if samples.is_empty() {
            return Ok(());
        }
        f.write_str(" Pcurve mismatch samples: ")?;
        for (index, detail) in samples.iter().enumerate() {
            if index != 0 {
                f.write_str(",")?;
            }
            write!(
                f,
                "{}[faces:{}|{};same:{:.3e};reverse:{:.3e}]",
                detail.curve_id,
                detail.faces[0],
                detail.faces[1],
                detail.same_order_error,
                detail.reverse_order_error,
            )?;
        }
        f.write_str(".")
    }
}

struct PcurveActivityEvidence<'a>(&'a BrepTransferDiagnostics);

impl std::fmt::Display for PcurveActivityEvidence<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let pcurve = &self.0.vertex_solve.pcurve;
        if pcurve.inactive_paths == 0
            && pcurve.inactive_records == 0
            && pcurve.partial_records == 0
            && pcurve.topology_mismatch_records == 0
        {
            return Ok(());
        }
        write!(
            f,
            " Pcurve path activity: inactive paths={}, inactive records={}, partial records={}, topology mismatches={}.",
            pcurve.inactive_paths,
            pcurve.inactive_records,
            pcurve.partial_records,
            pcurve.topology_mismatch_records,
        )
    }
}

struct PcurveCarrierEvidence<'a>(&'a BrepTransferDiagnostics);

impl std::fmt::Display for PcurveCarrierEvidence<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let pcurve = &self.0.vertex_solve.pcurve;
        let fixed_endpoint_conflicts = self.0.vertex_solve.pcurve_fixed_endpoint_conflicts;
        let ambiguous_endpoint_vertices = self.0.vertex_solve.pcurve_ambiguous_endpoint_vertices;
        if pcurve.carrier_validated_paths == 0
            && pcurve.carrier_rejected_paths == 0
            && pcurve.carrier_unknown_paths() == 0
            && pcurve.carrier_rejected_records == 0
            && fixed_endpoint_conflicts == 0
            && ambiguous_endpoint_vertices == 0
        {
            return Ok(());
        }
        write!(
            f,
            " Pcurve carrier join: validated paths={}, rejected paths={}, unknown paths={} \
             (missing surface={}, missing carrier={}, unsupported pair={}, parallel plane={}, \
             unsupported path={}), rejected records={}, fixed endpoint conflicts={}, ambiguous \
             endpoint vertices={}.",
            pcurve.carrier_validated_paths,
            pcurve.carrier_rejected_paths,
            pcurve.carrier_unknown_paths(),
            pcurve.carrier_unknown_missing_surface_paths,
            pcurve.carrier_unknown_missing_carrier_paths,
            pcurve.carrier_unknown_unsupported_pair_paths,
            pcurve.carrier_unknown_parallel_plane_paths,
            pcurve.carrier_unknown_unsupported_path_paths,
            pcurve.carrier_rejected_records,
            fixed_endpoint_conflicts,
            ambiguous_endpoint_vertices,
        )
    }
}

struct TwoChartMappingEvidence<'a>(&'a BrepTransferDiagnostics);

impl std::fmt::Display for TwoChartMappingEvidence<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let pcurve = &self.0.vertex_solve.pcurve;
        if pcurve.two_chart_records == 0 {
            return Ok(());
        }
        write!(
            f,
            " Two-chart mapping: {} record(s), {} mapped ({} complete, {} partial), \
             {} unmapped; {} missing surface path(s), {} unevaluable path(s), \
             {} surface disagreement(s), {} empty sample record(s).",
            pcurve.two_chart_records,
            pcurve.two_chart_mapped_records(),
            pcurve.two_chart_complete_records,
            pcurve.two_chart_partial_records,
            pcurve.two_chart_unmapped_records,
            pcurve.two_chart_missing_surface_paths,
            pcurve.two_chart_unevaluable_paths,
            pcurve.two_chart_surface_mismatch_records,
            pcurve.two_chart_no_sample_records,
        )
    }
}

struct CarrierRejectionEvidence<'a>(&'a BrepTransferDiagnostics);

impl std::fmt::Display for CarrierRejectionEvidence<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let solve = &self.0.vertex_solve;
        if solve.carrier_no_geometric_candidate_vertices == 0
            && solve.carrier_no_valid_candidate_vertices == 0
            && solve.carrier_rejection_samples.is_empty()
        {
            return Ok(());
        }
        write!(
            f,
            " Carrier solver classification: no geometric candidate={}, no valid candidate={}; rejection samples: ",
            solve.carrier_no_geometric_candidate_vertices,
            solve.carrier_no_valid_candidate_vertices,
        )?;
        for (index, sample) in solve.carrier_rejection_samples.iter().enumerate() {
            if index != 0 {
                f.write_str(",")?;
            }
            write!(f, "{}[faces:", sample.vertex_id)?;
            for (index, face_id) in sample.incident_face_ids.iter().enumerate() {
                if index != 0 {
                    f.write_str("|")?;
                }
                write!(f, "{face_id}")?;
            }
            f.write_str(";carriers:")?;
            for (index, kind) in sample.carrier_kinds.iter().enumerate() {
                if index != 0 {
                    f.write_str("|")?;
                }
                f.write_str(kind)?;
            }
            write!(
                f,
                ";pair:{};triple:{};valid:{};unique:0]",
                sample.pair_intersections, sample.triple_intersections, sample.valid_candidates,
            )?;
        }
        f.write_str(".")
    }
}

pub(super) fn coverage_count(coverage: &cadmpeg_ir::report::decode::Coverage, key: &str) -> usize {
    coverage.get(key).copied().unwrap_or(0)
}

fn legacy_type_count(
    coverage: &cadmpeg_ir::report::decode::Coverage,
    prefix: &str,
    type_code: u8,
    suffix: &str,
) -> usize {
    coverage
        .iter()
        .find_map(|(key, count)| {
            let stored_type = key
                .strip_prefix(prefix)?
                .strip_suffix(suffix)?
                .parse::<u8>()
                .ok()?;
            (stored_type == type_code).then_some(*count)
        })
        .unwrap_or(0)
}

/// The coverage notes of the legacy value rows. A row that forms no record
/// is charged by [`push_unread_legacy_rows`]; `unresolved_string_array_rows`
/// counts the type-10 array rows of an undefined continuation form.
pub(super) fn push_legacy_value_losses(
    losses: &mut Vec<LossNote>,
    coverage: &cadmpeg_ir::report::decode::Coverage,
    unresolved_string_array_rows: usize,
) {
    for type_code in [3u8, 4] {
        let undecoded = legacy_type_count(
            coverage,
            "undecoded_legacy_type_",
            type_code,
            "_encoding_count",
        );
        if undecoded != 0 {
            push_report_loss(
                losses,
                CreoLossCode::LegacyByteStringEncodingRetained,
                format_args!(
                    "{undecoded} legacy type-{type_code} byte-string value(s) retain exact \
                 source bytes because their character encoding is not UTF-8."
                ),
            );
        }
    }
    let incomplete_legacy_object_arrays =
        coverage_count(coverage, "incomplete_legacy_object_array_count");
    if incomplete_legacy_object_arrays != 0 {
        push_report_loss(
            losses,
            CreoLossCode::LegacyObjectArrayIncomplete,
            format_args!(
                "{incomplete_legacy_object_arrays} legacy type-0 object array(s) have a direct \
             element count that differs from their declared extents."
            ),
        );
    }
    let unresolved_legacy_objects =
        coverage_count(coverage, "unresolved_legacy_object_value_count");
    if unresolved_legacy_objects != 0 {
        push_report_loss(
            losses,
            CreoLossCode::LegacyObjectPayloadUndefined,
            format_args!(
                "{unresolved_legacy_objects} legacy type-0 value row(s) use an undefined object \
             payload form."
            ),
        );
    }
    let incomplete_legacy_string_arrays =
        coverage_count(coverage, "incomplete_legacy_string_array_count");
    if incomplete_legacy_string_arrays != 0 {
        push_report_loss(
            losses,
            CreoLossCode::LegacyStringArrayIncomplete,
            format_args!(
                "{incomplete_legacy_string_arrays} legacy type-10 string array(s) have a direct \
             element count that differs from their first extent."
            ),
        );
    }
    if unresolved_string_array_rows != 0 {
        push_report_loss(
            losses,
            CreoLossCode::LegacyStringContinuationUndefined,
            format_args!(
                "{unresolved_string_array_rows} legacy type-10 array row(s) use an undefined \
             continuation form."
            ),
        );
    }
    let undecoded_legacy_string_encodings =
        coverage_count(coverage, "undecoded_legacy_string_encoding_count");
    if undecoded_legacy_string_encodings != 0 {
        push_report_loss(
            losses,
            CreoLossCode::LegacyStringEncodingRetained,
            format_args!(
                "{undecoded_legacy_string_encodings} legacy type-10 string element(s) retain \
             exact source bytes because their character encoding is not UTF-8."
            ),
        );
    }

    let conflicting_triangle_strip_representations = coverage_count(
        coverage,
        "conflicting_primitive_triangle_strip_representation_count",
    );
    if conflicting_triangle_strip_representations != 0 {
        push_report_loss(
            losses,
            CreoLossCode::TriangleStripRepresentationConflict,
            format_args!(
                "{conflicting_triangle_strip_representations} primitive triangle-strip record(s) \
             contain complete position representations that disagree."
            ),
        );
    }
}

/// One give-up per legacy value row that forms no record. Rows kept with a
/// partial payload are not charged. A scalar whose text breaks the scalar
/// grammar of its type, or an array whose read runs miscount its extents, is
/// unreadable; a row of a form without a reading here (a continued scalar, a
/// type-2 or type-6 array header without element rows, element text that
/// does not read, a non-finite real word, an undefined continuation) is
/// undecoded.
pub(super) fn push_unread_legacy_rows(
    losses: &mut Vec<LossNote>,
    scan: &ContainerScan,
) -> Result<(), cadmpeg_core::CodecError> {
    use crate::legacy::{RowFault, SerializedOffsetId};
    /// How one group of legacy value types states a row that forms no
    /// record: the type names, the text for a form without a reading, and
    /// the scalar grammar a malformed scalar breaks, where the types state
    /// one.
    struct Rows<'a> {
        types: &'a str,
        unread: &'a str,
        scalar: Option<&'a str>,
    }
    fn charge(
        losses: &mut Vec<LossNote>,
        rows: &Rows<'_>,
        unresolved: impl Iterator<Item = (SerializedOffsetId, RowFault)>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        for (row, fault) in unresolved {
            let (cause, why) = match (fault, rows.scalar) {
                (RowFault::Malformed, Some(scalar)) => (
                    Cause::Unreadable,
                    format!("the legacy {} scalar row is not {scalar}", rows.types),
                ),
                (RowFault::Miscounted, _) => (
                    Cause::Unreadable,
                    format!(
                        "the legacy {} array's run counts do not sum to the product of its \
                         extents",
                        rows.types
                    ),
                ),
                _ => (
                    Cause::Undecoded,
                    format!("the legacy {} {}", rows.types, rows.unread),
                ),
            };
            let given_up =
                GivenUpRecord::new(cadmpeg_ir::ids::Identity::new(row.to_string())?, cause, why);
            losses.push(
                given_up
                    .at(SourceProvenance::root(
                        "creo",
                        cadmpeg_core::decode::u64_from_index(row.offset),
                    ))
                    .loss(),
            );
        }
        Ok(())
    }
    const HEXADECIMAL: &str = "one through sixteen uppercase hexadecimal digits";
    let Some(legacy) = scan.framing.layout.legacy_ascii() else {
        return Ok(());
    };
    let values = &legacy.persistence;
    charge(
        losses,
        &Rows {
            types: "type-2",
            unread: "value row does not form a complete finite scalar or dimension-complete \
                     real array",
            scalar: Some(HEXADECIMAL),
        },
        values.real_values.unresolved_ids(),
    )?;
    charge(
        losses,
        &Rows {
            types: "type-1",
            unread: "value row does not form a complete scalar or dimension-complete integer \
                     array",
            scalar: Some("a signed decimal 32-bit integer"),
        },
        values.integer_values.unresolved_ids(),
    )?;
    charge(
        losses,
        &Rows {
            types: "type-3 or type-4",
            unread: "value row uses an undefined continuation form",
            scalar: None,
        },
        values
            .type_3_values
            .unresolved_ids()
            .chain(values.type_4_values.unresolved_ids()),
    )?;
    charge(
        losses,
        &Rows {
            types: "type-5, type-7, type-9, or type-11",
            unread: "value row does not form a complete scalar or dimension-complete unsigned \
                     array",
            scalar: Some("an unsigned decimal 32-bit integer"),
        },
        values
            .type_5_values
            .unresolved_ids()
            .chain(values.type_7_values.unresolved_ids())
            .chain(values.type_9_values.unresolved_ids())
            .chain(values.type_11_values.unresolved_ids()),
    )?;
    charge(
        losses,
        &Rows {
            types: "type-6",
            unread: "value row does not form a complete finite compact-real scalar or \
                     dimension-complete real array",
            scalar: Some(HEXADECIMAL),
        },
        values.type_6_values.unresolved_ids(),
    )?;
    charge(
        losses,
        &Rows {
            types: "type-10",
            unread: "scalar row uses an undefined continuation form",
            scalar: None,
        },
        values
            .unread_string_scalar_ids()
            .map(|row| (row, RowFault::Unread)),
    )
}

pub(super) fn push_brep_transfer_note(
    losses: &mut Vec<LossNote>,
    diagnostics: &BrepTransferDiagnostics,
    geometry: &cadmpeg_ir::document::Topology,
    geometry_section_count: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    for (body_id, reason) in &diagnostics.rejected_extrusion_bodies {
        push_report_loss(
            losses,
            CreoLossCode::ExtrusionBodyRejected,
            format_args!("Extrusion body {body_id} was not transferred: {reason}"),
        );
    }
    let rejected_face_count = diagnostics.face_rejection_diagnostics.len();
    let rejection_details = BrepRejectionDetails(diagnostics);
    let component_gate = ComponentGate(diagnostics);
    let pcurve_mismatch_evidence = PcurveMismatchEvidence(diagnostics);
    let pcurve_activity_evidence = PcurveActivityEvidence(diagnostics);
    let pcurve_carrier_evidence = PcurveCarrierEvidence(diagnostics);
    let two_chart_mapping_evidence = TwoChartMappingEvidence(diagnostics);
    let carrier_rejection_evidence = CarrierRejectionEvidence(diagnostics);
    let vertex_evidence = format!("Boundary evidence: {} curve(s), {} without a unique incidence pair, {} with an \
             unsolved endpoint vertex. Vertex solver: {} topological, {} carrier intersections, \
             {} carrier-bearing vertices, {} pair-intersection candidate(s), {} triple-intersection \
             candidate(s), {} validated carrier candidate(s), {} carrier vertices with no candidate, \
             {} ambiguous carrier vertices, {} pcurve record(s), {} pcurve path(s), {} path(s) without \
             a unique surface, {} unevaluable path(s), {} mapped path(s), {} unmapped record(s), {} \
             inconsistent record(s), {} accepted record(s) ({} complete), {} conflicting curve(s), {} \
             pcurve endpoint evidence ({} complete), {} pcurve constraint(s), {} analytic domain(s), \
             {} NURBS endpoint constraint(s), {} directed endpoint conflict(s), {} solved.{}{}{}{}{}",
    diagnostics.boundary_curve_count,
    diagnostics.boundary_curve_missing_incidence_count,
    diagnostics.boundary_curve_unsolved_vertex_count,
    diagnostics.vertex_solve.topological_vertices,
    diagnostics.vertex_solve.carrier_points,
    diagnostics.vertex_solve.carrier_incident_vertices,
    diagnostics.vertex_solve.carrier_pair_candidates,
    diagnostics.vertex_solve.carrier_triple_candidates,
    diagnostics.vertex_solve.carrier_valid_candidates,
    diagnostics
        .vertex_solve
        .carrier_no_geometric_candidate_vertices
        + diagnostics.vertex_solve.carrier_no_valid_candidate_vertices,
    diagnostics
        .vertex_solve
        .carrier_ambiguous_candidate_vertices,
    diagnostics.vertex_solve.pcurve.records,
    diagnostics.vertex_solve.pcurve.paths(),
    diagnostics.vertex_solve.pcurve.missing_surfaces,
    diagnostics.vertex_solve.pcurve.unevaluable_paths,
    diagnostics.vertex_solve.pcurve.mapped_paths,
    diagnostics.vertex_solve.pcurve.unmapped_records,
    diagnostics.vertex_solve.pcurve.inconsistent_records,
    diagnostics.vertex_solve.pcurve.accepted_records,
    diagnostics.vertex_solve.pcurve.complete_records,
    diagnostics.vertex_solve.pcurve.conflicting_curves,
    diagnostics.vertex_solve.pcurve.evidence,
    diagnostics.vertex_solve.pcurve.complete_evidence,
    diagnostics.vertex_solve.pcurve_constraints,
    diagnostics.vertex_solve.analytic_domain_vertices,
    diagnostics.vertex_solve.nurbs_endpoint_constraints,
    diagnostics.vertex_solve.directed_endpoint_conflicts,
    diagnostics.vertex_solve.solved_vertices,
    pcurve_mismatch_evidence,
    pcurve_activity_evidence,
    pcurve_carrier_evidence,
    carrier_rejection_evidence,
    two_chart_mapping_evidence);

    push_report_loss(losses, CreoLossCode::BrepTransferIncomplete, format_args!(
        "General model B-rep transfer remains incomplete. Native face components transfer \
         when every boundary edge has solved vertex orbits, face orientation is unique, and \
         every loop is complete; a multi-loop face additionally requires strict parameter-space \
         containment or a complete common-center, distinct-radius circular-loop proof on a plane. Selected \
         cylinders transfer when an exact `fc 05` record and placed cap outline binds a row, \
         a four-entry class-917 circular-sweep or class-911 simple-hole table with a complete \
         square cap outline establishes the complete axis placement and radius, or a compact \
         class-911 table owns a complete positional cylinder carrier, a class-911 \
         counterbore dimension replay agrees with its generated larger-cylinder carrier, or two same-feature \
         patches have complementary square outline bounds on one axis-normal plane. Later positional \
         instances do not inherit prototype placement or scalar \
         defaults; they require their per-instance parameter bodies \
         ([spec §4.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#32-surface-prototypes)). \
         Face admission considered {} candidate(s): {} passed, {} emitted, and {} were rejected. \
         First-failure rejection counts are: {rejection_details}. Component admission gate: \
         {component_gate}. {vertex_evidence} {geometry_section_count} PSB geometry section(s) were preserved \
         verbatim as unknown records.",
        diagnostics.candidate_face_count,
        diagnostics.admitted_face_count,
        diagnostics.emitted_face_count,
        rejected_face_count,
    ));
    let code = CreoLossCode::BrepTransferIncomplete.kind();
    losses.extend(
        diagnostics
            .rejected_faces()?
            .into_iter()
            .map(|(face, reason)| {
                GivenUpRecord::new(
                    face,
                    Cause::Undecoded,
                    format_args!("{code}: face admission rejected the face for {reason}"),
                )
                .loss()
            }),
    );
    let held: BTreeSet<&str> = geometry
        .surfaces
        .iter()
        .map(|record| record.id.as_str())
        .chain(geometry.curves.iter().map(|record| record.id.as_str()))
        .chain(geometry.pcurves.iter().map(|record| record.id.as_str()))
        .chain(geometry.vertices.iter().map(|record| record.id.as_str()))
        .chain(geometry.edges.iter().map(|record| record.id.as_str()))
        .chain(geometry.coedges.iter().map(|record| record.id.as_str()))
        .chain(geometry.loops.iter().map(|record| record.id.as_str()))
        .chain(geometry.faces.iter().map(|record| record.id.as_str()))
        .chain(geometry.shells.iter().map(|record| record.id.as_str()))
        .chain(geometry.regions.iter().map(|record| record.id.as_str()))
        .chain(geometry.bodies.iter().map(|record| record.id.as_str()))
        .collect();
    losses.extend(diagnostics.gated_faces.iter().map(|(face, dropped)| {
        GivenUpRecord::new(
            face.clone(),
            Cause::Undecoded,
            format_args!(
                "{code}: the component admission gate withheld the face: {component_gate}"
            ),
        )
        .dropping(
            dropped
                .iter()
                .filter(|record| !held.contains(record.as_str()))
                .cloned(),
        )
        .loss()
    }));
    Ok(())
}

pub(super) fn push_carrier_transfer_notes(
    losses: &mut Vec<LossNote>,
    scan: &ContainerScan,
    coverage: &cadmpeg_ir::report::decode::Coverage,
    container_only: bool,
) {
    let topology_bound_plane_count =
        coverage_count(coverage, "transferred_topology_bound_plane_surface_count");
    let topology_bound_cylinder_count = coverage_count(
        coverage,
        "transferred_topology_bound_cylinder_surface_count",
    );
    let first_instance_prototype_surface_count = coverage_count(
        coverage,
        "transferred_first_instance_prototype_surface_count",
    );
    let paired_envelope_sphere_count =
        coverage_count(coverage, "transferred_paired_envelope_sphere_count");
    let positional_torus_count = coverage_count(coverage, "transferred_positional_torus_count");
    let positional_cylinder_count =
        coverage_count(coverage, "transferred_positional_cylinder_count");
    let positional_cone_count = coverage_count(coverage, "transferred_positional_cone_count");
    let positional_line_extrusion_plane_count = coverage_count(
        coverage,
        "transferred_positional_line_extrusion_plane_count",
    );
    let tabulated_cylinder_spline_extrusion_count = coverage_count(
        coverage,
        "transferred_tabulated_cylinder_spline_extrusion_count",
    );
    let transferred_plane_count = coverage_count(
        coverage,
        crate::coverage::TRANSFERRED_VISIBLE_PLANE_SURFACE_ROW_COUNT.as_str(),
    );
    if !container_only && transferred_plane_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierVisibGeomPlanes,
            format_args!(
                "Transferred {transferred_plane_count} model-space plane carrier(s) from admitted \
             VisibGeom plane rows."
            ),
        );
    }

    if !container_only && topology_bound_plane_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierTopologyBoundPlanes,
            format_args!(
                "Transferred {topology_bound_plane_count} model-space plane carrier(s) from \
             circle, ellipse, or line boundary carriers, coplanar NURBS control nets, or \
             three or more non-collinear solved boundary vertices of the same native face."
            ),
        );
    }

    if !container_only && topology_bound_cylinder_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierTopologyBoundCylinders,
            format_args!(
                "Transferred {topology_bound_cylinder_count} model-space cylinder carrier(s) from \
             coaxial equal-radius circle and parallel line boundary carriers of a native face."
            ),
        );
    }

    if !container_only && first_instance_prototype_surface_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierFirstInstancePrototypes,
            format_args!(
                "Transferred {first_instance_prototype_surface_count} first-instance ND plane, \
             cylinder, cone, torus, or interpolation-spline carrier(s) from complete named \
             parameters."
            ),
        );
    }

    if !container_only && paired_envelope_sphere_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierPairedEnvelopeSpheres,
            format_args!(
                "Transferred {paired_envelope_sphere_count} sphere carrier(s) from complementary \
             five-coordinate type-26 hemisphere envelopes and their shared zero-major-radius \
             prototype."
            ),
        );
    }

    if !container_only && positional_torus_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierPositionalTori,
            format_args!(
                "Transferred {positional_torus_count} exact positional torus carrier(s) from \
             complete local-system, radius, and five-coordinate envelope bodies."
            ),
        );
    }

    if !container_only && positional_cylinder_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierPositionalCylinders,
            format_args!(
                "Transferred {positional_cylinder_count} exact positional cylinder carrier(s) \
             from complete per-instance parameter bodies."
            ),
        );
    }

    if !container_only && positional_cone_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierPositionalCones,
            format_args!(
                "Transferred {positional_cone_count} exact positional cone carrier(s) from \
             complete support-apex or planar-envelope bodies."
            ),
        );
    }

    if !container_only && positional_line_extrusion_plane_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierLineExtrusionPlanes,
            format_args!(
                "Transferred {positional_line_extrusion_plane_count} unbound straight positional \
             surface-of-extrusion carrier(s) from complete sweep-direction and directrix \
             frames."
            ),
        );
    }

    if !container_only && tabulated_cylinder_spline_extrusion_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierTabulatedCylinderExtrusions,
            format_args!(
                "Transferred {tabulated_cylinder_spline_extrusion_count} tabulated-cylinder \
             cubic spline extrusion carrier(s) from uniquely matched directrix and frame spans."
            ),
        );
    }

    if !container_only && !scan.planes.datums.is_empty() {
        push_report_loss(
            losses,
            CreoLossCode::CarrierDatumPlanes,
            format_args!(
            "Transferred {} exact model-space construction datum plane carrier(s) from ActDatums; \
             these are unbounded reference planes, not model B-rep faces.",
            scan.planes.datums.len()
        ),
        );
    }

    if !container_only && !scan.references.lines.is_empty() {
        push_report_loss(
            losses,
            CreoLossCode::CarrierReferenceLines,
            format_args!(
                "Transferred {} finite model-space reference line carrier(s) from MdlRefInfo; \
             their byte-exact endpoints remain attached as native line records.",
                scan.references.lines.len()
            ),
        );
    }

    if !container_only && !scan.references.circles.is_empty() {
        push_report_loss(
            losses,
            CreoLossCode::CarrierReferenceCircles,
            format_args!(
                "Transferred {} circular reference carrier(s) from MdlRefInfo rows whose \
             stored center, radius, and endpoints satisfy the circle equation; \
             byte-exact endpoints remain attached as native circle records.",
                scan.references.circles.len()
            ),
        );
    }

    if !container_only && !scan.references.ellipses.is_empty() {
        push_report_loss(
            losses,
            CreoLossCode::CarrierReferenceEllipses,
            format_args!(
                "Transferred {} elliptical reference carrier(s) from MdlRefInfo conic rows \
             whose frame, coefficient radii, and antipodal endpoints satisfy one \
             ellipse equation; the source conic records remain byte-exact native records.",
                scan.references.ellipses.len()
            ),
        );
    }

    let topological_point_count = coverage_count(coverage, "transferred_topological_point_count");
    if !container_only && topological_point_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierTopologicalPoints,
            format_args!(
                "Transferred {topological_point_count} exact model-space point(s) for native \
             topological vertex orbits from unique placed-carrier intersections or \
             pcurve endpoint domains constrained by agreeing face maps and incident \
             analytic edge carriers."
            ),
        );
    }

    let native_topological_edge_count =
        coverage_count(coverage, "transferred_native_topological_edge_count");
    if !container_only && native_topological_edge_count != 0 {
        push_report_loss(losses, CreoLossCode::CarrierTopologicalEdges, format_args!(
            "Transferred {native_topological_edge_count} native topological edge(s) whose endpoint vertex orbits have exact model-space points."
        ));
    }

    let analytic_pcurve_carrier_count =
        coverage_count(coverage, "transferred_analytic_pcurve_carrier_count");
    if !container_only && analytic_pcurve_carrier_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierAnalyticPcurves,
            format_args!(
                "Transferred {analytic_pcurve_carrier_count} exact analytic carrier(s) by \
             mapping native linear pcurves through placed planar, cylindrical, conical, \
             spherical, or toroidal face charts."
            ),
        );
    }

    let extrusion_plane_boundary_curve_count =
        coverage_count(coverage, "transferred_extrusion_plane_boundary_curve_count");
    if !container_only && extrusion_plane_boundary_curve_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierExtrusionBoundaryCurves,
            format_args!(
                "Transferred {extrusion_plane_boundary_curve_count} exact NURBS boundary \
             carrier(s) where one tabulated-extrusion boundary lies in an adjacent plane \
             and every other control point lies strictly on one side."
            ),
        );
    }

    let extrusion_plane_section_generator_curve_count = coverage_count(
        coverage,
        "transferred_extrusion_plane_section_generator_curve_count",
    );
    if !container_only && extrusion_plane_section_generator_curve_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierExtrusionSectionGenerators,
            format_args!(
                "Transferred {extrusion_plane_section_generator_curve_count} exact NURBS \
             generator carrier(s) where an adjacent plane contains the sweep direction and \
             the cubic directrix has exactly one plane intersection."
            ),
        );
    }

    let shared_extrusion_generator_curve_count = coverage_count(
        coverage,
        "transferred_shared_extrusion_generator_curve_count",
    );
    if !container_only && shared_extrusion_generator_curve_count != 0 {
        push_report_loss(
            losses,
            CreoLossCode::CarrierSharedExtrusionGenerators,
            format_args!(
                "Transferred {shared_extrusion_generator_curve_count} exact shared NURBS \
             generator carrier(s) whose two tabulated-extrusion control nets meet on the \
             same linear boundary and lie strictly on opposite sides of a plane through it."
            ),
        );
    }

    let torus_coverage = torus_parameter_coverage(scan);
    if torus_coverage.radius_overrides != 0
        || torus_coverage.replayed_minor_radii != 0
        || torus_coverage.outline_extents != 0
        || torus_coverage.five_coordinate_envelopes != 0
        || torus_coverage.split_coordinate_envelopes != 0
    {
        push_report_loss(
            losses,
            CreoLossCode::CarrierTorusParameterRetention,
            format_args!(
                "Retained {} tagged type-26 radius override(s), {} prototype-minor-radius \
             replay(s), {} terminal outline extent(s), {} five-coordinate envelope(s), and \
             {} split-coordinate envelope(s). These row-local fields remain byte-exact native \
             data. Placement-complete paired sphere envelopes additionally transfer as \
             analytic carriers.",
                torus_coverage.radius_overrides,
                torus_coverage.replayed_minor_radii,
                torus_coverage.outline_extents,
                torus_coverage.five_coordinate_envelopes,
                torus_coverage.split_coordinate_envelopes,
            ),
        );
    }
}

/// The refusal for half-edge orbits past the one-based topological vertex
/// identifier width.
///
/// The note names the lane and the instance: `orbits` carries the seed
/// half-edge of every orbit that stated no vertex, and the first of them is
/// what a report reader needs to find the dropped orbit.
fn unstatable_vertex_orbit_note(orbits: &[crate::topology::HalfEdgeId]) -> Option<LossNote> {
    let first = orbits.first()?;
    let count = orbits.len();
    Some(
        CreoLossCode::TopologyVertexIdentifierUnstatable.note(format!(
            "{count} half-edge orbit(s) lie past the one-based topological vertex identifier \
                 width, so they state no vertex and their half-edges carry no incidence. The first \
                 is the orbit at half-edge curve {} side {}.",
            first.curve_id, first.side,
        )),
    )
}

pub(super) fn push_structural_layer_notes(losses: &mut Vec<LossNote>, scan: &ContainerScan) {
    struct CurveExpressionTransfer(usize);
    impl std::fmt::Display for CurveExpressionTransfer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            if self.0 == 0 {
                f.write_str(
                    "Curve-equation assignments transfer with their source, dependencies, and closed numeric \
                     and string operator and deterministic function values."
                )
            } else {
                write!(f,
                    "Admitted curve-equation assignments transfer with their source, dependencies, and \
                     closed numeric and string operator and deterministic function values. \
                     {} active curve-equation record(s) \
                     containing prohibited datum-curve constructs or unresolved simultaneous-solve \
                     control retain \
                     source and dependencies without solve-dependent assignment values or derived curves.",
                    self.0
                )
            }
        }
    }

    if let Some(note) = unstatable_vertex_orbit_note(&scan.topology.unstatable_vertex_orbits) {
        losses.push(note);
    }
    // Named prototype fields whose bounded scalar body the decoder refused.
    // The field bytes are retained opaque; the note states which record and
    // field, and the slot and byte the refusal stands at.
    for refusal in scan
        .surfaces
        .prototype_field_refusals
        .iter()
        .chain(&scan.surfaces.nonvisible_prototype_field_refusals)
    {
        let code = if refusal.contains(crate::scalar::COMPACT_PLANE_ORIGIN_REFUSAL) {
            CreoLossCode::PlaneCompactFrameUnresolved
        } else {
            CreoLossCode::SurfacePrototypeFieldRetained
        };
        push_report_loss(losses, code, refusal);
    }

    // The specific undecoded PSB layers that gate per-instance geometry.
    push_report_loss(
        losses,
        CreoLossCode::GeometryInstanceCarriersGated,
        "Additional model-space carriers are gated by unresolved lane-specific scalar \
         prefixes, feature-local transform bindings, placement-incomplete or untagged \
         `0x26` torus/sphere variants, and the round/fillet feature evaluator. These gaps \
         prevent transfer of the remaining non-plane per-instance surfaces, curves, and \
         vertices.",
    );

    // Topology.
    push_report_loss(
        losses,
        CreoLossCode::TopologyIncompleteComponents,
        "Native curve half-edges and closed loops were decoded. Components with complete \
         solved boundaries and unique face orientations transfer as \
         body/region/shell/face/loop/coedge/edge/vertex graphs; multi-loop faces use \
         strict containment in a placed or boundary-proven plane. Remaining components \
         require face-instance partitioning, surface parameter bindings, curve geometry, \
         or vertex coordinates.",
    );

    let configuration_gap = match scan.framing.family_table.map(|record| record.pointer) {
        Some(crate::container::FamilyTablePointer::Null) => "",
        Some(crate::container::FamilyTablePointer::Entity(_)) => {
            ", configuration driver-table rows"
        }
        None => ", configuration presence",
    };
    let unevaluated_curve_expression_record_count = scan
        .curves
        .expressions
        .iter()
        .filter(|record| {
            !record.backup
                && (!record.prohibited_constructs.is_empty()
                    || record.solve_blocks.iter().any(|block| {
                        block
                            .unknowns
                            .iter()
                            .any(|unknown| unknown.solution.is_none())
                    })
                    || record.unresolved_solve_control)
        })
        .count();

    let curve_expression_transfer =
        CurveExpressionTransfer(unevaluated_curve_expression_record_count);

    // Features, history, materials.
    push_report_loss(
        losses,
        CreoLossCode::FeatureNeutralSemanticsIncomplete,
        format_args!(
            "Named feature operations and their decoded dependency/input tables transfer as typed \
         or native design records. {curve_expression_transfer} \
         Full neutral operation semantics\
         {configuration_gap}, graph, case-study, cabling, and cross-model relation functions, \
         materials, and display data \
         remain untransferred."
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::{push_brep_transfer_note, unstatable_vertex_orbit_note};
    use crate::decode::surfaces::brep::BrepTransferDiagnostics;
    use crate::topology::{HalfEdgeId, Side};

    #[test]
    fn brep_report_preserves_component_and_vertex_evidence() {
        let mut diagnostics = BrepTransferDiagnostics::default();
        diagnostics.candidate_face_count = 3;
        diagnostics.admitted_face_count = 1;
        diagnostics.emitted_face_count = 1;
        diagnostics.body_count_mismatch = true;
        diagnostics.legacy_body_ownership_ambiguous = true;
        diagnostics.empty_component_count = 2;
        diagnostics.admitted_component_count = 1;
        diagnostics.selected_body_count = Some(2);
        let losses = {
            let mut losses = Vec::new();
            push_brep_transfer_note(
                &mut losses,
                &diagnostics,
                &cadmpeg_ir::document::Topology::default(),
                4,
            )
            .expect("a rejected face id composes");
            losses
        };
        let message = &losses[0].message;
        assert!(message.contains(concat!(
            "Face admission considered 3 candidate(s): 1 passed, 1 emitted, ",
            "and 0 were rejected. First-failure rejection counts are: none."
        )));
        assert!(message.contains(concat!(
            "Component admission gate: 1 admitted component(s), selected body count 2; ",
            "selected body count mismatch, legacy body ownership ambiguous, ",
            "2 empty admitted component(s)."
        )));
        assert!(message.contains("Boundary evidence: 0 curve(s), 0 without a unique incidence pair, 0 with an unsolved endpoint vertex."));
        assert!(message.contains("0 solved. 4 PSB geometry section(s) were preserved"));
    }

    /// The admission gate withholds a face that reaches two curves. One of
    /// them has no solved carrier, and the finished document keeps it as an
    /// unknown carrier record. The charge of the face lists the other curve
    /// alone.
    #[test]
    fn a_withheld_face_lists_no_record_that_the_finished_document_keeps() {
        use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
        use cadmpeg_ir::ids::{CurveId, FaceId, Identity};
        let face = crate::identity::compose_checked::<FaceId>(&crate::identity::VISIBGEOM_FACE, 1)
            .expect("a face id composes");
        let [retained, withheld] = [10, 11].map(|curve| {
            crate::identity::compose_checked::<CurveId>(&crate::identity::VISIBGEOM_CURVE, curve)
                .expect("a curve id composes")
        });
        let mut diagnostics = BrepTransferDiagnostics::default();
        diagnostics.body_count_mismatch = true;
        diagnostics.gated_faces.insert(
            face.clone(),
            vec![
                Identity::from(retained.clone()),
                Identity::from(withheld.clone()),
            ],
        );
        let mut geometry = cadmpeg_ir::document::Topology::default();
        geometry.curves.push(Curve {
            id: retained,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            parameter_range: None,
            source_object: None,
        });
        let mut losses = Vec::new();
        push_brep_transfer_note(&mut losses, &diagnostics, &geometry, 0)
            .expect("the withheld face id composes");
        let charge = losses
            .iter()
            .find(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
            .expect("the withheld face is charged");
        assert_eq!(
            charge.message.split_whitespace().nth(1),
            Some(face.as_str()),
            "{}",
            charge.message
        );
        assert!(
            charge
                .message
                .contains(&format!("dropped=[{}]", withheld.as_str())),
            "{}",
            charge.message
        );
    }

    /// A refusal names the instance and the lane it happened in. The orbit
    /// that stated no vertex is named by its seed half-edge, so a report
    /// reader can find it; the count alone names nothing.
    #[test]
    fn an_unstatable_vertex_orbit_note_names_the_orbit() {
        assert!(unstatable_vertex_orbit_note(&[]).is_none());
        let note = {
            unstatable_vertex_orbit_note(&[
                HalfEdgeId {
                    curve_id: 4_100,
                    side: Side::One,
                },
                HalfEdgeId {
                    curve_id: 4_101,
                    side: Side::Zero,
                },
            ])
        }
        .expect("orbit report allocation admitted");
        assert!(
            note.message.contains("half-edge curve 4100 side 1"),
            "{}",
            note.message
        );
        assert!(
            note.message.starts_with("2 half-edge orbit(s)"),
            "{}",
            note.message
        );
    }

    fn counted(name: &'static str) -> cadmpeg_ir::report::decode::Coverage {
        let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
        coverage.record(cadmpeg_ir::report::decode::CoverageKey::new(name), 1);
        coverage
    }

    /// A transferred-carrier counter charges its summary code, and the same
    /// counter charges nothing for a container-only decode, which transfers no
    /// carrier.
    #[test]
    fn each_carrier_counter_charges_only_its_code() {
        use crate::loss::CreoLossCode;
        let scan = crate::test_support::empty_container_scan();
        let cases: &[(&'static str, CreoLossCode)] = &[
            (
                "transferred_topology_bound_plane_surface_count",
                CreoLossCode::CarrierTopologyBoundPlanes,
            ),
            (
                "transferred_topology_bound_cylinder_surface_count",
                CreoLossCode::CarrierTopologyBoundCylinders,
            ),
            (
                "transferred_first_instance_prototype_surface_count",
                CreoLossCode::CarrierFirstInstancePrototypes,
            ),
            (
                "transferred_paired_envelope_sphere_count",
                CreoLossCode::CarrierPairedEnvelopeSpheres,
            ),
            (
                "transferred_positional_torus_count",
                CreoLossCode::CarrierPositionalTori,
            ),
            (
                "transferred_positional_cylinder_count",
                CreoLossCode::CarrierPositionalCylinders,
            ),
            (
                "transferred_positional_cone_count",
                CreoLossCode::CarrierPositionalCones,
            ),
            (
                "transferred_positional_line_extrusion_plane_count",
                CreoLossCode::CarrierLineExtrusionPlanes,
            ),
            (
                "transferred_tabulated_cylinder_spline_extrusion_count",
                CreoLossCode::CarrierTabulatedCylinderExtrusions,
            ),
            (
                "transferred_topological_point_count",
                CreoLossCode::CarrierTopologicalPoints,
            ),
            (
                "transferred_native_topological_edge_count",
                CreoLossCode::CarrierTopologicalEdges,
            ),
            (
                "transferred_analytic_pcurve_carrier_count",
                CreoLossCode::CarrierAnalyticPcurves,
            ),
            (
                "transferred_extrusion_plane_boundary_curve_count",
                CreoLossCode::CarrierExtrusionBoundaryCurves,
            ),
            (
                "transferred_extrusion_plane_section_generator_curve_count",
                CreoLossCode::CarrierExtrusionSectionGenerators,
            ),
            (
                "transferred_shared_extrusion_generator_curve_count",
                CreoLossCode::CarrierSharedExtrusionGenerators,
            ),
        ];
        let mut none = Vec::new();
        super::push_carrier_transfer_notes(
            &mut none,
            &scan,
            &cadmpeg_ir::report::decode::Coverage::default(),
            false,
        );
        assert!(none.is_empty());
        for (counter, code) in cases {
            let mut losses = Vec::new();
            super::push_carrier_transfer_notes(&mut losses, &scan, &counted(counter), false);
            let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
            assert_eq!(codes, [code.kind()], "counter {counter}");
            let mut container_only = Vec::new();
            super::push_carrier_transfer_notes(&mut container_only, &scan, &counted(counter), true);
            assert!(container_only.is_empty(), "counter {counter}");
        }
    }

    /// Each legacy value counter charges its own code; an undefined
    /// type-10 continuation form is charged from the row count the caller
    /// passes.
    #[test]
    fn each_legacy_value_counter_charges_only_its_code() {
        use crate::loss::CreoLossCode;
        let cases: &[(&'static str, CreoLossCode)] = &[
            (
                "incomplete_legacy_object_array_count",
                CreoLossCode::LegacyObjectArrayIncomplete,
            ),
            (
                "unresolved_legacy_object_value_count",
                CreoLossCode::LegacyObjectPayloadUndefined,
            ),
            (
                "incomplete_legacy_string_array_count",
                CreoLossCode::LegacyStringArrayIncomplete,
            ),
            (
                "undecoded_legacy_string_encoding_count",
                CreoLossCode::LegacyStringEncodingRetained,
            ),
            (
                "conflicting_primitive_triangle_strip_representation_count",
                CreoLossCode::TriangleStripRepresentationConflict,
            ),
        ];
        let mut none = Vec::new();
        super::push_legacy_value_losses(
            &mut none,
            &cadmpeg_ir::report::decode::Coverage::default(),
            0,
        );
        assert!(none.is_empty());
        for (counter, code) in cases {
            let mut losses = Vec::new();
            super::push_legacy_value_losses(&mut losses, &counted(counter), 0);
            let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
            assert_eq!(codes, [code.kind()], "counter {counter}");
        }
        let mut losses = Vec::new();
        super::push_legacy_value_losses(
            &mut losses,
            &cadmpeg_ir::report::decode::Coverage::default(),
            2,
        );
        let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
        assert_eq!(
            codes,
            [CreoLossCode::LegacyStringContinuationUndefined.kind()]
        );
    }

    /// An extrusion body the transfer rejected is charged with its reason,
    /// and the body stays out of the neutral geometry.
    #[test]
    fn a_rejected_extrusion_body_charges_its_code() {
        let mut diagnostics = BrepTransferDiagnostics::default();
        let body = crate::identity::compose_checked::<cadmpeg_ir::ids::BodyId>(
            &crate::identity::VISIBGEOM_BODY,
            7,
        )
        .expect("a body id composes");
        diagnostics
            .rejected_extrusion_bodies
            .push((body.clone(), "shell admission failed".into()));
        let geometry = cadmpeg_ir::document::Topology::default();
        let mut losses = Vec::new();
        push_brep_transfer_note(&mut losses, &diagnostics, &geometry, 0).expect("note");
        let rejected: Vec<_> = losses
            .iter()
            .filter(|loss| loss.code == crate::loss::CreoLossCode::ExtrusionBodyRejected.kind())
            .collect();
        assert_eq!(rejected.len(), 1);
        assert!(rejected[0].message.contains(body.as_str()));
        assert!(rejected[0].message.contains("shell admission failed"));
        assert!(geometry.bodies.is_empty());
    }

    /// The structural-layer notes always state that the remaining instance
    /// carriers, incomplete components, and neutral feature semantics stay
    /// gated.
    #[test]
    fn structural_layer_notes_state_the_gated_layers() {
        use crate::loss::CreoLossCode;
        let scan = crate::test_support::empty_container_scan();
        let mut losses = Vec::new();
        super::push_structural_layer_notes(&mut losses, &scan);
        let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
        for code in [
            CreoLossCode::GeometryInstanceCarriersGated,
            CreoLossCode::TopologyIncompleteComponents,
            CreoLossCode::FeatureNeutralSemanticsIncomplete,
        ] {
            assert!(codes.contains(&code.kind()), "{code:?}");
        }
    }

    /// A decoded datum plane or reference entity charges its carrier summary
    /// from the scan rows themselves, and a container-only decode charges none.
    #[test]
    fn scan_rows_charge_their_carrier_summaries() {
        use crate::axis::Axis;
        use crate::datum::{DatumPlane, DatumPlaneRecord};
        use crate::loss::CreoLossCode;
        use crate::reference::{
            ReferenceCircle, ReferenceCircleCenter, ReferenceEllipse, ReferenceLine,
            ReferenceLineKind,
        };
        use cadmpeg_ir::scalar::PositiveLength;
        use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
        let point = |x: f64, y: f64, z: f64| {
            FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, y, z)).expect("finite point")
        };
        let radius = |value: f64| PositiveLength::new(value).expect("positive radius");

        let mut scan = crate::test_support::empty_container_scan();
        scan.planes.datums.push(
            DatumPlaneRecord::new(
                4,
                1,
                DatumPlane::new(Axis::Y, 0.0).expect("datum plane"),
                0.0,
                [[Some(2.0), Some(3.0)], [Some(-2.0), Some(-3.0)]],
                0,
            )
            .expect("datum plane record"),
        );
        scan.references.lines.push(
            ReferenceLine::try_new(
                ReferenceLineKind::Line,
                point(0.0, 0.0, 0.0),
                point(1.0, 0.0, 0.0),
                0,
            )
            .expect("reference line"),
        );
        scan.references.circles.push(
            ReferenceCircle::try_new(
                1,
                ReferenceCircleCenter::Diameter,
                radius(1.0),
                UnitVector3::Z_AXIS,
                [point(1.0, 0.0, 0.0), point(-1.0, 0.0, 0.0)],
                0,
            )
            .expect("reference circle"),
        );
        scan.references.ellipses.push(
            ReferenceEllipse::try_new(
                2,
                point(2.0, 2.0, 4.0),
                UnitVector3::Z_AXIS,
                UnitVector3::X_AXIS.reversed(),
                [radius(5.0), radius(2.0)],
                0,
            )
            .expect("reference ellipse"),
        );
        let mut losses = Vec::new();
        super::push_carrier_transfer_notes(
            &mut losses,
            &scan,
            &cadmpeg_ir::report::decode::Coverage::default(),
            false,
        );
        let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
        assert_eq!(
            codes,
            [
                CreoLossCode::CarrierDatumPlanes.kind(),
                CreoLossCode::CarrierReferenceLines.kind(),
                CreoLossCode::CarrierReferenceCircles.kind(),
                CreoLossCode::CarrierReferenceEllipses.kind(),
            ]
        );
        let mut container_only = Vec::new();
        super::push_carrier_transfer_notes(
            &mut container_only,
            &scan,
            &cadmpeg_ir::report::decode::Coverage::default(),
            true,
        );
        assert!(container_only.is_empty());
    }

    /// A refused prototype field stays an opaque retained field. The compact
    /// plane origin refusal charges its own code; every other refusal charges
    /// the retained-field code.
    #[test]
    fn prototype_field_refusals_charge_by_refusal_kind() {
        use crate::loss::CreoLossCode;
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces
            .prototype_field_refusals
            .push("named field refused its bounded scalar body".to_owned());
        scan.surfaces
            .nonvisible_prototype_field_refusals
            .push(crate::scalar::COMPACT_PLANE_ORIGIN_REFUSAL.to_owned());
        let mut losses = Vec::new();
        super::push_structural_layer_notes(&mut losses, &scan);
        let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
        for code in [
            CreoLossCode::SurfacePrototypeFieldRetained,
            CreoLossCode::PlaneCompactFrameUnresolved,
        ] {
            assert_eq!(
                codes.iter().filter(|found| **found == code.kind()).count(),
                1,
                "{code:?}"
            );
        }
    }

    /// A half-edge orbit past the vertex identifier width is charged from the
    /// scan and keeps no vertex.
    #[test]
    fn an_unstatable_orbit_in_the_scan_is_charged() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.topology.unstatable_vertex_orbits.push(HalfEdgeId {
            curve_id: 4_100,
            side: Side::One,
        });
        let mut losses = Vec::new();
        super::push_structural_layer_notes(&mut losses, &scan);
        let code = crate::loss::CreoLossCode::TopologyVertexIdentifierUnstatable.kind();
        assert_eq!(losses.iter().filter(|loss| loss.code == code).count(), 1);
    }
}
