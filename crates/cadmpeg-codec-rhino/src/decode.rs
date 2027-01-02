// SPDX-License-Identifier: Apache-2.0
//! Decode Rhino metadata and retain object records for later geometry phases.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::loss::Diagnostics;
use cadmpeg_check::checkpoint::ModelCheckpoint;
use cadmpeg_check::draft::{DraftAccounting, ModelDraft};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::text::write_separated;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::changes::projection::project_layer;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::arc_chart::{ArcChart, CoordinateArcs};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{
    Pcurve, PcurveGeometry, PcurveNurbs, PcurveNurbsPoles, WeightedPole2,
};
use cadmpeg_ir::geometry::placement::{placed_curve, placed_pcurve, placed_plane, placed_surface};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{IdentityKey, UnknownId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::{loss::LossNote, Severity};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector3};
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::topology::owners::surfaces_of_loops;
use cadmpeg_ir::topology::reversal::reverse_uses;
use cadmpeg_ir::topology::{
    radial_rings, Body, BodyKind, Coedge, Color, Edge, Face, Loop, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::unknown::part::{Cause, GivenUpPart};
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::SourceProvenance;
use cadmpeg_ir::{Exactness, SourceObjectAssociation};
use std::collections::{hash_map::Entry, BTreeMap, BTreeSet, HashMap, HashSet};
use std::convert::Infallible;
use std::num::NonZeroUsize;

fn instance_members_are_unique(members: &[crate::wire::Uuid]) -> bool {
    let unique_members = members.iter().collect::<BTreeSet<_>>();
    unique_members.len() == members.len()
}

use crate::chunks::ArchiveVersion;
use crate::class_wrapper::{userdata_records, UserdataSource};
use crate::container::Scan;
use crate::history::v11::{NativeObject, PendingNative};
use crate::loss::{PartError, RhinoLossCode};
use crate::mesh::MeshExpand;
use crate::objects::{ObjectDescriptor, ObjectRecord};
use crate::records::OpaqueRecord;
use crate::retention::{self, SourceRetention};
use crate::settings::MillimeterScale;
use crate::views::layouts::Layouts;

#[derive(Debug)]
pub(crate) enum CandidateError {
    Admission(String),
    Validation(String),
    Codec(cadmpeg_core::CodecError),
}

impl From<String> for CandidateError {
    fn from(message: String) -> Self {
        Self::Admission(message)
    }
}

impl From<cadmpeg_core::CodecError> for CandidateError {
    fn from(error: cadmpeg_core::CodecError) -> Self {
        Self::Codec(error)
    }
}

impl From<crate::geometry_error::GeometryError> for CandidateError {
    fn from(error: crate::geometry_error::GeometryError) -> Self {
        match error.unless_limit() {
            Err(error) => Self::Codec(error),
            Ok(error) => Self::Admission(error.to_string()),
        }
    }
}

impl From<CandidateError> for CodecError {
    fn from(error: CandidateError) -> Self {
        match error {
            CandidateError::Codec(error) => error,
            CandidateError::Admission(message) | CandidateError::Validation(message) => {
                Self::malformed(message)
            }
        }
    }
}

#[derive(Debug)]
enum ReferenceFailure {
    Semantic(String),
    GivenUp,
    Codec(cadmpeg_core::CodecError),
}

impl From<String> for ReferenceFailure {
    fn from(message: String) -> Self {
        Self::Semantic(message)
    }
}

impl From<cadmpeg_core::CodecError> for ReferenceFailure {
    fn from(error: cadmpeg_core::CodecError) -> Self {
        Self::Codec(error)
    }
}

impl std::fmt::Display for ReferenceFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Semantic(message) => formatter.write_str(message),
            Self::GivenUp => formatter.write_str("the reference payload does not parse"),
            Self::Codec(error) => error.fmt(formatter),
        }
    }
}

impl std::fmt::Display for CandidateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Admission(message) | Self::Validation(message) => formatter.write_str(message),
            Self::Codec(error) => error.fmt(formatter),
        }
    }
}

#[derive(Debug)]
struct ClassOutcome<'a> {
    decoded: usize,
    retained: usize,
    native: Option<(RhinoLossCode, NonZeroUsize)>,
    attribute_degraded: usize,
    failed_framed: Vec<(usize, Failure)>,
    first_object: &'a ObjectRecord,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ObjectReference {
    Resolved(usize),
    Missing,
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum GeometryOutcome {
    NativeRetained(RhinoLossCode),
    Decoded,
    Failed(Failure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Failure {
    cause: Cause,
    reason: String,
}

/// A warning of the decode phases, in the form the report gives it.
#[derive(Clone, Debug)]
enum PhaseWarning {
    /// The report states the loss as it is.
    Loss {
        code: RhinoLossCode,
        message: String,
    },
    /// The report states one loss for each family.
    Grouped { family: String, detail: String },
}

#[derive(Clone, Debug, Default)]
struct ReportBuckets {
    phase_warnings: Vec<PhaseWarning>,
    phase_losses: Vec<LossNote>,
    typed_losses: Vec<LossNote>,
}

#[derive(Debug, Clone, Copy)]
struct ReportCheckpoint {
    phase_warnings: usize,
    phase_losses: usize,
    typed_losses: usize,
}

impl ReportBuckets {
    fn checkpoint(&self) -> ReportCheckpoint {
        ReportCheckpoint {
            phase_warnings: self.phase_warnings.len(),
            phase_losses: self.phase_losses.len(),
            typed_losses: self.typed_losses.len(),
        }
    }

    fn rollback(&mut self, checkpoint: ReportCheckpoint) {
        self.phase_warnings.truncate(checkpoint.phase_warnings);
        self.phase_losses.truncate(checkpoint.phase_losses);
        self.typed_losses.truncate(checkpoint.typed_losses);
    }

    fn warn(&mut self, family: impl std::fmt::Display, detail: impl std::fmt::Display) {
        self.phase_warnings.push(PhaseWarning::Grouped {
            family: family.to_string(),
            detail: detail.to_string(),
        });
    }
}

// resource-cap: MAX_INSTANCE_REFERENCES = 4
const MAX_INSTANCE_REFERENCES: usize = 1 << 20;

// resource-cap: MAX_INSTANCE_MEMBERS = 4
const MAX_INSTANCE_MEMBERS: usize = 1 << 20;
// resource-cap: MAX_INSTANCE_ENTITIES = 4
const MAX_INSTANCE_ENTITIES: usize = 1 << 20;
// resource-cap: MAX_INSTANCE_COPY_ELEMENTS = 4
const MAX_INSTANCE_COPY_ELEMENTS: usize = 1 << 26;
const ENTITY_BUDGET_EXCEEDED: &str =
    "document instance entity budget exceeded (MAX_INSTANCE_ENTITIES)";
const COPY_ELEMENT_BUDGET_EXCEEDED: &str =
    "document instance copy element budget exceeded (MAX_INSTANCE_COPY_ELEMENTS)";

#[derive(Debug, Clone, Copy)]
struct ExpansionBudget {
    references: usize,
    members: usize,
    entities: usize,
    copied_elements: usize,
    limits: [usize; 3],
    copy_element_limit: usize,
}

impl ExpansionBudget {
    fn new() -> Self {
        Self {
            references: 0,
            members: 0,
            entities: 0,
            copied_elements: 0,
            limits: [
                MAX_INSTANCE_REFERENCES,
                MAX_INSTANCE_MEMBERS,
                MAX_INSTANCE_ENTITIES,
            ],
            copy_element_limit: MAX_INSTANCE_COPY_ELEMENTS,
        }
    }

    fn charge(value: &mut usize, amount: usize, limit: usize) -> bool {
        let Some(requested) = crate::mesh::admit_within(*value, amount, limit) else {
            return false;
        };
        *value = requested;
        true
    }

    fn charge_budget(
        value: &mut usize,
        amount: usize,
        limit: usize,
        message: &str,
    ) -> Result<(), ReferenceFailure> {
        if Self::charge(value, amount, limit) {
            Ok(())
        } else {
            *value = limit;
            Err(ReferenceFailure::Semantic(message.to_owned()))
        }
    }

    fn reference(&mut self) -> Result<(), ReferenceFailure> {
        Self::charge_budget(
            &mut self.references,
            1,
            self.limits[0],
            "document instance reference budget exceeded (MAX_INSTANCE_REFERENCES)",
        )
    }

    fn member(&mut self) -> Result<(), ReferenceFailure> {
        Self::charge_budget(
            &mut self.members,
            1,
            self.limits[1],
            "document instance member budget exceeded (MAX_INSTANCE_MEMBERS)",
        )
    }

    fn entities(&mut self, amount: usize) -> bool {
        Self::charge(&mut self.entities, amount, self.limits[2])
    }

    fn copy_elements(&mut self, amount: usize) -> Result<(), ReferenceFailure> {
        Self::charge_budget(
            &mut self.copied_elements,
            amount,
            self.copy_element_limit,
            COPY_ELEMENT_BUDGET_EXCEEDED,
        )
    }

    fn copy_entity(&mut self, payload: usize) -> Result<(), ReferenceFailure> {
        self.copy_elements(
            payload
                .checked_add(1)
                .ok_or_else(|| COPY_ELEMENT_BUDGET_EXCEEDED.to_owned())?,
        )
    }
}

#[derive(Debug, Default)]
struct ExpansionUndo {
    links: Vec<(usize, String)>,
    outcomes: Vec<usize>,
    capped: std::collections::BTreeSet<usize>,
}

impl ExpansionUndo {
    fn absorb(&mut self, mut inner: Self) {
        self.links.append(&mut inner.links);
        self.outcomes.append(&mut inner.outcomes);
        self.capped.append(&mut inner.capped);
    }
}

#[derive(Debug)]
struct InstanceSelection {
    source_order: usize,
    key: IdentityKey,
    path: Vec<String>,
    placement: Transform,
    curves: CurveForm,
}

/// What a curve object becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CurveForm {
    /// A curve record that no topology uses.
    Loose,
    /// A wire body, which a product definition can own.
    WireBody,
}

struct InstanceKey<'a> {
    path: &'a [String],
    member: crate::wire::Uuid,
}

impl std::fmt::Display for InstanceKey<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write_separated(formatter, self.path, ".", |formatter, segment| {
            formatter.write_str(segment)
        })?;
        write!(formatter, ".{}", self.member)
    }
}

impl InstanceSelection {
    fn new(
        source_order: usize,
        path: &[String],
        member: crate::wire::Uuid,
        placement: Transform,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let key = format!("{}", InstanceKey { path, member });
        let key = IdentityKey::try_new(key).map_err(cadmpeg_core::CodecError::malformed)?;
        Ok(Self {
            source_order,
            key,
            path: path.to_vec(),
            placement,
            curves: CurveForm::Loose,
        })
    }
}

#[derive(Clone, Copy)]
struct InstanceDisplay {
    color: Option<Color>,
    visible: bool,
}

mod annotations;
mod object_presentation;
pub(crate) mod unplaced;

pub(crate) struct DecodeContext<'a> {
    token: NativeToken,
    scan: &'a Scan<'a>,
    expand: crate::mesh::MeshExpand<'a>,
    session: cadmpeg_check::draft::CommitSession<'a, CadIr>,
    annotations: cadmpeg_ir::Annotations,
    opaque_records: Vec<UnknownRecord>,
    statuses: Vec<Option<GeometryOutcome>>,
    retention: SourceRetention,
    mesh_budget: crate::mesh::MeshBudget,
    report: ReportBuckets,
    instance_selection: Option<InstanceSelection>,
    instance_display: Option<InstanceDisplay>,
    object_candidates: HashMap<crate::wire::Uuid, Vec<usize>>,
    definition_candidates: HashMap<crate::wire::Uuid, usize>,
    expansion_budget: ExpansionBudget,
    expansion_undo: Option<ExpansionUndo>,
    failed_members: BTreeMap<usize, Failure>,
    mesh_bodies: HashMap<String, MeshBody>,
    object_presentations: object_presentation::ObjectPresentations,
    history: &'a [crate::history::HistoryRecord],
    pending_natives: Vec<PendingNative>,
    views: crate::views::ViewTables,
    layouts: Layouts,
    pending_details: Vec<annotations::PendingDetail>,
    /// The object record of each transferred dimension that names a dimension
    /// style, and the style.
    dimension_styles: Vec<(usize, crate::wire::Uuid)>,
    colliding_keys: std::collections::HashSet<&'a str>,
}

struct MeshBody {
    name: Option<cadmpeg_core::text::NonBlankString>,
    color: Option<Color>,
    visible: Option<bool>,
}

impl MeshBody {
    fn of(self, definition: cadmpeg_ir::ids::ProductDefinitionId) -> Meshed {
        Meshed::Definition {
            definition,
            name: self.name,
            color: self.color,
            visible: self.visible,
        }
    }
}

impl<'a> DecodeContext<'a> {
    pub(crate) fn new(
        token: NativeToken,
        scan: &'a Scan<'a>,
        expand: crate::mesh::MeshExpand<'a>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let session = expand.ctx();

        let mut object_candidates = HashMap::new();
        let mut seen_keys = std::collections::HashSet::new();
        let mut colliding_keys = std::collections::HashSet::new();
        for (source_order, object) in scan.objects.iter().enumerate() {
            if let Some(identity) = object.identity() {
                object_candidates
                    .entry(identity.object_id)
                    .or_insert_with(Vec::new)
                    .push(source_order);
                if !seen_keys.insert(identity.key.as_str()) {
                    colliding_keys.insert(identity.key.as_str());
                }
            }
        }
        let mut definition_candidates = HashMap::new();
        for (index, definition) in scan.definitions.definitions().iter().enumerate() {
            let id = definition.id();
            definition_candidates.insert(id, index);
        }
        let report = ReportBuckets::default();
        let ir = build_ir(scan);
        let views = crate::views::read(session, scan)?;
        let layouts = Layouts::read(&views, scan.metadata.settings.page_scale())?;
        let mut context = Self {
            token,
            scan,
            expand,
            session: cadmpeg_check::draft::CommitSession::new(ir, session, Some("rhino"))?,
            annotations: cadmpeg_ir::Annotations::default(),
            opaque_records: Vec::new(),
            statuses: Vec::new(),
            retention: SourceRetention::new(),
            mesh_budget: crate::mesh::MeshBudget::new(),
            report,
            instance_selection: None,
            instance_display: None,
            object_candidates,
            definition_candidates,
            expansion_budget: ExpansionBudget::new(),
            expansion_undo: None,
            failed_members: BTreeMap::new(),
            mesh_bodies: HashMap::new(),
            object_presentations: HashMap::new(),
            history: &[],
            pending_natives: Vec::new(),
            views,
            layouts,
            pending_details: Vec::new(),
            dimension_styles: Vec::new(),
            colliding_keys,
        };
        context.retain_object_records()?;
        context.retain_opaque_records()?;
        Ok(context)
    }

    #[cfg(test)]
    pub(crate) fn set_expansion_limits(&mut self, limits: [usize; 3]) {
        self.expansion_budget.limits = limits;
    }

    #[cfg(test)]
    pub(crate) fn set_copy_element_limit(&mut self, limit: usize) {
        self.expansion_budget.copy_element_limit = limit;
    }

    #[cfg(test)]
    pub(crate) fn set_retention_limits(
        &mut self,
        record: usize,
        document: usize,
    ) -> Result<(), cadmpeg_core::CodecError> {
        self.retention = SourceRetention::within(record, document);
        self.session.replace_unknowns(Vec::new())?;
        self.opaque_records.clear();
        self.statuses.clear();
        self.retain_object_records()?;
        self.retain_opaque_records()
    }

    #[cfg(test)]
    pub(crate) fn mesh_budget_used(&self) -> usize {
        self.mesh_budget.used()
    }

    fn archive(&self) -> ArchiveVersion {
        self.scan.archive
    }

    fn unit_binding(&self) -> crate::settings::UnitBinding {
        crate::settings::UnitBinding::from_units(self.scan.metadata.settings.units.as_ref())
    }

    fn neutral_scale(&self) -> Option<MillimeterScale> {
        self.unit_binding().neutral_scale()
    }

    #[cfg(test)]
    fn object(&self, source_order: usize) -> Option<&ObjectDescriptor> {
        self.scan
            .objects
            .get(source_order)
            .and_then(|object| object.framed())
    }

    #[cfg(test)]
    fn unknown(&self, source_order: usize) -> Option<&UnknownRecord> {
        self.session.unknowns().get(source_order)
    }

    #[cfg(test)]
    fn unknown_links_mut(&mut self, source_order: usize) -> Option<&mut Vec<String>> {
        self.session
            .unknown_links_mut(source_order)
            .expect("test link mutation")
            .map(|(_, links)| links)
    }

    fn object_bodies(&self) -> crate::history::v11::ObjectBodies {
        let document = self.session.document();
        let records = TopologyRecords::new(&document.geometry);
        let unknowns = self.session.unknowns();
        self.object_candidates
            .iter()
            .filter_map(|(object, orders)| {
                let [order] = orders.as_slice() else {
                    return None;
                };
                let links = unknowns.get(*order)?.links();
                let committed = links
                    .iter()
                    .filter_map(|link| records.bodies(link.as_str()).map(|body| body.id.clone()))
                    .collect::<Vec<_>>();
                (!committed.is_empty()).then_some((*object, committed))
            })
            .collect()
    }

    fn append_link(
        &mut self,
        source_order: usize,
        link: &str,
    ) -> Result<(), cadmpeg_core::CodecError> {
        self.append_links(source_order, &[link])
    }

    fn append_links<S: AsRef<str>>(
        &mut self,
        source_order: usize,
        incoming: &[S],
    ) -> Result<(), cadmpeg_core::CodecError> {
        let ctx = self.expand.ctx();
        let Some((id, links)) = self.session.unknown_links_mut(source_order)? else {
            return Ok(());
        };
        let mut added = Vec::new();
        for link in incoming {
            let link = link.as_ref();
            if link != id
                && links
                    .binary_search_by(|existing| existing.as_str().cmp(link))
                    .is_err()
            {
                added.push(link);
            }
        }
        added.sort_unstable();
        added.dedup();
        for link in &added {
            ctx.retain_bytes(u64_from_index(link.len()), "Rhino source record link")?;
        }
        links.extend(added.iter().map(|link| (*link).to_owned()));
        links.sort();
        if let Some(undo) = &mut self.expansion_undo {
            undo.links.extend(
                added
                    .into_iter()
                    .map(|link| (source_order, link.to_owned())),
            );
        }
        Ok(())
    }

    fn validate_candidate_fallible<T, E: Into<CandidateError>>(
        &mut self,
        apply: impl FnOnce(
            &mut CadIr,
            &mut cadmpeg_ir::annotations::SparseAnnotationTransaction<'_>,
        ) -> Result<T, E>,
    ) -> Result<T, CandidateError> {
        let session = self.expand.ctx();
        let mut annotations = self.annotations.sparse_transaction();
        let mut candidate = CadIr::empty();
        candidate.tolerances = self.session.document().tolerances;

        let value = apply(&mut candidate, &mut annotations).map_err(Into::into)?;
        let entity_count = candidate.entity_count();
        let mut budget = self.expansion_budget;
        let expanding = self.instance_selection.is_some();
        let mut capped = false;
        let appended = self.session.try_admit_append(
            candidate,
            annotations,
            cadmpeg_check::validate::admit::ANNOTATED_DRAFT,
            |validation, annotations| {
                let validation = match validation {
                    Ok(report) => report,
                    Err(error) => return Ok(Err(CandidateError::Admission(format!("{error}")))),
                };
                if !validation.is_ok() {
                    return Ok(Err(CandidateError::Validation(validation_findings(
                        validation,
                    ))));
                }
                if expanding && !budget.entities(entity_count) {
                    capped = true;
                    return Ok(Err(CandidateError::Admission(
                        ENTITY_BUDGET_EXCEEDED.to_string(),
                    )));
                }
                session.charge_entities(u64_from_index(entity_count), "rhino_instance_entities")?;
                let annotations = annotations.prepare();
                Ok(Ok((value, annotations)))
            },
        );
        if capped {
            self.note_entity_cap();
        }
        let (value, annotations) = appended??;
        annotations.apply(&mut self.annotations);
        self.expansion_budget = budget;
        Ok(value)
    }

    #[cfg(test)]
    fn ir_mut(&mut self) -> &mut CadIr {
        self.session.document_mut().expect("test document mutation")
    }

    pub(crate) fn mark_decoded(&mut self, source_order: usize) -> bool {
        self.transition(source_order, GeometryOutcome::Decoded)
    }

    fn mark_failed(
        &mut self,
        source_order: usize,
        cause: Cause,
        reason: std::fmt::Arguments<'_>,
    ) -> bool {
        self.transition(
            source_order,
            GeometryOutcome::Failed(Failure {
                cause,
                reason: reason.to_string(),
            }),
        )
    }

    fn mark_native_retained(&mut self, source_order: usize, code: RhinoLossCode) -> bool {
        self.transition(source_order, GeometryOutcome::NativeRetained(code))
    }

    fn resolve_object(&self, id: crate::wire::Uuid) -> ObjectReference {
        match self
            .object_candidates
            .get(&id)
            .map_or(&[][..], Vec::as_slice)
        {
            [order] => ObjectReference::Resolved(*order),
            [] => ObjectReference::Missing,
            _ => ObjectReference::Ambiguous,
        }
    }

    fn charge_unresolved_object(&mut self, source_order: usize, role: &str, id: crate::wire::Uuid) {
        if id.is_nil() {
            return;
        }
        let code = match self.resolve_object(id) {
            ObjectReference::Resolved(_) => return,
            ObjectReference::Missing => RhinoLossCode::ReferenceMemberUnresolved,
            ObjectReference::Ambiguous => RhinoLossCode::ReferenceMemberAmbiguous,
        };
        self.report.typed_losses.push(code.note(format_args!(
            "{role} in object record {source_order} references object {id}"
        )));
    }

