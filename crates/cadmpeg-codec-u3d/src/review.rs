// SPDX-License-Identifier: Apache-2.0
//! Explicit review-view comparison against an AP242 CADIR delivery and
//! decode-only capability reporting for U3D and 3D PDF.
//!
//! Associations are established solely from caller-supplied explicit object
//! and occurrence ID mappings. Matching file names, part labels, camera display
//! names, callout text, or spatial proximity never create or reattach links.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::loss::U3dLossCode;
use cadmpeg_pdf::{Pdf3dAnnotation, Pdf3dView, PdfCalloutAnnotation, StreamLinkStatus};

/// Declared read/write capability summary for the U3D and 3D PDF codec.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CodecCapabilities {
    pub(crate) format: &'static str,
    pub(crate) decode_exact_geometry: bool,
    pub(crate) decode_tessellation: bool,
    pub(crate) encode_lossless: bool,
}

/// Returns the current capability declaration for `cadmpeg-codec-u3d`.
pub(crate) const fn codec_capabilities() -> CodecCapabilities {
    CodecCapabilities {
        format: "u3d",
        decode_exact_geometry: false,
        decode_tessellation: true,
        encode_lossless: false,
    }
}

/// Explicitly refuses unsupported lossless write requests for U3D / 3D PDF.
pub(crate) fn refuse_lossless_write(target: &str) -> Result<(), CodecError> {
    let caps = codec_capabilities();
    if !caps.encode_lossless {
        return Err(CodecError::NotImplemented(format!(
            "lossless write to `{target}` is refused: `{}` is currently decode-only (no lossless encoder)",
            caps.format
        )));
    }
    Ok(())
}

/// Expected cutting-plane location and normal (in millimeters).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ClipPlaneExpectation {
    pub(crate) origin_mm: [f64; 3],
    pub(crate) normal: [f64; 3],
}

/// Explicit binding between one review PDF view/node/callout and one CADIR
/// delivery occurrence.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExplicitOccurrenceMapping {
    pub(crate) review_doc_id: String,
    pub(crate) review_revision: String,
    pub(crate) annotation_obj: (u32, u32),
    pub(crate) stream_obj: (u32, u32),
    pub(crate) view_obj: (u32, u32),
    pub(crate) node_name: String,
    pub(crate) callout_obj: Option<(u32, u32)>,
    pub(crate) target_definition_id: ProductDefinitionId,
    pub(crate) target_occurrence_id: OccurrenceId,
    pub(crate) expected_position_mm: [f64; 3],
    pub(crate) expected_visibility: bool,
    pub(crate) expected_clip_plane: Option<ClipPlaneExpectation>,
}

/// Snapshot of a decoded AP242 delivery CADIR document for review comparison.
#[derive(Debug, Clone)]
pub(crate) struct DeliverySnapshot {
    pub(crate) revision: String,
    pub(crate) units_mm: bool,
    pub(crate) has_exact_geometry: bool,
    pub(crate) occurrences: BTreeMap<OccurrenceId, DeliveryOccurrence>,
}

/// Per-occurrence state extracted from a delivery CADIR document.
#[derive(Debug, Clone)]
pub(crate) struct DeliveryOccurrence {
    pub(crate) prototype: ProductDefinitionId,
    pub(crate) position_mm: Option<[f64; 3]>,
    pub(crate) visible: Option<bool>,
    pub(crate) has_semantic_pmi: bool,
}

impl DeliverySnapshot {
    /// Captures the delivery state directly from a decoded [`CadIr`].
    pub(crate) fn from_cadir(ir: &CadIr, revision: impl Into<String>, units_mm: bool) -> Self {
        let mut semantic_occs = BTreeMap::new();
        for pmi in &ir.model.pmi {
            for target in &pmi.targets {
                if let cadmpeg_ir::pmi::PmiTarget::Occurrence { occurrence } = &target.entity {
                    semantic_occs.insert(occurrence.clone(), true);
                }
                if let Some(path) = &target.path {
                    for step in &path.0 {
                        if let cadmpeg_ir::design::selection::StepRef::Occurrence(occ_id) =
                            &step.occurrence
                        {
                            semantic_occs.insert(occ_id.clone(), true);
                        }
                    }
                }
            }
        }
        let mut occurrences = BTreeMap::new();
        for occ in &ir.model.occurrences {
            let position_mm = occ.transform.map(|t| {
                let v = t.translation().get();
                [v.x, v.y, v.z]
            });
            occurrences.insert(
                occ.id.clone(),
                DeliveryOccurrence {
                    prototype: occ.prototype.clone(),
                    position_mm,
                    visible: occ.visible,
                    has_semantic_pmi: semantic_occs.contains_key(&occ.id),
                },
            );
        }
        Self {
            revision: revision.into(),
            units_mm,
            has_exact_geometry: !ir.geometry.bodies.is_empty(),
            occurrences,
        }
    }
}

