// SPDX-License-Identifier: Apache-2.0
//! Standalone transmit-file synthesis.
//!
//! The writer states the text preamble of `parasolid.md` §3.1 with
//! `FORMAT=binary`, then one neutral-binary transmit stream that holds every
//! body of the current product in one partition, and the ASSEMBLY, INSTANCE,
//! and TRANSFORM records of the model's occurrences. A region-free body that a
//! tessellation names is stated as a body of loopless MESH faces.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    without_faces_and_bodies, ArenaCoverage, ArenaDisposition, ArenaDispositions, EncodeInput,
    ExportBody,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, PcurveId};
use cadmpeg_ir::products::Presence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{MeshProperty, TessellationId};
use cadmpeg_parasolid::xt::encode::{
    mesh_bodies, part_structure, pcurve_kind, stated_tessellations, writable_model,
    write_transmit_stream_with_parts, CarrierFamily, EmitterProfile, MeshBodies,
    OccurrenceAssumption, OccurrenceOmission, OmissionReason, OpaqueOmission, PartStructure,
    RestatedBodyKind, SchemaDiscriminant,
};
use cadmpeg_parasolid::xt::file::{self, PreambleEntry};
use cadmpeg_parasolid::xt::stream::{read as read_transmit_header, TransmitForm};

use crate::loss::XtLossCode;

/// The output dialects this writer emits.
pub(crate) const TARGETS: &[TargetDescriptor] = &[TargetDescriptor {
    id: crate::dialect::registry_ids::XT_TRANSMIT_BINARY,
    aliases: &[],
}];

/// BODY and ASSEMBLY `res_size`.
const BODY_RESOLUTION_SIZE: f64 = 1000.0;

/// BODY and ASSEMBLY `res_linear`.
const BODY_LINEAR_RESOLUTION: f64 = 1.0e-8;

/// The emitter profile of the transmit stream: metre lengths.
fn emitter_profile() -> EmitterProfile<'static> {
    EmitterProfile {
        schema: SchemaDiscriminant::SchSw33103,
        length_scale: 0.001,
        body_resolution_size: BODY_RESOLUTION_SIZE,
        body_linear_resolution: BODY_LINEAR_RESOLUTION,
        first_use_marker: Some(0xff),
        terminator: None,
        refused_body_kinds: &[],
        color_attribute_family: "SDL/TYSA_COLOUR",
        color_attribute_code: 8001,
        inherited_face_colours: true,
        product_label: "XT",
        derived_seam_curve_prefix: None,
        line_edge_trims: true,
    }
}

/// The arenas a transmit file carries.
const COVERAGE: ArenaDispositions = {
    use ArenaDisposition::{Omitted, Reported, Written};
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
        curves: Written,
        subds: Omitted,
        pcurves: Written,
        procedural_surfaces: Written,
        procedural_curves: Written,
        assets: Omitted,
        product_definitions: Reported,
        occurrences: Reported,
        drawings: Omitted,
        tessellations: Reported,
        appearances: Omitted,
        appearance_bindings: Omitted,
        attributes: Omitted,
        pmi: Omitted,
        presentation_layers: Omitted,
        physical_materials: Omitted,
        mass_properties: Omitted,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Omitted,
        point_clouds: Omitted,
        design: cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Omitted),
        process: cadmpeg_ir::codec::write::ProcessArenaDispositions::uniform(Omitted),
    }
};

/// `ir` with every coedge keeping only its first parameter-space curve use,
/// because a FIN states one curve reference, and the kinds of the others.
fn without_extra_pcurve_uses(ir: Cow<'_, CadIr>) -> (Cow<'_, CadIr>, Vec<String>) {
    if ir
        .geometry
        .coedges
        .iter()
        .all(|coedge| coedge.pcurves.len() <= 1)
    {
        return (ir, Vec::new());
    }
    let mut owned = ir.into_owned();
    let kinds: BTreeMap<PcurveId, &'static str> = owned
        .geometry
        .pcurves
        .iter()
        .map(|pcurve| (pcurve.id.clone(), pcurve_kind(&pcurve.geometry)))
        .collect();
    let mut omitted = Vec::new();
    for coedge in &mut owned.geometry.coedges {
        let keep = coedge.pcurves.len().min(1);
        for use_ in coedge.pcurves.drain(keep..) {
            omitted.push(
                kinds
                    .get(&use_.pcurve)
                    .map_or("unresolved", |kind| kind)
                    .to_owned(),
            );
        }
    }
    (Cow::Owned(owned), omitted)
}

