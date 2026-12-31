// SPDX-License-Identifier: Apache-2.0
//! Loss notes derived from coverage counters and undecoded PSB layers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::container::ContainerScan;
use crate::decode::surfaces::brep::{BrepTransferDiagnostics, FaceAdmissionRejection};
use crate::loss::CreoLossCode;
use crate::surface::PrototypeFieldRefusalCause;

use super::coverage::torus_parameter_coverage;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};
use cadmpeg_ir::SourceProvenance;
use std::collections::BTreeSet;

/// Names the active curve equations that keep their source without values.
pub(super) fn push_unevaluated_expression_losses(losses: &mut Vec<LossNote>, scan: &ContainerScan) {
    let [mut prohibited, mut constructs, mut unsolved, mut controls, mut replaced] =
        [const { Vec::new() }; 5];
    for record in scan
        .curves
        .expressions
        .iter()
        .filter(|record| !record.backup)
    {
        let id = record.entity_id;
        if !record.prohibited_constructs.is_empty() {
            prohibited.push(id.to_string());
        }
        for construct in &record.prohibited_constructs {
            constructs.push(format!("{id} ({construct})"));
        }
        for block in &record.solve_blocks {
            if block
                .unknowns
                .iter()
                .any(|unknown| unknown.solution.is_none())
            {
                let caps = block.work_caps.iter().map(|cap| format!(", {cap}"));
                let caps = caps.collect::<String>();
                unsolved.push(format!("{id} (byte {}{caps})", block.offset));
            }
        }
        if record.unresolved_solve_control {
            controls.push(id.to_string());
        }
        if record
            .lines
            .iter()
            .any(|line| line.text.contains(char::REPLACEMENT_CHARACTER))
        {
            replaced.push(id.to_string());
        }
    }
    for (code, text, names) in [
        (
            CreoLossCode::CurveExpressionProhibited,
            "Curve equations with prohibited datum-curve constructs keep their source and \
             dependencies without values or derived curves",
            prohibited,
        ),
        (
            CreoLossCode::CurveExpressionSolveUnresolved,
            "Simultaneous-solve blocks of these curve equations keep their equations and unknowns \
             without solved values or derived curves",
            unsolved,
        ),
        (
            CreoLossCode::CurveExpressionSolveControlUnresolved,
            "Simultaneous-solve control of these curve equations is malformed or incomplete; its \
             bounded source lines are not interpreted sequentially",
            controls,
        ),
        (
            CreoLossCode::CurveExpressionKindProhibited,
            "Prohibited datum-curve constructs of these curve equations are not evaluated",
            constructs,
        ),
        (
            CreoLossCode::CurveExpressionTextNotUnicode,
            "U+FFFD replaces the bytes that are not UTF-8 in the lines of these curve equations",
            replaced,
        ),
    ] {
        losses.extend(code.notes_naming(text, &names));
    }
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
            write!(f, "{}={} (sample faces: ", reason.names().label, count)?;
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

fn coverage_count(coverage: &cadmpeg_ir::report::decode::Coverage, key: &str) -> usize {
    coverage.get(key).copied().unwrap_or(0)
}

/// Names the legacy records and the triangle strips that keep their bytes without a full reading.
pub(super) fn push_partial_record_losses(losses: &mut Vec<LossNote>, scan: &ContainerScan) {
    use crate::legacy::{LegacyCode, ValueRecord};
    fn ids<'a, K: LegacyCode + 'a>(
        records: impl Iterator<Item = &'a ValueRecord<K>>,
    ) -> Vec<String> {
        records.map(|record| record.id().to_string()).collect()
    }
    if let Some(legacy) = scan.framing.layout.legacy_ascii() {
        let values = &legacy.persistence;
        let mut byte_strings = ids(values
            .type_3_values
            .rows
            .iter()
            .filter(|record| record.payload.undecoded_encoding_count() != 0));
        byte_strings.extend(ids(values
            .type_4_values
            .rows
            .iter()
            .filter(|record| record.payload.undecoded_encoding_count() != 0)));
        for (code, text, names) in [
            (
                CreoLossCode::LegacyByteStringEncodingRetained,
                "Legacy byte-string values retain exact source bytes because their character \
                 encoding is not UTF-8",
                byte_strings,
            ),
            (
                CreoLossCode::LegacyObjectArrayIncomplete,
                "Legacy object arrays have a direct element count that differs from their \
                 declared extents",
                ids(values.incomplete_object_arrays()),
            ),
            (
                CreoLossCode::LegacyObjectPayloadUndefined,
                "Legacy object rows use an undefined payload form",
                ids(values.unresolved_objects()),
            ),
            (
                CreoLossCode::LegacyStringArrayIncomplete,
                "Legacy string arrays have a direct element count that differs from their first \
                 extent",
                ids(values.incomplete_string_arrays()),
            ),
            (
                CreoLossCode::LegacyStringContinuationUndefined,
                "Rows of these legacy string arrays use an undefined continuation form",
                ids(values
                    .string_values
                    .iter()
                    .filter(|record| record.payload.unread_continuation_count() != 0)),
            ),
            (
                CreoLossCode::LegacyStringEncodingRetained,
                "Elements of these legacy string values retain exact source bytes because their \
                 character encoding is not UTF-8",
                ids(values
                    .string_values
                    .iter()
                    .filter(|record| record.payload.undecoded_encoding_count() != 0)),
            ),
        ] {
            losses.extend(code.notes_naming(text, &names));
        }
    }
    for (code, text, offsets) in [
        (
            CreoLossCode::TriangleStripRepresentationConflict,
            "Primitive triangle-strip records contain complete position representations that \
             disagree",
            &scan.primitives.conflicting_triangle_strips,
        ),
        (
            CreoLossCode::TriangleStripUnread,
            "Primitive triangle-strip records whose strip lengths or positions do not read",
            &scan.primitives.unread_triangle_strips,
        ),
    ] {
        let strips = offsets
            .iter()
            .map(|offset| format!("SolidPrimdata byte {offset}"))
            .collect::<Vec<_>>();
        losses.extend(code.notes_naming(text, &strips));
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
    scan: &ContainerScan,
    diagnostics: &BrepTransferDiagnostics,
    geometry: &cadmpeg_ir::brep::Topology,
    geometry_section_count: usize,
) -> Result<(), cadmpeg_core::CodecError> {
    let rejected = diagnostics
        .rejected_extrusion_bodies
        .iter()
        .map(|(body, reason)| format!("{body} ({reason})"))
        .collect::<Vec<_>>();
    losses.extend(
        CreoLossCode::ExtrusionBodyRejected
            .notes_naming("Extrusion bodies were not transferred", &rejected),
    );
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
        .checked_add(diagnostics.vertex_solve.carrier_no_valid_candidate_vertices)
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed("carrier no-candidate vertex count overflows")
        })?,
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

    if brep_has_gaps(diagnostics) {
        CreoLossCode::BrepTransferIncomplete.push(
            losses,
            format_args!(
                "General model B-rep transfer remains incomplete. Face admission considered {} \
             candidate(s): {} passed, {} emitted, and {} were rejected. First-failure rejection \
             counts are: {rejection_details}. Component admission gate: {component_gate}. \
             {vertex_evidence} {geometry_section_count} PSB geometry section(s) were preserved \
             verbatim as unknown records.",
                diagnostics.candidate_face_count,
                diagnostics.admitted_face_count,
                diagnostics.emitted_face_count,
                rejected_face_count,
            ),
        );
    } else if diagnostics.emitted_face_count == 0
        && scan
            .assembly
            .as_ref()
            .is_none_or(|components| components.members().is_empty())
        && scan.drawing.is_none()
    {
        if !scan.surfaces.rows.is_empty() {
            CreoLossCode::BrepTransferIncomplete.push(
                losses,
                format_args!(
                    "No B-rep face was emitted: {} typed surface row(s) were decoded without a \
                     usable boundary. {geometry_section_count} PSB geometry section(s) were \
                     preserved verbatim as unknown records.",
                    scan.surfaces.rows.len(),
                ),
            );
        } else if scan
            .framing
            .sections
            .iter()
            .any(|section| matches!(section.name(), "VisibGeom" | "NovisGeom"))
        {
            CreoLossCode::BrepTransferIncomplete.push(
                losses,
                format_args!(
                    "No B-rep face was emitted: no surface or curve rows were decoded from the \
                     geometry section(s) ({} layout, {} section(s)). {geometry_section_count} \
                     PSB geometry section(s) were preserved verbatim as unknown records.",
                    scan.framing.layout.token(),
                    scan.framing.sections.len(),
                ),
            );
        } else {
            CreoLossCode::BrepTransferIncomplete.push(
                losses,
                format_args!(
                    "No B-rep face was emitted: no geometry section was recognized in this \
                     container ({} layout, {} section(s)). {geometry_section_count} PSB geometry \
                     section(s) were preserved verbatim as unknown records.",
                    scan.framing.layout.token(),
                    scan.framing.sections.len(),
                ),
            );
        }
    }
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
    let held: BTreeSet<&str> = geometry.identities().collect();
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
) -> Result<(), cadmpeg_core::CodecError> {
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
        CreoLossCode::CarrierVisibGeomPlanes.push(
            losses,
            format_args!(
                "Transferred {transferred_plane_count} model-space plane carrier(s) from admitted \
             VisibGeom plane rows."
            ),
        );
    }

    if !container_only && topology_bound_plane_count != 0 {
        CreoLossCode::CarrierTopologyBoundPlanes.push(
            losses,
            format_args!(
                "Transferred {topology_bound_plane_count} model-space plane carrier(s) from \
             circle, ellipse, or line boundary carriers, coplanar NURBS control nets, or \
             three or more non-collinear solved boundary vertices of the same native face."
            ),
        );
    }

    if !container_only && topology_bound_cylinder_count != 0 {
        CreoLossCode::CarrierTopologyBoundCylinders.push(
            losses,
            format_args!(
                "Transferred {topology_bound_cylinder_count} model-space cylinder carrier(s) from \
             coaxial equal-radius circle and parallel line boundary carriers of a native face."
            ),
        );
    }

    if !container_only && first_instance_prototype_surface_count != 0 {
        CreoLossCode::CarrierFirstInstancePrototypes.push(
            losses,
            format_args!(
                "Transferred {first_instance_prototype_surface_count} first-instance ND plane, \
             cylinder, cone, torus, or interpolation-spline carrier(s) from complete named \
             parameters."
            ),
        );
    }

    if !container_only && paired_envelope_sphere_count != 0 {
        CreoLossCode::CarrierPairedEnvelopeSpheres.push(
            losses,
            format_args!(
                "Transferred {paired_envelope_sphere_count} sphere carrier(s) from complementary \
             five-coordinate type-26 hemisphere envelopes and their shared zero-major-radius \
             prototype."
            ),
        );
    }

    if !container_only && positional_torus_count != 0 {
        CreoLossCode::CarrierPositionalTori.push(
            losses,
            format_args!(
                "Transferred {positional_torus_count} exact positional torus carrier(s) from \
             complete local-system, radius, and five-coordinate envelope bodies."
            ),
        );
    }

    if !container_only && positional_cylinder_count != 0 {
        CreoLossCode::CarrierPositionalCylinders.push(
            losses,
            format_args!(
                "Transferred {positional_cylinder_count} exact positional cylinder carrier(s) \
             from complete per-instance parameter bodies."
            ),
        );
    }

    if !container_only && positional_cone_count != 0 {
        CreoLossCode::CarrierPositionalCones.push(
            losses,
            format_args!(
                "Transferred {positional_cone_count} exact positional cone carrier(s) from \
             complete local-system or planar-envelope bodies."
            ),
        );
    }

    if !container_only && positional_line_extrusion_plane_count != 0 {
        CreoLossCode::CarrierLineExtrusionPlanes.push(
            losses,
            format_args!(
                "Transferred {positional_line_extrusion_plane_count} unbound straight positional \
             surface-of-extrusion carrier(s) from complete sweep-direction and directrix \
             frames."
            ),
        );
    }

    if !container_only && tabulated_cylinder_spline_extrusion_count != 0 {
        CreoLossCode::CarrierTabulatedCylinderExtrusions.push(
            losses,
            format_args!(
                "Transferred {tabulated_cylinder_spline_extrusion_count} tabulated-cylinder \
             cubic spline extrusion carrier(s) from uniquely matched directrix and frame spans."
            ),
        );
    }

    if !container_only && !scan.planes.datums.is_empty() {
        CreoLossCode::CarrierDatumPlanes.push(
            losses,
            format_args!(
            "Transferred {} exact model-space construction datum plane carrier(s) from ActDatums; \
             these are unbounded reference planes, not model B-rep faces.",
            scan.planes.datums.len()
        ),
        );
    }

    if !container_only && !scan.references.lines.is_empty() {
        CreoLossCode::CarrierReferenceLines.push(
            losses,
            format_args!(
                "Transferred {} finite model-space reference line carrier(s) from MdlRefInfo; \
             their byte-exact endpoints remain attached as native line records.",
                scan.references.lines.len()
            ),
        );
    }

    if !container_only && !scan.references.circles.is_empty() {
        CreoLossCode::CarrierReferenceCircles.push(
            losses,
            format_args!(
                "Transferred {} circular reference carrier(s) from MdlRefInfo rows whose \
             stored center, radius, and endpoints satisfy the circle equation; \
             byte-exact endpoints remain attached as native circle records.",
                scan.references.circles.len()
            ),
        );
    }

    if !container_only && !scan.references.ellipses.is_empty() {
        CreoLossCode::CarrierReferenceEllipses.push(
            losses,
            format_args!(
                "Transferred {} elliptical reference carrier(s) from MdlRefInfo conic rows \
             whose frame, coefficient radii, and antipodal endpoints satisfy one \
             ellipse equation; the source conic records remain byte-exact native records.",
                scan.references.ellipses.len()
            ),
        );
    }

    let conics_without_curve = scan
        .references
        .conics
        .len()
        .checked_sub(scan.references.ellipses.len())
        .ok_or_else(|| {
            cadmpeg_core::CodecError::malformed(
                "transferred reference ellipse count exceeds source conic count",
            )
        })?;
    if !container_only && conics_without_curve != 0 {
        CreoLossCode::ReferenceConicWithoutCurve.push(
            losses,
            format_args!(
                "{conics_without_curve} MdlRefInfo conic row(s) give no curve: only an ellipse              whose frame, coefficients and end points agree transfers. The rows remain native records."
            ),
        );
    }

    let topological_point_count = coverage_count(coverage, "transferred_topological_point_count");
    if !container_only && topological_point_count != 0 {
        CreoLossCode::CarrierTopologicalPoints.push(
            losses,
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
        CreoLossCode::CarrierTopologicalEdges.push(losses, format_args!(
            "Transferred {native_topological_edge_count} native topological edge(s) whose endpoint vertex orbits have exact model-space points."
        ));
    }

    let analytic_pcurve_carrier_count =
        coverage_count(coverage, "transferred_analytic_pcurve_carrier_count");
    if !container_only && analytic_pcurve_carrier_count != 0 {
        CreoLossCode::CarrierAnalyticPcurves.push(
            losses,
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
        CreoLossCode::CarrierExtrusionBoundaryCurves.push(
            losses,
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
        CreoLossCode::CarrierExtrusionSectionGenerators.push(
            losses,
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
        CreoLossCode::CarrierSharedExtrusionGenerators.push(
            losses,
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
        CreoLossCode::CarrierTorusParameterRetention.push(
            losses,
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
    Ok(())
}

fn brep_has_gaps(diagnostics: &BrepTransferDiagnostics) -> bool {
    !diagnostics.face_rejection_diagnostics.is_empty()
        || !diagnostics.gated_faces.is_empty()
        || diagnostics.body_count_mismatch
        || diagnostics.legacy_body_ownership_ambiguous
        || diagnostics.empty_component_count != 0
        || diagnostics.candidate_face_count != diagnostics.emitted_face_count
        || !diagnostics.rejected_extrusion_bodies.is_empty()
}

fn vertex_solve_has_gaps(
    v: &crate::decode::analytic::vertices::TopologicalVertexSolveDiagnostics,
) -> bool {
    let p = &v.pcurve;
    v.topological_vertices > v.solved_vertices
        || v.carrier_ambiguous_candidate_vertices != 0
        || v.carrier_no_geometric_candidate_vertices != 0
        || v.carrier_no_valid_candidate_vertices != 0
        || v.pcurve_fixed_endpoint_conflicts != 0
        || v.pcurve_ambiguous_endpoint_vertices != 0
        || v.directed_endpoint_conflicts != 0
        || p.missing_surfaces != 0
        || p.unevaluable_paths != 0
        || p.unmapped_records != 0
        || p.inconsistent_records != 0
        || p.conflicting_curves != 0
}

pub(super) fn push_structural_layer_notes(
    losses: &mut Vec<LossNote>,
    scan: &ContainerScan,
    coverage: &cadmpeg_ir::report::decode::Coverage,
    brep_diagnostics: &BrepTransferDiagnostics,
) {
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

    let orbits = scan
        .topology
        .unstatable_vertex_orbits
        .iter()
        .map(|orbit| format!("curve {} side {}", orbit.curve_id, orbit.side))
        .collect::<Vec<_>>();
    losses.extend(
        CreoLossCode::TopologyVertexIdentifierUnstatable.notes_naming(
            "The vertex orbits that start at these half-edges lie past the one-based topological \
             vertex identifier width, so they state no vertex and their half-edges carry no \
             incidence",
            &orbits,
        ),
    );
    for refusal in scan
        .surfaces
        .prototype_field_refusals
        .iter()
        .chain(&scan.surfaces.nonvisible_prototype_field_refusals)
    {
        let code = match refusal.cause {
            PrototypeFieldRefusalCause::CompactPlane => CreoLossCode::PlaneCompactFrameUnresolved,
            PrototypeFieldRefusalCause::ScalarBody => CreoLossCode::SurfacePrototypeFieldRetained,
        };
        code.push(losses, &refusal.text);
    }

    let has_untransferred_carriers = coverage_count(
        coverage,
        crate::coverage::UNTRANSFERRED_VISIBLE_SURFACE_ROW_COUNT.as_str(),
    ) != 0
        || coverage_count(
            coverage,
            crate::coverage::UNTRANSFERRED_VISIBLE_CURVE_ROW_COUNT.as_str(),
        ) != 0
        || coverage_count(
            coverage,
            crate::coverage::AMBIGUOUS_VISIBLE_SURFACE_ROW_COUNT.as_str(),
        ) != 0
        || coverage_count(
            coverage,
            crate::coverage::AMBIGUOUS_VISIBLE_CURVE_ROW_COUNT.as_str(),
        ) != 0;
    if has_untransferred_carriers {
        CreoLossCode::GeometryInstanceCarriersGated.push(
            losses,
            "Additional model-space carriers are gated by unresolved lane-specific scalar \
             prefixes, feature-local transform bindings, placement-incomplete or untagged \
             `0x26` torus/sphere variants, and the round/fillet feature evaluator. These gaps \
             prevent transfer of the remaining non-plane per-instance surfaces, curves, and \
             vertices.",
        );
    }

    let has_topology = !scan.topology.loops.is_empty()
        || !scan.topology.half_edges.is_empty()
        || !scan.topology.vertices.is_empty()
        || !scan.topology.face_components.is_empty();
    let has_faceless_loop = scan.topology.loops.iter().any(|lp| lp.face_id().is_none());
    let has_surfaces_without_faces =
        !scan.surfaces.rows.is_empty() && brep_diagnostics.emitted_face_count == 0;
    let has_topology_gaps = brep_has_gaps(brep_diagnostics)
        || has_surfaces_without_faces
        || brep_diagnostics.boundary_curve_missing_incidence_count != 0
        || brep_diagnostics.boundary_curve_unsolved_vertex_count != 0
        || brep_diagnostics.legacy_nonvisible_face_reference_count != 0
        || has_faceless_loop
        || vertex_solve_has_gaps(&brep_diagnostics.vertex_solve)
        || scan.topology.face_components.len() > brep_diagnostics.admitted_component_count
        || (has_topology
            && brep_diagnostics.admitted_component_count == 0
            && brep_diagnostics.emitted_face_count == 0);
    if has_topology_gaps {
        CreoLossCode::TopologyIncompleteComponents.push(
            losses,
            "Native curve half-edges and closed loops were decoded. Components with complete \
             solved boundaries and unique face orientations transfer as \
             body/region/shell/face/loop/coedge/edge/vertex graphs; multi-loop faces use \
             strict containment in a placed or boundary-proven plane. Remaining components \
             require face-instance partitioning, surface parameter bindings, curve geometry, \
             or vertex coordinates.",
        );
    }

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

    let has_feature_gaps = !scan.features.ids.is_empty()
        || !scan.features.operations.is_empty()
        || !scan.features.rows.is_empty()
        || !scan.features.definitions.is_empty()
        || unevaluated_curve_expression_record_count != 0
        || matches!(
            scan.framing.family_table.map(|record| record.pointer),
            Some(crate::container::FamilyTablePointer::Entity(_))
        );
    if has_feature_gaps {
        let curve_expression_transfer =
            CurveExpressionTransfer(unevaluated_curve_expression_record_count);

        CreoLossCode::FeatureNeutralSemanticsIncomplete.push(
            losses,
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
}

#[cfg(test)]
mod tests {
    use super::push_brep_transfer_note;
    use crate::decode::surfaces::brep::BrepTransferDiagnostics;

    #[test]
    fn a_withheld_face_lists_no_point_or_curve_that_the_finished_document_keeps() {
        use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
        use cadmpeg_ir::ids::{CurveId, FaceId, Identity};
        let face = crate::identity::compose_checked::<FaceId>(&crate::identity::VISIBGEOM_FACE, 1)
            .expect("a face id composes");
        let [retained, withheld] = [10, 11].map(|curve| {
            crate::identity::compose_checked::<CurveId>(&crate::identity::VISIBGEOM_CURVE, curve)
                .expect("a curve id composes")
        });
        let point = cadmpeg_ir::ids::PointId::mint("creo:visibgeom:point#10").expect("a point id");
        let mut diagnostics = BrepTransferDiagnostics {
            body_count_mismatch: true,
            ..BrepTransferDiagnostics::default()
        };
        diagnostics.gated_faces.insert(
            face.clone(),
            vec![
                Identity::from(retained.clone()),
                Identity::from(withheld.clone()),
                Identity::from(point.clone()),
            ],
        );
        let mut geometry = cadmpeg_ir::brep::Topology::default();
        geometry.points.push(cadmpeg_ir::topology::Point::new(
            point,
            cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
                .expect("finite"),
            None,
        ));
        geometry.curves.push(Curve::new(
            retained,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
        ));
        let scan = crate::test_support::empty_container_scan();
        let mut losses = Vec::new();
        push_brep_transfer_note(&mut losses, &scan, &diagnostics, &geometry, 0)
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

    fn counted(name: &'static str) -> cadmpeg_ir::report::decode::Coverage {
        let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
        coverage.record(cadmpeg_ir::report::decode::CoverageKey::new(name), 1);
        coverage
    }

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
        )
        .expect("carrier transfer notes");
        assert!(none.is_empty());
        for (counter, code) in cases {
            let mut losses = Vec::new();
            super::push_carrier_transfer_notes(&mut losses, &scan, &counted(counter), false)
                .expect("carrier transfer notes");
            let codes: Vec<_> = losses.iter().map(|loss| loss.code.clone()).collect();
            assert_eq!(codes, [code.kind()], "counter {counter}");
            let mut container_only = Vec::new();
            super::push_carrier_transfer_notes(&mut container_only, &scan, &counted(counter), true)
                .expect("carrier transfer notes");
            assert!(container_only.is_empty(), "counter {counter}");
        }
    }

    #[test]
    fn inverted_conic_and_ellipse_counts_are_rejected() {
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::{FinitePoint3, PositiveLength, UnitVector3};

        let mut scan = crate::test_support::empty_container_scan();
        let ellipse = crate::reference::ReferenceEllipse::try_new(
            1,
            FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).expect("finite center"),
            UnitVector3::Z_AXIS,
            UnitVector3::X_AXIS,
            [
                PositiveLength::new(2.0).expect("major radius"),
                PositiveLength::new(1.0).expect("minor radius"),
            ],
            0,
        )
        .expect("reference ellipse");
        scan.references.ellipses.push(ellipse);
        let coverage = cadmpeg_ir::report::decode::Coverage::default();
        for container_only in [false, true] {
            let mut losses = Vec::new();
            let err =
                super::push_carrier_transfer_notes(&mut losses, &scan, &coverage, container_only)
                    .expect_err("inverted conic/ellipse counts must fail");
            assert!(
                err.to_string().contains("exceeds source conic count"),
                "{err}"
            );
        }
    }

    #[test]
    fn clean_brep_diagnostics_emit_no_incomplete_note() {
        let scan = crate::test_support::empty_container_scan();
        let diagnostics = BrepTransferDiagnostics {
            candidate_face_count: 1,
            admitted_face_count: 1,
            emitted_face_count: 1,
            ..BrepTransferDiagnostics::default()
        };
        let geometry = cadmpeg_ir::brep::Topology::default();
        let mut losses = Vec::new();
        push_brep_transfer_note(&mut losses, &scan, &diagnostics, &geometry, 0).expect("note");
        assert!(
            !losses
                .iter()
                .any(|loss| loss.code == crate::loss::CreoLossCode::BrepTransferIncomplete.kind()),
            "unexpected BrepTransferIncomplete on clean diagnostics: {losses:?}"
        );
    }

    #[test]
    fn surface_rows_without_topology_report_both_notes() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.rows.push(crate::test_support::surface_row(
            1,
            crate::surface::SurfaceKind::Plane,
            1,
            0,
        ));
        let diagnostics = BrepTransferDiagnostics::default();
        let geometry = cadmpeg_ir::brep::Topology::default();
        let coverage = cadmpeg_ir::report::decode::Coverage::default();
        let mut losses = Vec::new();
        push_brep_transfer_note(&mut losses, &scan, &diagnostics, &geometry, 0).expect("note");
        super::push_structural_layer_notes(&mut losses, &scan, &coverage, &diagnostics);
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::BrepTransferIncomplete.kind()
                    && loss.message.contains("without a usable boundary")
            }),
            "expected surface-without-boundary BrepTransferIncomplete: {losses:?}"
        );
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::TopologyIncompleteComponents.kind()
            }),
            "expected TopologyIncompleteComponents when surface rows have no face: {losses:?}"
        );
    }

    #[test]
    fn empty_part_reports_brep_incomplete_without_topology_incomplete() {
        let scan = crate::test_support::empty_container_scan();
        let diagnostics = BrepTransferDiagnostics::default();
        let geometry = cadmpeg_ir::brep::Topology::default();
        let coverage = cadmpeg_ir::report::decode::Coverage::default();
        let mut losses = Vec::new();
        push_brep_transfer_note(&mut losses, &scan, &diagnostics, &geometry, 0).expect("note");
        super::push_structural_layer_notes(&mut losses, &scan, &coverage, &diagnostics);
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::BrepTransferIncomplete.kind()
                    && loss.message.contains("no geometry section was recognized")
            }),
            "expected no-geometry-section BrepTransferIncomplete on empty part: {losses:?}"
        );
        assert!(
            !losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::TopologyIncompleteComponents.kind()
            }),
            "empty part without surface rows or topology must not emit TopologyIncompleteComponents: {losses:?}"
        );
    }

    #[test]
    fn assembly_with_components_reports_neither_no_face_note() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.assembly = Some(crate::assembly::Components::Table(
            crate::assembly::MemberTable {
                offset: 0,
                declared: 1,
                members: vec![crate::assembly::Member {
                    offset: 0,
                    id: 1,
                    kind: crate::assembly::MemberKind::Part,
                    name: "PART_A".to_owned(),
                    family_name: String::new(),
                    frame: None,
                    suppressed: None,
                    config_name: None,
                }],
                stop: None,
            },
        ));
        let diagnostics = BrepTransferDiagnostics::default();
        let geometry = cadmpeg_ir::brep::Topology::default();
        let coverage = cadmpeg_ir::report::decode::Coverage::default();
        let mut losses = Vec::new();
        push_brep_transfer_note(&mut losses, &scan, &diagnostics, &geometry, 0).expect("note");
        super::push_structural_layer_notes(&mut losses, &scan, &coverage, &diagnostics);
        assert!(
            !losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::BrepTransferIncomplete.kind()
                    || loss.code == crate::loss::CreoLossCode::TopologyIncompleteComponents.kind()
            }),
            "assembly with components must not emit no-face notes: {losses:?}"
        );
    }

    #[test]
    fn empty_scan_emits_no_structural_layer_losses() {
        let scan = crate::test_support::empty_container_scan();
        let coverage = cadmpeg_ir::report::decode::Coverage::default();
        let diagnostics = BrepTransferDiagnostics::default();
        let mut losses = Vec::new();
        super::push_structural_layer_notes(&mut losses, &scan, &coverage, &diagnostics);
        assert!(
            losses.is_empty(),
            "unexpected structural layer losses on empty scan: {losses:?}"
        );
    }

    #[test]
    fn complete_topology_transfer_emits_no_incomplete_components_note() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.topology.loops.push(crate::test_support::closed_loop(
            std::num::NonZeroU32::new(1),
            vec![crate::topology::HalfEdgeId {
                curve_id: 1,
                side: crate::topology::Side::Zero,
            }],
        ));
        let coverage = cadmpeg_ir::report::decode::Coverage::default();
        let complete = BrepTransferDiagnostics {
            admitted_component_count: 1,
            candidate_face_count: 1,
            admitted_face_count: 1,
            emitted_face_count: 1,
            ..BrepTransferDiagnostics::default()
        };
        let mut losses = Vec::new();
        super::push_structural_layer_notes(&mut losses, &scan, &coverage, &complete);
        assert!(
            !losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::TopologyIncompleteComponents.kind()
            }),
            "complete topology transfer should not emit TopologyIncompleteComponents: {losses:?}"
        );

        let mut incomplete = complete;
        incomplete.boundary_curve_unsolved_vertex_count = 1;
        let mut losses = Vec::new();
        super::push_structural_layer_notes(&mut losses, &scan, &coverage, &incomplete);
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::TopologyIncompleteComponents.kind()
            }),
            "unsolved boundary vertex should emit TopologyIncompleteComponents: {losses:?}"
        );
    }

    #[test]
    fn faceless_loop_emits_incomplete_components_note() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.topology.loops.push(crate::test_support::closed_loop(
            None,
            vec![crate::topology::HalfEdgeId {
                curve_id: 1,
                side: crate::topology::Side::Zero,
            }],
        ));
        let coverage = cadmpeg_ir::report::decode::Coverage::default();
        let diagnostics = BrepTransferDiagnostics {
            admitted_component_count: 1,
            candidate_face_count: 1,
            admitted_face_count: 1,
            emitted_face_count: 1,
            ..BrepTransferDiagnostics::default()
        };
        let mut losses = Vec::new();
        super::push_structural_layer_notes(&mut losses, &scan, &coverage, &diagnostics);
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::TopologyIncompleteComponents.kind()
            }),
            "loop without a face must emit TopologyIncompleteComponents: {losses:?}"
        );
    }

    #[test]
    fn non_neutral_face_reference_emits_incomplete_components_note() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.topology.loops.push(crate::test_support::closed_loop(
            std::num::NonZeroU32::new(1),
            vec![crate::topology::HalfEdgeId {
                curve_id: 1,
                side: crate::topology::Side::Zero,
            }],
        ));
        let coverage = cadmpeg_ir::report::decode::Coverage::default();
        let diagnostics = BrepTransferDiagnostics {
            admitted_component_count: 1,
            candidate_face_count: 1,
            admitted_face_count: 1,
            emitted_face_count: 1,
            legacy_nonvisible_face_reference_count: 1,
            ..BrepTransferDiagnostics::default()
        };
        let mut losses = Vec::new();
        super::push_structural_layer_notes(&mut losses, &scan, &coverage, &diagnostics);
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::TopologyIncompleteComponents.kind()
            }),
            "non-neutral face reference must emit TopologyIncompleteComponents: {losses:?}"
        );
    }

    #[test]
    fn vertex_solve_failure_without_boundary_curve_emits_incomplete_components_note() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.topology.loops.push(crate::test_support::closed_loop(
            std::num::NonZeroU32::new(1),
            vec![crate::topology::HalfEdgeId {
                curve_id: 1,
                side: crate::topology::Side::Zero,
            }],
        ));
        let coverage = cadmpeg_ir::report::decode::Coverage::default();
        let clean = || BrepTransferDiagnostics {
            admitted_component_count: 1,
            candidate_face_count: 1,
            admitted_face_count: 1,
            emitted_face_count: 1,
            ..BrepTransferDiagnostics::default()
        };

        let mut unsolved = clean();
        unsolved.vertex_solve.topological_vertices = 2;
        unsolved.vertex_solve.solved_vertices = 1;
        let mut losses = Vec::new();
        super::push_structural_layer_notes(&mut losses, &scan, &coverage, &unsolved);
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::TopologyIncompleteComponents.kind()
            }),
            "unsolved topological vertex must emit TopologyIncompleteComponents: {losses:?}"
        );

        let mut pcurve_conflict = clean();
        pcurve_conflict.vertex_solve.pcurve.conflicting_curves = 1;
        let mut losses = Vec::new();
        super::push_structural_layer_notes(&mut losses, &scan, &coverage, &pcurve_conflict);
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::TopologyIncompleteComponents.kind()
            }),
            "pcurve curve conflict must emit TopologyIncompleteComponents: {losses:?}"
        );
    }

    #[test]
    fn a_fully_typed_feature_history_reports_no_missing_feature_semantics() {
        let mut scan = crate::test_support::empty_container_scan();
        scan.features.ids.push(7);
        let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
        coverage.record(crate::coverage::TRANSFERRED_FEATURE_COUNT, 1_usize);
        coverage.record(crate::coverage::TRANSFERRED_TYPED_FEATURE_COUNT, 1_usize);
        let mut losses = Vec::new();
        super::push_structural_layer_notes(
            &mut losses,
            &scan,
            &coverage,
            &BrepTransferDiagnostics::default(),
        );
        assert!(
            !losses.iter().any(|loss| {
                loss.code == crate::loss::CreoLossCode::FeatureNeutralSemanticsIncomplete.kind()
            }),
            "{losses:?}"
        );
    }
}