    pub(crate) fn decode_geometry(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        if !self.archive().is_chunked() {
            return Ok(());
        }
        let objects = self.scan.objects.len();
        let orders = match &self.instance_selection {
            Some(selected) if selected.source_order < objects => {
                let end = selected.source_order.checked_add(1).ok_or_else(|| {
                    cadmpeg_core::CodecError::malformed("Rhino selected object index overflow")
                })?;
                selected.source_order..end
            }
            Some(_) => 0..0,
            None => 0..objects,
        };
        for source_order in orders {
            let ctx = self.expand.ctx();
            let outcome = ctx.run_part(|| self.decode_object(source_order))?;
            if let Err(error) = outcome {
                if matches!(error, cadmpeg_core::CodecError::ResourceLimit(_)) {
                    self.mark_failed(
                        source_order,
                        Cause::Unreadable.of(&error),
                        format_args!("object record failed: {error}"),
                    );
                } else {
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    fn decode_object(&mut self, source_order: usize) -> Result<(), cadmpeg_core::CodecError> {
        let Some(object) = self.scan.objects[source_order].framed() else {
            return Ok(());
        };
        if self.instance_selection.is_none() && self.is_definition_member(object) {
            if is_annotation(object.class_uuid) {
                self.report
                    .typed_losses
                    .push(
                        RhinoLossCode::ReferenceAnnotationNotPlaced.note(format_args!(
                            "no placement of its definition holds object record {source_order}"
                        )),
                    );
            }
            return Ok(());
        }
        self.record_presentation(&object.identity);
        if crate::instances::is_reference_class(object.class_uuid) {
            self.expand_reference(source_order)?;
            return Ok(());
        }
        if crate::subd::supported_class(object.class_uuid) {
            self.decode_subd(source_order, object)?;
            return Ok(());
        }
        if crate::brep::supported_class(object.class_uuid) {
            self.decode_brep(source_order, object)?;
            return Ok(());
        }
        if crate::extrusion::supported_class(object.class_uuid) {
            self.decode_extrusion(source_order, object)?;
            return Ok(());
        }
        if object.class_uuid == crate::hatch::CLASS {
            self.decode_hatch(source_order, object)?;
            return Ok(());
        }
        if object.class_uuid == crate::detail::CLASS {
            self.decode_detail(source_order, object)?;
            return Ok(());
        }
        if object.class_uuid == crate::cage::CLASS {
            self.decode_scaled_native(
                source_order,
                object,
                "NURBS cage",
                crate::cage::decode,
                NativeObject::cage,
                None,
            )?;
            return Ok(());
        }
        if object.class_uuid == crate::morph::CLASS {
            if let Some(morph) = self.decode_scaled_native(
                source_order,
                object,
                "morph control",
                crate::morph::decode,
                NativeObject::morph,
                Some(RhinoLossCode::MorphDeformationNotApplied),
            )? {
                for captive in &morph.captive_ids {
                    self.charge_unresolved_object(source_order, "morph captive", *captive);
                }
            }
            return Ok(());
        }
        if object.class_uuid == crate::curves::curve_on_surface::CLASS {
            self.decode_curve_on_surface(source_order, object)?;
            return Ok(());
        }
        if object.class_uuid == crate::polyedge::CURVE_CLASS {
            self.decode_polyedge(source_order, object)?;
            return Ok(());
        }
        if !crate::curves::supported_class(object.class_uuid)
            && !crate::mesh::supported_class(object.class_uuid)
        {
            return Ok(());
        }
        let Some(scale) = self.neutral_scale() else {
            self.scan_unbound_unit_warning(source_order, "simple geometry");
            return Ok(());
        };
        if crate::mesh::supported_class(object.class_uuid) {
            let identity = &object.identity;
            let Some(key) = self.checked_object_key(identity, source_order) else {
                return Ok(());
            };
            let decoded = crate::mesh::decode(
                self.expand,
                self.scan.data,
                object.class_data_range.clone(),
                self.archive(),
                crate::mesh::MeshDecodeOptions {
                    writer_version: self.scan.metadata.properties.writer_version,
                    association: Some(self.source_association(identity)?),
                    id: crate::mesh::MeshId::Ready(
                        cadmpeg_ir::ids::TessellationId::mint(format!(
                            "rhino:object:tessellation#{key}"
                        ))
                        .map_err(|error| cadmpeg_core::CodecError::Malformed(error.to_string()))?,
                    ),
                    scale,
                    userdata: &object.userdata,
                },
                &mut self.mesh_budget,
            );
            if let Some(mesh) = self.decoded_payload(source_order, "mesh", decoded)? {
                self.report
                    .typed_losses
                    .extend(crate::class_wrapper::repeated_userdata(
                        &object.userdata,
                        crate::subd::SUBD_MESH_PROXY_USERDATA,
                        UserdataSource::Any,
                        format_args!("mesh object at offset {}", object.range.start),
                        "first serialized record wins",
                    ));
                let proxy = userdata_records(
                    &object.userdata,
                    crate::subd::SUBD_MESH_PROXY_USERDATA,
                    crate::subd::SUBD_MESH_PROXY_USERDATA,
                    UserdataSource::Any,
                )
                .next()
                .cloned();
                let mut proxy_transferred = false;
                if let (Some(extra), Some(fingerprint)) = (proxy, mesh.proxy_fingerprint) {
                    let subd_id = {
                        Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::ids::SubdId::compose(
                            &cadmpeg_ir::identity_namespace!("rhino", "object", "subd"),
                            key.clone(),
                        ))
                    }?;
                    let mut proxy_warnings = Diagnostics::new();
                    let proxy_writer_version = extra
                        .save_context
                        .map(|value| i64::from(value.writer_version.cast_unsigned()))
                        .or(self.scan.metadata.properties.writer_version);
                    let proxy_result = crate::subd::decode_mesh_proxy(
                        self.scan.data,
                        &extra,
                        self.archive(),
                        crate::subd::SubdDecodeOptions {
                            writer_version: proxy_writer_version,
                            scale,
                            id: subd_id,
                        },
                        fingerprint,
                        &mut proxy_warnings,
                    );
                    for warning in proxy_warnings {
                        self.scan_diagnostic(source_order, &warning);
                    }
                    match proxy_result {
                        Ok(Some(decoded)) => {
                            proxy_transferred =
                                self.commit_subd_surface(source_order, &key, decoded)?;
                            if proxy_transferred {
                                self.mark_decoded(source_order);
                            } else {
                                self.scan_warning(source_order, format_args!("valid SubD mesh proxy rejected by IR validation; parent mesh retained"));
                            }
                        }
                        Ok(None) => self.scan_warning(source_order, format_args!("SubD mesh proxy failed its validity or parent-mesh identity checks; parent mesh retained")),
                        Err(crate::subd::SubdError::Resource(limit)) => {
                            return Err(cadmpeg_core::CodecError::ResourceLimit(limit));
                        }
                        Err(error) => self.scan_warning(source_order, format_args!("SubD mesh proxy dropped: {error}; parent mesh retained")),
                    }
                }
                if !proxy_transferred && self.commit_mesh(source_order, mesh)? {
                    self.mark_decoded(source_order);
                } else if !proxy_transferred {
                    self.mark_failed(
                        source_order,
                        Cause::Undecoded,
                        format_args!("mesh candidate was not committed"),
                    );
                }
            }
            return Ok(());
        }
        let decoded = crate::curves::decode(
            self.expand.ctx(),
            self.scan.data,
            object.class_uuid,
            object.class_data_range.clone(),
            crate::curves::CurveSpace::Model(scale),
            self.archive(),
        );
        let Some(value) = self.decoded_payload(source_order, "simple geometry", decoded)? else {
            return Ok(());
        };
        if self.commit_geometry(source_order, value)? {
            self.mark_decoded(source_order);
        } else {
            self.mark_failed(
                source_order,
                Cause::Undecoded,
                format_args!("simple geometry candidate was not committed"),
            );
        }
        Ok(())
    }

    fn decode_hatch(
        &mut self,
        source_order: usize,
        object: &ObjectDescriptor,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let Some(scale) = self.neutral_scale() else {
            self.scan_unbound_unit_warning(source_order, "hatch");
            return Ok(());
        };
        let identity = &object.identity;
        let decoded = crate::hatch::decode(
            self.expand,
            object.class_data_range.clone(),
            scale,
            self.archive(),
        );
        let Some(mut hatch) = self.decoded_payload(source_order, "hatch", decoded)? else {
            return Ok(());
        };
        self.report
            .typed_losses
            .extend(crate::class_wrapper::repeated_userdata(
                &object.userdata,
                crate::hatch::V5_HATCH_EXTRA,
                UserdataSource::Any,
                format_args!("hatch object at offset {}", object.range.start),
                "last valid serialized record wins",
            ));
        self.report
            .typed_losses
            .extend(crate::class_wrapper::repeated_userdata(
                &object.userdata,
                crate::hatch::GRADIENT_COLOR_DATA,
                UserdataSource::Any,
                format_args!("hatch object at offset {}", object.range.start),
                "first serialized record wins",
            ));
        if let Err(errors) = crate::hatch::apply_userdata(
            self.scan.data,
            &object.userdata,
            scale,
            self.archive(),
            &mut hatch,
        ) {
            for error in errors {
                let error = error.unless_limit()?;
                self.scan_coded_warning(
                    source_order,
                    Some(RhinoLossCode::ObjectDecodeDiagnostic),
                    format_args!("hatch userdata extension failed: {error}"),
                );
            }
        }
        let Some(key) = self.checked_object_key(identity, source_order) else {
            return Ok(());
        };
        let association = self.source_association(identity)?;
        let transform =
            match hatch_plane_transform(&hatch.plane, scale, &format!("rhino hatch record #{key}"))
            {
                Ok(transform) => transform,
                Err(error) => {
                    self.mark_failed(
                        source_order,
                        Cause::Undecoded,
                        format_args!("hatch placement failed: {error}"),
                    );
                    return Ok(());
                }
            };
        for hatch_loop in &mut hatch.loops {
            match transform_decoded_curve(&mut hatch_loop.curve, transform) {
                Ok(()) => {}
                Err(ReferenceFailure::Codec(error)) => return Err(error),
                Err(failure) => {
                    self.mark_failed(
                        source_order,
                        Cause::Undecoded,
                        format_args!("hatch loop placement failed: {failure}"),
                    );
                    return Ok(());
                }
            }
        }
        let loop_ids = hatch_loop_ids(
            key.as_str(),
            hatch.loops.iter().map(|hatch_loop| hatch_loop.kind),
        );
        let loops = loop_ids
            .iter()
            .map(|(kind, id)| (*kind, carrier_name(id)))
            .collect::<Vec<_>>();
        let native = self
            .native_object(source_order, identity, key.clone())
            .hatch(&hatch, scale, &loops);
        let Some(native) = self.built_native(source_order, "hatch", native)? else {
            return Ok(());
        };
        for (index, hatch_loop) in hatch.loops.iter().enumerate() {
            hatch_loop.curve.append_warnings(
                self.expand.ctx(),
                &mut hatch.warnings,
                Some(format_args!("hatch loop {index}")),
            )?;
        }
        let hatch_loops = hatch.loops;
        let session = self.expand.ctx();
        let result = self.validate_candidate_fallible(|candidate, candidate_annotations| {
            for (index, hatch_loop) in hatch_loops.into_iter().enumerate() {
                commit_placed_curve_tree(
                    session,
                    candidate,
                    candidate_annotations,
                    hatch_loop.curve,
                    CurveTreeSource {
                        key: key.as_str(),
                        association: &association,
                        path: &format!("hatch-loop-{index}"),
                    },
                )?;
            }
            Ok::<(), CandidateError>(())
        });
        match result {
            Ok(()) => {
                for warning in hatch.warnings {
                    self.scan_diagnostic(source_order, &warning);
                }
                self.append_links(source_order, &hatch_source_links(loop_ids))?;
                self.pending_natives.push(native);
                self.mark_native_retained(source_order, RhinoLossCode::HatchFillNotTransferred);
            }
            Err(CandidateError::Codec(error)) => return Err(error),
            Err(error) => {
                self.mark_failed(
                    source_order,
                    Cause::Undecoded,
                    format_args!("hatch candidate rejected: {error}"),
                );
            }
        }
        Ok(())
    }

    fn decoded_payload<T>(
        &mut self,
        source_order: usize,
        label: &str,
        decoded: Result<T, crate::geometry_error::GeometryError>,
    ) -> Result<Option<T>, cadmpeg_core::CodecError> {
        match decoded {
            Ok(value) => return Ok(Some(value)),
            Err(error) => {
                let error = error.unless_limit()?;
                self.mark_failed(
                    source_order,
                    error.cause(),
                    format_args!("{label} failed: {error}"),
                );
            }
        }
        Ok(None)
    }

    fn decode_polyedge(
        &mut self,
        source_order: usize,
        object: &ObjectDescriptor,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let identity = &object.identity;
        let mut warnings = crate::loss::Diagnostics::new();
        let decoded = crate::polyedge::decode(
            self.expand,
            object.class_data_range.clone(),
            self.archive(),
            &mut warnings,
        )
        .map_err(crate::geometry_error::GeometryError::from);
        for warning in &warnings {
            self.scan_diagnostic(source_order, warning);
        }
        let Some(polyedge) = self.decoded_payload(source_order, "polyedge", decoded)? else {
            return Ok(());
        };
        let Some(key) = self.checked_object_key(identity, source_order) else {
            return Ok(());
        };
        let native = self
            .native_object(source_order, identity, key)
            .polyedge(&polyedge);
        let Some(native) = self.built_native(source_order, "polyedge", native)? else {
            return Ok(());
        };
        for segment in &polyedge.segments {
            self.charge_unresolved_object(
                source_order,
                "polyedge segment",
                segment.reference.object_id,
            );
        }
        self.pending_natives.push(native);
        self.mark_native_retained(source_order, RhinoLossCode::PolyedgeReferencesNotResolved);
        Ok(())
    }

    fn prepare_scaled_native(
        &mut self,
        source_order: usize,
        object: &ObjectDescriptor,
        label: &str,
    ) -> Option<(MillimeterScale, IdentityKey)> {
        let Some(scale) = self.neutral_scale() else {
            self.scan_unbound_unit_warning(source_order, label);
            return None;
        };
        let key = self.checked_object_key(&object.identity, source_order)?;
        Some((scale, key))
    }

    /// Read the native payload of `object` with `decode` and retain the
    /// record that `native` builds from it. Returns the retained payload.
    fn decode_scaled_native<T>(
        &mut self,
        source_order: usize,
        object: &ObjectDescriptor,
        label: &str,
        decode: impl FnOnce(
            MeshExpand<'_>,
            std::ops::Range<usize>,
            MillimeterScale,
            ArchiveVersion,
        ) -> Result<T, crate::geometry_error::GeometryError>,
        native: impl FnOnce(NativeObject<'_, '_>, &T) -> Result<PendingNative, cadmpeg_core::CodecError>,
        retention_loss: Option<RhinoLossCode>,
    ) -> Result<Option<T>, cadmpeg_core::CodecError> {
        let Some((scale, key)) = self.prepare_scaled_native(source_order, object, label) else {
            return Ok(None);
        };
        let decoded = decode(
            self.expand,
            object.class_data_range.clone(),
            scale,
            self.archive(),
        );
        let Some(payload) = self.decoded_payload(source_order, label, decoded)? else {
            return Ok(None);
        };
        let native = native(
            self.native_object(source_order, &object.identity, key),
            &payload,
        );
        Ok(self
            .push_native(source_order, label, native, retention_loss)?
            .then_some(payload))
    }

    fn push_native(
        &mut self,
        source_order: usize,
        label: &str,
        native: Result<PendingNative, cadmpeg_core::CodecError>,
        retention_loss: Option<RhinoLossCode>,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        let Some(native) = self.built_native(source_order, label, native)? else {
            return Ok(false);
        };
        self.pending_natives.push(native);
        match retention_loss {
            Some(loss) => self.mark_native_retained(source_order, loss),
            None => self.mark_decoded(source_order),
        };
        Ok(true)
    }

    fn decode_curve_on_surface(
        &mut self,
        source_order: usize,
        object: &ObjectDescriptor,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let Some(scale) = self.neutral_scale() else {
            self.scan_unbound_unit_warning(source_order, "curve-on-surface");
            return Ok(());
        };
        let identity = &object.identity;
        let decoded = crate::curves::curve_on_surface::decode(
            self.expand.ctx(),
            self.scan.data,
            object.class_data_range.clone(),
            scale,
            self.archive(),
            0,
        );
        let Some(construction) = self.decoded_payload(source_order, "curve-on-surface", decoded)?
        else {
            return Ok(());
        };
        let Some(key) = self.checked_object_key(identity, source_order) else {
            return Ok(());
        };
        let association = self.source_association(identity)?;
        let parameter_id = format!("rhino:object:curve#{key}.curve-on-surface-c2");
        let model_id = construction
            .model_curve
            .as_ref()
            .map(|_| format!("rhino:object:curve#{key}.curve-on-surface-c3"));
        let surface_id = {
            Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::ids::SurfaceId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "surface"),
                key.clone()
                    .then(cadmpeg_ir::identity_key!(".curve-on-surface-support")),
            ))
        }?;
        let mut carriers = vec![
            ("parameter_curve", carrier_name(&parameter_id)),
            ("support_surface", carrier_name(surface_id.as_str())),
        ];
        if let Some(id) = &model_id {
            carriers.push(("model_curve", carrier_name(id)));
        }
        let native = self
            .native_object(source_order, identity, key.clone())
            .curve_on_surface(&carriers);
        let Some(native) = self.built_native(source_order, "curve-on-surface", native)? else {
            return Ok(());
        };
        let parameter_curve = construction.parameter_curve;
        let model_curve = construction.model_curve;
        let (surface_geometry, surface_derived) = match construction.surface {
            crate::surfaces::DecodedSurface::Typed { geometry } => {
                (geometry.into_geometry(), false)
            }
            crate::surfaces::DecodedSurface::Procedural { geometry, .. } => (
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(geometry)),
                true,
            ),
        };
        let session = self.expand.ctx();
        let result = self.validate_candidate_fallible(|candidate, candidate_annotations| {
            commit_curve_tree(
                session,
                candidate,
                candidate_annotations,
                parameter_curve,
                CurveTreeSource {
                    key: key.as_str(),
                    association: &association,
                    path: "curve-on-surface-c2",
                },
            )?;
            if let Some(model_curve) = model_curve {
                commit_curve_tree(
                    session,
                    candidate,
                    candidate_annotations,
                    model_curve,
                    CurveTreeSource {
                        key: key.as_str(),
                        association: &association,
                        path: "curve-on-surface-c3",
                    },
                )?;
            }
            candidate.geometry.surfaces.push(Surface {
                source_object: Some(association),
                ..Surface::new(surface_id.clone(), surface_geometry)
            });
            set_exactness(
                candidate_annotations,
                &surface_id,
                if surface_derived {
                    Exactness::Derived
                } else {
                    Exactness::ByteExact
                },
            );
            Ok::<(), CandidateError>(())
        });
        match result {
            Ok(()) => {
                for warning in construction.warnings {
                    self.scan_diagnostic(source_order, &warning);
                }
                let mut links = vec![parameter_id, surface_id.to_string()];
                if let Some(model_id) = model_id {
                    links.push(model_id);
                }
                self.append_links(source_order, &links)?;
                self.pending_natives.push(native);
                self.mark_native_retained(
                    source_order,
                    RhinoLossCode::CurveOnSurfaceBindingNotTransferred,
                );
            }
            Err(CandidateError::Codec(error)) => return Err(error),
            Err(error) => {
                self.mark_failed(
                    source_order,
                    Cause::Undecoded,
                    format_args!("curve-on-surface candidate rejected: {error}"),
                );
            }
        }
        Ok(())
    }

    fn native_object(
        &self,
        source_order: usize,
        identity: &crate::objects::SourceIdentity,
        key: IdentityKey,
    ) -> NativeObject<'a, 'a> {
        NativeObject {
            ctx: self.expand.ctx(),
            key,
            name: (!identity.name.is_empty()).then(|| identity.name.clone()),
            native_ref: self.session.unknowns()[source_order]
                .id()
                .as_str()
                .to_owned(),
            placement: self
                .instance_selection
                .as_ref()
                .map(|selected| selected.placement),
        }
    }

    fn built_native(
        &mut self,
        source_order: usize,
        label: &str,
        native: Result<PendingNative, cadmpeg_core::CodecError>,
    ) -> Result<Option<PendingNative>, cadmpeg_core::CodecError> {
        match crate::loss::admit_non_resource(native)? {
            Ok(native) => Ok(Some(native)),
            Err(error) => {
                self.mark_failed(
                    source_order,
                    Cause::Undecoded,
                    format_args!("{label} failed: {error}"),
                );
                Ok(None)
            }
        }
    }

    fn is_definition_member(&self, object: &ObjectDescriptor) -> bool {
        let identity = &object.identity;
        self.scan.definitions.contains_member(identity.object_id)
    }

    fn object_key<'k>(&'k self, identity: &'k crate::objects::SourceIdentity) -> &'k str {
        self.instance_selection
            .as_ref()
            .map_or(identity.key.as_str(), |selected| selected.key.as_str())
    }

    fn checked_object_key(
        &mut self,
        identity: &crate::objects::SourceIdentity,
        source_order: usize,
    ) -> std::option::Option<cadmpeg_ir::ids::IdentityKey> {
        match IdentityKey::try_new(self.object_key(identity).to_owned()) {
            Ok(key) => Some(key),
            Err(error) => {
                self.mark_failed(
                    source_order,
                    Cause::Undecoded,
                    format_args!("object identity key is invalid: {error}"),
                );
                None
            }
        }
    }

    fn source_association(
        &self,
        identity: &crate::objects::SourceIdentity,
    ) -> Result<SourceObjectAssociation, cadmpeg_core::CodecError> {
        source_association(
            identity,
            self.instance_selection
                .as_ref()
                .map_or(&[], |selected| selected.path.as_slice()),
        )
    }

    fn record_presentation(&mut self, identity: &crate::objects::SourceIdentity) {
        let presentation = object_presentation::ObjectPresentation {
            display: self.object_display(identity),
            layer_index: identity.layer.as_ref().map(|_| identity.layer_index),
        };
        let key = self.object_key(identity).to_owned();
        self.object_presentations.insert(key, presentation);
    }

    fn object_display(&self, identity: &crate::objects::SourceIdentity) -> ObjectDisplay {
        let mut display = object_display(
            identity,
            self.instance_display.and_then(|display| display.color),
            self.instance_display.map(|display| display.visible),
        );
        if self.resolve_object(identity.object_id) == ObjectReference::Ambiguous
            && !identity.effective_visible
        {
            display.visible = Some(false);
        }
        display
    }

    fn expand_reference(&mut self, source_order: usize) -> Result<bool, cadmpeg_core::CodecError> {
        let mut path = self
            .instance_selection
            .as_ref()
            .map_or_else(Vec::new, |selected| selected.path.clone());
        let expanded = self.expand_atomically(|context| {
            context.expand_reference_inner(
                source_order,
                Transform::identity(),
                &mut path,
                &mut Vec::new(),
            )
        })?;
        match expanded {
            Ok(links) => {
                self.append_links(source_order, &links)?;
                self.mark_decoded(source_order);
                Ok(true)
            }
            Err(refusal) => {
                if let Some(refusal) = refusal {
                    self.scan_warning(source_order, format_args!("instance {refusal}"));
                }
                Ok(false)
            }
        }
    }

    /// Runs `expand` as one transaction. Where it fails, or the model does not
    /// admit what it appended, the document, the links, the outcomes, and the
    /// report are as they were, and the inner error says why, unless the
    /// record it failed on already does.
    fn expand_atomically<T>(
        &mut self,
        expand: impl FnOnce(&mut Self) -> Result<T, ReferenceFailure>,
    ) -> Result<Result<T, Option<String>>, cadmpeg_core::CodecError> {
        let annotations = std::mem::take(&mut self.annotations);
        let outcome = self.expand_staged(expand);
        let changes = std::mem::replace(&mut self.annotations, annotations);
        if matches!(outcome, Ok(Ok(_))) {
            let prepared = self.annotations.prepare_overlay(changes);
            prepared.apply(&mut self.annotations);
        }
        outcome
    }

    fn expand_staged<T>(
        &mut self,
        expand: impl FnOnce(&mut Self) -> Result<T, ReferenceFailure>,
    ) -> Result<Result<T, Option<String>>, cadmpeg_core::CodecError> {
        let original_model = ModelCheckpoint::capture(self.session.document());
        let outer_undo = self.expansion_undo.replace(ExpansionUndo::default());
        let original_natives = self.pending_natives.len();
        let report_checkpoint = self.report.checkpoint();
        let original_selection = self.instance_selection.take();
        let original_display = self.instance_display;
        let original_expansion_budget = self.expansion_budget;
        let mut outcome = None;
        let ctx = self.expand.ctx();
        let part_outcome = ctx.run_part(|| match expand(self) {
            Err(ReferenceFailure::Codec(error)) => Err(error),
            other => {
                outcome = Some(other);
                Ok(())
            }
        })?;
        let outcome = match part_outcome {
            Ok(()) => outcome.ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("Rhino instance expansion produced no outcome")
            })?,
            Err(error) => Err(ReferenceFailure::Codec(error)),
        };
        self.instance_selection = original_selection;
        let refusal = match outcome {
            Ok(value) => {
                let validation = self.session.admit_appended(
                    &self.annotations,
                    cadmpeg_check::validate::admit::DRAFT_CORE,
                )?;
                if validation
                    .as_ref()
                    .is_ok_and(cadmpeg_ir::report::check::ValidationReport::is_ok)
                {
                    let undo = std::mem::replace(&mut self.expansion_undo, outer_undo);
                    if let (Some(outer), Some(undo)) = (&mut self.expansion_undo, undo) {
                        outer.absorb(undo);
                    }
                    return Ok(Ok(value));
                }
                let findings = match validation {
                    Ok(report) => validation_findings(&report),
                    Err(error) => format!("{error}"),
                };
                Some(format!(
                    "expansion rejected atomically by IR admission: {findings}"
                ))
            }
            Err(ReferenceFailure::Codec(error @ cadmpeg_core::CodecError::ResourceLimit(_))) => {
                Some(format!("retained: {error}"))
            }
            Err(ReferenceFailure::Codec(error)) => return Err(error),
            Err(ReferenceFailure::Semantic(message)) => Some(format!("retained: {message}")),
            Err(ReferenceFailure::GivenUp) => None,
        };

        original_model.discard_appended(self.session.edit_appended_model(&original_model)?)?;
        let undo = std::mem::replace(&mut self.expansion_undo, outer_undo);
        self.undo_expansion(undo.unwrap_or_default())?;
        self.pending_natives.truncate(original_natives);
        self.report.rollback(report_checkpoint);
        self.instance_display = original_display;
        self.expansion_budget = ExpansionBudget {
            copied_elements: self.expansion_budget.copied_elements,
            ..original_expansion_budget
        };
        Ok(Err(refusal))
    }

    fn drop_expansion_links(
        &mut self,
        omitted: &std::collections::HashSet<String>,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let Some(undo) = &mut self.expansion_undo else {
            return Ok(());
        };
        let mut dropped = Vec::new();
        undo.links.retain(|(record, link)| {
            let omit = omitted.contains(link);
            if omit {
                dropped.push((*record, link.clone()));
            }
            !omit
        });
        dropped.sort_unstable();
        for group in dropped.chunk_by(|left, right| left.0 == right.0) {
            let Some((record, _)) = group.first() else {
                continue;
            };
            if let Some((_, target)) = self.session.unknown_links_mut(*record)? {
                target.retain(|link| {
                    group
                        .binary_search_by(|(_, omitted)| omitted.as_str().cmp(link))
                        .is_err()
                });
            }
        }
        Ok(())
    }

    fn undo_expansion(&mut self, undo: ExpansionUndo) -> Result<(), cadmpeg_core::CodecError> {
        let mut links = undo.links;
        links.sort_unstable();
        for group in links.chunk_by(|left, right| left.0 == right.0) {
            let Some((record, _)) = group.first() else {
                continue;
            };
            let (_, target) = self.session.unknown_links_mut(*record)?.ok_or_else(|| {
                cadmpeg_core::CodecError::malformed(
                    "Rhino source record disappeared during instance expansion",
                )
            })?;
            target.retain(|link| {
                group
                    .binary_search_by(|(_, added)| added.as_str().cmp(link))
                    .is_err()
            });
        }
        for source_order in undo.outcomes {
            if let Some(status) = self.statuses.get_mut(source_order) {
                if let Some(GeometryOutcome::Failed(failure)) = status.take() {
                    if !undo.capped.contains(&source_order) {
                        self.failed_members.insert(source_order, failure);
                    }
                }
                *status = None;
            }
        }
        Ok(())
    }

    fn expand_reference_inner(
        &mut self,
        source_order: usize,
        parent: Transform,
        path: &mut Vec<String>,
        stack: &mut Vec<crate::wire::Uuid>,
    ) -> Result<Vec<String>, ReferenceFailure> {
        // resource-cap: MAX_INSTANCE_DEPTH = 4
        const MAX_INSTANCE_DEPTH: usize = 64;
        let _nested = self.expand.ctx().enter_nested("rhino_instance_nesting")?;
        self.expansion_budget.reference()?;

        if stack.len() >= MAX_INSTANCE_DEPTH {
            return Err(ReferenceFailure::Semantic(
                "instance nesting exceeds 64 levels".to_owned(),
            ));
        }
        let object = self
            .scan
            .objects
            .get(source_order)
            .ok_or_else(|| "reference object is missing".to_string())?;
        let object = object
            .framed()
            .ok_or_else(|| "reference identity is unavailable".to_string())?;
        let identity = &object.identity;
        let reference =
            crate::instances::parse_reference(self.scan.data, object.class_data_range.clone())
                .map_err(|_| ReferenceFailure::GivenUp)?;
        if self
            .scan
            .definitions
            .is_ambiguous(reference.definition_id())
        {
            return Err(format!("definition {} is duplicated", reference.definition_id()).into());
        }
        let definitions = self.scan.definitions.definitions();
        let definition = self
            .definition_candidates
            .get(&reference.definition_id())
            .and_then(|index| definitions.get(*index))
            .ok_or_else(|| format!("definition {} is missing", reference.definition_id()))?;
        if matches!(definition.kind, crate::instances::DefinitionKind::Linked)
            && definition.members.is_empty()
        {
            return Err(format!(
                "linked external definition {} has no local members",
                definition.id()
            )
            .into());
        }
        if matches!(definition.kind, crate::instances::DefinitionKind::Unset) {
            return Err(format!("definition {} has unset type", definition.id()).into());
        }
        if !instance_members_are_unique(&definition.members) {
            return Err(format!(
                "definition {} contains duplicate member UUIDs",
                definition.id()
            )
            .into());
        }
        if stack.contains(&definition.id()) {
            return Err(format!("definition cycle reaches {}", definition.id()).into());
        }
        let binding = self.unit_binding();
        let crate::settings::UnitBinding::Millimeters(scale) = binding else {
            return Err(format!(
                "document has no physical millimetre binding ({})",
                binding.label()
            )
            .into());
        };
        let local = crate::instances::scale_translation(reference.transform(), scale)
            .ok_or_else(|| "scaled instance transform is invalid".to_string())?;
        let transform = parent.compose(local).map_err(|error| error.to_string())?;
        let definition_id = definition.id();
        let definition_members = &definition.members;

        stack.push(definition_id);

        if self.colliding_keys.contains(identity.key.as_str()) {
            path.push(format!("{}-{source_order}", identity.key));
        } else {
            path.push(identity.key.clone());
        }
        let previous_display = self.instance_display;
        self.instance_display = Some(InstanceDisplay {
            color: identity
                .effective_color
                .map(color)
                .or(previous_display.and_then(|display| display.color)),
            visible: previous_display.is_none_or(|display| display.visible)
                && identity.effective_visible,
        });
        let mut links = Vec::new();
        for &member_id in definition_members {
            self.expansion_budget.member()?;
            self.expansion_budget.copy_elements(1)?;

            let member_order = match self.resolve_object(member_id) {
                ObjectReference::Resolved(order) => order,
                ObjectReference::Missing => {
                    return Err(format!("definition member {member_id} is missing").into());
                }
                ObjectReference::Ambiguous => {
                    return Err(format!("definition member {member_id} is ambiguous").into());
                }
            };
            let member = &self.scan.objects[member_order];
            if member.class_uuid().is_some_and(is_annotation) {
                continue;
            }
            if member
                .class_uuid()
                .is_some_and(crate::instances::is_reference_class)
            {
                let nested = self
                    .expand_reference_inner(member_order, transform, path, stack)
                    .map_err(|failure| match failure {
                        ReferenceFailure::GivenUp => ReferenceFailure::Semantic(format!(
                            "definition member {member_id} did not decode"
                        )),
                        other => other,
                    })?;
                self.append_links(member_order, &nested)?;
                self.mark_decoded(member_order);

                links.extend(nested);
                continue;
            }
            let before = ModelCheckpoint::capture(self.session.document());
            let natives = self.pending_natives.len();
            let selection = InstanceSelection::new(member_order, path, member_id, transform)?;
            let previous_selection = self.instance_selection.replace(selection);
            let decoded = self.decode_geometry();
            self.instance_selection = previous_selection;
            decoded?;
            let after = ModelCheckpoint::capture(self.session.document());
            if before.same_state(&after) && self.pending_natives.len() == natives {
                return Err(format!("definition member {member_id} did not decode").into());
            }
            for native in &self.pending_natives[natives..] {
                self.expansion_budget.copy_entity(native.value_count())?;
            }
            let transformed = self.transform_new_entities(&before, transform)?;

            links.extend(transformed);
        }
        self.instance_display = previous_display;
        path.pop();
        stack.pop();
        Ok(links)
    }

    fn transform_new_entities(
        &mut self,
        before: &ModelCheckpoint,
        transform: Transform,
    ) -> Result<Vec<String>, ReferenceFailure> {
        let ir = self.session.edit_appended_model(before)?;
        let budget = &mut self.expansion_budget;
        let mut links = Vec::new();
        let mut derived_ids = Vec::new();
        let mut derived_fields: Vec<(
            cadmpeg_ir::annotations::AnnotationKey,
            cadmpeg_ir::annotations::FieldName,
        )> = Vec::new();
        let bodies = before
            .added_mut::<Body>(ir)
            .ok_or_else(|| "instance decode removed existing bodies".to_string())?;
        budget.copy_elements(bodies.len())?;
        for body in bodies {
            let id = body.id.as_str().to_string();
            links.push(id);

            derived_ids.push(cadmpeg_ir::annotations::AnnotationKey::from(&body.id));
        }
        for pcurve in before
            .added_mut::<Pcurve>(ir)
            .ok_or_else(|| "instance decode removed existing pcurves".to_string())?
        {
            budget.copy_entity(match &pcurve.geometry {
                PcurveGeometry::Nurbs { nurbs } => nurbs.pole_rows().count(),
                _ => 0,
            })?;
        }
        let points = before
            .added_mut::<Point>(ir)
            .ok_or_else(|| "instance decode removed existing points".to_string())?;
        budget.copy_elements(points.len())?;
        for point in points {
            let placed = placed_finite_point(transform, point.position())?;
            point.set_position(placed);

            derived_ids.push(cadmpeg_ir::annotations::AnnotationKey::from(&point.id));
        }
        let mut splined_circles = HashSet::new();
        for curve in before
            .added_mut::<Curve>(ir)
            .ok_or_else(|| "instance decode removed existing curves".to_string())?
        {
            if let Some(cache) = curve.geometry.solved_cache() {
                curve.geometry = CurveGeometry::Solved(cache.clone());
            }
            budget.copy_entity(match &curve.geometry {
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => nurbs.pole_count(),
                _ => 0,
            })?;
            if transform_curve(&mut curve.geometry, transform)? {
                splined_circles.insert(curve.id.clone());
            }

            let id = curve.id.as_str().to_string();
            links.push(id);

            derived_ids.push(cadmpeg_ir::annotations::AnnotationKey::from(&curve.id));
        }
        if !splined_circles.is_empty() {
            for edge in restate_circle_ranges(ir, before, &splined_circles)? {
                derived_fields.push((edge.into(), cadmpeg_ir::field_name!("carrier.param_range")));
            }
        }
        // A construction that two surfaces state takes the first of them.
        let procedural_owners = cadmpeg_ir::brep::procedural_carriers(
            &ir.geometry.surfaces[before.arena_len::<Surface>()..],
        )
        .into_iter()
        .filter_map(|(construction, surfaces)| {
            Some((construction.to_owned(), surfaces.first()?.id.clone()))
        })
        .collect::<HashMap<_, _>>();
        let mut charts = HashMap::new();
        for surface in before
            .added_mut::<Surface>(ir)
            .ok_or_else(|| "instance decode removed existing surfaces".to_string())?
        {
            if let Some(cache) = surface.geometry.solved_cache() {
                surface.geometry = SurfaceGeometry::Solved(cache.clone());
            }
            budget.copy_entity(match &surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => nurbs
                    .u_count()
                    .checked_mul(nurbs.v_count())
                    .ok_or_else(|| COPY_ELEMENT_BUDGET_EXCEEDED.to_owned())?,
                _ => 0,
            })?;
            if let Some(chart) = transform_surface(&mut surface.geometry, transform)? {
                charts.insert(surface.id.clone(), chart);
            }

            let id = surface.id.as_str().to_string();
            links.push(id);

            derived_ids.push(cadmpeg_ir::annotations::AnnotationKey::from(&surface.id));
        }
        if !charts.is_empty() {
            derived_ids.extend(
                transform_pcurves(ir, before, &charts)?
                    .into_iter()
                    .map(cadmpeg_ir::annotations::AnnotationKey::from),
            );
        }
        if transform.orientation().is_some_and(|sign| sign < 0.0) {
            turn_faces_over(ir, before);
        }
        let stretch_factor = transform.largest_stretch();
        let mut lost_tolerances = Vec::new();
        for edge in before
            .added_mut::<Edge>(ir)
            .ok_or_else(|| "instance decode removed existing edges".to_string())?
        {
            let stored = edge.tolerance;
            if !cadmpeg_ir::queries::body_placement::stretch_tolerance(
                &mut edge.tolerance,
                stretch_factor,
            ) {
                lost_tolerances.push(edge.id.as_str().to_owned());
            } else if edge.tolerance != stored {
                derived_fields.push(((&edge.id).into(), cadmpeg_ir::field_name!("tolerance")));
            }
        }
        for vertex in before
            .added_mut::<Vertex>(ir)
            .ok_or_else(|| "instance decode removed existing vertices".to_string())?
        {
            let stored = vertex.tolerance;
            if !cadmpeg_ir::queries::body_placement::stretch_tolerance(
                &mut vertex.tolerance,
                stretch_factor,
            ) {
                lost_tolerances.push(vertex.id.as_str().to_owned());
            } else if vertex.tolerance != stored {
                derived_fields.push(((&vertex.id).into(), cadmpeg_ir::field_name!("tolerance")));
            }
        }
        for face in before
            .added_mut::<Face>(ir)
            .ok_or_else(|| "instance decode removed existing faces".to_string())?
        {
            let stored = face.tolerance;
            if !cadmpeg_ir::queries::body_placement::stretch_tolerance(
                &mut face.tolerance,
                stretch_factor,
            ) {
                lost_tolerances.push(face.id.as_str().to_owned());
            } else if face.tolerance != stored {
                derived_fields.push(((&face.id).into(), cadmpeg_ir::field_name!("tolerance")));
            }
        }
        if !lost_tolerances.is_empty() {
            self.report.warn(
                "instance",
                format_args!(
                    "{} tolerance(s) left the finite range under placement scaling and were cleared",
                    lost_tolerances.len()
                ),
            );
        }
        for mesh in before
            .added_mut::<Tessellation>(ir)
            .ok_or_else(|| "instance decode removed existing tessellations".to_string())?
        {
            budget.copy_entity(
                mesh.vertex_count()
                    .checked_add(mesh.triangle_count())
                    .ok_or_else(|| COPY_ELEMENT_BUDGET_EXCEEDED.to_owned())?,
            )?;
            *mesh = mesh
                .clone()
                .placed(transform)
                .map_err(|error| error.to_string())?;

            let id = mesh.id.as_str().to_string();
            links.push(id);

            derived_ids.push(cadmpeg_ir::annotations::AnnotationKey::from(&mesh.id));
        }
        for subd in before
            .added_mut::<cadmpeg_ir::SubdSurface>(ir)
            .ok_or_else(|| "instance decode removed existing subdivision surfaces".to_string())?
        {
            budget.copy_entity(subd.cage.vertices().len())?;
            let symmetries = subd.cage.symmetries().len();
            subd.cage =
                crate::subd::placed(&subd.cage, transform).map_err(|error| error.to_string())?;
            if subd.cage.symmetries().len() < symmetries {
                self.report.warn(
                    "instance of a SubD with a symmetry",
                    "symmetry omitted; the placement is not a similarity",
                );
            }

            let id = subd.id.as_str().to_string();
            links.push(id);

            derived_ids.push(cadmpeg_ir::annotations::AnnotationKey::from(&subd.id));
        }
        let procedural_curve_start = before.arena_len::<ProceduralCurve>();
        let procedural_surface_start = before.arena_len::<ProceduralSurface>();
        if ir.geometry.procedural_curves.len() > procedural_curve_start
            || ir.geometry.procedural_surfaces.len() > procedural_surface_start
        {
            let kept = if transform.is_proper_rigid() {
                let mut kept = Vec::new();
                for procedure in &ir.geometry.procedural_surfaces[procedural_surface_start..] {
                    let Some(owner) = procedural_owners.get(procedure.id.as_str()) else {
                        continue;
                    };
                    if let Some(moved) = place_procedural_surface(procedure, transform) {
                        kept.push((owner.clone(), moved));
                    }
                }
                kept
            } else {
                Vec::new()
            };
            let mut annotations = AnnotationBuilder::resume(std::mem::take(&mut self.annotations));
            let mut omitted = std::collections::HashSet::new();
            for procedure in &ir.geometry.procedural_curves[procedural_curve_start..] {
                annotations.remove_entity(procedure.id.as_str());
                omitted.insert(procedure.id.as_str().to_owned());
            }
            let kept_ids = kept
                .iter()
                .map(|(_, m)| &m.id)
                .collect::<std::collections::HashSet<_>>();
            for procedure in &ir.geometry.procedural_surfaces[procedural_surface_start..] {
                if !kept_ids.contains(&procedure.id) {
                    annotations.remove_entity(procedure.id.as_str());
                    omitted.insert(procedure.id.as_str().to_owned());
                }
            }
            ir.geometry
                .procedural_curves
                .truncate(procedural_curve_start);
            ir.geometry
                .procedural_surfaces
                .truncate(procedural_surface_start);
            let mut admission = cadmpeg_ir::brep::procedural::ProceduralIndex::new(&ir.geometry);
            for (owner, moved) in kept {
                let id = moved.id.as_str().to_owned();
                let key = cadmpeg_ir::annotations::AnnotationKey::from(&moved.id);
                if admission.add(&mut ir.geometry, &owner, moved)?.is_err() {
                    annotations.remove_entity(&id);
                    omitted.insert(id);
                } else {
                    derived_ids.push(key);
                }
            }
            self.annotations = annotations.build();
            if !omitted.is_empty() {
                links.retain(|link| !omitted.contains(link));
                self.report.warn(
                    "instance",
                    "transformed procedural definition omitted; exact solved carrier retained",
                );
                self.drop_expansion_links(&omitted)?;
            }
        }
        for id in derived_ids {
            annotate_derived(&mut self.annotations, id);
        }
        let mut annotations = AnnotationBuilder::resume(std::mem::take(&mut self.annotations));
        for (id, field) in derived_fields {
            annotations.derived_field(id, field);
        }
        self.annotations = annotations.build();
        Ok(links)
    }

    fn decode_subd(
        &mut self,
        source_order: usize,
        object: &ObjectDescriptor,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let Some(scale) = self.neutral_scale() else {
            self.scan_unbound_unit_warning(source_order, "SubD");
            return Ok(());
        };
        let identity = &object.identity;
        let Some(key) = self.checked_object_key(identity, source_order) else {
            return Ok(());
        };
        let id = cadmpeg_ir::ids::SubdId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "subd"),
            key.clone(),
        );
        match crate::subd::decode(
            self.scan.data,
            object.class_data_range.clone(),
            self.archive(),
            crate::subd::SubdDecodeOptions {
                writer_version: self.scan.metadata.properties.writer_version,
                scale,
                id,
            },
        ) {
            Ok(None) => {
                self.mark_decoded(source_order);
            }
            Ok(Some(decoded)) => {
                if self.commit_subd_surface(source_order, &key, decoded)? {
                    self.mark_decoded(source_order);
                } else {
                    self.mark_failed(
                        source_order,
                        Cause::Undecoded,
                        format_args!("SubD candidate rejected atomically by IR validation"),
                    );
                }
            }
            Err(crate::subd::SubdError::Resource(limit)) => {
                return Err(cadmpeg_core::CodecError::ResourceLimit(limit));
            }
            Err(error @ crate::subd::SubdError::UnsupportedVersion { .. }) => {
                self.mark_failed(
                    source_order,
                    Cause::Undecoded,
                    format_args!("SubD failed: {error}"),
                );
            }
            Err(error @ crate::subd::SubdError::Undecoded { .. }) => {
                self.mark_failed(
                    source_order,
                    Cause::Undecoded,
                    format_args!("SubD failed: {error}"),
                );
            }
            Err(error) => {
                self.mark_failed(
                    source_order,
                    Cause::Unreadable,
                    format_args!("SubD failed: {error}"),
                );
            }
        }
        Ok(())
    }

    /// Commits a decoded `SubD` object as a cage in a body of its own: one
    /// region and one shell whose `members` list the cage (§5.6), the body
    /// stating the object's display name, colour, and visibility.
    fn commit_subd_surface(
        &mut self,
        source_order: usize,
        key: &cadmpeg_ir::ids::IdentityKey,
        decoded: crate::subd::DecodedSubd,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        let crate::subd::DecodedSubd {
            mut surface,
            unmapped,
            enum_diagnostics,
            warnings,
        } = decoded;
        for warning in warnings {
            self.scan_diagnostic(source_order, &warning);
        }
        for diagnostic in enum_diagnostics {
            self.report
                .typed_losses
                .push(RhinoLossCode::EnumerationValueDegraded.note(format_args!("{diagnostic}")));
        }
        for content in unmapped {
            self.report.warn(
                format_args!("SubD with {content}"),
                "the neutral cage does not hold it",
            );
        }
        let Some(object) = self.scan.objects.get(source_order) else {
            return Ok(false);
        };
        let Some(identity) = object.identity() else {
            return Ok(false);
        };
        surface.source_object = Some(SourceObjectAssociation {
            geometry_role: Some(cadmpeg_ir::SourceGeometryRole::Independent),
            ..self.source_association(identity)?
        });
        let display = self.object_display(identity);
        let WireBodyIds {
            body: body_id,
            region: region_id,
            shell: shell_id,
        } = unplaced::object_body_ids(key);
        let result = self.validate_candidate_fallible(|candidate, candidate_annotations| {
            for derived in [
                cadmpeg_ir::annotations::AnnotationKey::from(&shell_id),
                cadmpeg_ir::annotations::AnnotationKey::from(&region_id),
                cadmpeg_ir::annotations::AnnotationKey::from(&body_id),
            ] {
                set_exactness(candidate_annotations, derived, Exactness::Derived);
            }
            for index in 0..surface.cage.symmetries().len() {
                candidate_annotations.field_exactness(
                    &surface.id,
                    &format!("cage.symmetries.{index}.plane"),
                    Exactness::Derived,
                )?;
            }
            let cage_body =
                candidate
                    .geometry
                    .push_cage_object(surface, body_id.clone(), region_id, shell_id);
            cage_body.name = display.name;
            cage_body.color = display.color;
            cage_body.visible = display.visible;
            Ok::<_, cadmpeg_core::CodecError>(body_id.to_string())
        });
        let link = match result {
            Ok(link) => link,
            Err(CandidateError::Codec(error)) => return Err(error),
            Err(findings) => {
                self.scan_warning(
                    source_order,
                    format_args!("SubD validation rejected candidate: {findings}"),
                );
                return Ok(false);
            }
        };
        self.append_link(source_order, &link)?;
        Ok(true)
    }

    fn decode_extrusion(
        &mut self,
        source_order: usize,
        object: &ObjectDescriptor,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let Some(scale) = self.neutral_scale() else {
            self.scan_unbound_unit_warning(source_order, "extrusion");
            return Ok(());
        };
        let decoded = crate::extrusion::decode(
            self.expand,
            self.scan.data,
            object.class_data_range.clone(),
            crate::extrusion::ExtrusionFormat {
                archive: self.archive(),
                writer_version: self.scan.metadata.properties.writer_version,
                scale,
            },
            &object.userdata,
            &mut self.mesh_budget,
        );
        let Some(extrusion) = self.decoded_payload(source_order, "extrusion", decoded)? else {
            return Ok(());
        };
        for warning in &extrusion.warnings {
            self.scan_diagnostic(source_order, warning);
        }
        if self.commit_extrusion(source_order, extrusion)? {
            self.mark_decoded(source_order);
        } else {
            self.mark_failed(
                source_order,
                Cause::Undecoded,
                format_args!("extrusion candidate was not committed"),
            );
        }
        Ok(())
    }

    fn give_up_object(
        &self,
        source_order: usize,
        class: &str,
        failure: &Failure,
    ) -> Result<GivenUpPart, cadmpeg_core::CodecError> {
        let record = crate::records::object_record_id(source_order);
        crate::container::give_up_object_record(
            self.expand.ctx(),
            self.scan.data,
            source_order,
            self.scan.objects[source_order].range(),
            failure.cause,
            format_args!("object {record} of class {class}: {}", failure.reason),
        )
    }

    pub(crate) fn commit(mut self) -> Result<Decoded, cadmpeg_core::CodecError> {
        self.state_layouts()?;
        for (source_order, failure) in std::mem::take(&mut self.failed_members) {
            self.transition(source_order, GeometryOutcome::Failed(failure));
        }
        let ctx = self.expand.ctx();
        for loss in &self.scan.metadata.losses {
            self.report.phase_losses.push(loss.clone());
        }
        let mut given_up = self.state_annotations()?;
        let document_data = crate::document_data::install(
            ctx,
            self.token,
            self.scan,
            self.session.document_mut()?,
        )?;
        self.report.typed_losses.extend(document_data.losses);
        for source in document_data.opaque_records {
            self.retain_opaque_record(&source)?;
        }
        let presentation = crate::presentation::install(
            self.expand,
            self.token,
            self.scan,
            self.session.document_mut()?,
        )?;
        self.charge_unstored_dimension_styles()?;
        self.report.typed_losses.extend(presentation.losses);
        given_up.extend(presentation.given_up);
        for source in presentation.opaque_records {
            self.retain_opaque_record(&source)?;
        }
        given_up.extend(crate::product::install(
            ctx,
            self.token,
            self.scan,
            self.session.document_mut()?,
        )?);
        let views = std::mem::take(&mut self.views.installed);
        self.report.typed_losses.extend(views.losses);
        given_up.extend(views.given_up);
        for source in views.opaque_records {
            self.retain_opaque_record(&source)?;
        }
        let document = self.session.document_mut()?;
        if let Some(root) = document.state_root_definition(
            ctx,
            crate::product::root_definition_id(),
            cadmpeg_ir::ExternalDocument::default(),
        )? {
            root.units = self
                .scan
                .metadata
                .settings
                .units
                .as_ref()
                .and_then(|units| units.unit.cadir_units());
            let root = root.id.clone();
            for mesh in &mut document.model.tessellations {
                if let Some(body) = self.mesh_bodies.remove(mesh.id.as_str()) {
                    mesh.of = body.of(root.clone());
                }
            }
            document.display_unresolved_meshes(&root);
        }
        self.report.typed_losses.extend(object_presentation::state(
            ctx,
            document,
            &self.scan.metadata.layers,
            &self.object_presentations,
        )?);
        document.finalize();
        self.state_design()?;
        let mut losses: Vec<LossNote> = Vec::new();
        let given_up_objects = given_up
            .iter()
            .filter(|part| part.kind() == crate::container::OBJECT_RECORD_PART)
            .map(|part| part.retained().offset())
            .collect::<HashSet<_>>();
        let outcomes = self.class_outcomes(&given_up_objects)?;
        let decoded = outcomes
            .iter()
            .map(|(_, outcome)| outcome.decoded)
            .sum::<usize>();
        let total = self.scan.objects.len();

        losses.push(RhinoLossCode::ObjectRecordCensus.note(format_args!(
            "decoded {decoded}/{total} Rhino object records"
        )));
        let mut omissions: Vec<LossNote> = Vec::new();
        for (class, outcome) in &outcomes {
            if outcome.retained > 0 {
                omissions.push(
                    RhinoLossCode::ObjectFamilyNotTransferred.note(format_args!(
                            "retained {} object record(s) for class {class}; geometry is not decoded",
                            outcome.retained
                        ))
                        .with_provenance(loss_provenance( class, outcome)),
                );
            }
            if let Some((code, count)) = outcome.native {
                omissions.push(
                    code.note(format_args!(
                        "framed and read {} object record(s) for class {class}; construction \
                     state is retained as native passthrough",
                        count.get()
                    ))
                    .with_provenance(loss_provenance(class, outcome)),
                );
            }
            if outcome.attribute_degraded > 0 {
                losses.push(
                    RhinoLossCode::ObjectAttributesDegraded
                        .note(format_args!(
                            "{} object record(s) for class {class} have degraded attributes",
                            outcome.attribute_degraded
                        ))
                        .with_provenance(loss_provenance(class, outcome)),
                );
            }
            for (source_order, failure) in &outcome.failed_framed {
                given_up.push(self.give_up_object(*source_order, class, failure)?);
            }
        }

        self.report.typed_losses.extend(omissions);
        for diagnostic in self.scan.definitions.diagnostics() {
            let loss = diagnostic.to_loss();
            match &diagnostic.given_up {
                Some((record, cause)) => given_up.push(crate::container::give_up_part(
                    ctx,
                    self.scan.data,
                    crate::container::TABLE_RECORD_PART,
                    record.range.clone(),
                    *cause,
                    format_args!("{}: {}", loss.code, loss.message),
                )?),
                None => losses.push(loss),
            }
        }

        losses.append(&mut self.report.typed_losses);
        losses.extend(crate::container::warning_losses(self.scan));

        losses.append(&mut self.report.phase_losses);
        let mut phase_families = BTreeMap::<String, (usize, String)>::new();
        for warning in std::mem::take(&mut self.report.phase_warnings) {
            let (family, detail) = match warning {
                PhaseWarning::Loss { code, message } => {
                    losses.push(code.note(format_args!("{message}")));
                    continue;
                }
                PhaseWarning::Grouped { family, detail } => (family, detail),
            };
            let entry = phase_families.entry(family).or_insert((0, detail));
            entry.0 = entry.0.checked_add(1).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("Rhino warning family count overflow")
            })?;
        }
        for (family, (count, first)) in phase_families {
            let loss = if count == 1 {
                RhinoLossCode::ObjectDecodeDiagnostic.note(format_args!("{family}: {first}"))
            } else {
                RhinoLossCode::ObjectDecodeDiagnostic.note(format_args!(
                    "{family}: {count} decode warnings; first: {first}"
                ))
            };
            losses.push(loss);
        }
        let byte_records = self
            .session
            .unknowns()
            .iter()
            .filter(|record| record.data().is_some())
            .count()
            .checked_add(
                self.opaque_records
                    .iter()
                    .filter(|record| record.data().is_some())
                    .count(),
            )
            .ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("Rhino retained byte record count overflow")
            })?;
        let note = if self.opaque_records.is_empty() {
            format!("decoded {decoded}/{total} Rhino object records; retained metadata/digests for {} \
             records and complete bytes for {byte_records}; document cap {} bytes, per-record cap {} bytes",
            self.session.unknowns().len(),
            retention::DOCUMENT_CAP,
            retention::RECORD_CAP)
        } else {
            format!(
                "decoded {decoded}/{total} Rhino object records; retained metadata/digests for {} \
             object records and {} opaque records, with complete bytes for {byte_records}; \
             document cap {} bytes, per-record cap {} bytes",
                self.session.unknowns().len(),
                self.opaque_records.len(),
                retention::DOCUMENT_CAP,
                retention::RECORD_CAP
            )
        };
        let notes = vec![note];
        let mut source_fidelity = cadmpeg_ir::SourceFidelity::with_annotations(
            self.annotations,
            cadmpeg_ir::hash::digest::Sha256Digest::digest(self.scan.data),
        );
        let (mut ir, unknowns) = self.session.into_parts();
        source_fidelity.attach_native_unknown_records(&mut ir, "rhino", unknowns, ctx)?;
        source_fidelity.retain_unknown_records(
            "",
            self.opaque_records
                .into_iter()
                .map(|record| record.with_untyped([cadmpeg_core::decode::ArenaClass::Model])),
        )?;
        given_up.extend(self.scan.given_up.clone());
        crate::container::commit_given_up(
            ctx,
            self.scan.data,
            &mut ir,
            &mut source_fidelity,
            given_up,
            &mut losses,
        )?;
        let primary = crate::container::dialect_match(self.scan);
        if let Some(loss) = crate::dialect::admission_loss(&primary) {
            losses.push(loss);
        }
        let attributes = full_source_attributes(self.scan, &mut losses)?;
        ir.source = Some(crate::container::source_meta(
            primary,
            crate::container::SourceMetaDetail::Full {
                scan: self.scan,
                attributes,
            },
        )?);
        let geometry_transferred = ir.has_transferred_geometry();
        Ok(Decoded {
            ir,
            body: {
                let mut body = DecodeBody::new(cadmpeg_ir::report::decode::DecodeTransfer::at(
                    cadmpeg_core::decode::DecodeDepth::Design,
                    geometry_transferred,
                ));
                body.losses = losses;
                body.notes = notes;
                body
            },
            source_fidelity,
        })
    }

    fn state_design(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        let natives = std::mem::take(&mut self.pending_natives);
        if self.history.is_empty() && natives.is_empty() {
            return Ok(());
        }
        let ctx = self.expand.ctx();
        let objects = self.object_bodies();
        let source = crate::history::v11::Source {
            expand: self.expand,
            archive: self.archive(),
            scale: self.neutral_scale(),
        };
        let history = self.history;
        project_layer(
            ctx,
            &cadmpeg_ir::codec_id!("rhino"),
            self.session.document_mut()?,
            &mut self.report.typed_losses,
            |ir, losses| {
                let root = ir
                    .model
                    .product_definitions
                    .iter()
                    .find(|definition| definition.is_root())
                    .map(|definition| definition.id.clone())
                    .ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("the document has no root product")
                    })?;
                let design = crate::history::v11::project(
                    ctx, history, &objects, source, root, &natives, ir,
                )?;
                ir.design.features = design.features;
                ir.design.containers = design.containers;
                ir.design.scopes.push(design.scope);
                losses.extend(design.losses);
                Ok(())
            },
        )?;
        Ok(())
    }

    fn retain_object_records(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        let mut records = Vec::new();
        for source_order in 0..self.scan.objects.len() {
            let object = &self.scan.objects[source_order];
            let range = object.range();
            let id = crate::records::object_record_id(source_order);
            let record = self.source_record(id, range)?;

            records.push(record);
            self.statuses.push(match object {
                ObjectRecord::Degraded { warning, .. } => Some(GeometryOutcome::Failed(Failure {
                    cause: Cause::Unreadable,
                    reason: warning.clone(),
                })),
                ObjectRecord::Framed(_) => None,
            });
        }
        self.session.replace_unknowns(records)?;
        Ok(())
    }

    fn retain_opaque_records(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        for index in 0..self.scan.opaque_records.len() {
            let source = &self.scan.opaque_records[index];
            self.retain_opaque_record(source)?;
        }
        Ok(())
    }

    fn retain_unbound_history_geometry(&mut self) -> Result<(), cadmpeg_core::CodecError> {
        if self.neutral_scale().is_some() {
            return Ok(());
        }
        let binding = self.unit_binding();
        for index in 0..self.scan.history.len() {
            let record = &self.scan.history[index];
            if !record.values.iter().any(|value| {
                matches!(&value.value, crate::history::Value::Geometries(values) if !values.is_empty())
            }) {
                continue;
            }
            let range = record.source_range.clone();
            let id = UnknownId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "history", "source"),
                IdentityKey::zero_padded(cadmpeg_core::decode::u64_from_index(range.start), 12),
            );

            let retained = self.source_record(id, range.clone())?;
            self.opaque_records.push(retained);
            self.report.phase_warnings.push(PhaseWarning::Loss {
                code: RhinoLossCode::HistoryGeometryNotTransferred,
                message: format!(
                    "history record at source range {}..{} retained as complete source for {} unit binding",
                    range.start,
                    range.end,
                    binding.label()
                ),
            });
        }
        Ok(())
    }

    fn retain_opaque_record(
        &mut self,
        source: &OpaqueRecord,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let record = self.source_record(source.id(), source.record.range.clone())?;
        self.opaque_records.push(record);
        Ok(())
    }

    fn source_record(
        &mut self,
        id: UnknownId,
        range: std::ops::Range<usize>,
    ) -> Result<UnknownRecord, cadmpeg_core::CodecError> {
        self.expand
            .ctx()
            .charge_entities(1, "Rhino source record")?;
        self.retention.record(
            self.expand.ctx(),
            id,
            self.scan.data,
            range,
            "Rhino source record bytes",
        )
    }

    fn scan_coded_warning(
        &mut self,
        source_order: usize,
        code: Option<RhinoLossCode>,
        message: std::fmt::Arguments<'_>,
    ) {
        let class = self.object_class(source_order);
        match code {
            Some(code) => self.report.phase_warnings.push(PhaseWarning::Loss {
                code,
                message: format!("{class}: {message}"),
            }),
            None => self.report.warn(class, message),
        }
    }

    fn object_class(&self, source_order: usize) -> crate::wire::Uuid {
        self.scan.objects[source_order]
            .class_uuid()
            .unwrap_or_else(crate::wire::Uuid::nil)
    }

    /// Reports `warnings`, whose text names the record they come from.
    fn record_warnings(&mut self, source_order: usize, warnings: Diagnostics) {
        let class = self.object_class(source_order);
        for warning in warnings {
            match warning.code {
                Some(code) => self.report.phase_warnings.push(PhaseWarning::Loss {
                    code,
                    message: warning.message,
                }),
                None => self.report.warn(class, warning.message),
            }
        }
    }

    fn scan_warning(&mut self, source_order: usize, message: std::fmt::Arguments<'_>) {
        self.scan_coded_warning(source_order, None, message);
    }

    fn scan_unbound_unit_warning(&mut self, source_order: usize, kind: &str) {
        let binding = self.unit_binding();
        self.scan_warning(
            source_order,
            format_args!(
                "{kind} retained because the document has no physical millimetre binding ({})",
                binding.label()
            ),
        );
    }

    fn scan_diagnostic(&mut self, source_order: usize, diagnostic: &crate::loss::RhinoDiagnostic) {
        self.scan_coded_warning(
            source_order,
            diagnostic.code,
            format_args!("{}", diagnostic.message),
        );
    }

    fn note_entity_cap(&mut self) {
        if let (Some(undo), Some(selected)) = (&mut self.expansion_undo, &self.instance_selection) {
            undo.capped.insert(selected.source_order);
        }
    }

    fn commit_geometry(
        &mut self,
        source_order: usize,
        decoded: crate::curves::DecodedGeometry,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        let Some(object) = self.scan.objects.get(source_order) else {
            return Ok(false);
        };
        let Some(identity) = object.identity() else {
            return Ok(false);
        };
        let Some(key) = self.checked_object_key(identity, source_order) else {
            return Ok(false);
        };
        let association = SourceObjectAssociation {
            geometry_role: Some(cadmpeg_ir::SourceGeometryRole::Independent),
            ..self.source_association(identity)?
        };
        let display = self.object_display(identity);
        if self.session.unknowns().get(source_order).is_none() {
            return Ok(false);
        }
        match decoded {
            crate::curves::DecodedGeometry::Point { position } => {
                let ids = unplaced::object_body_ids(&key);
                let body_id = ids.body.clone();
                let point_id = cadmpeg_ir::ids::PointId::compose(
                    &cadmpeg_ir::identity_namespace!("rhino", "object", "point"),
                    key.clone(),
                );
                let vertex_id = cadmpeg_ir::ids::VertexId::compose(
                    &cadmpeg_ir::identity_namespace!("rhino", "object", "vertex"),
                    key.clone(),
                );
                let result =
                    self.validate_candidate_fallible(|candidate, candidate_annotations| {
                        candidate.geometry.points.push(Point::new(
                            point_id.clone(),
                            position,
                            Some(association.clone()),
                        ));
                        candidate
                            .geometry
                            .vertices
                            .push(Vertex::new(vertex_id.clone(), point_id.clone()));
                        push_point_body(
                            &mut candidate.geometry,
                            candidate_annotations,
                            ids.clone(),
                            vec![vertex_id.clone()],
                            display,
                        );
                        Ok::<_, CandidateError>(())
                    });
                match result {
                    Ok(()) => self.append_link(source_order, body_id.as_str())?,
                    Err(CandidateError::Codec(error)) => return Err(error),
                    Err(error) => {
                        self.report.warn("point candidate rejected", error);
                        return Ok(false);
                    }
                }
            }
            crate::curves::DecodedGeometry::PointCloud(cloud) => {
                let crate::curves::PointCloud {
                    points, warnings, ..
                } = cloud;
                let mut named = Diagnostics::new();
                named.append_prefixed(warnings, format_args!("{}", identity.record_id()));
                self.record_warnings(source_order, named);
                if points.is_empty() {
                    self.scan_warning(
                        source_order,
                        format_args!("{}", cadmpeg_ir::members::BodySelectionError::Empty),
                    );
                    return Ok(false);
                }
                let ids = unplaced::object_body_ids(&key);
                let body_id = ids.body.clone();
                let result = self.validate_candidate_fallible(|candidate, annotations| {
                    let mut vertices = Vec::with_capacity(points.len());
                    for (index, position) in points.into_iter().enumerate() {
                        let point_key =
                            key.clone().then(cadmpeg_ir::identity_key!(".")).then(index);
                        let point_id = cadmpeg_ir::ids::PointId::compose(
                            &cadmpeg_ir::identity_namespace!("rhino", "object", "point"),
                            point_key,
                        );
                        let vertex_key =
                            key.clone().then(cadmpeg_ir::identity_key!(".")).then(index);
                        let vertex_id = cadmpeg_ir::ids::VertexId::compose(
                            &cadmpeg_ir::identity_namespace!("rhino", "object", "vertex"),
                            vertex_key,
                        );
                        candidate.geometry.points.push(Point::new(
                            point_id.clone(),
                            position,
                            Some(association.clone()),
                        ));
                        candidate
                            .geometry
                            .vertices
                            .push(Vertex::new(vertex_id.clone(), point_id));
                        vertices.push(vertex_id);
                    }
                    push_point_body(&mut candidate.geometry, annotations, ids, vertices, display);
                    Ok::<_, CandidateError>(())
                });
                match result {
                    Ok(()) => self.append_link(source_order, body_id.as_str())?,
                    Err(CandidateError::Codec(error)) => return Err(error),
                    Err(error) => {
                        self.report.warn("point-cloud candidate rejected", error);
                        return Ok(false);
                    }
                }
            }
            crate::curves::DecodedGeometry::Curve { curve } => {
                let mut named = Diagnostics::new();
                curve.append_warnings(
                    self.expand.ctx(),
                    &mut named,
                    Some(&identity.record_id()),
                )?;
                self.record_warnings(source_order, named);
                let session = self.expand.ctx();
                let form = self
                    .instance_selection
                    .as_ref()
                    .map_or(CurveForm::Loose, |selected| selected.curves);
                let link = match self.validate_candidate_fallible(|candidate, annotations| {
                    let ends = match form {
                        CurveForm::Loose => None,
                        CurveForm::WireBody => Some(unplaced::ends(session, &curve)?),
                    };
                    let id = commit_curve_tree(
                        session,
                        candidate,
                        annotations,
                        curve,
                        CurveTreeSource {
                            key: key.as_str(),
                            association: &association,
                            path: "root",
                        },
                    )?;
                    match ends {
                        None => Ok(id.as_str().to_owned()),
                        Some(ends) => unplaced::push_wire_body(
                            candidate,
                            annotations,
                            unplaced::Wire {
                                curve: id,
                                ends,
                                key: &key,
                                ids: unplaced::object_body_ids(&key),
                                association: Some(&association),
                                display,
                            },
                        )
                        .map(|body| body.as_str().to_owned()),
                    }
                }) {
                    Ok(link) => link,
                    Err(CandidateError::Codec(error)) => return Err(error),
                    Err(error) => {
                        self.report.warn("curve candidate rejected", error);
                        return Ok(false);
                    }
                };
                self.append_link(source_order, &link)?;
            }
            crate::curves::DecodedGeometry::Surface { surface, warnings } => {
                for warning in warnings {
                    self.scan_diagnostic(source_order, &warning);
                }
                match surface {
                    crate::surfaces::DecodedSurface::Typed { geometry } => {
                        let surface_id = cadmpeg_ir::ids::SurfaceId::compose(
                            &cadmpeg_ir::identity_namespace!("rhino", "object", "surface"),
                            key.clone(),
                        );
                        let result = self.validate_candidate_fallible(|candidate, _| {
                            candidate.geometry.surfaces.push(Surface {
                                source_object: Some(association.clone()),
                                ..Surface::new(surface_id.clone(), geometry.into_geometry())
                            });
                            Ok::<_, CandidateError>(())
                        });
                        match result {
                            Ok(()) => self.append_link(source_order, surface_id.as_str())?,
                            Err(CandidateError::Codec(error)) => return Err(error),
                            Err(error) => {
                                self.report.warn("surface candidate rejected", error);
                                return Ok(false);
                            }
                        }
                    }
                    crate::surfaces::DecodedSurface::Procedural {
                        geometry,
                        definition,
                    } => {
                        let mut named = Diagnostics::new();
                        for child in definition.children() {
                            child.append_warnings(
                                self.expand.ctx(),
                                &mut named,
                                Some(&identity.record_id()),
                            )?;
                        }
                        self.record_warnings(source_order, named);
                        return self.commit_procedural_surface(
                            source_order,
                            key.as_str(),
                            &association,
                            geometry,
                            definition,
                        );
                    }
                }
            }
        }
        Ok(true)
    }

    fn commit_procedural_surface(
        &mut self,
        source_order: usize,
        key: &str,
        association: &SourceObjectAssociation,
        geometry: cadmpeg_ir::geometry::nurbs::NurbsSurface,
        definition: crate::surfaces::DecodedProceduralSurface,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        if self.session.unknowns().get(source_order).is_none() {
            return Ok(false);
        }
        let session = self.expand.ctx();
        let result = self.validate_candidate_fallible(|candidate, candidate_annotations| {
            let ir_definition = definition.into_definition(
                |_, path, child| {
                    commit_curve_tree(
                        session,
                        candidate,
                        candidate_annotations,
                        child,
                        CurveTreeSource {
                            key,
                            association,
                            path,
                        },
                    )
                },
                |error| CandidateError::Admission(error.to_string()),
            )?;
            let key = IdentityKey::try_new(key.to_owned()).map_err(|error| error.to_string())?;
            let mut links = Vec::new();
            push_procedural_surface(
                candidate,
                candidate_annotations,
                &mut links,
                procedural_surface_records(key, association, geometry, ir_definition),
            )?;
            Ok::<_, CandidateError>(links)
        });
        let links = match result {
            Ok(links) => links,
            Err(CandidateError::Codec(error)) => return Err(error),
            Err(findings) => {
                self.report.warn(
                    "procedural-surface",
                    format_args!("candidate rejected by IR validation: {findings}"),
                );
                return Ok(false);
            }
        };
        self.append_links(source_order, &links)?;
        Ok(true)
    }

    fn commit_extrusion(
        &mut self,
        source_order: usize,
        mut extrusion: crate::extrusion::DecodedExtrusion,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        let Some(object) = self.scan.objects.get(source_order) else {
            return Ok(false);
        };
        let Some(identity) = object.identity() else {
            return Ok(false);
        };
        if self.session.unknowns().get(source_order).is_none() {
            return Ok(false);
        }
        let Some(key) = self.checked_object_key(identity, source_order) else {
            return Ok(false);
        };
        if extrusion.boundaries.is_empty() {
            return Ok(false);
        }
        let association = self.source_association(identity)?;
        let display = self.object_display(identity);
        let session = self.expand.ctx();
        let mut source_boundaries = std::mem::take(&mut extrusion.boundaries);
        let result = self.validate_candidate_fallible(|candidate, candidate_annotations| {
            let mut links = Vec::new();
            let mut boundaries = Vec::new();
            for (index, boundary) in source_boundaries.iter_mut().enumerate() {
                let id = commit_placed_curve_tree(
                    session,
                    candidate,
                    candidate_annotations,
                    std::mem::replace(
                        &mut boundary.start_curve,
                        crate::decoded_curve::DecodedCurve::leaf(
                            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
                            Diagnostics::new(),
                        ),
                    ),
                    CurveTreeSource {
                        key: key.as_str(),
                        association: &association,
                        path: &format!("profile-{index}.start"),
                    },
                )?;
                boundaries.push(CommittedExtrusionBoundary {
                    boundary,
                    directrix: id,
                });
            }
            let mut laterals = Vec::new();
            for (index, committed) in boundaries.iter().enumerate() {
                let lateral_key = key
                    .clone()
                    .then(cadmpeg_ir::identity_key!(".lateral-"))
                    .then(index);
                let lateral = committed.boundary.lateral.clone();
                let Some(direction) = extrusion.direction else {
                    let surface = nurbs_surface_record(lateral_key, &association, lateral);
                    annotate_derived(candidate_annotations, &surface.id);
                    links.push(surface.id.to_string());
                    laterals.push(surface.id.clone());
                    candidate.geometry.surfaces.push(surface);
                    continue;
                };
                let construction =
                    cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::try_new(
                        committed.directrix.clone(),
                        None,
                        direction,
                        None,
                        None,
                    )
                    .map_err(|error| CandidateError::Admission(error.to_string()))?;
                let records = procedural_surface_records(
                    lateral_key,
                    &association,
                    lateral,
                    ProceduralSurfaceDefinition::Extrusion(construction),
                );
                laterals.push(push_procedural_surface(
                    candidate,
                    candidate_annotations,
                    &mut links,
                    records,
                )?);
            }
            if extrusion.caps[0] || extrusion.caps[1] {
                links.push(stage_extrusion_body(
                    candidate,
                    candidate_annotations,
                    &key,
                    &association,
                    &display,
                    &extrusion,
                    boundaries.iter().zip(laterals),
                )?);
            }
            for (index, mut mesh) in extrusion.meshes.into_iter().enumerate() {
                mesh.tessellation.id = cadmpeg_ir::ids::TessellationId::mint(format!(
                    "rhino:object:tessellation#{key}.cache-{index}"
                ))
                .map_err(|error| error.to_string())?;
                mesh.tessellation.source_object = Some(association.clone());
                if let Some(field) = mesh.computed_field() {
                    candidate_annotations.derived_field(&mesh.tessellation.id, field);
                }
                links.push(mesh.tessellation.id.to_string());
                candidate.model.tessellations.push(mesh.tessellation);
            }
            Ok::<_, CandidateError>(links)
        });
        let links = match result {
            Ok(links) => links,
            Err(CandidateError::Admission(error)) => {
                self.scan_warning(source_order, format_args!("{error}"));
                return Ok(false);
            }
            Err(CandidateError::Validation(findings)) => {
                self.scan_warning(
                    source_order,
                    format_args!("extrusion candidate rejected by IR validation: {findings}"),
                );
                return Ok(false);
            }
            Err(CandidateError::Codec(error)) => return Err(error),
        };
        self.append_links(source_order, &links)?;
        Ok(true)
    }

    fn commit_mesh(
        &mut self,
        source_order: usize,
        mesh: crate::mesh::DecodedMesh,
    ) -> Result<bool, cadmpeg_core::CodecError> {
        let Some(object) = self.scan.objects.get(source_order) else {
            return Ok(false);
        };
        let Some(identity) = object.identity() else {
            return Ok(false);
        };
        let id = mesh.tessellation.id.to_string();
        let key = cadmpeg_ir::annotations::AnnotationKey::from(&mesh.tessellation.id);
        let computed = mesh.computed_field();
        let mut tessellation = mesh.tessellation;
        tessellation.source_object = Some(self.source_association(identity)?);
        let result = self.validate_candidate_fallible(|candidate, candidate_annotations| {
            candidate.model.tessellations.push(tessellation);
            if let Some(field) = computed {
                candidate_annotations.derived_field(key, field);
            }
            Ok::<_, CandidateError>(())
        });
        match result {
            Ok(()) => {}
            Err(CandidateError::Codec(error)) => return Err(error),
            Err(error) => {
                self.report.warn("mesh candidate rejected", error);
                return Ok(false);
            }
        }
        for mut loss in mesh.losses {
            loss.message = format!("{}: {}", identity.record_id(), loss.message);
            self.report.phase_losses.push(loss);
        }
        let mut named = Diagnostics::new();
        named.append_prefixed(mesh.warnings, format_args!("{}", identity.record_id()));
        self.record_warnings(source_order, named);
        let display = self.object_display(identity);
        self.mesh_bodies.insert(
            id.clone(),
            MeshBody {
                name: cadmpeg_core::text::NonBlankString::new(identity.name.clone()),
                color: display.color,
                visible: display.visible,
            },
        );
        if mesh.ngon_count != 0 {
            self.report
                .typed_losses
                .push(RhinoLossCode::MeshNgonGroupingDropped.note(format_args!(
                    "{} n-gon grouping record(s) were not transferred for mesh {id}",
                    mesh.ngon_count
                )));
        }
        if mesh.quad_count != 0 {
            self.report
                .typed_losses
                .push(
                    RhinoLossCode::MeshQuadTopologyTriangulated.note(format_args!(
                        "{} quadrilateral face(s) were triangulated for mesh {id}",
                        mesh.quad_count
                    )),
                );
        }
        self.append_link(source_order, &id)?;
        Ok(true)
    }

    fn decode_brep(
        &mut self,
        source_order: usize,
        object: &ObjectDescriptor,
    ) -> Result<(), cadmpeg_core::CodecError> {
        let decoded = crate::brep::parse(
            self.expand.ctx(),
            self.scan.data,
            object.class_data_range.clone(),
            self.archive(),
            self.scan.metadata.properties.writer_version,
            &object.userdata,
        );
        let Some(parsed) = self.decoded_payload(source_order, "Brep", decoded)? else {
            return Ok(());
        };
        let raw = match &parsed {
            crate::brep::BrepParse::Valid(value) => value.raw(),
            crate::brep::BrepParse::SemanticInvalid { raw, .. } => raw,
        };
        let warnings = match &parsed {
            crate::brep::BrepParse::Valid(value) => value.warnings(),
            crate::brep::BrepParse::SemanticInvalid { warnings, .. } => warnings,
        };
        for warning in warnings {
            match warning.code {
                Some(code @ RhinoLossCode::EnumerationValueDegraded) => self
                    .report
                    .typed_losses
                    .push(code.note(format_args!("{}", warning.message))),
                _ => self.scan_diagnostic(source_order, warning),
            }
        }
        let identity = &object.identity;
        for loss in &raw.losses {
            let mut copied = loss.clone();
            copied.message = format!("{}: {}", object.class_uuid, loss.message);
            self.report.phase_losses.push(copied);
        }
        let Some(scale) = self.neutral_scale() else {
            self.scan_unbound_unit_warning(source_order, "Brep");
            return Ok(());
        };
        let association = self.source_association(identity)?;
        let display = self.object_display(identity);
        let Some(key) = self.checked_object_key(identity, source_order) else {
            return Ok(());
        };
        let staged = match &parsed {
            crate::brep::BrepParse::Valid(brep) => stage_brep(BrepTransferInput {
                expand: self.expand,
                data: self.scan.data,
                archive: self.archive(),
                writer_version: self.scan.metadata.properties.writer_version,
                brep,
                key: key.as_str(),
                association: &association,
                display: &display,
                scale,
                mesh_budget: &mut self.mesh_budget,
            }),
            crate::brep::BrepParse::SemanticInvalid { raw, error, .. } => stage_invalid_brep(
                BrepCarrierInput {
                    expand: self.expand,
                    data: self.scan.data,
                    archive: self.archive(),
                    writer_version: self.scan.metadata.properties.writer_version,
                    raw,
                    key: key.as_str(),
                    association: &association,
                    scale,
                    mesh_budget: &mut self.mesh_budget,
                },
                error,
            ),
        };
        match staged {
            Ok(staged) => {
                let staged = admit_brep_draft(
                    self.expand.ctx(),
                    self.session.document().tolerances,
                    staged,
                )?;
                let BrepDraft {
                    kind,
                    draft,
                    links,
                    warnings,
                    typed_losses,
                } = staged;
                let full_topology = matches!(kind, BrepTransferKind::FullTopology);
                let emitted_geometry =
                    !draft.geometry().curves.is_empty() || !draft.geometry().surfaces.is_empty();
                let cache_only =
                    !full_topology && !emitted_geometry && !draft.model().tessellations.is_empty();
                let entity_count = draft.entity_count();
                let mut budget = self.expansion_budget;
                let admitted = self.instance_selection.is_none() || budget.entities(entity_count);
                let committed = if admitted {
                    match self.session.validate_source_records()? {
                        Ok(()) => match self.session.commit(draft, &mut self.annotations)? {
                            Ok(()) => Ok(()),
                            Err(error) => Err(format!("{error}")),
                        },
                        Err(error) => Err(format!("{error}")),
                    }
                } else {
                    Err(ENTITY_BUDGET_EXCEEDED.to_string())
                };
                if let Err(error) = committed {
                    let reason = format!("Brep draft rejected before commit: {error}");
                    if admitted {
                        self.mark_failed(source_order, Cause::Undecoded, format_args!("{reason}"));
                    } else {
                        self.scan_warning(source_order, format_args!("{reason}"));
                    }
                } else {
                    self.expansion_budget = budget;
                    self.append_links(source_order, &links)?;

                    self.report.typed_losses.extend(typed_losses);
                    for warning in warnings {
                        match warning.code {
                            Some(
                                code @ (RhinoLossCode::TopologyBrepFallback
                                | RhinoLossCode::PolycurveJoinGap
                                | RhinoLossCode::TrimPcurveDropped),
                            ) => {
                                self.report
                                    .typed_losses
                                    .push(code.note(format_args!("{}", warning.message)));
                            }
                            _ => self.scan_diagnostic(source_order, &warning),
                        }
                    }
                    if cache_only {
                        self.scan_warning(
                            source_order,
                            format_args!(
                                "Brep emitted cache tessellations without decoded geometry"
                            ),
                        );
                    }
                    if full_topology {
                        self.mark_decoded(source_order);
                    } else {
                        self.scan_warning(
                            source_order,
                            format_args!("Brep topology invalid; decoded child carriers retained"),
                        );
                    }
                }
            }
            Err(error) => {
                let error = error.unless_limit()?;
                self.mark_failed(
                    source_order,
                    error.cause(),
                    format_args!("Brep geometry/topology degraded: {error}"),
                );
            }
        }
        Ok(())
    }

    fn transition(&mut self, source_order: usize, next: GeometryOutcome) -> bool {
        let Some(status @ None) = self.statuses.get_mut(source_order) else {
            return false;
        };
        *status = Some(next);
        if let Some(undo) = &mut self.expansion_undo {
            undo.outcomes.push(source_order);
        }
        true
    }

    fn class_outcomes(
        &self,
        given_up: &HashSet<u64>,
    ) -> Result<Vec<(String, ClassOutcome<'a>)>, cadmpeg_core::CodecError> {
        let mut outcomes = HashMap::new();
        for (source_order, (object, status)) in
            self.scan.objects.iter().zip(&self.statuses).enumerate()
        {
            let class = object.class_uuid().unwrap_or_else(crate::wire::Uuid::nil);
            let outcome = outcomes.entry(class).or_insert_with(|| ClassOutcome {
                decoded: 0,
                retained: 0,
                native: None,
                attribute_degraded: 0,
                failed_framed: Vec::new(),
                first_object: object,
            });
            if outcome.first_object.is_degraded() {
                outcome.first_object = object;
            }
            if object.framed().is_some_and(|object| {
                matches!(object.attributes, crate::objects::AttributeState::Degraded)
            }) {
                outcome.attribute_degraded =
                    outcome.attribute_degraded.checked_add(1).ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("Rhino class outcome count overflow")
                    })?;
            }
            match status {
                None if given_up
                    .contains(&cadmpeg_core::decode::u64_from_index(object.range().start)) => {}
                None => {
                    outcome.retained = outcome.retained.checked_add(1).ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("Rhino class outcome count overflow")
                    })?;
                }
                Some(GeometryOutcome::Decoded) => {
                    outcome.decoded = outcome.decoded.checked_add(1).ok_or_else(|| {
                        cadmpeg_core::CodecError::malformed("Rhino class outcome count overflow")
                    })?;
                }
                Some(GeometryOutcome::Failed(failure)) => {
                    outcome.failed_framed.push((source_order, failure.clone()));
                }
                Some(GeometryOutcome::NativeRetained(code)) => {
                    let count = outcome
                        .native
                        .as_ref()
                        .map_or(Some(NonZeroUsize::MIN), |(_, count)| {
                            count.get().checked_add(1).and_then(NonZeroUsize::new)
                        })
                        .ok_or_else(|| {
                            cadmpeg_core::CodecError::malformed(
                                "Rhino class outcome count overflow",
                            )
                        })?;
                    outcome.native = Some((*code, count));
                }
            }
        }
        let mut sorted: Vec<_> = outcomes
            .into_iter()
            .map(|(class, outcome)| (format!("{class}"), outcome))
            .collect();
        sorted.sort_unstable_by(|(first, _), (second, _)| first.cmp(second));
        Ok(sorted)
    }
}