/// `ir` without its bodies that hold no region, and those bodies' identities.
/// Product definitions no longer name the omitted bodies.
fn without_region_free_bodies(ir: &CadIr) -> (Cow<'_, CadIr>, Vec<String>) {
    let region_owners: BTreeSet<&BodyId> = ir
        .geometry
        .regions
        .iter()
        .map(|region| &region.body)
        .collect();
    let omitted: BTreeSet<BodyId> = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !region_owners.contains(&body.id))
        .map(|body| body.id.clone())
        .collect();
    if omitted.is_empty() {
        return (Cow::Borrowed(ir), Vec::new());
    }
    let mut owned = ir.clone();
    owned
        .geometry
        .bodies
        .retain(|body| !omitted.contains(&body.id));
    for definition in &mut owned.model.product_definitions {
        definition.bodies.retain(|body| !omitted.contains(body));
    }
    (
        Cow::Owned(owned),
        omitted.iter().map(ToString::to_string).collect(),
    )
}

/// Whether the model states B-Rep topology the transmit stream carries.
fn has_brep_topology(ir: &CadIr) -> bool {
    !ir.geometry.bodies.is_empty()
        && (!ir.geometry.faces.is_empty()
            || ir.geometry.shells.iter().any(|shell| {
                shell.wire_edges().next().is_some() || shell.free_vertices().next().is_some()
            }))
}

