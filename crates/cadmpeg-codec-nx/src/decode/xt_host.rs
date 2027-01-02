// SPDX-License-Identifier: Apache-2.0
//! The NX host hooks of the shared XT decode driver.
//!
//! NX keeps its container scan, dialect layers, native object model, active-body
//! selection policy, and loss vocabulary. This module holds the state those
//! phases share across one driver decode and implements [`XtHostHooks`] over it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, FaceId};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::queries::carrier_use::{drop_unused_carriers, CarrierArena};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::SourceMeta;
use cadmpeg_parasolid::xt::attribute::attribute_facts_with_primary;
use cadmpeg_parasolid::xt::driver::{XtHostHooks, XtSelection};
use cadmpeg_parasolid::xt::graph::ParsedStreams;
use cadmpeg_parasolid::xt::identity::{
    ParasolidAnnotationProfile, ParasolidIdentityProfile, XtIdentityKind, XtProfiles, XtScopeRole,
};
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::transfer::attribute::{
    attach_attributes, stream_attributes, StreamAttributes,
};
use cadmpeg_parasolid::xt::transfer::extras::extras_from_records;
use cadmpeg_parasolid::xt::transfer::group::{attach_groups, stream_groups, StreamGroups};
use cadmpeg_parasolid::xt::XtStream;

pub(super) const NX_PROFILES: XtProfiles<'static> = XtProfiles::new(
    &ParasolidIdentityProfile::new("nx"),
    &ParasolidAnnotationProfile,
);

use super::current_bodies::{RecordSelection, StatedColors};
use super::materials::{attach_materials, part_materials, PartMaterials};
use super::selection::{
    apply_preselected_active_body_selection, bodies_of_streams, body_preselection,
    has_plain_beside_partition_streams, model_record_colors, model_record_streams,
    rmfastload_allows_terminal_lineage, rmfastload_selected_bodies, rmfastload_stream_indices,
    select_active_body, select_terminal_feature_bodies, withhold_plain_history_images,
    MODEL_BODY_RECORD_SELECTOR, RMFASTLOAD_MEMBERSHIP_SELECTOR,
    TERMINAL_FEATURE_BODY_LINEAGE_SELECTOR,
};
use crate::loss::NxLossCode;
use crate::native::model::{
    extract_segment_lineage, terminal_feature_body_ids, NativeModel, SegmentLineage,
};
use crate::scan::Scan;

struct Preselection {
    selected: BTreeSet<BodyId>,
    source: &'static str,
}

pub(super) struct NxXtHost<'a, 'scan> {
    token: NativeToken,
    scan: &'a Scan<'scan>,
    dialects: &'a DialectLayers,
    admitted_entities: &'a mut u64,
    selection_losses: Vec<LossNote>,
    attach_losses: Vec<LossNote>,
    history: crate::native::operation::History,
    given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    native_model: Option<NativeModel>,
    terminal_lineage: Option<SegmentLineage>,
    body_node_ids: BTreeMap<BodyId, BTreeSet<u32>>,
    rmfastload_ids: Vec<u32>,
    preselection: Option<Preselection>,
    record_selection: Option<RecordSelection>,
    body_colors: BTreeMap<BodyId, Color>,
    face_colors: BTreeMap<FaceId, Option<Color>>,
    materials: Option<PartMaterials>,
    selection_applied: bool,
    pruned_streams: bool,
    carriers_unpruned: bool,
    attributes: Vec<StreamAttributes>,
    groups: Vec<StreamGroups>,
}

impl<'a, 'scan> NxXtHost<'a, 'scan> {
    pub(super) fn new(
        token: NativeToken,
        scan: &'a Scan<'scan>,
        dialects: &'a DialectLayers,
        admitted_entities: &'a mut u64,
    ) -> Self {
        Self {
            token,
            scan,
            dialects,
            admitted_entities,
            selection_losses: Vec::new(),
            attach_losses: Vec::new(),
            history: crate::native::operation::History::default(),
            given_up: Vec::new(),
            native_model: None,
            terminal_lineage: None,
            body_node_ids: BTreeMap::new(),
            rmfastload_ids: Vec::new(),
            preselection: None,
            record_selection: None,
            body_colors: BTreeMap::new(),
            face_colors: BTreeMap::new(),
            materials: None,
            selection_applied: false,
            pruned_streams: false,
            carriers_unpruned: false,
            attributes: Vec::new(),
            groups: Vec::new(),
        }
    }

    pub(super) fn native_model(&self) -> Option<&NativeModel> {
        self.native_model.as_ref()
    }

    pub(super) fn selection_applied(&self) -> bool {
        self.selection_applied
    }

    pub(super) fn take_selection_losses(&mut self) -> Vec<LossNote> {
        std::mem::take(&mut self.selection_losses)
    }