#[cfg(test)]
fn append_record_links(ir: &mut CadIr, unknown: &UnknownId, links: &[String]) {
    let mut unknowns = ir
        .native_unknowns("rhino")
        .expect("fixture unknown records");
    let record = unknowns
        .iter_mut()
        .find(|record| record.id == *unknown)
        .expect("fixture unknown record exists");
    record.links.extend(
        links
            .iter()
            .filter(|link| link.as_str() != record.id.as_str())
            .map(|link| {
                cadmpeg_ir::ids::Identity::new(link.clone()).expect("fixture link identity")
            }),
    );
    record.links.sort();
    record.links.dedup();
    ir.set_native_unknowns(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        "rhino",
        &unknowns,
    )
    .expect("fixture unknown records");
}

struct ValidationFindings<'a>([Option<&'a cadmpeg_ir::report::check::Finding>; 3]);

impl std::fmt::Display for ValidationFindings<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (position, finding) in self.0.iter().flatten().enumerate() {
            if position != 0 {
                formatter.write_str("; ")?;
            }
            match &finding.entity {
                Some(entity) => write!(
                    formatter,
                    "{} ({entity}): {}",
                    finding.check, finding.message
                )?,
                None => write!(formatter, "{}: {}", finding.check, finding.message)?,
            }
        }
        Ok(())
    }
}

