// SPDX-License-Identifier: Apache-2.0
//! Semantic SLDPRT writer for analytic B-reps.

use cadmpeg_core::serde_erase::json;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::io::Write;

use std::sync::OnceLock;

mod accounting;
mod body_drop;
mod default_properties;
mod envelope;
pub(crate) mod keywords_text;
mod materials;
mod metadata_owners;
pub(crate) mod native;
pub(crate) mod patch;
mod reduce;
mod stale;
pub(crate) mod target;

pub(crate) use accounting::{Held, Unwritten, UnwrittenAttributes};

use crate::decode::retired_states;
use crate::design_read::configurations::Configuration;
use crate::design_read::parameters::Parameter;
use crate::design_read::DesignRead;
use crate::native::SldprtNative;
use cadmpeg_core::convert::f32_from_f64;
use cadmpeg_core::decode::tree::XmlDocument;
use cadmpeg_core::decode::{index_from_u32, DecodeArena, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::AnnotationTarget;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::codec::write::capacity::{TextCapacity, TextUnit};
use cadmpeg_ir::codec::write::{edit_dropped_note, ArenaDisposition, ArenaDispositions};
use cadmpeg_ir::design::evaluation::StateDelta;
use cadmpeg_ir::design::ids::ConfigurationId;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::schema::EntityKind;
use cadmpeg_ir::source_fidelity::CodecDigests;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::{BodyKind, Color};
use cadmpeg_ir::Annotations;
use cadmpeg_parasolid::precision;

use crate::SourceRecord;

use cadmpeg_parasolid::xt::encode::{
    writable_model, write_transmit_header, write_transmit_stream, EmitterProfile,
    SchemaDiscriminant,
};

use crate::container::MARKER;

/// BODY `resolution_size` the SLDPRT emitter states, in native metres.
const TYPED_BODY_RESOLUTION_SIZE: f64 = 1000.0;
/// BODY `resolution_linear` the SLDPRT emitter states, in native metres.
const TYPED_BODY_LINEAR_RESOLUTION: f64 = 1.0e-8;

/// The maximum node type of base schema 11000, which the embedded header of
/// a written bodiless deltas stream states.
const BASE_11000_MAXIMUM_NODE_TYPE: u16 = 183;

/// Product name the shared XT emitter states in its refusals.
pub(crate) const XT_PRODUCT_LABEL: &str = "SLDPRT";

/// Identity prefix of the derived sphere-seam curves a write omits.
pub(crate) const DERIVED_SEAM_CURVE_PREFIX: &str = "sldprt:brep:curve#sphere-seam-face:";

/// The values the shared XT emitter states for one SLDPRT stream.
pub(crate) fn emitter_profile(
    schema: SchemaDiscriminant,
    length_scale: f64,
) -> EmitterProfile<'static> {
    EmitterProfile {
        schema,
        length_scale,
        body_resolution_size: TYPED_BODY_RESOLUTION_SIZE,
        body_linear_resolution: TYPED_BODY_LINEAR_RESOLUTION,
        first_use_marker: Some(0xff),
        terminator: None,
        refused_body_kinds: &[BodyKind::Wire, BodyKind::General],
        color_attribute_family: "SDL/TYSA_COLOUR",
        color_attribute_code: 8001,
        product_label: XT_PRODUCT_LABEL,
        derived_seam_curve_prefix: Some(DERIVED_SEAM_CURVE_PREFIX),
        line_edge_trims: false,
    }
}

/// The partition transmit stream of `ir`: its procedural carriers stated as
/// their solved caches, written as one neutral-binary node sequence.
fn partition_stream(ir: &CadIr, profile: &EmitterProfile<'_>) -> Result<Vec<u8>, CodecError> {
    if let Some(face) = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.loops.boundary().is_none())
    {
        return Err(CodecError::NotImplemented(format!(
            "SLDPRT writes no partial face: {}",
            face.id
        )));
    }
    write_transmit_stream(&writable_model(ir)?.ir, profile)
}

/// The schema a scope declares: a sheet body selects `SCH_SW_32001_11000`.
fn schema_discriminant(ir: &CadIr) -> SchemaDiscriminant {
    if ir
        .geometry
        .bodies
        .iter()
        .any(|body| body.kind == BodyKind::Sheet)
    {
        SchemaDiscriminant::SchSw32001
    } else {
        SchemaDiscriminant::SchSw33103
    }
}

pub(crate) const SWOBJECTS_LOCAL_DIGEST_ATTRIBUTE: &str = "sldprt_swobjects_local_sha256";
pub(crate) const SWOBJECTS_MATERIAL_LOCAL_DIGEST_ATTRIBUTE: &str =
    "sldprt_swobjects_material_local_sha256";
pub(crate) const SWOBJECTS_METADATA_IDENTITY_LOCAL_DIGEST_ATTRIBUTE: &str =
    "sldprt_swobjects_metadata_identity_local_sha256";
pub(crate) const PMI_LOCAL_DIGEST_ATTRIBUTE: &str = "sldprt_pmi_local_sha256";
pub(crate) const LINEAR_TOLERANCE_LOCAL_DIGEST_ATTRIBUTE: &str =
    "sldprt_linear_tolerance_local_sha256";

/// Opaque solved carriers require a retained native partition.
pub(crate) fn requires_native_partition(ir: &CadIr) -> bool {
    ir.geometry.curves.iter().any(|curve| {
        matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        )
    }) || ir.geometry.surfaces.iter().any(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        )
    })
}

/// What one semantic write produced.
pub(crate) struct SemanticOutput {
    /// The dialect classified from the final section payloads through the same
    /// `swSolidWorks` envelope parser that decode uses, so a re-decode of the
    /// bytes classifies exactly the dialect stored in the serialized export
    /// report's `identity.target` field.
    pub(crate) dialect: cadmpeg_core::dialect::DialectId,
    /// Which model arenas the written document carries.
    pub(crate) coverage: ArenaDispositions,
    /// The metadata attributes the write did not write, each with why.
    pub(crate) unwritten: UnwrittenAttributes,
    /// The design the written part reads back as, where a design edit is
    /// written.
    pub(crate) expected: Option<patch::Expected>,
    /// The write's other losses.
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

/// The retained source image decoded again: what a write compares the
/// document with.
pub(crate) struct RetainedSource {
    pub(crate) decoded: cadmpeg_ir::codec::Decoded,
    /// What the decode read of the design.
    pub(crate) read: DesignRead,
    pub(crate) native: Option<SldprtNative>,
    comparison: OnceLock<Result<cadmpeg_ir::codec::DecodeResult, SourceReadError>>,
}

impl RetainedSource {
    pub(crate) fn comparison(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<&cadmpeg_ir::codec::DecodeResult, CodecError> {
        self.comparison
            .get_or_init(|| {
                let arena = DecodeArena::new();
                ctx.with_arena(&arena, |ctx| {
                    cadmpeg_ir::codec::DecodeResult::from_decoded_without_digests(
                        ctx,
                        self.decoded.clone(),
                        <crate::SldprtCodec as cadmpeg_ir::codec::CodecBackend>::FORMAT,
                        &cadmpeg_ir::report::strictness::Strictness::default(),
                    )
                })
                .map_err(|failure| match failure {
                    cadmpeg_ir::codec::DecodeFailure::Codec(error) => error.into(),
                    other => SourceReadError::Malformed(other.to_string()),
                })
            })
            .as_ref()
            .map_err(|error| error.clone().into())
    }
}

pub(crate) struct SourceInput<'a> {
    bytes: &'a [u8],
    image: OnceCell<Result<RetainedImage<'a>, SourceReadError>>,
}

#[derive(Clone)]
pub(crate) enum SourceReadError {
    Resource(cadmpeg_core::decode::ResourceLimit),
    Malformed(String),
}

impl From<CodecError> for SourceReadError {
    fn from(error: CodecError) -> Self {
        match error {
            CodecError::ResourceLimit(limit) => Self::Resource(limit),
            CodecError::Malformed(message) => Self::Malformed(message),
            other => Self::Malformed(other.to_string()),
        }
    }
}

impl From<SourceReadError> for CodecError {
    fn from(error: SourceReadError) -> Self {
        match error {
            SourceReadError::Resource(limit) => Self::ResourceLimit(limit),
            SourceReadError::Malformed(message) => Self::Malformed(message),
        }
    }
}

impl<'a> SourceInput<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            image: OnceCell::new(),
        }
    }

    pub(crate) fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub(crate) fn image(&self, ctx: &DecodeContext<'_>) -> Result<&RetainedImage<'a>, CodecError> {
        self.image
            .get_or_init(|| {
                let root = ctx.open_input(self.bytes, "SLDPRT retained source image")?;
                let arena = DecodeArena::new();
                let scan = ctx.with_arena(&arena, |ctx| crate::container::scan(ctx, root))?;
                Ok(RetainedImage {
                    scan,
                    partitions: std::cell::RefCell::default(),
                    baseline: OnceCell::new(),
                    properties: crate::metadata::PropertyReads::default(),
                })
            })
            .as_ref()
            .map_err(|error| error.clone().into())
    }

    pub(crate) fn baseline(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
    ) -> Result<&RetainedSource, CodecError> {
        self.image(ctx)?.baseline(ctx, token)
    }
}

pub(crate) struct RetainedImage<'a> {
    pub(crate) scan: crate::container::ContainerScan<'a>,
    partitions: std::cell::RefCell<HashMap<PartitionStreams, PartitionRead>>,
    baseline: OnceCell<Result<RetainedSource, SourceReadError>>,
    pub(crate) properties: crate::metadata::PropertyReads,
}

type PartitionStreams = Vec<(cadmpeg_ir::ids::UnknownId, usize)>;
type PartitionRead = Result<std::rc::Rc<crate::brep::site::Brep>, SourceReadError>;

impl RetainedImage<'_> {
    pub(crate) fn has_member(&self, id: &str, stream: &str, payload: &[u8]) -> bool {
        let offset = id
            .strip_prefix("sldprt:file:block#")
            .and_then(|offset| offset.parse().ok());
        self.scan.blocks.iter().any(|member| {
            Some(member.offset) == offset
                && member.section.source_stream().as_str() == stream
                && member.payload == payload
        })
    }

    pub(crate) fn partition(
        &self,
        ctx: &DecodeContext<'_>,
        streams: &[crate::container::ActiveParasolidSite<'_>],
    ) -> Result<std::rc::Rc<crate::brep::site::Brep>, CodecError> {
        let first = streams.first().ok_or_else(|| {
            CodecError::malformed("SLDPRT active partition carries no admissible body stream")
        })?;
        let key = streams
            .iter()
            .map(|stream| (stream.section.native_id(), stream.offset))
            .collect::<Vec<_>>();
        self.partitions
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let bodies = streams
                    .iter()
                    .map(crate::container::ActiveParasolidSite::body_stream)
                    .collect::<Vec<_>>();
                let arena = DecodeArena::new();
                ctx.with_arena(&arena, |ctx| {
                    crate::brep::xt_host::decode_bodies(ctx, &bodies, first.source_stream())
                })
                .map(std::rc::Rc::new)
                .map_err(Into::into)
            })
            .clone()
            .map_err(Into::into)
    }

    pub(crate) fn baseline(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
    ) -> Result<&RetainedSource, CodecError> {
        self.baseline
            .get_or_init(|| {
                let arena = DecodeArena::new();
                let (mut decoded, read) = ctx.with_arena(&arena, |ctx| {
                    crate::decode::decode_retained(ctx, token, self)
                })?;
                sort_arenas(&mut decoded.ir);
                let native = decoded
                    .ir
                    .native
                    .own(token)
                    .map(|namespace| {
                        SldprtNative::load_in(ctx, namespace, decoded.ir.tolerances.linear)
                    })
                    .transpose()
                    .map_err(CodecError::from)?;
                Ok(RetainedSource {
                    decoded,
                    read,
                    native,
                    comparison: OnceLock::new(),
                })
            })
            .as_ref()
            .map_err(|error| error.clone().into())
    }
}

