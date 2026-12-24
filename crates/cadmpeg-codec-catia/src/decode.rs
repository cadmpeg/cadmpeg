// SPDX-License-Identifier: Apache-2.0
//! High-level CATPart-to-IR decoding.
//!
//! [`decode`] scans the container, selects a decoder from the identified storage
//! variant, and returns the transferred model with its [`DecodeBody`]; the
//! sealed wrapper stamps the identity authored in `ir.source` onto the report.
//!
//! Partial paths preserve the reconstructed B-rep stream or complete file as an
//! [`UnknownRecord`]. Their report identifies unresolved model layers.

use cadmpeg_core::decode::u64_from_index;

use cadmpeg_core::decode::ArenaClass;
use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::dialect::DialectMatch;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{Annotations, SourceFidelity};
use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::appearance::Appearances;
use crate::assemble::{build_container_report, build_metadata_fallback};
use crate::container::{self, ContainerScan};
use crate::design_feature;
use crate::entity_table;
use crate::families;
use crate::formula;
use crate::legacy_entity::restatement::DesignSource;
use crate::legacy_entity::{CatiaLegacyIdentityLead, RunStreams};
use crate::loss::CatiaLossCode;
use crate::native::display::BlockDisplay;
use crate::native::named_records::NamedRecords;
use crate::native::{CatiaLegacyValue, CatiaNative, CatiaObjectGraph};
use crate::pmi;
use crate::presentation;
use crate::product::structure::Structure;
use crate::sketch;

/// Decodes a `.CATPart` reader into an IR document and decode report.
///
/// When [`DecodeOptions::container_only`] is set, the result contains source
/// metadata and container diagnostics without entity decoding.
///
/// Otherwise each route in [`crate::families::ROUTES`] whose applicability
/// predicate accepts the scanned variant is tried in table order; the first to
/// return a model wins, a `None` falls through to the next applicable route, and
/// exhausting the table yields the metadata-only fallback. A standard result
/// with no faces, edges, or surfaces can be merged with a wire result. The
/// standard points remain unlinked to the wire edges.
pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    // The sink outlives every route exit: a route that answers `None` after a
    // refusal has already stated the refusal here, and `finish_decode` drains
    // the sink into the report before its first fallible step and again after
    // the native decode, so no `?` sits between a push and its drain. The
    // fall-through to the next route and to the metadata fallback is stated in
    // the report by name.
    let mut refusal = crate::nurbs::LaneRefusals::new();
    decode_over_routes(ctx, token, root, families::ROUTES, &mut refusal)
}

struct MergeIdentityCollector<'a, 'b, 'c> {
    ctx: &'a DecodeContext<'b>,
    map: &'c mut dyn FnMut(&str) -> Result<String, CodecError>,
}

impl cadmpeg_ir::document::EntityRewrite for MergeIdentityCollector<'_, '_, '_> {
    type Error = CodecError;

    fn rewrite<T: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, Self::Error> {
        cadmpeg_ir::schema::rewrite::identities(self.ctx, entity, &mut self.map)
    }
}

struct WireMergeRewrite<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    ids: std::collections::BTreeMap<String, String>,
}

impl cadmpeg_ir::document::EntityRewrite for WireMergeRewrite<'_, '_> {
    type Error = CodecError;

    fn rewrite<T: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, Self::Error> {
        cadmpeg_ir::schema::rewrite::identities(self.ctx, entity, |id| {
            Ok(self.ids.get(id).cloned().unwrap_or_else(|| id.to_owned()))
        })
    }
}

fn merge_standard_with_wire(
    ctx: &DecodeContext<'_>,
    mut standard: families::FamilyOutput,
    mut fallback: families::FamilyOutput,
) -> Result<families::FamilyOutput, CodecError> {
    let vertices = standard.ir.geometry.vertices.len();
    let points = standard.ir.geometry.points.len();
    let mut occupied = BTreeSet::new();
    let mut collect = |id: &str| {
        occupied.insert(id.to_owned());
        Ok(id.to_owned())
    };
    cadmpeg_ir::schema::rewrite::identities(ctx, standard.ir.geometry.clone(), &mut collect)?;
    cadmpeg_ir::document::Model::default().extend_rewritten(
        standard.ir.model.clone(),
        &mut MergeIdentityCollector {
            ctx,
            map: &mut collect,
        },
    )?;
    for unknown in &standard.unknowns {
        cadmpeg_ir::schema::rewrite::identities(ctx, unknown.clone(), &mut collect)?;
    }
    standard
        .annotations
        .clone()
        .map_ids(&mut collect)?
        .map_err(CodecError::malformed)?;
    let mut ids = std::collections::BTreeMap::new();
    fallback.ir.geometry.curves.retain(|curve| {
        if let Some(existing) = standard
            .ir
            .geometry
            .curves
            .iter()
            .find(|existing| existing.id == curve.id && *existing == curve)
        {
            ids.insert(curve.id.to_string(), existing.id.to_string());
            false
        } else {
            true
        }
    });
    let shared_curves: BTreeSet<_> = ids.keys().cloned().collect();
    fallback
        .annotations
        .retain_provenance(|id| !shared_curves.contains(id));
    let mut annotations = cadmpeg_ir::annotations::AnnotationBuilder::resume(fallback.annotations);
    annotations.retain_exactness(|id| !shared_curves.contains(id));
    fallback.annotations = annotations.build();
    let mut allocate = |id: &str| {
        if let Some(target) = ids.get(id) {
            return Ok(target.clone());
        }
        let mut target = id.to_owned();
        let mut serial = 0u64;
        while occupied.contains(&target) {
            serial += 1;
            let (namespace, key) = id
                .split_once('#')
                .ok_or_else(|| CodecError::malformed("wire identity has no key"))?;
            target = format!("{namespace}#wire-merge-{serial}/{key}");
        }
        occupied.insert(target.clone());
        ids.insert(id.to_owned(), target.clone());
        Ok(target)
    };
    cadmpeg_ir::schema::rewrite::identities(ctx, fallback.ir.geometry.clone(), &mut allocate)?;
    cadmpeg_ir::document::Model::default().extend_rewritten(
        fallback.ir.model.clone(),
        &mut MergeIdentityCollector {
            ctx,
            map: &mut allocate,
        },
    )?;
    for unknown in &fallback.unknowns {
        cadmpeg_ir::schema::rewrite::identities(ctx, unknown.clone(), &mut allocate)?;
    }
    fallback
        .annotations
        .clone()
        .map_ids(&mut allocate)?
        .map_err(CodecError::malformed)?;
    let mut rewrite = WireMergeRewrite { ctx, ids };
    standard
        .ir
        .geometry
        .extend_rewritten(fallback.ir.geometry, &mut rewrite)?;
    standard
        .ir
        .model
        .extend_rewritten(fallback.ir.model, &mut rewrite)?;
    fallback
        .annotations
        .map_ids(|id| {
            Ok(rewrite
                .ids
                .get(id)
                .cloned()
                .unwrap_or_else(|| id.to_owned()))
        })?
        .map_err(CodecError::malformed)?;
    standard
        .annotations
        .append(fallback.annotations)
        .map_err(CodecError::malformed)?;
    standard.report.losses.extend(fallback.report.losses);
    standard.report.notes.extend(fallback.report.notes);

    standard.report.transfer = fallback.report.transfer;
    for unknown in fallback.unknowns {
        standard
            .unknowns
            .push(cadmpeg_ir::schema::rewrite::identities(
                ctx,
                unknown,
                |id| {
                    Ok(rewrite
                        .ids
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| id.to_owned()))
                },
            )?);
    }
    standard.given_up.extend(fallback.given_up);
    standard.admitted_model_entities += fallback.admitted_model_entities;
    if vertices > 0 || points > 0 {
        standard.report.losses.push(
            CatiaLossCode::TopologyStandardPointsUnlinked
                .note("Standard vertices and points remain unlinked to the wire edges."),
        );
    }
    standard.ir.finalize();
    Ok(standard)
}

/// Decodes `root` over `routes`, the ordered fall-back table.
///
/// `routes` is a parameter so a test can drive the router with a table whose
/// behaviour it states: the production call passes [`families::ROUTES`].
fn decode_over_routes(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
    routes: &[families::Route],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Decoded, CodecError> {
    let mut scan = container::scan_bytes(ctx, root.window())?;
    let mut matched = crate::dialect::classify(&scan)?;

    if ctx.container_only() {
        let (ir, annotations, unknowns, untyped) = build_metadata_fallback(ctx, &scan)?;
        let mut report = build_container_report(&scan);
        report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {};
        return decode_result(
            ctx,
            &scan,
            &matched,
            ir,
            report,
            None,
            (annotations, unknowns, untyped, Vec::new()),
        );
    }

    let applicable = routes
        .iter()
        .filter(|route| (route.applicable)(scan.variant))
        .collect::<Vec<_>>();
    let mut fell_through = Vec::new();
    for (index, route) in applicable.iter().enumerate() {
        let stated = refusal.note_count();
        let mut output = (route.decode)(ctx, &scan, refusal)?;
        let mut standard_face_population = route.standard_face_population;
        if let Some(standard) = output.take_if(|out| {
            route.standard_face_population
                && out.ir.geometry.faces.is_empty()
                && out.ir.geometry.edges.is_empty()
                && out.ir.geometry.surfaces.is_empty()
        }) {
            let mut fallback_refusal = refusal.clone();
            output = match families::try_decode_wire_fallback(ctx, &scan, &mut fallback_refusal)? {
                Some(fallback) if !fallback.ir.geometry.edges.is_empty() => {
                    *refusal = fallback_refusal;
                    standard_face_population = false;
                    Some(merge_standard_with_wire(ctx, standard, fallback)?)
                }
                _ => Some(standard),
            };
        }
        if let Some(mut out) = output {
            if scan.variant == crate::variant::Variant::E5Stream && e5_result_is_incomplete(&out) {
                if let Some((nested_variant, nested)) =
                    nested_spine_after_incomplete_e5(ctx, &mut scan, &out, refusal)?
                {
                    scan.variant = nested_variant;
                    matched = crate::dialect::classify(&scan)?;
                    out = nested;
                    standard_face_population = true;
                }
            }
            return finish_decode(
                ctx,
                token,
                crate::decode::FinishDecodeInputs {
                    scan: &scan,
                    matched: &matched,
                    ir: out.ir,
                    report: out.report,
                    annotations: out.annotations,
                    unknowns: out.unknowns,
                    given_up: out.given_up,
                    untyped: BTreeSet::new(),
                    admitted_model_entities: out.admitted_model_entities,
                    standard_face_population,
                    face_families: out.face_families,
                    fell_through: &fell_through,
                    refusal,
                },
            );
        }
        let refused = refusal.note_count() - stated;
        if refused > 0 {
            let next = applicable
                .get(index + 1)
                .map_or("the metadata fallback", |next| next.name);
            fell_through.push(CatiaLossCode::SourceRouteFellThrough.note(format!(
                "{} refused {refused} CATIA record(s) and then transferred no model; \
             the decode continued to {next}",
                route.name
            )));
        }
    }

    // The fallback keeps the payload whole as a retained record, so a route
    // that fell through gives up only the records it refused, each charged
    // where the route refused it.
    let (ir, annotations, unknowns, untyped) = build_metadata_fallback(ctx, &scan)?;
    let report = build_container_report(&scan);
    finish_decode(
        ctx,
        token,
        crate::decode::FinishDecodeInputs {
            scan: &scan,
            matched: &matched,
            ir,
            report,
            annotations,
            unknowns,
            given_up: Vec::new(),
            untyped,
            admitted_model_entities: 0,
            standard_face_population: false,
            face_families: crate::face_family::FaceFamilies::default(),
            fell_through: &fell_through,
            refusal,
        },
    )
}

/// Largest distance between a transferred vertex and its stored row.
const NESTED_SPINE_ROW_REACH_MM: f64 = 1.0e-5;

/// Largest distance between a vertex of an E5 result and the vertex of the
/// nested body that stands for it.
const NESTED_SPINE_E5_VERTEX_REACH_MM: f64 = 2.0e-3;

/// Distances that the check of a nested body can compute. A body that needs
/// more is no evidence for the part.
// resource-cap: MAX_NESTED_SPINE_ROW_COMPARISONS = 4
const MAX_NESTED_SPINE_ROW_COMPARISONS: usize = 1 << 24;

/// Whether an E5 result has no face, lacks a face or a face surface, or is one
/// of several candidates.
fn e5_result_is_incomplete(output: &families::FamilyOutput) -> bool {
    output.ir.geometry.faces.is_empty()
        || output.report.losses.iter().any(|loss| {
            [
                CatiaLossCode::TopologyE5StageTie,
                CatiaLossCode::TopologyE5FaceUnread,
                CatiaLossCode::GeometryE5FaceCarrierUnread,
            ]
            .iter()
            .any(|code| loss.code == code.kind())
        })
}

fn nested_spine_after_incomplete_e5(
    ctx: &DecodeContext<'_>,
    scan: &mut ContainerScan<'_>,
    e5: &families::FamilyOutput,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(crate::variant::Variant, families::FamilyOutput)>, CodecError> {
    let Some(nested_variant) = container::admitted_nested_spine_variant(ctx, scan)? else {
        return Ok(None);
    };
    let original = std::mem::replace(&mut scan.variant, nested_variant);
    let mut nested_refusal = refusal.clone();
    let decoded = families::try_decode_standard(ctx, scan, &mut nested_refusal)?;
    scan.variant = original;
    let Some(mut nested) = decoded else {
        return Ok(None);
    };
    let faces = nested.ir.geometry.faces.len();
    if faces == 0 {
        return Ok(None);
    }
    let e5_faces = e5.ir.geometry.faces.len();
    let conflict = match nested_spine_conflict(ctx, scan, &nested)? {
        None if e5_faces > 0 => e5_result_conflict(e5, &nested),
        conflict => conflict,
    };
    if let Some(cause) = conflict {
        refusal.push_nested_spine_withheld(e5_faces, faces, cause);
        return Ok(None);
    }
    *refusal = nested_refusal;
    nested
        .report
        .losses
        .push(CatiaLossCode::TopologyE5NestedSpineFallback.note(format!(
            "The E5 result is incomplete and has {e5_faces} face(s). The nested FBB population \
             transferred {faces} face(s) in its place."
        )));
    Ok(Some((nested_variant, nested)))
}

/// Why the nested body does not stand for an E5 result with faces, or `None`
/// when it has no fewer faces and a vertex at each vertex of the result.
fn e5_result_conflict(
    e5: &families::FamilyOutput,
    nested: &families::FamilyOutput,
) -> Option<&'static str> {
    if nested.ir.geometry.faces.len() < e5.ir.geometry.faces.len() {
        return Some("it has fewer faces than the E5 result");
    }
    let positions = |output: &families::FamilyOutput| -> Vec<Point3> {
        let points = &output.ir.geometry.points;
        points.iter().map(|point| point.position().get()).collect()
    };
    (!points_lie_on_rows(
        positions(e5).into_iter(),
        &positions(nested),
        NESTED_SPINE_E5_VERTEX_REACH_MM,
    ))
    .then_some("it has no vertex at a vertex of the E5 result")
}

/// Why the nested body is not evidence for this part, or `None` when its
/// boundary graph closes and every vertex lies on a stored vertex row.
fn nested_spine_conflict(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    nested: &families::FamilyOutput,
) -> Result<Option<&'static str>, CodecError> {
    if nested
        .report
        .losses
        .iter()
        .any(|loss| loss.code == CatiaLossCode::TopologyBoundaryGraphNotEmitted.kind())
    {
        return Ok(Some("its boundary graph does not close"));
    }
    let stored = match scan.main_data_stream() {
        Some(main) => crate::families::standard::fbb::stored_nested_spine_points(ctx, main)?,
        None => Vec::new(),
    };
    let transferred = nested
        .ir
        .geometry
        .points
        .iter()
        .map(|point| point.position().get());
    let stored = stored
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect::<Vec<_>>();
    Ok(
        (!points_lie_on_rows(transferred, &stored, NESTED_SPINE_ROW_REACH_MM))
            .then_some("a vertex lies on no stored vertex row"),
    )
}

