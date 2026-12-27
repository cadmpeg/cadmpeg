// SPDX-License-Identifier: Apache-2.0
//! The sheets and views of a file's layouts, and the dimensions, texts,
//! leaders, and dots that lie on them or in model space.

use std::collections::BTreeSet;

use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationKey;
use cadmpeg_ir::drawings::Drawing;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::pmi::PmiDefinition;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart};
use cadmpeg_ir::Exactness;

use super::{
    commit_curve_tree, duplicate_userdata_count, CandidateError, CurveTreeSource, DecodeContext,
    ObjectReference,
};
use crate::chunks::FramingError;
use crate::dimensions;
use crate::loss::{Diagnostics, RhinoLossCode};
use crate::objects::ObjectDescriptor;
use crate::views::layouts::{self, Space};

pub(super) struct PendingDetail {
    source_order: usize,
    key: IdentityKey,
    space: Space,
    view_chunk: std::ops::Range<usize>,
    view: std::ops::Range<usize>,
    boundary: NurbsCurve,
    page_per_model_ratio: Option<PositiveReal>,
}

impl DecodeContext<'_> {
    pub(super) fn decode_detail(
        &mut self,
        source_order: usize,
        object: &ObjectDescriptor,
    ) -> Result<(), CodecError> {
        if self.instance_selection.is_some() {
            self.scan_warning(
                source_order,
                format_args!(
                    "definition-member detail retained because a view of a definition has no page"
                ),
            );
            return Ok(());
        }
        let identity = &object.identity;
        let space = Space::of(&object.attributes);
        let Some(scale) = self.layouts.scale(space, self.neutral_scale()) else {
            self.scan_unbound_unit_warning(source_order, "detail");
            return Ok(());
        };
        let detail = match crate::detail::decode(
            self.scan.data,
            object.class_data_range.clone(),
            self.archive(),
            scale,
        ) {
            Ok(detail) => detail,
            Err(crate::geometry_error::GeometryError::Codec(error)) => return Err(error),
            Err(error @ crate::geometry_error::GeometryError::UnsupportedVersion { .. }) => {
                self.scan_warning(source_order, format_args!("detail retained: {error}"));
                return Ok(());
            }
            Err(error) => {
                self.mark_failed(
                    source_order,
                    error.cause(),
                    format_args!("detail failed: {error}"),
                );
                return Ok(());
            }
        };
        let Some(key) = self.checked_object_key(identity, source_order) else {
            return Ok(());
        };
        let association = self.source_association(identity)?;
        let session = self.expand.ctx();
        let boundary = crate::curves::DecodedCurve::leaf(
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(detail.boundary.clone())),
            Diagnostics::new(),
        );
        let result = self.validate_candidate_fallible(|candidate, candidate_annotations| {
            commit_curve_tree(
                session,
                candidate,
                candidate_annotations,
                boundary,
                CurveTreeSource {
                    key: key.as_str(),
                    association: &association,
                    path: "detail-boundary",
                },
            )
        });
        match result {
            Ok(curve) => {
                for warning in detail.warnings {
                    self.scan_diagnostic(source_order, &warning);
                }
                self.append_link(source_order, curve.as_str())?;
                self.geometry_transferred = true;
                self.pending_details.push(PendingDetail {
                    source_order,
                    key,
                    space,
                    view_chunk: detail.view_chunk,
                    view: detail.view,
                    boundary: detail.boundary,
                    page_per_model_ratio: detail
                        .page_per_model_ratio
                        .and_then(|ratio| PositiveReal::new(ratio.get())),
                });
            }
            Err(CandidateError::Codec(error)) => return Err(error),
            Err(error) => {
                self.mark_failed(
                    source_order,
                    Cause::Undecoded,
                    format_args!("detail candidate rejected: {error}"),
                );
            }
        }
        Ok(())
    }

    pub(super) fn state_layouts(&mut self) -> Result<(), CodecError> {
        if !self.layouts.begin_stating() {
            return Ok(());
        }
        let ctx = self.expand.ctx();
        let mut details = Vec::new();
        for pending in std::mem::take(&mut self.pending_details) {
            let record = match self.read_detail_view(&pending) {
                Ok(record) => Some(record),
                Err(FramingError::Resource(limit)) => return Err(CodecError::ResourceLimit(limit)),
                Err(error) => {
                    self.scan_warning(
                        pending.source_order,
                        format_args!("the view state of the detail does not read: {error}"),
                    );
                    None
                }
            };
            details.push((pending, record));
        }
        self.views
            .store(ctx, self.token, self.session.document_mut()?)?;
        for (pending, record) in details {
            let Some(identity) = self.scan.objects[pending.source_order].identity() else {
                continue;
            };
            let object = layouts::DetailObject {
                key: pending.key,
                name: &identity.name,
                visible: identity.shown(),
                space: pending.space,
                boundary: &pending.boundary,
                page_per_model_ratio: pending.page_per_model_ratio,
            };
            let stated = layouts::detail(
                ctx,
                &object,
                record.map(|record| self.views.record(record)),
                &self.layouts,
            )?;
            if !self.state_drawing(&stated.drawing, stated.derived_scale)? {
                self.scan_warning(
                    pending.source_order,
                    format_args!("detail view rejected by IR validation"),
                );
                continue;
            }
            self.append_link(pending.source_order, stated.drawing.id.as_str())?;
            self.mark_decoded(pending.source_order);
            for what in &stated.unstated {
                self.unstated(pending.source_order, "detail view", what);
            }
            self.layouts
                .add_detail(pending.source_order, pending.space, &stated);
        }
        for sheet in self.layouts.sheets(ctx)? {
            if !self.state_drawing(&sheet, false)? {
                self.scan_warnings_for_class(
                    "layout",
                    format_args!("sheet {} rejected by IR validation", sheet.id),
                );
                self.layouts.remove_page(&sheet.id);
            }
        }
        Ok(())
    }

    fn read_detail_view(&mut self, pending: &PendingDetail) -> Result<usize, FramingError> {
        let scale = self
            .neutral_scale()
            .ok_or_else(|| FramingError::structural(pending.view.start, "no model unit"))?;
        self.views.read_detail(
            self.expand.ctx(),
            self.scan.data,
            (pending.view_chunk.clone(), pending.view.clone()),
            self.scan.archive,
            scale,
            pending.source_order,
        )
    }

    fn state_drawing(
        &mut self,
        drawing: &Drawing,
        derived_scale: bool,
    ) -> Result<bool, CodecError> {
        let key = AnnotationKey::from(&drawing.id);
        let result = self.validate_candidate_fallible(|candidate, annotations| {
            candidate.model.drawings.push(drawing.clone());
            if derived_scale {
                annotations
                    .field_exactness(key, "definition.scale", Exactness::Derived)
                    .map_err(|error| error.to_string())?;
            }
            Ok::<(), String>(())
        });
        match result {
            Ok(()) => Ok(true),
            Err(CandidateError::Codec(error)) => Err(error),
            Err(_) => Ok(false),
        }
    }

    fn unstated(&mut self, source_order: usize, kind: &str, what: &str) {
        self.report
            .typed_losses
            .push(RhinoLossCode::DrawingFactUnstated.note(format_args!(
                "the {kind} of object record {source_order} does not state {what}"
            )));
    }

    pub(super) fn decode_dimensions(&mut self) -> Result<(), CodecError> {
        if !self.archive().is_chunked() {
            return Ok(());
        }
        for source_order in 0..self.scan.objects.len() {
            let Some(object) = self.scan.objects[source_order].framed() else {
                continue;
            };
            if dimensions::supported_class(object.class_uuid) {
                self.decode_dimension(source_order, object)?;
            }
        }
        Ok(())
    }

    fn decode_dimension(
        &mut self,
        source_order: usize,
        object: &ObjectDescriptor,
    ) -> Result<(), CodecError> {
        if self.is_definition_member(object) {
            self.scan_warning(source_order, format_args!("definition-member dimension retained because annotation instance expansion is unsupported"));
            return Ok(());
        }
        let space = Space::of(&object.attributes);
        let Some(scale) = self.layouts.scale(space, self.neutral_scale()) else {
            self.scan_unbound_unit_warning(source_order, "dimension");
            return Ok(());
        };
        let identity = &object.identity;
        let Some(key) = self.checked_object_key(identity, source_order) else {
            return Ok(());
        };
        let mut dimension = match dimensions::decode(
            self.expand.ctx(),
            self.scan.data,
            object.class_uuid,
            object.class_data_range.clone(),
            scale,
            self.archive(),
        ) {
            Ok(dimension) => dimension,
            Err(FramingError::Resource(limit)) => {
                return Err(CodecError::ResourceLimit(limit));
            }
            Err(error) => {
                self.mark_failed(
                    source_order,
                    error.cause(),
                    format_args!("dimension retained: {error}"),
                );
                return Ok(());
            }
        };
        if matches!(
            object.class_uuid,
            dimensions::V5_LINEAR
                | dimensions::V5_ANGULAR
                | dimensions::V5_RADIAL
                | dimensions::V5_ORDINATE
        ) {
            for (class, label) in [
                (dimensions::V5_DIM_EXTRA, "dimension"),
                (dimensions::V5_ANGULAR_EXTRA, "angular dimension"),
            ] {
                let count = duplicate_userdata_count(&object.userdata, class);
                if count > 1 {
                    self.report.typed_losses.push(RhinoLossCode::DuplicateRecordResolved.note(format_args!(
                        "{label} object at offset {} has {count} matching userdata records; first serialized record wins",
                        object.range.start
                    )));
                }
            }
            if let Err(error) = dimensions::apply_userdata(
                self.scan.data,
                &object.userdata,
                self.archive(),
                scale,
                &mut dimension,
            ) {
                self.scan_warning(
                    source_order,
                    format_args!("dimension extension retained: {error}"),
                );
                return Ok(());
            }
        }
        let detail = match self.resolve_object(dimension.detail_measured) {
            ObjectReference::Resolved(order) => self.layouts.detail(order),
            ObjectReference::Missing | ObjectReference::Ambiguous => None,
        };
        let projected = dimensions::project(
            self.expand.ctx(),
            &dimension,
            &dimensions::Site {
                key: &key,
                name: &identity.name,
                visible: identity.shown(),
                record: self.session.unknowns()[source_order].id().as_str(),
                space,
                frame: self.layouts.frame(space, dimension.plane()),
                detail,
                one_unit: self.layouts.one_unit(self.neutral_scale()),
            },
        );
        let projected = match projected {
            Ok(projected) => projected,
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) => {
                self.scan_warning(source_order, format_args!("{error}"));
                return Ok(());
            }
        };
        if dimension.override_present {
            self.report
                .typed_losses
                .push(RhinoLossCode::DimensionOverrideDropped.note(format_args!(
                    "dimension object at offset {} has an unapplied style override",
                    dimension.source_range.start
                )));
        }
        let links = projected
            .annotations
            .iter()
            .map(|annotation| annotation.id.as_str().to_owned())
            .collect::<Vec<_>>();
        let derived = projected.derived_nominal.as_ref().map(AnnotationKey::from);
        let result = self.validate_candidate_fallible(|candidate, annotations| {
            candidate.model.pmi.extend(projected.annotations);
            if let Some(dimension) = derived {
                annotations
                    .field_exactness(dimension, "definition.nominal", Exactness::Derived)
                    .map_err(|error| error.to_string())?;
            }
            Ok::<(), String>(())
        });
        match result {
            Ok(()) => {
                self.append_links(source_order, &links)?;
                self.mark_decoded(source_order);
                if let Some(style) = dimension.style_reference() {
                    self.dimension_styles.push((source_order, style));
                }
                for (code, what) in projected.losses {
                    self.report.typed_losses.push(code.note(format_args!(
                        "the dimension of object record {source_order} does not state {what}"
                    )));
                }
            }
            Err(CandidateError::Codec(error)) => return Err(error),
            Err(error) => self.scan_warning(
                source_order,
                format_args!("dimension candidate rejected: {error}"),
            ),
        }
        Ok(())
    }

    /// Charges each dimension that names a style the installed dimension-style
    /// arena does not hold.
    pub(super) fn charge_unstored_dimension_styles(&mut self) -> Result<(), CodecError> {
        if self.dimension_styles.is_empty() {
            return Ok(());
        }
        let stored = self
            .session
            .document_mut()?
            .native
            .own_mut(self.token)
            .arenas()
            .get("dimension_styles")
            .into_iter()
            .flatten()
            .filter_map(|style| Some(style.field("source_uuid")?.as_str()?.to_owned()))
            .collect::<BTreeSet<_>>();
        for (source_order, style) in std::mem::take(&mut self.dimension_styles) {
            if !stored.contains(&style.to_string()) {
                self.report
                    .typed_losses
                    .push(RhinoLossCode::DimensionStyleUnresolved.note(format_args!(
                    "the dimension of object record {source_order} names dimension style {style}, which the document does not store"
                )));
            }
        }
        Ok(())
    }

    pub(super) fn state_annotations(&mut self) -> Result<Vec<GivenUpPart>, CodecError> {
        let ctx = self.expand.ctx();
        let installed = crate::annotations::install(
            ctx,
            self.token,
            self.scan,
            self.session.document_mut()?,
            &self.layouts,
        )?;
        self.report.typed_losses.extend(installed.losses);
        for note in installed.notes {
            let source_order = note.source_order;
            let Some(object) = self.scan.objects[source_order].framed() else {
                continue;
            };
            if self.is_definition_member(object) {
                self.scan_warning(source_order, format_args!("definition-member annotation retained because annotation instance expansion is unsupported"));
                continue;
            }
            let Some(key) = self.checked_object_key(&object.identity, source_order) else {
                continue;
            };
            let association = self.source_association(&object.identity)?;
            let mut links = vec![note.annotation.id.as_str().to_owned()];
            let mut annotation = note.annotation;
            let result = self.validate_candidate_fallible(|candidate, annotations| {
                if let Some(stroke) = note.stroke {
                    let curve = commit_curve_tree(
                        ctx,
                        candidate,
                        annotations,
                        crate::curves::DecodedCurve::leaf(
                            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(stroke)),
                            Diagnostics::new(),
                        ),
                        CurveTreeSource {
                            key: key.as_str(),
                            association: &association,
                            path: "stroke",
                        },
                    )?;
                    links.push(curve.as_str().to_owned());
                    if let PmiDefinition::Presentation(presentation) = &mut annotation.definition {
                        presentation.curves.push(curve);
                    }
                }
                candidate.model.pmi.push(annotation);
                Ok::<(), CandidateError>(())
            });
            match result {
                Ok(()) => {
                    self.append_links(source_order, &links)?;
                    self.mark_decoded(source_order);
                    for what in note.unstated {
                        self.unstated(source_order, "annotation", what);
                    }
                }
                Err(CandidateError::Codec(error)) => return Err(error),
                Err(error) => self.scan_warning(
                    source_order,
                    format_args!("annotation candidate rejected: {error}"),
                ),
            }
        }
        Ok(installed.given_up)
    }
}