/// Writes a patched document onto its retained source records, or
/// synthesizes it where there are none. `digests` are the codec digests the
/// decode recorded, and `source_image` is the retained source image.
pub(crate) fn write_semantic_with_records(
    patch: patch::Patch,
    (annotations, digests): (&Annotations, &CodecDigests),
    retained_records: &[SourceRecord<'_>],
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    source_image: Option<&RetainedImage<'_>>,
    writer: &mut dyn Write,
) -> Result<SemanticOutput, CodecError> {
    let synthesized = retained_records.is_empty();
    let source = source_image
        .map(|image| image.baseline(ctx, token))
        .transpose()?;
    let patch::Patch {
        ir: patched,
        read,
        mut native,
        mut renames,
        values: edited_parameters,
        active_configuration: patch_active_configuration,
        shaped,
        expected,
        losses: edit_losses,
    } = patch;
    let ir = &patched;
    let mut normalized = ir.clone();
    let mut configurations = read.configurations.clone();
    sort_arenas(&mut normalized);
    let histories = native
        .as_ref()
        .or_else(|| source.and_then(|source| source.native.as_ref()))
        .map_or(&[][..], |native| &native.feature_histories);
    let mut content_losses = reduce::unwritable_content(
        &mut normalized,
        reduce::HeldPmi {
            retained: !retained_records.is_empty(),
            digests,
            histories,
        },
    )?;
    content_losses.extend(reduce::active_configuration(&mut configurations));
    content_losses.extend(reduce::unwritable_carriers(&mut normalized, false)?);
    if crate::writer_transform::places_bodies(&normalized) {
        // A body whose placement cannot be baked into its geometry is left
        // out with the records it owns.
        let baked = body_drop::encode_without_unwritable_bodies(&normalized, None, |ir| {
            let mut baked = ir.clone();
            crate::writer_transform::bake(&mut baked)?;
            Ok(baked)
        })?;
        content_losses.extend(baked.losses);
        normalized = baked.partitions;
    }
    sort_arenas(&mut normalized);
    let assigned = assign_configuration_indices(&mut configurations)?;
    if !assigned.is_empty() {
        content_losses.push(
            crate::loss::SldprtLossCode::WriterConfigurationIdentityAssigned.note(format!(
                "{} configuration name(s) or partition index(es) SLDPRT cannot store as stated are \
             written as the writer assigned them: {}",
                assigned.len(),
                assigned.join("; ")
            )),
        );
    }
    let source_scan = source_image.map(|image| &image.scan);
    if source_scan.is_some_and(|scan| !scan.given_up.is_empty()) {
        return Err(CodecError::NotImplemented(
            "SLDPRT semantic writes require every part of the retained source to parse".into(),
        ));
    }
    let member_records = source_scan
        .map(|scan| member_records(scan, retained_records, annotations))
        .transpose()?
        .flatten();
    let (retained_records, annotations): (&[SourceRecord<'_>], &Annotations) = match &member_records
    {
        Some((records, annotations)) => (records.as_slice(), annotations),
        None => (retained_records, annotations),
    };
    let mut unwritten = UnwrittenAttributes::default();
    let mut losses = edit_losses;
    losses.extend(content_losses);
    // `export:value.unwritable` entries: texts cut to their field's width.
    let mut cut = Vec::new();
    fit_feature_input_renames(&mut renames, &mut cut);
    let saved_properties = default_properties::PropertyReads::default();
    let stored = saved_properties.read(retained_records, annotations, source_image, ctx)?;
    for (id, held) in default_properties::unwritten(&normalized, &stored) {
        unwritten.record(&id, Unwritten::SavedProperty, held);
    }
    let retained_partition = retained_partition(
        &normalized,
        &configurations,
        digests,
        source_scan,
        native.as_ref(),
        ctx,
    )?;
    let linear_resolution = precision::written_linear_resolution(normalized.tolerances.linear);
    // The IR stores canonical millimetres; Parasolid stores metres.
    let length_scale = 0.001;
    let patched_partition = if retained_partition.is_none()
        && crate::codec_digests::baseline(digests, LINEAR_TOLERANCE_LOCAL_DIGEST_ATTRIBUTE)
            == Some(linear_tolerance_local_sha256(&normalized)?.as_str())
    {
        crate::writer_patch::patch_partition(
            &normalized,
            annotations,
            source_image,
            length_scale,
            ctx,
        )?
    } else {
        None
    };
    let retain_native_brep = retained_partition.is_some() || patched_partition.is_some();
    if !retain_native_brep {
        losses.extend(reduce::unwritable_carriers(&mut normalized, true)?);
    }
    let mut stale = stale::StaleStates::of(&normalized, &configurations, &shaped);
    if let Some(native) = native.as_mut() {
        losses.extend(keywords_text::readable_keywords(&read, native));
    }
    let validation = cadmpeg_ir::validate::validate_neutral(&normalized)?;
    let ir = &normalized;
    losses.extend(reduce::invalid_records(ir, &validation));
    if !retain_native_brep {
        losses.extend(reduce::edge_ranges_omitted(ir, annotations, ctx)?);
        losses.extend(reduce::producer_attributes_omitted(ir, &configurations));
    }
    losses.extend(reduce::empty_output(ir, &configurations));
    let brep_empty = ir.geometry.faces.is_empty();
    let coverage = if synthesized {
        synthesis_coverage()
    } else {
        semantic_coverage(retained_partition.is_some())
    };
    let regenerated = retained_partition.is_none() && patched_partition.is_none();
    let written_resolution = linear_resolution.unwrap_or(precision::DEFAULT_LINEAR_RESOLUTION);
    let mut bodiless_partitions = Vec::new();
    let mut encodable = None;
    let partition_sections = if let Some(retained) = retained_partition {
        vec![retained]
    } else if let Some(patched) = patched_partition {
        vec![patched]
    } else if brep_empty {
        losses.extend(reduce::faceless_bodies(ir));
        if source_scan
            .is_some_and(|scan| crate::container::select_active_parasolid_site(scan).is_none())
        {
            // The source holds no partition either.
            Vec::new()
        } else {
            let generated =
                faceless_partitions(ir, &configurations, (length_scale, written_resolution))?;
            bodiless_partitions.extend(generated.bodiless);
            losses.extend(generated.losses);
            generated.sections
        }
    } else {
        losses.extend(cadmpeg_ir::codec::write::partial_topology_omitted(
            "SLDPRT",
            &ir.geometry,
            "the body is not written",
        ));
        let encoded = body_drop::encode_without_unwritable_bodies(ir, None, |ir| {
            generated_partitions(ir, &configurations, (length_scale, written_resolution))
        })?;
        losses.extend(encoded.losses);
        if let Some(reduced) = &encoded.reduced {
            losses.extend(reduce::empty_output(reduced, &configurations));
        }
        let written = encoded.reduced.as_ref().unwrap_or(ir);
        losses.extend(reduce::cache_tolerances_omitted(written));
        losses.extend(reduce::unchained_face_loops(written));
        encodable = encoded.reduced;
        let generated = encoded.partitions;
        bodiless_partitions.extend(generated.bodiless);
        losses.extend(generated.losses);
        generated.sections
    };
    let ir = encodable.as_ref().unwrap_or(ir);
    if regenerated && partition_sections.len() > bodiless_partitions.len() {
        losses.extend(linear_tolerance_unstated(
            ir.tolerances.linear,
            linear_resolution,
        ));
    }
    losses.extend(cadmpeg_ir::codec::write::record_residual_unavailable(
        "SLDPRT",
        "writes each of these partitions, which hold no body, as a partition and a deltas \
         stream of the schema header alone; sldprt.md states no form for a partition with no body",
        bodiless_partitions,
    ));
    let mut generated_partition_sections = partition_sections
        .iter()
        .map(|(section, _)| section.clone())
        .collect::<HashSet<_>>();
    let mut sections = partition_sections;
    let materials = materials::materials_payload(ir)?;
    let owners = metadata_owners::metadata_owners(
        ir,
        retained_records,
        annotations,
        source_scan,
        &generated_partition_sections,
    );
    let mut retained_swobjects = owners.patchable.clone();
    let mut members = MetadataMembers {
        originals: owners.patchable.iter().cloned().collect(),
        written: BTreeMap::new(),
    };
    let replay_swobjects = if owners.replay() {
        let baseline = crate::codec_digests::baseline(digests, SWOBJECTS_LOCAL_DIGEST_ATTRIBUTE);
        let current = swobjects_local_sha256(ctx, ir)?;
        if baseline != Some(current.as_str()) {
            let material_baseline =
                crate::codec_digests::baseline(digests, SWOBJECTS_MATERIAL_LOCAL_DIGEST_ATTRIBUTE);
            let material = swobjects_material_local_sha256(ctx, ir)?;
            if material_baseline != Some(material.as_str()) {
                losses.extend(materials::retained_materials_kept(
                    ir,
                    source.map(|source| &source.decoded.ir),
                ));
            }
            members.written = patch_retained_swobjects_metadata(
                ir,
                annotations,
                &owners,
                &mut retained_swobjects,
                length_scale,
                &mut unwritten,
            );
        }
        if !materials.omitted.is_empty() {
            losses.extend(materials::retained_materials_omitted(
                ir,
                source.map(|source| &source.decoded.ir),
            ));
        }
        for attribute in metadata_attributes(ir) {
            if attribute.name != "source_linear_unit_code"
                && annotations
                    .provenance
                    .get(attribute.id.as_str())
                    .is_some_and(|provenance| owners.unavailable.contains(provenance.stream()))
            {
                unwritten.record(
                    attribute.id.as_str(),
                    Unwritten::OwnerUnavailable,
                    Held::Nothing,
                );
            }
        }
        true
    } else {
        false
    };
    let (objects, units) =
        metadata_payloads(ir, length_scale, replay_swobjects, &mut unwritten, &mut cut);
    if replay_swobjects {
        generated_partition_sections
            .extend(retained_swobjects.iter().map(|(name, _)| name.clone()));
        for (name, payload) in retained_swobjects {
            members.push(&mut sections, &mut unwritten, name, payload);
        }
    } else {
        if !materials.bytes.is_empty() {
            sections.push(("SWObjects".into(), materials.bytes));
        }
        cut.extend(materials.cut);
        losses.extend(materials.omitted);
        if !objects.is_empty() {
            sections.push(("SWObjects/DocumentMetadata".into(), objects));
        }
    }
    if let Some(units) = units {
        losses.push(
            crate::loss::SldprtLossCode::WriterUnitsMemberGenerated.note(
                "the document's linear unit code is written as SW_UnitsLinear in a generated Units \
             member, a member no SolidWorks file is known to hold; SolidWorks files state it as \
             SW_UnitsLinear of the default saved-property carrier",
            ),
        );
        members.push(&mut sections, &mut unwritten, "Units".into(), units);
    }
    for mesh in &ir.model.tessellations {
        if matches!(
            mesh.of,
            cadmpeg_ir::tessellation::Meshed::Presentation { .. }
        ) {
            losses.push(
                crate::loss::SldprtLossCode::WriterPmiMeshOmitted
                    .note(format!("PMI mesh '{}' was not written", mesh.id)),
            );
        }
    }
    if ir.model.tessellations.iter().any(|mesh| {
        !matches!(
            mesh.of,
            cadmpeg_ir::tessellation::Meshed::Presentation { .. }
        )
    }) {
        if let Some(retained) =
            retained_display_sections(ir, source.map(|source| &source.decoded), source_scan)
        {
            for (section, payload) in retained {
                members.push(&mut sections, &mut unwritten, section, payload);
            }
        } else {
            let (payload, omitted) = match tessellation_payload(ir, length_scale) {
                Ok(written) => written,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    let ids = ir
                        .model
                        .tessellations
                        .iter()
                        .map(|tessellation| tessellation.id.as_str());
                    let stored = retained_records.iter().any(|record| {
                        annotations
                            .provenance
                            .get(record.id.as_str())
                            .is_some_and(|provenance| provenance.stream() == DISPLAY_LISTS)
                    });
                    if stored {
                        losses.push(edit_dropped_note(
                            EntityKind::Tessellation,
                            format!(
                                "SLDPRT member {DISPLAY_LISTS} keeps its stored tessellations: \
                                 the display-list table cannot hold the tessellations {} \
                                 ({error}).",
                                ids.collect::<Vec<_>>().join(", ")
                            ),
                        ));
                    } else {
                        losses.extend(cadmpeg_ir::codec::write::value_unwritable(
                            "SLDPRT",
                            &format!(
                                "writes no display-list table, which cannot hold these \
                                 tessellations ({error})"
                            ),
                            ids,
                        ));
                    }
                    (Vec::new(), Vec::new())
                }
            };
            if !omitted.is_empty() {
                losses.push(
                    crate::loss::SldprtLossCode::WriterTessellationMetadataOmitted.note(format!(
                        "{} tessellation(s) state auxiliary channels other than the three the \
                         SLDPRT display-list table carries after the strip, position and normal \
                         channels; they are written with the table's default channels: {}",
                        omitted.len(),
                        omitted.join(", ")
                    )),
                );
            }
            if !payload.is_empty() {
                members.push(&mut sections, &mut unwritten, DISPLAY_LISTS.into(), payload);
            }
        }
    }
    let retained_histories = if native
        .as_ref()
        .is_some_and(|native| !native.feature_histories.is_empty())
    {
        match (source, source_scan) {
            (Some(source), Some(scan)) => retained_history_sections(source, scan)?,
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let mut history_members = Vec::new();
    let mut stored_sections = HashMap::<String, usize>::new();
    for history in native.iter().flat_map(|native| &native.feature_histories) {
        let section = annotations
            .provenance
            .get(history.id.as_str())
            .map(|provenance| provenance.stream().to_owned())
            .ok_or_else(|| {
                CodecError::NotImplemented(
                    "the SLDPRT source holds no Keywords history to write the edited history in"
                        .into(),
                )
            })?;
        let source_blocks = retained_blocks(retained_records, annotations, &section);
        match crate::history::write::keywords::history_member(
            history,
            &section,
            &retained_histories,
            &source_blocks,
            &mut losses,
            ctx,
        )? {
            Some(payload) => history_members.push((section, history.id.as_str(), payload)),
            None => {
                let stored = source_blocks.iter().flatten().count();
                if stored != 0 {
                    stored_sections.insert(section, stored);
                }
            }
        }
    }
    for (section, history, payload) in history_members {
        if let Some(stored) = stored_sections.get(&section) {
            losses.push(
                crate::loss::SldprtLossCode::WriterHistoryRegenerationRefused.note(format!(
                    "Keywords member {section}: another history of the member is not \
                     regenerated, so the {stored} retained source block(s) of the member are \
                     written as stored in place of every member generated for it; history \
                     {history} is in the file only as those blocks hold it, so its edits are not \
                     written"
                )),
            );
            continue;
        }
        members.push(&mut sections, &mut unwritten, section, payload);
    }
    let source_lanes = source
        .and_then(|source| source.native.as_ref())
        .into_iter()
        .flat_map(|native| &native.feature_input_lanes)
        .map(|lane| (lane.id.as_str(), lane))
        .collect::<HashMap<_, _>>();
    let lanes = native
        .as_ref()
        .map_or(&[][..], |native| native.feature_input_lanes.as_slice());
    for lane in lanes {
        let section = lane_section(lane, annotations);
        let histories = native
            .as_ref()
            .map_or(&[][..], |native| native.feature_histories.as_slice());
        members.push(
            &mut sections,
            &mut unwritten,
            section,
            lane_payload(
                lane,
                source_lanes.get(lane.id.as_str()).copied(),
                histories,
                lanes,
                &renames,
                ctx,
                ir.tolerances.linear,
            )?,
        );
    }
    let mut emitted_sections = HashMap::<String, usize>::new();
    for (name, _) in &sections {
        *emitted_sections.entry(name.clone()).or_default() += 1;
    }
    let opaque = opaque_blocks(
        ir,
        retained_records,
        annotations,
        &generated_partition_sections,
        &emitted_sections,
        retain_native_brep,
        RetainedBlockPatches {
            active_configuration: patch_active_configuration,
            edited_parameters: &edited_parameters,
            configurations: &configurations,
            parameters: &read.parameters,
            native: native.as_ref(),
            stale: &stale.configurations,
            source: source_image,
            member_reads: &saved_properties,
            ctx,
            token,
        },
    )?;
    losses.extend(opaque.kept_edits);
    let mut marked = opaque.marked;
    let document_envelope = crate::container::first_solidworks_envelope(
        ctx,
        opaque.blocks.iter().map(|(_, payload)| payload.as_slice()),
    )?;
    let mut envelope_configuration = configurations
        .iter()
        .find(|value| value.active)
        .map(|active| {
            active.name.clone().ok_or_else(|| {
                CodecError::Malformed("active SLDPRT configuration has no resolved name".into())
            })
        })
        .transpose()?
        .filter(|_| document_envelope.is_none());
    if synthesized {
        let mut plan = native::plan::Plan::of(ir);
        match native_skeleton(ir, &plan, written_resolution) {
            Ok(skeleton) => {
                sections.extend(skeleton.streams);
                losses.extend(skeleton.losses);
                envelope_configuration = None;
            }
            Err(error) => {
                let reason = format!("the native skeleton is not written: {error}");
                plan = native::plan::Plan::none(ir, &reason);
                losses.push(crate::loss::SldprtLossCode::WriterNativeSkeletonOmitted.note(reason));
                envelope_configuration = Some(plan.configuration.clone());
            }
        }
        if plan.stale {
            stale.configurations.insert(plan.configuration.clone());
        }
        losses.extend(plan.losses(ir));
        marked.extend(stale::mark_sections(
            ctx,
            &mut sections,
            &stale.configurations,
        )?);
    }
    losses.extend(stale.losses(&marked));
    if let Some(name) = envelope_configuration {
        members.push(
            &mut sections,
            &mut unwritten,
            "Contents/SolidWorks".into(),
            generated_solidworks_xml(ir, &name),
        );
    }
    for (section, payload) in opaque.blocks {
        members.push(&mut sections, &mut unwritten, section, payload);
    }
    let written_declaration = document_envelope.and_then(|envelope| envelope.sw_version);
    let written_dialect =
        crate::dialect::SldprtDialect::from_declaration(written_declaration.as_deref()).id();

    let type_ids = section_type_ids(source_scan, &sections);
    let envelope = envelope::build(&sections, &type_ids, source_scan)?;
    writer.write_all(&envelope.bytes)?;
    losses.extend(envelope.losses());
    let written_streams = sections
        .iter()
        .map(|(name, _)| name.as_str())
        .chain(generated_partition_sections.iter().map(String::as_str))
        .collect::<HashSet<_>>();
    losses.extend(cadmpeg_ir::codec::write::native_records_omitted(
        "SLDPRT",
        "because a native envelope holds no compound-file stream",
        retained_records
            .iter()
            .filter(|record| {
                record
                    .id
                    .as_str()
                    .starts_with("sldprt:file:compound-stream#")
            })
            .filter(|record| {
                annotations
                    .provenance
                    .get(record.id.as_str())
                    .is_none_or(|provenance| !written_streams.contains(provenance.stream()))
            })
            .map(|record| record.id.as_str()),
    ));
    losses.extend(cadmpeg_ir::codec::write::value_unwritable(
        "SLDPRT",
        "cuts these texts at a character boundary to their field's width",
        cut,
    ));
    losses.extend(cadmpeg_ir::codec::write::native_records_omitted(
        "SLDPRT",
        "because the write generates fewer members of their stream than the source stores",
        opaque.replaced,
    ));
    losses.extend(cadmpeg_ir::codec::write::native_records_omitted(
        "SLDPRT",
        "because the source fidelity holds no bytes of them",
        opaque.unavailable,
    ));
    Ok(SemanticOutput {
        dialect: written_dialect,
        coverage,
        unwritten,
        expected,
        losses,
    })
}

/// The streams of the native object structure of a generated part and the
/// losses they state.
struct NativeSkeleton {
    streams: Vec<(String, Vec<u8>)>,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

fn native_skeleton(
    ir: &CadIr,
    plan: &native::plan::Plan<'_>,
    linear_resolution: f64,
) -> Result<NativeSkeleton, CodecError> {
    let name = ir
        .source
        .as_ref()
        .and_then(|source| source.attributes.get("sw_name"))
        .map(|name| native_part_name(name))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Part1".to_owned());
    let features = plan.features.as_slice();
    // The body a native extrusion makes is not also written as a stored body.
    let extruded = features
        .iter()
        .any(|feature| matches!(feature, native::Feature::Extrusion(_)));
    let stored = if extruded {
        &[]
    } else {
        ir.geometry.bodies.as_slice()
    };
    let numbering = native::Numbering::new(stored.len(), features)?;
    let bodies = stored
        .iter()
        .enumerate()
        .map(|(index, body)| {
            native::Body::numbered(&name, &numbering, index, body.kind == BodyKind::Sheet)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let streams = native::skeleton(&native::Facts {
        numbering,
        name: &name,
        active: &plan.configuration,
        features,
        bodies: &bodies,
        linear_resolution,
    })?;
    let origin_relations = features
        .iter()
        .filter_map(|feature| match feature {
            native::Feature::Sketch(sketch) if native::sketch::one_circle_about_origin(sketch) => {
                Some(sketch.name.clone())
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let losses = native_skeleton_losses(!features.is_empty(), &origin_relations, extruded);
    Ok(NativeSkeleton { streams, losses })
}

/// The part name a `sw_name` attribute states: its last path component
/// without the `.sldprt` extension.
fn native_part_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = base
        .len()
        .checked_sub(".sldprt".len())
        .filter(|&cut| base.is_char_boundary(cut) && base[cut..].eq_ignore_ascii_case(".sldprt"))
        .map_or(base, |cut| &base[..cut]);
    stem.to_owned()
}

/// The losses of a written native skeleton.
fn native_skeleton_losses(
    features: bool,
    origin_relations: &[String],
    extruded: bool,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use crate::loss::SldprtLossCode;
    let mut losses = Vec::new();
    let (runs, bytes) = native::detailing_zero_runs();
    losses.extend([
        SldprtLossCode::WriterNativeSkeletonUnlaidRuns.note(format!(
            "the native skeleton writes as zero bytes the byte runs whose fields sldprt.md does \
             not lay out, and native parts of swVersion 14000 hold values in most of them: {runs} \
             runs ({bytes} bytes) of the moRelMgr_c detailing settings (EV-19), {}{}; \
             swXmlContents/Features declares no swVersion, so the part names 14000 only in the \
             _MO_VERSION_14000 storage name and in moPart_c's version word",
            native::OTHER_ZERO_RUNS,
            if features {
                format!("; {}", native::sketch::FEATURE_ZERO_RUNS)
            } else {
                String::new()
            }
        )),
        SldprtLossCode::WriterNativeStreamsOmitted.note(format!(
            "the native skeleton leaves out these streams, which every native part of \
             swVersion 14000 holds: {}; and the streams native parts hold in some files \
             (PreviewPNG, Contents/Config-0-GhostPartition, swXmlContents/MATERIALTREE, \
             swXmlContents/Tables, the ThirdPty and _DL_VERSION streams), and the object \
             streams of configurations other than the first",
            native::OMITTED_STREAMS.join(", ")
        )),
    ]);
    if !origin_relations.is_empty() {
        losses.push(
            SldprtLossCode::WriterNativeSketchOriginRelationAdded.note(format!(
                "{} native sketch(es) hold one circle whose centre lies at the origin; each is \
                 written as native sketches of one circle about the origin are, with the origin \
                 point's projection and a coincidence (relation type 9) of the projection and \
                 the circle's centre, a relation the document does not state: {}",
                origin_relations.len(),
                origin_relations.join(", ")
            )),
        );
    }
    if !extruded {
        return losses;
    }
    losses.push(SldprtLossCode::WriterNativeBodyIdentityOmitted.note(
        "the native extrusion names no face of the body it makes: its moPerBodyChooserData_c \
         holds no face reference, where native parts of swVersion 14000 hold two whose hops name \
         the extrusion and a sketch entity, and the partition's faces carry no FACE_ID_2001 \
         attribute naming the feature that made them; its moBBoxCenterData_c writes a zero point, \
         a zero length and identifier 0, where native parts hold the centre of the body's box, a \
         non-zero length and a non-zero identifier",
    ));
    losses
}

/// What the semantic writer does with each model arena.
/// `subds` are `Dropped`: `WriterSubdOmitted` names every subdivision surface.
///
/// `retained_brep` states that the retained Parasolid partition was replayed
/// because `brep_local_sha256` still matches. Only that partition carries
/// pcurves and procedural constructions: the generated and patched partitions
/// do not encode them. `pmi` is `Reported`: the retained SWIFT block carries
/// the PMI its baseline digests and the Keywords history its notes,
/// `WriterPmiOmitted` names PMI that neither holds, and `export:edit.dropped`
/// names PMI that differs from what they hold. Design
/// records reach the output through the native history lanes, synchronized
/// from the neutral arenas declared `Written`; the other document arenas are
/// not read.
/// `appearances`, `appearance_bindings` and `attributes` are `Reported` because
/// `WriterUnboundAppearancesOmitted`, `WriterAppearanceBindingsOmitted`, and
/// `WriterAttributesOmitted` with `export:edit.dropped` account for their
/// withheld records, respectively.
/// `curves` is `Reported` unless `retained_brep` is true because
/// `WriterSphereSeamCurvesOmitted` accounts for withheld degenerate sphere-seam curves.
/// `tessellations` is `Reported`: PMI meshes are omitted and named.
fn semantic_coverage(retained_brep: bool) -> ArenaDispositions {
    use ArenaDisposition::{Dropped, Omitted, Reported, Written};
    let brep_carried = if retained_brep { Written } else { Omitted };
    ArenaDispositions {
        bodies: Written,
        regions: Written,
        shells: Written,
        faces: Written,
        loops: Written,
        coedges: Written,
        edges: Written,
        vertices: Written,
        points: Written,
        surfaces: Written,
        curves: if retained_brep { Written } else { Reported },
        subds: Dropped,
        pcurves: brep_carried,
        procedural_surfaces: brep_carried,
        procedural_curves: brep_carried,
        assets: Omitted,
        product_definitions: Omitted,
        occurrences: Omitted,
        drawings: Omitted,
        tessellations: Reported,
        point_clouds: Omitted,
        appearances: Reported,
        appearance_bindings: Reported,
        attributes: Reported,
        pmi: Reported,
        presentation_layers: Omitted,
        physical_materials: Omitted,
        mass_properties: Omitted,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Omitted,
        design: cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Omitted),
        process: cadmpeg_ir::codec::write::ProcessArenaDispositions::uniform(Omitted),
    }
}

/// What a synthesis does with each arena: its plan names each design record
/// it does not write.
fn synthesis_coverage() -> ArenaDispositions {
    use ArenaDisposition::Reported;
    ArenaDispositions {
        design: cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Reported),
        ..semantic_coverage(false)
    }
}

/// What a stored part written for an edited document carries: it may
/// represent a record of any arena, and the write charges a loss for the
/// edits it does not carry.
pub(crate) fn stored_part_coverage() -> ArenaDispositions {
    use ArenaDisposition::Reported;
    ArenaDispositions {
        bodies: Reported,
        regions: Reported,
        shells: Reported,
        faces: Reported,
        loops: Reported,
        coedges: Reported,
        edges: Reported,
        vertices: Reported,
        points: Reported,
        surfaces: Reported,
        curves: Reported,
        subds: Reported,
        pcurves: Reported,
        procedural_surfaces: Reported,
        procedural_curves: Reported,
        assets: Reported,
        product_definitions: Reported,
        occurrences: Reported,
        drawings: Reported,
        tessellations: Reported,
        point_clouds: Reported,
        appearances: Reported,
        appearance_bindings: Reported,
        attributes: Reported,
        pmi: Reported,
        presentation_layers: Reported,
        physical_materials: Reported,
        mass_properties: Reported,
        rigid_bodies: Reported,
        colliders: Reported,
        articulations: Reported,
        physics_scenes: Reported,
        solver_settings: Reported,
        declared_measures: Reported,
        design: cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Reported),
        process: cadmpeg_ir::codec::write::ProcessArenaDispositions::uniform(Reported),
    }
}

/// Give each configuration the distinct name and partition index SLDPRT
/// stores, and return an entry for each one the writer assigned.
fn assign_configuration_indices(
    configurations: &mut [Configuration],
) -> Result<Vec<String>, CodecError> {
    let mut assigned = Vec::new();
    let mut used = HashSet::new();
    let mut names = HashSet::new();
    for (position, configuration) in configurations.iter_mut().enumerate() {
        let stated = configuration
            .name
            .clone()
            .filter(|name| !name.trim().is_empty());
        let base = stated
            .clone()
            .unwrap_or_else(|| format!("Configuration {}", position + 1));
        let mut name = base.clone();
        let mut copy = 2_usize;
        while names.contains(&name) {
            name = format!("{base} ({copy})");
            copy += 1;
        }
        if stated.as_deref() != Some(name.as_str()) {
            assigned.push(format!(
                "{} name {:?} written as {name:?}",
                configuration.id.as_str(),
                configuration.name.as_deref().unwrap_or_default()
            ));
            configuration.name = Some(name.clone());
        }
        names.insert(name);
        if let Some(index) = configuration.source_index {
            if !used.insert(index) {
                assigned.push(format!(
                    "{} source index {index} repeats another configuration's and is reassigned",
                    configuration.id.as_str()
                ));
                configuration.source_index = None;
            }
        }
    }
    let mut positions = (0..configurations.len()).collect::<Vec<_>>();
    positions.sort_by_key(|position| configurations[*position].ordinal);
    let mut next = 0;
    for position in positions {
        if configurations[position].source_index.is_none()
            && configurations[position].bodies.as_deref().is_some()
        {
            configurations[position].source_index =
                Some(reserve_configuration_index(&mut used, &mut next)?);
        }
    }
    Ok(assigned)
}

/// The name of the configuration row that states the active state of `ir`.
fn active_configuration_name(ir: &CadIr, configurations: &[Configuration]) -> String {
    configurations
        .iter()
        .find(|value| value.active)
        .and_then(|value| value.name.clone())
        .unwrap_or_else(|| native::plan::configuration_name(ir))
}

fn generated_solidworks_xml(ir: &CadIr, active: &str) -> Vec<u8> {
    let model = ir
        .source
        .as_ref()
        .and_then(|source| source.attributes.get("sw_name"))
        .map_or("", String::as_str);
    let mut output = String::from("<?xml version=\"1.0\"?><swSolidWorks><swModel swName=\"");
    push_xml_attribute_value(&mut output, model);
    output.push_str("\" swConfigurationName=\"");
    push_xml_attribute_value(&mut output, active);
    output.push_str("\"/></swSolidWorks>");
    output.into_bytes()
}

fn push_xml_attribute_value(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '"' => output.push_str("&quot;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(character),
        }
    }
}

fn sort_arenas(ir: &mut CadIr) {
    ir.geometry.bodies.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.regions.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.shells.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.faces.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.loops.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.coedges.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.edges.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.vertices.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.points.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.surfaces.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.curves.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.subds.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry.pcurves.sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry
        .procedural_surfaces
        .sort_by(|a, b| a.id.cmp(&b.id));
    ir.geometry
        .procedural_curves
        .sort_by(|a, b| a.id.cmp(&b.id));
    ir.model.tessellations.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model.appearances.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model.attributes.sort_by(|a, b| a.id.cmp(&b.id));
    ir.model
        .appearance_bindings
        .sort_by(|left, right| left.id.cmp(&right.id));
}

/// `retained` and a record of each member of the source image that no
/// retained record holds, with the provenance the decode notes for a retained
/// member; `None` when every member has a record. A record holds the member
/// of its id, or else a member of its provenance stream. A part decoded with
/// no face keeps records of its source image and active Parasolid site; with
/// these records the write carries or names each of its other members as it
/// does for a part with faces.
fn member_records<'a>(
    scan: &'a crate::container::ContainerScan<'_>,
    retained: &[SourceRecord<'a>],
    annotations: &Annotations,
) -> Result<Option<(Vec<SourceRecord<'a>>, Annotations)>, CodecError> {
    let members = scan
        .sections()
        .map(|member| (member.native_id(), member))
        .collect::<Vec<_>>();
    let member_ids = members
        .iter()
        .map(|(id, _)| id.as_str())
        .collect::<HashSet<_>>();
    let record_ids = retained
        .iter()
        .map(|record| record.id.as_str())
        .collect::<HashSet<_>>();
    let mut unplaced = HashMap::<&str, usize>::new();
    for record in retained
        .iter()
        .filter(|record| !member_ids.contains(record.id.as_str()))
    {
        if let Some(provenance) = annotations.provenance.get(record.id.as_str()) {
            *unplaced.entry(provenance.stream()).or_default() += 1;
        }
    }
    let mut unrecorded = Vec::new();
    for (id, member) in members {
        if record_ids.contains(id.as_str()) {
            continue;
        }
        match unplaced.get_mut(member.source_stream().as_str()) {
            Some(count) if *count > 0 => *count -= 1,
            _ => unrecorded.push((id, member)),
        }
    }
    if unrecorded.is_empty() {
        return Ok(None);
    }
    let mut annotations = annotations.clone();
    let mut records = retained
        .iter()
        .map(|record| SourceRecord {
            id: record.id.clone(),
            data: record.data,
        })
        .collect::<Vec<_>>();
    for (id, member) in unrecorded {
        crate::annotations::note_member_record(&mut annotations, member)?;
        records.push(SourceRecord {
            id,
            data: Some(member.stored_payload()),
        });
    }
    Ok(Some((records, annotations)))
}

/// The retained Parasolid partition to replay, when the decoded B-rep is
/// untouched since the decode that recorded its baseline.
///
/// The comparison is bitwise against the `brep_local_sha256` codec digest,
/// which is what an edit-detection question needs and all it can be; see
/// [`crate::decode::brep_local_sha256`]. A document without the digest — one
/// synthesized rather than decoded, or written without its sidecar — has no
/// partition to replay and is written out in full.
fn retained_partition(
    ir: &CadIr,
    configurations: &[Configuration],
    digests: &CodecDigests,
    source_scan: Option<&crate::container::ContainerScan<'_>>,
    native: Option<&SldprtNative>,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(String, Vec<u8>)>, CodecError> {
    let Some(expected) = crate::codec_digests::baseline(digests, "brep_local_sha256") else {
        return Ok(None);
    };
    if crate::decode::brep_local_sha256(ctx, ir)? != expected {
        return Ok(None);
    }
    let Some(scan) = source_scan else {
        return Ok(None);
    };
    let Some(site) = crate::container::select_active_parasolid_site(scan) else {
        return Ok(None);
    };
    let original_section = site.name();
    let section = native
        .and_then(|native| remapped_partition_section(configurations, native, &original_section))
        .unwrap_or(original_section);
    Ok(Some((section, site.section.payload().to_vec())))
}

fn remapped_partition_section(
    configurations: &[Configuration],
    native: &SldprtNative,
    section: &str,
) -> Option<String> {
    let old_index = crate::container::configuration_index(section)?;
    let native_id = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.configurations)
        .find(|configuration| configuration.source_index == u32::try_from(old_index).ok())?
        .id
        .as_str();
    let new_index = configurations
        .iter()
        .find(|configuration| configuration.native_ref.as_deref() == Some(native_id))?
        .source_index?;
    Some(format!("Contents/Config-{new_index}-Partition"))
}

/// Each section's time/date word: the next one the source stores for a
/// member of its name, `None` past them.
fn section_type_ids(
    source_scan: Option<&crate::container::ContainerScan<'_>>,
    sections: &[(String, Vec<u8>)],
) -> Vec<Option<u32>> {
    let mut source_ids: HashMap<String, VecDeque<u32>> = HashMap::new();
    if let Some(scan) = source_scan {
        for block in &scan.blocks {
            if let Some(section) = block.section.name() {
                source_ids
                    .entry(section.to_owned())
                    .or_default()
                    .push_back(block.type_id);
            }
        }
    }
    sections
        .iter()
        .map(|(section, _)| source_ids.get_mut(section).and_then(VecDeque::pop_front))
        .collect()
}

/// The digest of the linear tolerance of `ir`, which the BODY records of a
/// patched partition keep (`parasolid.md` §4).
pub(crate) fn linear_tolerance_local_sha256(ir: &CadIr) -> Result<String, CodecError> {
    let bytes = json::to_vec(&ir.tolerances.linear).map_err(|error| {
        CodecError::malformed(format_args!("cannot hash SLDPRT linear tolerance: {error}"))
    })?;
    Ok(cadmpeg_ir::hash::sha256_hex(&bytes))
}

/// The digest of the PMI that the SWIFT block supplies.
pub(crate) fn pmi_local_sha256(ir: &CadIr) -> Result<String, CodecError> {
    let supplied = ir
        .model
        .pmi
        .iter()
        .filter(|pmi| crate::swift::supplies(pmi))
        .collect::<Vec<_>>();
    let bytes = json::to_vec(&supplied)
        .map_err(|error| CodecError::malformed(format_args!("cannot hash SLDPRT PMI: {error}")))?;
    Ok(cadmpeg_ir::hash::sha256_hex(&bytes))
}

/// Named member payloads.
type Sections = Vec<(String, Vec<u8>)>;

/// The partitions the writer generates, the sections of those that hold no
/// body, and the losses of the stored states they write.
#[derive(Default)]
pub(crate) struct Generated {
    pub(crate) sections: Sections,
    bodiless: Vec<String>,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

/// The `export:value.unwritable` note of a document linear tolerance
/// `linear` that the written BODY nodes, each storing `written` (metres), do
/// not state.
fn linear_tolerance_unstated(
    linear: PositiveLength,
    written: Option<f64>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let reason = match written {
        None => format!(
            "writes the modeller default `res_linear`, {:e} m, in each BODY, because the \
             linear tolerance in metres is not a positive finite value",
            precision::DEFAULT_LINEAR_RESOLUTION
        ),
        Some(res_linear) => {
            let stated = precision::linear_precision(res_linear)?;
            if stated == linear {
                return None;
            }
            format!(
                "writes `res_linear` {res_linear:e} m in each BODY, which states the linear \
                 tolerance {} mm",
                stated.get()
            )
        }
    };
    cadmpeg_ir::codec::write::value_unwritable("SLDPRT", &reason, ["tolerances.linear"])
}

/// The partitions the writer generates from the document's bodies, each
/// BODY storing `linear_resolution` (metres).
fn generated_partitions(
    ir: &CadIr,
    configurations: &[Configuration],
    (length_scale, linear_resolution): (f64, f64),
) -> Result<Generated, CodecError> {
    if ir.geometry.faces.is_empty() {
        return faceless_partitions(ir, configurations, (length_scale, linear_resolution));
    }
    if !configurations.is_empty() {
        return configuration_partitions(ir, configurations, (length_scale, linear_resolution));
    }
    Ok(Generated {
        sections: vec![partition(ir, 0, length_scale, linear_resolution)?],
        ..Generated::default()
    })
}

/// The `Config-<index>-Partition` section that holds the bodies of
/// `document`.
fn partition(
    document: &CadIr,
    index: u32,
    length_scale: f64,
    linear_resolution: f64,
) -> Result<(String, Vec<u8>), CodecError> {
    let mut profile = emitter_profile(schema_discriminant(document), length_scale);
    profile.body_linear_resolution = linear_resolution;
    Ok((
        format!("Contents/Config-{index}-Partition"),
        partition_stream(document, &profile)?,
    ))
}

pub(crate) fn configuration_partitions(
    ir: &CadIr,
    configurations: &[Configuration],
    (length_scale, linear_resolution): (f64, f64),
) -> Result<Generated, CodecError> {
    let configured = configurations
        .iter()
        .flat_map(|configuration| {
            configuration
                .bodies
                .as_deref()
                .unwrap_or_default()
                .iter()
                .cloned()
        })
        .collect::<HashSet<_>>();
    if let Some(body) = ir
        .geometry
        .bodies
        .iter()
        .find(|body| !configured.contains(&body.id))
    {
        return Err(CodecError::malformed(format_args!(
            "SLDPRT body {} belongs to no configuration",
            body.id.as_str()
        )));
    }
    let mut configurations = configurations.iter().collect::<Vec<_>>();
    configurations.sort_by_key(|configuration| configuration.ordinal);
    let mut generated = Generated::default();
    let body_ids = ir
        .geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<HashSet<_>>();
    for configuration in configurations {
        let stored = match configuration.bodies.as_deref() {
            Some(_) => None,
            None => match stored_document(ir, configuration) {
                Some(state) => Some(state),
                None => continue,
            },
        };
        let index = configuration.source_index.ok_or_else(|| {
            CodecError::malformed(format_args!(
                "SLDPRT configuration {} has no assigned source index",
                configuration.id.as_str()
            ))
        })?;
        let mut bodies = configuration.bodies.as_deref().unwrap_or_default().to_vec();
        bodies.retain(|body| body_ids.contains(body));
        match stored {
            Some(state) => {
                stored_partition(
                    &state,
                    configuration,
                    index,
                    (length_scale, linear_resolution),
                    &mut generated,
                )?;
            }
            None if !bodies.is_empty() => {
                let section = partition(
                    &partition_document(ir, &bodies)?,
                    index,
                    length_scale,
                    linear_resolution,
                )?;
                generated.sections.push(section);
            }
            None => {
                let section = bodiless_partition(index, &mut generated.bodiless)?;
                generated.sections.push(section);
            }
        }
    }
    Ok(generated)
}

/// The partition of configuration `index` written from `state`, the state the
/// design stores for `configuration`. The bodies the encoder cannot write are
/// left out and named with the configuration, as the current bodies are, and
/// a state left with no body is written as a partition that holds none.
fn stored_partition(
    state: &CadIr,
    configuration: &Configuration,
    index: u32,
    (length_scale, linear_resolution): (f64, f64),
    generated: &mut Generated,
) -> Result<(), CodecError> {
    let encoded =
        body_drop::encode_without_unwritable_bodies(state, Some(&configuration.id), |state| {
            if state.geometry.bodies.is_empty() {
                return Ok(None);
            }
            partition(state, index, length_scale, linear_resolution).map(Some)
        })?;
    generated.losses.extend(encoded.losses);
    let section = match encoded.partitions {
        Some(section) => section,
        None => bodiless_partition(index, &mut generated.bodiless)?,
    };
    generated.sections.push(section);
    Ok(())
}

pub(super) fn reserve_configuration_index(
    used: &mut HashSet<u32>,
    next: &mut u32,
) -> Result<u32, CodecError> {
    loop {
        let index = *next;
        if used.insert(index) {
            if let Some(successor) = index.checked_add(1) {
                *next = successor;
            }
            return Ok(index);
        }
        *next = index.checked_add(1).ok_or_else(|| {
            CodecError::NotImplemented(
                "SLDPRT configuration source index space is exhausted".into(),
            )
        })?;
    }
}

/// The state the design stores for a configuration whose body list the
/// decoder moved into its evaluation.
fn stored_state<'a>(
    ir: &'a CadIr,
    configuration: &Configuration,
) -> Option<(&'a ConfigurationId, &'a StateDelta)> {
    if configuration.bodies.is_some() {
        return None;
    }
    retired_states::stored_state(ir, configuration.native_ref.as_deref()?)
}

/// A document of the geometry of the [`stored_state`] of a configuration:
/// all that [`brep_body`] reads. Its faces carry their own colours.
fn stored_document(ir: &CadIr, configuration: &Configuration) -> Option<CadIr> {
    let (_, state) = stored_state(ir, configuration)?;
    let mut subset = CadIr::empty();
    subset.geometry = state.records.clone();
    subset.tolerances = ir.tolerances;
    Some(subset)
}

/// The partitions of a document whose geometry holds no face: one per
/// indexed configuration, or `Config-0`. A configuration whose evaluation
/// holds the state the design stores for it writes that state, as
/// [`configuration_partitions`] does; every other partition holds no body.
/// A file with no partition is not an SLDPRT part its readers detect.
fn faceless_partitions(
    ir: &CadIr,
    configurations: &[Configuration],
    (length_scale, linear_resolution): (f64, f64),
) -> Result<Generated, CodecError> {
    let mut indices = BTreeMap::<u32, Option<(CadIr, &Configuration)>>::new();
    for configuration in configurations {
        let Some(index) = configuration.source_index else {
            continue;
        };
        let state = indices.entry(index).or_default();
        if state.is_none() {
            *state = stored_document(ir, configuration).map(|stored| (stored, configuration));
        }
    }
    if indices.is_empty() {
        indices.insert(0, None);
    }
    let mut generated = Generated::default();
    for (index, state) in indices {
        match state {
            Some((state, configuration)) => {
                stored_partition(
                    &state,
                    configuration,
                    index,
                    (length_scale, linear_resolution),
                    &mut generated,
                )?;
            }
            None => {
                let section = bodiless_partition(index, &mut generated.bodiless)?;
                generated.sections.push(section);
            }
        }
    }
    Ok(generated)
}

/// The partition of configuration `index` that holds no body, recorded in
/// `bodiless`.
fn bodiless_partition(
    index: u32,
    bodiless: &mut Vec<String>,
) -> Result<(String, Vec<u8>), CodecError> {
    let section = format!("Contents/Config-{index}-Partition");
    let profile = emitter_profile(SchemaDiscriminant::SchSw33103, 1.0);
    let mut payload = partition_stream(&CadIr::empty(), &profile)?;
    payload.extend(write_transmit_header(
        "deltas body",
        "SCH_SW_33103_11000",
        Some(BASE_11000_MAXIMUM_NODE_TYPE),
    )?);
    bodiless.push(section.clone());
    Ok((section, payload))
}

/// `ir` with the geometry of the `selected` bodies only.
fn body_subset(ir: &CadIr, selected: &[cadmpeg_ir::ids::BodyId]) -> Result<CadIr, CodecError> {
    let geometry = geometry_subset(&ir.geometry, selected)?;
    let selected = selected.iter().collect::<HashSet<_>>();
    let mut subset = ir.clone();
    subset.geometry = geometry;
    for definition in &mut subset.model.product_definitions {
        definition.bodies.retain(|body| selected.contains(body));
    }
    subset.finalize();
    Ok(subset)
}

/// A document of what [`partition`] reads of the `selected` bodies: their
/// geometry, the document tolerances, and the tessellations that a MESH record
/// can state.
fn partition_document(
    ir: &CadIr,
    selected: &[cadmpeg_ir::ids::BodyId],
) -> Result<CadIr, CodecError> {
    let mut document = CadIr::empty();
    document.tolerances = ir.tolerances;
    document.geometry = geometry_subset(&ir.geometry, selected)?;
    let polygonal = document
        .geometry
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(_))
            )
        })
        .map(|surface| &surface.id)
        .collect::<HashSet<_>>();
    if !polygonal.is_empty() {
        let faces = document
            .geometry
            .faces
            .iter()
            .filter(|face| polygonal.contains(&face.surface))
            .map(|face| &face.id)
            .collect::<HashSet<_>>();
        document.model.tessellations = ir
            .model
            .tessellations
            .iter()
            .filter(|tessellation| {
                matches!(&tessellation.of, Meshed::Body { faces: covered, .. }
                    if !covered.is_empty() && covered.iter().all(|face| faces.contains(face)))
            })
            .cloned()
            .collect();
    }
    document.finalize();
    Ok(document)
}

/// The `selected` bodies of `geometry` with the topology and carriers that they
/// reach. Subdivision surfaces and procedural constructions stay whole.
fn geometry_subset(
    geometry: &Topology,
    selected: &[cadmpeg_ir::ids::BodyId],
) -> Result<Topology, CodecError> {
    fn kept<T: Clone>(records: &[T], keep: impl Fn(&T) -> bool) -> Vec<T> {
        records
            .iter()
            .filter(|record| keep(record))
            .cloned()
            .collect()
    }

    let selected = selected.iter().collect::<HashSet<_>>();
    let body_ids = geometry
        .bodies
        .iter()
        .map(|body| &body.id)
        .collect::<HashSet<_>>();
    if let Some(id) = selected.iter().find(|id| !body_ids.contains(*id)) {
        return Err(CodecError::malformed(format_args!(
            "configuration references missing body {}",
            id.as_str()
        )));
    }
    let bodies = kept(&geometry.bodies, |body| selected.contains(&body.id));
    let regions = kept(&geometry.regions, |region| selected.contains(&region.body));
    let shell_ids = regions
        .iter()
        .flat_map(cadmpeg_ir::topology::Region::stated_shells)
        .collect::<HashSet<_>>();
    let shells = kept(&geometry.shells, |shell| shell_ids.contains(&shell.id));
    let faces = kept(&geometry.faces, |face| shell_ids.contains(&face.shell));
    let loop_ids = faces
        .iter()
        .flat_map(|face| face.loops.stated())
        .collect::<HashSet<_>>();
    let loops = kept(&geometry.loops, |loop_| loop_ids.contains(&loop_.id));
    let coedge_ids = loops
        .iter()
        .flat_map(cadmpeg_ir::topology::Loop::coedges)
        .collect::<HashSet<_>>();
    let coedges = kept(&geometry.coedges, |coedge| coedge_ids.contains(&coedge.id));
    let mut edge_ids = coedges
        .iter()
        .map(|coedge| &coedge.edge)
        .collect::<HashSet<_>>();
    edge_ids.extend(
        shells
            .iter()
            .flat_map(cadmpeg_ir::topology::Shell::wire_edges),
    );
    let edges = kept(&geometry.edges, |edge| edge_ids.contains(&edge.id));
    let mut vertex_ids = edges
        .iter()
        .flat_map(cadmpeg_ir::topology::Edge::vertices)
        .collect::<HashSet<_>>();
    vertex_ids.extend(
        shells
            .iter()
            .flat_map(cadmpeg_ir::topology::Shell::free_vertices),
    );
    vertex_ids.extend(loops.iter().flat_map(cadmpeg_ir::topology::Loop::vertices));
    let vertices = kept(&geometry.vertices, |vertex| vertex_ids.contains(&vertex.id));
    let point_ids = vertices
        .iter()
        .map(|vertex| &vertex.point)
        .collect::<HashSet<_>>();
    let points = kept(&geometry.points, |point| point_ids.contains(&point.id));
    let surface_ids = faces
        .iter()
        .map(|face| &face.surface)
        .collect::<HashSet<_>>();
    let surfaces = kept(&geometry.surfaces, |surface| {
        surface_ids.contains(&surface.id)
    });
    let curve_ids = edges
        .iter()
        .filter_map(|edge| edge.curve())
        .collect::<HashSet<_>>();
    let curves = kept(&geometry.curves, |curve| curve_ids.contains(&curve.id));
    let pcurve_ids = coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|use_| &use_.pcurve))
        .collect::<HashSet<_>>();
    let pcurves = kept(&geometry.pcurves, |pcurve| pcurve_ids.contains(&pcurve.id));
    Ok(Topology {
        bodies,
        regions,
        shells,
        faces,
        loops,
        coedges,
        edges,
        vertices,
        points,
        surfaces,
        curves,
        pcurves,
        subds: geometry.subds.clone(),
        procedural_surfaces: geometry.procedural_surfaces.clone(),
        procedural_curves: geometry.procedural_curves.clone(),
    })
}