/// Writes one `xt:transmit-binary` file.
///
/// # Errors
///
/// Returns [`CodecError::NotImplemented`] when the model holds bodies and no
/// B-Rep topology, or a carrier family has no transmit writer.
pub(crate) fn encode(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
) -> Result<ExportBody, CodecError> {
    let source = input.ir;
    let absent = Presence::new(source).absent_parts().bodies;
    let present = if absent.is_empty() {
        Cow::Borrowed(source)
    } else {
        let absent = absent.iter().map(|body| body.as_str()).collect();
        Cow::Owned(without_faces_and_bodies(
            ctx,
            source,
            &BTreeSet::new(),
            &absent,
            &mut None,
        )?)
    };
    let MeshBodies {
        ir: meshed,
        unstated: unstated_mesh_details,
        open: open_meshes,
        restated_kinds,
        ..
    } = mesh_bodies(&present)?;
    let (ir, omitted_bodies) = without_region_free_bodies(meshed.as_ref());
    let (ir, extra_pcurves) = without_extra_pcurve_uses(ir);
    let ir = ir.as_ref();
    let profile = emitter_profile();
    let stated = stated_tessellations(ir);
    let writable = writable_model(ir)?;
    let parts = part_structure(&writable.ir);
    if !has_brep_topology(ir) && !present.geometry.bodies.is_empty() {
        return Err(CodecError::NotImplemented(
            "the model holds no B-Rep topology for a Parasolid transmit stream".to_owned(),
        ));
    }
    let stream = write_transmit_stream_with_parts(&writable.ir, &profile, &parts)?;
    let mut bytes = preamble(&stream)?;
    bytes.extend_from_slice(&stream);
    let mut losses = Vec::new();
    losses.extend(counted_loss(
        XtLossCode::WriterProceduralReducedToCarrier,
        writable
            .reduced
            .iter()
            .map(|procedural| procedural.construction.clone()),
        "the transmit stream states {} procedural carrier(s) as their solved caches: {}",
    ));
    let omitted = |reason: OmissionReason| {
        writable
            .omitted
            .iter()
            .filter(move |carrier| carrier.reason == reason)
            .map(|carrier| {
                let family = match carrier.carrier {
                    CarrierFamily::Surface => "surface",
                    CarrierFamily::Curve => "curve",
                };
                format!("{} {family}", carrier.kind)
            })
    };
    losses.extend(counted_loss(
        XtLossCode::WriterUnreferencedCarrierOmitted,
        omitted(OmissionReason::NoRecordFamily),
        "the transmit stream omits {} carrier(s) that no topology references and that have no \
         XT record family: {}",
    ));
    losses.extend(counted_loss(
        XtLossCode::WriterUnreferencedCarrierOmitted,
        omitted(OmissionReason::SurfaceCurveWithoutEdge),
        "the transmit stream omits {} surface curve(s) that no topology references; an XT \
         SP_CURVE reads back only through the EDGE or FIN that references it: {}",
    ));
    losses.extend(counted_loss(
        XtLossCode::WriterPcurveOmitted,
        writable
            .omitted_pcurves
            .iter()
            .map(|use_| use_.kind.clone())
            .chain(extra_pcurves),
        "the transmit stream omits {} parameter-space curve use(s) that have no B-spline form \
         on a coedge whose edge states a 3D curve or follow the first use of their coedge: {}",
    ));
    if let Some(first) = writable.restated_blend_radii.first() {
        losses.push(XtLossCode::WriterBlendRadiusSignRestated.note(format!(
            "the transmit stream states {} blend radi(i) with the sign of the first support's \
             offset side, first {first}",
            writable.restated_blend_radii.len()
        )));
    }
    if let Some(first) = writable.degenerate_edge_curves.first() {
        losses.push(XtLossCode::WriterDegenerateCurveOmitted.note(format!(
            "the transmit stream states {} edge(s) on a degenerate curve with no curve, first \
             {first}; XT has no point-curve record, and the edge vertices state the point",
            writable.degenerate_edge_curves.len()
        )));
    }
    if let Some(first) = writable.dropped_edge_intervals.first() {
        losses.push(XtLossCode::WriterEdgeIntervalDropped.note(format!(
            "the transmit stream states the procedural carrier of {} edge(s) as its solved \
             cache, on which the edge interval leaves the knot domain or misses the edge \
             vertices; the interval does not read back, first {first}",
            writable.dropped_edge_intervals.len()
        )));
    }
    losses.extend(counted_loss(
        XtLossCode::WriterPcurveEndsUnreached,
        writable
            .unreached_pcurves
            .iter()
            .map(|use_| use_.kind.clone()),
        "the transmit stream omits {} parameter-space curve use(s) whose ends miss the edge \
         vertices beyond the reader's endpoint allowance: {}",
    ));
    losses.extend(counted_loss(
        XtLossCode::WriterPcurveFitted,
        writable.fitted_pcurves.iter().map(|use_| use_.kind.clone()),
        "the transmit stream states {} polar parameter-space curve use(s) as B-curves fitted \
         on the same parameter, which no rational B-curve states exactly: {}",
    ));
    if let Some(first) = writable.vertex_intervals.first() {
        losses.push(XtLossCode::WriterEdgeIntervalFromVertices.note(format!(
            "the transmit stream states {} edge(s) with no interval on a degree-1 B-curve whose \
             domain ends are not the edge vertices; an XT EDGE bounds its curve by its vertices, \
             and the reader reads the interval between the control-polyline points nearest \
             them, first {first}",
            writable.vertex_intervals.len()
        )));
    }
    if let Some(first) = writable.indexed_polylines.first() {
        losses.push(XtLossCode::WriterPolylineParameterAssumed.note(format!(
            "the transmit stream states {} polyline curve(s) with no source parameters with the \
             parameter i at position i, because a POLYLINE states base_parm + i, first {first}",
            writable.indexed_polylines.len()
        )));
    }
    if let Some(first) = writable.restated_sweep_vectors.first() {
        losses.push(XtLossCode::WriterSweepVectorRestated.note(format!(
            "the transmit stream states {} linear sweep(s) whose sweep vector is not a unit \
             vector as a SWEPT_SURF with the unit direction, and scales the sweep parameter of \
             the parameter-space curves on each by its vector length, first {first}",
            writable.restated_sweep_vectors.len()
        )));
    }
    if let Some(first) = writable.restated_offset_extensions.first() {
        losses.push(XtLossCode::WriterOffsetExtensionRestated.note(format!(
            "the transmit stream states {} offset(s) that end their B-spline support at its \
             knot rectangle as an OFFSET_SURF, which continues the support linearly outside \
             the rectangle, first {first}",
            writable.restated_offset_extensions.len()
        )));
    }
    losses.extend(opaque_losses(&writable.opaque));
    losses.extend(cadmpeg_ir::codec::write::value_unwritable(
        "XT",
        "states a face colour as red, green and blue and writes each of these faces opaque",
        profile.faces_without_opacity(&writable.ir),
    ));
    if let Some(first) = omitted_bodies.first() {
        losses.push(XtLossCode::WriterBodyOmitted.note(format!(
            "the transmit stream omits {} bod(ies) with no B-Rep region and no mesh, first \
             {first}; an XT BODY holds its topology in regions",
            omitted_bodies.len()
        )));
    }
    if let Some(first) = absent.first() {
        losses.push(XtLossCode::WriterBodyOmitted.note(format!(
            "the transmit stream omits {} bod(ies) that only components out of the product \
             show, first {first}; a BODY that no INSTANCE places is a part of the root",
            absent.len()
        )));
    }
    losses.extend(tessellation_losses(ir, &stated, &unstated_mesh_details));
    losses.extend(mesh_body_losses(&open_meshes, &restated_kinds));
    losses.extend(occurrence_losses(&parts));
    losses.extend(names_loss(source));
    if let (true, true, Some(first)) = (
        parts.is_empty(),
        ir.geometry.bodies.is_empty(),
        source.model.product_definitions.first(),
    ) {
        losses.push(XtLossCode::WriterProductDefinitionOmitted.note(format!(
            "the transmit stream states no part record and omits {} product definition(s), \
             first {}",
            source.model.product_definitions.len(),
            first.id
        )));
    }
    let mut body = ExportBody::synthesized(
        bytes,
        source,
        ArenaCoverage::Declared(COVERAGE),
        cadmpeg_ir::codec::write::NativeDispositions::dropped("which the XT writer does not write"),
    );
    body.losses = losses;
    body.notes
        .push("Parasolid neutral-binary transmit file synthesized from model B-Rep".to_owned());
    Ok(body)
}

