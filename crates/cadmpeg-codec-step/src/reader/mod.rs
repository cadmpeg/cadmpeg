// SPDX-License-Identifier: Apache-2.0
//! Schema-aware STEP-to-IR decoding entry point.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::ids::kind;
use crate::lost::{Lists, Lost};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::dialect::DialectMatch;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::torus_sheet::state_spindle_sheets;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::{Identity, ProceduralSurfaceId, UnknownId};
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{
    dropped_with, Cause, DecodeParts, GivenUpPart, GivenUpRecord, Part,
};
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{SourceFidelity, SourceObjectAssociation};

use crate::dialect::StepDialect;
use crate::ids;
use crate::loss::StepLossCode;
use crate::parse::{self, Exchange, ParseDiagnostic, PartialRecord, RawRecord, Value};

use self::byte_classes::{ByteAccounting, ByteClass, ByteClasses};
use self::claims::Claims;

pub(crate) mod additive_manufacturing;
mod anchors;
mod byte_classes;
mod claims;
mod composites;
pub(crate) mod configuration_control;
mod csg;
pub(crate) mod dependencies;
pub(crate) mod design_recipe;
mod drawing;
pub(crate) use self::drawing::ORIGIN_ASSUMED;
pub(crate) mod geometry;
mod groups;
pub(crate) mod harness;
mod header;
mod index;
pub(crate) mod kinematics;
pub(crate) mod laminate;
mod locally_refined;
mod management;
mod manufacturing;
mod measures;
mod ownership;
mod placement2;
mod plant_dimensions;
pub(crate) mod pmi;
pub(crate) mod presentation;
pub(crate) mod product;
mod reference;
mod representation;
mod source_entities;
pub(crate) mod tessellation;
pub(crate) mod topology;
mod user_attributes;
pub(crate) mod validation;

#[derive(Debug, Clone, Copy)]
pub(crate) enum Packaging<'a> {
    /// A bare ISO 10303-21 exchange.
    Bare,
    /// A GZIP stream of an exchange.
    Gzip,
    /// The member `root` of a ZIP archive.
    Zip { root: &'a str },
}

#[derive(Clone, Copy)]
enum DecodeMode<'a> {
    Decode(Packaging<'a>),
    Inspect,
}

impl Packaging<'_> {
    fn add_source_attributes(self, attributes: &mut BTreeMap<NonBlankString, String>) {
        let kind = match self {
            Self::Bare => return,
            Self::Gzip => cadmpeg_ir::ContainerKind::Iso10303Gzip,
            Self::Zip { root } => {
                attributes.insert(
                    cadmpeg_core::nonblank_literal!("archive_root"),
                    root.to_owned(),
                );
                cadmpeg_ir::ContainerKind::Iso10303Zip
            }
        };
        attributes.insert(
            cadmpeg_core::nonblank_literal!("container_kind"),
            kind.as_str().to_owned(),
        );
    }
}

struct StageOutcome<T> {
    value: T,
    claims: Claims,
    losses: Vec<LossNote>,
    notes: Vec<String>,
}

impl<T> std::ops::Deref for StageOutcome<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.value
    }
}

impl<T> std::ops::DerefMut for StageOutcome<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.value
    }
}

struct StepDecodeSession<'ctx, 'arena> {
    ir: CadIr,
    matched: DialectMatch,
    source_attributes: BTreeMap<NonBlankString, String>,
    body: DecodeBody,
    typed_records: Claims,
    admitted_ir_entities: u64,
    ctx: &'ctx DecodeContext<'arena>,
}

impl<'ctx, 'arena> StepDecodeSession<'ctx, 'arena> {
    fn new(
        exchange: &Exchange,
        diagnostics: &[ParseDiagnostic],
        ctx: &'ctx DecodeContext<'arena>,
        mode: DecodeMode<'_>,
    ) -> StepDecodeSession<'ctx, 'arena> {
        let mut attributes = BTreeMap::new();
        attributes.insert(
            cadmpeg_core::nonblank_literal!("schema"),
            exchange.joined_schema_identifiers(),
        );
        if let DecodeMode::Decode(packaging) = mode {
            packaging.add_source_attributes(&mut attributes);
        }
        let header_attribute_losses = header::add_source_attributes(exchange, &mut attributes);
        let primary = StepDialect::classify(exchange);
        let dialect_loss = crate::dialect::dialect_loss(&primary);
        let schema_edition_loss = crate::dialect::schema_edition_loss(exchange, &primary);
        let ir = CadIr::empty();

        let mut body = DecodeBody::new(if ctx.container_only() {
            cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {}
        } else {
            cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                false,
            )
        });
        body.coverage
            .record(crate::coverage::DATA_SECTIONS, exchange.data().len());
        body.coverage
            .record(crate::coverage::ENTITY_INSTANCES, exchange.records().len());
        for entry in exchange.references() {
            body.notes.push(format!(
                "external reference {} -> {}",
                entry.name, entry.uri
            ));
        }
        body.losses.extend(dialect_loss);
        body.losses.extend(schema_edition_loss);
        body.losses.extend(header_attribute_losses);
        for diagnostic in diagnostics {
            let (code, tag) = match diagnostic.kind {
                crate::parse::ParseDiagnosticKind::RecordOmitted => {
                    (StepLossCode::ParseRecordOmitted, "data_record")
                }
                crate::parse::ParseDiagnosticKind::SectionEntryOmitted => {
                    (StepLossCode::ParseRecordOmitted, "section_entry")
                }
                crate::parse::ParseDiagnosticKind::PreambleOmitted => {
                    (StepLossCode::ParsePreambleOmitted, "preamble")
                }
                crate::parse::ParseDiagnosticKind::DraftExchangeGrammar => {
                    (StepLossCode::ParseDraftGrammar, "draft_grammar")
                }
                crate::parse::ParseDiagnosticKind::EnvelopeIncomplete => {
                    (StepLossCode::ParseEnvelopeIncomplete, "envelope")
                }
                crate::parse::ParseDiagnosticKind::HeaderMetadataNoncanonical => {
                    (StepLossCode::HeaderMetadataNoncanonical, "header_metadata")
                }
                crate::parse::ParseDiagnosticKind::PresentationMetadataUnusable => (
                    StepLossCode::ParseNoncanonicalSyntax,
                    "presentation_metadata",
                ),
                crate::parse::ParseDiagnosticKind::PresentationLiteralUnrepresentable => (
                    StepLossCode::ParsePresentationLiteralUnrepresentable,
                    "presentation_metadata",
                ),
                crate::parse::ParseDiagnosticKind::ComplexPartialsNotAlphabetical => {
                    (StepLossCode::ParseNoncanonicalSyntax, "complex_entity")
                }
                crate::parse::ParseDiagnosticKind::OmittedEntityName => {
                    (StepLossCode::ParseNoncanonicalSyntax, "entity_name")
                }
                crate::parse::ParseDiagnosticKind::EntityNameUnreadable => {
                    (StepLossCode::MetadataStringInvalid, "entity_name")
                }
                crate::parse::ParseDiagnosticKind::SchemaObjectIdentifierOutOfRange => (
                    StepLossCode::SchemaObjectIdentifierOutOfRange,
                    "schema_identifier",
                ),
                crate::parse::ParseDiagnosticKind::ImplementationLevelUnverified => (
                    StepLossCode::ImplementationLevelUnverified,
                    "implementation_level",
                ),
                crate::parse::ParseDiagnosticKind::ReferenceUnresolved => {
                    (StepLossCode::ParseNoncanonicalSyntax, "reference")
                }
            };
            let message = diagnostic.message.clone();
            let loss = code.note(message).with_provenance(
                cadmpeg_ir::SourceProvenance::root(
                    crate::dialect::registry_ids::FORMAT,
                    u64_from_index(diagnostic.offset),
                )
                .with_tag(tag),
            );
            body.losses.push(loss);
        }

        let typed_records =
            header::add_protocol_attributes(exchange, &mut attributes, &mut body.losses);
        Self {
            ir,
            matched: primary,
            source_attributes: attributes,
            body,
            typed_records,
            admitted_ir_entities: 0,
            ctx,
        }
    }

    fn charge_pending_ir_entities(&mut self, operation: &'static str) -> Result<(), CodecError> {
        let current_entities = u64_from_index(self.ir.entity_count());
        if current_entities < self.admitted_ir_entities {
            self.admitted_ir_entities = current_entities;
            return Ok(());
        }
        let additional_entities = current_entities.abs_diff(self.admitted_ir_entities);
        self.ctx.charge_entities(additional_entities, operation)?;
        self.admitted_ir_entities = current_entities;
        Ok(())
    }

    fn absorb<T>(&mut self, outcome: &mut StageOutcome<T>) {
        self.typed_records
            .append(std::mem::take(&mut outcome.claims));

        self.body.losses.append(&mut outcome.losses);

        self.body.notes.append(&mut outcome.notes);
    }

    fn into_result(
        mut self,
        source_fidelity: SourceFidelity,
        opaque_offsets: BTreeSet<usize>,
    ) -> AnalyzedExchange {
        self.ir.source = Some(SourceMeta::classified(
            cadmpeg_core::dialect::DialectLayers::of(self.matched.clone()),
            self.source_attributes,
        ));
        AnalyzedExchange {
            decoded: Decoded {
                ir: self.ir,
                body: self.body,
                source_fidelity,
            },
            matched: self.matched,
            opaque_offsets,
        }
    }
}