    pub(super) fn take_attach_losses(&mut self) -> Vec<LossNote> {
        std::mem::take(&mut self.attach_losses)
    }

    pub(super) fn take_history(&mut self) -> crate::native::operation::History {
        std::mem::take(&mut self.history)
    }

    pub(super) fn take_given_up(&mut self) -> Vec<cadmpeg_ir::unknown::part::GivenUpPart> {
        std::mem::take(&mut self.given_up)
    }

    /// Names the bodies and faces to which the model section gives a color.
    fn name_colored(&mut self, parsed: &ParsedStreams<'_>) -> Result<(), CodecError> {
        let Some(StatedColors {
            bodies,
            faces,
            mut unresolved,
        }) = model_record_colors(&self.scan.container, &self.scan.streams)
        else {
            return Ok(());
        };
        let identity = NX_PROFILES.identity;
        let mut placed = BTreeSet::new();
        for (ordinal, stream) in parsed.iter() {
            let scope = identity.scope(XtScopeRole::Stream(ordinal))?;
            if let Some(color) = bodies.get(&ordinal) {
                let kind = identity.kind(XtIdentityKind::Body);
                for body in stream.graph.of_kind(NodeKind::Body) {
                    self.body_colors
                        .insert(scope.id_from_display_kind(kind, body.xmt())?, *color);
                }
            }
            let kind = identity.kind(XtIdentityKind::Face);
            for face in stream.graph.of_kind(NodeKind::Face) {
                let name = face.node_id().map(|id| (ordinal, id));
                if let Some((name, color)) = name.and_then(|name| faces.get_key_value(&name)) {
                    placed.insert(*name);
                    self.face_colors
                        .insert(scope.id_from_display_kind(kind, face.xmt())?, *color);
                }
            }
        }
        // The records whose face no stream holds.
        let unplaced = faces
            .iter()
            .filter(|(name, color)| color.is_some() && !placed.contains(*name))
            .count();
        unresolved = unresolved
            .checked_add(unplaced)
            .ok_or_else(|| CodecError::malformed("NX unresolved display color count overflow"))?;
        if unresolved != 0 {
            self.attach_losses
                .push(NxLossCode::DisplayColorUnresolved.note(format!(
                "The colors of {unresolved} body or face record(s) are not decoded or name no face. These bodies and faces keep no color from the records."
            )));
        }
        Ok(())
    }

    fn attach_xt_attributes(
        &mut self,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
    ) -> Result<(), CodecError> {
        let mut live = BTreeSet::new();
        for stream in &self.attributes {
            let scope = NX_PROFILES
                .identity
                .scope(XtScopeRole::Stream(stream.ordinal))?;
            let prefix = format!("{}:", scope.prefix());
            if ir
                .geometry
                .bodies
                .iter()
                .any(|body| body.id.as_str().starts_with(&prefix))
            {
                live.insert(stream.ordinal);
            }
        }
        let (groups, withheld_groups): (Vec<_>, Vec<_>) = if self.pruned_streams {
            std::mem::take(&mut self.groups)
                .into_iter()
                .partition(|stream| live.contains(&stream.ordinal))
        } else {
            (std::mem::take(&mut self.groups), Vec::new())
        };
        let labels: BTreeMap<usize, String> = live
            .iter()
            .copied()
            .chain(groups.iter().map(|stream| stream.ordinal))
            .map(|ordinal| (ordinal, format!("s{ordinal}")))
            .collect();
        let (attributes, withheld): (Vec<_>, Vec<_>) = std::mem::take(&mut self.attributes)
            .into_iter()
            .partition(|stream| live.contains(&stream.ordinal));
        let mut unresolved = attach_attributes(
            ir,
            annotations,
            NX_PROFILES,
            &labels,
            attributes,
            &BTreeMap::new(),
        )?;
        for stream in withheld {
            unresolved.extend(
                stream
                    .facts
                    .unresolved
                    .into_iter()
                    .map(|fact| (stream.ordinal, fact)),
            );
        }
        attach_groups(ir, NX_PROFILES, &labels, groups, &BTreeMap::new())?;
        self.attach_losses
            .extend(crate::loss::attribute_fact_losses(&unresolved));
        if !withheld_groups.is_empty() {
            self.attach_losses.push(NxLossCode::AttributeRecordUnresolved.note(format!(
                "Withheld Parasolid GROUP records from {} stream(s) whose bodies were pruned by active-body selection.",
                withheld_groups.len()
            )));
        }
        Ok(())
    }
}