fn validation_findings(report: &cadmpeg_ir::report::check::ValidationReport) -> String {
    let mut selected = [None; 3];
    for (slot, finding) in selected.iter_mut().zip(
        report
            .findings
            .iter()
            .filter(|finding| finding.severity >= Severity::Error),
    ) {
        *slot = Some(finding);
    }
    format!("{}", ValidationFindings(selected))
}

pub(crate) trait ExactnessTarget {
    fn set(&mut self, key: cadmpeg_ir::annotations::AnnotationKey, exactness: Exactness);

    fn set_derived_field(
        &mut self,
        key: cadmpeg_ir::annotations::AnnotationKey,
        field: cadmpeg_ir::annotations::FieldName,
    );
}

impl ExactnessTarget for cadmpeg_ir::Annotations {
    fn set(&mut self, key: cadmpeg_ir::annotations::AnnotationKey, exactness: Exactness) {
        let mut builder = AnnotationBuilder::resume(std::mem::take(self));
        builder.exactness(key, exactness);
        *self = builder.build();
    }

    fn set_derived_field(
        &mut self,
        key: cadmpeg_ir::annotations::AnnotationKey,
        field: cadmpeg_ir::annotations::FieldName,
    ) {
        let mut builder = AnnotationBuilder::resume(std::mem::take(self));
        builder.derived_field(key, field);
        *self = builder.build();
    }
}