/// The bytes of each retained source block of `section`, `None` for a block
/// the source fidelity holds no bytes of.
fn retained_blocks<'a>(
    records: &[SourceRecord<'a>],
    annotations: &Annotations,
    section: &str,
) -> Vec<Option<&'a [u8]>> {
    records
        .iter()
        .filter(|record| {
            record.id.as_str().starts_with("sldprt:file:block#")
                && annotations
                    .provenance
                    .get(record.id.as_str())
                    .is_some_and(|provenance| provenance.stream() == section)
        })
        .map(|record| record.data)
        .collect()
}

/// What the writer patches into the retained blocks it writes.
#[derive(Clone, Copy)]
struct RetainedBlockPatches<'a> {
    /// The active configuration name in the document XML.
    active_configuration: bool,
    /// The PMI records of these parameters; other records keep their bytes.
    edited_parameters: &'a HashSet<cadmpeg_ir::design::ids::ParameterId>,
    configurations: &'a [Configuration],
    parameters: &'a [Parameter],
    /// The native records of the output.
    native: Option<&'a SldprtNative>,
    /// The configurations, by name, whose stale mark the write sets.
    stale: &'a BTreeSet<String>,
    /// The encode session the patches parse in.
    source: Option<&'a RetainedImage<'a>>,
    member_reads: &'a default_properties::PropertyReads,
    ctx: &'a DecodeContext<'a>,
    token: NativeToken,
}