pub(crate) struct AnalyzedExchange {
    pub(crate) decoded: Decoded,
    pub(crate) matched: DialectMatch,
    pub(crate) opaque_offsets: BTreeSet<usize>,
}

struct OpaqueSourceRecord {
    unknown_id: UnknownId,
    span: std::ops::Range<usize>,
    links: BTreeSet<u64>,
}

pub(crate) fn decode_exchange(
    input: &[u8],
    mut exchange: Exchange,
    diagnostics: &[ParseDiagnostic],
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    packaging: Packaging<'_>,
    decode_digest: Sha256Digest,
) -> Result<Decoded, CodecError> {
    decode_exchange_mode(
        input,
        &mut exchange,
        diagnostics,
        DecodeMode::Decode(packaging),
        ctx,
        token,
        decode_digest,
    )
    .map(|result| result.decoded)
}

pub(crate) fn analyze_exchange(
    input: &[u8],
    exchange: &mut Exchange,
    diagnostics: &[ParseDiagnostic],
    ctx: &DecodeContext<'_>,
    token: NativeToken,
) -> Result<AnalyzedExchange, CodecError> {
    let decode_digest = Sha256Digest::digest(input);
    decode_exchange_mode(
        input,
        exchange,
        diagnostics,
        DecodeMode::Inspect,
        ctx,
        token,
        decode_digest,
    )
}