impl ExactnessTarget for cadmpeg_ir::annotations::SparseAnnotationTransaction<'_> {
    fn set(&mut self, key: cadmpeg_ir::annotations::AnnotationKey, exactness: Exactness) {
        self.exactness(key, exactness);
    }

    fn set_derived_field(
        &mut self,
        key: cadmpeg_ir::annotations::AnnotationKey,
        field: cadmpeg_ir::annotations::FieldName,
    ) {
        self.derived_field(key, field);
    }
}

impl ExactnessTarget for ModelDraft<DraftAccounting> {
    fn set(&mut self, key: cadmpeg_ir::annotations::AnnotationKey, exactness: Exactness) {
        self.exactness(key, exactness);
    }

    fn set_derived_field(
        &mut self,
        key: cadmpeg_ir::annotations::AnnotationKey,
        field: cadmpeg_ir::annotations::FieldName,
    ) {
        self.derived_field(key, field);
    }
}

fn annotate_derived(
    annotations: &mut impl ExactnessTarget,
    key: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
) {
    set_exactness(annotations, key, Exactness::Derived);
}

fn set_exactness(
    annotations: &mut impl ExactnessTarget,
    key: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
    exactness: Exactness,
) {
    annotations.set(key.into(), exactness);
}

/// Whether a class states an annotation, a dimension, or a detail view. These
/// stand on the document or on a page, so no placement of a definition holds
/// them.
fn is_annotation(class: crate::wire::Uuid) -> bool {
    crate::annotations::supported_class(class)
        || crate::dimensions::supported_class(class)
        || class == crate::detail::CLASS
}

/// The surface record of a procedural surface and its construction record.
/// Both have `key` in their namespace.
fn procedural_surface_records(
    key: IdentityKey,
    association: &SourceObjectAssociation,
    geometry: cadmpeg_ir::geometry::nurbs::NurbsSurface,
    definition: ProceduralSurfaceDefinition,
) -> (Surface, ProceduralSurface) {
    let surface = nurbs_surface_record(key.clone(), association, geometry);
    let id = cadmpeg_ir::ids::ProceduralSurfaceId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "object", "procedural-surface"),
        key,
    );
    (surface, ProceduralSurface::new(id, definition, None))
}

fn nurbs_surface_record(
    key: IdentityKey,
    association: &SourceObjectAssociation,
    geometry: cadmpeg_ir::geometry::nurbs::NurbsSurface,
) -> Surface {
    Surface {
        source_object: Some(association.clone()),
        ..Surface::new(
            cadmpeg_ir::ids::SurfaceId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "surface"),
                key,
            ),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(geometry)),
        )
    }
}

/// Whether the decoder computes a value of the construction. A sum surface
/// stores its base point and its curves. A revolution stores two points of its
/// axis, and an extrusion stores its path and its profile plane.
fn construction_is_computed(procedure: &ProceduralSurface) -> bool {
    !matches!(
        procedure.definition(),
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Sum(_)
    )
}

/// Adds a procedural surface to a candidate, and its two records to the links
/// of the object.
fn push_procedural_surface(
    candidate: &mut CadIr,
    annotations: &mut impl ExactnessTarget,
    links: &mut Vec<String>,
    (surface, procedure): (Surface, ProceduralSurface),
) -> Result<cadmpeg_ir::ids::SurfaceId, CandidateError> {
    let id = surface.id.clone();
    note_procedural_surface(annotations, links, &surface, &procedure);
    candidate.geometry.surfaces.push(surface);
    candidate
        .geometry
        .add_procedural_surface(&id, procedure)
        .map_err(|error| error.to_string())?;
    Ok(id)
}

/// State that a procedural surface is derived, and its construction where the
/// decoder computed it, and link both to the object.
fn note_procedural_surface(
    annotations: &mut impl ExactnessTarget,
    links: &mut Vec<String>,
    surface: &Surface,
    procedure: &ProceduralSurface,
) {
    annotate_derived(annotations, &surface.id);
    if construction_is_computed(procedure) {
        annotate_derived(annotations, &procedure.id);
    }
    links.extend([surface.id.to_string(), procedure.id.to_string()]);
}

struct CommittedExtrusionBoundary<'a> {
    boundary: &'a crate::extrusion::ExtrusionBoundary,
    directrix: cadmpeg_ir::ids::CurveId,
}

/// The body of a capped extrusion: one shell of a lateral face for each profile
/// and a face for each cap. Two caps close it to a solid.
fn stage_extrusion_body<'b>(
    ir: &mut CadIr,
    annotations: &mut impl ExactnessTarget,
    key: &IdentityKey,
    association: &SourceObjectAssociation,
    display: &ObjectDisplay,
    extrusion: &crate::extrusion::DecodedExtrusion,
    profiles: impl Iterator<
        Item = (
            &'b CommittedExtrusionBoundary<'b>,
            cadmpeg_ir::ids::SurfaceId,
        ),
    >,
) -> Result<String, CandidateError> {
    let staging = |error: &dyn std::fmt::Display| {
        CandidateError::Admission(format!("extrusion body staging: {error}"))
    };
    let WireBodyIds {
        body: body_id,
        region: region_id,
        shell: shell_id,
    } = unplaced::object_body_ids(key);
    let cap_key = |cap: usize| {
        key.clone()
            .then(cadmpeg_ir::identity_key!(".cap-"))
            .then(cap)
    };
    let first_coedge = ir.geometry.coedges.len();
    let mut cap_loops = [Vec::new(), Vec::new()];
    for (profile, (committed, surface)) in profiles.enumerate() {
        let boundary = committed.boundary;
        let lateral_key = key
            .clone()
            .then(cadmpeg_ir::identity_key!(".lateral-"))
            .then(profile);
        let profile_range =
            cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(&boundary.start_nurbs)
                .ok_or_else(|| staging(&"the profile has no domain"))?
                .endpoints();
        let mut vertices = Vec::new();
        let mut rims = Vec::new();
        for (cap, pcurve) in [&boundary.start_pcurve, &boundary.end_pcurve]
            .into_iter()
            .enumerate()
        {
            let suffix = cap_key(cap)
                .then(cadmpeg_ir::identity_key!(".profile-"))
                .then(profile);
            let curve = if cap == 0 {
                committed.directrix.clone()
            } else {
                push_derived_curve(
                    ir,
                    annotations,
                    suffix.clone(),
                    boundary.end_nurbs.clone(),
                    association,
                )
            };
            let point = cadmpeg_ir::ids::PointId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "point"),
                suffix.clone(),
            );
            let vertex = cadmpeg_ir::ids::VertexId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "vertex"),
                suffix.clone(),
            );
            annotate_derived(annotations, &point);
            annotate_derived(annotations, &vertex);
            ir.geometry.points.push(Point::new(
                point.clone(),
                boundary.seam[cap],
                Some(association.clone()),
            ));
            ir.geometry
                .vertices
                .push(Vertex::new(vertex.clone(), point));
            let edge = cadmpeg_ir::ids::EdgeId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "edge"),
                suffix.clone(),
            );
            annotate_derived(annotations, &edge);
            ir.geometry.edges.push(Edge {
                ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                    vertex.clone(),
                    vertex.clone(),
                )),
                ..Edge::new(
                    edge.clone(),
                    cadmpeg_ir::topology::EdgeCarrier::new(Some(curve), Some(profile_range))
                        .map_err(|error| staging(&error))?,
                )
            });
            vertices.push(vertex);
            rims.push(edge.clone());
            if !extrusion.caps[cap] {
                continue;
            }
            let nurbs = PcurveNurbs::from_lanes(
                pcurve.degree,
                pcurve.knots.clone(),
                pcurve.control_points.clone(),
                pcurve.weights.clone(),
                pcurve.periodic,
            )
            .map_err(|error| staging(&error))?;
            let face = cadmpeg_ir::ids::FaceId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "face"),
                cap_key(cap),
            );
            let use_ = ExtrusionUse {
                key: suffix.clone(),
                edge,
                pcurve: PcurveGeometry::Nurbs { nurbs },
                range: profile_range,
                against: cap == 0,
            };
            cap_loops[cap].push(push_extrusion_loop(
                ir,
                annotations,
                suffix,
                face,
                vec![use_],
            )?);
        }

        let path_range = crate::extrusion::PATH_RANGE;
        let [path_start, path_end] = path_range;
        let seam_line = NurbsCurve::from_lanes(
            1,
            cadmpeg_ir::geometry::nurbs::linear_knots(path_range),
            boundary.seam.map(FinitePoint3::get).to_vec(),
            None,
            false,
        )
        .map_err(|error| staging(&error))?;
        let seam_curve = push_derived_curve(
            ir,
            annotations,
            lateral_key.clone().then(cadmpeg_ir::identity_key!(".seam")),
            seam_line,
            association,
        );
        let seam = cadmpeg_ir::ids::EdgeId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "edge"),
            lateral_key.clone().then(cadmpeg_ir::identity_key!(".seam")),
        );
        annotate_derived(annotations, &seam);
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertices[0].clone(),
                vertices[1].clone(),
            )),
            ..Edge::new(
                seam.clone(),
                cadmpeg_ir::topology::EdgeCarrier::new(Some(seam_curve), Some(path_range))
                    .map_err(|error| staging(&error))?,
            )
        });
        let [profile_start, profile_end] = profile_range;
        let along_profile = (Point2::new(1.0, 0.0), profile_range);
        let along_path = (Point2::new(0.0, 1.0), path_range);
        let mut uses = Vec::new();
        for (index, (edge, origin, (direction, range), against)) in [
            (&rims[0], Point2::new(0.0, path_start), along_profile, false),
            (&seam, Point2::new(profile_end, 0.0), along_path, false),
            (&rims[1], Point2::new(0.0, path_end), along_profile, true),
            (&seam, Point2::new(profile_start, 0.0), along_path, true),
        ]
        .into_iter()
        .enumerate()
        {
            uses.push(ExtrusionUse {
                key: lateral_key
                    .clone()
                    .then(cadmpeg_ir::identity_key!(".side-"))
                    .then(index),
                edge: edge.clone(),
                pcurve: PcurveGeometry::Line(
                    cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(origin, direction)
                        .map_err(|error| staging(&error))?,
                ),
                range,
                against,
            });
        }
        let face = cadmpeg_ir::ids::FaceId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "face"),
            lateral_key.clone(),
        );
        let boundary_loop = push_extrusion_loop(ir, annotations, lateral_key, face.clone(), uses)?;
        annotate_derived(annotations, &face);
        ir.geometry.faces.push(Face {
            color: display.color,
            ..Face::new(
                face,
                shell_id.clone(),
                surface,
                Sense::Forward,
                cadmpeg_ir::topology::FaceLoops::unspecified(vec![boundary_loop]),
            )
        });
    }
    for (cap, loops) in cap_loops.into_iter().enumerate() {
        if !extrusion.caps[cap] {
            continue;
        }
        // The first profile is the outer one.
        let mut loops = loops.into_iter();
        let outer = loops
            .next()
            .ok_or_else(|| staging(&"the extrusion has no profile"))?;
        let frame = cadmpeg_ir::scalar::OrthonormalFrame3::from_units(
            extrusion.cap_normals[cap],
            extrusion.cap_u_axes[cap],
        )
        .ok_or_else(|| staging(&"the cap normal and U axis form no orthonormal frame"))?;
        let origin = FinitePoint3::new(extrusion.cap_origins[cap])
            .ok_or_else(|| staging(&"the cap origin is not finite"))?;
        let surface = cadmpeg_ir::ids::SurfaceId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "surface"),
            cap_key(cap),
        );
        let face = cadmpeg_ir::ids::FaceId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "face"),
            cap_key(cap),
        );
        annotate_derived(annotations, &surface);
        annotate_derived(annotations, &face);
        ir.geometry.surfaces.push(Surface {
            source_object: Some(association.clone()),
            ..Surface::new(
                surface.clone(),
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::new(origin, frame),
                )),
            )
        });
        ir.geometry.faces.push(Face {
            color: display.color,
            ..Face::new(
                face,
                shell_id.clone(),
                surface,
                face_sense(cap == 0),
                cadmpeg_ir::topology::FaceLoops::classified(outer, loops.collect()),
            )
        });
    }
    cadmpeg_ir::topology::radial_rings::link(&mut ir.geometry.coedges[first_coedge..]);
    annotate_derived(annotations, &shell_id);
    annotate_derived(annotations, &region_id);
    annotate_derived(annotations, &body_id);
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    ir.geometry.bodies.push(Body {
        name: display.name.clone(),
        color: display.color,
        visible: display.visible,
        ..Body::new(
            body_id.clone(),
            if extrusion.caps == [true, true] {
                BodyKind::Solid
            } else {
                BodyKind::Sheet
            },
        )
    });
    Ok(body_id.to_string())
}

fn push_derived_curve(
    ir: &mut CadIr,
    annotations: &mut impl ExactnessTarget,
    key: IdentityKey,
    curve: NurbsCurve,
    association: &SourceObjectAssociation,
) -> cadmpeg_ir::ids::CurveId {
    let id = cadmpeg_ir::ids::CurveId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "object", "curve"),
        key,
    );
    annotate_derived(annotations, &id);
    ir.geometry.curves.push(Curve {
        source_object: Some(association.clone()),
        ..Curve::new(
            id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
        )
    });
    id
}

/// One use of an edge in a loop of an extrusion body, over `range` of its
/// pcurve.
struct ExtrusionUse {
    key: IdentityKey,
    edge: cadmpeg_ir::ids::EdgeId,
    pcurve: PcurveGeometry,
    range: [f64; 2],
    against: bool,
}

fn push_extrusion_loop(
    ir: &mut CadIr,
    annotations: &mut impl ExactnessTarget,
    key: IdentityKey,
    face: cadmpeg_ir::ids::FaceId,
    uses: Vec<ExtrusionUse>,
) -> Result<cadmpeg_ir::ids::LoopId, CandidateError> {
    let loop_id = cadmpeg_ir::ids::LoopId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "object", "loop"),
        key,
    );
    let mut ring = Vec::new();
    for use_ in uses {
        let coedge = cadmpeg_ir::ids::CoedgeId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "coedge"),
            use_.key.clone(),
        );
        let pcurve = cadmpeg_ir::ids::PcurveId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "object", "pcurve"),
            use_.key,
        );
        annotate_derived(annotations, &coedge);
        annotate_derived(annotations, &pcurve);
        ir.geometry.pcurves.push(Pcurve {
            id: pcurve.clone(),
            geometry: use_.pcurve,
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                None,
                cadmpeg_ir::scalar::FiniteVector::new(use_.range),
                None,
            ),
        });
        ir.geometry.coedges.push(Coedge {
            pcurves: vec![
                cadmpeg_ir::topology::PcurveUse::over(pcurve, use_.range, use_.against)
                    .map_err(|error| error.to_string())?,
            ],
            ..Coedge::new(
                coedge.clone(),
                loop_id.clone(),
                use_.edge,
                coedge.clone(),
                face_sense(use_.against),
            )
        });
        ring.push(coedge);
    }
    annotate_derived(annotations, &loop_id);
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face,
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(ring, Vec::new())
                .map_err(|error| error.to_string())?,
        ),
    });
    Ok(loop_id)
}

#[derive(Debug)]
pub(crate) struct BrepDraft {
    kind: BrepTransferKind,
    pub(crate) draft: ModelDraft<DraftAccounting>,
    links: Vec<String>,
    pub(crate) warnings: Diagnostics,
    pub(crate) typed_losses: Vec<LossNote>,
}

impl Default for BrepDraft {
    fn default() -> Self {
        Self {
            kind: BrepTransferKind::FullTopology,
            draft: ModelDraft::new().with_accounting(),
            links: Vec::new(),
            warnings: Diagnostics::default(),
            typed_losses: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BrepTransferKind {
    FullTopology,
    FreeCarrierFallback,
}

pub(crate) struct BrepTransferInput<'a> {
    pub(crate) expand: crate::mesh::MeshExpand<'a>,
    pub(crate) data: &'a [u8],
    pub(crate) archive: ArchiveVersion,
    pub(crate) writer_version: Option<i64>,
    pub(crate) brep: &'a crate::brep::ValidatedRawBrep,
    pub(crate) key: &'a str,
    pub(crate) association: &'a SourceObjectAssociation,
    pub(crate) display: &'a ObjectDisplay,
    pub(crate) scale: MillimeterScale,
    pub(crate) mesh_budget: &'a mut crate::mesh::MeshBudget,
}

struct BrepCarrierInput<'a> {
    expand: crate::mesh::MeshExpand<'a>,
    data: &'a [u8],
    archive: ArchiveVersion,
    writer_version: Option<i64>,
    raw: &'a crate::brep::RawBrep,
    key: &'a str,
    association: &'a SourceObjectAssociation,
    scale: MillimeterScale,
    mesh_budget: &'a mut crate::mesh::MeshBudget,
}

struct BrepCarrierDraft {
    staged: BrepDraft,
    c3: HashMap<usize, StagedBrepCurve>,
    surfaces: HashMap<usize, StagedBrepSurface>,
    child_cause: Option<String>,
}

struct StagedBrepSurface {
    id: cadmpeg_ir::ids::SurfaceId,
    plane_parameterization: Option<crate::surfaces::PlaneParameterization>,
    chart: ArcChart,
}

struct StagedBrepCurve {
    id: cadmpeg_ir::ids::CurveId,
    arcs: CoordinateArcs,
}

struct BrepStageContext<'a> {
    ctx: &'a cadmpeg_core::decode::DecodeContext<'a>,
    key: &'a str,
    association: &'a SourceObjectAssociation,
}

impl BrepDraft {
    fn mesh_cache_slot_dropped(
        &mut self,
        kind: &str,
        index: usize,
        error: &impl std::fmt::Display,
    ) {
        self.warnings.push_coded(
            RhinoLossCode::BrepMeshCacheDegraded,
            format_args!("invalid {kind} mesh cache slot {index}: {error}"),
        );
    }