/// The retained blocks the output holds as stored, and the retained blocks it
/// omits.
fn opaque_blocks(
    ir: &CadIr,
    records: &[SourceRecord<'_>],
    annotations: &Annotations,
    generated_partitions: &HashSet<String>,
    emitted_sections: &HashMap<String, usize>,
    retain_native_brep: bool,
    patches: RetainedBlockPatches<'_>,
) -> Result<OpaqueBlocks, CodecError> {
    let native = patches.native;
    let active_name = match patches
        .configurations
        .iter()
        .find(|value| value.active && patches.active_configuration)
    {
        Some(active) => Some(active.name.as_deref().ok_or_else(|| {
            CodecError::Malformed("active SLDPRT configuration has no resolved name".into())
        })?),
        None => None,
    };
    let mut seen = HashSet::new();
    let mut blocks = Vec::new();
    let mut unavailable = Vec::new();
    let mut kept_edits = Vec::new();
    let mut marked = BTreeSet::new();
    let mut replaced = HashMap::<&str, Vec<&str>>::new();
    for record in records
        .iter()
        .filter(|record| record.id.as_str().starts_with("sldprt:file:block#"))
    {
        let Some(provenance) = annotations.provenance.get(record.id.as_str()) else {
            continue;
        };
        let section = provenance.stream();
        let lower = section.to_ascii_lowercase();
        if generated_partitions.contains(section) {
            continue;
        }
        if lower.ends_with("-partition")
            && native
                .as_ref()
                .and_then(|native| {
                    remapped_partition_section(patches.configurations, native, section)
                })
                .is_some_and(|remapped| generated_partitions.contains(&remapped))
        {
            continue;
        }
        if lower.contains("deltas") && !retain_native_brep {
            continue;
        }
        if emitted_sections.contains_key(section) {
            replaced
                .entry(section)
                .or_default()
                .push(record.id.as_str());
            continue;
        }
        let Some(data) = record.data else {
            unavailable.push(format!("{} ({section})", record.id.as_str()));
            continue;
        };
        if (active_name.is_some() || !patches.stale.is_empty())
            && crate::container::xml_text(data).is_some()
        {
            patches.member_reads.admit_member(
                patches.ctx,
                patches.source,
                record.id.as_str(),
                section,
                data,
            )?;
        }
        let mut payload = data.to_vec();
        if lower.contains("pmisemanticdatadb") {
            kept_edits.extend(crate::pmi::patch_payload(
                ir,
                patches.parameters,
                record.id.as_str(),
                &mut payload,
                &|id| patches.edited_parameters.contains(id),
                patches.ctx,
                patches.token,
            )?);
        }
        if let Some(active_name) = active_name {
            // The patch writes no edit that a document refuses.
            if let Ok(Some(patched)) =
                patch_active_configuration_xml(patches.ctx, &payload, active_name)?
            {
                payload = patched;
            }
        }
        if !patches.stale.is_empty() {
            if let Some((patched, names)) = stale::mark(patches.ctx, &payload, patches.stale)? {
                payload = patched;
                marked.extend(names);
            }
        }
        if !seen.insert(record.id.as_str()) {
            return Err(CodecError::Malformed(
                "duplicate retained SLDPRT source record identity".into(),
            ));
        }
        blocks.push((section.to_string(), payload));
    }
    let replaced = replaced
        .into_iter()
        .flat_map(|(section, ids)| {
            let written = emitted_sections.get(section).copied().unwrap_or_default();
            ids.into_iter().skip(written).map(str::to_owned)
        })
        .collect();
    Ok(OpaqueBlocks {
        blocks,
        replaced,
        unavailable,
        kept_edits,
        marked,
    })
}

/// [`opaque_blocks`]'s result.
struct OpaqueBlocks {
    /// The blocks written as stored, with their streams.
    blocks: Vec<(String, Vec<u8>)>,
    /// The ids of retained blocks of a generated stream past the number of
    /// members the write generates for it.
    replaced: Vec<String>,
    /// Each retained block whose bytes the source fidelity does not hold,
    /// as its id and stream.
    unavailable: Vec<String>,
    /// The losses of the edited records that keep their stored bytes.
    kept_edits: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// The configurations whose stale mark the written blocks set.
    marked: BTreeSet<String>,
}

/// The patchable metadata members of one write, as the source stores them,
/// and the attribute ids the patch wrote into each.
struct MetadataMembers {
    originals: BTreeMap<String, Vec<u8>>,
    written: BTreeMap<String, Vec<String>>,
}

impl MetadataMembers {
    /// Add `generated` as member `name`. Where the patch already wrote that
    /// member, the generated payload replaces it unless it equals the
    /// original or the patched payload; each attribute the patch wrote into a
    /// replaced member is charged.
    fn push(
        &self,
        sections: &mut Vec<(String, Vec<u8>)>,
        unwritten: &mut UnwrittenAttributes,
        name: String,
        generated: Vec<u8>,
    ) {
        let Some(original) = self.originals.get(&name) else {
            sections.push((name, generated));
            return;
        };
        let Some(patched) = sections
            .iter_mut()
            .find_map(|(candidate, payload)| (*candidate == name).then_some(payload))
        else {
            sections.push((name, generated));
            return;
        };
        if generated == *original || generated == *patched {
            return;
        }
        if patched != original {
            for id in self.written.get(&name).into_iter().flatten() {
                unwritten.record(id, Unwritten::OwnerRegenerated, Held::Source);
            }
        }
        *patched = generated;
    }
}

/// Patch each metadata attribute into its retained member in `sections`,
/// and record each one the patch does not write. Returns the attribute ids
/// written into each member.
fn patch_retained_swobjects_metadata(
    ir: &CadIr,
    annotations: &Annotations,
    owners: &metadata_owners::MetadataOwners,
    sections: &mut [(String, Vec<u8>)],
    length_scale: f64,
    unwritten: &mut UnwrittenAttributes,
) -> BTreeMap<String, Vec<String>> {
    use std::cmp::Reverse;

    let mut attributes = Vec::new();
    for attribute in metadata_attributes(ir) {
        if attribute.name == "source_linear_unit_code" {
            continue;
        }
        let provenance = annotations.provenance.get(attribute.id.as_str());
        if let Some(reason) = unwritable(attribute) {
            // The retained bytes stay only where the output holds the member.
            let held = provenance.map_or(Held::Nothing, |provenance| {
                owners
                    .unpatched(provenance.stream())
                    .map_or(Held::Source, |(_, held)| held)
            });
            unwritten.record(attribute.id.as_str(), reason, held);
            continue;
        }
        let Some(provenance) = provenance else {
            // No retained record holds it, and none can be inserted.
            let reason = MetadataRecord::project(attribute, length_scale, |_| Ok(()))
                .err()
                .unwrap_or(Unwritten::NoSerializer);
            unwritten.record(attribute.id.as_str(), reason, Held::Nothing);
            continue;
        };
        if let Some((reason, held)) = owners.unpatched(provenance.stream()) {
            unwritten.record(attribute.id.as_str(), reason, held);
            continue;
        }
        let Some(offset) = provenance.offset else {
            unwritten.record(
                attribute.id.as_str(),
                Unwritten::RetainedMismatch,
                Held::Source,
            );
            continue;
        };
        attributes.push((provenance.stream().to_owned(), offset, attribute));
    }
    attributes.sort_by(|left, right| (&left.0, Reverse(left.1)).cmp(&(&right.0, Reverse(right.1))));

    let mut written = BTreeMap::<String, Vec<String>>::new();
    let mut payloads = HashMap::new();
    if !attributes.is_empty() {
        payloads.reserve(sections.len());
        for (name, payload) in sections.iter_mut() {
            payloads.entry(name.as_str()).or_insert(payload);
        }
    }
    for (stream, offset, attribute) in attributes {
        let id = attribute.id.as_str();
        let Some(payload) = payloads.get_mut(stream.as_str()) else {
            unwritten.record(id, Unwritten::OwnerUnavailable, Held::Nothing);
            continue;
        };
        let result = usize::try_from(offset)
            .map_err(|_| Unwritten::RetainedMismatch)
            .and_then(|offset| patch_retained_record(payload, offset, attribute, length_scale));
        match result {
            Ok(()) => written.entry(stream).or_default().push(id.to_owned()),
            Err(reason) => unwritten.record(id, reason, Held::Source),
        }
    }

    // A record the document no longer states keeps its retained bytes.
    let stated = metadata_attributes(ir)
        .into_iter()
        .map(|attribute| attribute.id.as_str())
        .collect::<HashSet<_>>();
    for (key, provenance) in &annotations.provenance {
        let AnnotationTarget::Entity(id) = key.target() else {
            continue;
        };
        let stream = provenance.stream();
        if id.starts_with("sldprt:metadata:")
            && !id.starts_with("sldprt:metadata:source_linear_unit_code#")
            && !stated.contains(id)
            && (owners.carried.contains(stream) || sections.iter().any(|(name, _)| name == stream))
        {
            unwritten.record(id, Unwritten::Removed, Held::Source);
        }
    }
    written
}

/// Write `attribute` into its retained record at `offset` of `payload`, or
/// leave the record untouched and say why it was not written.
fn patch_retained_record(
    payload: &mut Vec<u8>,
    offset: usize,
    attribute: &cadmpeg_ir::attributes::SourceAttribute,
    length_scale: f64,
) -> Result<(), Unwritten> {
    if attribute.name == "configuration_manager"
        && crate::metadata::configuration_manager::values(payload, offset).is_some_and(|values| {
            attribute.values == values.map(|value| Some(AttributeValue::Integer(value)))
        })
    {
        return Ok(());
    }
    // The retained record's token and unit-name marker are checked once
    // the values have the record's shape and before they are admitted.
    let retained = |token: &'static [u8]| {
        require_token(payload, offset, token)?;
        if token == UNIT_NAME_TOKEN {
            resident_unit_name_len(payload, offset + token.len())?;
        }
        Ok(())
    };
    let mismatch = |_: CodecError| Unwritten::RetainedMismatch;
    match MetadataRecord::project(attribute, length_scale, retained)? {
        MetadataRecord::BoundingEnvelope(values) => {
            let [Some(AttributeValue::Vector(current))] = attribute.values.as_slice() else {
                return Err(Unwritten::Unrepresentable);
            };
            let current = current.iter().map(|value| value.get()).collect::<Vec<_>>();
            patch_retained_metadata_reals(
                payload,
                offset + BOUNDING_ENVELOPE_TOKEN.len() + 4,
                &values,
                &current,
                4,
                length_scale,
            )
            .map_err(mismatch)
        }
        MetadataRecord::DefaultReferencePlane { origin, frame } => {
            let [Some(AttributeValue::Vector(current_origin)), Some(AttributeValue::Vector(current_frame))] =
                attribute.values.as_slice()
            else {
                return Err(Unwritten::Unrepresentable);
            };
            let current = current_origin
                .iter()
                .chain(current_frame)
                .map(|value| value.get())
                .collect::<Vec<_>>();
            let values = origin.into_iter().chain(frame).collect::<Vec<_>>();
            patch_retained_metadata_reals(
                payload,
                offset + DEFAULT_REFERENCE_PLANE_TOKEN.len(),
                &values,
                &current,
                3,
                length_scale,
            )
            .map_err(mismatch)
        }
        MetadataRecord::TransformedReferenceEnclosure {
            center,
            upper,
            lower,
            radius,
        } => {
            let resident = crate::metadata::transformed_enclosure(payload, offset)
                .ok_or(Unwritten::NoSerializer)?;
            let [Some(AttributeValue::Vector(ir_center)), Some(AttributeValue::Vector(ir_upper)), Some(AttributeValue::Vector(ir_lower)), Some(AttributeValue::Float(ir_radius))] =
                attribute.values.as_slice()
            else {
                return Err(Unwritten::Unrepresentable);
            };
            let ir_values = ir_center
                .iter()
                .chain(ir_upper)
                .chain(ir_lower)
                .map(|v| v.get())
                .chain([ir_radius.get()]);
            let source_values = center.into_iter().chain(upper).chain(lower).chain([radius]);
            let mut bytes = Vec::with_capacity(80);
            for ((value, current), original) in source_values.zip(ir_values).zip(resident) {
                let value = if original * (1.0 / length_scale) == current {
                    original
                } else {
                    value
                };
                bytes.extend(value.to_le_bytes());
            }
            overwrite_bytes(
                payload,
                offset
                    + TRANSFORMED_REFERENCE_PLANE_TOKEN.len()
                    + crate::layout::transformed_reference_plane_metadata::LEN,
                &bytes,
            )
            .map_err(mismatch)
        }
        MetadataRecord::PartRecord {
            first_word,
            trailing_word,
        } => {
            let crate::metadata::part::Root::Supported(resident) =
                crate::metadata::part::parse(payload)
            else {
                return Err(Unwritten::NoSerializer);
            };
            // The Part edit cannot change root ownership or scalar form.
            if offset != resident.token_offset
                || trailing_word.is_some() != resident.trailing_word.is_some()
            {
                return Err(Unwritten::NoSerializer);
            }
            // The trailing word lies past the first, so a truncated record
            // fails before anything is written.
            if let Some(word) = trailing_word {
                overwrite_bytes(
                    payload,
                    resident.body_offset + crate::layout::part_root_long::TRAILING_WORD,
                    &word.to_le_bytes(),
                )
                .map_err(mismatch)?;
            }
            overwrite_bytes(payload, resident.body_offset, &first_word.to_le_bytes())
                .map_err(mismatch)
        }
        MetadataRecord::SourceLinearUnitName {
            units,
            byte_len,
            cut,
        } => {
            if cut.is_some() {
                return Err(Unwritten::Unrepresentable);
            }
            let marker = offset + UNIT_NAME_TOKEN.len();
            let old_len = resident_unit_name_len(payload, marker).map_err(mismatch)?;
            if usize::from(byte_len) != old_len {
                // The writer cannot resize a retained unit name.
                return Err(Unwritten::NoSerializer);
            }
            let end = marker
                .checked_add(4 + old_len)
                .filter(|end| *end <= payload.len())
                .ok_or(Unwritten::RetainedMismatch)?;
            let mut replacement = vec![0xff, 0xfe, 0xff, byte_len];
            replacement.extend(units.into_iter().flat_map(u16::to_le_bytes));
            payload.splice(marker..end, replacement);
            Ok(())
        }
        MetadataRecord::SourceLinearUnitCode(_) => Err(Unwritten::NoSerializer),
    }
}