/// The losses of the faces omitted and the edges stated with no curve because
/// they rest on an opaque carrier, with the bodies that the omission restates.
fn opaque_losses(opaque: &OpaqueOmission) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let template = format!(
        "the transmit stream omits {{}} face(s) whose surface is opaque or names an opaque \
         carrier, with their {} parameter-space curve use(s) and the {} edge(s) and {} \
         vertex(es) that no other face uses: {{}}",
        opaque.omitted_pcurve_uses, opaque.omitted_edges, opaque.omitted_vertices
    );
    losses.extend(counted_loss(
        XtLossCode::WriterFaceOmitted,
        opaque.faces.iter().map(|face| face.kind.clone()),
        &template,
    ));
    if let Some(first) = opaque.sheet_bodies.first() {
        losses.push(XtLossCode::WriterBodyKindRestated.note(format!(
            "the transmit stream states {} solid bod(ies) that lose a face over an opaque \
             carrier as sheet bodies, first {first}",
            opaque.sheet_bodies.len()
        )));
    }
    if let Some(first) = opaque.bodies.first() {
        losses.push(XtLossCode::WriterBodyOmitted.note(format!(
            "the transmit stream omits {} bod(ies) whose every face rests on an opaque \
             carrier, first {first}",
            opaque.bodies.len()
        )));
    }
    if let Some(first) = opaque.edge_curves.first() {
        losses.push(XtLossCode::WriterEdgeCurveOmitted.note(format!(
            "the transmit stream states {} edge(s) whose curve is opaque or names an opaque \
             carrier with no curve, first {first}",
            opaque.edge_curves.len()
        )));
    }
    losses
}