/// Whether each point is at most `reach` from a row.
fn points_lie_on_rows(points: impl Iterator<Item = Point3>, rows: &[Point3], reach: f64) -> bool {
    let cell = |value: f64| (value / reach).floor();
    // Adding zero gives both signs of zero one key.
    let key = |cell: [f64; 3]| cell.map(|step| (step + 0.0).to_bits());
    let mut grid = HashMap::<_, Vec<Point3>>::new();
    for row in rows {
        grid.entry(key([row.x, row.y, row.z].map(cell)))
            .or_default()
            .push(*row);
    }
    let budget = WorkBudget::new(MAX_NESTED_SPINE_ROW_COMPARISONS);
    let steps = [-1.0, 0.0, 1.0];
    points.into_iter().all(|point| {
        let [x, y, z] = [point.x, point.y, point.z].map(cell);
        steps.iter().any(|dx| {
            steps.iter().any(|dy| {
                steps.iter().any(|dz| {
                    grid.get(&key([x + dx, y + dy, z + dz]))
                        .into_iter()
                        .flatten()
                        .take_while(|_| budget.charge())
                        .any(|row| row.distance(point) <= reach)
                })
            })
        })
    })
}

// Keep the single classified match explicit beside the independently built decode artifacts.
struct FinishDecodeInputs<'input0, 'input1, 'input2, 'input3> {
    scan: &'input0 ContainerScan<'input0>,
    matched: &'input1 DialectMatch,
    ir: CadIr,
    report: DecodeBody,
    annotations: Annotations,
    unknowns: Vec<UnknownRecord>,
    /// Parts the route gave up.
    given_up: Vec<GivenUpPart>,
    /// Classes every retained unknown holds undecoded; empty when a route
    /// decoded their bytes.
    untyped: BTreeSet<ArenaClass>,
    admitted_model_entities: u64,
    standard_face_population: bool,
    face_families: crate::face_family::FaceFamilies,
    fell_through: &'input2 [cadmpeg_ir::report::loss::LossNote],
    refusal: &'input3 mut crate::nurbs::LaneRefusals,
}