    fn free_carrier_fallback(mut self, cause: impl std::fmt::Display) -> Self {
        self.kind = BrepTransferKind::FreeCarrierFallback;
        let mut emitted = BTreeSet::new();
        for id in self
            .draft
            .geometry()
            .curves
            .iter()
            .map(|value| value.id.as_str())
            .chain(
                self.draft
                    .geometry()
                    .surfaces
                    .iter()
                    .map(|value| value.id.as_str()),
            )
            .chain(
                self.draft
                    .model()
                    .tessellations
                    .iter()
                    .map(|value| value.id.as_str()),
            )
            .chain(
                self.draft
                    .geometry()
                    .procedural_curves
                    .iter()
                    .map(|value| value.id.as_str()),
            )
            .chain(
                self.draft
                    .geometry()
                    .procedural_surfaces
                    .iter()
                    .map(|value| value.id.as_str()),
            )
        {
            if !emitted.contains(id) {
                emitted.insert(id.to_owned());
            }
        }
        self.links.retain(|id| emitted.contains(id));
        self.draft.retain_exactness(|id| emitted.contains(id));
        let geometry = self.draft.geometry_mut();
        geometry.bodies.clear();
        geometry.regions.clear();
        geometry.shells.clear();
        geometry.faces.clear();
        geometry.loops.clear();
        geometry.coedges.clear();
        geometry.edges.clear();
        geometry.vertices.clear();
        geometry.points.clear();
        geometry.pcurves.clear();
        self.warnings.push_coded(
            RhinoLossCode::TopologyBrepFallback,
            format_args!("Brep topology fallback: {cause}"),
        );
        self
    }
}

pub(crate) fn admit_brep_draft(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    tolerances: cadmpeg_ir::units::Tolerances,
    mut staged: BrepDraft,
) -> Result<BrepDraft, cadmpeg_core::CodecError> {
    if !matches!(staged.kind, BrepTransferKind::FullTopology) {
        return Ok(staged);
    }
    let mut candidate = CadIr::empty();
    candidate.tolerances = tolerances;
    candidate.geometry = staged.draft.geometry().clone();
    candidate.model = staged.draft.model().clone();
    let report = cadmpeg_check::validate::admit::admit_with_annotations(
        ctx,
        &candidate,
        &cadmpeg_ir::Annotations::default(),
        cadmpeg_check::validate::admit::DRAFT_CORE,
    )?;
    if report.is_ok() {
        return Ok(staged);
    }
    let findings = validation_findings(&report);
    if let Some((dropped_by_coedge, unreferenced_pcurves)) =
        drop_failing_coedge_pcurves(&mut candidate.geometry, &report)
    {
        let recheck = cadmpeg_check::validate::admit::admit_with_annotations(
            ctx,
            &candidate,
            &cadmpeg_ir::Annotations::default(),
            cadmpeg_check::validate::admit::DRAFT_CORE,
        )?;
        if recheck.is_ok() {
            *staged.draft.geometry_mut() = candidate.geometry;
            staged
                .links
                .retain(|id| !unreferenced_pcurves.contains(id.as_str()));
            staged.draft.retain_exactness(|id| {
                !unreferenced_pcurves.contains(id)
                    && !dropped_by_coedge.iter().any(|(coedge, ..)| coedge == id)
            });
            for (coedge_id, pcurves, reason) in dropped_by_coedge {
                staged.warnings.push_coded(
                    RhinoLossCode::TrimPcurveDropped,
                    format_args!(
                        "dropped pcurve(s) [{}] from coedge {coedge_id} while keeping the Brep \
                         body: {reason}",
                        pcurves.join(", "),
                    ),
                );
            }
            return Ok(staged);
        }
    }
    Ok(staged.free_carrier_fallback(format_args!(
        "Brep failed geometric consistency validation: {findings}"
    )))
}

const PCURVE_MISS_RULE: &str = "geometry_consistency.pcurve-mapped-through-face-surface-misses";
const PCURVE_AGAINST_RULE: &str = "geometry_consistency.pcurve-interval-runs-against-coedge";

type DroppedPcurves = (
    Vec<(String, Vec<String>, String)>,
    std::collections::BTreeSet<String>,
);

fn drop_failing_coedge_pcurves(
    geometry: &mut cadmpeg_ir::brep::Topology,
    report: &cadmpeg_ir::report::check::ValidationReport,
) -> Option<DroppedPcurves> {
    let coedge_ids: std::collections::HashSet<&str> = geometry
        .coedges
        .iter()
        .map(|coedge| coedge.id.as_str())
        .collect();
    let mut failing: std::collections::BTreeMap<String, Vec<String>> =
        std::collections::BTreeMap::new();
    for finding in &report.findings {
        if finding.severity != cadmpeg_ir::report::Severity::Error {
            continue;
        }
        let rule = finding.rule.as_str();
        if rule != PCURVE_MISS_RULE && rule != PCURVE_AGAINST_RULE {
            return None;
        }
        let entity = finding.entity.as_deref()?;
        if !coedge_ids.contains(entity) {
            return None;
        }
        failing
            .entry(entity.to_owned())
            .or_default()
            .push(finding.message.clone());
    }
    if failing.is_empty() {
        return None;
    }
    let mut dropped_by_coedge = Vec::new();
    let mut candidate_pcurves = std::collections::BTreeSet::new();
    for coedge in &mut geometry.coedges {
        let Some(reasons) = failing.remove(coedge.id.as_str()) else {
            continue;
        };
        if coedge.pcurves.is_empty() {
            return None;
        }
        let pcurves: Vec<String> = coedge
            .pcurves
            .drain(..)
            .map(|use_| {
                let id = use_.pcurve.as_str().to_owned();
                candidate_pcurves.insert(id.clone());
                id
            })
            .collect();
        dropped_by_coedge.push((coedge.id.as_str().to_owned(), pcurves, reasons.join("; ")));
    }
    if dropped_by_coedge.is_empty() || !failing.is_empty() {
        return None;
    }
    let mut still_used = std::collections::HashSet::new();
    for coedge in &geometry.coedges {
        for use_ in &coedge.pcurves {
            still_used.insert(use_.pcurve.as_str());
        }
    }
    for loop_ in &geometry.loops {
        for use_ in loop_.vertex_pcurves() {
            still_used.insert(use_.pcurve.as_str());
        }
    }
    let unreferenced: std::collections::BTreeSet<String> = candidate_pcurves
        .into_iter()
        .filter(|id| !still_used.contains(id.as_str()))
        .collect();
    if !unreferenced.is_empty() {
        geometry
            .pcurves
            .retain(|pcurve| !unreferenced.contains(pcurve.id.as_str()));
    }
    Some((dropped_by_coedge, unreferenced))
}

fn stage_brep_carriers(
    input: BrepCarrierInput<'_>,
) -> Result<BrepCarrierDraft, crate::geometry_error::GeometryError> {
    let BrepCarrierInput {
        expand,
        data,
        archive,
        writer_version,
        raw,
        key,
        association,
        scale,
        mesh_budget,
    } = input;
    let mut staged = BrepDraft::default();
    let mut procedural_admission =
        cadmpeg_ir::brep::procedural::ProceduralIndex::new(staged.draft.geometry_mut());
    let mut c3 = HashMap::new();
    let mut surfaces = HashMap::new();
    let mut child_cause = None;
    for (kind, slots) in [
        ("render", &raw.render_meshes),
        ("analysis", &raw.analysis_meshes),
    ] {
        for (index, slot) in slots.iter().enumerate() {
            let Some(slot) = slot.as_ref() else {
                continue;
            };
            let id = format!("rhino:object:tessellation#{key}.{kind}-{index}");
            match crate::mesh::decode(
                expand,
                data,
                slot.mesh.class_data_range.clone(),
                archive,
                crate::mesh::MeshDecodeOptions {
                    writer_version,
                    association: Some(association.clone()),
                    id: crate::mesh::MeshId::Ready(
                        cadmpeg_ir::ids::TessellationId::mint(id).map_err(|error| {
                            cadmpeg_core::CodecError::Malformed(error.to_string())
                        })?,
                    ),
                    scale,
                    userdata: &slot.userdata,
                },
                mesh_budget,
            ) {
                Ok(mut mesh) => {
                    staged.warnings.append(&mut mesh.warnings);
                    if let Some(field) = mesh.computed_field() {
                        staged.draft.derived_field(&mesh.tessellation.id, field);
                    }
                    staged.links.push(mesh.tessellation.id.to_string());
                    staged
                        .draft
                        .model_mut()
                        .tessellations
                        .push(mesh.tessellation);
                }
                Err(error) if error.is_limit() => return Err(error),
                Err(error) => staged.mesh_cache_slot_dropped(kind, index, &error),
            }
        }
    }
    for (index, child) in raw
        .c3
        .iter()
        .enumerate()
        .filter_map(|(index, child)| child.as_ref().map(|child| (index, child)))
    {
        let decoded = child
            .decode_in(
                expand.ctx(),
                data,
                crate::curves::CurveSpace::Model(scale),
                archive,
            )
            .map(std::borrow::Cow::into_owned);
        match decoded {
            Ok(crate::curves::DecodedGeometry::Curve { curve }) => {
                curve.append_warnings(
                    expand.ctx(),
                    &mut staged.warnings,
                    Some(format_args!("C3 slot {index}")),
                )?;
                let arcs = curve.arcs();
                let id = match stage_curve_tree(
                    &mut staged,
                    curve,
                    &format!("c3-{index}"),
                    &BrepStageContext {
                        ctx: expand.ctx(),
                        key,
                        association,
                    },
                ) {
                    Ok(id) => id,
                    Err(error) if error.is_limit() => return Err(error),
                    Err(error) => {
                        child_cause = Some(format!("C3 slot {index}: {error}"));
                        continue;
                    }
                };

                c3.insert(index, StagedBrepCurve { id, arcs });
            }
            Ok(_) => {
                child_cause = Some(format!("C3 slot {index} is not a curve"));
            }
            Err(error) if error.is_limit() => return Err(error),
            Err(error) => {
                child_cause = Some(format!("C3 slot {index}: {error}"));
            }
        }
    }
    for (index, child) in raw
        .surfaces
        .iter()
        .enumerate()
        .filter_map(|(index, child)| child.as_ref().map(|child| (index, child)))
    {
        let decoded = child
            .decode_in(
                expand.ctx(),
                data,
                crate::curves::CurveSpace::Model(scale),
                archive,
            )
            .map(std::borrow::Cow::into_owned);
        match decoded {
            Ok(crate::curves::DecodedGeometry::Surface {
                surface: crate::surfaces::DecodedSurface::Typed { geometry },
                warnings,
            }) => {
                for warning in warnings {
                    staged.warnings.push_coded(
                        warning.code,
                        format_args!("surface slot {index}: {}", warning.message),
                    );
                }
                let plane_parameterization = geometry.plane_parameterization();
                let surface_key = match IdentityKey::try_new(key.to_owned()) {
                    Ok(key) => key,
                    Err(error) => {
                        child_cause = Some(format!("surface slot {index}: {error}"));
                        continue;
                    }
                };
                let id = cadmpeg_ir::ids::SurfaceId::compose(
                    &cadmpeg_ir::identity_namespace!("rhino", "object", "surface"),
                    surface_key
                        .then(cadmpeg_ir::identity_key!(".slot-"))
                        .then(index),
                );
                staged.draft.geometry_mut().surfaces.push(Surface {
                    source_object: Some(association.clone()),
                    ..Surface::new(id.clone(), geometry.into_geometry())
                });
                surfaces.insert(
                    index,
                    StagedBrepSurface {
                        id,
                        plane_parameterization,
                        chart: ArcChart::default(),
                    },
                );
            }
            Ok(crate::curves::DecodedGeometry::Surface {
                surface:
                    crate::surfaces::DecodedSurface::Procedural {
                        geometry,
                        definition,
                    },
                warnings,
            }) => {
                for warning in warnings {
                    staged.warnings.push_coded(
                        warning.code,
                        format_args!("surface slot {index}: {}", warning.message),
                    );
                }
                for child in definition.children() {
                    child.append_warnings(
                        expand.ctx(),
                        &mut staged.warnings,
                        Some(format_args!("surface slot {index}")),
                    )?;
                }
                let chart = definition.chart();
                match stage_brep_procedural_surface(
                    &mut procedural_admission,
                    &mut staged,
                    index,
                    geometry,
                    definition,
                    &BrepStageContext {
                        ctx: expand.ctx(),
                        key,
                        association,
                    },
                ) {
                    Ok(id) => {
                        surfaces.insert(
                            index,
                            StagedBrepSurface {
                                id,
                                plane_parameterization: None,
                                chart,
                            },
                        );
                    }
                    Err(error) if error.is_limit() => return Err(error),
                    Err(error) => {
                        child_cause = Some(format!("surface slot {index}: {error}"));
                    }
                }
            }
            Ok(_) => {
                child_cause = Some(format!("surface slot {index} is not a surface"));
            }
            Err(error) if error.is_limit() => return Err(error),
            Err(error) => {
                child_cause = Some(format!("surface slot {index}: {error}"));
            }
        }
    }
    let geometry = staged.draft.geometry_mut();
    for source in geometry
        .surfaces
        .iter_mut()
        .filter_map(|surface| surface.source_object.as_mut())
        .chain(
            geometry
                .curves
                .iter_mut()
                .filter_map(|curve| curve.source_object.as_mut()),
        )
    {
        source.geometry_role = Some(cadmpeg_ir::SourceGeometryRole::Support);
    }
    Ok(BrepCarrierDraft {
        staged,
        c3,
        surfaces,
        child_cause,
    })
}

fn stage_invalid_brep(
    input: BrepCarrierInput<'_>,
    semantic_error: &crate::geometry_error::GeometryError,
) -> Result<BrepDraft, crate::geometry_error::GeometryError> {
    let carriers = stage_brep_carriers(input)?;
    Ok(finish_brep_fallback(carriers.staged, semantic_error))
}

pub(crate) fn stage_brep(
    input: BrepTransferInput<'_>,
) -> Result<BrepDraft, crate::geometry_error::GeometryError> {
    let BrepTransferInput {
        expand,
        data,
        archive,
        writer_version,
        brep,
        key,
        association,
        display,
        scale,
        mesh_budget,
    } = input;
    let key = IdentityKey::try_new(key.to_owned())
        .map_err(|error| crate::geometry_error::GeometryError::unpositioned(error.to_string()))?;
    let raw = brep.raw();
    let resolved = brep.resolved();
    let BrepCarrierDraft {
        mut staged,
        c3,
        surfaces,
        child_cause,
    } = stage_brep_carriers(BrepCarrierInput {
        expand,
        data,
        archive,
        writer_version,
        raw,
        key: key.as_str(),
        association,
        scale,
        mesh_budget,
    })?;
    let ctx = expand.ctx();
    if let Some(cause) = child_cause {
        return Ok(finish_brep_fallback(staged, cause));
    }
    let DecodedPcurves {
        ids: c2,
        values: pcurves,
        computed: computed_pcurves,
        warnings: mut pcurve_warnings,
    } = decode_pcurves(
        expand.ctx(),
        data,
        archive,
        raw,
        resolved,
        key.as_str(),
        &surfaces,
    )?;
    staged.warnings.append(&mut pcurve_warnings);
    staged.draft.geometry_mut().pcurves = pcurves;
    let body_id = unplaced::object_body_ids(&key).body;
    let mut vertex_ids = Vec::new();

    for (index, vertex) in raw.vertices.iter().enumerate() {
        let point_id = {
            Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::ids::PointId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "point"),
                key.clone()
                    .then(cadmpeg_ir::identity_key!(".vertex-"))
                    .then(index),
            ))
        }?;
        let vertex_id = {
            Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::ids::VertexId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "vertex"),
                key.clone()
                    .then(cadmpeg_ir::identity_key!(".slot-"))
                    .then(index),
            ))
        }?;
        let position =
            crate::settings::scaled_point(vertex.point.get(), scale).map_err(|unscaled| {
                unscaled.charge(crate::geometry_error::GeometryError::unpositioned(
                    "scaled Brep vertex coordinate is invalid",
                ))
            })?;
        staged.draft.geometry_mut().points.push(Point::new(
            point_id.clone(),
            position,
            Some(association.clone()),
        ));
        staged.draft.geometry_mut().vertices.push(Vertex {
            tolerance: scaled_tolerance(resolved.vertices[index].tolerance, scale)?,
            ..Vertex::new(vertex_id.clone(), point_id)
        });
        vertex_ids.push(vertex_id);
    }
    let mut edge_ids = Vec::new();

    for (index, edge) in raw.edges.iter().enumerate() {
        let id = {
            Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::ids::EdgeId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "edge"),
                key.clone()
                    .then(cadmpeg_ir::identity_key!(".slot-"))
                    .then(index),
            ))
        }?;
        let curve = c3.get(&resolved.edges[index].curve);
        let range = interval_is_stated(edge.proxy_domain).then(|| {
            curve.map_or_else(
                || SplineRange {
                    ends: edge.proxy_domain.0.get(),
                    moved: false,
                },
                |curve| spline_range(edge.proxy_domain, &curve.arcs),
            )
        });
        if range.is_some_and(|range| range.moved) {
            staged
                .draft
                .derived_field(&id, cadmpeg_ir::field_name!("carrier.param_range"));
        }
        let vertices = edge_vertices(edge, &resolved.edges[index]);
        staged.draft.geometry_mut().edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                vertex_ids[vertices[0]].clone(),
                vertex_ids[vertices[1]].clone(),
            )),
            tolerance: scaled_tolerance(resolved.edges[index].tolerance, scale)?,
            ..Edge::new(
                id.clone(),
                cadmpeg_ir::topology::EdgeCarrier::new(
                    curve.map(|curve| curve.id.clone()),
                    range.map(|range| range.ends),
                )
                .map_err(crate::geometry_error::GeometryError::unpositioned)?,
            )
        });
        edge_ids.push(id);
    }
    let components = face_components(resolved);
    let grouping = region_shell_groups(expand.ctx(), raw, resolved, &components)?;
    let free_vertex_indices = brep_free_vertex_indices(expand.ctx(), resolved)?;
    if !free_vertex_indices.is_empty() && grouping.shells.len() != 1 {
        return Ok(finish_brep_fallback(
            staged,
            "Brep free vertices have no unique shell membership",
        ));
    }
    let mut free_vertex_ids = Vec::new();
    for index in &free_vertex_indices {
        free_vertex_ids.push(Ok::<_, cadmpeg_core::CodecError>(
            cadmpeg_ir::ids::VertexId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "vertex"),
                key.clone()
                    .then(cadmpeg_ir::identity_key!(".slot-"))
                    .then(*index),
            ),
        )?);
    }
    if grouping.fallback {
        staged.warnings.push_coded(
            RhinoLossCode::TopologyBrepFallback,
            format_args!(
                "Brep 3.3 region topology was not representable; incidence-derived shells used"
            ),
        );
    }
    let mut face_ids = Vec::new();
    let mut pending_faces = Vec::new();

    for (index, face) in raw.faces.iter().enumerate() {
        let surface = surfaces
            .get(&resolved.faces[index].surface)
            .map(|surface| surface.id.clone())
            .ok_or_else(|| {
                crate::geometry_error::error(face.source_range.start, "surface child missing")
            })?;
        let component = grouping.face_groups[index];
        let id = {
            Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::ids::FaceId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "face"),
                key.clone()
                    .then(cadmpeg_ir::identity_key!(".slot-"))
                    .then(index),
            ))
        }?;
        pending_faces.push((
            id.clone(),
            brep_shell_id(&key, component, grouping.fallback),
            surface,
            face_sense(face.reversed_surface),
            face.color.map(color),
        ));
        face_ids.push(id);
    }
    let mut loop_ids = Vec::new();
    let mut written_trims =
        ctx.alloc_filled(raw.trims.len(), false, "Rhino staged Brep written trims")?;

    for (index, loop_record) in resolved.loops.iter().enumerate() {
        let id = {
            Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::ids::LoopId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "loop"),
                key.clone()
                    .then(cadmpeg_ir::identity_key!(".slot-"))
                    .then(index),
            ))
        }?;
        let face_id = face_ids[loop_record.face].clone();
        // A 3DM loop runs counterclockwise in its surface's parameters; on a
        // reversed face the CADIR loop runs the other way. A trim uses its C2
        // curve over the proxy domain, against the curve where the proxy is
        // reversed.
        let face_reversed = raw.faces[loop_record.face].reversed_surface;
        let mut coedges = Vec::new();
        for trim_index in &loop_record.trims {
            let trim = &raw.trims[*trim_index];
            let trim_refs = &resolved.trims[*trim_index];
            let coedge_id = {
                Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::ids::CoedgeId::compose(
                    &cadmpeg_ir::identity_namespace!("rhino", "object", "coedge"),
                    key.clone()
                        .then(cadmpeg_ir::identity_key!(".slot-"))
                        .then(*trim_index),
                ))
            }?;
            let edge_id = if let Some(edge) = trim_refs.edge {
                edge_ids.get(edge).cloned().ok_or_else(|| {
                    crate::geometry_error::error(trim.source_range.start, "trim edge missing")
                })?
            } else {
                let synthetic_id = {
                    Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::ids::EdgeId::compose(
                        &cadmpeg_ir::identity_namespace!("rhino", "object", "edge"),
                        key.clone()
                            .then(cadmpeg_ir::identity_key!(".singular-"))
                            .then(*trim_index),
                    ))
                }?;
                if !written_trims[*trim_index] {
                    staged.draft.geometry_mut().edges.push(Edge {
                        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                            vertex_ids[trim_refs.vertices[0]].clone(),
                            vertex_ids[trim_refs.vertices[0]].clone(),
                        )),
                        tolerance: scaled_tolerance(trim_refs.model_tolerance, scale)?,
                        ..Edge::new(
                            synthetic_id.clone(),
                            cadmpeg_ir::topology::EdgeCarrier::unbounded(None),
                        )
                    });
                }
                synthetic_id
            };
            let pcurve = if trim.trim_type == crate::brep::RawTrimKind::PointOnSurface {
                None
            } else {
                c2.get(trim_index).cloned()
            };
            written_trims[*trim_index] = true;
            let mut pcurves = Vec::new();
            if let Some((pcurve, range)) = pcurve {
                let against = trim.proxy_reversed != face_reversed;
                let use_ = match range {
                    Some(range) => {
                        if range.moved {
                            staged.draft.derived_field(
                                &coedge_id,
                                cadmpeg_ir::field_name!("pcurves.0.parameter_range"),
                            );
                        }
                        cadmpeg_ir::topology::PcurveUse::over(pcurve, range.ends, against).map_err(
                            |error| {
                                crate::geometry_error::error(
                                    trim.source_range.start,
                                    error.to_string(),
                                )
                            },
                        )?
                    }
                    None => cadmpeg_ir::topology::PcurveUse::new(pcurve),
                };
                pcurves.push(use_);
            }
            staged.draft.geometry_mut().coedges.push(Coedge {
                pcurves,
                ..Coedge::new(
                    coedge_id.clone(),
                    id.clone(),
                    edge_id,
                    coedge_id.clone(),
                    coedge_sense(
                        trim.reversed_3d,
                        trim_refs
                            .edge
                            .is_some_and(|edge| raw.edges[edge].proxy_reversed),
                        face_reversed,
                    ),
                )
            });
            coedges.push(coedge_id);
        }
        if face_reversed {
            coedges.reverse();
        }
        staged.draft.geometry_mut().loops.push(Loop {
            id: id.clone(),
            face: face_id.clone(),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()).map_err(|error| {
                    crate::geometry_error::GeometryError::unpositioned(error.to_string())
                })?,
            ),
        });

        loop_ids.push(id);
    }
    for (face_index, (id, shell, surface, sense, color)) in pending_faces.into_iter().enumerate() {
        staged.draft.geometry_mut().faces.push(Face {
            color,
            ..Face::new(
                id,
                shell,
                surface,
                sense,
                face_loops(raw, &resolved.faces[face_index], &loop_ids),
            )
        });
    }
    radial_rings::link(&mut staged.draft.geometry_mut().coedges);
    let mut regions: Vec<Region> = Vec::new();
    let mut region_indices = HashMap::<_, usize>::new();

    for (component, shell) in grouping.shells.iter().enumerate() {
        let region_label = shell.region;
        let region_id = brep_region_id(&key, region_label, grouping.fallback);
        let shell_id = brep_shell_id(&key, component, grouping.fallback);
        let mut shell_faces = Vec::new();
        for index in &shell.faces {
            shell_faces.push(face_ids[*index].clone());
        }
        let shell_free_vertices = if component == 0 {
            std::mem::take(&mut free_vertex_ids)
        } else {
            Vec::new()
        };
        if shell_faces.is_empty() && shell_free_vertices.is_empty() {
            return Err(crate::geometry_error::GeometryError::unpositioned(
                cadmpeg_ir::members::BodySelectionError::Empty.to_string(),
            ));
        }
        staged.draft.geometry_mut().shells.push(Shell::with_members(
            shell_id.clone(),
            region_id.clone(),
            Vec::new(),
            shell_free_vertices,
        ));
        if let Some(&index) = region_indices.get(&region_id) {
            regions[index].push_shell(shell_id);
        } else {
            region_indices.insert(region_id.clone(), regions.len());
            regions.push(Region::new(region_id, body_id.clone(), vec![shell_id]));
        }
    }
    staged.draft.geometry_mut().regions = regions;
    let mut body_regions = Vec::new();
    for region in &staged.draft.geometry().regions {
        body_regions.push(region.id.clone());
    }
    let (body_kind, body_kind_substituted) = brep.body_kind(writer_version);
    if let Some(loss) = body_kind_substituted {
        staged.typed_losses.push(loss);
    }

    staged.draft.geometry_mut().bodies.push(Body {
        name: display.name.clone(),
        color: display.color,
        visible: display.visible,
        ..Body::new(
            body_id.clone(),
            match body_kind {
                crate::brep::BrepBodyKind::Solid => BodyKind::Solid,
                crate::brep::BrepBodyKind::Sheet => BodyKind::Sheet,
            },
        )
    });

    for curve in &staged.draft.geometry().curves {
        staged.links.push(format!("{}", curve.id));
    }
    for surface in &staged.draft.geometry().surfaces {
        staged.links.push(format!("{}", surface.id));
    }
    staged.links.push(format!("{body_id}"));
    let (derived_ids, inferred_ids) = {
        let geometry = staged.draft.geometry();
        let mut derived = Vec::new();
        let mut inferred = Vec::new();
        macro_rules! append_ids {
            ($target:expr, $field:ident) => {
                for value in &geometry.$field {
                    $target.push(cadmpeg_ir::annotations::AnnotationKey::from(&value.id));
                }
            };
        }
        if grouping.fallback {
            append_ids!(inferred, regions);
            append_ids!(inferred, shells);
        } else {
            if raw.regions.is_empty() {
                append_ids!(derived, regions);
            }
            append_ids!(derived, shells);
        }
        for ((raw_vertex, vertex), point) in raw
            .vertices
            .iter()
            .zip(&geometry.vertices)
            .zip(&geometry.points)
        {
            if raw_vertex.source_range.is_empty() {
                derived.push((&vertex.id).into());
                derived.push((&point.id).into());
            }
        }
        for (index, edge) in geometry.edges.iter().enumerate() {
            if raw
                .edges
                .get(index)
                .is_none_or(|raw_edge| raw_edge.source_range.is_empty())
            {
                derived.push((&edge.id).into());
            }
        }
        derived.extend(computed_pcurves.iter().map(Into::into));
        (derived, inferred)
    };
    for id in derived_ids {
        staged.draft.exactness(id, Exactness::Derived);
    }
    for id in inferred_ids {
        staged.draft.exactness(id, Exactness::Inferred);
    }
    scale_plane_pcurves(&mut staged, scale)?;
    Ok(staged)
}