/// The losses of the tessellations that no MESH record states, and of the
/// tessellation properties that a MESH record does not state.
fn tessellation_losses(
    ir: &CadIr,
    stated: &BTreeSet<TessellationId>,
    unstated: &BTreeMap<MeshProperty, Vec<TessellationId>>,
) -> Vec<LossNote> {
    let mut losses = Vec::new();
    let omitted: Vec<&TessellationId> = ir
        .model
        .tessellations
        .iter()
        .map(|tessellation| &tessellation.id)
        .filter(|id| !stated.contains(*id))
        .collect();
    if let Some(first) = omitted.first() {
        losses.push(XtLossCode::WriterTessellationOmitted.note(format!(
            "the transmit stream states no MESH record for {} tessellation(s) that shade B-Rep \
             faces or name no mesh body, first {first}",
            omitted.len()
        )));
    }
    for (property, tessellations) in unstated {
        if let Some(first) = tessellations.first() {
            losses.push(XtLossCode::WriterMeshDetailOmitted.note(format!(
                "the MESH records of {} tessellation(s) state no {}, first {first}",
                tessellations.len(),
                property.name()
            )));
        }
    }
    losses
}

/// The losses of the mesh bodies stated with the kind their faces give a
/// reader, and of the open meshes stated as loopless faces.
fn mesh_body_losses(open: &[TessellationId], restated: &[RestatedBodyKind]) -> Vec<LossNote> {
    let mut losses = Vec::new();
    losses.extend(counted_loss(
        XtLossCode::WriterBodyKindRestated,
        restated
            .iter()
            .map(|kind| format!("{:?} as {:?}", kind.source, kind.stated).to_lowercase()),
        "the transmit stream states {} mesh bod(ies) with the kind that their faces give a \
         reader in place of the source kind: {}",
    ));
    if let Some(first) = open.first() {
        losses.push(XtLossCode::WriterOpenMeshAssumed.note(format!(
            "the transmit stream states {} open or non-manifold mesh(es) as loopless faces with \
             no boundary edges, first {first}",
            open.len()
        )));
    }
    losses
}

/// The text preamble with `FORMAT=binary`. `SCH` repeats the stream schema
/// token.
fn preamble(stream: &[u8]) -> Result<Vec<u8>, CodecError> {
    let schema = read_transmit_header(stream, TransmitForm::Transmit)
        .and_then(|header| header.schema)
        .ok_or_else(|| CodecError::malformed("XT transmit stream states no schema token"))?;
    let entry = |part, key: &'static str, value: &'static str| PreambleEntry {
        part,
        key: key.as_bytes(),
        value: value.as_bytes(),
    };
    let mut entries = vec![
        entry(1, "MC", "unknown"),
        entry(1, "MC_MODEL", "unknown"),
        entry(1, "MC_ID", "unknown"),
        entry(1, "OS", "unknown"),
        entry(1, "OS_RELEASE", "unknown"),
        entry(1, "FRU", "cadmpeg"),
        entry(1, "APPL", "cadmpeg"),
        entry(1, "SITE", ""),
        entry(1, "USER", "unknown"),
        entry(1, "FORMAT", "binary"),
        entry(1, "GUISE", "transmit"),
        entry(1, "KEY", "unknown"),
        entry(1, "FILE", "unknown"),
        entry(1, "DATE", "unknown"),
    ];
    entries.push(PreambleEntry {
        part: 2,
        key: b"SCH",
        value: schema.value().as_bytes(),
    });
    entries.push(entry(2, "USFLD_SIZE", "0"));
    Ok(file::write(&entries))
}

/// One loss that counts `items` by kind, or `None` when there is none.
/// `template` takes the total and the `count kind` list.
fn counted_loss(
    code: XtLossCode,
    items: impl Iterator<Item = String>,
    template: &str,
) -> Option<LossNote> {
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    let mut total = 0_usize;
    for item in items {
        *kinds.entry(item).or_default() += 1;
        total += 1;
    }
    if total == 0 {
        return None;
    }
    let kinds: Vec<String> = kinds
        .into_iter()
        .map(|(kind, count)| format!("{count} {kind}"))
        .collect();
    Some(
        code.note(template.replacen("{}", &total.to_string(), 1).replacen(
            "{}",
            &kinds.join(", "),
            1,
        )),
    )
}