fn finish_decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    inputs: FinishDecodeInputs<'_, '_, '_, '_>,
) -> Result<Decoded, CodecError> {
    let FinishDecodeInputs {
        scan,
        matched,
        mut ir,
        mut report,
        mut annotations,
        unknowns,
        mut given_up,
        untyped,
        mut admitted_model_entities,
        standard_face_population,
        face_families,
        fell_through,
        refusal,
    } = inputs;

    // Drain before the first fallible step: every refusal a route stated is in
    // the `report` value. The `Ok` route returns that value, so the notes reach
    // the caller. The `Err` route below drops the value and returns the bare
    // `CodecError`: a refusal note is subordinate to a hard failure by design.
    // The fall-through statements say which route refused and where the decode
    // went next.
    report.losses.extend(fell_through.iter().cloned());
    for note in refusal.take_notes() {
        report.losses.push(note);
    }
    let image = unknowns
        .iter()
        .find(|record| record.data() == Some(scan.data.as_ref()))
        .map(|record| cadmpeg_ir::ids::Identity::from(record.id().clone()));
    given_up.extend(refusal.take_given_up(ctx, image.as_ref())?);
    let e5 = scan.variant == crate::variant::Variant::E5Stream;
    let tables = scan.visualization_tables();
    let mut tables_unread = scan.main_data_stream().is_some_and(|main| {
        crate::display_mesh::attach(tables, main, &mut ir, &mut report, &face_families)
    });
    crate::compact_mesh::attach(ctx, scan.data.as_ref(), &mut ir, &mut report)?;
    let mut e5_display = if e5 {
        crate::surfacic_mesh::read_e5(ctx, tables, &ir)?
    } else {
        None
    };
    if let Some(display) = e5_display.take_if(|display| display.complete) {
        display.emit(&mut ir, &mut report);
        tables_unread = false;
    }
    let mut display_stream = if !ir.model.tessellations.is_empty() {
        None
    } else if tables.is_from_main() {
        scan.main_data_stream()
    } else {
        // An E5 part can store its display tables outside the main data stream.
        e5.then_some(scan.data.as_ref())
    };
    if let Some(stream) = display_stream {
        if crate::display_mesh::attach_declared(
            tables,
            stream,
            &mut ir,
            &mut report,
            &face_families,
        ) {
            tables_unread = false;
        }
    }
    if ir.model.tessellations.is_empty()
        && e5_display.is_some_and(|display| display.emit(&mut ir, &mut report))
    {
        tables_unread = false;
        display_stream = None;
    }
    if let Some(stream) = display_stream {
        if crate::surfacic_mesh::attach(ctx, tables, stream, &mut ir, &mut report)? {
            tables_unread = false;
        }
    }
    if tables_unread {
        crate::display_mesh::charge_unreadable(&mut report);
    }
    if tables.exhausted() {
        crate::display_mesh::charge_exhausted(&mut report);
    }
    crate::mesh_owner::bind_and_orient(ctx, &mut ir)?;
    crate::edge_sections::complete(ctx, &mut ir, &mut annotations, &mut report.losses)?;
    crate::families::freeform::surface_caches::complete(
        ctx,
        &mut ir,
        &mut annotations,
        &mut report.losses,
    )?;
    report
        .losses
        .extend(crate::face_check::losses(ctx, &ir, &face_families)?);
    ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        &mut admitted_model_entities,
        "admit CATIA route entities",
    )?;
    let consolidated_record_sources = container::consolidated_record_sources(scan);
    let legacy_streams = RunStreams::of(&scan.data);
    let legacy_runs = legacy_streams.runs();
    let design = DesignSource::new(
        ctx,
        &scan.data,
        &legacy_runs,
        scan.outer
            .as_ref()
            .map(|outer| (outer, scan.outer_container_declarations.as_slice())),
    )?;
    let native = CatiaNative::decode_with_record_sources(
        ctx,
        &scan.data,
        &design,
        &consolidated_record_sources,
        &legacy_runs,
        &scan.edge_blocks,
        refusal,
    )?;
    // A geometry-depth decode stores only the native records that the model
    // names; the counts in the losses then describe the source.
    let native_data = if ctx.depth() >= cadmpeg_core::decode::DecodeDepth::Design {
        "CATIA native data retains"
    } else {
        "The CATIA source holds"
    };
    // Drain lane refusals from a successful native decode before transfers run.
    for note in refusal.take_notes() {
        report.losses.push(note);
    }
    given_up.extend(refusal.take_given_up(ctx, image.as_ref())?);
    let modeling_graph_scope = if scan.document_kind == crate::V5DocumentKind::CatProduct
        && !native.object_graphs.iter().any(|graph| {
            graph
                .outer_container
                .as_ref()
                .is_some_and(|container| container.class_name == "CATPrtCont")
        }) {
        ModelingGraphScope::Unresolved
    } else {
        modeling_graph_scope(scan.has_outer_container_declarations, &native.object_graphs)
    };
    let modeling_object_records = (native
        .object_graphs
        .iter()
        .filter(|graph| modeling_graph_scope.contains(graph.id.as_str()))
        .flat_map(|graph| graph.records.iter().map(|record| record.id.as_str())))
    .map(str::to_owned)
    .collect::<std::collections::HashSet<String>>();
    let named = NamedRecords::new(design.bytes(), &native);
    let mut design_feature_transfer =
        design_feature::transfer_design_features(ctx, &native, &named, &modeling_graph_scope)?;
    if design_feature_transfer.unpaired_compact_count != 0 {
        let count = u64_from_index(design_feature_transfer.unpaired_compact_count);
        report.losses.push(
            CatiaLossCode::DesignTreeRecordsUnstated
                .note(format!(
                    "{count} compact principal-plane or sketch entity record(s) have no paired \
                     object record or neutral identity and were not stated."
                ))
                .with_count(count),
        );
    }
    sketch::transfer(
        ctx,
        &native,
        &named,
        &mut design_feature_transfer,
        &modeling_graph_scope,
    )?;
    let mut pmi_annotations =
        cadmpeg_ir::AnnotationBuilder::resume(std::mem::take(&mut annotations));
    let tolerance_transfer = pmi::geometric_tolerance::transfer(
        ctx,
        cadmpeg_core::decode::View::over_retained(design.bytes()),
        &mut ir,
        &mut pmi_annotations,
        &native,
        &modeling_graph_scope,
    )?;
    annotations = pmi_annotations.build();
    if tolerance_transfer.annotations != 0 {
        report.coverage.record(
            crate::coverage::TRANSFERRED_PMI_ANNOTATION_COUNT,
            tolerance_transfer.annotations,
        );
    }
    if tolerance_transfer.main_tolerances != 0 {
        report.coverage.record(
            crate::coverage::TRANSFERRED_PMI_MAIN_TOLERANCE_COUNT,
            tolerance_transfer.main_tolerances,
        );
    }
    if tolerance_transfer.secondary_tolerances != 0 {
        report.coverage.record(
            crate::coverage::TRANSFERRED_PMI_SECONDARY_TOLERANCE_COUNT,
            tolerance_transfer.secondary_tolerances,
        );
    }
    if tolerance_transfer.unresolved_identity_collisions != 0 {
        report
            .losses
            .push(CatiaLossCode::SourceAnnotationCollision.note(format!(
                "Retained {} PMI candidates with conflicting neutral identities",
                tolerance_transfer.unresolved_identity_collisions
            )));
    }
    if tolerance_transfer.unresolved_candidates != 0 {
        report.losses.push(
            CatiaLossCode::AttributesPmiToleranceUntransferred.note(format!(
                "Retained {} untransferred source geometric tolerances",
                tolerance_transfer.unresolved_candidates
            )),
        );
    }
    if tolerance_transfer.unresolved_secondaries != 0 {
        report.losses.push(
            CatiaLossCode::AttributesPmiSecondaryToleranceUntransferred.note(format!(
                "Retained {} untransferred secondary geometric tolerance values",
                tolerance_transfer.unresolved_secondaries
            )),
        );
    }
    if tolerance_transfer.unresolved_magnitudes != 0 {
        report.losses.push(
            CatiaLossCode::AttributesPmiMagnitudeUnresolved.note(format!(
                "Retained {} unread magnitudes of transferred geometric tolerances",
                tolerance_transfer.unresolved_magnitudes
            )),
        );
    }
    if tolerance_transfer.unresolved_target_bindings != 0 {
        report.losses.push(
            CatiaLossCode::AttributesPmiTargetRosterUnresolved.note(format!(
                "Retained {} unresolved PMI target-roster members in source records",
                tolerance_transfer.unresolved_target_bindings
            )),
        );
    }
    if tolerance_transfer.unresolved_bindings != 0 {
        report.losses.push(
            CatiaLossCode::AttributesPmiTopologyTargetUnresolved.note(format!(
                "Retained {} source ShapeAspect identities without neutral face or edge bindings",
                tolerance_transfer.unresolved_bindings
            )),
        );
    }
    if tolerance_transfer.unresolved_datum_systems != 0 {
        report.losses.push(
            CatiaLossCode::AttributesPmiDatumSystemUnresolved.note(format!(
                "Retained {} unresolved PMI datum systems in source records",
                tolerance_transfer.unresolved_datum_systems
            )),
        );
    }
    if tolerance_transfer.unresolved_semantics != 0 {
        report.losses.push(
            CatiaLossCode::AttributesPmiSemanticsUnresolved.note(format!(
                "Retained unassigned fields for {} source geometric tolerances",
                tolerance_transfer.unresolved_semantics
            )),
        );
    }
    if tolerance_transfer.unresolved_field_keys != 0 {
        report
            .losses
            .push(CatiaLossCode::AttributesPmiFieldKeyUnresolved.note(format!(
                "Retained unbound source field keys for {} geometric tolerances",
                tolerance_transfer.unresolved_field_keys
            )));
    }
    if tolerance_transfer.unresolved_composite_links != 0 {
        report.losses.push(
            CatiaLossCode::AttributesPmiCompositeLinkUntransferred.note(format!(
                "Retained {} composite tolerance relationships without neutral links",
                tolerance_transfer.unresolved_composite_links
            )),
        );
    }
    let displays = BlockDisplay::all(&native);
    let structure =
        crate::product::read(ctx, scan.document_kind, design.bytes(), &named, &displays)?;
    let formula_transfer = formula::transfer_parameters(
        ctx,
        &named,
        &native,
        &modeling_graph_scope,
        structure.as_ref(),
    )?;
    let face_rows = if standard_face_population {
        scan.main_data_stream().or(scan.brep.as_deref())
    } else if scan.variant == crate::variant::Variant::E5Stream {
        scan.main_data_stream()
    } else {
        None
    };
    let mut appearances = Appearances::default();
    let mut row_colors = match face_rows {
        Some(rows) => crate::appearance::bind_faces(ctx, &mut ir, &mut appearances, rows)?,
        None => crate::appearance::RowColors::default(),
    };
    if row_colors.bound == 0 && scan.variant == crate::variant::Variant::E5Stream {
        let stores = scan.main_data_streams(ctx)?;
        let of_other =
            crate::appearance::bind_faces_of_one_store(ctx, &mut ir, &mut appearances, &stores)?;
        row_colors = of_other.unwrap_or(row_colors);
    }
    if row_colors.unbound != 0 {
        report
            .losses
            .push(CatiaLossCode::AttributesVisualizationUnbound.note(format!(
                "{} stored face color(s) bind to no transferred face.",
                row_colors.unbound
            )));
    }
    let sheet_count = sketch::outer_sheet::transfer(
        ctx,
        cadmpeg_core::decode::View::over_retained(design.bytes()),
        &mut ir,
        &mut annotations,
        &native,
        &modeling_graph_scope,
    )?;
    if sheet_count != 0 {
        report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        );
        report
            .losses
            .push(CatiaLossCode::TopologySheetComponentsInferred.note(format!(
            "Inferred {sheet_count} sheet bodies from closed Fill boundary components after excluding flagged sketch members"
        )));
    }
    let object_record_count: usize = native
        .object_graphs
        .iter()
        .map(|graph| graph.records.len())
        .sum();
    let modeling_scope_is_unresolved =
        matches!(modeling_graph_scope, ModelingGraphScope::Unresolved);
    let unscoped_object_graphs = || {
        native
            .object_graphs
            .iter()
            .filter(|graph| !modeling_graph_scope.contains(graph.id.as_str()))
    };
    let retained_unscoped_object_graph_count = match modeling_graph_scope {
        ModelingGraphScope::Unscoped => 0,
        _ => unscoped_object_graphs().count(),
    };
    let retained_unscoped_object_record_count = match modeling_graph_scope {
        ModelingGraphScope::Unscoped => 0,
        _ => unscoped_object_graphs()
            .map(|graph| graph.records.len())
            .sum(),
    };
    let resolved_storage_record_count = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .filter(|record| record.storage_record().is_some())
        .count();
    let unresolved_storage_record_count = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .filter(|record| {
            record
                .storage_ref()
                .is_some_and(|storage_ref| storage_ref != 0)
                && record.storage_record().is_none()
        })
        .count();
    let object_record_reference_count = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .map(|record| record.references.len())
        .sum::<usize>();
    let resolved_object_record_reference_count = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .flat_map(|record| &record.references)
        .filter(|reference| reference.target().is_some())
        .count();
    let null_object_record_reference_count = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .flat_map(|record| &record.references)
        .filter(|reference| reference.is_null())
        .count();
    let unresolved_object_record_reference_count = object_record_reference_count
        - resolved_object_record_reference_count
        - null_object_record_reference_count;
    let design_field_count = native
        .design_objects
        .iter()
        .map(|object| object.fields.len())
        .sum();
    let classified_design_object_count = native
        .design_objects
        .iter()
        .filter(|object| object.owner_class.is_some() || !object.field_classes.is_empty())
        .count();
    let design_object_relation_count = native
        .design_objects
        .iter()
        .map(|object| object.relations.len())
        .sum();
    let design_parallel_reference_table_count = native
        .design_objects
        .iter()
        .filter(|object| object.parallel_reference_table.is_some())
        .count();
    let design_parallel_reference_row_count = native
        .design_objects
        .iter()
        .filter_map(|object| object.parallel_reference_table.as_ref())
        .map(|table| table.rows().len())
        .sum();
    let design_parallel_reference_column_count = native
        .design_objects
        .iter()
        .filter_map(|object| object.parallel_reference_table.as_ref())
        .map(|table| table.columns().len())
        .sum();
    let design_parallel_reference_cell_count = native
        .design_objects
        .iter()
        .filter_map(|object| object.parallel_reference_table.as_ref())
        .flat_map(super::native::CatiaDesignParallelReferenceTable::rows)
        .map(|row| row.cells.len())
        .sum();
    let design_parallel_reference_resolved_cell_count = native
        .design_objects
        .iter()
        .filter_map(|object| object.parallel_reference_table.as_ref())
        .flat_map(super::native::CatiaDesignParallelReferenceTable::rows)
        .flat_map(|row| &row.cells)
        .filter(|cell| cell.field().is_some())
        .count();
    let design_parallel_reference_null_cell_count = native
        .design_objects
        .iter()
        .filter_map(|object| object.parallel_reference_table.as_ref())
        .flat_map(super::native::CatiaDesignParallelReferenceTable::rows)
        .flat_map(|row| &row.cells)
        .filter(|cell| cell.is_null())
        .count();
    let design_parallel_reference_classified_cell_count = native
        .design_objects
        .iter()
        .filter_map(|object| object.parallel_reference_table.as_ref())
        .flat_map(super::native::CatiaDesignParallelReferenceTable::rows)
        .flat_map(|row| &row.cells)
        .filter(|cell| cell.field_class().is_some())
        .count();
    let design_parallel_reference_classified_column_count = native
        .design_objects
        .iter()
        .filter_map(|object| object.parallel_reference_table.as_ref())
        .flat_map(super::native::CatiaDesignParallelReferenceTable::columns)
        .filter(|column| column.field_class.is_some())
        .count();
    let design_parallel_reference_unclassified_column_count =
        design_parallel_reference_column_count - design_parallel_reference_classified_column_count;
    let design_parallel_reference_unresolved_cell_count = design_parallel_reference_cell_count
        - design_parallel_reference_resolved_cell_count
        - design_parallel_reference_null_cell_count;
    let design_parallel_reference_unclassified_cell_count =
        design_parallel_reference_cell_count - design_parallel_reference_classified_cell_count;
    let design_parallel_reference_matched_row_count = native
        .design_objects
        .iter()
        .filter_map(|object| object.parallel_reference_table.as_ref())
        .flat_map(super::native::CatiaDesignParallelReferenceTable::rows)
        .filter(|row| row.matching_design_object.is_some())
        .count();
    let design_parallel_reference_unmatched_row_count =
        design_parallel_reference_row_count - design_parallel_reference_matched_row_count;
    let design_unowned_field_relation_count = native
        .design_objects
        .iter()
        .flat_map(|object| &object.relations)
        .filter(|relation| relation.target_design_object.is_none())
        .count();
    let design_same_object_relation_count = native
        .design_objects
        .iter()
        .map(|object| {
            object
                .relations
                .iter()
                .filter(|relation| {
                    relation.target_design_object.as_deref() == Some(object.id.as_str())
                })
                .count()
        })
        .sum();
    let design_reflexive_field_relation_count = native
        .design_objects
        .iter()
        .flat_map(|object| &object.relations)
        .filter(|relation| relation.source_field == relation.target_field)
        .count();
    let design_object_owner_link_count = native
        .design_objects
        .iter()
        .filter(|object| object.owner_design_object.is_some())
        .count();
    let legacy_entity_identity_count = native
        .legacy_entity_runs
        .iter()
        .map(|run| run.identities.len())
        .sum();
    let legacy_schema_program_count = native
        .legacy_entity_runs
        .iter()
        .filter(|run| run.schema_program.is_some())
        .count();
    let legacy_vendor_footer_schema_program_count = native
        .legacy_entity_runs
        .iter()
        .filter_map(|run| run.schema_program.as_ref())
        .filter(|program| {
            program.boundary == crate::native::CatiaLegacySchemaProgramBoundary::VendorFooter
        })
        .count();
    let legacy_directory_bound_schema_program_count = native
        .legacy_entity_runs
        .iter()
        .filter_map(|run| run.schema_program.as_ref())
        .filter(|program| {
            program.boundary == crate::native::CatiaLegacySchemaProgramBoundary::StreamDirectory
        })
        .count();
    let legacy_schema_identifier_count = native
        .legacy_entity_runs
        .iter()
        .filter_map(|run| run.schema_program.as_ref())
        .map(|program| program.identifiers.len())
        .sum();
    let legacy_lead_count = |lead| {
        native
            .legacy_entity_runs
            .iter()
            .flat_map(|run| &run.identities)
            .filter(|identity| identity.lead == lead)
            .count()
    };
    let legacy_identity_lead_81_count = legacy_lead_count(CatiaLegacyIdentityLead::Lead81);
    let legacy_identity_lead_82_count = legacy_lead_count(CatiaLegacyIdentityLead::Lead82);
    let legacy_identity_lead_83_count = legacy_lead_count(CatiaLegacyIdentityLead::Lead83);
    let legacy_identity_lead_84_count = legacy_lead_count(CatiaLegacyIdentityLead::Lead84);
    let legacy_identity_lead_e5_count = legacy_lead_count(CatiaLegacyIdentityLead::LeadE5);
    let legacy_identity_lead_fd_count = legacy_lead_count(CatiaLegacyIdentityLead::LeadFd);
    let legacy_fields = || native.legacy_entity_runs.iter().flat_map(|run| &run.fields);
    let legacy_field_count = legacy_fields().count();
    let legacy_text_field_count = legacy_fields()
        .filter(|field| matches!(field.value, Some(CatiaLegacyValue::Text { .. })))
        .count();
    let legacy_relation_count = native
        .legacy_entity_runs
        .iter()
        .map(|run| run.relations.len())
        .sum();
    let legacy_update_state_count = |state| {
        legacy_fields()
            .filter(|field| {
                field.role.as_deref() == Some("synchrone")
                    && field.value == Some(CatiaLegacyValue::Integer { value: state })
            })
            .count()
    };
    let legacy_synchronous_relation_count = legacy_update_state_count(1);
    let legacy_asynchronous_relation_count = legacy_update_state_count(0);
    let legacy_typed_values = || {
        native
            .legacy_entity_runs
            .iter()
            .flat_map(|run| &run.typed_values)
    };
    let legacy_typed_value_count = legacy_typed_values().count();
    let legacy_named_value_count = legacy_typed_values()
        .filter(|value| value.name.is_some())
        .count();
    let definition_schema_selection_count = native
        .entity_records
        .iter()
        .map(|record| record.definition_schema_selections.len())
        .sum();
    let mut entity_value_field_count = 0usize;
    let entity_value_schema_selection_count = native
        .entity_records
        .iter()
        .map(|record| record.value_schema_selections.len())
        .sum();
    let mut compact_entity_value_packet_count = 0;
    let mut numeric_entity_value_packet_count = 0;
    let mut layout_entity_value_packet_count = 0;
    let mut e9_scalar_entity_value_packet_count = 0;
    for record in &native.entity_records {
        let owned_fields;
        let owned_packets;
        let (fields, packets) = if let Some((fields, packets)) = record.cached_value_views() {
            (fields, packets)
        } else {
            owned_fields = record.value_fields();
            owned_packets = record.value_packets(&owned_fields);
            (owned_fields.as_slice(), owned_packets.as_slice())
        };
        entity_value_field_count = entity_value_field_count
            .checked_add(fields.len())
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "{} exceeds its local bound",
                    "catia_entity_value_field_count"
                ))
            })?;
        for packet in packets {
            match packet {
                entity_table::EntityValuePacket::Compact { .. } => {
                    compact_entity_value_packet_count += 1;
                }
                entity_table::EntityValuePacket::Numeric { .. } => {
                    numeric_entity_value_packet_count += 1;
                }
                entity_table::EntityValuePacket::Layout { .. } => {
                    layout_entity_value_packet_count += 1;
                }
                entity_table::EntityValuePacket::E9Scalar { .. } => {
                    e9_scalar_entity_value_packet_count += 1;
                }
            }
        }
    }
    let numeric_entity_value_pair_count = native
        .entity_records
        .iter()
        .filter(|record| record.numeric_pair().is_some())
        .count();
    let reference_signature_count = native
        .entity_records
        .iter()
        .filter(|record| record.reference_signature.is_some())
        .count();
    let reference_signature_prefix_atom_2_count = native
        .entity_records
        .iter()
        .filter_map(|record| record.reference_signature.as_ref())
        .filter(|signature| signature.prefix() == entity_table::ReferenceSignaturePrefix::Atom2)
        .count();
    let reference_signature_prefix_atom_35_count =
        reference_signature_count - reference_signature_prefix_atom_2_count;
    let (reference_signature_instruction_count, reference_signature_token_count) = native
        .entity_records
        .iter()
        .filter_map(|record| record.reference_signature.as_ref())
        .fold((0_usize, 0_usize), |(instructions, tokens), signature| {
            let (instruction_count, token_count) = signature.instruction_and_token_counts();
            (instructions + instruction_count, tokens + token_count)
        });
    let consolidated_edge_run_count = native.consolidated_edge_runs.len();
    let consolidated_edge_run_support_binding_count = native
        .consolidated_edge_runs
        .iter()
        .flat_map(|run| &run.support_bindings)
        .filter(|binding| binding.is_some())
        .count();
    let (
        unresolved_consolidated_edge_run_count,
        partially_resolved_consolidated_edge_run_count,
        fully_resolved_consolidated_edge_run_count,
    ) = native.consolidated_edge_runs.iter().fold(
        (0_usize, 0_usize, 0_usize),
        |(unresolved, partial, full), run| match &run.support_bindings {
            [None, None] => (unresolved + 1, partial, full),
            [Some(_), None] | [None, Some(_)] => (unresolved, partial + 1, full),
            [Some(_), Some(_)] => (unresolved, partial, full + 1),
        },
    );
    let consolidated_edge_run_shared_locus_count = native
        .consolidated_edge_runs
        .iter()
        .filter(|run| run.shared_loci.is_some())
        .count();
    let consolidated_edge_run_endpoint_locus_count = native
        .consolidated_edge_runs
        .iter()
        .filter(|run| run.endpoint_loci.is_some())
        .count();
    let (relation_expression_count, typed_relation_expression_count) = native
        .entity_records
        .iter()
        .filter_map(|record| record.relation_expression.as_ref())
        .fold((0_usize, 0_usize), |(total, typed), expression| {
            (
                total + 1,
                typed + usize::from(expression.signature().is_some()),
            )
        });
    let formula_relation_count = native
        .entity_records
        .iter()
        .filter(|record| record.formula_relation().is_some())
        .count();
    let formula_referenced_relation_expressions = (native
        .entity_records
        .iter()
        .filter_map(|record| record.formula_relation())
        .filter_map(|formula| formula.expression_entity.reference.entity()))
    .collect::<std::collections::HashSet<_>>();
    let formula_referenced_relation_expression_count =
        formula_referenced_relation_expressions.len();
    let referenced_relation_expression_count = native
        .entity_records
        .iter()
        .filter(|record| {
            record.relation_expression.is_some()
                && (formula_referenced_relation_expressions.contains(record.id.as_str())
                    || formula_transfer
                        .knowledge_expressions
                        .contains(record.id.as_str()))
        })
        .count();
    let unreferenced_relation_expression_count =
        relation_expression_count - referenced_relation_expression_count;
    let resolved_formula_output_count = native
        .entity_records
        .iter()
        .filter_map(|record| record.formula_relation())
        .filter(|formula| formula.output_entity.reference.entity().is_some())
        .count();
    let null_formula_output_count = native
        .entity_records
        .iter()
        .filter_map(|record| record.formula_relation())
        .filter(|formula| formula.output_entity.reference.is_null())
        .count();
    let classified_formula_output_entity_count = native
        .entity_records
        .iter()
        .filter_map(|record| record.formula_relation())
        .filter(|formula| formula.output_entity.reference.class_name().is_some())
        .count();
    let classified_formula_expression_entity_count = native
        .entity_records
        .iter()
        .filter_map(|record| record.formula_relation())
        .filter(|formula| formula.expression_entity.reference.class_name().is_some())
        .count();
    let unresolved_formula_output_count =
        formula_relation_count - resolved_formula_output_count - null_formula_output_count;
    let formula_parameter_dependency_count = native
        .entity_records
        .iter()
        .filter_map(|record| record.formula_relation())
        .map(|formula| formula.parameter_dependencies.len())
        .sum();
    let formula_parameter_dependency_candidate_count = native
        .entity_records
        .iter()
        .filter_map(|record| record.formula_relation())
        .flat_map(|formula| &formula.parameter_dependencies)
        .map(|dependency| dependency.candidates.len())
        .sum();
    let classified_formula_parameter_dependency_candidate_count = native
        .entity_records
        .iter()
        .filter_map(|record| record.formula_relation())
        .flat_map(|formula| &formula.parameter_dependencies)
        .flat_map(|dependency| &dependency.candidates)
        .filter(|candidate| candidate.class_name().is_some())
        .count();
    let resolved_formula_parameter_dependency_count = native
        .entity_records
        .iter()
        .filter_map(|record| record.formula_relation())
        .flat_map(|formula| &formula.parameter_dependencies)
        .filter(|dependency| dependency.candidates.len() == 1)
        .count();
    let unresolved_formula_parameter_dependency_count =
        formula_parameter_dependency_count - resolved_formula_parameter_dependency_count;
    let (
        escaped_word_entity_suffix_count,
        token_8149_entity_suffix_count,
        fixed_fe_f6_entity_suffix_count,
        paged_atom_state_01_entity_suffix_count,
    ) = native.entity_records.iter().fold(
        (0, 0, 0, 0),
        |(escaped, token, fixed, paged), record| match &record.suffix_framing {
            Some(crate::native::CatiaEntitySuffixFraming::EscapedWord(_)) => {
                (escaped + 1, token, fixed, paged)
            }
            Some(crate::native::CatiaEntitySuffixFraming::Token8149) => {
                (escaped, token + 1, fixed, paged)
            }
            Some(crate::native::CatiaEntitySuffixFraming::FixedFeF6 { .. }) => {
                (escaped, token, fixed + 1, paged)
            }
            Some(crate::native::CatiaEntitySuffixFraming::PagedAtomState01 { .. }) => {
                (escaped, token, fixed, paged + 1)
            }
            None => (escaped, token, fixed, paged),
        },
    );
    let unresolved_design_owner_count = native
        .design_objects
        .iter()
        .filter(|object| object.owner_record.is_none())
        .count();
    let structurally_owned_records = (native
        .design_objects
        .iter()
        .filter(|object| object.owner_record.is_some())
        .flat_map(|object| object.fields.iter().map(String::as_str)))
    .map(str::to_owned)
    .collect::<std::collections::HashSet<String>>();
    let transferred_formula_design_records = (formula_transfer
        .consumed_object_records
        .intersection(&structurally_owned_records)
        .map(String::as_str))
    .map(str::to_owned)
    .collect::<std::collections::HashSet<String>>();
    let transferred_principal_plane_records = (design_feature_transfer
        .principal_plane_records
        .intersection(&structurally_owned_records)
        .map(String::as_str))
    .map(str::to_owned)
    .collect::<std::collections::HashSet<String>>();
    let transferred_design_feature_records = (design_feature_transfer
        .consumed_records()
        .filter(|record| structurally_owned_records.contains(*record))
        .map(String::as_str))
    .map(str::to_owned)
    .collect::<std::collections::HashSet<String>>();
    let transferred_design_records = (transferred_formula_design_records
        .union(&transferred_design_feature_records)
        .map(String::as_str))
    .map(str::to_owned)
    .collect::<std::collections::HashSet<String>>();
    let unresolved_object_record_count = modeling_object_records
        .difference(&transferred_design_records)
        .count();
    let unresolved_design_object_count = native
        .design_objects
        .iter()
        .filter(|object| modeling_graph_scope.contains(object.parent.as_str()))
        .filter(|object| {
            object
                .fields
                .iter()
                .any(|field| !transferred_design_records.contains(field))
        })
        .count();
    let mut value_field_count = 0usize;
    for block in &native.value_blocks {
        value_field_count = value_field_count
            .checked_add(crate::value_block::tokenize(&block.payload).len())
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "{} exceeds its local bound",
                    "catia_value_field_count"
                ))
            })?;
    }
    let value_selection_count = native
        .value_blocks
        .iter()
        .map(|block| block.schema_selections.len())
        .sum();
    let transferred_line_profile_count = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| {
            curve
                .id
                .as_str()
                .starts_with("catia:consolidated:line-profile-curve#")
        })
        .count();
    for (key, count) in [
        (
            crate::coverage::DECODED_CONSOLIDATED_CIRCLE_COUNT,
            native.consolidated_circles.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_CLASS61_RECORD_COUNT,
            native.consolidated_class61_records.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_CHAMFER_COUNT,
            native.consolidated_chamfers.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_CHAMFER_PARAMETER_POINT_COUNT,
            native
                .consolidated_chamfers
                .iter()
                .map(|face| face.parameter_points.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_CONE_COUNT,
            native.consolidated_cones.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_CYLINDER_COUNT,
            native.consolidated_cylinders.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_CLASS60_RECORD_COUNT,
            native.consolidated_class60_records.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_LINE_PROFILE_COUNT,
            native.consolidated_line_profiles.len(),
        ),
        (
            crate::coverage::TRANSFERRED_CONSOLIDATED_LINE_PROFILE_COUNT,
            transferred_line_profile_count,
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_PARAMETER_POINT_COUNT,
            native.consolidated_parameter_points.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_PLANE_CARRIER_COUNT,
            native.consolidated_plane_carriers.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_PCURVE_COUNT,
            native.consolidated_pcurves.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_EDGE_RUN_COUNT,
            consolidated_edge_run_count,
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_EDGE_RUN_SUPPORT_BINDING_COUNT,
            consolidated_edge_run_support_binding_count,
        ),
        (
            crate::coverage::UNRESOLVED_CONSOLIDATED_EDGE_RUN_COUNT,
            unresolved_consolidated_edge_run_count,
        ),
        (
            crate::coverage::PARTIALLY_RESOLVED_CONSOLIDATED_EDGE_RUN_COUNT,
            partially_resolved_consolidated_edge_run_count,
        ),
        (
            crate::coverage::FULLY_RESOLVED_CONSOLIDATED_EDGE_RUN_COUNT,
            fully_resolved_consolidated_edge_run_count,
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_EDGE_RUN_SHARED_LOCUS_COUNT,
            consolidated_edge_run_shared_locus_count,
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_EDGE_RUN_ENDPOINT_LOCUS_COUNT,
            consolidated_edge_run_endpoint_locus_count,
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_REFERENCE_LIST_COUNT,
            native.consolidated_reference_lists.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_REVOLUTION_COUNT,
            native.consolidated_revolutions.len(),
        ),
        (
            crate::coverage::TRANSFERRED_CONSOLIDATED_REVOLUTION_COUNT,
            ir.geometry
                .procedural_surfaces
                .iter()
                .filter(|surface| {
                    surface
                        .id
                        .as_str()
                        .starts_with("catia:consolidated:surface-revolution#")
                })
                .count(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_SPHERE_COUNT,
            native.consolidated_spheres.len(),
        ),
        (
            crate::coverage::DECODED_CONSOLIDATED_TORUS_COUNT,
            native.consolidated_tori.len(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_EDGE_STRIDE_COUNT,
            native.zero_entity_edge_strides.len(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_EDGE_STRIDE_ALLOCATION_COUNT,
            native
                .zero_entity_edge_strides
                .iter()
                .map(|stride| stride.allocations.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_EDGE_STRIDE_TOPOLOGY_DISTANCE_COUNT,
            native
                .zero_entity_edge_strides
                .iter()
                .map(|stride| stride.allocations[3..].len() + 1)
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_EDGE_STRIDE_VERTEX_OWNER_DISTANCE_COUNT,
            native
                .zero_entity_edge_strides
                .iter()
                .map(|stride| stride.allocations[1..3].len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_FACE_BOUND_SUPPORT_RUN_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter(|run| run.face.is_some())
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_FACE_TERMINAL_CONTROL_03_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .filter(|face| face.terminal_control == 0x03)
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_FACE_TERMINAL_CONTROL_05_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .filter(|face| face.terminal_control == 0x05)
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_LOOP_TERMINAL_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .map(|face| face.loop_terminals.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_LOOP_RECORD_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .map(|face| face.loops.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_LOOP_CLASS_41_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .flat_map(|face| &face.loops)
                .filter(|loop_| loop_.loop_class == 0x41)
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_LOOP_CLASS_50_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .flat_map(|face| &face.loops)
                .filter(|loop_| loop_.loop_class == 0x50)
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_LOOP_CLASS_C1_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .flat_map(|face| &face.loops)
                .filter(|loop_| loop_.loop_class == 0xc1)
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_FORWARD_LOOP_MEMBER_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .flat_map(|face| &face.loops)
                .flat_map(|loop_| &loop_.forward_senses)
                .filter(|sense| **sense)
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_REVERSED_LOOP_MEMBER_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .flat_map(|face| &face.loops)
                .flat_map(|loop_| &loop_.forward_senses)
                .filter(|sense| !**sense)
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_ORIENTED_LOOP_MEMBER_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .flat_map(|face| &face.loops)
                .map(|loop_record| loop_record.forward_senses.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_ORIENTED_MODEL_ENDPOINT_PAIR_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .flat_map(|face| &face.loops)
                .map(|loop_record| loop_record.oriented_model_endpoints.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_BOUND_SUPPORT_MEMBER_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .flat_map(|face| &face.loops)
                .map(|loop_record| loop_record.support_record_ordinals.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_BOUND_EDGE_STRIDE_RECORD_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .filter_map(|run| run.face.as_ref())
                .flat_map(|face| &face.loops)
                .map(|loop_record| loop_record.edge_stride_records.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_ORIENTED_USE_PAIR_COUNT,
            native.zero_entity_oriented_use_pairs.len(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_ORIENTED_USE_COUNT,
            native
                .zero_entity_oriented_use_pairs
                .iter()
                .map(|pair| pair.uses.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_ORIENTED_USE_ALLOCATION_COUNT,
            native
                .zero_entity_oriented_use_pairs
                .iter()
                .flat_map(|pair| &pair.uses)
                .map(|use_| use_.allocations.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_ALLOCATION_EDGE_COUNT,
            native.zero_entity_allocation_edges.len(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_RECORD_COUNT,
            native.zero_entity_records.len(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_SUPPORT_RUN_COUNT,
            native.zero_entity_support_runs.len(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_SUPPORT_OCCURRENCE_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .map(|run| run.supports.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_SUPPORT_PCURVE_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .flat_map(|run| &run.supports)
                .filter(|support| support.pcurve.is_some())
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_SUPPORT_MODEL_CURVE_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .flat_map(|run| &run.supports)
                .filter(|support| support.model_curve.is_some())
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_SUPPORT_MODEL_CONSTRUCTION_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .flat_map(|run| &run.supports)
                .filter(|support| support.model_curve_construction.is_some())
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_UV_ENDPOINT_PAIR_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .flat_map(|run| &run.supports)
                .filter(|support| support.uv_endpoints.is_some())
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_MODEL_ENDPOINT_PAIR_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .flat_map(|run| &run.supports)
                .filter(|support| support.model_endpoints.is_some())
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_MODEL_MIDPOINT_COUNT,
            native
                .zero_entity_support_runs
                .iter()
                .flat_map(|run| &run.supports)
                .filter(|support| support.model_midpoint.is_some())
                .count(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_VERTEX_INCIDENCE_COUNT,
            native.zero_entity_vertex_incidences.len(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_VERTEX_INCIDENCE_ALLOCATION_COUNT,
            native
                .zero_entity_vertex_incidences
                .iter()
                .map(|incidence| incidence.allocations.len())
                .sum(),
        ),
        (
            crate::coverage::DECODED_ZERO_ENTITY_VERTEX_OWNER_BINDING_COUNT,
            native
                .zero_entity_vertex_incidences
                .iter()
                .filter(|incidence| incidence.vertex_record.is_some())
                .count(),
        ),
        (
            crate::coverage::DECODED_OBJECT_GRAPH_COUNT,
            native.object_graphs.len(),
        ),
        (
            crate::coverage::DECODED_OBJECT_RECORD_COUNT,
            object_record_count,
        ),
        (
            crate::coverage::MODELING_OBJECT_GRAPH_COUNT,
            modeling_graph_scope.graph_count(native.object_graphs.len()),
        ),
        (
            crate::coverage::MODELING_OBJECT_RECORD_COUNT,
            modeling_object_records.len(),
        ),
        (
            crate::coverage::RETAINED_UNSCOPED_OBJECT_GRAPH_COUNT,
            retained_unscoped_object_graph_count,
        ),
        (
            crate::coverage::RETAINED_UNSCOPED_OBJECT_RECORD_COUNT,
            retained_unscoped_object_record_count,
        ),
        (
            crate::coverage::DECODED_STORAGE_RECORD_LINK_COUNT,
            resolved_storage_record_count,
        ),
        (
            crate::coverage::UNRESOLVED_STORAGE_RECORD_COUNT,
            unresolved_storage_record_count,
        ),
        (
            crate::coverage::DECODED_OBJECT_RECORD_REFERENCE_COUNT,
            object_record_reference_count,
        ),
        (
            crate::coverage::DECODED_RESOLVED_OBJECT_RECORD_REFERENCE_COUNT,
            resolved_object_record_reference_count,
        ),
        (
            crate::coverage::DECODED_NULL_OBJECT_RECORD_REFERENCE_COUNT,
            null_object_record_reference_count,
        ),
        (
            crate::coverage::UNRESOLVED_OBJECT_RECORD_REFERENCE_COUNT,
            unresolved_object_record_reference_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_OBJECT_COUNT,
            native.design_objects.len(),
        ),
        (
            crate::coverage::DECODED_DESIGN_FIELD_COUNT,
            design_field_count,
        ),
        (
            crate::coverage::CLASSIFIED_DESIGN_OBJECT_COUNT,
            classified_design_object_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_OBJECT_RELATION_COUNT,
            design_object_relation_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_PARALLEL_REFERENCE_TABLE_COUNT,
            design_parallel_reference_table_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_PARALLEL_REFERENCE_ROW_COUNT,
            design_parallel_reference_row_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_PARALLEL_REFERENCE_COLUMN_COUNT,
            design_parallel_reference_column_count,
        ),
        (
            crate::coverage::UNCLASSIFIED_DESIGN_PARALLEL_REFERENCE_COLUMN_COUNT,
            design_parallel_reference_unclassified_column_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT,
            design_parallel_reference_cell_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_PARALLEL_REFERENCE_RESOLVED_CELL_COUNT,
            design_parallel_reference_resolved_cell_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_PARALLEL_REFERENCE_NULL_CELL_COUNT,
            design_parallel_reference_null_cell_count,
        ),
        (
            crate::coverage::UNRESOLVED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT,
            design_parallel_reference_unresolved_cell_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_PARALLEL_REFERENCE_CLASSIFIED_CELL_COUNT,
            design_parallel_reference_classified_cell_count,
        ),
        (
            crate::coverage::UNCLASSIFIED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT,
            design_parallel_reference_unclassified_cell_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_PARALLEL_REFERENCE_CLASSIFIED_COLUMN_COUNT,
            design_parallel_reference_classified_column_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_PARALLEL_REFERENCE_MATCHED_ROW_COUNT,
            design_parallel_reference_matched_row_count,
        ),
        (
            crate::coverage::UNMATCHED_DESIGN_PARALLEL_REFERENCE_ROW_COUNT,
            design_parallel_reference_unmatched_row_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_UNOWNED_FIELD_RELATION_COUNT,
            design_unowned_field_relation_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_SAME_OBJECT_RELATION_COUNT,
            design_same_object_relation_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_REFLEXIVE_FIELD_RELATION_COUNT,
            design_reflexive_field_relation_count,
        ),
        (
            crate::coverage::DECODED_DESIGN_OBJECT_OWNER_LINK_COUNT,
            design_object_owner_link_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_ENTITY_RUN_COUNT,
            native.legacy_entity_runs.len(),
        ),
        (
            crate::coverage::DECODED_LEGACY_ENTITY_IDENTITY_COUNT,
            legacy_entity_identity_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_SCHEMA_PROGRAM_COUNT,
            legacy_schema_program_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_VENDOR_FOOTER_SCHEMA_PROGRAM_COUNT,
            legacy_vendor_footer_schema_program_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_DIRECTORY_BOUND_SCHEMA_PROGRAM_COUNT,
            legacy_directory_bound_schema_program_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_SCHEMA_IDENTIFIER_COUNT,
            legacy_schema_identifier_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_IDENTITY_LEAD_81_COUNT,
            legacy_identity_lead_81_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_IDENTITY_LEAD_82_COUNT,
            legacy_identity_lead_82_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_IDENTITY_LEAD_E5_COUNT,
            legacy_identity_lead_e5_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_IDENTITY_LEAD_FD_COUNT,
            legacy_identity_lead_fd_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_FIELD_COUNT,
            legacy_field_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_TEXT_FIELD_COUNT,
            legacy_text_field_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_TYPED_VALUE_COUNT,
            legacy_typed_value_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_NAMED_VALUE_COUNT,
            legacy_named_value_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_RELATION_COUNT,
            legacy_relation_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_SYNCHRONOUS_RELATION_COUNT,
            legacy_synchronous_relation_count,
        ),
        (
            crate::coverage::DECODED_LEGACY_ASYNCHRONOUS_RELATION_COUNT,
            legacy_asynchronous_relation_count,
        ),
        (
            crate::coverage::DECODED_DEFINITION_SCHEMA_SELECTION_COUNT,
            definition_schema_selection_count,
        ),
        (
            crate::coverage::DECODED_ENTITY_VALUE_FIELD_COUNT,
            entity_value_field_count,
        ),
        (
            crate::coverage::DECODED_ENTITY_VALUE_SCHEMA_SELECTION_COUNT,
            entity_value_schema_selection_count,
        ),
        (
            crate::coverage::DECODED_NUMERIC_ENTITY_VALUE_PACKET_COUNT,
            numeric_entity_value_packet_count,
        ),
        (
            crate::coverage::DECODED_NUMERIC_ENTITY_VALUE_PAIR_COUNT,
            numeric_entity_value_pair_count,
        ),
        (
            crate::coverage::DECODED_REFERENCE_SIGNATURE_COUNT,
            reference_signature_count,
        ),
        (
            crate::coverage::DECODED_REFERENCE_SIGNATURE_PREFIX_ATOM_2_COUNT,
            reference_signature_prefix_atom_2_count,
        ),
        (
            crate::coverage::DECODED_REFERENCE_SIGNATURE_PREFIX_ATOM_35_COUNT,
            reference_signature_prefix_atom_35_count,
        ),
        (
            crate::coverage::DECODED_REFERENCE_SIGNATURE_INSTRUCTION_COUNT,
            reference_signature_instruction_count,
        ),
        (
            crate::coverage::DECODED_REFERENCE_SIGNATURE_TOKEN_COUNT,
            reference_signature_token_count,
        ),
        (
            crate::coverage::DECODED_COMPACT_ENTITY_VALUE_PACKET_COUNT,
            compact_entity_value_packet_count,
        ),
        (
            crate::coverage::DECODED_LAYOUT_ENTITY_VALUE_PACKET_COUNT,
            layout_entity_value_packet_count,
        ),
        (
            crate::coverage::DECODED_RELATION_EXPRESSION_COUNT,
            relation_expression_count,
        ),
        (
            crate::coverage::DECODED_TYPED_RELATION_EXPRESSION_COUNT,
            typed_relation_expression_count,
        ),
        (
            crate::coverage::DECODED_UNTYPED_RELATION_EXPRESSION_COUNT,
            relation_expression_count - typed_relation_expression_count,
        ),
        (
            crate::coverage::DECODED_REFERENCED_RELATION_EXPRESSION_COUNT,
            referenced_relation_expression_count,
        ),
        (
            crate::coverage::DECODED_FORMULA_REFERENCED_RELATION_EXPRESSION_COUNT,
            formula_referenced_relation_expression_count,
        ),
        (
            crate::coverage::UNRESOLVED_UNREFERENCED_RELATION_EXPRESSION_COUNT,
            unreferenced_relation_expression_count,
        ),
        (
            crate::coverage::DECODED_FORMULA_RELATION_COUNT,
            formula_relation_count,
        ),
        (
            crate::coverage::DECODED_RESOLVED_FORMULA_OUTPUT_COUNT,
            resolved_formula_output_count,
        ),
        (
            crate::coverage::DECODED_NULL_FORMULA_OUTPUT_COUNT,
            null_formula_output_count,
        ),
        (
            crate::coverage::DECODED_CLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT,
            classified_formula_output_entity_count,
        ),
        (
            crate::coverage::UNCLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT,
            formula_relation_count - classified_formula_output_entity_count,
        ),
        (
            crate::coverage::DECODED_CLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT,
            classified_formula_expression_entity_count,
        ),
        (
            crate::coverage::UNCLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT,
            formula_relation_count - classified_formula_expression_entity_count,
        ),
        (
            crate::coverage::UNRESOLVED_FORMULA_OUTPUT_COUNT,
            unresolved_formula_output_count,
        ),
        (
            crate::coverage::DECODED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
            formula_parameter_dependency_count,
        ),
        (
            crate::coverage::DECODED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
            formula_parameter_dependency_candidate_count,
        ),
        (
            crate::coverage::DECODED_CLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
            classified_formula_parameter_dependency_candidate_count,
        ),
        (
            crate::coverage::UNCLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
            formula_parameter_dependency_candidate_count
                - classified_formula_parameter_dependency_candidate_count,
        ),
        (
            crate::coverage::DECODED_RESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
            resolved_formula_parameter_dependency_count,
        ),
        (
            crate::coverage::UNRESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
            unresolved_formula_parameter_dependency_count,
        ),
        (
            crate::coverage::DECODED_ESCAPED_WORD_ENTITY_SUFFIX_COUNT,
            escaped_word_entity_suffix_count,
        ),
        (
            crate::coverage::DECODED_TOKEN_8149_ENTITY_SUFFIX_COUNT,
            token_8149_entity_suffix_count,
        ),
        (
            crate::coverage::DECODED_FIXED_FE_F6_ENTITY_SUFFIX_COUNT,
            fixed_fe_f6_entity_suffix_count,
        ),
        (
            crate::coverage::DECODED_PAGED_ATOM_STATE_01_ENTITY_SUFFIX_COUNT,
            paged_atom_state_01_entity_suffix_count,
        ),
        (
            crate::coverage::UNRESOLVED_DESIGN_OWNER_COUNT,
            unresolved_design_owner_count,
        ),
        (
            crate::coverage::DECODED_VALUE_BLOCK_COUNT,
            native.value_blocks.len(),
        ),
        (
            crate::coverage::DECODED_VALUE_FIELD_COUNT,
            value_field_count,
        ),
        (
            crate::coverage::DECODED_VALUE_SCHEMA_SELECTION_COUNT,
            value_selection_count,
        ),
        (
            crate::coverage::TRANSFERRED_FEATURE_COUNT,
            design_feature_transfer.operations.len(),
        ),
        (
            crate::coverage::TRANSFERRED_PARAMETER_COUNT,
            formula_transfer.parameters.len(),
        ),
        (
            crate::coverage::TRANSFERRED_LEGACY_PARAMETER_COUNT,
            formula_transfer.legacy.parameters,
        ),
        (
            crate::coverage::TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT,
            transferred_formula_design_records.len(),
        ),
        (
            crate::coverage::TRANSFERRED_PRINCIPAL_PLANE_RECORD_COUNT,
            transferred_principal_plane_records.len(),
        ),
        (
            crate::coverage::UNRESOLVED_DESIGN_RECORD_COUNT,
            unresolved_object_record_count,
        ),
        (
            crate::coverage::TRANSFERRED_SKETCH_COUNT,
            design_feature_transfer.sketches().count(),
        ),
        (
            crate::coverage::TRANSFERRED_SKETCH_CONSTRAINT_COUNT,
            design_feature_transfer.constraints.len(),
        ),
    ] {
        report.coverage.record(key, count);
    }
    let owned_bodies_complete = !ir.geometry.bodies.is_empty()
        && ir.geometry.bodies.iter().all(|body| {
            body.id.as_str().starts_with("catia:owned-patch:")
                || body.id.as_str().starts_with("catia:owned-wire:")
        })
        && !report.losses.iter().any(|loss| {
            matches!(
                loss.code.local_code(),
                "topology.b5-graph-unclosed" | "topology.owned-patch-subset"
            )
        });
    // The line records of a product are the carriers of its connectors.
    let is_product = scan.document_kind == crate::container::V5DocumentKind::CatProduct;
    let untransferred_line_profile_count = if owned_bodies_complete || is_product {
        0
    } else {
        native
            .consolidated_line_profiles
            .len()
            .checked_sub(transferred_line_profile_count)
            .map_or(0, |count| count)
    };
    if untransferred_line_profile_count > 0 {
        report.losses.push(
            (CatiaLossCode::GeometryLineProfileNotTransferred).note(format!(
                "{untransferred_line_profile_count} consolidated line-profile record(s) retain \
             exact line geometry but were not transferred by the active geometry route."
            )),
        );
    }
    if !native.zero_entity_support_runs.is_empty()
        || !native.zero_entity_edge_strides.is_empty()
        || !native.zero_entity_oriented_use_pairs.is_empty()
        || !native.zero_entity_vertex_incidences.is_empty()
    {
        let support_count = native
            .zero_entity_support_runs
            .iter()
            .map(|run| run.supports.len())
            .sum::<usize>();
        let endpoint_count = native
            .zero_entity_support_runs
            .iter()
            .flat_map(|run| &run.supports)
            .filter(|support| support.uv_endpoints.is_some())
            .count();
        let support_pcurve_count = native
            .zero_entity_support_runs
            .iter()
            .flat_map(|run| &run.supports)
            .filter(|support| support.pcurve.is_some())
            .count();
        let support_model_curve_count = native
            .zero_entity_support_runs
            .iter()
            .flat_map(|run| &run.supports)
            .filter(|support| support.model_curve.is_some())
            .count();
        let support_model_construction_count = native
            .zero_entity_support_runs
            .iter()
            .flat_map(|run| &run.supports)
            .filter(|support| support.model_curve_construction.is_some())
            .count();
        let model_endpoint_count = native
            .zero_entity_support_runs
            .iter()
            .flat_map(|run| &run.supports)
            .filter(|support| support.model_endpoints.is_some())
            .count();
        let model_midpoint_count = native
            .zero_entity_support_runs
            .iter()
            .flat_map(|run| &run.supports)
            .filter(|support| support.model_midpoint.is_some())
            .count();
        let face_count = native
            .zero_entity_support_runs
            .iter()
            .filter(|run| run.face.is_some())
            .count();
        let loop_terminal_count = native
            .zero_entity_support_runs
            .iter()
            .filter_map(|run| run.face.as_ref())
            .map(|face| face.loop_terminals.len())
            .sum::<usize>();
        let loop_record_count = native
            .zero_entity_support_runs
            .iter()
            .filter_map(|run| run.face.as_ref())
            .map(|face| face.loops.len())
            .sum::<usize>();
        let oriented_loop_member_count = native
            .zero_entity_support_runs
            .iter()
            .filter_map(|run| run.face.as_ref())
            .flat_map(|face| &face.loops)
            .map(|loop_record| loop_record.forward_senses.len())
            .sum::<usize>();
        let oriented_model_endpoint_count = native
            .zero_entity_support_runs
            .iter()
            .filter_map(|run| run.face.as_ref())
            .flat_map(|face| &face.loops)
            .map(|loop_record| loop_record.oriented_model_endpoints.len())
            .sum::<usize>();
        let bound_support_member_count = native
            .zero_entity_support_runs
            .iter()
            .filter_map(|run| run.face.as_ref())
            .flat_map(|face| &face.loops)
            .map(|loop_record| loop_record.support_record_ordinals.len())
            .sum::<usize>();
        let bound_edge_stride_record_count = native
            .zero_entity_support_runs
            .iter()
            .filter_map(|run| run.face.as_ref())
            .flat_map(|face| &face.loops)
            .map(|loop_record| loop_record.edge_stride_records.len())
            .sum::<usize>();
        let vertex_owner_binding_count = native
            .zero_entity_vertex_incidences
            .iter()
            .filter(|incidence| incidence.vertex_record.is_some())
            .count();
        let ownership_face_count = native
            .zero_entity_ownership_roots
            .first()
            .map_or(0, |root| root.face_slots.len());
        report.losses.push((CatiaLossCode::TopologyZeroEntitySupportsRetained).note(format!(
                "{} zero-entity surface-support run(s) retain {support_count} face-local \
                 occurrence(s), including {support_pcurve_count} complete parameter-space \
                 curve(s), {support_model_curve_count} with exact model-space carriers, \
                 {support_model_construction_count} with exact procedural model-space carriers, \
                 {endpoint_count} with exact UV endpoint pairs, and \
                 {model_endpoint_count} lifted model-space endpoint pairs with \
                 {model_midpoint_count} bounded-curve midpoint witnesses; \
                 {face_count} run(s) bind the complete face roster with {loop_terminal_count} \
                 ordered loop terminal(s), {loop_record_count} loop record(s), and \
                 {oriented_loop_member_count} stored member sense(s), including \
                 {oriented_model_endpoint_count} sense-oriented model-space endpoint pair(s), \
                 {bound_support_member_count} member(s) bound to face-local support records and \
                 {bound_edge_stride_record_count} backward distance(s) bound to physical-edge records; {} \
                 edge-stride allocation tuple(s) remain separate, and \
                 {vertex_owner_binding_count} of {} vertex-incidence record(s) bind their \
                 adjacent vertex owner; {} ownership root(s) bind {ownership_face_count} face \
                 allocation(s) through a shell and body; {} physical edge(s) have complete \
                 source edge/use/support/incidence/vertex bindings; {} oriented-use pair(s) \
                 remain retained. Geometry transfer requires complete carriers and validated \
                 source endpoint coordinates.",
                native.zero_entity_support_runs.len(),
                native.zero_entity_edge_strides.len(),
                native.zero_entity_vertex_incidences.len(),
                native.zero_entity_ownership_roots.len(),
                native.zero_entity_allocation_edges.len(),
                native.zero_entity_oriented_use_pairs.len(),
            )));
    }
    // A product has no part design. The reader of its structure gives the
    // graph or the run that has its design.
    let reads_product = structure.is_some()
        && native.object_graphs.iter().all(|graph| {
            let container = graph.outer_container.as_ref();
            container.is_none_or(|container| container.class_name != "CATPrtCont")
        });
    if reads_product {
        report
            .losses
            .extend(crate::product::application_data_loss(&native));
    }
    if modeling_scope_is_unresolved && !reads_product {
        report.losses.push(
            (CatiaLossCode::HistoryModelingScopeUnresolved).note(format!(
                "CATIA outer declarations do not unambiguously select one object graph physically \
             contained by the declared CATPrtCont stream; \
             {retained_unscoped_object_graph_count} retained object graph(s) with \
             {retained_unscoped_object_record_count} field record(s) remain outside the \
             modeling scope, and feature, formula, sketch, constraint, configuration, and \
             history authorship remains unresolved."
            )),
        );
    }
    if formula_transfer.untransferred_formula_count != 0 {
        report
            .losses
            .push(CatiaLossCode::HistoryFormulasUntransferred.note(format!(
                "{} formula(s) do not transfer, because their text has no reading, their \
                 expression does not reproduce the stored value of their output, or a record \
                 states no single input or output. Each output with a stored value transfers as a \
                 parameter without an expression.",
                formula_transfer.untransferred_formula_count
            )));
    }
    if formula_transfer.external_formula_count
        + formula_transfer.external_relation_count
        + formula_transfer.external_parameter_count
        != 0
    {
        report.losses.push(
            CatiaLossCode::HistoryExternalParameterUnlinked.note(format!(
                "{} formula(s) read or drive a parameter of another document and do not transfer. \
                 {} other relation(s) name a parameter of another document and have no link to \
                 it. {} value(s) repeat a parameter of another document and transfer as stored, \
                 without the link.",
                formula_transfer.external_formula_count,
                formula_transfer.external_relation_count,
                formula_transfer.external_parameter_count
            )),
        );
    }
    if formula_transfer.inactive_formula_count != 0 {
        report
            .losses
            .push(CatiaLossCode::HistoryFormulasInactive.note(format!(
                "{} inactive formula(s) do not transfer. They do not drive their outputs, which \
                 transfer with their stored values.",
                formula_transfer.inactive_formula_count
            )));
    }
    if formula_transfer.unchecked_formula_count != 0 {
        report
            .losses
            .push(CatiaLossCode::HistoryFormulasUnchecked.note(format!(
                "{} formula(s) transfer without a check against the stored value of their output, \
                 because an operand has no read value or a function has no neutral form.",
                formula_transfer.unchecked_formula_count
            )));
    }
    if formula_transfer.assumed_unit_count != 0 {
        report
            .losses
            .push(CatiaLossCode::HistoryParameterUnitAssumed.note(format!(
                "{} parameter(s) of an area, volume, mass, or density type transfer with their \
                 stored numbers read in units of the metre and the kilogram.",
                formula_transfer.assumed_unit_count
            )));
    }
    report.losses.extend(knowledge_losses(&formula_transfer));
    if formula_transfer.unread_value_count != 0 {
        report
            .losses
            .push(CatiaLossCode::HistoryParameterValueUnread.note(format!(
                "{} parameter(s) transfer without a value, because their stored value has no \
                 reading.",
                formula_transfer.unread_value_count
            )));
    }
    let unread_parameters =
        formula_transfer.unread_set_member_count + formula_transfer.legacy.unread;
    if unread_parameters != 0 {
        let count = u64_from_index(unread_parameters);
        report.losses.push(
            CatiaLossCode::HistoryParameterValueUnread
                .note(format!(
                    "{count} parameter-set member(s) or legacy inline value(s) do not transfer \
                     because their stored value has no reading or is not finite."
                ))
                .with_count(count),
        );
    }
    if formula_transfer.dropped_reference_count != 0 {
        report.losses.push(
            CatiaLossCode::DesignParameterReferenceAsText
                .note(format!(
                    "{} resolved parameter reference(s) in source expression text could not be \
                     placed at their byte offset and were omitted as neutral dependencies.",
                    formula_transfer.dropped_reference_count
                ))
                .with_count(u64_from_index(formula_transfer.dropped_reference_count)),
        );
    }
    if unresolved_object_record_count != 0 {
        report.losses.push((CatiaLossCode::HistoryObjectRecordsUnresolved).note(format!(
            "{native_data} {} design object(s), {design_field_count} grouped field(s), {object_record_count} object-graph field record(s), {object_record_reference_count} payload reference(s), comprising {resolved_object_record_reference_count} resolved, {null_object_record_reference_count} null, and {unresolved_object_record_reference_count} unresolved identities, {entity_value_field_count} entity-value field(s), {entity_value_schema_selection_count} entity-value schema selection(s), {numeric_entity_value_pair_count} complete numeric entity-value pair(s), {reference_signature_count} complete reference-signature packet(s) containing {reference_signature_token_count} descriptor token(s), {numeric_entity_value_packet_count} embedded numeric entity-value packet(s), {compact_entity_value_packet_count} compact value packet(s), {layout_entity_value_packet_count} layout-bearing value packet(s), {e9_scalar_entity_value_packet_count} E9 scalar packet(s), {escaped_word_entity_suffix_count} escaped-word entity suffix(es), {token_8149_entity_suffix_count} standalone 8149 suffix token(s), {fixed_fe_f6_entity_suffix_count} fixed FE-F6 suffix frame(s), {paged_atom_state_01_entity_suffix_count} paged-atom state-01 suffix(es), {relation_expression_count} complete relation expression(s), {formula_relation_count} complete formula relation(s), comprising {resolved_formula_output_count} resolved, {null_formula_output_count} null, and {unresolved_formula_output_count} unresolved output identities, {formula_parameter_dependency_count} formula parameter symbol occurrence(s), comprising {resolved_formula_parameter_dependency_count} uniquely resolved and {unresolved_formula_parameter_dependency_count} unresolved, {definition_schema_selection_count} definition-schema selection(s), {design_object_owner_link_count} structural owner link(s), and {design_object_relation_count} exact outbound design-field relation occurrence(s), including {design_same_object_relation_count} within one design object, {design_reflexive_field_relation_count} reflexive field occurrence(s), and {design_unowned_field_relation_count} to fields without owner groups; {classified_design_object_count} design object(s) have class evidence and {unresolved_design_owner_count} owner identity or identities remain unresolved; {} typed parameter(s), {} exact formula, expression, or parameter field record(s), and {} exact principal-plane field record(s) transferred, while {unresolved_object_record_count} modeling-scope field record(s) across {unresolved_design_object_count} design object(s), neutral features with unresolved semantics, other parameters, sketch placement, geometry, profiles, constraints, configurations, and re-derivable history remain unresolved; {} sketch identity record(s) transfer.",
            native.design_objects.len(),
            formula_transfer.typed_parameter_count,
            transferred_formula_design_records.len(),
            transferred_principal_plane_records.len(),
            design_feature_transfer.sketches().count(),
        )));
    }
    let unrestated_run_count = native
        .legacy_entity_runs
        .iter()
        .filter(|run| {
            !native
                .object_graphs
                .iter()
                .any(|graph| graph.legacy_run == Some(run.catalog_offset))
        })
        .count();
    if unrestated_run_count != 0 && !reads_product {
        report.losses.push((CatiaLossCode::HistoryLegacyRunsUnresolved).note(format!(
            "{native_data} {} legacy design run(s) with {legacy_schema_program_count} complete compact schema program(s), containing {legacy_schema_identifier_count} complete identifier packet(s), and {legacy_entity_identity_count} source-ordered entity identity marker(s), comprising {legacy_identity_lead_81_count} lead-81, {legacy_identity_lead_82_count} lead-82, {legacy_identity_lead_83_count} lead-83, {legacy_identity_lead_84_count} lead-84, {legacy_identity_lead_e5_count} lead-E5, and {legacy_identity_lead_fd_count} lead-FD record(s), {legacy_field_count} schema field(s), including {legacy_text_field_count} text field(s), {legacy_relation_count} typed expression/signature pair(s), {legacy_synchronous_relation_count} synchronous and {legacy_asynchronous_relation_count} asynchronous update state(s), and {legacy_typed_value_count} typed value(s), including {legacy_named_value_count} named value(s); {} legacy parameter(s) transferred, while the relation owners and parameters of {unrestated_run_count} run(s) without an object graph remain unresolved.",
            native.legacy_entity_runs.len(),
            formula_transfer.legacy.parameters,
        )));
    }
    if formula_transfer.legacy.unitless != 0 {
        report.losses.push(CatiaLossCode::HistoryLegacyInlineQuantityUnread.note(format!(
            "{} legacy value(s) transfer as stored numbers; their roles or types do not establish a physical quantity.",
            formula_transfer.legacy.unitless
        )));
    }
    if formula_transfer.legacy.unnamed != 0 {
        let count = u64_from_index(formula_transfer.legacy.unnamed);
        report.losses.push(
            CatiaLossCode::HistoryLegacyNamesUnresolved
                .note(format!(
                    "{count} legacy value(s) do not transfer; their names, identities, texts, or \
                     values are absent or unreadable."
                ))
                .with_count(count),
        );
    }
    let (reports, elements) = if ctx.depth() >= cadmpeg_core::decode::DecodeDepth::Design {
        let reports = crate::naming_report::read(design.bytes(), &scan.finjpl_segments);
        let elements =
            ctx.run_part(|| families::stored_elements::read(ctx, scan, &reports.read))?;
        let elements = elements.unwrap_or_else(|error| {
            report.losses.push(
                cadmpeg_ir::unknown::part::Cause::Undecoded
                    .note(format!("catia stored datum geometry is not read: {error}")),
            );
            std::collections::BTreeMap::new()
        });
        (reports, elements)
    } else {
        Default::default()
    };
    let mds = scan.main_data_stream();
    let scene = mds.and_then(container::scene_tree::SceneTree::read);
    let mut selected = crate::appearance::SelectedFaces::new();
    if ctx.depth() >= cadmpeg_core::decode::DecodeDepth::Design {
        let symbols = scene
            .as_ref()
            .zip(mds)
            .map_or_else(std::collections::BTreeMap::new, |(scene, mds)| {
                scene.symbols(mds)
            });
        let stated_design = ir.design.clone();
        let definitions = ir.model.product_definitions.clone();
        let reported = report.losses.len();
        match ctx.run_part(|| {
            crate::design_v11::project(
                ctx,
                &mut ir,
                &native,
                &modeling_graph_scope,
                &crate::design_v11::Records {
                    named: &named,
                    reports: &reports,
                    elements: &elements,
                    symbols: &symbols,
                    parameters: &formula_transfer.parameters,
                    programs: &formula_transfer.programs,
                    table: formula_transfer.table.as_ref(),
                    constraints: &design_feature_transfer.constraints,
                    operations: &design_feature_transfer.operations,
                },
                &mut report.losses,
            )
        })? {
            Err(error) => {
                ir.design = stated_design;
                ir.model.product_definitions = definitions;
                report.losses.truncate(reported);
                report.losses.push(
                    cadmpeg_ir::unknown::part::Cause::Undecoded
                        .note(format!("catia v11 design layer is not stated: {error}")),
                );
            }
            Ok(faces) => {
                selected = faces;
                let mut stated =
                    cadmpeg_ir::AnnotationBuilder::resume(std::mem::take(&mut annotations));
                crate::design_v11::mark_parameter_exactness(&ir, &mut stated)?;
                crate::design_v11::mark_inferred_booleans(&ir, &mut stated)?;
                annotations = stated.build();
            }
        }
    }
    let owners = transfer_presentation(
        ctx,
        scene.as_ref(),
        &PresentationSource {
            native: &native,
            named: &named,
            displays: &displays,
            scope: &modeling_graph_scope,
            face_starts: &face_families.population_starts,
            product: structure.as_ref(),
            selected: &selected,
        },
        &mut ir,
        &mut appearances,
        &mut annotations,
        &mut report,
    )?;
    let producers = if ir.design.scopes.is_empty() {
        Vec::new()
    } else {
        crate::design_v11::producers::read(&reports.read, &named, &native, &ir.geometry)
    };
    let unclosed_list_count = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .flat_map(|record| &record.payload.fields)
        .filter(|field| {
            matches!(
                field,
                crate::object_graph::PayloadField::List { unclosed: true, .. }
            )
        })
        .count();
    if unclosed_list_count != 0 {
        let count = u64_from_index(unclosed_list_count);
        report.losses.push(
            CatiaLossCode::HistoryObjectListEndAssumed
                .note(format!(
                    "{count} object list(s) have no token after the final member; the \
                     decoder keeps that member and ends the list there"
                ))
                .with_count(count),
        );
    }
    let nonzero_opener_count: usize = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .map(|record| record.payload.nonzero_list_openers)
        .sum();
    if nonzero_opener_count != 0 {
        let count = u64_from_index(nonzero_opener_count);
        report.losses.push(
            CatiaLossCode::HistoryObjectListOpenerAssumed
                .note(format!(
                    "{count} object list(s) carry a nonzero opener selector; the decoder reads \
                     their members and discards the opener offset"
                ))
                .with_count(count),
        );
    }
    let omitted = if ctx.depth() >= cadmpeg_core::decode::DecodeDepth::Design {
        native.store_owned(ctx, ir.native.own_mut(token))?;
        None
    } else {
        let referenced = referenced_native_records(&ir);
        let (stored, held) = native.store_referenced(ctx, ir.native.own_mut(token), &referenced)?;
        Some(format!(
            "a geometry-depth decode stores {stored} of the {held} `native.catia` records it \
             read: the records that the model names"
        ))
    };
    state_root(ctx, &mut ir)?;
    report.losses.extend(crate::design_v11::state_unproduced(
        ctx,
        &mut ir,
        token,
        crate::design_v11::current::Origins {
            owners: &owners,
            producers: &producers,
        },
    )?);
    let mut decoded = decode_result(
        ctx,
        scan,
        matched,
        ir,
        report,
        structure.as_ref(),
        (annotations, unknowns, untyped, given_up),
    )?;
    decoded.body.notes.extend(omitted);
    Ok(decoded)
}

/// The native records that a `native_ref` of the model names.
fn referenced_native_records(ir: &CadIr) -> std::collections::HashSet<String> {
    let model = &ir.model;
    model
        .appearance_bindings
        .iter()
        .filter_map(|binding| binding.native_ref.as_ref())
        .chain(
            model
                .pmi
                .iter()
                .filter_map(|annotation| annotation.native_ref.as_ref()),
        )
        .chain(
            model
                .presentation_layers
                .iter()
                .filter_map(|layer| layer.native_ref.as_ref()),
        )
        .chain(
            model
                .product_definitions
                .iter()
                .filter_map(|definition| definition.native_ref.as_ref()),
        )
        .chain(
            model
                .occurrences
                .iter()
                .filter_map(|occurrence| occurrence.native_ref.as_ref()),
        )
        .chain(
            model
                .declared_measures
                .iter()
                .filter_map(|measure| measure.native_ref.as_ref()),
        )
        .chain(
            model
                .assets
                .iter()
                .filter_map(|asset| asset.native_ref.as_ref()),
        )
        .map(|identity| identity.as_str().to_owned())
        .collect()
}

/// The losses of the parameter sets, the design tables, and the relations
/// other than formulas.
fn knowledge_losses(
    transfer: &formula::FormulaTransfer,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let mut losses = Vec::new();
    let mut charge = |count: usize, code: CatiaLossCode, message: &str| {
        if count != 0 {
            losses.push(code.note(format!("{count} {message}")));
        }
    };
    charge(
        transfer.untransferred_rule_count + transfer.inactive_rule_count,
        CatiaLossCode::HistoryRulesUntransferred,
        &format!(
            "rule(s) or law(s) do not transfer: {} are inactive, and the others have no \
             signature that names their outputs, or do not reproduce a stored output. Their text \
             stays in the native records.",
            transfer.inactive_rule_count
        ),
    );
    charge(
        transfer.unchecked_rule_count,
        CatiaLossCode::HistoryRulesUnchecked,
        "rule(s) or law(s) transfer without a check against each stored output, because their \
         text has a construct or an operand without a value.",
    );
    charge(
        transfer.law_count,
        CatiaLossCode::HistoryLawsAsPrograms,
        "law(s) transfer as programs that set their formal output from the stored value of their \
         formal input. No neutral record states a function of a formal input.",
    );
    charge(
        transfer.check_count,
        CatiaLossCode::HistoryChecksAsParameters,
        "check(s) transfer as Boolean parameters that hold the predicate. The severity and the \
         message of a check are native options.",
    );
    let (reactions, bases, optimizations) = (
        transfer.reaction_count,
        transfer.rule_base_count,
        transfer.optimization_count,
    );
    charge(
        reactions + bases + optimizations,
        CatiaLossCode::HistoryKnowledgeObjectsNative,
        &format!(
            "knowledge object(s) have no neutral record: {reactions} reaction(s), {bases} rule \
             base(s), and {optimizations} optimization set(s). Their text stays in the native \
             records."
        ),
    );
    charge(
        transfer.domain_count,
        CatiaLossCode::HistoryParameterDomainsNative,
        "parameter(s) hold their list or range of permitted values as native options.",
    );
    charge(
        transfer.native_quantity_count,
        CatiaLossCode::HistoryParameterQuantityNative,
        "parameter(s) of a quantity without a neutral form transfer with a native kind and their \
         stored numbers.",
    );
    charge(
        transfer.table.as_ref().map_or(0, |table| table.rows.len()),
        CatiaLossCode::DesignTableRowsAssumed,
        "configuration(s) are the rows of a design table, whose stored cells are read as rows \
         below one header row.",
    );
    charge(
        transfer.unstated_table_count,
        CatiaLossCode::DesignTableRowsUnstated,
        "design table(s) that bind parameters state no configuration: the table is inactive, its \
         cells are in an external sheet, its row in force does not hold the stored values, or the \
         part has several tables.",
    );
    losses
}

/// Modeling scope of a part's decoded object graphs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ModelingGraphScope {
    /// No outer container declarations: every object graph is in modeling scope.
    Unscoped,
    /// Outer declarations exist, but no single part graph is resolvable.
    Unresolved,
    /// The uniquely resolved part object graph.
    Scoped(String),
}

impl ModelingGraphScope {
    /// Reports whether an object graph identity is inside the modeling scope.
    pub(crate) fn contains(&self, graph: &str) -> bool {
        match self {
            Self::Unscoped => true,
            Self::Unresolved => false,
            Self::Scoped(part) => part == graph,
        }
    }

    /// Reports whether no outer container declaration bounds the modeling scope.
    pub(crate) fn is_unscoped(&self) -> bool {
        matches!(self, Self::Unscoped)
    }

    /// Returns the number of scoped graphs among `decoded` decoded graphs.
    fn graph_count(&self, decoded: usize) -> usize {
        match self {
            Self::Unscoped => decoded,
            Self::Unresolved => 0,
            Self::Scoped(_) => 1,
        }
    }
}

fn modeling_graph_scope(
    has_outer_declarations: bool,
    graphs: &[CatiaObjectGraph],
) -> ModelingGraphScope {
    if !has_outer_declarations {
        return ModelingGraphScope::Unscoped;
    }
    let mut part_graphs = graphs.iter().filter(|graph| {
        graph
            .outer_container
            .as_ref()
            .is_some_and(|container| container.class_name == "CATPrtCont")
    });
    let part = match (part_graphs.next(), part_graphs.next()) {
        (Some(graph), None) => Some(graph),
        // A run that no container holds is restated only as the part.
        (None, _) => graphs
            .iter()
            .find(|graph| graph.legacy_run.is_some() && graph.outer_container.is_none()),
        (Some(_), Some(_)) => None,
    };
    part.map_or(ModelingGraphScope::Unresolved, |graph| {
        ModelingGraphScope::Scoped(graph.id.clone())
    })
}

/// The single site that finishes a decode and records dialect admission loss.
///
/// Identity is authored once from the match classified at the decode entry;
/// the sealed wrapper stamps it onto the report. This function merges the
/// container-level notes and records dialect loss from that same match.
fn decode_result(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    matched: &DialectMatch,
    mut ir: CadIr,
    mut body: DecodeBody,
    structure: Option<&Structure>,
    retained: (
        Annotations,
        Vec<UnknownRecord>,
        BTreeSet<ArenaClass>,
        Vec<GivenUpPart>,
    ),
) -> Result<Decoded, CodecError> {
    let (mut annotations, unknowns, untyped, given_up) = retained;
    // The BREP buffer is `MainDataStream` followed by `SurfacicReps`; a note
    // that holds a record's position in it moves to the stream that holds the
    // record, so the retained buffer starts at offset 0 of `MainDataStream`.
    // Every other name is a decoder lane, not a stream of the file, so those
    // notes are dropped; a record retained from the whole file has none.
    let provenance = std::mem::take(&mut annotations.provenance);
    let mut builder = cadmpeg_ir::AnnotationBuilder::resume(annotations);
    if let (Some(main), Some(brep)) = (scan.main_data_stream(), scan.brep.as_ref()) {
        let main_len = u64_from_index(main.len());
        let brep_len = u64_from_index(brep.len());
        for (key, note) in provenance {
            if note.stream() != "catia:MainDataStream+SurfacicReps" {
                continue;
            }
            let Some(offset) = note.offset.filter(|offset| *offset < brep_len) else {
                continue;
            };
            let (name, offset) = if offset < main_len {
                (cadmpeg_ir::stream_name!("catia:MainDataStream"), offset)
            } else {
                (
                    cadmpeg_ir::stream_name!("catia:SurfacicReps"),
                    offset - main_len,
                )
            };
            let stream = cadmpeg_ir::annotations::StreamHandle::new(name);
            builder.note(key, &stream, offset, note.tag.as_deref());
        }
    }
    let annotations = builder.build();
    if let Some(definition) = state_root(ctx, &mut ir)? {
        if let Some(name) = scan.document_name.clone() {
            definition.source_name = Some(name);
        }
    }
    crate::assemble::state_loopless_faces(&mut ir, &mut body.losses);
    ir.source = Some(crate::assemble::source_meta(scan, matched)?);
    body.notes = crate::container::notes(scan);
    let admission = if ctx.container_only() {
        crate::product::admission(
            ctx,
            scan.document_kind,
            &scan.data,
            scan.outer
                .as_ref()
                .map(|outer| (outer, scan.outer_container_declarations.as_slice())),
        )?
    } else {
        crate::product::apply(
            ctx,
            &mut ir,
            structure,
            scan.document_name.as_deref(),
            &scan.external_references,
        )?
    };
    crate::product::record_losses(&mut body.losses, admission, scan.document_kind);
    if let Some(loss) = crate::dialect::dialect_loss(matched) {
        body.losses.push(loss);
    }
    let unread = scan
        .e5_records
        .as_ref()
        .map_or(0, crate::container::E5RecordStream::unread_early_records);
    if unread > 0 {
        body.losses
            .push(CatiaLossCode::GeometryE5EarlyRecordUnread.note(format!(
                "{unread} record(s) of the early geometry stream have no known field layout"
            )));
    }
    let unread_tail = scan
        .e5_records
        .as_ref()
        .map_or(0, crate::container::E5RecordStream::unread_early_tail);
    if unread_tail > 0 {
        body.losses
            .push(CatiaLossCode::GeometryE5EarlyRecordUnread.note(format!(
                "{unread_tail} byte(s) after the last readable record of the early geometry stream are not read"
            )));
    }
    let mut source_fidelity =
        SourceFidelity::with_annotations(annotations, Sha256Digest::digest(&scan.data));
    let ids = unknowns
        .iter()
        .map(|record| record.id().clone())
        .collect::<Vec<_>>();
    source_fidelity.attach_native_unknown_records(&mut ir, "catia", unknowns, ctx)?;
    if !untyped.is_empty() {
        for id in &ids {
            source_fidelity.mark_untyped(id.as_str(), untyped.iter().copied())?;
        }
    }
    body.losses.extend(GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
    )?);
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

/// The root definition of the document, stated where the model holds none.
fn state_root<'i>(
    ctx: &DecodeContext<'_>,
    ir: &'i mut CadIr,
) -> Result<Option<&'i mut cadmpeg_ir::products::ProductDefinition>, CodecError> {
    ir.state_root_definition(
        ctx,
        cadmpeg_ir::ids::ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("catia", "model", "product-definition"),
            cadmpeg_ir::identity_key!("root"),
        ),
        cadmpeg_ir::products::ExternalDocument::default(),
    )
}

/// The records that state how a document shows.
struct PresentationSource<'a, 'n> {
    native: &'n CatiaNative,
    named: &'a NamedRecords<'n>,
    displays: &'a [BlockDisplay<'a>],
    scope: &'a ModelingGraphScope,
    /// The first face of each standard face population.
    face_starts: &'a [usize],
    product: Option<&'a Structure>,
    /// The faces that the selection records of the part name.
    selected: &'a crate::appearance::SelectedFaces,
}

/// Give each transferred body the name, the visibility, the color and the
/// material that the part stores for it, and each design record and product
/// component its color.
/// Returns the record that owns each body, in body order.
fn transfer_presentation(
    ctx: &DecodeContext<'_>,
    tree: Option<&container::scene_tree::SceneTree>,
    stated: &PresentationSource<'_, '_>,
    ir: &mut CadIr,
    appearances: &mut Appearances,
    annotations: &mut Annotations,
    report: &mut DecodeBody,
) -> Result<Vec<Option<u32>>, CodecError> {
    let PresentationSource {
        native,
        named,
        displays,
        scope,
        face_starts,
        product,
        selected,
    } = *stated;
    let part = presentation::Part::read(native, displays, scope);
    let places = presentation::places(ir, tree, part.as_ref(), face_starts);
    if let Some(part) = &part {
        let mut stated = cadmpeg_ir::AnnotationBuilder::resume(std::mem::take(annotations));
        presentation::state_bodies(ctx, ir, &mut stated, part, &places)?;
        *annotations = stated.build();
        let materials = presentation::materials(part, &places);
        if materials.untransferred != 0 {
            report
                .losses
                .push(CatiaLossCode::AttributesMaterialUntransferred.note(format!(
                    "{} stored material name(s) do not transfer, because the name has no reading \
                     or its owner is not the part or a transferred body.",
                    materials.untransferred
                )));
        }
        if materials.part.is_some() || !materials.bodies.is_empty() {
            let described = crate::native::material::described(native, named);
            if let Some(root) = state_root(ctx, ir)?.map(|definition| definition.id.clone()) {
                let lacking = presentation::state_materials(ctx, ir, root, &materials, &described)?;
                let differs = "because it has no reading or the materials of one name differ in it";
                for (count, lacks) in [
                    (lacking.density, format!("density, {differs}")),
                    (lacking.rendering, format!("rendering, {differs}")),
                    (
                        lacking.values,
                        "values of the rendering that have no reading".to_owned(),
                    ),
                    (
                        lacking.texture,
                        "texture, because the file names an image that it does not hold".to_owned(),
                    ),
                ] {
                    if count != 0 {
                        report
                            .losses
                            .push(CatiaLossCode::AttributesMaterialUntransferred.note(format!(
                                "{count} material(s) are stated without their stored {lacks}."
                            )));
                    }
                }
            }
        }
    }
    let components = match product {
        Some(product) => state_root(ctx, ir)?
            .and_then(|root| crate::product::ColorTargets::of(product, &root.id)),
        None => None,
    };
    let colors = crate::appearance::bind_records(
        ctx,
        ir,
        appearances,
        displays,
        (part.as_ref(), &places),
        components.as_ref(),
        selected,
    )?;
    if colors.components != 0 {
        let count = u64_from_index(colors.components);
        report.losses.push(
            CatiaLossCode::AssemblyComponentColorRankAssumed
                .note(format!(
                    "{count} color(s) of a component override the colors inside it where the \
                     record passes the color, and yield to them otherwise"
                ))
                .with_count(count),
        );
    }
    for (key, count) in [
        (
            crate::coverage::DECODED_APPEARANCE_PACKET_COUNT,
            colors.decoded(),
        ),
        (
            crate::coverage::UNRESOLVED_APPEARANCE_PACKET_COUNT,
            colors.unresolved,
        ),
        (
            crate::coverage::TRANSFERRED_APPEARANCE_ASSET_COUNT,
            ir.model.appearances.len(),
        ),
        (
            crate::coverage::TRANSFERRED_APPEARANCE_BINDING_COUNT,
            ir.model.appearance_bindings.len(),
        ),
    ] {
        report.coverage.record(key, count);
    }
    let unread_blocks = displays.iter().filter(|display| !display.is_read()).count();
    let mut unread = BTreeMap::<&str, usize>::new();
    for (_, record) in displays.iter().flat_map(BlockDisplay::records) {
        for property in &record.unread {
            *unread.entry(*property).or_default() += 1;
        }
    }
    if !colors.unbound.is_empty() || unread_blocks != 0 || !unread.is_empty() {
        report
            .losses
            .push(CatiaLossCode::AttributesVisualizationUnbound.note(format!(
                "{} of {} display color(s) have no neutral target, by the class and the \
                 attribute set of their record: {}. {} other display value(s) do not transfer, by \
                 property: {}. {unread_blocks} of {} visualization value block(s) have no reading.",
                colors.unbound.values().sum::<usize>(),
                colors.decoded(),
                tally(&colors.unbound),
                unread.values().sum::<usize>(),
                tally(&unread),
                displays.len(),
            )));
    }
    Ok(places.into_iter().map(|place| place.owner).collect())
}

/// The name and the number of each entry, or `none`.
fn tally<K: std::fmt::Display>(counts: &BTreeMap<K, usize>) -> String {
    if counts.is_empty() {
        return "none".to_owned();
    }
    let entries = counts.iter().map(|(name, count)| format!("{name} {count}"));
    entries.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests;