fn patch_retained_metadata_reals(
    payload: &mut [u8],
    start: usize,
    values: &[f64],
    current: &[f64],
    scaled: usize,
    length_scale: f64,
) -> Result<(), CodecError> {
    if values.len() != current.len() || scaled > values.len() {
        return Err(CodecError::Malformed(
            "invalid retained metadata real fields".into(),
        ));
    }
    // Every field is read before any is written, so a refused record is
    // left as it was.
    let mut writes = Vec::with_capacity(values.len());
    for (index, (&value, &current)) in values.iter().zip(current).enumerate() {
        let offset = index
            .checked_mul(8)
            .and_then(|relative| start.checked_add(relative))
            .ok_or_else(|| CodecError::Malformed("retained metadata offset overflow".into()))?;
        let original = cadmpeg_core::decode::View::f64_le_at(payload, offset)
            .filter(|value| value.is_finite())
            .ok_or_else(|| CodecError::Malformed("invalid retained metadata real".into()))?;
        let projected = if index < scaled {
            original * (1.0 / length_scale)
        } else {
            original
        };
        if projected != current {
            writes.push((offset, value));
        }
    }
    for (offset, value) in writes {
        overwrite_bytes(payload, offset, &value.to_le_bytes())?;
    }
    Ok(())
}

/// The byte length of the retained unit name after its marker at `marker`.
fn resident_unit_name_len(payload: &[u8], marker: usize) -> Result<usize, CodecError> {
    if payload.get(marker..marker + 3) != Some(&[0xff, 0xfe, 0xff]) {
        return Err(CodecError::Malformed(
            "retained SLDPRT unit-name marker does not match its provenance".into(),
        ));
    }
    Ok(usize::from(*payload.get(marker + 3).ok_or_else(|| {
        CodecError::Malformed("truncated retained SLDPRT unit name".into())
    })?))
}

fn require_token(payload: &[u8], offset: usize, token: &[u8]) -> Result<(), CodecError> {
    if payload.get(offset..offset + token.len()) == Some(token) {
        Ok(())
    } else {
        Err(CodecError::Malformed(
            "retained SLDPRT metadata token does not match its provenance".into(),
        ))
    }
}

fn overwrite_bytes(payload: &mut [u8], offset: usize, bytes: &[u8]) -> Result<(), CodecError> {
    let target = payload
        .get_mut(offset..offset + bytes.len())
        .ok_or_else(|| {
            CodecError::Malformed("retained SLDPRT metadata field is truncated".into())
        })?;
    target.copy_from_slice(bytes);
    Ok(())
}

/// `payload`, a `swSolidWorks` document of one model, with `name` as its
/// active configuration, parsed in the session `ctx`. `Ok(None)` where
/// `payload` is no `swSolidWorks` document; `Err` names why the document
/// keeps its stored active configuration. The outer `Err` is the session's
/// resource refusal.
fn patch_active_configuration_xml(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    name: &str,
) -> Result<Result<Option<Vec<u8>>, &'static str>, CodecError> {
    let Some(text) = crate::container::xml_text(payload) else {
        return Ok(Ok(None));
    };
    let document = match ctx.parse_xml(&text, "SLDPRT active configuration patch") {
        Ok(document) => document,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(Ok(None)),
    };
    Ok(active_configuration_patched(&document, &text, name))
}

/// `text`, parsed as `document`, with `name` as its active configuration
/// ([`patch_active_configuration_xml`]).
fn active_configuration_patched(
    document: &XmlDocument<'_>,
    text: &str,
    name: &str,
) -> Result<Option<Vec<u8>>, &'static str> {
    if document.root_element().tag_name().name() != "swSolidWorks" {
        return Ok(None);
    }
    let mut models = document
        .descendants()
        .filter(|node| node.has_tag_name("swModel"));
    let model = models.next().ok_or("the document holds no model record")?;
    if models.next().is_some()
        || document
            .descendants()
            .any(|node| node.has_tag_name("swConfiguration"))
    {
        return Err(
            "the document holds a configuration manifest, which the writer does not rewrite",
        );
    }
    let attribute = model
        .attributes()
        .find(|attribute| attribute.name() == "swConfigurationName")
        .ok_or("the model record names no active configuration")?;
    let range = document.source_range(attribute.range());
    let mut output = String::with_capacity(text.len() + name.len());
    output.push_str(&text[..range.start]);
    output.push_str("swConfigurationName=\"");
    push_xml_attribute_value(&mut output, name);
    output.push('"');
    output.push_str(&text[range.end..]);
    Ok(Some(output.into_bytes()))
}

/// A feature-input object name: a `CString` whose u8 count counts UTF-16
/// code units.
const FEATURE_INPUT_OBJECT_NAME: TextCapacity =
    TextCapacity::new("feature-input object name", TextUnit::Utf16CodeUnit, 255);