fn decode_exchange_mode(
    input: &[u8],
    exchange: &mut Exchange,
    diagnostics: &[ParseDiagnostic],
    mode: DecodeMode<'_>,
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    decode_digest: Sha256Digest,
) -> Result<AnalyzedExchange, CodecError> {
    let mut session = StepDecodeSession::new(exchange, diagnostics, ctx, mode);
    let (given_up, dependents) = give_up_statements(input, exchange, ctx)?;
    session
        .body
        .losses
        .extend(given_up.iter().map(GivenUpPart::loss).chain(dependents));
    if ctx.container_only() {
        return Ok(session.into_result(SourceFidelity::new(decode_digest), BTreeSet::new()));
    }
    session.body.losses.extend(anchors::losses(exchange));

    let mut header_spans = Vec::new();
    if diagnostics.iter().any(|diagnostic| {
        matches!(
            diagnostic.kind,
            crate::parse::ParseDiagnosticKind::DraftExchangeGrammar
                | crate::parse::ParseDiagnosticKind::HeaderMetadataNoncanonical
                | crate::parse::ParseDiagnosticKind::ImplementationLevelUnverified
                | crate::parse::ParseDiagnosticKind::SchemaObjectIdentifierOutOfRange
        )
    }) || exchange
        .given_up()
        .iter()
        .any(|statement| statement.kind == "header_record")
    {
        for record in exchange.header() {
            header_spans.push(record.offset..record.end);
        }
    }
    let (
        derived_csg,
        computed_tolerances,
        faces_by_source,
        length_unit_record,
        mut locally_refined_records,
        manufacturing_out,
        design_recipes_out,
        config_control_out,
        kinematics_out,
        harness_out,
        additive_out,
        laminate_out,
    ) = if exchange.is_draft() && uses_draft_attribute_layout(exchange) {
        (
            Vec::new(),
            BTreeMap::new(),
            BTreeMap::new(),
            None,
            Vec::new(),
            None,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
    } else {
        let withheld = match composites::find(exchange, session.ctx)? {
            Some(composites) => {
                session.body.losses.push(composites.loss);
                composites.withheld
            }
            None => BTreeSet::new(),
        };
        let withheld_records = exchange.withhold(&withheld, session.ctx)?;
        session.charge_pending_ir_entities("step_geometry_decode")?;
        let (mut geometry, carrier_index) =
            geometry::decode(exchange, &mut session.ir, session.ctx)?;
        let mut unit_contradictions = plant_dimensions::check(exchange, session.ctx)?;
        geometry.losses.append(&mut unit_contradictions);
        session.charge_pending_ir_entities("step_carrier_index")?;
        session.charge_pending_ir_entities("step_topology_decode")?;

        let mut topology =
            topology::decode(exchange, &mut session.ir, &carrier_index, session.ctx)?;
        let computed_tolerances = geometry::infer_edge_parameter_ranges(
            &mut session.ir,
            session.ctx,
            &mut geometry.losses,
        )?;
        topology::outer_bounds::settle(
            exchange,
            &topology.value,
            &mut session.ir,
            &mut topology.losses,
            session.ctx,
        )?;
        session.charge_pending_ir_entities("step_torus_sheet_selection")?;
        state_spindle_sheets(
            session.ctx,
            &mut session.ir,
            &mut geometry.losses,
            |surface, _| {
                ProceduralSurfaceId::from(ids::construction(
                    kind!("degenerate_torus"),
                    surface.key(),
                ))
            },
            |message| StepLossCode::TorusSheetUnresolved.note(message),
            |message| StepLossCode::TorusSheetAssumed.note(message),
        )?;
        let owned_carriers = geometry::topology_owned_carriers(&session.ir, &carrier_index);
        session.charge_pending_ir_entities("step_topology_association")?;
        geometry::associate_topology_carriers(
            exchange,
            &mut session.ir,
            &carrier_index,
            &owned_carriers,
        );
        session.charge_pending_ir_entities("step_replica_association")?;
        geometry::associate_replica_bases(exchange, &mut session.ir, &carrier_index);
        session.charge_pending_ir_entities("step_pcurve_association")?;
        geometry::associate_pcurve_supports(exchange, &mut session.ir, &carrier_index);
        session.charge_pending_ir_entities("step_geometric_set_association")?;
        geometry::associate_free_geometric_set_members(
            exchange,
            &mut session.ir,
            &carrier_index,
            &owned_carriers,
            &mut geometry.losses,
        );
        session.charge_pending_ir_entities("step_representation_association")?;
        geometry::associate_free_representation_members(
            exchange,
            &mut session.ir,
            &carrier_index,
            &owned_carriers,
            &mut geometry.losses,
        );
        session.charge_pending_ir_entities("step_presentation_carrier_association")?;
        geometry::associate_free_presentation_carriers(
            exchange,
            &mut session.ir,
            &carrier_index,
            &owned_carriers,
            &mut geometry.losses,
            session.ctx,
        )?;
        session.charge_pending_ir_entities("step_surface_curve_association")?;
        geometry::associate_surface_curve_supports(
            exchange,
            &mut session.ir,
            &carrier_index,
            &owned_carriers,
            session.ctx,
        )?;
        session.charge_pending_ir_entities("step_source_ownership")?;
        ownership::mark_supports(exchange, &mut session.ir, session.ctx)?;
        session.charge_pending_ir_entities("step_csg_decode")?;
        let mut csg = csg::decode(
            exchange,
            &geometry.value,
            &mut topology.value,
            &mut session.ir,
            session.ctx,
        )?;
        topology::tolerances::carry_context_uncertainties(
            exchange,
            &mut session.ir,
            &geometry.value.uncertainties,
            &topology.value,
            &mut geometry.losses,
        );
        session.charge_pending_ir_entities("step_product_decode")?;
        let mut product = product::decode(
            exchange,
            &geometry.value,
            &topology.value,
            &mut session.ir,
            session.ctx,
            &mut session.admitted_ir_entities,
            product::MAX_OCCURRENCES,
        )?;
        session.charge_pending_ir_entities("step_csg_design")?;
        let mut design_losses = csg::attach_design(
            &csg.value,
            exchange,
            &product.value.product_definition_ids_by_shape,
            &mut session.ir,
        );
        csg.losses.append(&mut design_losses);
        session.charge_pending_ir_entities("step_tessellation_decode")?;
        let mut tessellation = tessellation::decode(
            exchange,
            &geometry.value,
            &topology.value,
            &product.value.product_definition_ids_by_shape,
            &mut session.ir,
            session.ctx,
        )?;
        session.charge_pending_ir_entities("step_pmi_decode")?;
        let mut aspects = pmi::Aspects::new(exchange, &topology.value, &session.ir, session.ctx)?;
        let mut pmi = pmi::decode(
            exchange,
            &geometry.value,
            &product.value.product_definition_ids_by_shape,
            &product.value.prototypes_by_definition,
            &mut aspects,
            &mut session.ir,
            session.ctx,
        )?;
        session.charge_pending_ir_entities("step_presentation_decode")?;
        let mut presentation = presentation::decode(
            exchange,
            &topology.value,
            &pmi.value.folded,
            &mut session.ir,
            &product.value.product_definition_ids_by_source,
            session.ctx,
        )?;
        session.charge_pending_ir_entities("step_validation_decode")?;
        let mut counts =
            pmi::counts::decode(exchange, &product.value, &mut session.ir, session.ctx)?;
        let mut validation = validation::decode(
            validation::ValidationSources {
                input,
                exchange,
                geometry: &geometry.value,
                topology: &topology.value,
                definitions_by_shape: &product.value.product_definition_ids_by_shape,
            },
            &mut aspects,
            &mut session.ir,
            session.ctx,
            &counts.claims,
        )?;
        validation.claims.append(counts.claims);
        validation.losses.append(&mut counts.losses);
        let mut user_attributes = user_attributes::decode(
            exchange,
            &product.value,
            &mut aspects,
            &mut session.ir,
            session.ctx,
        )?;
        session.charge_pending_ir_entities("step_management_decode")?;
        let management = management::decode(
            exchange,
            &product.value,
            &withheld,
            &mut session.ir,
            session.ctx,
            &mut session.admitted_ir_entities,
        )?;
        session.charge_pending_ir_entities("step_dependency_decode")?;
        let mut dependencies = dependencies::decode(
            exchange,
            &product.value,
            &mut session.ir,
            session.ctx,
            &mut session.admitted_ir_entities,
        )?;
        let mut mfg = manufacturing::decode(
            input,
            exchange,
            geometry.value.length_unit_record.factor_to_mm,
        );
        session.body.losses.append(&mut mfg.losses);
        session.typed_records.append(mfg.claims);
        let mut recipes = design_recipe::decode(
            input,
            exchange,
            geometry.value.length_unit_record.factor_to_mm,
        );
        session.body.losses.append(&mut recipes.losses);
        session.typed_records.append(recipes.claims);
        let mut config_control = configuration_control::decode(
            input,
            exchange,
            geometry.value.length_unit_record.factor_to_mm,
        );
        session.body.losses.append(&mut config_control.losses);
        session.typed_records.append(config_control.claims);
        let mut kinematics = kinematics::decode(
            input,
            exchange,
            geometry.value.length_unit_record.factor_to_mm,
        );
        session.body.losses.append(&mut kinematics.losses);
        session.typed_records.append(kinematics.claims);
        let mut harness = harness::decode(
            input,
            exchange,
            geometry.value.length_unit_record.factor_to_mm,
        );
        session.body.losses.append(&mut harness.losses);
        session.typed_records.append(harness.claims);
        let mut additive = additive_manufacturing::decode(
            input,
            exchange,
            geometry.value.length_unit_record.factor_to_mm,
        );
        session.body.losses.append(&mut additive.losses);
        session.typed_records.append(additive.claims);
        if session.ir.has_transferred_geometry() {
            session.body.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                true,
            );
        }

        session.absorb(&mut dependencies);
        session.absorb(&mut presentation);
        session.absorb(&mut product);
        session.absorb(&mut tessellation);
        session.absorb(&mut topology);
        session.absorb(&mut csg);
        session.absorb(&mut geometry);
        session.absorb(&mut pmi);
        session.absorb(&mut validation);
        session.absorb(&mut user_attributes);
        session.typed_records.append(management);

        session.charge_pending_ir_entities("step_drawing_decode")?;
        let mut drawing = drawing::decode(
            exchange,
            &geometry.value,
            &product.value.product_definition_ids_by_shape,
            &drawing::Items {
                annotations: &pmi.value.flat_items(),
                folded: &pmi.value.folded,
                bodies: &topology.value.body_by_root,
            },
            &mut session.ir,
            session.ctx,
        )?;
        session.absorb(&mut drawing);
        for id in &drawing.value.released {
            session.typed_records.remove(*id);
        }
        pmi::settle_strokes(&drawing.value.strokes, &mut session.ir);
        let mut post_decode_losses = Vec::new();
        pmi::place_on_drawings(
            exchange,
            &drawing.value.corners,
            &pmi.value.flat,
            &mut session.ir,
            &mut post_decode_losses,
        );
        session.charge_pending_ir_entities("step_carrier_retention")?;
        retain_unowned_carriers(
            exchange,
            &mut session.ir,
            &carrier_index,
            &mut session.typed_records,
            &mut post_decode_losses,
            session.ctx,
        )?;

        session.body.losses.append(&mut post_decode_losses);

        session.charge_pending_ir_entities("step_opaque_record_retention")?;
        let recovered_boundary_roles = session
            .body
            .losses
            .iter()
            .any(|loss| loss.code == StepLossCode::FaceMultipleOuterBounds.kind());
        if recovered_boundary_roles {
            topology::retain_noncanonical_face_sources(
                exchange,
                &topology.value,
                &mut session.typed_records,
                session.ctx,
            )?;
        }
        exchange.restore(withheld_records, session.ctx)?;
        let mut laminate = laminate::decode(
            input,
            exchange,
            geometry.value.length_unit_record.factor_to_mm,
        );
        session.body.losses.append(&mut laminate.losses);
        session.typed_records.append(laminate.claims);
        (
            csg.value.derived,
            computed_tolerances,
            topology.value.faces_by_source,
            Some(geometry.value.length_unit_record),
            geometry.value.locally_refined,
            Some((mfg.histories, mfg.task_graphs)),
            recipes.recipes,
            config_control.records,
            kinematics.records,
            harness.records,
            additive.records,
            laminate.records,
        )
    };
    if matches!(mode, DecodeMode::Decode(_)) {
        let metadata_offsets = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.kind.retains_presentation_record())
            .map(|diagnostic| diagnostic.offset)
            .collect::<std::collections::BTreeSet<_>>();
        for (&id, record) in exchange.records() {
            if metadata_offsets.contains(&record.span.start) {
                session.typed_records.remove(id);
            }
        }
    }
    let mut unread_carrier_ids = BTreeSet::new();
    for (carrier, record) in unread_carriers(&mut session.ir) {
        if let Some(id) = source_record_id(record.as_str()) {
            session.typed_records.remove(id);
        }
        unread_carrier_ids.insert(carrier.to_owned());
    }
    claim_styled_representations(exchange, &mut session.typed_records);
    let (instances, instance_losses) = give_up_instances(
        input,
        exchange,
        &session.typed_records,
        &given_up,
        session.ctx,
    )?;
    session.body.losses.extend(instance_losses);
    let opaque_offsets = match mode {
        DecodeMode::Decode(_) => BTreeSet::new(),
        DecodeMode::Inspect => inspect_opaque_offsets(exchange, &session.typed_records),
    };
    let mut counts = BTreeMap::<String, OpaqueKind>::new();
    let mut opaque_ids = BTreeMap::new();
    let mut source_targets = BTreeMap::new();
    let mut opaque_sources = Vec::new();
    let mut source_fidelity = SourceFidelity::new(decode_digest);
    if !derived_csg.is_empty() || !computed_tolerances.is_empty() {
        let mut annotations =
            cadmpeg_ir::AnnotationBuilder::resume(std::mem::take(&mut source_fidelity.annotations));
        for identity in &derived_csg {
            annotations.exactness(identity, cadmpeg_ir::Exactness::Derived);
        }
        for edge in &session.ir.geometry.edges {
            // A larger context uncertainty replaces a computed tolerance.
            if computed_tolerances
                .get(&edge.id)
                .is_some_and(|computed| edge.tolerance == Some(*computed))
            {
                annotations.derived_field(&edge.id, cadmpeg_ir::field_name!("tolerance"));
            }
        }
        source_fidelity.annotations = annotations.build();
    }
    if matches!(mode, DecodeMode::Decode(_)) {
        for (&id, record) in exchange.records() {
            if session.typed_records.contains(id) {
                continue;
            }
            let mut unknown_id = opaque_record_id(id, record)?;
            if let Some(faces) = faces_by_source.get(&id) {
                if faces
                    .iter()
                    .any(|face| face.as_str() == unknown_id.as_str())
                {
                    unknown_id = UnknownId::mint(format!("step:file:retained-data#{id}"))
                        .map_err(CodecError::malformed)?;
                }
            }
            if unread_carrier_ids.contains(unknown_id.as_str()) {
                unknown_id = UnknownId::mint(format!("step:file:retained-data#{id}"))
                    .map_err(CodecError::malformed)?;
            }
            opaque_ids.insert(id, unknown_id);
        }
        for (_, record) in unread_carriers(&mut session.ir) {
            if let Some(stored) =
                source_record_id(record.as_str()).and_then(|id| opaque_ids.get(&id))
            {
                record.clone_from(stored);
            }
        }

        for (&id, record) in exchange.records() {
            if session.typed_records.contains(id) {
                continue;
            }
            count_unknown_kind(&mut counts, record)?;
            let mut links = BTreeSet::new();
            for partial in &record.partials {
                for value in &partial.parameters {
                    reference::each_entity(value, session.ctx, "step_reference_walk", |id| {
                        links.insert(id);
                    })?;
                }
            }
            let unknown_id = &opaque_ids[&id];

            opaque_sources.push(OpaqueSourceRecord {
                unknown_id: unknown_id.clone(),
                span: record.span.clone(),
                links,
            });
        }
        let mut target_ids = BTreeSet::new();
        for id in opaque_sources
            .iter()
            .flat_map(|source| source.links.iter().copied())
        {
            target_ids.insert(id);
        }
        source_targets = record_targets(&session.ir, |record_id| target_ids.contains(&record_id));
    } else {
        for (&id, record) in exchange.records() {
            if session.typed_records.contains(id) {
                continue;
            }
            count_unknown_kind(&mut counts, record)?;
        }
    }
    let accounting = {
        byte_accounting(
            input,
            exchange,
            &session.typed_records,
            &header_spans,
            session.ctx,
        )?
    };
    if matches!(mode, DecodeMode::Decode(_)) {
        let omitted_spans = exchange.omitted_spans().to_vec();
        let signature_spans = exchange.release_source_graph();
        let mut opaque = Vec::new();
        for (span, omitted) in header_spans
            .iter()
            .map(|span| (span, false))
            .chain(omitted_spans.iter().map(|span| (span, true)))
        {
            let bytes = session.ctx.retained_copy(
                &input[span.clone()],
                if omitted {
                    "step_omitted_record"
                } else {
                    "step_header_record"
                },
            )?;
            let id = if omitted {
                ids::omitted_record(span.start)
            } else {
                ids::header(span.start)
            };
            let record = UnknownRecord::retained(id, u64_from_index(span.start), bytes, Vec::new());
            opaque.push(if omitted {
                record.with_untyped([ArenaClass::Model])
            } else {
                record
            });
        }
        for source in opaque_sources {
            let bytes = session
                .ctx
                .retained_copy(&input[source.span.clone()], "step_opaque_record")?;
            let mut links = Vec::new();
            for id in source.links {
                if let Some(unknown_id) = opaque_ids.get(&id) {
                    links.push(unknown_id.as_str().to_string());
                }
                if let Some(targets) = source_targets.get(&id) {
                    for target in targets {
                        links.push(target.clone());
                    }
                }
            }
            opaque.push(
                UnknownRecord::retained(
                    source.unknown_id,
                    u64_from_index(source.span.start),
                    bytes,
                    links,
                )
                .with_untyped([ArenaClass::Model]),
            );
        }
        for (index, signature) in signature_spans.into_iter().enumerate() {
            let bytes = session
                .ctx
                .retained_copy(&input[signature.clone()], "step_signature_record")?;
            counts
                .entry(String::from("SIGNATURE"))
                .or_default()
                .add(signature.start)?;
            opaque.push(UnknownRecord::retained(
                ids::signature(index),
                u64_from_index(signature.start),
                bytes,
                Vec::new(),
            ));
        }
        if let Some(length_unit_record) = length_unit_record.as_ref() {
            if session
                .ctx
                .wants_native(crate::dialect::registry_ids::FORMAT)
            {
                session.ir.native.own_mut(token).set_arena(
                    session.ctx,
                    crate::native::LENGTH_UNITS_ARENA,
                    std::slice::from_ref(length_unit_record),
                )?;
            }
        }
        if !locally_refined_records.is_empty() {
            locally_refined::attach_associations(&mut locally_refined_records, &session.ir);
            locally_refined::store_native(
                &mut session.ir,
                token,
                &locally_refined_records,
                session.ctx,
            )?;
        }
        if let Some((histories, task_graphs)) = manufacturing_out.as_ref() {
            manufacturing::store_native(
                &mut session.ir,
                token,
                histories,
                task_graphs,
                session.ctx,
            )?;
        }
        if !design_recipes_out.is_empty() {
            design_recipe::store_native(&mut session.ir, token, &design_recipes_out, session.ctx)?;
        }
        if !config_control_out.is_empty() {
            configuration_control::store_native(
                &mut session.ir,
                token,
                &config_control_out,
                session.ctx,
            )?;
        }
        if !kinematics_out.is_empty() {
            kinematics::store_native(&mut session.ir, token, &kinematics_out, session.ctx)?;
        }
        if !harness_out.is_empty() {
            harness::store_native(&mut session.ir, token, &harness_out, session.ctx)?;
        }
        if !additive_out.is_empty() {
            additive_manufacturing::store_native(
                &mut session.ir,
                token,
                &additive_out,
                session.ctx,
            )?;
        }
        if !laminate_out.is_empty() {
            laminate::store_native(&mut session.ir, token, &laminate_out, session.ctx)?;
        }
        source_fidelity.attach_native_unknown_records(
            &mut session.ir,
            "step",
            opaque,
            session.ctx,
        )?;
        GivenUpPart::commit_all(
            given_up.into_iter().chain(instances),
            session.ctx,
            &mut session.ir,
            &mut source_fidelity,
            &mut Vec::new(),
        )?;
    }
    let coverage = &mut session.body.coverage;
    coverage.record(crate::coverage::BYTES_STRUCTURAL, accounting.structural);
    coverage.record(crate::coverage::BYTES_TYPED, accounting.typed);
    coverage.record(crate::coverage::BYTES_NAMED_OPAQUE, accounting.opaque);
    coverage.record(crate::coverage::BYTES_UNCLASSIFIED, accounting.unclassified);
    if accounting.unclassified > 0 {
        session
            .body
            .losses
            .push(StepLossCode::ByteAccountingUnclassified.note(format!(
                "STEP byte accounting left {} byte(s) unclassified",
                accounting.unclassified
            )));
    }
    let accounting_note = format!(
        "byte accounting: {} structural, {} typed, {} named opaque, {} unclassified",
        accounting.structural, accounting.typed, accounting.opaque, accounting.unclassified
    );

    session.body.notes.push(accounting_note);
    for (name, kind) in counts {
        let message = format!(
            "preserved {} {name} instance(s) as named opaque STEP records",
            kind.count
        );
        let provenance = cadmpeg_ir::SourceProvenance::root(
            crate::dialect::registry_ids::FORMAT,
            u64_from_index(kind.first),
        )
        .with_tag(name);
        session.body.losses.push(
            StepLossCode::OpaqueRecordPreserved
                .note(message)
                .with_provenance(provenance)
                .with_count(u64_from_index(kind.count)),
        );
    }
    session.charge_pending_ir_entities("step_admit_ir_entities")?;
    Ok(session.into_result(source_fidelity, opaque_offsets))
}