/// Status of comparing a review PDF against a delivery CADIR document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ComparisonMode {
    /// No explicit mapping supplied: review and delivery stay independent.
    IndependentNoMapping,
    /// Explicit mapping(s) evaluated by persistent IDs only.
    ExplicitlyMapped,
}

/// Revision staleness notice when review and delivery revisions diverge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RevisionMismatch {
    pub(crate) review_doc_id: String,
    pub(crate) review_revision: String,
    pub(crate) delivery_revision: String,
}

/// Distinct semantic vs graphic classification for a callout attached to an
/// occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CalloutClassification {
    /// PDF callout is graphical only; creates no semantic PMI requirement.
    GraphicOnly {
        callout_obj: (u32, u32),
        contents: Option<String>,
    },
    /// Delivery occurrence carries semantic PMI independently of any graphic.
    DeliverySemanticPmi,
    /// Neither graphic callout nor semantic PMI present.
    None,
}

/// Explicit attachment state of a mapped occurrence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AttachmentState {
    /// Attached to the explicitly mapped occurrence ID.
    Attached,
    /// Detached because the mapped occurrence is absent or mismatched.
    Detached(String),
}

/// View, transform, visibility, and clipping check results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ViewMatchChecks {
    pub(crate) transform_matches: bool,
    pub(crate) visibility_matches: bool,
    pub(crate) clip_plane_matches: bool,
}

/// Per-mapping comparison outcome.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MappingOutcome {
    pub(crate) attachment: AttachmentState,
    pub(crate) checks: ViewMatchChecks,
    pub(crate) camera_present: bool,
    pub(crate) callout_classification: CalloutClassification,
    pub(crate) delivery_has_semantic_pmi: bool,
}

/// Result of comparing parsed review PDF structures against a delivery.
#[derive(Debug, Clone)]
pub(crate) struct ReviewComparison {
    pub(crate) mode: ComparisonMode,
    pub(crate) revision_mismatches: Vec<RevisionMismatch>,
    pub(crate) outcomes: Vec<MappingOutcome>,
    pub(crate) losses: Vec<LossNote>,
}