/// Gives the named bodies and faces their colors, in place of a color that a
/// Parasolid attribute gives. The color of a face that has the color of its
/// body is on the body.
pub(super) fn attach_stated_colors(
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    bodies: &BTreeMap<BodyId, Color>,
    faces: &BTreeMap<FaceId, Option<Color>>,
) -> Result<(), CodecError> {
    for body in &mut ir.geometry.bodies {
        if let Some(color) = bodies.get(&body.id) {
            body.color = Some(*color);
            annotations.derived(&body.id, "color")?;
        }
    }
    for face in &mut ir.geometry.faces {
        if let Some(color) = faces.get(&face.id) {
            face.color = *color;
            if color.is_some() {
                annotations.derived(&face.id, "color")?;
            }
        }
    }
    Ok(())
}

impl XtHostHooks for NxXtHost<'_, '_> {
    fn select_streams(
        &mut self,
        ctx: &DecodeContext<'_>,
        _parsed: &ParsedStreams<'_>,
        body_node_ids: &BTreeMap<BodyId, BTreeSet<u32>>,
    ) -> Result<Option<XtSelection>, CodecError> {
        self.body_node_ids = body_node_ids.clone();
        self.rmfastload_ids = self
            .scan
            .container
            .rmfastload_object_id_table()
            .map(|(_, table)| table.object_ids.as_slice().to_vec())
            .unwrap_or_default();
        self.record_selection = model_record_streams(&self.scan.container, &self.scan.streams);
        if let Some(selection) = &self.record_selection {
            return Ok(Some(XtSelection {
                streams: selection.streams.clone(),
            }));
        }
        let rmfastload_selected = rmfastload_selected_bodies(body_node_ids, &self.rmfastload_ids);
        let allow_terminal_lineage =
            rmfastload_allows_terminal_lineage(body_node_ids.len(), &rmfastload_selected);
        let rmfastload_preselection = if body_node_ids.len() > 1
            && !rmfastload_selected.is_empty()
            && rmfastload_selected.len() < body_node_ids.len()
        {
            rmfastload_stream_indices(&rmfastload_selected)
                .map(|streams| (rmfastload_selected, streams, RMFASTLOAD_MEMBERSHIP_SELECTOR))
        } else {
            None
        };
        let terminal_lineage = if allow_terminal_lineage {
            Some(extract_segment_lineage(
                ctx,
                &self.scan.container,
                &self.scan.streams,
            )?)
        } else {
            None
        };
        let terminal_preselection = match terminal_lineage.as_ref() {
            Some(lineage) => {
                let emitted: BTreeSet<BodyId> = body_node_ids.keys().cloned().collect();
                terminal_feature_body_ids(&emitted, &lineage.bindings, &lineage.statuses)
                    .filter(|selected| selected.len() < body_node_ids.len())
                    .and_then(|selected| {
                        rmfastload_stream_indices(&selected).map(|streams| {
                            (selected, streams, TERMINAL_FEATURE_BODY_LINEAGE_SELECTOR)
                        })
                    })
            }
            None => None,
        };
        let preselection = body_preselection(
            rmfastload_preselection,
            terminal_preselection,
            has_plain_beside_partition_streams(
                self.scan.streams.iter().map(crate::parasolid::Stream::kind),
            ),
        );
        self.terminal_lineage = terminal_lineage;
        let streams = preselection.as_ref().map(|(_, streams, _)| streams.clone());
        self.preselection =
            preselection.map(|(selected, _streams, source)| Preselection { selected, source });
        Ok(streams.map(|streams| XtSelection { streams }))
    }

    fn source_meta(&mut self, parsed: &ParsedStreams<'_>) -> Result<SourceMeta, CodecError> {
        super::emit::source_meta(self.scan, self.dialects, Some(parsed))
    }

    fn admitted_entities(&mut self) -> (&mut u64, &'static str) {
        (self.admitted_entities, "admit NX entities")
    }

    fn extract_native(
        &mut self,
        ctx: &DecodeContext<'_>,
        parsed: &mut ParsedStreams<'_>,
    ) -> Result<(), CodecError> {
        let lineage = self.terminal_lineage.take();
        self.native_model = Some(NativeModel::extract(
            ctx,
            &self.scan.container,
            &self.scan.streams,
            parsed,
            lineage,
        )?);
        self.name_colored(parsed)?;
        self.materials = part_materials(&self.scan.container, &self.scan.streams)?;
        let mut precomputed_facts = self
            .native_model
            .as_mut()
            .map(NativeModel::take_attribute_facts)
            .unwrap_or_default()
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        for (ordinal, stream) in parsed.iter() {
            let facts = match precomputed_facts.remove(&ordinal) {
                Some(facts) => facts,
                None => attribute_facts_with_primary(stream.source, parsed.primary(ordinal))?,
            };
            self.attributes
                .push(stream_attributes(&stream.graph, ordinal, facts));
            let extras = parsed
                .primary(ordinal)
                .map(extras_from_records)
                .unwrap_or_default();
            if !extras.groups.is_empty() {
                self.groups
                    .push(stream_groups(&stream.graph, ordinal, &extras));
            }
        }
        Ok(())
    }