fn uses_draft_attribute_layout(exchange: &Exchange) -> bool {
    exchange.records().values().any(|record| {
        record.partials.iter().any(|partial| {
            let flat_coords = matches!(partial.name.as_str(), "CARTESIAN_POINT" | "DIRECTION")
                && partial.parameters.len() == 4
                && partial.parameters[1..]
                    .iter()
                    .all(|v| v.number().is_some());
            let inline_entity = partial.parameters.iter().any(|value| match value {
                Value::Typed(_, inner) => matches!(inner.as_ref(), Value::List(_)),
                Value::List(items) => items.iter().any(|item| {
                    matches!(item, Value::Typed(_, inner) if matches!(inner.as_ref(), Value::List(_)))
                }),
                _ => false,
            });
            flat_coords || inline_entity
        })
    })
}

fn claim_styled_representations(exchange: &Exchange, claims: &mut Claims) {
    const NAME: &str = "MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION";
    for (id, record) in exchange.entities(NAME) {
        let [name, items, context] = record.parameters() else {
            continue;
        };
        let blank = matches!(string_text(exchange, name, id, "representation name"),
            Ok(Some(name)) if name.trim().is_empty());
        let claimed = |value: &Value| {
            value
                .reference()
                .is_some_and(|member| claims.contains(member))
        };
        if record.simple_name() == Some(NAME)
            && blank
            && claimed(context)
            && items
                .list()
                .is_some_and(|items| !items.is_empty() && items.iter().all(claimed))
        {
            claims.insert(id);
        }
    }
}