/// Compares parsed PDF 3D review data against an AP242 delivery snapshot using
/// explicit mappings only.
pub(crate) fn compare_review_with_delivery(
    annotations: &[Pdf3dAnnotation],
    views: &[Pdf3dView],
    callouts: &[PdfCalloutAnnotation],
    delivery: &DeliverySnapshot,
    mappings: &[ExplicitOccurrenceMapping],
    tolerance_mm: f64,
) -> ReviewComparison {
    let mut losses = Vec::new();
    if mappings.is_empty() {
        return ReviewComparison {
            mode: ComparisonMode::IndependentNoMapping,
            revision_mismatches: Vec::new(),
            outcomes: Vec::new(),
            losses,
        };
    }

    let annot_by_id: BTreeMap<(u32, u32), &Pdf3dAnnotation> =
        annotations.iter().map(|a| (a.object_id, a)).collect();
    let view_by_id: BTreeMap<(u32, u32), &Pdf3dView> =
        views.iter().map(|v| (v.object_id, v)).collect();
    let callout_by_id: BTreeMap<(u32, u32), &PdfCalloutAnnotation> =
        callouts.iter().map(|c| (c.object_id, c)).collect();

    let mut revision_mismatches = Vec::new();
    let mut outcomes = Vec::new();
    let caps = codec_capabilities();

    for mapping in mappings {
        if mapping.review_revision != delivery.revision {
            revision_mismatches.push(RevisionMismatch {
                review_doc_id: mapping.review_doc_id.clone(),
                review_revision: mapping.review_revision.clone(),
                delivery_revision: delivery.revision.clone(),
            });
        }

        // Report exact geometry loss separately whenever only mesh/graphic
        // transfers from U3D.
        let exact_geometry_missing = delivery.has_exact_geometry && !caps.decode_exact_geometry;
        if exact_geometry_missing {
            losses.push(U3dLossCode::ExactGeometryUnavailable.note(format!(
                "review document `{}` transfers mesh/graphic data only; exact B-rep geometry unavailable for delivery occurrence `{}`",
                mapping.review_doc_id, mapping.target_occurrence_id
            )));
        }

        let _stream_status = match annot_by_id.get(&mapping.annotation_obj) {
            Some(annot) => match &annot.stream_status {
                StreamLinkStatus::Readable(stream_id) if *stream_id == mapping.stream_obj => {
                    "readable-match".to_owned()
                }
                StreamLinkStatus::Readable(other) => {
                    format!(
                        "stream-mismatch (annotation owns obj {} {})",
                        other.0, other.1
                    )
                }
                other => other.label().to_owned(),
            },
            None => "annotation-missing".to_owned(),
        };

        let Some(deliv_occ) = delivery.occurrences.get(&mapping.target_occurrence_id) else {
            let reason = format!(
                "occurrence `{}` absent from delivery revision `{}`; refusing reattachment by name or proximity",
                mapping.target_occurrence_id, delivery.revision
            );
            losses.push(U3dLossCode::OccurrenceAssociationUnresolved.note(reason.clone()));
            outcomes.push(MappingOutcome {
                attachment: AttachmentState::Detached(reason),
                checks: ViewMatchChecks {
                    transform_matches: false,
                    visibility_matches: false,
                    clip_plane_matches: false,
                },
                camera_present: false,
                callout_classification: CalloutClassification::None,
                delivery_has_semantic_pmi: false,
            });
            continue;
        };

        if deliv_occ.prototype != mapping.target_definition_id {
            let reason = format!(
                "occurrence `{}` references definition `{}`, expected `{}`",
                mapping.target_occurrence_id, deliv_occ.prototype, mapping.target_definition_id
            );
            losses.push(U3dLossCode::OccurrenceAssociationUnresolved.note(reason.clone()));
            outcomes.push(MappingOutcome {
                attachment: AttachmentState::Detached(reason),
                checks: ViewMatchChecks {
                    transform_matches: false,
                    visibility_matches: false,
                    clip_plane_matches: false,
                },
                camera_present: false,
                callout_classification: CalloutClassification::None,
                delivery_has_semantic_pmi: deliv_occ.has_semantic_pmi,
            });
            continue;
        }

        let transform_matches = delivery.units_mm
            && deliv_occ.position_mm.is_some_and(|pos| {
                (0..3).all(|i| (pos[i] - mapping.expected_position_mm[i]).abs() <= tolerance_mm)
            });

        let (camera_present, visibility_matches, clip_plane_matches) =
            match view_by_id.get(&mapping.view_obj) {
                Some(view) => {
                    let camera_ok = view.to_view_camera().is_some();
                    let vis_ok = view
                        .nodes
                        .iter()
                        .find(|node| node.node_name.as_deref() == Some(mapping.node_name.as_str()))
                        .and_then(|node| node.visible)
                        .is_some_and(|vis| {
                            vis == mapping.expected_visibility
                                && deliv_occ.visible.is_none_or(|d| d == vis)
                        });
                    let clip_ok = match mapping.expected_clip_plane {
                        None => true,
                        Some(expected) => view.to_view_section().is_some_and(|section| {
                            section.planes.iter().any(|plane| {
                                let o = plane.origin.get();
                                let n = plane.normal.as_raw();
                                (o.x - expected.origin_mm[0]).abs() <= tolerance_mm
                                    && (o.y - expected.origin_mm[1]).abs() <= tolerance_mm
                                    && (o.z - expected.origin_mm[2]).abs() <= tolerance_mm
                                    && (n.x - expected.normal[0]).abs() <= 1.0e-5
                                    && (n.y - expected.normal[1]).abs() <= 1.0e-5
                                    && (n.z - expected.normal[2]).abs() <= 1.0e-5
                            })
                        }),
                    };
                    (camera_ok, vis_ok, clip_ok)
                }
                None => {
                    losses.push(U3dLossCode::PdfLinkUnresolved.note(format!(
                        "mapped view obj {} {} not present in review document `{}`",
                        mapping.view_obj.0, mapping.view_obj.1, mapping.review_doc_id
                    )));
                    (false, false, false)
                }
            };

        let callout_classification = if let Some(callout_id) = mapping.callout_obj {
            if let Some(callout) = callout_by_id.get(&callout_id) {
                losses.push(U3dLossCode::PmiSemanticsUnavailable.note(format!(
                    "review callout obj {} {} on occurrence `{}` is graphic-only and creates no semantic PMI requirement",
                    callout_id.0, callout_id.1, mapping.target_occurrence_id
                )));
                CalloutClassification::GraphicOnly {
                    callout_obj: callout_id,
                    contents: callout.contents.clone(),
                }
            } else {
                losses.push(U3dLossCode::PdfLinkUnresolved.note(format!(
                    "mapped callout obj {} {} not found in review document `{}`",
                    callout_id.0, callout_id.1, mapping.review_doc_id
                )));
                CalloutClassification::None
            }
        } else if deliv_occ.has_semantic_pmi {
            losses.push(U3dLossCode::PmiSemanticsUnavailable.note(format!(
                "delivery occurrence `{}` has semantic PMI not carried by the U3D review document",
                mapping.target_occurrence_id
            )));
            CalloutClassification::DeliverySemanticPmi
        } else {
            CalloutClassification::None
        };

        outcomes.push(MappingOutcome {
            attachment: AttachmentState::Attached,
            checks: ViewMatchChecks {
                transform_matches,
                visibility_matches,
                clip_plane_matches,
            },
            camera_present,
            callout_classification,
            delivery_has_semantic_pmi: deliv_occ.has_semantic_pmi,
        });
    }

    ReviewComparison {
        mode: ComparisonMode::ExplicitlyMapped,
        revision_mismatches,
        outcomes,
        losses,
    }
}