fn brep_shell_id(key: &IdentityKey, component: usize, fallback: bool) -> cadmpeg_ir::ids::ShellId {
    let prefix = if fallback {
        cadmpeg_ir::identity_key!(".incidence-component-")
    } else {
        cadmpeg_ir::identity_key!(".component-")
    };
    cadmpeg_ir::ids::ShellId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "object", "shell"),
        key.clone().then(prefix).then(component),
    )
}

fn brep_region_id(key: &IdentityKey, region: usize, fallback: bool) -> cadmpeg_ir::ids::RegionId {
    let prefix = if fallback {
        cadmpeg_ir::identity_key!(".incidence-")
    } else {
        cadmpeg_ir::identity_key!(".slot-")
    };
    cadmpeg_ir::ids::RegionId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "object", "region"),
        key.clone().then(prefix).then(region),
    )
}

fn face_loops(
    raw: &crate::brep::RawBrep,
    face: &crate::brep::ResolvedFace,
    ids: &[cadmpeg_ir::ids::LoopId],
) -> cadmpeg_ir::topology::FaceLoops {
    use crate::brep::RawLoopKind;

    let classified =
        face.loops
            .iter()
            .enumerate()
            .all(|(position, index)| match raw.loops[*index].loop_type {
                RawLoopKind::Outer => position == 0,
                RawLoopKind::Inner | RawLoopKind::Slit => position != 0,
                _ => false,
            });
    let mut loops = face.loops.iter().map(|index| ids[*index].clone());
    match loops.next() {
        Some(outer) if classified => {
            cadmpeg_ir::topology::FaceLoops::classified(outer, loops.collect())
        }
        first => {
            cadmpeg_ir::topology::FaceLoops::unspecified(first.into_iter().chain(loops).collect())
        }
    }
}

fn finish_brep_fallback(mut staged: BrepDraft, cause: impl std::fmt::Display) -> BrepDraft {
    for id in staged
        .draft
        .geometry()
        .curves
        .iter()
        .map(|curve| curve.id.as_str())
        .chain(
            staged
                .draft
                .geometry()
                .surfaces
                .iter()
                .map(|surface| surface.id.as_str()),
        )
    {
        staged.links.push(id.to_owned());
    }
    staged.free_carrier_fallback(cause)
}

fn scale_plane_pcurves(
    staged: &mut BrepDraft,
    scale: MillimeterScale,
) -> Result<(), crate::geometry_error::GeometryError> {
    fn insert_id(values: &mut BTreeSet<String>, id: &str) {
        if !values.contains(id) {
            values.insert(id.to_owned());
        }
    }
    if scale == MillimeterScale::IDENTITY {
        return Ok(());
    }
    let mut plane_surfaces = BTreeSet::new();
    for surface in &staged.draft.geometry().surfaces {
        if matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        ) {
            insert_id(&mut plane_surfaces, surface.id.as_str());
        }
    }
    let mut plane_faces = BTreeSet::new();
    for face in &staged.draft.geometry().faces {
        if plane_surfaces.contains(face.surface.as_str()) {
            insert_id(&mut plane_faces, face.id.as_str());
        }
    }
    let mut plane_loops = BTreeSet::new();
    for value in &staged.draft.geometry().loops {
        if plane_faces.contains(value.face.as_str()) {
            insert_id(&mut plane_loops, value.id.as_str());
        }
    }
    let mut plane_pcurves = BTreeSet::new();
    for coedge in &staged.draft.geometry().coedges {
        if plane_loops.contains(coedge.owner_loop.as_str()) {
            for curve_use in &coedge.pcurves {
                insert_id(&mut plane_pcurves, curve_use.pcurve.as_str());
            }
        }
    }
    for pcurve in &mut staged.draft.geometry_mut().pcurves {
        if !plane_pcurves.contains(pcurve.id.as_str()) {
            continue;
        }
        if let PcurveGeometry::Nurbs { nurbs } = &mut pcurve.geometry {
            if let Err(message) = nurbs.try_map_control_points(|_, pole| {
                let pole = pole.get();
                cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                    pole.u * scale.value(),
                    pole.v * scale.value(),
                ))
                .ok_or("control_points contains a non-finite point")
            }) {
                return Err(crate::geometry_error::GeometryError::unpositioned(
                    message.to_owned(),
                ));
            }
        }
    }
    Ok(())
}

/// The part of a spline that a stored domain states.
#[derive(Debug, Clone, Copy)]
struct SplineRange {
    ends: [f64; 2],
    /// Whether the spline of an arc moves the stored ends.
    moved: bool,
}

fn spline_range(domain: crate::settings::Interval, arcs: &CoordinateArcs) -> SplineRange {
    let stated = domain.0.get();
    let ends = stated.map(|parameter| arcs.spline_parameter(parameter));
    SplineRange {
        ends,
        moved: ends != stated,
    }
}

fn interval_is_stated(domain: crate::settings::Interval) -> bool {
    !domain.0.get().into_iter().any(crate::wire::is_unset)
}

fn spline_domain(curve: &PcurveNurbs) -> Option<[f64; 2]> {
    cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(
        curve.degree(),
        curve.knots().as_slice(),
        curve.pole_rows().count(),
    )
    .filter(|[start, end]| start < end)
}

fn edge_vertices(
    edge: &crate::brep::RawBrepEdge,
    resolved: &crate::brep::ResolvedEdge,
) -> [usize; 2] {
    if edge.proxy_reversed {
        [resolved.vertices[1], resolved.vertices[0]]
    } else {
        resolved.vertices
    }
}

fn face_sense(face_reversed: bool) -> Sense {
    if face_reversed {
        Sense::Reversed
    } else {
        Sense::Forward
    }
}

fn coedge_sense(reversed_3d: bool, edge_proxy_reversed: bool, face_reversed: bool) -> Sense {
    if reversed_3d ^ edge_proxy_reversed ^ face_reversed {
        Sense::Reversed
    } else {
        Sense::Forward
    }
}

fn stage_brep_procedural_surface(
    procedural_admission: &mut cadmpeg_ir::brep::procedural::ProceduralIndex,
    staged: &mut BrepDraft,
    index: usize,
    geometry: cadmpeg_ir::geometry::nurbs::NurbsSurface,
    definition: crate::surfaces::DecodedProceduralSurface,
    context: &BrepStageContext<'_>,
) -> Result<cadmpeg_ir::ids::SurfaceId, crate::geometry_error::GeometryError> {
    let key = IdentityKey::try_new(context.key.to_owned())
        .map_err(|error| crate::geometry_error::GeometryError::unpositioned(error.to_string()))?;
    let definition = definition.into_definition(
        |child_index, _, child| {
            stage_curve_tree(
                staged,
                child,
                &format!("surface-{index}.child-{child_index}"),
                &BrepStageContext {
                    key: key.as_str(),
                    ..*context
                },
            )
        },
        |error| crate::geometry_error::GeometryError::unpositioned(error.to_string()),
    )?;
    let (surface, procedure) = procedural_surface_records(
        key.then(cadmpeg_ir::identity_key!(".slot-")).then(index),
        context.association,
        geometry,
        definition,
    );
    let surface_id = surface.id.clone();
    note_procedural_surface(&mut staged.draft, &mut staged.links, &surface, &procedure);
    staged.draft.geometry_mut().surfaces.push(surface);
    procedural_admission
        .add(staged.draft.geometry_mut(), &surface_id, procedure)?
        .map_err(|error| crate::geometry_error::GeometryError::unpositioned(error.to_string()))?;
    Ok(surface_id)
}

fn stage_curve_tree(
    staged: &mut BrepDraft,
    curve: crate::decoded_curve::DecodedCurve,
    path: &str,
    context: &BrepStageContext<'_>,
) -> Result<cadmpeg_ir::ids::CurveId, crate::geometry_error::GeometryError> {
    let source = CurveTreeSource {
        key: context.key,
        association: context.association,
        path,
    };
    let mut tree = CurveTree::default();
    let id = push_curve_tree(context.ctx, &mut tree, curve, source)?;
    tree.annotate(&mut staged.draft);
    for curve in &tree.curves {
        staged.links.push(curve.id.to_string());
    }
    staged.draft.geometry_mut().curves.append(&mut tree.curves);
    Ok(id)
}

/// The spline of one C2 slot.
struct C2Spline {
    curve: NurbsCurve,
    arcs: CoordinateArcs,
    computed: bool,
}

struct DecodedPcurves {
    /// The pcurve of each trim, and the part of it that the trim uses.
    ids: HashMap<usize, (cadmpeg_ir::ids::PcurveId, Option<SplineRange>)>,
    values: Vec<Pcurve>,
    /// The pcurves whose spline the decoder computes.
    computed: Vec<cadmpeg_ir::ids::PcurveId>,
    warnings: Diagnostics,
}

fn decode_pcurves(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    data: &[u8],
    archive: ArchiveVersion,
    raw: &crate::brep::RawBrep,
    resolved: &crate::brep::ResolvedBrep,
    key: &str,
    surfaces: &HashMap<usize, StagedBrepSurface>,
) -> Result<DecodedPcurves, crate::geometry_error::GeometryError> {
    let mut ids = HashMap::new();
    let mut values = Vec::new();
    let mut computed = Vec::new();
    let mut warnings = Diagnostics::new();
    let key = match IdentityKey::try_new(key.to_owned()) {
        Ok(key) => key,
        Err(error) => {
            warnings.push_coded(
                RhinoLossCode::TrimPcurveDropped,
                format_args!("Brep pcurve identity key is invalid: {error}"),
            );
            return Ok(DecodedPcurves {
                ids,
                values,
                computed,
                warnings,
            });
        }
    };

    let mut decoded_slots = HashMap::<usize, Option<C2Spline>>::new();
    for (index, trim) in raw.trims.iter().enumerate() {
        if trim.trim_type == crate::brep::RawTrimKind::PointOnSurface {
            continue;
        }
        let trim_refs = &resolved.trims[index];
        let Some(trim_curve) = trim_refs.curve else {
            continue;
        };
        let nurbs = match decoded_slots.entry(trim_curve) {
            Entry::Occupied(slot) => slot.into_mut(),
            Entry::Vacant(slot) => {
                let decoded = (|| -> Result<_, crate::geometry_error::GeometryError> {
                    let child =
                        raw.c2
                            .get(trim_curve)
                            .and_then(Option::as_ref)
                            .ok_or_else(|| {
                                crate::geometry_error::error(
                                    trim.source_range.start,
                                    "trim C2 slot missing",
                                )
                            })?;
                    let decoded = child.decode_in(
                        ctx,
                        data,
                        crate::curves::CurveSpace::Parameter2d,
                        archive,
                    )?;
                    let crate::curves::DecodedGeometry::Curve { curve } = decoded.as_ref() else {
                        return Err(crate::geometry_error::error(
                            trim.source_range.start,
                            "C2 child is not a curve",
                        ));
                    };
                    curve.append_warnings(
                        ctx,
                        &mut warnings,
                        Some(format_args!("trim {index}")),
                    )?;
                    let joined = crate::nurbs_join::exact_nurbs(curve, trim.source_range.start)?;
                    Ok((joined, curve.arcs()))
                })();
                let joined = warnings.optional(
                    decoded,
                    crate::loss::RhinoLossCode::TrimPcurveDropped,
                    format_args!("trim {index} C2 omitted"),
                )?;
                slot.insert(joined.map(|(joined, arcs)| {
                    warnings.append_prefixed(joined.warnings, format_args!("trim {index}"));
                    C2Spline {
                        curve: joined.curve,
                        arcs,
                        computed: joined.computed,
                    }
                }))
            }
        };
        let Some(C2Spline {
            curve: nurbs,
            arcs,
            computed: spline_computed,
        }) = nurbs
        else {
            continue;
        };
        let stated =
            interval_is_stated(trim.proxy_domain).then(|| spline_range(trim.proxy_domain, arcs));
        let surface = resolved
            .loops
            .get(trim_refs.loop_index)
            .and_then(|loop_record| resolved.faces.get(loop_record.face))
            .and_then(|face| surfaces.get(&face.surface));
        let plane_parameterization = surface.and_then(|surface| surface.plane_parameterization);
        let map_point = |point: FinitePoint3| {
            let point = point.get();
            let point = Point2::new(point.x, point.y);
            FinitePoint2::new(plane_parameterization.map_or(point, |map| map.map_point(point)))
        };
        let mut invalid_point = false;
        let poles = match nurbs.pole_rows() {
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
                let mut mapped = Vec::new();
                for point in points {
                    let Some(point) = map_point(*point) else {
                        invalid_point = true;
                        break;
                    };
                    mapped.push(point);
                }
                PcurveNurbsPoles::Polynomial { points: mapped }
            }
            cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => {
                let mut mapped = Vec::new();
                for pole in points {
                    let Some(point) = map_point(pole.point) else {
                        invalid_point = true;
                        break;
                    };
                    mapped.push(WeightedPole2 {
                        point,
                        weight: pole.weight,
                    });
                }
                PcurveNurbsPoles::Rational { points: mapped }
            }
        };
        if invalid_point {
            warnings.push_coded(
                RhinoLossCode::TrimPcurveDropped,
                format_args!(
                    "trim {index} C2 has an invalid NURBS shape: control_points contains a non-finite point"
                ),
            );
            continue;
        }
        let id = {
            Ok::<_, cadmpeg_core::CodecError>(cadmpeg_ir::ids::PcurveId::compose(
                &cadmpeg_ir::identity_namespace!("rhino", "object", "pcurve"),
                key.clone()
                    .then(cadmpeg_ir::identity_key!(".trim-"))
                    .then(index),
            ))
        }?;
        let knots = nurbs.knots().clone();
        let nurbs = match PcurveNurbs::new(nurbs.degree(), knots, poles, nurbs.periodic()) {
            Ok(nurbs) => nurbs,
            Err(error) => {
                warnings.push_coded(
                    RhinoLossCode::TrimPcurveDropped,
                    format_args!("trim {index} C2 has an invalid NURBS shape: {error}"),
                );
                continue;
            }
        };
        let chart_range = stated
            .map(|range| range.ends)
            .or_else(|| spline_domain(&nurbs))
            .unwrap_or([0.0, 1.0]);
        let nurbs = match surface {
            Some(surface) => surface
                .chart
                .restate(ctx, nurbs, chart_range)
                .map_err(cadmpeg_core::CodecError::from)?,
            None => Some(nurbs),
        };
        let Some(nurbs) = nurbs else {
            warnings.push_coded(
                RhinoLossCode::TrimPcurveDropped,
                format_args!("trim {index} C2 has no finite image on its surface"),
            );
            continue;
        };

        if *spline_computed || surface.is_some_and(|surface| surface.chart != ArcChart::default()) {
            computed.push(id.clone());
        }
        values.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Nurbs { nurbs },
            metadata: cadmpeg_ir::geometry::pcurve::PcurveMetadata::general(
                Some(trim.proxy_reversed),
                stated.and_then(|range| cadmpeg_ir::scalar::FiniteVector::new(range.ends)),
                trim_refs.parameter_tolerance.fit(),
            ),
        });

        ids.insert(index, (id, stated));
    }
    Ok(DecodedPcurves {
        ids,
        values,
        computed,
        warnings,
    })
}

fn scaled_tolerance(
    value: crate::brep::BrepTolerance,
    scale: MillimeterScale,
) -> Result<Option<cadmpeg_ir::scalar::PositiveLength>, crate::geometry_error::GeometryError> {
    let Some(source) = value.positive() else {
        return Ok(None);
    };
    let scaled = crate::settings::scaled_coordinate(source.get(), scale).map_err(|unscaled| {
        unscaled.charge(crate::geometry_error::GeometryError::unpositioned(
            "scaled tolerance is invalid",
        ))
    })?;
    Ok(Some(
        cadmpeg_ir::scalar::PositiveLength::from_assigned_real(scaled).ok_or_else(|| {
            crate::geometry_error::GeometryError::unpositioned(
                "scaled tolerance must be positive and finite",
            )
        })?,
    ))
}

fn face_components(resolved: &crate::brep::ResolvedBrep) -> Vec<usize> {
    let uses = resolved
        .edges
        .iter()
        .enumerate()
        .flat_map(|(edge, record)| {
            record.trims.iter().map(move |trim| {
                let face = resolved.loops[resolved.trims[*trim].loop_index].face;
                (face, edge)
            })
        });
    disjoint_set::labels(resolved.faces.len(), uses)
}

fn brep_free_vertex_indices(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    resolved: &crate::brep::ResolvedBrep,
) -> Result<Vec<usize>, crate::geometry_error::GeometryError> {
    let mut attached = ctx.alloc_filled(
        resolved.vertices.len(),
        false,
        "Rhino Brep free-vertex attachment flags",
    )?;
    for (index, vertex) in resolved.vertices.iter().enumerate() {
        if !vertex.edges.is_empty() {
            attached[index] = true;
        }
    }
    for trim in &resolved.trims {
        if trim.edge.is_none() {
            attached[trim.vertices[0]] = true;
        }
    }
    let mut free = Vec::new();
    for (index, attached) in attached.into_iter().enumerate() {
        if !attached {
            free.push(index);
        }
    }
    Ok(free)
}

struct ShellGrouping {
    face_groups: Vec<usize>,
    shells: Vec<ShellGroup>,
    fallback: bool,
}

struct ShellGroup {
    region: usize,
    faces: Vec<usize>,
}

fn region_shell_groups(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    raw: &crate::brep::RawBrep,
    resolved: &crate::brep::ResolvedBrep,
    components: &[usize],
) -> Result<ShellGrouping, crate::geometry_error::GeometryError> {
    if raw.regions.is_empty() {
        return component_shells(ctx, components, false);
    }
    let mut face_groups =
        ctx.alloc_filled(components.len(), 0usize, "Rhino Brep region face groups")?;
    face_groups.fill(usize::MAX);
    for side in &resolved.face_sides {
        let Some(region) = side.region.filter(|&index| {
            raw.regions
                .get(index)
                .is_some_and(|item| item.region_type == 1)
        }) else {
            continue;
        };
        let Some(slot) = face_groups.get_mut(side.face) else {
            continue;
        };
        if *slot != usize::MAX {
            return component_shells(ctx, components, true);
        }
        *slot = region;
    }
    let mut grouped = BTreeMap::<(usize, usize), Vec<usize>>::new();
    for (face, &region) in face_groups.iter().enumerate() {
        if region == usize::MAX {
            return component_shells(ctx, components, true);
        }
        let shell = grouped.entry((region, components[face])).or_default();
        shell.push(face);
    }
    let mut shells = Vec::new();
    for (group, ((region, _component), faces)) in grouped.into_iter().enumerate() {
        for face in &faces {
            face_groups[*face] = group;
        }
        shells.push(ShellGroup { region, faces });
    }
    Ok(ShellGrouping {
        face_groups,
        shells,
        fallback: false,
    })
}

/// One shell in a region of its own for each connected group of faces, in the
/// order of the labels, where `components` gives the label of each face.
fn component_shells(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    components: &[usize],
    fallback: bool,
) -> Result<ShellGrouping, crate::geometry_error::GeometryError> {
    let mut face_groups =
        ctx.alloc_filled(components.len(), 0usize, "Rhino Brep incidence face groups")?;
    let mut grouped = BTreeMap::<usize, Vec<usize>>::new();
    for (face, &component) in components.iter().enumerate() {
        grouped.entry(component).or_default().push(face);
    }
    let mut shells = Vec::new();
    for (region, faces) in grouped.into_values().enumerate() {
        for &face in &faces {
            face_groups[face] = region;
        }
        shells.push(ShellGroup { region, faces });
    }
    Ok(ShellGrouping {
        face_groups,
        shells,
        fallback,
    })
}

#[derive(Clone, Copy)]
struct CurveTreeSource<'a> {
    key: &'a str,
    association: &'a SourceObjectAssociation,
    path: &'a str,
}

/// The curves of one tree, those of them that the decoder computes, and the
/// fields that it computes of the others.
#[derive(Default)]
struct CurveTree {
    curves: Vec<Curve>,
    computed: Vec<cadmpeg_ir::ids::CurveId>,
    computed_fields: Vec<(cadmpeg_ir::ids::CurveId, cadmpeg_ir::annotations::FieldName)>,
}

impl CurveTree {
    fn annotate(&self, annotations: &mut impl ExactnessTarget) {
        for curve in &self.computed {
            annotate_derived(annotations, curve);
        }
        for (curve, field) in &self.computed_fields {
            annotations.set_derived_field(curve.into(), field.clone());
        }
    }
}

fn push_curve_tree(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    tree: &mut CurveTree,
    curve: crate::decoded_curve::DecodedCurve,
    source: CurveTreeSource<'_>,
) -> Result<cadmpeg_ir::ids::CurveId, crate::geometry_error::GeometryError> {
    let _nested = ctx.enter_nested("Rhino curve tree")?;
    let computed = curve.is_computed();
    let mut computed_fields = Vec::new();
    let (geometry, parameter_range) = match curve {
        crate::decoded_curve::DecodedCurve::Leaf { geometry, .. } => (geometry, None),
        crate::decoded_curve::DecodedCurve::Compound {
            mut children,
            end_parameter,
            scale,
            ..
        } => {
            let moved = crate::curves::fit_polycurve_pieces(&mut children, end_parameter, 0)?;
            let parameter_range = children.first().and_then(|(start, _)| {
                cadmpeg_ir::scalar::IncreasingParameterInterval::between(*start, end_parameter)
            });
            let transitions = crate::curves::polycurve_transitions(ctx, &children, scale)?;
            let mut segments = Vec::new();
            for (index, (((_, child), transition), moved)) in
                children.into_iter().zip(transitions).zip(moved).enumerate()
            {
                let path = format!("{}.component-{index}", source.path);
                let compound = matches!(child, crate::decoded_curve::DecodedCurve::Compound { .. });
                let curve = push_curve_tree(
                    ctx,
                    tree,
                    child,
                    CurveTreeSource {
                        path: &path,
                        ..source
                    },
                )?;
                match (moved, compound) {
                    (true, true) => tree
                        .computed_fields
                        .push((curve.clone(), cadmpeg_ir::field_name!("parameter_range"))),
                    (true, false) => tree.computed.push(curve.clone()),
                    (false, _) => {}
                }
                computed_fields.push(format!("geometry.value.segments.{index}.transition"));
                segments.push(cadmpeg_ir::geometry::CompositeCurveSegment {
                    curve,
                    same_sense: true,
                    transition,
                });
            }
            let segments = cadmpeg_ir::geometry::CompositeCurveSegments::try_from(segments)
                .map_err(|error| {
                    crate::geometry_error::GeometryError::unpositioned(error.to_string())
                })?;
            (
                CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                    segments,
                    self_intersect: None,
                }),
                parameter_range,
            )
        }
    };
    let part = |text: &str| {
        IdentityKey::try_new(text.to_owned())
            .map_err(|error| crate::geometry_error::GeometryError::unpositioned(error.to_string()))
    };
    let mut key = part(source.key)?;
    if source.path != "root" {
        key = key
            .then(cadmpeg_ir::identity_key!("."))
            .then(part(source.path)?);
    }
    let id = cadmpeg_ir::ids::CurveId::compose(
        &cadmpeg_ir::identity_namespace!("rhino", "object", "curve"),
        key,
    );
    if computed {
        tree.computed.push(id.clone());
    }
    for field in computed_fields {
        let field = cadmpeg_ir::annotations::FieldName::try_from(field).map_err(|error| {
            crate::geometry_error::GeometryError::unpositioned(error.to_string())
        })?;
        tree.computed_fields.push((id.clone(), field));
    }
    tree.curves.push(Curve {
        parameter_range,
        // A piece of the object is not an item of its own.
        source_object: Some(SourceObjectAssociation {
            geometry_role: source
                .association
                .geometry_role
                .filter(|_| source.path == "root"),
            ..source.association.clone()
        }),
        ..Curve::new(id.clone(), geometry)
    });
    Ok(id)
}

fn commit_curve_tree(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut impl ExactnessTarget,
    curve: crate::decoded_curve::DecodedCurve,
    source: CurveTreeSource<'_>,
) -> Result<cadmpeg_ir::ids::CurveId, CandidateError> {
    let mut tree = CurveTree::default();
    let id = push_curve_tree(ctx, &mut tree, curve, source)?;
    tree.annotate(annotations);
    ir.geometry.curves.append(&mut tree.curves);
    Ok(id)
}