fn give_up_statements(
    input: &[u8],
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<GivenUpPart>, Vec<LossNote>), CodecError> {
    let mut parts = Vec::new();
    let mut dependents = Vec::new();
    for statement in exchange.given_up() {
        let bytes = input
            .get(statement.span.clone())
            .ok_or_else(|| CodecError::malformed("given-up STEP statement escapes the exchange"))?;
        let part = Part::at(
            crate::dialect::registry_ids::FORMAT,
            statement.kind,
            u64_from_index(statement.span.start),
            bytes,
            [ArenaClass::Model],
        )
        .losing_entries(
            statement
                .lost
                .iter()
                .map(|(record, entry)| format!("#{record} entry #{entry}")),
        );
        let part = ctx.give_up_part(
            part,
            statement.cause.cause(),
            statement.cause.clone().into_error(),
        )?;
        for record in &statement.dropped {
            dependents.push(dropped_with(
                ids::omitted_record(record.offset),
                part.id().clone(),
            ));
        }
        parts.push(part);
    }
    Ok((parts, dependents))
}

fn instance_is_lost(exchange: &Exchange, id: u64) -> bool {
    exchange.lost().contains(id)
        || (!exchange.records().contains_key(id) && exchange.lost_record(id).is_some())
}

fn drop_with_lost(exchange: &Exchange, id: u64, needs: impl IntoIterator<Item = u64>) -> bool {
    let lost = needs
        .into_iter()
        .find(|&needs| instance_is_lost(exchange, needs));
    if let Some(needs) = lost {
        exchange.lost().drop_with(id, needs);
    }
    lost.is_some()
}

fn drop_with_lost_reference(
    exchange: &Exchange,
    id: u64,
    record: &RawRecord,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let mut references = BTreeSet::new();
    for value in record
        .partials
        .iter()
        .flat_map(|partial| &partial.parameters)
    {
        reference::each_entity(value, ctx, "step_reference_walk", |id| {
            references.insert(id);
        })?;
    }
    Ok(drop_with_lost(exchange, id, references))
}

/// Gives up each DATA instance the reader gave up as one part, and notes
/// each instance it dropped with the record it needs (§3.3). An instance
/// that no pass types keeps its exact source as an opaque record, so its
/// part keeps the digest only. `statements` are the parts of
/// [`Exchange::given_up`], in its order.
fn give_up_instances(
    input: &[u8],
    exchange: &Exchange,
    typed: &Claims,
    statements: &[GivenUpPart],
    ctx: &DecodeContext<'_>,
) -> Result<(Vec<GivenUpPart>, Vec<LossNote>), CodecError> {
    let Lists {
        instances: lost,
        records,
    } = exchange.lost().take();
    let mut parts = Vec::new();
    let mut losses = Vec::new();
    let mut stubs = BTreeMap::new();
    for (&id, entry) in &lost {
        let &Lost::GivenUp { cause, ref error } = entry else {
            continue;
        };
        let Some(instance) = exchange.records().get(id) else {
            continue;
        };
        let bytes = input
            .get(instance.span.clone())
            .ok_or_else(|| CodecError::malformed("given-up STEP instance escapes the exchange"))?;
        let mut part = Part::at(
            crate::dialect::registry_ids::FORMAT,
            "data_record",
            u64_from_index(instance.span.start),
            bytes,
            [ArenaClass::Model],
        );
        if !typed.contains(id) {
            part = part.digest_only();
        }
        let part = ctx.give_up_part(part, cause, CodecError::malformed(error))?;
        stubs.insert(id, Identity::from(part.id().clone()));
        losses.push(part.loss());
        parts.push(part);
    }
    let needed = |mut needs: u64| {
        let mut visited = BTreeSet::new();
        while visited.insert(needs) {
            if let Some(stub) = stubs.get(&needs) {
                return Some(stub.clone());
            }
            match lost.get(&needs) {
                Some(Lost::Dropped {
                    record: Some(record),
                    ..
                }) => return Some(record.clone()),
                Some(Lost::Dropped {
                    needs: next,
                    record: None,
                }) => needs = *next,
                Some(Lost::GivenUp { .. }) | None => {
                    return exchange
                        .lost_record(needs)
                        .and_then(|statement| statements.get(statement))
                        .map(|part| Identity::from(part.id().clone()));
                }
            }
        }
        None
    };
    let dropped = lost
        .values()
        .filter_map(|cause| match cause {
            Lost::Dropped {
                needs,
                record: Some(record),
            } => Some((record, *needs)),
            _ => None,
        })
        .chain(records.iter().map(|(record, needs)| (record, *needs)));
    for (record, needs) in dropped {
        losses.push(match needed(needs) {
            Some(needed) => dropped_with(record.clone(), needed),
            None => GivenUpRecord::new(
                record.clone(),
                Cause::Undecoded,
                format_args!("it needs instance #{needs}, which the decode holds as no record"),
            )
            .loss(),
        });
    }
    Ok((parts, losses))
}

fn insert_retained_identity(identities: &mut BTreeSet<String>, identity: &str) {
    if !identities.contains(identity) {
        let copy = identity.to_string();
        identities.insert(copy);
    }
}

fn retain_unowned_carriers(
    exchange: &Exchange,
    ir: &mut CadIr,
    carrier_index: &index::CarrierIndex,
    typed_records: &mut Claims,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    let mut owned = BTreeSet::new();
    for coedge in &ir.geometry.coedges {
        for use_ in &coedge.pcurves {
            insert_retained_identity(&mut owned, use_.pcurve.as_str());
        }
    }
    for loop_ in &ir.geometry.loops {
        for pcurve in loop_.vertex_pcurves() {
            insert_retained_identity(&mut owned, pcurve.pcurve.as_str());
        }
    }
    for surface in &ir.geometry.procedural_surfaces {
        let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::CurveBounded {
            boundary_pcurves,
            ..
        } = surface.definition()
        else {
            continue;
        };
        for pcurve in boundary_pcurves {
            insert_retained_identity(&mut owned, pcurve.as_str());
        }
    }
    let mut unowned_pcurves = BTreeSet::new();
    for (&id, record) in exchange.records() {
        if record
            .partials
            .iter()
            .any(|partial| partial.name == "PCURVE")
            && !owned.contains(ids::data(kind!("pcurve"), id).as_str())
        {
            unowned_pcurves.insert(id);
        }
    }
    let referenced = referenced_record_ids(exchange, ir, typed_records, carrier_index, ctx)?;
    for (id, _) in exchange.entities("CARTESIAN_POINT") {
        let transferred = carrier_index
            .points
            .get(&id)
            .and_then(|carrier| ir.geometry.points.get(carrier.index.0))
            .is_some_and(|point| point.source_object.is_some());
        if !transferred && !referenced.get(id).unwrap_or_default() {
            typed_records.remove(id);
        }
    }
    let direct_carriers = ir
        .geometry
        .points
        .iter()
        .filter(|point| point.source_object.is_none())
        .map(|point| point.id.as_str())
        .chain(
            ir.geometry
                .curves
                .iter()
                .filter(|curve| curve.source_object.is_none())
                .map(|curve| curve.id.as_str()),
        )
        .chain(
            ir.geometry
                .surfaces
                .iter()
                .filter(|surface| surface.source_object.is_none())
                .map(|surface| surface.id.as_str()),
        )
        .filter_map(step_instance_id)
        .filter(|id| exchange.records().contains_key(*id) && !referenced.contains_key(*id));
    let mut unowned_direct_carriers = BTreeSet::new();
    for id in direct_carriers {
        unowned_direct_carriers.insert(id);
    }
    associate_unowned_direct_carriers(ir, &unowned_direct_carriers);
    if unowned_pcurves.is_empty() {
        return Ok(());
    }
    let protected_roots = ir
        .geometry
        .vertices
        .iter()
        .map(|vertex| vertex.point.as_str())
        .chain(
            ir.geometry
                .edges
                .iter()
                .filter_map(|edge| edge.curve().map(cadmpeg_ir::ids::CurveId::as_str)),
        )
        .chain(ir.geometry.faces.iter().map(|face| face.surface.as_str()))
        .chain(
            ir.geometry
                .coedges
                .iter()
                .filter_map(|coedge| coedge.use_curve.as_ref().map(|use_| use_.curve.as_str())),
        )
        .chain(
            ir.geometry
                .pcurves
                .iter()
                .filter(|pcurve| owned.contains(pcurve.id.as_str()))
                .map(|pcurve| pcurve.id.as_str()),
        )
        .chain(
            ir.geometry
                .points
                .iter()
                .filter(|point| {
                    point.source_object.as_ref().is_some_and(|source| {
                        source.geometry_role != Some(cadmpeg_ir::SourceGeometryRole::Support)
                    })
                })
                .map(|point| point.id.as_str()),
        )
        .chain(
            ir.geometry
                .curves
                .iter()
                .filter(|curve| {
                    curve.source_object.as_ref().is_some_and(|source| {
                        source.geometry_role != Some(cadmpeg_ir::SourceGeometryRole::Support)
                    })
                })
                .map(|curve| curve.id.as_str()),
        )
        .chain(
            ir.geometry
                .surfaces
                .iter()
                .filter(|surface| {
                    surface.source_object.as_ref().is_some_and(|source| {
                        source.geometry_role != Some(cadmpeg_ir::SourceGeometryRole::Support)
                    })
                })
                .map(|surface| surface.id.as_str()),
        )
        .chain(
            ir.geometry
                .procedural_curves
                .iter()
                .map(|curve| curve.id.as_str()),
        )
        .chain(
            ir.geometry
                .procedural_surfaces
                .iter()
                .map(|surface| surface.id.as_str()),
        )
        .filter_map(step_instance_id)
        .filter(|id| !unowned_pcurves.contains(id));
    let protected = record_closure(protected_roots, exchange, ctx)?;
    let removed_closure = record_closure(unowned_pcurves.iter().copied(), exchange, ctx)?;
    let deleted_pcurves = ir
        .geometry
        .pcurves
        .iter()
        .filter(|pcurve| !retains_carrier(pcurve.id.as_str(), &removed_closure, &protected))
        .count();
    let deleted_points = ir
        .geometry
        .points
        .iter()
        .filter(|point| !retains_carrier(point.id.as_str(), &removed_closure, &protected))
        .count();
    let deleted_curves = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| !retains_carrier(curve.id.as_str(), &removed_closure, &protected))
        .count();
    let deleted_surfaces = ir
        .geometry
        .surfaces
        .iter()
        .filter(|surface| !retains_carrier(surface.id.as_str(), &removed_closure, &protected))
        .count();
    let deleted_procedural_curves = ir
        .geometry
        .procedural_curves
        .iter()
        .filter(|curve| !retains_carrier(curve.id.as_str(), &removed_closure, &protected))
        .count();
    let deleted_procedural_surfaces = ir
        .geometry
        .procedural_surfaces
        .iter()
        .filter(|surface| !retains_carrier(surface.id.as_str(), &removed_closure, &protected))
        .count();
    ir.geometry
        .pcurves
        .retain(|pcurve| owned.contains(pcurve.id.as_str()));
    ir.geometry
        .points
        .retain(|point| retains_carrier(point.id.as_str(), &removed_closure, &protected));
    ir.geometry
        .curves
        .retain(|curve| retains_carrier(curve.id.as_str(), &removed_closure, &protected));
    ir.geometry
        .surfaces
        .retain(|surface| retains_carrier(surface.id.as_str(), &removed_closure, &protected));
    ir.geometry
        .procedural_curves
        .retain(|curve| retains_carrier(curve.id.as_str(), &removed_closure, &protected));
    ir.geometry
        .procedural_surfaces
        .retain(|surface| retains_carrier(surface.id.as_str(), &removed_closure, &protected));
    ir.model.attributes.retain(|attribute| {
        let carrier = match &attribute.target.entity {
            AttributeTarget::Point(id) => id.as_str(),
            AttributeTarget::Curve(id) => id.as_str(),
            AttributeTarget::Surface(id) => id.as_str(),
            _ => return true,
        };
        retains_carrier(carrier, &removed_closure, &protected)
    });
    typed_records.retain(|id| {
        !unowned_pcurves.contains(&id) && (!removed_closure.contains(id) || protected.contains(id))
    });
    let protected_pcurves = unowned_pcurves
        .iter()
        .filter(|id| protected.contains(**id))
        .count();
    let opaque_pcurves = unowned_pcurves.len().abs_diff(protected_pcurves);
    losses.push(StepLossCode::DecodeWarning.note(format!(
        "unowned STEP carrier retention: opaque_pcurves={opaque_pcurves}, protected_pcurves={protected_pcurves}, deleted pcurves={deleted_pcurves}, points={deleted_points}, curves={deleted_curves}, surfaces={deleted_surfaces}, procedural_curves={deleted_procedural_curves}, procedural_surfaces={deleted_procedural_surfaces}"
    )));
    Ok(())
}