/// The losses of the occurrences the part records omit or state under an
/// assumption.
///
/// Each cause charges one loss that counts its occurrences and names the
/// first of them.
fn occurrence_losses(parts: &PartStructure) -> Vec<LossNote> {
    let mut omissions: BTreeMap<&'static str, Vec<String>> = BTreeMap::new();
    for omitted in &parts.omitted {
        let reason = match omitted.cause {
            OccurrenceOmission::DefinitionMissing => "its prototype names no product definition",
            OccurrenceOmission::ParentNotWritten => {
                "its parent occurrence states no record or does not reach a root"
            }
            OccurrenceOmission::DepthLimit => "its occurrence path exceeds the deepest stated path",
            OccurrenceOmission::Absent(absence) => absence.stated(),
        };
        omissions
            .entry(reason)
            .or_default()
            .push(omitted.occurrence.to_string());
    }
    let mut assumptions: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut references = Vec::new();
    for assumed in &parts.assumed {
        let reason = match assumed.cause {
            OccurrenceAssumption::PrototypeNotLocal => {
                references.push(assumed.occurrence.to_string());
                continue;
            }
            OccurrenceAssumption::BodiesInstanced(_) => "its definition holds a body that \
                                                         another INSTANCE places too; an \
                                                         ASSEMBLY places each body by the \
                                                         identity, and each body reads back \
                                                         as a child occurrence"
                .to_owned(),
            OccurrenceAssumption::PlacementNotRigid => "its placement is not a uniformly scaled \
                                                        rotation; the TRANSFORM states the \
                                                        linear part with scale 1"
                .to_owned(),
        };
        assumptions
            .entry(reason)
            .or_default()
            .push(assumed.occurrence.to_string());
    }
    let mut losses = Vec::new();
    for (reason, occurrences) in omissions {
        losses.push(XtLossCode::WriterOccurrenceOmitted.note(format!(
            "{} occurrence(s) state no INSTANCE or ASSEMBLY, first {}: {reason}",
            occurrences.len(),
            occurrences[0]
        )));
    }
    for (reason, occurrences) in assumptions {
        losses.push(XtLossCode::WriterOccurrenceAssumed.note(format!(
            "{} occurrence(s) are written by assumption, first {}: {reason}",
            occurrences.len(),
            occurrences[0]
        )));
    }
    if let Some(first) = references.first() {
        losses.push(XtLossCode::WriterPrototypeReferenceOmitted.note(format!(
            "{} occurrence(s) whose prototype is an external or unresolved reference each \
             place an empty ASSEMBLY, first {first}; the transmit stream states no document \
             reference",
            references.len()
        )));
    }
    losses
}

/// The loss for the names and visibilities the stream does not state.
fn names_loss(ir: &CadIr) -> Option<LossNote> {
    let model = &ir.geometry;
    let occurrences = ir
        .model
        .occurrences
        .iter()
        .filter(|occurrence| occurrence.name.is_some() || occurrence.visible.is_some())
        .count();
    let definitions = ir
        .model
        .product_definitions
        .iter()
        .filter(|definition| {
            definition.source_name.is_some()
                || definition.label.is_some()
                || definition.description.is_some()
                || definition.part_number.is_some()
        })
        .count();
    let bodies = model
        .bodies
        .iter()
        .filter(|body| body.name.is_some())
        .count();
    let faces = model
        .faces
        .iter()
        .filter(|face| face.name.is_some())
        .count();
    (occurrences + definitions + bodies + faces > 0).then(|| {
        XtLossCode::WriterNamesOmitted.note(format!(
            "the transmit stream states no name or visibility of {occurrences} occurrence(s), no \
             name, label, description, or part number of {definitions} product definition(s), \
             and no name of {bodies} bod(ies) and {faces} face(s)"
        ))
    })
}