/// The resident unit name of `moLengthUserUnits_c`: a u8 byte count of
/// UTF-16 code units.
const UNIT_NAME: TextCapacity = TextCapacity::new("unit name", TextUnit::Utf16CodeUnit, 127);

/// Every text field this writer fits to its width (§3.4). The widths test
/// checks each against its stored count.
#[cfg(test)]
pub(crate) const CAPACITY_FIELDS: &[TextCapacity] = &[
    materials::MATERIAL_NAME,
    FEATURE_INPUT_OBJECT_NAME,
    UNIT_NAME,
    crate::resolved_features::write_prepare::GENERATED_NAME,
];

/// Cut each rename to [`FEATURE_INPUT_OBJECT_NAME`]. A rename whose cut is
/// blank is not written.
fn fit_feature_input_renames(renames: &mut Vec<patch::FeatureInputRename>, cut: &mut Vec<String>) {
    renames.retain_mut(|rename| {
        let fitted = FEATURE_INPUT_OBJECT_NAME.fit(rename.value.as_str());
        let Some(entry) = fitted.unwritable_entry(&format!(
            "{} object name {}",
            rename.lane, rename.name_index
        )) else {
            return true;
        };
        cut.push(entry);
        match cadmpeg_core::text::NonBlankString::new(fitted.text) {
            Some(value) => {
                rename.value = value;
                true
            }
            None => false,
        }
    });
}

/// The member a feature-input lane is written to. A lane with provenance goes
/// to the stream it was decoded from, with the configuration index the write
/// gave the lane. A lane with no provenance goes to the
/// member its family names: a config-objects lane is the whole
/// `Contents/Config-N` member, any other lane of a configuration is its
/// `Config-N-ResolvedFeatures` member. The family name also serves a lane
/// whose source stream names no configuration but whose document gives it one.
fn lane_section(lane: &crate::records::FeatureInputLane, annotations: &Annotations) -> String {
    let family_section = |configuration: &str| {
        if crate::resolved_features::assembly::is_supplemental_config_lane(lane) {
            format!("Contents/Config-{configuration}")
        } else {
            format!("Contents/Config-{configuration}-ResolvedFeatures")
        }
    };
    let source = annotations
        .provenance
        .get(lane.id.as_str())
        .map(cadmpeg_ir::Provenance::stream);
    match (source, lane.configuration.as_deref()) {
        (Some(stream), None) => stream.to_owned(),
        (Some(stream), Some(configuration)) => {
            crate::resolved_features::names::renumbered_section(stream, configuration)
                .unwrap_or_else(|| family_section(configuration))
        }
        (None, Some(configuration)) => family_section(configuration),
        (None, None) => "Contents/ResolvedFeatures".into(),
    }
}

/// The payload written for `lane`. A lane equal to `stored`, the lane of the
/// same id in the decoded source, is the decoder's reading of its own bytes,
/// so nothing in it is edited: it is written as stored, with the renamed
/// object names spliced in. Every other lane is checked against its payload
/// and the lanes `beside` it first.
fn lane_payload(
    lane: &crate::records::FeatureInputLane,
    stored: Option<&crate::records::FeatureInputLane>,
    histories: &[crate::records::FeatureHistory],
    beside: &[crate::records::FeatureInputLane],
    renames: &[patch::FeatureInputRename],
    ctx: &DecodeContext<'_>,
    linear: cadmpeg_ir::scalar::PositiveLength,
) -> Result<Vec<u8>, CodecError> {
    if stored == Some(lane) {
        let mut payload = lane.native_payload.to_vec();
        splice_renamed_names(lane, &mut payload, renames)?;
        return Ok(payload);
    }
    resolved_feature_payload(lane, histories, beside, renames, ctx, linear)
}

/// The bytes written for one feature-input lane.
///
/// Every object-name record states the payload bytes at its own offset, so the
/// lane is written as it stands. `renames` carries the write-side object-name
/// changes that `synchronize_feature_input_names` derived from the neutral
/// feature names; `splice_renamed_names` writes each one into the emitted
/// payload. The sketches that the lanes `beside` represent own no detached
/// run of `lane`. `linear` is the document's linear tolerance.
fn resolved_feature_payload(
    lane: &crate::records::FeatureInputLane,
    histories: &[crate::records::FeatureHistory],
    beside: &[crate::records::FeatureInputLane],
    renames: &[patch::FeatureInputRename],
    ctx: &DecodeContext<'_>,
    linear: cadmpeg_ir::scalar::PositiveLength,
) -> Result<Vec<u8>, CodecError> {
    const MARKER: &[u8] = &[0xff, 0xff, 0x1f, 0x00, 0x03];
    let expected_classes =
        crate::resolved_features::names::class_declarations(&lane.native_payload, &lane.id)?;
    if lane.classes != expected_classes {
        return Err(CodecError::NotImplemented(format!(
            "feature-input lane {} has edited class declarations",
            lane.id
        )));
    }
    // Every field of an object-name record, the value included, states the
    // payload bytes at `offset`.
    let expected_names =
        crate::resolved_features::names::object_names(ctx, &lane.native_payload, &lane.id)?;
    if lane.names.len() != expected_names.len()
        || lane
            .names
            .iter()
            .zip(&expected_names)
            .any(|(actual, expected)| {
                actual.id != expected.id
                    || actual.parent != expected.parent
                    || actual.ordinal != expected.ordinal
                    || actual.offset != expected.offset
                    || actual.object_id != expected.object_id
            })
    {
        return Err(CodecError::NotImplemented(format!(
            "feature-input lane {} has edited object-name structure",
            lane.id
        )));
    }
    if let Some((index, actual, expected)) =
        lane.names.iter().zip(&expected_names).enumerate().find_map(
            |(index, (actual, expected))| {
                (actual.value != expected.value).then_some((index, actual, expected))
            },
        )
    {
        return Err(CodecError::malformed(format_args!(
            "feature-input name value does not match its native payload: lane {} name {index} states {:?}, its payload states {:?}",
            lane.id, actual.value, expected.value
        )));
    }
    let mut expected_lane = lane.clone();
    // Reconstruct marker identities from bytes before binding history ownership.
    // Cloning the supplied markers would make the comparison below circular.
    expected_lane.sketch_entities = crate::resolved_features::markers::admit_sketch_input_entities(
        &lane.native_payload,
        &lane.id,
    )?;
    expected_lane.scalars = crate::resolved_features::scalars::named_scalars(
        &lane.native_payload,
        &lane.id,
        &lane.names,
    )?;
    crate::resolved_features::parameter_classes::recover_lane_real_cells(&mut expected_lane);
    expected_lane.relation_bindings = crate::resolved_features::markers::relation_bindings(
        &lane.id,
        &lane.classes,
        &expected_lane.scalars,
        &[],
    )?;
    expected_lane.references = crate::resolved_features::markers::reference_cells(
        &expected_lane.scalars,
        &expected_lane.classes,
    )?;
    crate::resolved_features::bindings::bind_scalar_operands_beside(
        ctx,
        histories,
        std::slice::from_mut(&mut expected_lane),
        beside,
        linear,
    )?;
    if !crate::resolved_features::scalars::scalar_indices_match(
        &lane.scalars,
        &expected_lane.scalars,
    ) {
        return Err(CodecError::NotImplemented(format!(
            "feature-input lane {} has edited named scalars",
            lane.id
        )));
    }
    if lane.relation_bindings != expected_lane.relation_bindings {
        return Err(CodecError::NotImplemented(format!(
            "feature-input lane {} has edited relation bindings",
            lane.id
        )));
    }
    if lane.relation_instances != expected_lane.relation_instances {
        return Err(CodecError::NotImplemented(format!(
            "feature-input lane {} has edited relation instances",
            lane.id
        )));
    }
    if lane.references != expected_lane.references {
        return Err(CodecError::NotImplemented(format!(
            "feature-input lane {} has edited reference cells",
            lane.id
        )));
    }
    if lane.sketch_entities.len() != expected_lane.sketch_entities.len() {
        return Err(CodecError::NotImplemented(format!(
            "feature-input lane {} has edited marker membership",
            lane.id
        )));
    }
    for (entity, expected_entity) in lane
        .sketch_entities
        .iter()
        .zip(&expected_lane.sketch_entities)
    {
        if entity.id() != expected_entity.id()
            || entity.parent() != expected_entity.parent()
            || entity.ordinal() != expected_entity.ordinal()
            || entity.offset() != expected_entity.offset()
            || entity.object_index() != expected_entity.object_index()
            || entity.local_id() != expected_entity.local_id()
            || entity.feature_ref != expected_entity.feature_ref
            || entity.links != expected_entity.links
        {
            return Err(CodecError::malformed(format_args!(
                "feature-input lane {} has inconsistent marker identity or ownership",
                lane.id
            )));
        }
    }
    let mut payload = lane.native_payload.clone();
    let mut scanned = None;
    for (entity, expected_entity) in lane
        .sketch_entities
        .iter()
        .zip(&expected_lane.sketch_entities)
    {
        // All decoder-supported layouts can replay an unchanged marker. Writing
        // current-family offsets into legacy markers would alter unrelated bytes.
        if !marker_fields_edited(entity, expected_entity) {
            continue;
        }
        entity
            .validate_against_payload(&lane.native_payload)
            .map_err(|error| {
                CodecError::malformed(format_args!(
                    "feature-input lane {} entity {}: {error}",
                    lane.id,
                    entity.id()
                ))
            })?;
        let offset = usize::try_from(entity.offset()).map_err(|_| {
            CodecError::Malformed("feature-input offset exceeds address space".into())
        })?;
        let marker_end = offset
            .checked_add(MARKER.len())
            .ok_or_else(|| CodecError::Malformed("feature-input offset overflow".into()))?;
        if payload.get(offset..marker_end) != Some(MARKER) {
            return Err(CodecError::NotImplemented(
                "editing this feature-input marker layout is not implemented".into(),
            ));
        }
        let field_start = offset
            .checked_add(17)
            .ok_or_else(|| CodecError::Malformed("feature-input offset overflow".into()))?;
        let field_end = offset
            .checked_add(21)
            .ok_or_else(|| CodecError::Malformed("feature-input offset overflow".into()))?;
        let field = payload.get_mut(field_start..field_end).ok_or_else(|| {
            CodecError::Malformed("feature-input type field exceeds retained payload".into())
        })?;
        let code = entity.kind().native_code().to_le_bytes();
        // The scanned kind of a marker is not always the kind whose code is
        // stored (the scan's code-to-kind reading is not `native_code`'s
        // inverse), and decode reclassifies some markers from their
        // neighbourhood (`bindings.rs`), only ever into `Point` or
        // `LineOrCircle`. Where the marker's kind is the scanned one or such a
        // reclassification, the payload keeps its own code. A marker's kind is
        // not edited by any writer path, so this reads no edit as unchanged.
        if field != code {
            let scanned = match &mut scanned {
                Some(scanned) => scanned,
                slot @ None => slot.insert(
                    crate::resolved_features::markers::admit_sketch_input_entities(
                        &lane.native_payload,
                        &lane.id,
                    )?,
                ),
            };
            let code_retained = scanned.iter().any(|read| {
                use crate::records::SketchInputKind::{LineOrCircle, Point};
                read.offset() == entity.offset()
                    && (read.kind() == entity.kind()
                        || matches!(entity.kind(), Point | LineOrCircle))
            });
            if !code_retained {
                field.copy_from_slice(&code);
            }
        }
        if let Some(value) = entity.state_value {
            let state_start = offset
                .checked_add(48)
                .ok_or_else(|| CodecError::Malformed("feature-input offset overflow".into()))?;
            let state_end = state_start
                .checked_add(8)
                .ok_or_else(|| CodecError::Malformed("feature-input offset overflow".into()))?;
            let state = payload.get_mut(state_start..state_end).ok_or_else(|| {
                CodecError::Malformed("feature-input state field exceeds retained payload".into())
            })?;
            state.copy_from_slice(&value.get().to_le_bytes());
        }
        if let Some(coordinates) = entity.coordinates_m {
            let Some(stored) =
                crate::resolved_features::markers::marker_coordinates(&lane.native_payload, offset)
            else {
                return Err(CodecError::NotImplemented(
                    "feature-input marker does not carry editable coordinate fields".into(),
                ));
            };
            // Unchanged coordinates stay as stored, wherever the layout keeps
            // them. A change is written at +66 and +74, and only to a layout
            // that keeps its pair there.
            if stored == coordinates {
                continue;
            }
            let at_66 = (
                cadmpeg_core::decode::View::f64_le_at(&lane.native_payload, offset + 66),
                cadmpeg_core::decode::View::f64_le_at(&lane.native_payload, offset + 74),
            );
            if at_66 != (Some(stored[0]), Some(stored[1])) {
                return Err(CodecError::NotImplemented(format!(
                    "feature-input lane {} edits the coordinates of sketch marker {}, whose layout keeps them elsewhere",
                    lane.id,
                    entity.id()
                )));
            }
            for (relative, value) in [(66usize, coordinates[0]), (74, coordinates[1])] {
                let start = offset.checked_add(relative).ok_or_else(|| {
                    CodecError::Malformed("feature-input coordinate offset overflow".into())
                })?;
                let end = start.checked_add(8).ok_or_else(|| {
                    CodecError::Malformed("feature-input coordinate offset overflow".into())
                })?;
                payload
                    .get_mut(start..end)
                    .ok_or_else(|| {
                        CodecError::Malformed(
                            "feature-input coordinate field exceeds retained payload".into(),
                        )
                    })?
                    .copy_from_slice(&value.to_le_bytes());
            }
        }
    }
    let mut payload = payload.into_inner();
    splice_renamed_names(lane, &mut payload, renames)?;
    Ok(payload)
}

/// Writes each of `renames` that names an object of `lane` into `payload`,
/// the lane's payload.
fn splice_renamed_names(
    lane: &crate::records::FeatureInputLane,
    payload: &mut Vec<u8>,
    renames: &[patch::FeatureInputRename],
) -> Result<(), CodecError> {
    let mut lane_renames = renames
        .iter()
        .filter(|rename| rename.lane == lane.id)
        .map(|rename| {
            let name = lane.names.get(rename.name_index).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "feature-input lane {} has no object name {}",
                    lane.id, rename.name_index
                ))
            })?;
            Ok((name, rename))
        })
        .collect::<Result<Vec<_>, CodecError>>()?;
    // Descending offset order: a spliced name changes the length of the payload
    // after it, and every remaining name sits before the one just written.
    lane_renames.sort_by_key(|(name, _)| std::cmp::Reverse(name.offset));
    let name_marker = crate::resolved_features::names::name_marker(&lane.native_payload);
    for (name, rename) in lane_renames {
        let utf16 = rename.value.as_str().encode_utf16().collect::<Vec<_>>();
        let length = u8::try_from(utf16.len()).map_err(|_| {
            CodecError::NotImplemented("feature-input object name exceeds 255 UTF-16 units".into())
        })?;
        let start = usize::try_from(name.offset).map_err(|_| {
            CodecError::Malformed("feature-input name offset exceeds address space".into())
        })?;
        let end = start
            .checked_add(6 + name.value.encode_utf16().count() * 2)
            .ok_or_else(|| CodecError::Malformed("feature-input name range overflow".into()))?;
        if payload.get(start..start + name_marker.len()) != Some(name_marker.as_slice()) {
            return Err(CodecError::Malformed(
                "feature-input name marker does not match retained payload".into(),
            ));
        }
        let mut replacement = name_marker.to_vec();
        replacement.push(length);
        for unit in utf16 {
            replacement.extend_from_slice(&unit.to_le_bytes());
        }
        payload.splice(start..end, replacement);
    }
    Ok(())
}

/// Whether `entity` states a field the lane writer writes differently from
/// the marker read from the payload. Decode reclassifies some markers into
/// `Point` or `LineOrCircle` from their neighbourhood; the payload keeps its
/// own code for them.
fn marker_fields_edited(
    entity: &crate::records::SketchInputEntity,
    admitted: &crate::records::SketchInputEntity,
) -> bool {
    use crate::records::SketchInputKind::{LineOrCircle, Point};
    entity.state_value != admitted.state_value
        || entity.coordinates_m != admitted.coordinates_m
        || (entity.kind() != admitted.kind() && !matches!(entity.kind(), Point | LineOrCircle))
}

/// The record position a `sldprt:metadata:*` identifier carries: the ordinal of
/// the section the record was read from and its byte offset inside that
/// section's payload.
fn metadata_source_position(id: &str) -> Option<(u64, u64)> {
    let (section, offset) = id.rsplit_once('#')?.1.split_once(':')?;
    Some((section.parse().ok()?, offset.parse().ok()?))
}

const BOUNDING_ENVELOPE_TOKEN: &[u8] = b"moBBoxCenterData_c";
const DEFAULT_REFERENCE_PLANE_TOKEN: &[u8] = b"moDefaultRefPlnData_c";
const TRANSFORMED_REFERENCE_PLANE_TOKEN: &[u8] = b"moTransRefPlaneData_c";
const PART_RECORD_TOKEN: &[u8] = b"moPart_c";
const UNIT_NAME_TOKEN: &[u8] = b"moLengthUserUnits_c";