fn associate_unowned_direct_carriers(ir: &mut CadIr, ids: &BTreeSet<u64>) {
    for point in &mut ir.geometry.points {
        let Some(id) = step_instance_id(point.id.as_str()) else {
            continue;
        };
        if ids.contains(&id) && point.source_object.is_none() {
            point.source_object = Some(step_source_association(id));
        }
    }
    for curve in &mut ir.geometry.curves {
        let Some(id) = step_instance_id(curve.id.as_str()) else {
            continue;
        };
        if ids.contains(&id) && curve.source_object.is_none() {
            curve.source_object = Some(step_source_association(id));
        }
    }
    for surface in &mut ir.geometry.surfaces {
        let Some(id) = step_instance_id(surface.id.as_str()) else {
            continue;
        };
        if ids.contains(&id) && surface.source_object.is_none() {
            surface.source_object = Some(step_source_association(id));
        }
    }
}

fn step_source_id(id: u64) -> cadmpeg_core::text::NonBlankString {
    cadmpeg_core::nonblank_literal!("#{id}")
}

fn step_source_association(id: u64) -> SourceObjectAssociation {
    SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
        step_source_id(id),
    )
}

fn retains_carrier(identity: &str, removed_closure: &Claims, protected: &Claims) -> bool {
    step_instance_id(identity)
        .is_none_or(|id| !removed_closure.contains(id) || protected.contains(id))
}

fn step_instance_id(identity: &str) -> Option<u64> {
    identity.rsplit_once('#')?.1.parse().ok()
}

fn record_closure(
    roots: impl IntoIterator<Item = u64>,
    exchange: &Exchange,
    ctx: &DecodeContext<'_>,
) -> Result<Claims, CodecError> {
    let mut closure = Claims::default();
    let mut pending = Vec::new();
    for root in roots {
        if closure.contains(root) {
            continue;
        }
        pending.push(root);
        closure.insert(root);
        while let Some(id) = pending.pop() {
            let Some(record) = exchange.records().get(id) else {
                continue;
            };
            for value in record
                .partials
                .iter()
                .flat_map(|partial| partial.parameters.iter())
            {
                reference::each_entity(value, ctx, "step_reference_walk", |id| {
                    if closure.insert(id) {
                        pending.push(id);
                    }
                })?;
            }
        }
    }
    Ok(closure)
}

struct ReferencedRecords<'a> {
    records: &'a crate::parse::Records,
    states: Vec<u8>,
    unstated: BTreeMap<u64, bool>,
}

const REFERENCE_DECIDED: u8 = 1;
const REFERENCE_INCLUDED: u8 = 2;
const REFERENCE_COORDINATE: u8 = 4;
const REFERENCE_TRANSFERRED: u8 = 8;

impl ReferencedRecords<'_> {
    fn get(&self, id: u64) -> Option<bool> {
        match self.records.position(id) {
            Some(position) => {
                let state = self.states[position];
                (state & REFERENCE_INCLUDED != 0).then_some(state & REFERENCE_TRANSFERRED != 0)
            }
            None => self.unstated.get(&id).copied(),
        }
    }

    fn contains_key(&self, id: u64) -> bool {
        self.get(id).is_some()
    }

    #[cfg(test)]
    fn ids(&self) -> Vec<u64> {
        let mut ids = self
            .records
            .keys()
            .copied()
            .filter(|&id| self.contains_key(id))
            .chain(self.unstated.keys().copied())
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids
    }
}

fn referenced_record_ids<'a>(
    exchange: &'a Exchange,
    ir: &CadIr,
    typed_records: &Claims,
    carrier_index: &index::CarrierIndex,
    ctx: &DecodeContext<'_>,
) -> Result<ReferencedRecords<'a>, CodecError> {
    let records = exchange.records();
    let include = |id: u64| {
        let point = carrier_index
            .points
            .get(&id)
            .and_then(|carrier| ir.geometry.points.get(carrier.index.0));
        point.is_some_and(|point| point.source_object.is_none())
            || carrier_index
                .curves
                .get(&id)
                .and_then(|index| ir.geometry.curves.get(index.0))
                .is_some_and(|curve| curve.source_object.is_none())
            || carrier_index
                .surfaces
                .get(&id)
                .and_then(|index| ir.geometry.surfaces.get(index.0))
                .is_some_and(|surface| surface.source_object.is_none())
            || (point.is_none_or(|point| point.source_object.is_none())
                && records
                    .get(id)
                    .is_some_and(|record| record.partial("CARTESIAN_POINT").is_some()))
    };
    let mut references = ReferencedRecords {
        records,
        states: ctx.alloc_filled(records.len(), 0_u8, "step retention reference states")?,
        unstated: BTreeMap::new(),
    };
    let mut note = |id: u64, typed_source: bool| match records.position(id) {
        Some(position) => {
            let state = &mut references.states[position];
            if *state & REFERENCE_DECIDED == 0 {
                *state |= REFERENCE_DECIDED;
                if include(id) {
                    *state |= REFERENCE_INCLUDED;
                }
                if records.at(position).partial("CARTESIAN_POINT").is_some() {
                    *state |= REFERENCE_COORDINATE;
                }
            }
            if *state & REFERENCE_INCLUDED != 0
                && typed_source
                && *state & REFERENCE_COORDINATE != 0
            {
                *state |= REFERENCE_TRANSFERRED;
            }
        }
        None => {
            if include(id) {
                references.unstated.entry(id).or_insert(false);
            }
        }
    };
    for (&id, record) in records {
        let typed_source = typed_records.contains(id);
        for parameter in record
            .partials
            .iter()
            .flat_map(|partial| partial.parameters.iter())
        {
            reference::each_entity(parameter, ctx, "step_reference_walk", |id| {
                note(id, typed_source);
            })?;
        }
    }
    Ok(references)
}