    fn apply_body_selection(&mut self, ir: &mut CadIr) -> Result<(), CodecError> {
        let (mut applied, membership_selection) = if let Some(selection) = &self.record_selection {
            let selected = bodies_of_streams(ir, &selection.streams);
            let applied = apply_preselected_active_body_selection(
                ir,
                &selected,
                MODEL_BODY_RECORD_SELECTOR,
                None,
            );
            let (records, images) = (selection.assumed_records, selection.unnamed_images);
            if records != 0 || images != 0 {
                self.selection_losses
                    .push(NxLossCode::BodyRecordStateAssumed.note(format!(
                        "The body records select the current bodies on assumed readings: {records} record(s) have a blank, disposition or body_kind value with an assumed meaning, and {images} body image(s) without a record are taken as historical or tool bodies. The streams remain retained source records."
                    )));
            }
            (applied, applied)
        } else if let Some(preselection) = &self.preselection {
            let selected_hits = preselection
                .selected
                .iter()
                .filter_map(|body| self.body_node_ids.get(body))
                .map(BTreeSet::len)
                .sum::<usize>();
            let applied = apply_preselected_active_body_selection(
                ir,
                &preselection.selected,
                preselection.source,
                Some(selected_hits),
            );
            (
                applied,
                applied && preselection.source == RMFASTLOAD_MEMBERSHIP_SELECTOR,
            )
        } else {
            let applied = select_active_body(ir, &self.body_node_ids, &self.rmfastload_ids);
            (applied, applied)
        };
        if !membership_selection {
            let withheld = withhold_plain_history_images(ir, &self.scan.streams);
            if withheld != 0 {
                self.pruned_streams = true;
                self.carriers_unpruned = true;
                self.selection_losses
                    .push(NxLossCode::PlainHistoryImagesWithheld.note(format!(
                        "Withheld {withheld} body image(s) of plain cached-body streams because the part also has partition-stream bodies and RMFastLoad membership selects no body. The plain streams remain retained source records."
                    )));
            }
        }
        if !applied {
            let model = self
                .native_model
                .as_ref()
                .ok_or_else(|| CodecError::malformed("NX native model is not extracted"))?;
            applied = select_terminal_feature_bodies(
                ir,
                &model.segments.body_bindings,
                &model.segments.body_lineage_statuses,
            );
        }
        self.selection_applied = applied;
        self.pruned_streams |= applied;
        self.carriers_unpruned |= applied;
        Ok(())
    }

    fn attach_native(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        annotations: &mut AnnotationBuilder,
        unknowns: &mut Vec<UnknownRecord>,
    ) -> Result<(), CodecError> {
        if std::mem::take(&mut self.carriers_unpruned) {
            let dropped = drop_unused_carriers(ctx, ir, &[], |_| true)?;
            let count = |arena| dropped.iter().filter(|c| c.arena == arena).count();
            let (surfaces, curves) = (count(CarrierArena::Surfaces), count(CarrierArena::Curves));
            let (proc_surfaces, proc_curves) = (
                count(CarrierArena::ProceduralSurfaces),
                count(CarrierArena::ProceduralCurves),
            );
            if surfaces != 0 || curves != 0 || proc_surfaces != 0 || proc_curves != 0 {
                self.attach_losses.push(
                    NxLossCode::GeometryCarrierNotTransferred.note(format!(
                        "{surfaces} surface carrier(s) and {curves} curve carrier(s) ({proc_surfaces} procedural surface(s), {proc_curves} procedural curve(s)) that no emitted face, edge, or construction references are not transferred."
                    )),
                );
            }
        }
        let Some(model) = self.native_model.as_ref() else {
            return Err(CodecError::malformed("NX native model is not extracted"));
        };
        let (history, given_up) = crate::native::attach_annotations(
            ctx,
            self.token,
            ir,
            (model, self.scan),
            annotations,
            unknowns,
            &mut self.attach_losses,
        )?;
        self.history = history;
        self.given_up.extend(given_up);
        self.attach_xt_attributes(ir, annotations)?;
        attach_stated_colors(ir, annotations, &self.body_colors, &self.face_colors)?;
        if let Some(materials) = &self.materials {
            attach_materials(ctx, ir, annotations, materials, &mut self.attach_losses)?;
        }
        Ok(())
    }

    fn retain_stream_data(
        &mut self,
        ctx: &DecodeContext<'_>,
        stream_index: usize,
        _stream: &XtStream<'_>,
        unknown: &mut UnknownRecord,
    ) -> Result<(), CodecError> {
        let stream = self.scan.streams.get(stream_index).ok_or_else(|| {
            CodecError::malformed("the XT driver names a stream the NX scan does not hold")
        })?;
        super::emit::retain_unknown_stream_data(ctx, stream, unknown)
    }
}

#[cfg(test)]
mod tests;