/// One `SWObjects` metadata attribute admitted for writing. Its values have
/// the shape the record states, and each length, multiplied into source
/// units, is finite. Both metadata writers take their bytes from here.
enum MetadataRecord {
    /// Four envelope lengths in source units.
    BoundingEnvelope([f64; 4]),
    /// The plane origin in source units and its six unitless frame values.
    DefaultReferencePlane { origin: [f64; 3], frame: [f64; 6] },
    /// Stored center, upper and lower corners, and radius in source units.
    TransformedReferenceEnclosure {
        center: [f64; 3],
        upper: [f64; 3],
        lower: [f64; 3],
        radius: f64,
    },
    PartRecord {
        first_word: u32,
        trailing_word: Option<u32>,
    },
    /// Source linear unit code.
    SourceLinearUnitCode(i64),
    /// A non-empty UTF-16 unit name and its byte length.
    SourceLinearUnitName {
        units: Vec<u16>,
        byte_len: u8,
        /// The `export:value.unwritable` entry when the name was cut.
        cut: Option<String>,
    },
}

impl MetadataRecord {
    /// Admit one metadata attribute, or say why it has no record.
    ///
    /// The values' shape is checked first. `retained` then receives the
    /// record's `SWObjects` token, and the values are admitted after it
    /// returns; its refusal is [`Unwritten::RetainedMismatch`].
    fn project(
        attribute: &cadmpeg_ir::attributes::SourceAttribute,
        length_scale: f64,
        retained: impl FnOnce(&'static [u8]) -> Result<(), CodecError>,
    ) -> Result<Self, Unwritten> {
        use cadmpeg_ir::attributes::AttributeValue;

        let invalid = Unwritten::Unrepresentable;
        let retained = |token| retained(token).map_err(|_| Unwritten::RetainedMismatch);
        let values = attribute.values.as_slice();
        Ok(match attribute.name.as_str() {
            "bounding_envelope" => {
                let [Some(AttributeValue::Vector(values))] = values else {
                    return Err(invalid);
                };
                let values = ratios::<4>(values).ok_or(invalid)?;
                retained(BOUNDING_ENVELOPE_TOKEN)?;
                Self::BoundingEnvelope(scaled(values, length_scale).ok_or(invalid)?)
            }
            "default_reference_plane" => {
                let [Some(AttributeValue::Vector(origin)), Some(AttributeValue::Vector(frame))] =
                    values
                else {
                    return Err(invalid);
                };
                let (Some(origin), Some(frame)) = (ratios::<3>(origin), ratios(frame)) else {
                    return Err(invalid);
                };
                retained(DEFAULT_REFERENCE_PLANE_TOKEN)?;
                let origin = scaled(origin, length_scale).ok_or(invalid)?;
                Self::DefaultReferencePlane { origin, frame }
            }
            "transformed_reference_enclosure" => {
                let [Some(AttributeValue::Vector(center)), Some(AttributeValue::Vector(upper)), Some(AttributeValue::Vector(lower)), Some(AttributeValue::Float(radius))] =
                    values
                else {
                    return Err(invalid);
                };
                let (Some(center), Some(upper), Some(lower), Some([radius])) = (
                    ratios::<3>(center).and_then(|v| scaled(v, length_scale)),
                    ratios::<3>(upper).and_then(|v| scaled(v, length_scale)),
                    ratios::<3>(lower).and_then(|v| scaled(v, length_scale)),
                    scaled([radius.get()], length_scale),
                ) else {
                    return Err(invalid);
                };
                let values = [
                    center[0], center[1], center[2], upper[0], upper[1], upper[2], lower[0],
                    lower[1], lower[2], radius,
                ];
                if !crate::metadata::valid_transformed_enclosure(&values) {
                    return Err(invalid);
                }
                retained(TRANSFORMED_REFERENCE_PLANE_TOKEN)?;
                Self::TransformedReferenceEnclosure {
                    center,
                    upper,
                    lower,
                    radius,
                }
            }
            "part_record" => {
                retained(PART_RECORD_TOKEN)?;
                let (first, trailing) = match values {
                    [Some(AttributeValue::Integer(first))] => (*first, None),
                    [Some(AttributeValue::Integer(first)), Some(AttributeValue::Integer(last))] => {
                        (*first, Some(*last))
                    }
                    _ => return Err(invalid),
                };
                Self::PartRecord {
                    first_word: u32::try_from(first).map_err(|_| Unwritten::TooWide)?,
                    trailing_word: trailing
                        .map(u32::try_from)
                        .transpose()
                        .map_err(|_| Unwritten::TooWide)?,
                }
            }
            // No serializer owns the version-specific manager fields or
            // their scalar roles, so the record is neither edited nor
            // generated.
            "configuration_manager" => return Err(Unwritten::NoSerializer),
            "source_linear_unit_code" => {
                let [Some(AttributeValue::Integer(code))] = values else {
                    return Err(invalid);
                };
                Self::SourceLinearUnitCode(*code)
            }
            "source_linear_unit_name" => {
                let [Some(AttributeValue::String(name))] = values else {
                    return Err(invalid);
                };
                retained(UNIT_NAME_TOKEN)?;
                let fitted = UNIT_NAME.fit(name);
                if fitted.units == 0 {
                    return Err(invalid);
                }
                let units = fitted.text.encode_utf16().collect::<Vec<_>>();
                // The resident u16 vector occupies two bytes per unit.
                let byte_len = u8::try_from(units.len() * 2).map_err(|_| Unwritten::TooWide)?;
                Self::SourceLinearUnitName {
                    units,
                    byte_len,
                    cut: fitted.unwritable_entry(attribute.id.as_str()),
                }
            }
            _ => return Err(Unwritten::UnknownName),
        })
    }
}

/// `N` unitless values, or `None` for another count.
fn ratios<const N: usize>(values: &[FiniteReal]) -> Option<[f64; N]> {
    let values: &[FiniteReal; N] = values.try_into().ok()?;
    Some(values.map(FiniteReal::get))
}

/// Each value multiplied by `scale`, or `None` when a product is not finite.
fn scaled<const N: usize>(values: [f64; N], scale: f64) -> Option<[f64; N]> {
    let products = values.map(|value| value * scale);
    products
        .iter()
        .all(|product| product.is_finite())
        .then_some(products)
}

/// Why no metadata record can hold `attribute`, judged from the attribute
/// alone: a null at some position, or a target other than the document.
fn unwritable(attribute: &cadmpeg_ir::attributes::SourceAttribute) -> Option<Unwritten> {
    if attribute.values.iter().any(Option::is_none) {
        Some(Unwritten::NoValue)
    } else if attribute.target.entity != cadmpeg_ir::attributes::AttributeTarget::Document {
        Some(Unwritten::EntityTarget)
    } else {
        None
    }
}

/// This codec's document attributes, ordered by source payload position.
///
/// Arena order is by identifier name; writing that order would move every
/// record and rename attributes minted from byte offsets.
fn metadata_attributes(ir: &CadIr) -> Vec<&cadmpeg_ir::attributes::SourceAttribute> {
    let mut positioned = Vec::new();
    for attribute in &ir.model.attributes {
        if attribute.id.as_str().starts_with("sldprt:")
            && !attribute.id.as_str().starts_with("sldprt:xt:")
            && !crate::metadata::is_saved_property_attribute(attribute)
        {
            let position = metadata_source_position(attribute.id.as_str());
            positioned.push(((position.is_none(), position), attribute));
        }
    }
    positioned.sort_by_key(|left| left.0);
    positioned
        .into_iter()
        .map(|(_, attribute)| attribute)
        .collect()
}

/// The generated `SWObjects` metadata records and the `Units` member.
///
/// With `retained_swobjects` the retained section holds every record but the
/// unit code, replayed or patched in place, so only the unit code is
/// generated. An attribute already in `unwritten` is not generated.
fn metadata_payloads(
    ir: &CadIr,
    length_scale: f64,
    retained_swobjects: bool,
    unwritten: &mut UnwrittenAttributes,
    cut: &mut Vec<String>,
) -> (Vec<u8>, Option<Vec<u8>>) {
    let mut objects = Vec::new();
    let mut unit_code = None;
    for attribute in metadata_attributes(ir) {
        let id = attribute.id.as_str();
        if (retained_swobjects && attribute.name != "source_linear_unit_code")
            || unwritten.contains(id)
        {
            continue;
        }
        if let Some(reason) = unwritable(attribute) {
            unwritten.record(id, reason, Held::Nothing);
            continue;
        }
        match MetadataRecord::project(attribute, length_scale, |_| Ok(())) {
            Ok(MetadataRecord::BoundingEnvelope(values)) => {
                objects.extend_from_slice(BOUNDING_ENVELOPE_TOKEN);
                objects.extend_from_slice(&1u32.to_le_bytes());
                for value in values {
                    objects.extend_from_slice(&value.to_le_bytes());
                }
            }
            Ok(MetadataRecord::DefaultReferencePlane { origin, frame }) => {
                objects.extend_from_slice(DEFAULT_REFERENCE_PLANE_TOKEN);
                for value in origin.into_iter().chain(frame) {
                    objects.extend_from_slice(&value.to_le_bytes());
                }
            }
            // The enclosure's opaque serializer prologue and the Part root
            // serializer exist only as retained bytes.
            Ok(
                MetadataRecord::TransformedReferenceEnclosure { .. }
                | MetadataRecord::PartRecord { .. },
            ) => unwritten.record(id, Unwritten::NoSerializer, Held::Nothing),
            Ok(MetadataRecord::SourceLinearUnitCode(code)) => unit_code = Some(code),
            Ok(MetadataRecord::SourceLinearUnitName {
                units,
                byte_len,
                cut: name_cut,
            }) => {
                cut.extend(name_cut);
                objects.extend_from_slice(UNIT_NAME_TOKEN);
                objects.extend_from_slice(&[0xff, 0xfe, 0xff, byte_len]);
                objects.extend(units.into_iter().flat_map(u16::to_le_bytes));
            }
            Err(reason) => unwritten.record(id, reason, Held::Nothing),
        }
    }
    let units = unit_code.map(|code| {
        format!("<Metadata><Property Name=\"SW_UnitsLinear\" Value=\"{code}\"/></Metadata>")
            .into_bytes()
    });
    (objects, units)
}

pub(crate) fn swobjects_local_sha256(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<String, CodecError> {
    let mut attributes = metadata_attributes(ir);
    attributes.retain(|attribute| attribute.name != "source_linear_unit_code");
    let views = (attributes, materials::swobjects_materials(ir).digest_view());
    Ok(cadmpeg_ir::hash::canonical_json_sha256(ctx, &views)?)
}

pub(crate) fn swobjects_material_local_sha256(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<String, CodecError> {
    let materials = materials::swobjects_materials(ir).digest_view();
    Ok(cadmpeg_ir::hash::canonical_json_sha256(ctx, &materials)?)
}

pub(crate) fn swobjects_metadata_identity_local_sha256(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<String, CodecError> {
    let identities = metadata_attributes(ir)
        .into_iter()
        .filter(|attribute| attribute.name != "source_linear_unit_code")
        .map(|attribute| (&attribute.id, attribute.name.as_str()))
        .collect::<Vec<_>>();
    Ok(cadmpeg_ir::hash::canonical_json_sha256(ctx, &identities)?)
}

/// The member that holds the display-list table.
const DISPLAY_LISTS: &str = "Contents/DisplayLists";

type RetainedDisplaySections = Vec<(String, Vec<u8>)>;

/// The stored display members, where the document's tessellations and
/// appearances are the decoded source's and each tessellation names one
/// member of the source. `None` otherwise: the writer generates the display.
fn retained_display_sections(
    ir: &CadIr,
    baseline: Option<&cadmpeg_ir::codec::Decoded>,
    scan: Option<&crate::container::ContainerScan<'_>>,
) -> Option<RetainedDisplaySections> {
    let (Some(baseline), Some(scan)) = (baseline, scan) else {
        return None;
    };
    if ir.model.tessellations.iter().any(|mesh| {
        matches!(
            mesh.of,
            cadmpeg_ir::tessellation::Meshed::Presentation { .. }
        )
    }) {
        return None;
    }
    let mut original = baseline.ir.model.tessellations.iter().collect::<Vec<_>>();
    let mut current = ir.model.tessellations.iter().collect::<Vec<_>>();
    original.sort_by(|left, right| left.id.cmp(&right.id));
    current.sort_by(|left, right| left.id.cmp(&right.id));
    if original != current
        || baseline.ir.model.appearances != ir.model.appearances
        || baseline.ir.model.appearance_bindings != ir.model.appearance_bindings
    {
        return None;
    }
    let mut names = HashSet::new();
    let mut result = Vec::new();
    for mesh in original {
        let provenance = baseline
            .source_fidelity
            .annotations
            .provenance
            .get(mesh.id.as_str())?;
        let name = provenance.stream();
        if !names.insert(name.to_owned()) {
            continue;
        }
        let mut sources = scan.sections().filter(|source| source.name() == Some(name));
        let (Some(source), None) = (sources.next(), sources.next()) else {
            return None;
        };
        result.push((name.to_owned(), source.payload().to_vec()));
    }
    Some(result)
}

fn retained_history_sections<'a>(
    baseline: &'a RetainedSource,
    scan: &crate::container::ContainerScan<'_>,
) -> Result<Vec<crate::history::write::keywords::RetainedHistory<'a>>, CodecError> {
    // Compare the same source-only decode stage that supplied the caller's
    // native records. In particular, decoding infers configuration source
    // indices from the active partition after parsing the Keywords XML.
    let Some(native) = &baseline.native else {
        return Ok(Vec::new());
    };
    let annotations = &baseline.decoded.source_fidelity.annotations;
    native
        .feature_histories
        .iter()
        .map(|history| {
            let provenance = annotations
                .provenance
                .get(history.id.as_str())
                .ok_or_else(|| {
                    CodecError::Malformed("reparsed SLDPRT history has no source owner".into())
                })?;
            let name = provenance.stream();
            let mut sources = scan.sections().filter(|source| source.name() == Some(name));
            let source = sources.next().ok_or_else(|| {
                CodecError::NotImplemented("SLDPRT history requires a named retained member".into())
            })?;
            if sources.next().is_some() {
                return Err(CodecError::NotImplemented(
                    "SLDPRT history has ambiguous retained member identity".into(),
                ));
            }
            Ok((history, name.to_owned(), source.payload().to_vec()))
        })
        .collect()
}

/// Validate the history feature graph.
///
/// A history feature is identified by its record and, in the `KeyWords`
/// stream, by its element tag and `id`. One `id` can name elements of
/// different tags.
pub(crate) fn validate_feature_graph(
    features: &[crate::records::Feature],
) -> Result<(), CodecError> {
    let mut tagged_sources = HashSet::new();
    let mut by_source = HashMap::new();
    for feature in features {
        if let Some(id) = feature.object_identity() {
            if !tagged_sources.insert((feature.xml_tag.as_str(), id)) {
                return Err(CodecError::Malformed("duplicate feature source id".into()));
            }
            by_source
                .entry(id)
                .and_modify(|unique: &mut Option<&crate::records::Feature>| *unique = None)
                .or_insert(Some(feature));
        }
    }
    let mut by_record = HashMap::new();
    for feature in features {
        by_record.insert(feature.id.as_str(), feature);
    }
    if by_record.len() != features.len() {
        return Err(CodecError::Malformed("duplicate feature record id".into()));
    }
    for feature in features {
        let mut seen = HashSet::new();
        let mut parent = feature.tree_parent.as_ref();
        while let Some(link) = parent {
            let node = match link.record_id() {
                Some(id) => by_record.get(id).copied().ok_or_else(|| {
                    CodecError::Malformed("feature references missing tree parent".into())
                })?,
                None => {
                    let source = link.source_id().ok_or_else(|| {
                        CodecError::Malformed("feature references missing parent".into())
                    })?;
                    // The reserved marker names no object, so no chain runs through it.
                    if source == crate::records::FeatureSource::Reserved {
                        break;
                    }
                    match by_source.get(&source) {
                        Some(Some(node)) => *node,
                        Some(None) => {
                            return Err(CodecError::Malformed(
                                "feature parent source id names more than one feature".into(),
                            ));
                        }
                        None => {
                            return Err(CodecError::Malformed(
                                "feature references missing parent".into(),
                            ));
                        }
                    }
                }
            };
            if !seen.insert(node.id.as_str()) {
                return Err(CodecError::Malformed("feature tree cycle".into()));
            }
            parent = node.tree_parent.as_ref();
        }
    }
    Ok(())
}

/// The display-list member, and the meshes whose auxiliary channels it does
/// not hold.
fn tessellation_payload(
    ir: &CadIr,
    length_scale: f64,
) -> Result<(Vec<u8>, Vec<String>), CodecError> {
    type AuxiliaryWriter = fn(&mut Vec<u8>, &[u32]) -> Result<(), CodecError>;
    let meshes = ir
        .model
        .tessellations
        .iter()
        .filter(|mesh| {
            !matches!(
                mesh.of,
                cadmpeg_ir::tessellation::Meshed::Presentation { .. }
            )
        })
        .map(sequential_tessellation)
        .collect::<Result<Vec<_>, _>>()?;
    let mut omitted = Vec::new();
    let mut out = b"uoTempBodyTessData_c".to_vec();
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(b"uoTempFaceTessData_c");
    let (triangle_count, strip_count) = match meshes.first() {
        Some(mesh) => (
            u32::try_from(mesh.triangle_count()).map_err(|_| {
                CodecError::NotImplemented("tessellation triangle count overflow".into())
            })?,
            u32::try_from(mesh.strip_lengths().len()).map_err(|_| {
                CodecError::NotImplemented("tessellation strip count overflow".into())
            })?,
        ),
        None => (0, 0),
    };
    out.extend_from_slice(&triangle_count.to_le_bytes());
    out.extend_from_slice(&strip_count.to_le_bytes());
    for mesh in &meshes {
        let strips = mesh
            .strip_lengths()
            .iter()
            .flat_map(|run| run.to_le_bytes())
            .collect::<Vec<_>>();
        descriptor(&mut out, 4, 8, 2, mesh.strip_lengths().len(), &strips)?;
        let mut positions = Vec::with_capacity(mesh.vertex_count() * 12);
        for point in mesh.vertices() {
            for value in [point.x, point.y, point.z] {
                positions.extend_from_slice(
                    &tessellation_f32(value * length_scale, "position")?.to_le_bytes(),
                );
            }
        }
        descriptor(&mut out, 12, 100, 2, mesh.vertex_count(), &positions)?;
        let mut normals = Vec::with_capacity(mesh.vertex_normals().len() * 12);
        for normal in mesh.vertex_normals() {
            for value in [normal.x, normal.y, normal.z] {
                normals.extend_from_slice(&tessellation_f32(value, "normal")?.to_le_bytes());
            }
        }
        descriptor(&mut out, 12, 100, 2, mesh.vertex_normals().len(), &normals)?;
        // `has_core_tessellation_channels` matches at least three channels, so
        // the remainder after the core three is the complete auxiliary run.
        // The display-list table carries exactly three auxiliary channels; a
        // run of another shape is left out whole and the table's defaults are
        // written.
        let auxiliary_start = usize::from(has_core_tessellation_channels(mesh.channels())) * 3;
        let auxiliary = &mesh.channels()[auxiliary_start..];
        let strip_lengths = mesh
            .strip_lengths()
            .iter()
            .map(|run| usize::try_from(*run))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| CodecError::Malformed("tessellation strip length overflow".into()))?;
        let auxiliary = if auxiliary.is_empty()
            || crate::tessellation::auxiliary_channels_are_consistent(&strip_lengths, auxiliary)
        {
            auxiliary
        } else {
            omitted.push(mesh.id.as_str().to_owned());
            &[]
        };
        for channel in auxiliary {
            let Some(kind) = channel
                .kind()
                .strip_prefix("sldprt:")
                .and_then(|text| text.parse().ok())
            else {
                return Err(CodecError::Malformed(
                    "auxiliary tessellation channel kind is not this codec's".into(),
                ));
            };
            let Some(flags) = channel.flags() else {
                return Err(CodecError::Malformed(
                    "auxiliary tessellation channel states no flag word".into(),
                ));
            };
            descriptor(
                &mut out,
                channel.item_size(),
                kind,
                flags,
                index_from_u32(channel.count()),
                channel.data(),
            )?;
        }
        let list_c = mesh
            .strip_lengths()
            .iter()
            .map(|run| {
                run.checked_mul(2)
                    .and_then(|value| value.checked_sub(2))
                    .ok_or_else(|| {
                        CodecError::NotImplemented(
                            "tessellation strip is too short or too large".into(),
                        )
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let append: [AuxiliaryWriter; 3] = [
            |out, _| descriptor(out, 4, 8, 2, 0, &[]),
            |out, list_c| {
                let data = list_c
                    .iter()
                    .flat_map(|value| value.to_le_bytes())
                    .collect::<Vec<_>>();
                descriptor(out, 4, 8, 2, list_c.len(), &data)
            },
            |out, _| descriptor(out, 1, 8, 2, 0, &[]),
        ];
        // The run is empty or the exact three the table carries, so the
        // synthesized defaults fill in only for a mesh that states none.
        for append in append.iter().skip(auxiliary.len()) {
            append(&mut out, &list_c)?;
        }
    }
    Ok((out, omitted))
}

fn has_core_tessellation_channels(
    channels: &[cadmpeg_ir::tessellation::TessellationChannel],
) -> bool {
    matches!(channels, [strips, positions, normals, ..]
        if (strips.item_size(), strips.kind()) == (4, "sldprt:8")
            && (positions.item_size(), positions.kind()) == (12, "sldprt:100")
            && (normals.item_size(), normals.kind()) == (12, "sldprt:100"))
}

fn sequential_tessellation(
    mesh: &cadmpeg_ir::tessellation::Tessellation,
) -> Result<cadmpeg_ir::tessellation::Tessellation, CodecError> {
    if matches!(
        mesh.mesh(),
        cadmpeg_ir::tessellation::TessellationMesh::Strips { .. }
            | cadmpeg_ir::tessellation::TessellationMesh::ShadedStrips { .. }
    ) {
        return Ok(mesh.clone());
    }
    let source_vertices = mesh.vertices();
    let source_normals = mesh.vertex_normals();
    let corner_normals = mesh.per_corner_normals();
    let triangles = mesh.triangles();
    let indices = triangles
        .iter()
        .flat_map(|triangle| triangle.iter().copied())
        .map(|index| {
            usize::try_from(index)
                .map_err(|_| CodecError::Malformed("tessellation index is out of bounds".into()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let positions = indices
        .iter()
        .map(|index| source_vertices[*index])
        .collect::<Vec<_>>();
    let normals = if corner_normals.is_empty() {
        if source_normals.is_empty() {
            Vec::new()
        } else {
            indices
                .iter()
                .map(|index| source_normals[*index])
                .collect::<Vec<_>>()
        }
    } else {
        corner_normals
    };
    let mut channels = Vec::new();
    for channel in mesh.channels() {
        if usize::try_from(channel.count()).ok() != Some(source_vertices.len()) {
            channels.push(channel.clone());
            continue;
        }
        let item_size = usize::try_from(channel.item_size())
            .map_err(|_| CodecError::Malformed("tessellation channel item size overflow".into()))?;
        let data = indices
            .iter()
            .flat_map(|index| {
                let start = index * item_size;
                channel.data()[start..start + item_size].iter().copied()
            })
            .collect();
        channels.push(
            cadmpeg_ir::tessellation::TessellationChannel::new(
                channel.addressing().clone(),
                channel.item_size(),
                channel
                    .kind()
                    .to_owned()
                    .try_into()
                    .map_err(|error: &str| CodecError::Malformed(error.into()))?,
                channel.flags(),
                data,
            )
            .map_err(|err| CodecError::Malformed(err.to_string()))?,
        );
    }
    // One triangle per strip: the SLDPRT display list states strips, so a
    // triangle list is written as three-vertex runs.
    let rows = if normals.is_empty() {
        strip_rows(&positions)?.map_or(
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices: Vec::new(),
                triangles: Vec::new(),
            },
            |strips| cadmpeg_ir::tessellation::TessellationMesh::Strips { strips },
        )
    } else {
        let shaded = positions
            .into_iter()
            .zip(normals)
            .map(|(position, normal)| cadmpeg_ir::tessellation::ShadedVertex { position, normal })
            .collect::<Vec<_>>();
        strip_rows(&shaded)?.map_or(
            cadmpeg_ir::tessellation::TessellationMesh::List {
                vertices: Vec::new(),
                triangles: Vec::new(),
            },
            |strips| cadmpeg_ir::tessellation::TessellationMesh::ShadedStrips { strips },
        )
    };
    // The display list holds no face grouping, texture or feature-edge
    // record; the export accounting charges each.
    mesh.clone()
        .with_triangle_groups(Vec::new())
        .and_then(|mesh| mesh.with_texture_assignments(Vec::new()))
        .and_then(|mesh| mesh.with_texture_coordinates(Vec::new()))
        .and_then(|mesh| mesh.with_feature_edges(Vec::new()))
        .and_then(|mesh| mesh.with_mesh(rows, channels))
        .map_err(|err| CodecError::Malformed(err.to_string()))
}

/// Cut a corner-expanded vertex run into one three-vertex strip per triangle.
fn strip_rows<V: Clone>(
    vertices: &[V],
) -> Result<Option<cadmpeg_ir::tessellation::Strips<V>>, CodecError> {
    let mut strips = Vec::with_capacity(vertices.len() / 3);
    for corners in vertices.chunks(3) {
        strips.push(
            cadmpeg_ir::tessellation::Strip::new(corners.to_vec()).ok_or_else(|| {
                CodecError::Malformed("tessellation triangle spans fewer than three corners".into())
            })?,
        );
    }
    Ok(cadmpeg_ir::tessellation::Strips::new(strips))
}

fn tessellation_f32(value: f64, role: &str) -> Result<f32, CodecError> {
    f32_from_f64(value).ok_or_else(|| {
        CodecError::malformed(format_args!("SLDPRT tessellation {role} exceeds f32 range"))
    })
}

fn descriptor(
    out: &mut Vec<u8>,
    item_size: u32,
    kind: u32,
    flags: u32,
    count: usize,
    data: &[u8],
) -> Result<(), CodecError> {
    let count = u32::try_from(count).map_err(|_| {
        CodecError::NotImplemented("SLDPRT display-list channel count exceeds u32".into())
    })?;
    out.extend_from_slice(&item_size.to_le_bytes());
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(data);
    Ok(())
}

/// The colour of each face that states one: its own colour, else that of its
/// first face appearance binding with a base colour.
pub(crate) fn face_colors(ir: &CadIr) -> HashMap<cadmpeg_ir::ids::FaceId, Color> {
    face_colors_and_unwritten_bindings(ir).0
}

/// The face colours, and the face appearance bindings the colours do not
/// hold: one whose appearance is missing or states no base colour, or whose
/// colour differs from one the face already states.
pub(super) fn face_colors_and_unwritten_bindings(
    ir: &CadIr,
) -> (HashMap<cadmpeg_ir::ids::FaceId, Color>, Vec<String>) {
    let appearances = ir
        .model
        .appearances
        .iter()
        .map(|appearance| (&appearance.id, appearance))
        .collect::<HashMap<_, _>>();
    let mut colors = ir
        .geometry
        .faces
        .iter()
        .filter_map(|face| face.color.map(|color| (face.id.clone(), color)))
        .collect::<HashMap<_, _>>();
    let mut unwritten = Vec::new();
    for binding in &ir.model.appearance_bindings {
        let AppearanceTarget::Face(face) = &binding.target.entity else {
            continue;
        };
        let Some(color) = appearances
            .get(&binding.appearance)
            .and_then(|appearance| appearance.base_color)
        else {
            unwritten.push(binding.id.as_str().to_owned());
            continue;
        };
        if *colors.entry(face.clone()).or_insert(color) != color {
            unwritten.push(binding.id.as_str().to_owned());
        }
    }
    (colors, unwritten)
}

pub(crate) fn block(payload: &[u8], section: &str, type_id: u32) -> Result<Vec<u8>, CodecError> {
    use flate2::write::DeflateEncoder;
    let mut encoder = DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(payload)?;
    let compressed = encoder.finish()?;
    let preamble: Vec<_> = section.bytes().map(|byte| byte.rotate_left(4)).collect();
    let mut out = MARKER.to_vec();
    out.extend_from_slice(&type_id.to_le_bytes());
    out.extend_from_slice(&crc32fast::hash(payload).to_le_bytes());
    let too_large = || CodecError::NotImplemented("SLDPRT block section is too large".into());
    out.extend_from_slice(
        &u32::try_from(compressed.len())
            .map_err(|_| too_large())?
            .to_le_bytes(),
    );
    out.extend_from_slice(
        &u32::try_from(payload.len())
            .map_err(|_| too_large())?
            .to_le_bytes(),
    );
    out.extend_from_slice(
        &u32::try_from(preamble.len())
            .map_err(|_| too_large())?
            .to_le_bytes(),
    );
    out.extend_from_slice(&preamble);
    out.extend_from_slice(&compressed);
    Ok(out)
}

#[cfg(test)]
mod nurbs_write_tests {
    use super::{pmi_local_sha256, PMI_LOCAL_DIGEST_ATTRIBUTE};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::hash::digest::Sha256Digest;
    use cadmpeg_ir::source_fidelity::CodecDigests;

    fn held(retained: bool, digests: &CodecDigests) -> super::reduce::HeldPmi<'_> {
        super::reduce::HeldPmi {
            retained,
            digests,
            histories: &[],
        }
    }

    #[test]
    fn pmi_without_its_baseline_is_dropped_and_named_and_an_edit_of_it_is_named() {
        let mut ir = CadIr::empty();
        ir.model.pmi.push(cadmpeg_ir::PmiAnnotation {
            unstated: None,
            id: cadmpeg_ir::ids::PmiId::mint("sldprt:model:pmi#A1").expect("identity grammar"),
            name: Some("datum A".into()),
            visible: None,
            targets: vec![cadmpeg_ir::PmiTarget::unresolved(
                cadmpeg_ir::codec_id!("sldprt"),
                cadmpeg_core::text::NonBlankString::new("F1").expect("nonempty source identity"),
            )
            .into()],
            definition: cadmpeg_ir::PmiDefinition::Datum {
                identification: cadmpeg_core::text::NonBlankString::new("A"),
            },
            native_ref: None,
            native_options: cadmpeg_ir::design::options::NativeOptions::new(),
            source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
        });
        let hash = pmi_local_sha256(&ir).expect("PMI baseline hash");
        let digests = CodecDigests::from([(
            cadmpeg_core::nonblank_const!(PMI_LOCAL_DIGEST_ATTRIBUTE),
            Sha256Digest::try_from(hash).expect("SHA-256 digest"),
        )]);
        assert!(
            super::reduce::unwritable_content(&mut ir, held(true, &digests))
                .expect("PMI digest")
                .is_empty()
        );
        assert_eq!(ir.model.pmi.len(), 1);

        let cadmpeg_ir::PmiDefinition::Datum { identification } =
            &mut ir.model.pmi.first_mut().expect("PMI annotation").definition
        else {
            panic!("datum definition");
        };
        *identification = cadmpeg_core::text::NonBlankString::new("B");
        let losses =
            super::reduce::unwritable_content(&mut ir, held(true, &digests)).expect("PMI digest");
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code.local_code(), "edit.dropped");
        assert!(losses[0].message.contains("sldprt:model:pmi#A1"));
        assert_eq!(ir.model.pmi.len(), 1);

        // Without the retained SWIFT block, no PMI is written.
        let mut unretained = ir.clone();
        let losses = super::reduce::unwritable_content(&mut unretained, held(false, &digests))
            .expect("PMI digest");
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code.local_code(), "writer.pmi-omitted");
        assert!(losses[0].message.contains("sldprt:model:pmi#A1"));
        assert!(unretained.model.pmi.is_empty());

        let losses = super::reduce::unwritable_content(&mut ir, held(true, &CodecDigests::new()))
            .expect("PMI digest");
        assert_eq!(losses.len(), 1);
        assert_eq!(losses[0].code.local_code(), "writer.pmi-omitted");
        assert!(losses[0].message.contains("sldprt:model:pmi#A1"));
        assert!(ir.model.pmi.is_empty());
    }
}

#[cfg(test)]
mod conversion_correction_tests {
    use super::tessellation_f32;

    #[test]
    fn tessellation_f32_refuses_a_value_above_f32_max_that_the_cast_rounded_down() {
        // A value a hair above `f32::MAX` rounded to `f32::MAX` under `as`; the
        // sum with `1.0` would not do, since `1.0` is below the spacing of
        // `f64` at that magnitude.
        let just_above = f64::from(f32::MAX) * (1.0 + 1e-10);
        assert!(just_above > f64::from(f32::MAX));
        assert!(tessellation_f32(just_above, "position").is_err());
        assert_eq!(
            tessellation_f32(f64::from(f32::MAX), "position").expect("exact maximum"),
            f32::MAX
        );
        assert!(tessellation_f32(f64::NAN, "position").is_err());
        assert!(tessellation_f32(f64::INFINITY, "position").is_err());
    }
}

#[cfg(test)]
pub(crate) mod tests;