#[derive(Default)]
struct OpaqueKind {
    count: usize,
    first: usize,
}

impl OpaqueKind {
    fn add(&mut self, offset: usize) -> Result<(), CodecError> {
        self.first = if self.count == 0 {
            offset
        } else {
            self.first.min(offset)
        };
        self.count = self
            .count
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("opaque STEP record count overflows usize"))?;
        Ok(())
    }
}

fn count_unknown_kind(
    counts: &mut BTreeMap<String, OpaqueKind>,
    record: &parse::RawRecord,
) -> Result<(), CodecError> {
    let kind = record
        .partials
        .iter()
        .map(|partial| partial.name.as_str())
        .collect::<Vec<_>>()
        .join("+");
    counts.entry(kind).or_default().add(record.span.start)
}

fn opaque_record_id(id: u64, record: &RawRecord) -> Result<UnknownId, CodecError> {
    let mut kind = String::new();

    for (index, partial) in record.partials.iter().enumerate() {
        if index > 0 {
            kind.push('_');
        }
        for byte in partial.name.bytes() {
            kind.push(char::from(byte.to_ascii_lowercase()));
        }
    }
    let derived = crate::ids::IdentityKind::try_new(kind).ok();
    let kind = derived
        .as_ref()
        .map_or("record", crate::ids::IdentityKind::as_str);
    let text = format!("step:data:{kind}#{id}");
    let identity = Identity::new(text)
        .map_err(|_| CodecError::WrongFormat("invalid STEP opaque identity".into()))?;
    Ok(UnknownId::from(identity))
}

fn unread_carriers(ir: &mut CadIr) -> impl Iterator<Item = (&str, &mut UnknownId)> {
    let curves = ir.geometry.curves.iter_mut().filter_map(|curve| {
        let CurveGeometry::Solved(SolvedCurveGeometry::Unknown {
            record: Some(record),
        }) = &mut curve.geometry
        else {
            return None;
        };
        Some((curve.id.as_str(), record))
    });
    let surfaces = ir.geometry.surfaces.iter_mut().filter_map(|surface| {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
            record: Some(record),
        }) = &mut surface.geometry
        else {
            return None;
        };
        Some((surface.id.as_str(), record))
    });
    curves.chain(surfaces)
}

fn record_targets(
    ir: &CadIr,
    include_record: impl Fn(u64) -> bool,
) -> BTreeMap<u64, BTreeSet<String>> {
    let mut targets = BTreeMap::<u64, BTreeSet<String>>::new();
    for identity in
        cadmpeg_ir::index::ModelIndex::build(ir).identities(cadmpeg_ir::index::StandardIndex)
    {
        let Some(record_id) = source_record_id(identity) else {
            continue;
        };
        if !include_record(record_id) {
            continue;
        }
        let values = targets.entry(record_id).or_default();
        if !values.contains(identity) {
            values.insert(identity.to_owned());
        }
    }
    targets
}

fn source_record_id(identity: &str) -> Option<u64> {
    identity.rsplit_once('#')?.1.split('-').next()?.parse().ok()
}

fn byte_accounting(
    input: &[u8],
    exchange: &Exchange,
    typed_records: &Claims,
    header_spans: &[std::ops::Range<usize>],
    ctx: &DecodeContext<'_>,
) -> Result<ByteAccounting, CodecError> {
    let mut classes = ByteClasses::new(input.len(), ctx, "step byte classes")?;
    for span in header_spans
        .iter()
        .chain(exchange.retained_statement_spans())
    {
        claim_range(
            &mut classes,
            span,
            ByteClass::Opaque,
            format_args!("retained source record at byte {}", span.start),
        )?;
    }
    for (&id, record) in exchange.records() {
        let class = if typed_records.contains(id) {
            ByteClass::Typed
        } else {
            ByteClass::Opaque
        };
        claim_range(
            &mut classes,
            &record.span,
            class,
            format_args!("record #{id}"),
        )?;
    }
    for signature in exchange.signatures() {
        claim_range(
            &mut classes,
            signature,
            ByteClass::Structural,
            format_args!("file signature at byte {}", signature.start),
        )?;
    }
    let mut lexer = crate::parse::exchange_lexer(input, ctx);
    lexer.set_literal_admission(cadmpeg_ir::part21::lex::LiteralAdmission::Metadata);
    let draft = lexer.is_draft();
    let mut omitted = exchange
        .retained_statement_spans()
        .cloned()
        .collect::<Vec<_>>();
    omitted.sort_unstable_by_key(|left| left.start);
    let mut record_spans = exchange
        .records()
        .values()
        .map(|record| record.span.clone())
        .collect::<Vec<_>>();
    record_spans.sort_unstable_by_key(|span| span.start);
    let mut next_record: usize = 0;
    let mut cursor: usize = 0;
    loop {
        let token = match lexer.next_token() {
            Ok(Some(token)) => token,
            Ok(None) => break,
            Err(error) => {
                let offset = error.offset();
                if let Some(resource) = error.into_resource_error() {
                    return Err(resource);
                }
                let end = omitted.partition_point(|span| span.start <= offset);
                if let Some(span) = end
                    .checked_sub(1)
                    .and_then(|index| omitted.get(index))
                    .filter(|span| offset < span.end)
                {
                    claim_trivia(input, cursor..span.end, &mut classes, draft)?;
                    lexer.seek(span.end);
                    cursor = span.end;
                    continue;
                }
                break;
            }
        };
        while record_spans
            .get(next_record)
            .is_some_and(|span| span.start < token.span.start)
        {
            next_record = next_record
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("STEP record index overflow"))?;
        }
        if let Some(span) = record_spans
            .get(next_record)
            .filter(|span| span.start == token.span.start)
        {
            claim_trivia(input, cursor..span.start, &mut classes, draft)?;
            lexer.seek(span.end);
            cursor = span.end;
            next_record = next_record
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("STEP record index overflow"))?;
            continue;
        }
        claim_range(
            &mut classes,
            &token.span,
            ByteClass::Structural,
            format_args!("token at byte {}", token.span.start),
        )?;
        claim_trivia(input, cursor..token.span.start, &mut classes, draft)?;
        cursor = token.span.end;
    }
    claim_trivia(input, cursor..input.len(), &mut classes, draft)?;

    classes
        .counts()
        .ok_or_else(|| CodecError::malformed("STEP byte class counts exceed the address space"))
}

fn claim_range(
    classes: &mut ByteClasses,
    range: &std::ops::Range<usize>,
    class: ByteClass,
    owner: std::fmt::Arguments<'_>,
) -> Result<(), CodecError> {
    let available = classes.len();
    classes.claim(range, class).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "STEP {owner} claims bytes {}..{}, but the input holds {available} bytes",
            range.start, range.end
        ))
    })
}

fn claim_trivia(
    input: &[u8],
    range: std::ops::Range<usize>,
    classes: &mut ByteClasses,
    draft: bool,
) -> Result<(), CodecError> {
    let end = range.end;
    if end > input.len() || range.start > end {
        return Err(CodecError::malformed(format_args!(
            "STEP trivia claims bytes {}..{end}, but the input holds {} bytes",
            range.start,
            input.len()
        )));
    }
    let mut at = range.start;
    while at < end {
        let Some(&byte) = input.get(at) else {
            return Ok(());
        };
        if classes.get(at) != Some(ByteClass::Unclassified) {
            at = at
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("STEP trivia offset overflow"))?;
        } else if byte.is_ascii_control() || byte == b' ' {
            let next_at = at
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("STEP trivia offset overflow"))?;
            claim_range(
                classes,
                &(at..next_at),
                ByteClass::Structural,
                format_args!("trivia byte at {at}"),
            )?;
            at = next_at;
        } else if let Some(after_print_control) = (byte == b'\\')
            .then(|| cadmpeg_ir::part21::lex::print_control_end(input, at))
            .flatten()
        {
            if after_print_control > end {
                return Err(CodecError::malformed(format_args!(
                    "STEP print control directive at byte {at} ends at {after_print_control}, but its trivia run ends at {end}"
                )));
            }
            claim_range(
                classes,
                &(at..after_print_control),
                ByteClass::Structural,
                format_args!("print control directive at byte {at}"),
            )?;
            at = after_print_control;
        } else if let Some(comment) = cadmpeg_ir::part21::lex::comment_end(input, at, end, draft) {
            let Ok(comment_end) = comment else {
                return Ok(());
            };
            claim_range(
                classes,
                &(at..comment_end),
                ByteClass::Structural,
                format_args!("comment at byte {at}"),
            )?;
            at = comment_end;
        } else {
            return Ok(());
        }
    }
    Ok(())
}