/// Commits a curve tree that the decoder placed, so it computed each curve.
fn commit_placed_curve_tree(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut impl ExactnessTarget,
    curve: crate::decoded_curve::DecodedCurve,
    source: CurveTreeSource<'_>,
) -> Result<cadmpeg_ir::ids::CurveId, CandidateError> {
    let start = ir.geometry.curves.len();
    let id = commit_curve_tree(ctx, ir, annotations, curve, source)?;
    for curve in &ir.geometry.curves[start..] {
        annotate_derived(annotations, &curve.id);
    }
    Ok(id)
}

fn hatch_loop_ids(
    key: &str,
    kinds: impl Iterator<Item = crate::hatch::LoopKind>,
) -> Vec<(crate::hatch::LoopKind, String)> {
    kinds
        .enumerate()
        .map(|(index, kind)| (kind, format!("rhino:object:curve#{key}.hatch-loop-{index}")))
        .collect()
}

fn carrier_name(id: &str) -> String {
    id.split_once('#').map_or(id, |(_, key)| key).to_owned()
}

fn hatch_source_links(loop_ids: Vec<(crate::hatch::LoopKind, String)>) -> Vec<String> {
    loop_ids.into_iter().map(|(_, id)| id).collect()
}

fn hatch_plane_transform(
    plane: &crate::settings::Plane,
    scale: MillimeterScale,
    record: &str,
) -> Result<Transform, cadmpeg_core::CodecError> {
    let origin = plane.origin.get();
    let x = plane.xaxis.get();
    let y = plane.yaxis.get();
    let z = plane.zaxis.get();
    let scale = scale.value();
    let rows = [
        [x[0] * scale, y[0] * scale, z[0] * scale, origin[0] * scale],
        [x[1] * scale, y[1] * scale, z[1] * scale, origin[1] * scale],
        [x[2] * scale, y[2] * scale, z[2] * scale, origin[2] * scale],
    ];
    Transform::affine(rows).ok_or_else(|| {
        let offending = rows
            .iter()
            .flatten()
            .copied()
            .find(|value| !value.is_finite())
            .unwrap_or(f64::NAN);
        cadmpeg_core::CodecError::malformed(format!(
            "{record}: the hatch plane scaled by {scale} states the non-finite \
             transform coefficient {offending}"
        ))
    })
}

fn transform_decoded_curve(
    curve: &mut crate::decoded_curve::DecodedCurve,
    transform: Transform,
) -> Result<(), ReferenceFailure> {
    match curve {
        crate::decoded_curve::DecodedCurve::Compound { children, .. } => children
            .iter_mut()
            .try_for_each(|(_, child)| transform_decoded_curve(child, transform)),
        crate::decoded_curve::DecodedCurve::Leaf { geometry, .. } => {
            transform_curve(geometry, transform).map(|_| ())
        }
    }
}

const NON_FINITE_PLACEMENT: &str = "instance transform produced a non-finite coordinate";

fn placed_finite_point(transform: Transform, point: FinitePoint3) -> Result<FinitePoint3, String> {
    transform
        .apply_point(point.get())
        .ok_or_else(|| NON_FINITE_PLACEMENT.to_string())
}

/// Moves the range of each new edge on one of `circles` from the angle of the
/// circle to the parameter of the spline that the circle became, and returns
/// the edges it moved.
fn restate_circle_ranges(
    ir: &mut CadIr,
    before: &ModelCheckpoint,
    circles: &HashSet<cadmpeg_ir::ids::CurveId>,
) -> Result<Vec<cadmpeg_ir::ids::EdgeId>, ReferenceFailure> {
    let mut moved = Vec::new();
    let turn = crate::nurbs_join::full_turn(0)
        .map_err(|error| ReferenceFailure::Semantic(error.to_string()))?;
    let edges = before
        .added_mut::<Edge>(ir)
        .ok_or_else(|| "instance decode removed existing edges".to_string())?;
    for edge in edges {
        if !edge.curve().is_some_and(|curve| circles.contains(curve)) {
            continue;
        }
        if let Some(range) = edge.param_range() {
            let range = range.get().map(|angle| turn.parameter_from_even(angle));
            let range =
                cadmpeg_ir::scalar::ParameterInterval::new(range).map_err(ToString::to_string)?;
            edge.set_param_range(Some(range));
            moved.push(edge.id.clone());
        }
    }
    Ok(moved)
}

/// Places a curve, and states whether a circle became a spline.
fn transform_curve(
    geometry: &mut CurveGeometry,
    transform: Transform,
) -> Result<bool, ReferenceFailure> {
    let refused = |message: &str| ReferenceFailure::Semantic(message.to_owned());
    let not_convertible =
        || refused("analytic curve family has no exact general-affine instance conversion");
    let solved = geometry.solved().ok_or_else(not_convertible)?;
    let placed = match (placed_curve(transform, solved), solved) {
        (Some(placed), _) => placed,
        (None, SolvedCurveGeometry::Circle(_)) => {
            let decoded =
                crate::decoded_curve::DecodedCurve::leaf(geometry.clone(), Diagnostics::new());
            let exact = crate::nurbs_join::exact_nurbs(&decoded, 0).map_err(|error| {
                error
                    .unless_limit()
                    .map_or_else(ReferenceFailure::Codec, |other| {
                        ReferenceFailure::Semantic(format!(
                            "analytic instance curve conversion failed: {other}"
                        ))
                    })
            })?;
            placed_curve(transform, &SolvedCurveGeometry::Nurbs(exact.curve))
                .ok_or_else(|| refused(NON_FINITE_PLACEMENT))?
        }
        (None, SolvedCurveGeometry::Line(line)) => {
            let direction = transform
                .apply_vector(*line.direction().as_raw())
                .and_then(|image| UnitVector3::normalized_with_length(image.get()))
                .ok_or_else(|| refused("instance line transform collapsed its direction"))?
                .0;
            SolvedCurveGeometry::Line(cadmpeg_ir::geometry::analytic::LineCurve::new(
                placed_finite_point(transform, line.origin())?,
                direction,
            ))
        }
        (None, SolvedCurveGeometry::Nurbs(_) | SolvedCurveGeometry::Degenerate(_)) => {
            return Err(refused(NON_FINITE_PLACEMENT));
        }
        (None, SolvedCurveGeometry::Unknown { .. }) => {
            return Err(refused("unknown free curve cannot be transformed exactly"));
        }
        (None, _) => return Err(not_convertible()),
    };
    let splined = matches!(solved, SolvedCurveGeometry::Circle(_))
        && matches!(placed, SolvedCurveGeometry::Nurbs(_));
    *geometry = CurveGeometry::Solved(placed);
    Ok(splined)
}

fn place_procedural_surface(
    procedure: &ProceduralSurface,
    transform: Transform,
) -> Option<ProceduralSurface> {
    use ProceduralSurfaceDefinition as Definition;
    let mut definition = procedure.definition().clone();
    match &mut definition {
        Definition::Revolution(revolution) => {
            revolution.set_axis_origin(transform.apply_point(revolution.axis_origin().get())?);
            revolution
                .set_axis_direction(transform.apply_unit_normal(revolution.axis_direction())?);
        }
        Definition::AxisRevolution(revolution) => {
            revolution.set_axis_origin(transform.apply_point(revolution.axis_origin().get())?);
            revolution
                .set_axis_direction(transform.apply_unit_normal(revolution.axis_direction())?);
        }
        Definition::Sum(sum) => {
            let base = sum.basepoint().get();
            let moved = transform
                .apply_point(Point3::new(base.x, base.y, base.z))?
                .get();
            sum.set_basepoint(cadmpeg_ir::scalar::FiniteVector3::new(
                cadmpeg_ir::math::Vector3::new(moved.x, moved.y, moved.z),
            )?);
        }
        Definition::Extrusion(extrusion) => {
            extrusion.set_direction(transform.apply_vector(extrusion.direction().get())?);
            let position = match extrusion.native_position() {
                Some(position) => Some(transform.apply_point(position.get())?),
                None => None,
            };
            extrusion.set_native_position(position);
        }
        _ => return None,
    }
    Some(ProceduralSurface::new(
        procedure.id.clone(),
        definition,
        procedure.record_bounds(),
    ))
}

fn transform_surface(
    geometry: &mut SurfaceGeometry,
    transform: Transform,
) -> Result<Option<Transform2>, ReferenceFailure> {
    let refused = |message: &str| ReferenceFailure::Semantic(message.to_owned());
    let not_convertible =
        || refused("analytic surface family has no exact general-affine instance conversion");
    let solved = geometry.solved().ok_or_else(not_convertible)?;
    let (placed, chart) = match (placed_surface(transform, solved), solved) {
        (Some(placed), _) => (placed, None),
        (None, SolvedSurfaceGeometry::Plane(plane)) => {
            let (plane, chart) = placed_plane(transform, plane)
                .ok_or_else(|| refused("instance plane transform collapsed its frame"))?;
            (SolvedSurfaceGeometry::Plane(plane), Some(chart))
        }
        (None, SolvedSurfaceGeometry::Nurbs(_)) => return Err(refused(NON_FINITE_PLACEMENT)),
        (None, SolvedSurfaceGeometry::Unknown { .. }) => {
            return Err(refused(
                "unknown free surface cannot be transformed exactly",
            ));
        }
        (None, _) => return Err(not_convertible()),
    };
    *geometry = SurfaceGeometry::Solved(placed);
    Ok(chart)
}

/// Places each new pcurve on one of the surfaces of `charts`, and returns the
/// pcurves it placed.
fn transform_pcurves(
    ir: &mut CadIr,
    before: &ModelCheckpoint,
    charts: &HashMap<cadmpeg_ir::ids::SurfaceId, Transform2>,
) -> Result<Vec<cadmpeg_ir::ids::PcurveId>, ReferenceFailure> {
    let mut placed = Vec::new();
    let loops: HashMap<_, _> = surfaces_of_loops(
        &ir.geometry.faces[before.arena_len::<Face>()..],
        &ir.geometry.loops[before.arena_len::<Loop>()..],
    )
    .into_iter()
    .filter_map(|(id, surface)| Some((id, *charts.get(surface)?)))
    .collect();
    let coedges = ir.geometry.coedges[before.arena_len::<Coedge>()..]
        .iter()
        .filter_map(|coedge| Some((*loops.get(&coedge.owner_loop)?, &coedge.pcurves)))
        .flat_map(|(chart, uses)| uses.iter().map(move |use_| (use_.pcurve.clone(), chart)));
    let poles = ir.geometry.loops[before.arena_len::<Loop>()..]
        .iter()
        .filter_map(|loop_| Some((*loops.get(&loop_.id)?, loop_)))
        .flat_map(|(chart, loop_)| {
            loop_
                .vertex_pcurves()
                .map(move |use_| (use_.pcurve.clone(), chart))
        });
    let pcurves: HashMap<_, _> = coedges.chain(poles).collect();
    for pcurve in &mut ir.geometry.pcurves[before.arena_len::<Pcurve>()..] {
        if let Some(chart) = pcurves.get(&pcurve.id) {
            pcurve.geometry = placed_pcurve(*chart, &pcurve.geometry)
                .ok_or_else(|| ReferenceFailure::Semantic(NON_FINITE_PLACEMENT.to_owned()))?;
            placed.push(pcurve.id.clone());
        }
    }
    Ok(placed)
}

fn turn_faces_over(ir: &mut CadIr, before: &ModelCheckpoint) {
    let ranges: HashMap<_, _> = ir.geometry.pcurves[before.arena_len::<Pcurve>()..]
        .iter()
        .filter_map(|pcurve| {
            let range = DirectedParameterRange::new(pcurve.parameter_range()?.get()).ok()?;
            Some((pcurve.id.clone(), range))
        })
        .collect();
    let stated = |use_: &cadmpeg_ir::topology::PcurveUse| {
        Ok::<_, Infallible>(ranges.get(&use_.pcurve).copied())
    };
    for face in &mut ir.geometry.faces[before.arena_len::<Face>()..] {
        face.sense = face.sense.reversed();
    }
    for coedge in &mut ir.geometry.coedges[before.arena_len::<Coedge>()..] {
        coedge.sense = coedge.sense.reversed();
        let Ok(()) = reverse_uses(&mut coedge.pcurves, stated);
    }
    for loop_ in &mut ir.geometry.loops[before.arena_len::<Loop>()..] {
        let Ok(()) = loop_.boundary.reverse(stated);
    }
}

fn source_association(
    identity: &crate::objects::SourceIdentity,
    instance_path: &[String],
) -> Result<SourceObjectAssociation, cadmpeg_core::CodecError> {
    let object_id = format!("{}", identity.object_id);
    let object_id = cadmpeg_core::text::NonBlankString::new(object_id)
        .ok_or_else(|| cadmpeg_core::CodecError::malformed("Rhino object UUID is blank"))?;
    let mut admitted_path = Vec::new();
    for segment in instance_path {
        admitted_path.push(segment.to_owned());
    }
    Ok(SourceObjectAssociation {
        instance_path: admitted_path,
        ..SourceObjectAssociation::new(cadmpeg_ir::codec_id!("rhino"), object_id)
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ObjectDisplay {
    name: Option<String>,
    color: Option<Color>,
    visible: Option<bool>,
}

fn object_display(
    identity: &crate::objects::SourceIdentity,
    parent_color: Option<Color>,
    parent_visible: Option<bool>,
) -> ObjectDisplay {
    ObjectDisplay {
        name: (!identity.name.is_empty()).then(|| identity.name.clone()),
        color: identity.effective_color.map(color).or(parent_color),
        visible: Some(parent_visible.unwrap_or(true) && identity.own_visible.unwrap_or(true)),
    }
}

fn color(value: [u8; 4]) -> Color {
    Color::from_rgba8(value[0], value[1], value[2], value[3]).invert_alpha()
}

/// The body of a point object. The file stores the points and none of the
/// topology around them.
pub(crate) fn push_point_body(
    geometry: &mut cadmpeg_ir::brep::Topology,
    annotations: &mut impl ExactnessTarget,
    ids: WireBodyIds,
    vertices: Vec<cadmpeg_ir::ids::VertexId>,
    display: ObjectDisplay,
) {
    for vertex in &vertices {
        annotate_derived(annotations, vertex);
    }
    annotate_derived(annotations, &ids.shell);
    annotate_derived(annotations, &ids.region);
    annotate_derived(annotations, &ids.body);
    if let Some(body) = geometry.push_wire_body(ids, Vec::new(), vertices) {
        body.name = display.name;
        body.color = display.color;
        body.visible = display.visible;
    }
}

fn loss_provenance(
    class: &str,
    outcome: &ClassOutcome<'_>,
) -> cadmpeg_ir::Provenance<cadmpeg_ir::SourceLocation> {
    let tag = format!(
        "OBJECT_RECORD/class={class}/type=0x{:08x}",
        outcome
            .first_object
            .framed()
            .map_or(0, |object| object.object_type)
    );
    SourceProvenance::root(
        "rhino",
        cadmpeg_core::decode::u64_from_index(outcome.first_object.range().start),
    )
    .with_tag(tag)
}

pub(crate) fn decode(
    token: NativeToken,
    scan: &Scan<'_>,
    expand: crate::mesh::MeshExpand<'_>,
) -> Result<Decoded, cadmpeg_core::CodecError> {
    let mut context = DecodeContext::new(token, scan, expand)?;
    context.decode_geometry()?;
    context.decode_unplaced_definitions()?;
    context.state_layouts()?;
    context.decode_dimensions()?;
    context.retain_unbound_history_geometry()?;
    let dependencies = crate::history::project(
        expand.ctx(),
        token,
        &scan.history,
        context.session.document_mut()?,
    );
    match dependencies {
        Ok(projection) => {
            context.history = &scan.history;
            if projection.dropped_dependencies != 0 {
                context
                    .report
                    .typed_losses
                    .push(RhinoLossCode::HistoryDependencyDropped.note(format_args!(
                        "{} history dependency edge(s) name an object several records produce",
                        projection.dropped_dependencies
                    )));
            }
            if projection.duplicate_ids != 0 {
                context
                    .report
                    .typed_losses
                    .push(RhinoLossCode::DuplicateRecordResolved.note(format_args!(
                    "{} history record UUID(s) were duplicated and disambiguated by source offset",
                    projection.duplicate_ids
                )));
            }
        }
        Err(crate::history::ProjectionError::Codec(error)) => return Err(error),
        Err(crate::history::ProjectionError::Admission(error)) => context.report.warn(
            "history",
            format_args!("history projection rejected atomically: {error}"),
        ),
    }
    context.commit()
}

#[cfg(test)]
pub(crate) fn with_expand_bytes<R>(
    data: &[u8],
    f: impl FnOnce(crate::mesh::MeshExpand<'_>) -> R,
) -> R {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(data, &arena, &policy)
        .expect("root view");
    f(crate::mesh::MeshExpand::new(&ctx, root))
}

#[cfg(test)]
pub(crate) fn with_expand<R>(
    scan: &Scan<'_>,
    f: impl FnOnce(crate::mesh::MeshExpand<'_>) -> R,
) -> R {
    with_expand_bytes(scan.data, f)
}

#[cfg(test)]
pub(crate) fn decode_for_test(scan: &Scan<'_>) -> cadmpeg_ir::codec::DecodeResult {
    with_expand(scan, |expand| {
        seal_for_test(
            decode(
                cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
                scan,
                expand,
            )
            .expect("decode install invariants"),
            false,
        )
    })
}

#[cfg(test)]
pub(crate) fn seal_for_test(
    decoded: Decoded,
    container_only: bool,
) -> cadmpeg_ir::codec::DecodeResult {
    use cadmpeg_ir::codec::{Codec, CodecBackend, Confidence, DecodeOptions};
    use cadmpeg_ir::ids::FormatId;

    #[derive(Clone)]
    struct TestBackend(Decoded);

    impl CodecBackend for TestBackend {
        const FORMAT: FormatId = cadmpeg_ir::format_id!(crate::dialect::registry_ids::FORMAT);

        fn detect_impl(
            &self,
            _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
            _prefix: cadmpeg_core::decode::View<'_>,
        ) -> Result<Confidence, cadmpeg_core::CodecError> {
            Ok(Confidence::High)
        }

        fn inspect_impl(
            &self,
            _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
            _root: cadmpeg_core::decode::View<'_>,
        ) -> Result<cadmpeg_ir::ContainerSummary, cadmpeg_core::CodecError> {
            panic!("test backend is decode-only")
        }

        fn decode_impl(
            &self,
            _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
            _token: cadmpeg_ir::native::NativeToken,
            _root: cadmpeg_core::decode::View<'_>,
        ) -> Result<Decoded, cadmpeg_core::CodecError> {
            Ok(self.0.clone())
        }
    }

    Codec::decode(
        &TestBackend(decoded),
        &mut std::io::Cursor::new(Vec::<u8>::new()),
        &DecodeOptions {
            demand: if container_only {
                cadmpeg_core::decode::DecodeDepth::Container
            } else {
                cadmpeg_core::decode::DecodeDepth::Design
            }
            .into(),
            ..DecodeOptions::default()
        },
    )
    .expect("test decode result satisfies the sealed codec contract")
}

pub(crate) fn admitted_tolerance<T: Copy + Into<f64>>(
    admitted: Option<T>,
    value: f64,
    default: T,
    field: &str,
    losses: &mut Vec<LossNote>,
) -> T {
    let Some(value_admitted) = admitted else {
        losses.push(RhinoLossCode::RedundantFieldRepaired.note(format_args!(
            "{field} tolerance {value} replaced with default {}",
            default.into()
        )));
        return default;
    };
    value_admitted
}

fn build_ir(scan: &Scan<'_>) -> CadIr {
    let mut ir = CadIr::empty();
    if let Some(source_units) = &scan.metadata.settings.units {
        if let Some(linear) = source_units.absolute_tolerance_millimeters() {
            ir.tolerances.linear = linear;
        }
        if let Some(angular) = source_units.angular_tolerance {
            ir.tolerances.angular = angular;
        }
    }
    ir
}

fn source_attribute_key(
    key: std::fmt::Arguments<'_>,
) -> Result<cadmpeg_core::text::NonBlankString, cadmpeg_core::CodecError> {
    cadmpeg_core::text::NonBlankString::new(key.to_string()).ok_or_else(|| {
        cadmpeg_core::CodecError::malformed("generated Rhino source attribute key is blank")
    })
}

struct LayerAttributePrefix {
    index: i32,
    duplicate: Option<(usize, usize)>,
}

impl std::fmt::Display for LayerAttributePrefix {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "layer.{}", self.index)?;
        if let Some((occurrence, offset)) = self.duplicate {
            write!(formatter, ".record-{occurrence:06}-offset-{offset}")?;
        }
        Ok(())
    }
}

fn full_source_attributes(
    scan: &Scan<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<cadmpeg_core::text::NonBlankString, String>, cadmpeg_core::CodecError> {
    let mut attributes = BTreeMap::new();
    macro_rules! attribute {
        ($key:literal, $value:expr) => {{
            attributes.insert(
                source_attribute_key(format_args!($key))?,
                $value.to_string(),
            );
        }};
    }
    macro_rules! text_attribute {
        ($key:literal, $value:expr) => {{
            let key = source_attribute_key(format_args!($key))?;
            if cadmpeg_core::text::insert_attribute_text(&mut attributes, key.clone(), $value) {
                losses.push(RhinoLossCode::HeaderControlsOmitted.note(format_args!(
                    "source attribute {key} contained control characters that were omitted"
                )));
            }
        }};
    }
    let settings = &scan.metadata.settings;
    if let Some(units) = &settings.units {
        attribute!("unit_value", units.unit.value());
        match &units.unit {
            crate::settings::UnitSystem::None => {
                attribute!("unit_system", "none");
                losses.push(RhinoLossCode::GeometryLengthUnitAssumed.note(
                    "the document stores unit system none; length values are read as millimetres",
                ));
            }
            crate::settings::UnitSystem::Unset => attribute!("unit_system", "unset"),
            crate::settings::UnitSystem::Standard(value) => {
                attribute!("unit_system", format_args!("standard:{}", value.value()));
            }
            crate::settings::UnitSystem::Custom(unit) => {
                text_attribute!("unit_system", &format!("custom:{}", unit.name()));
            }
        }
        if let crate::settings::UnitSystem::Custom(unit) = &units.unit {
            text_attribute!("custom_unit_name", unit.name());
            attribute!("custom_meters_per_unit", unit.meters_per_unit().get());
        }
        if let Some(scale) = units.millimeters_per_unit() {
            attribute!("millimeters_per_unit", scale);
        }
        if let Some(absolute) = units.absolute_tolerance {
            attribute!("absolute_tolerance_native", absolute.get());
        }
        if let Some(value) = units.absolute_tolerance_millimeters() {
            attribute!("absolute_tolerance_millimeters", value.get());
        } else {
            attribute!("absolute_tolerance_millimeters", "unresolved");
        }
        if let Some(angular) = units.angular_tolerance {
            attribute!("angular_tolerance", angular.get());
        }
        if let Some(relative) = units.relative_tolerance {
            attribute!("relative_tolerance", relative.get());
        }
        if let Some(display) = units.distance_display {
            attribute!("distance_display_mode", display.mode);
            attribute!("distance_display_precision", display.precision);
        }
    }
    if let Some(application) = &scan.metadata.properties.application {
        text_attribute!("application_name", &application.name);
        text_attribute!("application_url", &application.url);
        text_attribute!("application_details", &application.details);
    }
    if let Some(current) = settings.current_layer {
        attribute!("current_layer", current);
    }
    if let Some(current) = settings.current_material {
        attribute!("current_material", current.value);
        attribute!("current_material_source", current.source);
    }
    if let Some(current) = settings.current_color {
        attribute!(
            "current_color",
            format_args!(
                "{},{},{},{}",
                current.value[0], current.value[1], current.value[2], current.value[3]
            )
        );
        attribute!("current_color_source", current.source);
    }
    if let Some(current) = settings.current_wire_density {
        attribute!("current_wire_density", current);
    }
    if let Some(current) = settings.current_font {
        attribute!("current_font", current);
    }
    if let Some(current) = settings.current_dimstyle {
        attribute!("current_dimstyle", current);
    }
    if let Some(url) = &settings.model_url {
        text_attribute!("model_url", url);
    }
    if let Some([x, y, z]) = settings.model_basepoint {
        attribute!("model_basepoint_file_units", format_args!("{x},{y},{z}"));
    }
    if let Some(anchor) = &settings.earth_anchor {
        attribute!(
            "earth_anchor_position",
            format_args!(
                "{},{},{}",
                anchor.latitude, anchor.longitude, anchor.elevation
            )
        );
    }
    let unique_layer_indices =
        cadmpeg_core::decode::unique_keys(scan.metadata.layers.iter().map(|layer| layer.index));
    let mut layer_index_occurrences = BTreeMap::<i32, usize>::new();
    for layer in &scan.metadata.layers {
        let duplicate = if unique_layer_indices.contains(&layer.index) {
            None
        } else {
            let occurrence = layer_index_occurrences.entry(layer.index).or_default();
            let current = *occurrence;
            *occurrence = occurrence.checked_add(1).ok_or_else(|| {
                cadmpeg_core::CodecError::malformed("Rhino duplicate layer index count overflow")
            })?;
            Some((current, layer.source.range.start))
        };
        let prefix = LayerAttributePrefix {
            index: layer.index,
            duplicate,
        };
        if duplicate.is_some() {
            attribute!("{prefix}.index", layer.index);
        }
        text_attribute!("{prefix}.name", &layer.name);
        attribute!("{prefix}.visible", layer.visible);
        attribute!("{prefix}.locked", layer.locked);
        if let Some(id) = layer.id {
            attribute!("{prefix}.uuid", id);
        }
    }
    Ok(attributes)
}

#[cfg(test)]
mod tests;