fn decode_text(
    exchange: &Exchange,
    value: &Value,
    losses: &mut Vec<LossNote>,
    record_id: u64,
    field: &str,
    code: StepLossCode,
) -> Option<String> {
    match string_text(exchange, value, record_id, field) {
        Ok(text) => text,
        Err(message) => {
            let subject = string_subject(exchange, value, record_id, field);
            losses.push(code.note(message).about(subject));
            None
        }
    }
}

/// The one string that `value` is in the record `record_id`, read as `field`.
/// Two parameters of a record can hold equal text.
fn string_subject(exchange: &Exchange, value: &Value, record_id: u64, field: &str) -> String {
    let parameter = exchange.records().get(record_id).and_then(|record| {
        record
            .partials
            .iter()
            .flat_map(|partial| partial.parameters.iter())
            .position(|parameter| std::ptr::eq(parameter, value))
    });
    match parameter {
        Some(parameter) => format!("parameter {parameter} of #{record_id} as {field}"),
        None => format!("#{record_id} as {field}"),
    }
}

fn decode_metadata_text(
    exchange: &Exchange,
    value: &Value,
    losses: &mut Vec<LossNote>,
    record_id: u64,
    field: &str,
) -> Option<String> {
    decode_text(
        exchange,
        value,
        losses,
        record_id,
        field,
        StepLossCode::MetadataStringInvalid,
    )
}

fn item_name_value<'a>(record: &'a RawRecord, extra_types: &[&str]) -> Option<&'a Value> {
    if record.partials.len() == 1 {
        return record.parameter(0);
    }
    std::iter::once("REPRESENTATION_ITEM")
        .chain(extra_types.iter().copied())
        .find_map(|name| record.partial(name)?.parameters.first())
}

fn decode_metadata_name(
    exchange: &Exchange,
    record: &RawRecord,
    id: u64,
    extra_types: &[&str],
    field: &str,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    let value = item_name_value(record, extra_types)?;
    decode_metadata_text(exchange, value, losses, id, field).filter(|name| !name.is_empty())
}

fn string_text(
    exchange: &Exchange,
    value: &Value,
    record_id: u64,
    field: &str,
) -> Result<Option<String>, String> {
    let Value::String(bytes) = value else {
        return Ok(None);
    };
    exchange
        .decode_string(bytes)
        .map(Some)
        .map_err(|error| format!("STEP record #{record_id} has an invalid {field} string: {error}"))
}

/// Record accessors shared by the reader submodules.
trait RecordExt {
    fn simple_name(&self) -> Option<&str>;
    fn parameters(&self) -> &[Value];
    fn parameter(&self, index: usize) -> Option<&Value>;
    fn partial(&self, name: &str) -> Option<&PartialRecord>;
    fn any_partial(&self, matches: impl FnMut(&str) -> bool) -> bool;
    fn has_any_partial(&self, names: &[&str]) -> bool;
}

impl RecordExt for RawRecord {
    fn simple_name(&self) -> Option<&str> {
        (self.partials.len() == 1).then(|| self.partials[0].name.as_str())
    }
    fn parameters(&self) -> &[Value] {
        self.partials.first().parameters.as_slice()
    }
    fn parameter(&self, index: usize) -> Option<&Value> {
        self.partials.first().parameters.get(index)
    }
    fn partial(&self, name: &str) -> Option<&PartialRecord> {
        self.partials.iter().find(|partial| partial.name == name)
    }
    fn any_partial(&self, mut matches: impl FnMut(&str) -> bool) -> bool {
        self.partials.iter().any(|partial| matches(&partial.name))
    }
    fn has_any_partial(&self, names: &[&str]) -> bool {
        self.any_partial(|name| names.contains(&name))
    }
}

/// Value accessors shared by the reader submodules.
trait ValueExt {
    fn number(&self) -> Option<f64>;
    fn typed_number(&self) -> Option<f64>;
    fn reference(&self) -> Option<u64>;
    fn list(&self) -> Option<&[Value]>;
    fn enumeration(&self) -> Option<&str>;
    fn integer(&self) -> Option<i64>;
    fn logical(&self) -> Option<bool>;
}

impl ValueExt for Value {
    fn typed_number(&self) -> Option<f64> {
        match self {
            Value::Typed(_, value) => value.typed_number(),
            _ => self.number(),
        }
    }
    fn number(&self) -> Option<f64> {
        match self {
            Value::Real(value) => Some(value.get()),
            Value::Integer(value) => cadmpeg_core::convert::f64_from_i64(*value),
            _ => None,
        }
    }
    fn reference(&self) -> Option<u64> {
        if let Value::Reference(id) = self {
            Some(*id)
        } else {
            None
        }
    }
    fn list(&self) -> Option<&[Value]> {
        if let Value::List(values) = self {
            Some(values)
        } else {
            None
        }
    }
    fn enumeration(&self) -> Option<&str> {
        if let Value::Enumeration(value) = self {
            Some(value)
        } else {
            None
        }
    }
    fn integer(&self) -> Option<i64> {
        if let Value::Integer(value) = self {
            Some(*value)
        } else {
            None
        }
    }
    fn logical(&self) -> Option<bool> {
        match self {
            Value::Enumeration(value) if value == "T" => Some(true),
            Value::Enumeration(value) if value == "F" => Some(false),
            _ => None,
        }
    }
}

fn named_parameter<'a>(record: &'a RawRecord, name: &str, index: usize) -> Option<&'a Value> {
    record.partial(name)?.parameters.get(index)
}

pub(super) const SURFACE_CURVE_NAMES: [&str; 4] = [
    "SURFACE_CURVE",
    "SEAM_CURVE",
    "INTERSECTION_CURVE",
    "BOUNDED_SURFACE_CURVE",
];

fn entity_type<'a>(record: &RawRecord, names: &[&'a str]) -> Option<&'a str> {
    names
        .iter()
        .copied()
        .find(|name| record.partial(name).is_some())
}

fn first_partial<'a>(record: &'a RawRecord, names: &[&str]) -> Option<&'a PartialRecord> {
    names.iter().find_map(|name| record.partial(name))
}

fn inherited_attribute<'a, T>(
    record: &'a RawRecord,
    simple_index: usize,
    names: &[&str],
    read: impl Fn(&'a Value) -> Option<T>,
) -> Option<T> {
    if record.partials.len() == 1 {
        return record.parameter(simple_index).and_then(read);
    }
    first_partial(record, names)?
        .parameters
        .iter()
        .find_map(read)
}

fn listed_pcurves(record: &RawRecord) -> impl Iterator<Item = u64> + '_ {
    let value = if record.partials.len() == 1 {
        record.parameter(2)
    } else {
        first_partial(record, &SURFACE_CURVE_NAMES).and_then(|partial| partial.parameters.get(1))
    };
    value
        .and_then(ValueExt::list)
        .filter(|values| values.iter().all(|value| value.reference().is_some()))
        .into_iter()
        .flatten()
        .filter_map(ValueExt::reference)
}

fn last_reference<'a>(values: impl DoubleEndedIterator<Item = &'a Value>) -> Option<u64> {
    values.filter_map(ValueExt::reference).next_back()
}

fn record_values(record: &RawRecord) -> impl DoubleEndedIterator<Item = &Value> {
    record
        .partials
        .iter()
        .flat_map(|partial| partial.parameters.iter())
}

fn source_numeric_id(identity: &str, kind: &str) -> Option<u64> {
    let suffix = identity
        .strip_prefix("step:data:")?
        .strip_prefix(kind)?
        .strip_prefix('#')?;
    let suffix = suffix.strip_prefix("poly-point-").unwrap_or(suffix);
    suffix.split('-').next()?.parse().ok()
}

fn inspect_opaque_offsets(
    exchange: &Exchange,
    typed_records: &Claims,
) -> std::collections::BTreeSet<usize> {
    let mut offsets = BTreeSet::new();
    for (id, record) in exchange.records() {
        if typed_records.contains(*id) || offsets.contains(&record.span.start) {
            continue;
        }
        offsets.insert(record.span.start);
    }
    offsets
}

#[cfg(test)]
pub(crate) mod tests;
