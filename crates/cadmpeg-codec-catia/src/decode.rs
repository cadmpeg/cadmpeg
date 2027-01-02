// SPDX-License-Identifier: Apache-2.0
//! High-level CATPart-to-IR decoding.
//!
//! [`decode`] scans the container, selects a decoder from the identified storage
//! variant, and returns the transferred model with its [`DecodeBody`]; the
//! sealed wrapper stamps the identity authored in `ir.source` onto the report.
//!
//! Partial paths preserve the reconstructed B-rep stream or complete file as an
//! [`UnknownRecord`]. Their report identifies unresolved model layers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;

use cadmpeg_core::decode::{DecodeContext, View, WorkBudget};
use cadmpeg_core::dialect::DialectMatch;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{Annotations, SourceFidelity};
use std::collections::{BTreeMap, BTreeSet, HashSet};

mod census;

use crate::appearance::Appearances;
use crate::assemble::{build_container_report, build_metadata_fallback};
use crate::container;
use crate::design_feature;
use crate::drawing::DrawingStructure;
use crate::families;
use crate::families::scan::FamilyScan;
use crate::formula;
use crate::legacy_entity::restatement::DesignSource;
use crate::legacy_entity::RunStreams;
use crate::loss::CatiaLossCode;
use crate::native::display::BlockDisplay;
use crate::native::named_records::NamedRecords;
use crate::native::{CatiaNative, CatiaObjectGraph};
use crate::object_graph::ModelingGraphScope;
use crate::pmi;
use crate::presentation;
use crate::product::structure::Structure;
use crate::sketch;

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let mut refusal = crate::nurbs::LaneRefusals::new();
    decode_over_routes(ctx, token, root, families::ROUTES, &mut refusal)
}

fn merge_standard_with_wire(
    ctx: &DecodeContext<'_>,
    mut standard: families::FamilyOutput,
    mut fallback: families::FamilyOutput,
) -> Result<families::FamilyOutput, CodecError> {
    let vertices = standard.ir.geometry.vertices.len();
    let points = standard.ir.geometry.points.len();
    let mut occupied = BTreeSet::new();
    families::map_ids(ctx, &mut standard, &mut |id| {
        occupied.insert(id.to_owned());
        Ok(id.to_owned())
    })?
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
    families::map_ids(ctx, &mut fallback, &mut |id| {
        if let Some(target) = ids.get(id) {
            return Ok(target.clone());
        }
        let mut target = id.to_owned();
        let mut serial = 0_u64;
        while occupied.contains(&target) {
            serial = serial
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("wire merge identity serial overflow"))?;
            let (namespace, key) = id
                .split_once('#')
                .ok_or_else(|| CodecError::malformed("wire identity has no key"))?;
            target = format!("{namespace}#wire-merge-{serial}/{key}");
        }
        occupied.insert(target.clone());
        ids.insert(id.to_owned(), target.clone());
        Ok(target)
    })?
    .map_err(CodecError::malformed)?;
    let renamed = |id: &str| ids.get(id).cloned().unwrap_or_else(|| id.to_owned());
    families::join(ctx, &mut standard, &mut fallback, &renamed, Some)?
        .map_err(CodecError::malformed)?;
    standard.report.notes.extend(fallback.report.notes);
    standard.report.transfer = fallback.report.transfer;
    standard.unknowns.extend(fallback.unknowns);
    if vertices > 0 || points > 0 {
        standard.report.losses.push(
            CatiaLossCode::TopologyStandardPointsUnlinked
                .note("Standard vertices and points remain unlinked to the wire edges."),
        );
    }
    standard.ir.finalize();
    Ok(standard)
}

fn decode_over_routes(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
    routes: &[families::Route],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Decoded, CodecError> {
    let mut scan = crate::families::scan::FamilyScan::read(ctx, root.window())?;
    let mut matched = crate::dialect::classify(&scan, scan.variant)?;

    if ctx.container_only() {
        let (ir, annotations, unknowns) = build_metadata_fallback(ctx, &scan, scan.variant)?;
        let mut report = build_container_report(
            &scan,
            scan.variant,
            crate::families::scan::stores_no_boundary_representation(&scan),
        );
        report.transfer = cadmpeg_ir::report::decode::DecodeTransfer::ContainerOnly {};
        return decode_result(
            ctx,
            &scan,
            &matched,
            ir,
            report,
            (None, None),
            (annotations, unknowns, Vec::new()),
        );
    }

    let applicable = routes
        .iter()
        .filter(|route| (route.applicable)(scan.variant))
        .collect::<Vec<_>>();
    let mut fell_through = Vec::new();
    for (index, route) in applicable.iter().enumerate() {
        let stated = refusal.note_count();
        let mut output = match ctx.run_part(|| {
            (route.decode)(ctx, &scan, crate::compact_mesh::stored_positions, refusal)
        })? {
            Ok(output) => output,
            Err(error) => {
                let next = index
                    .checked_add(1)
                    .and_then(|next| applicable.get(next))
                    .map_or("the metadata fallback", |next| next.name);
                fell_through.push(CatiaLossCode::SourceRouteFellThrough.note(format!(
                    "{} failed ({error}); the decode continued to {next}",
                    route.name
                )));
                continue;
            }
        };
        let mut standard_face_population = route.standard_face_population;
        if let Some(standard) = output.take_if(|out| {
            route.standard_face_population
                && out.ir.geometry.faces.is_empty()
                && out.ir.geometry.edges.is_empty()
                && out.ir.geometry.surfaces.is_empty()
        }) {
            let mut fallback_refusal = refusal.clone();
            output = match ctx.run_part(|| {
                families::try_decode_wire_fallback(ctx, &scan, &mut fallback_refusal)
            })? {
                Ok(Some(fallback)) if !fallback.ir.geometry.edges.is_empty() => {
                    *refusal = fallback_refusal;
                    standard_face_population = false;
                    Some(merge_standard_with_wire(ctx, standard, fallback)?)
                }
                Ok(_) => Some(standard),
                Err(error) => {
                    fell_through.push(CatiaLossCode::SourceRouteFellThrough.note(format!(
                        "the wire fallback failed ({error}); kept the standard route result"
                    )));
                    Some(standard)
                }
            };
        }
        if let Some(mut out) = output {
            if scan.variant == crate::variant::Variant::E5Stream && e5_result_is_incomplete(&out) {
                if let Some((nested_variant, nested)) =
                    nested_spine_after_incomplete_e5(ctx, &mut scan, &out, refusal)?
                {
                    scan.variant = nested_variant;
                    matched = crate::dialect::classify(&scan, scan.variant)?;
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
                    admitted_model_entities: out.admitted_model_entities,
                    standard_face_population,
                    face_families: out.face_families,
                    fell_through: &fell_through,
                    refusal,
                },
            );
        }
        let refused = refusal
            .note_count()
            .checked_sub(stated)
            .ok_or_else(|| CodecError::malformed("CATIA route refusal count underflow"))?;
        if refused > 0 {
            let next = index
                .checked_add(1)
                .and_then(|next| applicable.get(next))
                .map_or("the metadata fallback", |next| next.name);
            fell_through.push(CatiaLossCode::SourceRouteFellThrough.note(format!(
                "{} refused {refused} CATIA record(s) and then transferred no model; \
             the decode continued to {next}",
                route.name
            )));
        }
    }

    let (ir, annotations, unknowns) = build_metadata_fallback(ctx, &scan, scan.variant)?;
    let report = build_container_report(
        &scan,
        scan.variant,
        crate::families::scan::stores_no_boundary_representation(&scan),
    );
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
            admitted_model_entities: 0,
            standard_face_population: false,
            face_families: crate::face_family::FaceFamilies::default(),
            fell_through: &fell_through,
            refusal,
        },
    )
}

const NESTED_SPINE_ROW_REACH_MM: f64 = 1.0e-5;

const NESTED_SPINE_E5_VERTEX_REACH_MM: f64 = crate::families::ENDPOINT_MATCH_TOLERANCE_MM;

// resource-cap: MAX_NESTED_SPINE_ROW_COMPARISONS = 4
const MAX_NESTED_SPINE_ROW_COMPARISONS: usize = 1 << 24;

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
    scan: &mut FamilyScan<'_>,
    e5: &families::FamilyOutput,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<(crate::variant::Variant, families::FamilyOutput)>, CodecError> {
    let Some(nested_variant) = crate::families::scan::admitted_nested_spine_variant(ctx, scan)?
    else {
        return Ok(None);
    };
    let original = std::mem::replace(&mut scan.variant, nested_variant);
    let mut nested_refusal = refusal.clone();
    let decoded = ctx.run_part(|| families::try_decode_standard(ctx, scan, &mut nested_refusal))?;
    scan.variant = original;
    let Some(mut nested) = (match decoded {
        Ok(decoded) => decoded,
        Err(error) => {
            refusal.push_note(
                CatiaLossCode::SourceRouteFellThrough,
                format!("the nested spine fallback failed ({error}); kept the E5 result"),
            );
            return Ok(None);
        }
    }) else {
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
    match points_lie_on_rows_bounded(
        positions(e5).into_iter(),
        &positions(nested),
        NESTED_SPINE_E5_VERTEX_REACH_MM,
        MAX_NESTED_SPINE_ROW_COMPARISONS,
    ) {
        RowCheck::AllOnRows => None,
        RowCheck::Missing => Some("it has no vertex at a vertex of the E5 result"),
        RowCheck::Bounded => Some(
            "the comparison limit was reached before every vertex of the E5 result was checked",
        ),
    }
}

fn nested_spine_conflict(
    ctx: &DecodeContext<'_>,
    scan: &FamilyScan<'_>,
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
        .map(cadmpeg_ir::scalar::FinitePoint3::get)
        .collect::<Vec<_>>();
    Ok(
        match points_lie_on_rows_bounded(
            transferred,
            &stored,
            NESTED_SPINE_ROW_REACH_MM,
            MAX_NESTED_SPINE_ROW_COMPARISONS,
        ) {
            RowCheck::AllOnRows => None,
            RowCheck::Missing => Some("a vertex lies on no stored vertex row"),
            RowCheck::Bounded => {
                Some("the comparison limit was reached before every vertex was checked")
            }
        },
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowCheck {
    AllOnRows,
    Missing,
    Bounded,
}

#[cfg(test)]
fn points_lie_on_rows(points: impl Iterator<Item = Point3>, rows: &[Point3], reach: f64) -> bool {
    matches!(
        points_lie_on_rows_bounded(points, rows, reach, MAX_NESTED_SPINE_ROW_COMPARISONS),
        RowCheck::AllOnRows
    )
}

fn points_lie_on_rows_bounded(
    points: impl Iterator<Item = Point3>,
    rows: &[Point3],
    reach: f64,
    limit: usize,
) -> RowCheck {
    let grid = PointGrid::<_, 3>::of(reach, rows.iter().copied());
    let budget = WorkBudget::new(limit);
    for point in points {
        let mut found = false;
        for row in grid.around(point) {
            if !budget.charge() {
                return RowCheck::Bounded;
            }
            if rows[row].distance(point) <= reach {
                found = true;
                break;
            }
        }
        if !found {
            return RowCheck::Missing;
        }
    }
    RowCheck::AllOnRows
}

struct FinishDecodeInputs<'input0, 'input1, 'input2, 'input3> {
    scan: &'input0 FamilyScan<'input0>,
    matched: &'input1 DialectMatch,
    ir: CadIr,
    report: DecodeBody,
    annotations: Annotations,
    unknowns: Vec<UnknownRecord>,
    given_up: Vec<GivenUpPart>,
    admitted_model_entities: u64,
    standard_face_population: bool,
    face_families: crate::face_family::FaceFamilies,
    fell_through: &'input2 [cadmpeg_ir::report::loss::LossNote],
    refusal: &'input3 mut crate::nurbs::LaneRefusals,
}

fn dropped_legacy_run_count(source_runs: usize, kept_runs: usize) -> Result<usize, CodecError> {
    source_runs
        .checked_sub(kept_runs)
        .ok_or_else(|| CodecError::malformed("CATIA legacy run inventory exceeds source runs"))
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
        mut admitted_model_entities,
        standard_face_population,
        face_families,
        fell_through,
        refusal,
    } = inputs;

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
        if crate::surfacic_mesh::attach(tables, stream, &mut ir, &mut report) {
            tables_unread = false;
        }
    }
    if tables_unread {
        crate::display_mesh::charge_unreadable(&mut report);
    }
    if tables.exhausted() {
        crate::display_mesh::charge_exhausted(&mut report);
    }
    crate::mesh_owner::bind_and_orient(
        ctx,
        &mut ir,
        &mut annotations,
        &mut report.losses,
        &face_families,
    )?;
    crate::families::freeform::surface_caches::complete_rolling_balls(
        ctx,
        &mut ir,
        &mut annotations,
    )?;
    crate::edge_sections::complete(ctx, &mut ir, &mut annotations, &mut report.losses)?;
    let cached = crate::families::freeform::surface_caches::complete(
        ctx,
        &mut ir,
        &mut annotations,
        &mut report.losses,
    )?;
    if !cached.is_empty() {
        crate::edge_sections::upgrade_sampled(
            ctx,
            &mut ir,
            &mut annotations,
            &mut report.losses,
            &cached,
        )?;
    }
    crate::assemble::insert_unresolved_carrier_loss(&ir, &mut report.losses);
    report
        .losses
        .extend(crate::face_check::losses(ctx, &ir, &face_families)?);
    ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        &mut admitted_model_entities,
        "admit CATIA route entities",
    )?;
    let consolidated_record_sources = container::consolidated_record_sources(scan);
    let legacy_streams = RunStreams::of_charged(ctx, &scan.data)?;
    let legacy_runs = legacy_streams.runs();
    let design = DesignSource::new(
        ctx,
        &scan.data,
        &legacy_runs,
        scan.outer
            .as_ref()
            .map(|outer| (outer, scan.outer_container_declarations.as_slice())),
    )?;
    let pre_scanned = if std::ptr::eq(design.bytes().as_ptr(), scan.data.as_ptr())
        && design.bytes().len() == scan.data.len()
    {
        scan.take_inventory()
    } else {
        None
    };
    let native = CatiaNative::decode_with_record_sources(
        ctx,
        &scan.data,
        &design,
        &consolidated_record_sources,
        &legacy_runs,
        (&scan.edge_blocks, pre_scanned),
        refusal,
    )?;
    let native_data = if ctx.depth() >= cadmpeg_core::decode::DecodeDepth::Design {
        "CATIA native data retains"
    } else {
        "The CATIA source holds"
    };
    for note in refusal.take_notes() {
        report.losses.push(note);
    }
    given_up.extend(refusal.take_given_up(ctx, image.as_ref())?);
    let modeling_graph_scope = if matches!(
        scan.document_kind,
        crate::V5DocumentKind::CatProduct | crate::V5DocumentKind::CatDrawing
    ) && !native.object_graphs.iter().any(|graph| {
        graph
            .outer_container
            .as_ref()
            .is_some_and(|container| container.class_name == "CATPrtCont")
    }) {
        ModelingGraphScope::Unresolved
    } else {
        modeling_graph_scope(scan.has_outer_container_declarations, &native.object_graphs)
    };
    let named = NamedRecords::new(design.bytes(), &native);
    let features = isolate_section(
        ctx,
        &mut report.losses,
        "catia design features are not read",
        || design_feature::transfer_design_features(ctx, &native, &named, &modeling_graph_scope),
    )?;
    let read_features = features.is_some();
    let mut design_feature_transfer = features.unwrap_or_default();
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
    if read_features {
        isolate_section(
            ctx,
            &mut report.losses,
            "catia sketch relations are not read",
            || {
                sketch::transfer(
                    ctx,
                    &native,
                    &named,
                    &mut design_feature_transfer,
                    &modeling_graph_scope,
                )
            },
        )?;
    }
    let displays = BlockDisplay::all(&native);
    let structure = isolate_section(
        ctx,
        &mut report.losses,
        "catia product structure is not read",
        || crate::product::read(ctx, scan.document_kind, design.bytes(), &named, &displays),
    )?
    .flatten();
    let drawing = isolate_section(
        ctx,
        &mut report.losses,
        "catia drawing structure is not read",
        || crate::drawing::read(ctx, scan.document_kind, &named),
    )?
    .flatten();
    let formula_transfer = isolate_section(
        ctx,
        &mut report.losses,
        "catia parameters and formulas are not read",
        || {
            formula::transfer_parameters(
                ctx,
                &named,
                &native,
                &modeling_graph_scope,
                structure.as_ref(),
            )
        },
    )?
    .unwrap_or_default();
    let face_rows = if standard_face_population {
        scan.main_data_stream().or(scan.brep.as_deref())
    } else if scan.variant == crate::variant::Variant::E5Stream {
        scan.main_data_stream()
    } else {
        None
    };
    let mut appearances = Appearances::default();
    let mut row_colors = match face_rows {
        Some(rows) => {
            let app_len = ir.model.appearances.len();
            let bind_len = ir.model.appearance_bindings.len();
            match isolate_section(
                ctx,
                &mut report.losses,
                "catia face appearances are not read",
                || {
                    crate::appearance::bind_faces(
                        ctx,
                        &mut ir,
                        &mut appearances,
                        &face_families,
                        rows,
                    )
                },
            )? {
                Some(colors) => colors,
                None => {
                    ir.model.appearances.truncate(app_len);
                    ir.model.appearance_bindings.truncate(bind_len);
                    appearances = Appearances::default();
                    crate::appearance::RowColors::default()
                }
            }
        }
        None => crate::appearance::RowColors::default(),
    };
    if row_colors.bound == 0 && scan.variant == crate::variant::Variant::E5Stream {
        let stores = scan.main_data_streams(ctx)?;
        let app_len = ir.model.appearances.len();
        let bind_len = ir.model.appearance_bindings.len();
        let of_other = match isolate_section(
            ctx,
            &mut report.losses,
            "catia face appearances are not read",
            || {
                crate::appearance::bind_faces_of_one_store(
                    ctx,
                    &mut ir,
                    &mut appearances,
                    &face_families,
                    &stores,
                )
            },
        )? {
            Some(of_other) => of_other,
            None => {
                ir.model.appearances.truncate(app_len);
                ir.model.appearance_bindings.truncate(bind_len);
                appearances = Appearances::default();
                None
            }
        };
        row_colors = of_other.unwrap_or(row_colors);
    }
    if row_colors.unbound != 0 {
        report
            .losses
            .push(CatiaLossCode::AttributesVisualizationUnbound.note_count(
                row_colors.unbound,
                format!(
                    "{} stored face color(s) bind to no transferred face.",
                    row_colors.unbound
                ),
            ));
    }
    let (sheet_count, refused_fills) = sketch::outer_sheet::transfer(
        ctx,
        cadmpeg_core::decode::View::over_retained(design.bytes()),
        &mut ir,
        &mut annotations,
        &native,
        &modeling_graph_scope,
    )?;
    if refused_fills != 0 {
        report
            .losses
            .push(CatiaLossCode::TopologySheetFillUnread.note_count(
                refused_fills,
                format!(
                    "{refused_fills} GSMFill sheet candidate(s) could not be planned from their source boundary."
                ),
            ));
    }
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
    let objects = census::ObjectRecords::count(&native, &modeling_graph_scope)?;
    let design_objects = census::DesignObjects::count(&native)?;
    let legacy = census::LegacyRuns::count(&native)?;
    let entities = census::EntityRecords::count(&native, &formula_transfer.knowledge_expressions)?;
    let supports = census::ZeroEntitySupports::count(&native)?;
    let structurally_owned: HashSet<&str> = native
        .design_objects
        .iter()
        .filter(|object| object.owner_record.is_some())
        .flat_map(|object| object.fields.iter().map(String::as_str))
        .collect();
    let is_owned = |record: &&String| structurally_owned.contains(record.as_str());
    let formula_records = &formula_transfer.consumed_object_records;
    let formula_record_count = formula_records.iter().filter(is_owned).count();
    let principal_planes = &design_feature_transfer.principal_plane_records;
    let principal_plane_record_count = principal_planes.iter().filter(is_owned).count();
    let transferred_records: HashSet<&str> = formula_records
        .iter()
        .chain(design_feature_transfer.consumed_records())
        .filter(is_owned)
        .map(String::as_str)
        .collect();
    let is_unresolved = |record: &&String| !transferred_records.contains(record.as_str());
    let unresolved_object_record_count = native
        .object_graphs
        .iter()
        .filter(|graph| modeling_graph_scope.contains(graph.id.as_str()))
        .flat_map(|graph| &graph.records)
        .filter(|record| is_unresolved(&&record.id))
        .count();
    let unresolved_design_object_count = native
        .design_objects
        .iter()
        .filter(|object| modeling_graph_scope.contains(object.parent.as_str()))
        .filter(|object| object.fields.iter().any(|field| is_unresolved(&field)))
        .count();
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
    let transferred_revolution_count = ir
        .geometry
        .procedural_surfaces
        .iter()
        .filter(|surface| {
            surface
                .id
                .as_str()
                .starts_with("catia:consolidated:surface-revolution#")
        })
        .count();
    let coverage = &mut report.coverage;
    census::record_arenas(&native, coverage)?;
    census::record_edge_runs(&native, coverage)?;
    objects.record(coverage)?;
    design_objects.record(coverage)?;
    legacy.record(coverage);
    entities.record(coverage)?;
    supports.record(coverage)?;
    let modeling_object_record_count = objects
        .records
        .checked_sub(objects.unscoped_records)
        .ok_or_else(|| CodecError::malformed("CATIA unscoped object record count exceeds total"))?;
    coverage.extend([
        (
            crate::coverage::TRANSFERRED_CONSOLIDATED_LINE_PROFILE_COUNT,
            transferred_line_profile_count,
        ),
        (
            crate::coverage::TRANSFERRED_CONSOLIDATED_REVOLUTION_COUNT,
            transferred_revolution_count,
        ),
        (
            crate::coverage::MODELING_OBJECT_GRAPH_COUNT,
            modeling_graph_scope.graph_count(native.object_graphs.len()),
        ),
        (
            crate::coverage::MODELING_OBJECT_RECORD_COUNT,
            modeling_object_record_count,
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
            formula_record_count,
        ),
        (
            crate::coverage::TRANSFERRED_PRINCIPAL_PLANE_RECORD_COUNT,
            principal_plane_record_count,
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
    ]);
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
        report
            .losses
            .push(CatiaLossCode::GeometryLineProfileNotTransferred.note_count(
                untransferred_line_profile_count,
                format!(
                    "{untransferred_line_profile_count} consolidated line-profile record(s) retain \
             exact line geometry but were not transferred by the active geometry route."
                ),
            ));
    }
    if !native.zero_entity_support_runs.is_empty()
        || !native.zero_entity_edge_strides.is_empty()
        || !native.zero_entity_oriented_use_pairs.is_empty()
        || !native.zero_entity_vertex_incidences.is_empty()
    {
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
support_count = supports.supports,
support_pcurve_count = supports.pcurves,
support_model_curve_count = supports.model_curves,
support_model_construction_count = supports.model_constructions,
endpoint_count = supports.uv_endpoints,
model_endpoint_count = supports.model_endpoints,
model_midpoint_count = supports.model_midpoints,
face_count = supports.faces,
loop_terminal_count = supports.loop_terminals,
loop_record_count = supports.loops,
oriented_loop_member_count = supports.members,
oriented_model_endpoint_count = supports.member_endpoints,
bound_support_member_count = supports.bound_supports,
bound_edge_stride_record_count = supports.bound_edge_strides,
            )));
    }
    let reads_product = structure.is_some()
        && native.object_graphs.iter().all(|graph| {
            let container = graph.outer_container.as_ref();
            container.is_none_or(|container| container.class_name != "CATPrtCont")
        });
    let reads_drawing = drawing.is_some()
        && native.object_graphs.iter().all(|graph| {
            let container = graph.outer_container.as_ref();
            container.is_none_or(|container| container.class_name != "CATPrtCont")
        });
    if reads_product {
        report
            .losses
            .extend(crate::product::application_data_loss(&native));
    }
    if matches!(modeling_graph_scope, ModelingGraphScope::Unresolved)
        && !reads_product
        && !reads_drawing
    {
        report.losses.push(
            (CatiaLossCode::HistoryModelingScopeUnresolved).note(format!(
                "CATIA outer declarations do not unambiguously select one object graph physically \
             contained by the declared CATPrtCont stream; \
             {retained_unscoped_object_graph_count} retained object graph(s) with \
             {retained_unscoped_object_record_count} field record(s) remain outside the \
             modeling scope, and feature, formula, sketch, constraint, configuration, and \
             history authorship remains unresolved.",
                retained_unscoped_object_graph_count = objects.unscoped_graphs,
                retained_unscoped_object_record_count = objects.unscoped_records,
            )),
        );
    }
    if formula_transfer.untransferred_formula_count != 0 {
        report
            .losses
            .push(CatiaLossCode::HistoryFormulasUntransferred.note_count(
                formula_transfer.untransferred_formula_count,
                format!(
                    "{} formula(s) do not transfer, because their text has no reading, their \
                 expression does not reproduce the stored value of their output, or a record \
                 states no single input or output. Each output with a stored value transfers as a \
                 parameter without an expression.",
                    formula_transfer.untransferred_formula_count
                ),
            ));
    }
    if formula_transfer.external_formula_count != 0
        || formula_transfer.external_relation_count != 0
        || formula_transfer.external_parameter_count != 0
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
            .push(CatiaLossCode::HistoryFormulasInactive.note_count(
                formula_transfer.inactive_formula_count,
                format!(
                "{} inactive formula(s) do not transfer. They do not drive their outputs, which \
                 transfer with their stored values.",
                formula_transfer.inactive_formula_count
            ),
            ));
    }
    if formula_transfer.unchecked_formula_count != 0 {
        report
            .losses
            .push(CatiaLossCode::HistoryFormulasUnchecked.note_count(
                formula_transfer.unchecked_formula_count,
                format!(
                "{} formula(s) transfer without a check against the stored value of their output, \
                 because an operand has no read value or a function has no neutral form.",
                formula_transfer.unchecked_formula_count
            ),
            ));
    }
    if formula_transfer.assumed_unit_count != 0 {
        report
            .losses
            .push(CatiaLossCode::HistoryParameterUnitAssumed.note_count(
                formula_transfer.assumed_unit_count,
                format!(
                    "{} parameter(s) of an area, volume, mass, or density type transfer with their \
                 stored numbers read in units of the metre and the kilogram.",
                    formula_transfer.assumed_unit_count
                ),
            ));
    }
    report.losses.extend(knowledge_losses(&formula_transfer)?);
    if formula_transfer.unread_value_count != 0 {
        report
            .losses
            .push(CatiaLossCode::HistoryParameterValueUnread.note_count(
                formula_transfer.unread_value_count,
                format!(
                    "{} parameter(s) transfer without a value, because their stored value has no \
                 reading.",
                    formula_transfer.unread_value_count
                ),
            ));
    }
    let unread_parameters = formula_transfer
        .unread_set_member_count
        .checked_add(formula_transfer.legacy.unread)
        .ok_or_else(|| CodecError::malformed("CATIA unread parameter count overflow"))?;
    if unread_parameters != 0 {
        let count = u64_from_index(unread_parameters);
        report.losses.push(
            CatiaLossCode::HistoryParameterValueUnread
                .note(format!(
                    "{count} parameter-set member(s) or legacy value(s) carry no value, \
                     because their stored value has no reading or is not finite."
                ))
                .with_count(count),
        );
    }
    if unresolved_object_record_count != 0 {
        let unresolved_object_record_reference_count = objects.unresolved_references()?;
        let unresolved_formula_output_count = entities.unresolved_outputs()?;
        let unresolved_formula_parameter_dependency_count = entities.unresolved_dependencies()?;
        report.losses.push((CatiaLossCode::HistoryObjectRecordsUnresolved).note(format!(
            "{native_data} {} design object(s), {design_field_count} grouped field(s), {object_record_count} object-graph field record(s), {object_record_reference_count} payload reference(s), comprising {resolved_object_record_reference_count} resolved, {null_object_record_reference_count} null, and {unresolved_object_record_reference_count} unresolved identities, {entity_value_field_count} entity-value field(s), {entity_value_schema_selection_count} entity-value schema selection(s), {numeric_entity_value_pair_count} complete numeric entity-value pair(s), {reference_signature_count} complete reference-signature packet(s) containing {reference_signature_token_count} descriptor token(s), {numeric_entity_value_packet_count} embedded numeric entity-value packet(s), {compact_entity_value_packet_count} compact value packet(s), {layout_entity_value_packet_count} layout-bearing value packet(s), {e9_scalar_entity_value_packet_count} E9 scalar packet(s), {escaped_word_entity_suffix_count} escaped-word entity suffix(es), {token_8149_entity_suffix_count} standalone 8149 suffix token(s), {fixed_fe_f6_entity_suffix_count} fixed FE-F6 suffix frame(s), {paged_atom_state_01_entity_suffix_count} paged-atom state-01 suffix(es), {relation_expression_count} complete relation expression(s), {formula_relation_count} complete formula relation(s), comprising {resolved_formula_output_count} resolved, {null_formula_output_count} null, and {unresolved_formula_output_count} unresolved output identities, {formula_parameter_dependency_count} formula parameter symbol occurrence(s), comprising {resolved_formula_parameter_dependency_count} uniquely resolved and {unresolved_formula_parameter_dependency_count} unresolved, {definition_schema_selection_count} definition-schema selection(s), {design_object_owner_link_count} structural owner link(s), and {design_object_relation_count} exact outbound design-field relation occurrence(s), including {design_same_object_relation_count} within one design object, {design_reflexive_field_relation_count} reflexive field occurrence(s), and {design_unowned_field_relation_count} to fields without owner groups; {classified_design_object_count} design object(s) have class evidence and {unresolved_design_owner_count} owner identity or identities remain unresolved; {} typed parameter(s), {} exact formula, expression, or parameter field record(s), and {} exact principal-plane field record(s) transferred, while {unresolved_object_record_count} modeling-scope field record(s) across {unresolved_design_object_count} design object(s), neutral features with unresolved semantics, other parameters, sketch placement, geometry, profiles, constraints, configurations, and re-derivable history remain unresolved; {} sketch identity record(s) transfer.",
            native.design_objects.len(),
            formula_transfer.typed_parameter_count,
            formula_record_count,
            principal_plane_record_count,
            design_feature_transfer.sketches().count(),
design_field_count = design_objects.fields,
object_record_count = objects.records,
object_record_reference_count = objects.references,
resolved_object_record_reference_count = objects.resolved_references,
null_object_record_reference_count = objects.null_references,
entity_value_field_count = entities.value_fields,
entity_value_schema_selection_count = entities.value_selections,
numeric_entity_value_pair_count = entities.numeric_pairs,
reference_signature_count = entities.signatures,
reference_signature_token_count = entities.signature_tokens,
numeric_entity_value_packet_count = entities.numeric_packets,
compact_entity_value_packet_count = entities.compact_packets,
layout_entity_value_packet_count = entities.layout_packets,
e9_scalar_entity_value_packet_count = entities.e9_scalar_packets,
escaped_word_entity_suffix_count = entities.escaped_word_suffixes,
token_8149_entity_suffix_count = entities.token_8149_suffixes,
fixed_fe_f6_entity_suffix_count = entities.fixed_fe_f6_suffixes,
paged_atom_state_01_entity_suffix_count = entities.paged_atom_suffixes,
relation_expression_count = entities.relation_expressions,
formula_relation_count = entities.formulas,
resolved_formula_output_count = entities.resolved_outputs,
null_formula_output_count = entities.null_outputs,
formula_parameter_dependency_count = entities.dependencies,
resolved_formula_parameter_dependency_count = entities.resolved_dependencies,
definition_schema_selection_count = entities.definition_selections,
design_object_owner_link_count = design_objects.owner_links,
design_object_relation_count = design_objects.relations,
design_same_object_relation_count = design_objects.same_object_relations,
design_reflexive_field_relation_count = design_objects.reflexive_relations,
design_unowned_field_relation_count = design_objects.unowned_relations,
classified_design_object_count = design_objects.classified,
unresolved_design_owner_count = design_objects.unresolved_owners,
        )));
    }
    let dropped_legacy_run_count =
        dropped_legacy_run_count(legacy_runs.len(), native.legacy_entity_runs.len())?;
    let unrestated_run_count = native
        .legacy_entity_runs
        .iter()
        .filter(|run| {
            !native
                .object_graphs
                .iter()
                .any(|graph| graph.legacy_run == Some(run.catalog_offset))
        })
        .count()
        .checked_add(dropped_legacy_run_count)
        .ok_or_else(|| CodecError::malformed("CATIA unrestated legacy run count overflow"))?;
    if unrestated_run_count != 0 && !reads_product {
        report.losses.push((CatiaLossCode::HistoryLegacyRunsUnresolved).note(format!(
            "{native_data} {} legacy design run(s) ({dropped_legacy_run_count} dropped without monotonic file offsets or identity leads) with {legacy_schema_program_count} complete compact schema program(s), containing {legacy_schema_identifier_count} complete identifier packet(s), and {legacy_entity_identity_count} source-ordered entity identity marker(s), comprising {legacy_identity_lead_81_count} lead-81, {legacy_identity_lead_82_count} lead-82, {legacy_identity_lead_83_count} lead-83, {legacy_identity_lead_84_count} lead-84, {legacy_identity_lead_e5_count} lead-E5, and {legacy_identity_lead_fd_count} lead-FD record(s), {legacy_field_count} schema field(s), including {legacy_text_field_count} text field(s), {legacy_relation_count} typed expression/signature pair(s), {legacy_synchronous_relation_count} synchronous and {legacy_asynchronous_relation_count} asynchronous update state(s), and {legacy_typed_value_count} typed value(s), including {legacy_named_value_count} named value(s); {} legacy parameter(s) transferred, while the relation owners and parameters of {unrestated_run_count} run(s) without an object graph remain unresolved.",
            native.legacy_entity_runs.len(),
            formula_transfer.legacy.parameters,
legacy_schema_program_count = legacy.schema_programs,
legacy_schema_identifier_count = legacy.schema_identifiers,
legacy_entity_identity_count = legacy.identities,
legacy_identity_lead_81_count = legacy.lead_81,
legacy_identity_lead_82_count = legacy.lead_82,
legacy_identity_lead_83_count = legacy.lead_83,
legacy_identity_lead_84_count = legacy.lead_84,
legacy_identity_lead_e5_count = legacy.lead_e5,
legacy_identity_lead_fd_count = legacy.lead_fd,
legacy_field_count = legacy.fields,
legacy_text_field_count = legacy.text_fields,
legacy_relation_count = legacy.relations,
legacy_synchronous_relation_count = legacy.synchronous,
legacy_asynchronous_relation_count = legacy.asynchronous,
legacy_typed_value_count = legacy.typed_values,
legacy_named_value_count = legacy.named_values,
        )));
    }
    if design.unread_count() != 0 {
        let count = design.unread_count();
        report.losses.push(
            CatiaLossCode::HistoryLegacyNamesUnresolved
                .note(format!(
                    "{count} legacy field(s) or reference(s) could not be restated verbatim (unnamed role, parallel lists, malformed identifier, missing object record, or unread connector proxy)."
                ))
                .with_count(count),
        );
    }
    if formula_transfer.legacy.unitless != 0 {
        report
            .losses
            .push(CatiaLossCode::HistoryLegacyInlineQuantityUnread.note_count(
                formula_transfer.legacy.unitless,
                format!(
                    "{} legacy value(s) transfer as stored numbers; their roles or types do not establish a physical quantity.",
                    formula_transfer.legacy.unitless
                ),
            ));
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
    if mds.is_some_and(|bytes| bytes.len() >= 20 && bytes.starts_with(&[0xa3, 0xff]))
        && scene.as_ref().is_none_or(|tree| tree.truncated)
    {
        report.losses.push(
            CatiaLossCode::SourceSceneTreeUnread
                .note("the MainDataStream scene tree stopped at an unreadable node or limit"),
        );
    }
    let mut selections = crate::design_v11::Selections::default();
    let stale = crate::design_v11::stale_records(&named, &modeling_graph_scope);
    if ctx.depth() >= cadmpeg_core::decode::DecodeDepth::Design {
        let symbols = scene
            .as_ref()
            .zip(mds)
            .map_or_else(std::collections::BTreeMap::new, |(scene, mds)| {
                scene.symbols(mds)
            });
        let projected = cadmpeg_ir::changes::projection::project_layer(
            ctx,
            &cadmpeg_ir::codec_id!("catia"),
            &mut ir,
            &mut report.losses,
            |ir, losses| {
                crate::design_v11::project(
                    ctx,
                    ir,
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
                        stale: &stale,
                    },
                    losses,
                )
            },
        )?;
        if let Some(projected) = projected {
            selections = projected;
            let mut stated =
                cadmpeg_ir::AnnotationBuilder::resume(std::mem::take(&mut annotations));
            crate::design_v11::mark_parameter_exactness(&ir, &mut stated)?;
            crate::design_v11::mark_inferred_booleans(&ir, &mut stated)?;
            annotations = stated.build();
        }
    }
    let mut pmi_annotations =
        cadmpeg_ir::AnnotationBuilder::resume(std::mem::take(&mut annotations));
    let tolerance_transfer = pmi::geometric_tolerance::transfer(
        ctx,
        cadmpeg_core::decode::View::over_retained(design.bytes()),
        &mut ir,
        &mut pmi_annotations,
        &pmi::geometric_tolerance::Source {
            native: &native,
            named: &named,
            scope: &modeling_graph_scope,
            targets: &selections.targets,
        },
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
    report.losses.extend(tolerance_losses(&tolerance_transfer));
    let owners = transfer_presentation(
        ctx,
        scene.as_ref(),
        &PresentationSource {
            native: &native,
            named: &named,
            displays: &displays,
            scope: &modeling_graph_scope,
            face_families: &face_families,
            product: structure.as_ref(),
            selected: &selections.faces,
        },
        &mut ir,
        &mut appearances,
        &mut annotations,
        &mut report,
    )?;
    let producers = if ir.design.scopes.is_empty() {
        Vec::new()
    } else {
        let (producers, bounded) =
            crate::design_v11::producers::read(&reports.read, &named, &native, &ir.geometry);
        if bounded {
            report.losses.push(CatiaLossCode::DesignProducersBounded.note(
                "the producer search stopped at its tag-read allowance; remaining bodies have no stated producer",
            ));
        }
        producers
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
        .try_fold(0_usize, |acc, record| {
            acc.checked_add(record.payload.nonzero_list_openers)
                .ok_or_else(|| CodecError::malformed("CATIA nonzero list opener count overflow"))
        })?;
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
        let referenced = cadmpeg_ir::native_refs::targets(&ir.model, &ir.design, &ir.process);
        let namespace = ir.native.own_mut(token);
        let (stored, held) = native.store_referenced(ctx, namespace, &referenced)?;
        ir.native.remove_if_empty(token);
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
        &stale,
    )?);
    let mut decoded = decode_result(
        ctx,
        scan,
        matched,
        ir,
        report,
        (structure.as_ref(), drawing.as_ref()),
        (annotations, unknowns, given_up),
    )?;
    decoded.body.notes.extend(omitted);
    Ok(decoded)
}

fn tolerance_losses(
    t: &crate::pmi::geometric_tolerance::Transfer,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    [
        (t.unresolved_identity_collisions, CatiaLossCode::SourceAnnotationCollision, "Retained {} PMI candidates with conflicting neutral identities"),
        (t.unresolved_candidates, CatiaLossCode::AttributesPmiToleranceUntransferred, "Retained {} untransferred source geometric tolerances"),
        (t.unresolved_secondaries, CatiaLossCode::AttributesPmiSecondaryToleranceUntransferred, "Retained {} untransferred secondary geometric tolerance values"),
        (t.unresolved_magnitudes, CatiaLossCode::AttributesPmiMagnitudeUnresolved, "Retained {} unread magnitudes of transferred geometric tolerances"),
        (t.unresolved_target_bindings, CatiaLossCode::AttributesPmiTargetRosterUnresolved, "Retained {} unresolved PMI target-roster members in source records"),
        (t.unresolved_bindings, CatiaLossCode::AttributesPmiTopologyTargetUnresolved, "Retained {} source shape-aspect components without neutral face, edge, or plane bindings"),
        (t.unresolved_datum_systems, CatiaLossCode::AttributesPmiDatumSystemUnresolved, "Retained {} unresolved PMI datum systems in source records"),
        (t.unresolved_semantics, CatiaLossCode::AttributesPmiSemanticsUnresolved, "Retained unassigned fields for {} source geometric tolerances"),
        (t.unresolved_field_keys, CatiaLossCode::AttributesPmiFieldKeyUnresolved, "Retained unbound source field keys for {} geometric tolerances"),
        (t.unresolved_composite_links, CatiaLossCode::AttributesPmiCompositeLinkUntransferred, "Retained {} composite tolerance relationships without neutral links"),
    ]
    .into_iter()
    .filter(|(count, _, _)| *count != 0)
    .map(|(count, code, template)| code.note_count(count, template.replacen("{}", &count.to_string(), 1)))
    .collect()
}

fn knowledge_losses(
    transfer: &formula::FormulaTransfer,
) -> Result<Vec<cadmpeg_ir::report::loss::LossNote>, CodecError> {
    let mut losses = Vec::new();
    let mut charge = |count: usize, code: CatiaLossCode, message: &str| {
        if count != 0 {
            losses.push(code.note_count(count, format!("{count} {message}")));
        }
    };
    let untransferred_rules = transfer
        .untransferred_rule_count
        .checked_add(transfer.inactive_rule_count)
        .ok_or_else(|| CodecError::malformed("CATIA rule loss count overflow"))?;
    charge(
        untransferred_rules,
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
    let knowledge_objects = reactions
        .checked_add(bases)
        .and_then(|count| count.checked_add(optimizations))
        .ok_or_else(|| CodecError::malformed("CATIA knowledge object count overflow"))?;
    charge(
        knowledge_objects,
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
    Ok(losses)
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
        (None, _) => graphs
            .iter()
            .find(|graph| graph.legacy_run.is_some() && graph.outer_container.is_none()),
        (Some(_), Some(_)) => None,
    };
    part.map_or(ModelingGraphScope::Unresolved, |graph| {
        ModelingGraphScope::Scoped(graph.id.clone())
    })
}

fn decode_result(
    ctx: &DecodeContext<'_>,
    scan: &FamilyScan,
    matched: &DialectMatch,
    mut ir: CadIr,
    mut body: DecodeBody,
    sibling_structures: (Option<&Structure>, Option<&DrawingStructure>),
    retained: (Annotations, Vec<UnknownRecord>, Vec<GivenUpPart>),
) -> Result<Decoded, CodecError> {
    let (structure, drawing) = sibling_structures;
    let (mut annotations, unknowns, given_up) = retained;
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
            let (name, offset) = match offset.checked_sub(main_len) {
                None => (cadmpeg_ir::stream_name!("catia:MainDataStream"), offset),
                Some(relative) => (cadmpeg_ir::stream_name!("catia:SurfacicReps"), relative),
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
    if let Some(summary) = &scan.summary {
        if !summary.disagreeing.is_empty() {
            let properties: Vec<&str> = summary.disagreeing.iter().map(String::as_str).collect();
            body.losses
                .push(CatiaLossCode::SourceSummaryAmbiguous.note(format!(
                    "CATPropertySets records disagree on {}; the first stated value was kept",
                    properties.join(", ")
                )));
        }
    }
    for &note in &scan.scan_notes {
        match note {
            crate::container::ScanNote::PreviewUnreadable => {
                body.losses
                    .push(CatiaLossCode::MetadataPreviewUnreadable.note(
                    "the outer CATPreview stream holds non-zero bytes whose JPEG could not be read",
                ));
            }
            crate::container::ScanNote::DocumentNameAmbiguous => {
                body.losses.push(CatiaLossCode::SourceDocumentNameAmbiguous.note(
                    "CATStorageProperty identity blocks disagree on the document name; the first stated name was kept",
                ));
            }
            crate::container::ScanNote::NestedStoreBounded => {
                body.losses.push(CatiaLossCode::SourceNestedStoreBounded.note(
                    "the nested-store scan stopped at its read allowance and skipped a candidate stream",
                ));
            }
            crate::container::ScanNote::OuterStreamAmbiguous(count) => {
                body.losses
                    .push(CatiaLossCode::SourceOuterStreamAmbiguous.note_count(
                        count,
                        format!(
                            "{count} outer stream name(s) have descriptors that disagree or cannot be compared"
                        ),
                    ));
            }
        }
    }
    if !ctx.container_only() {
        if let Some(preview) = &scan.preview {
            match ctx.admit_optional(
                u64_from_index(preview.data.len()),
                1,
                "admit CATIA preview asset",
            ) {
                Ok(()) => {
                    if let Some(data) = cadmpeg_ir::assets::AssetData::new(preview.data.clone()) {
                        let id = cadmpeg_ir::assets::AssetId::compose(
                            &cadmpeg_ir::identity_namespace!("catia", "document", "asset"),
                            cadmpeg_ir::identity_key!("preview"),
                        );
                        let native_ref = ctx
                            .wants_native("catia")
                            .then(|| cadmpeg_ir::ids::Identity::new("catia:outer:preview#0").ok())
                            .flatten();
                        let asset = cadmpeg_ir::assets::Asset::try_new(
                            id,
                            Some("document preview".to_owned()),
                            Some("image/jpeg".to_owned()),
                            cadmpeg_ir::assets::AssetContent::Embedded { data },
                            native_ref,
                        )
                        .map_err(CodecError::Malformed)?;
                        ir.model.assets.push(asset);
                    }
                }
                Err(limit) => {
                    body.losses
                        .push(CatiaLossCode::PreviewAssetOmitted.note(format!(
                            "the {} budget left by the document cannot hold the preview asset",
                            limit.dimension.as_str()
                        )));
                }
            }
        }
    }
    ir.source = Some(crate::assemble::source_meta(
        scan,
        matched,
        &mut body.losses,
    )?);
    body.notes = crate::families::scan::notes(scan);
    let outer_decl = scan
        .outer
        .as_ref()
        .map(|outer| (outer, scan.outer_container_declarations.as_slice()));
    let admission = if ctx.container_only() {
        crate::product::admission(ctx, scan.document_kind, &scan.data, outer_decl)?
    } else {
        crate::product::apply(
            ctx,
            &mut ir,
            structure,
            scan.document_name.as_deref(),
            &scan.external_references,
        )?
    };
    let drawing_admission = if ctx.container_only() {
        crate::drawing::admission(ctx, scan.document_kind, &scan.data, outer_decl)?
    } else {
        crate::drawing::apply(ctx, &mut ir, drawing)?
    };
    if !matches!(
        drawing_admission,
        crate::drawing::DrawingAdmission::Transferred(_)
    ) {
        crate::product::record_losses(&mut body.losses, admission, scan.document_kind);
    }
    crate::drawing::record_losses(&mut body.losses, drawing_admission);
    if let Some(loss) = crate::dialect::dialect_loss(matched) {
        body.losses.push(loss);
    }
    let unread = scan.e5_records.as_ref().map_or(
        0,
        crate::families::scan::E5RecordStream::unread_early_records,
    );
    if unread > 0 {
        body.losses
            .push(CatiaLossCode::GeometryE5EarlyRecordUnread.note(format!(
                "{unread} record(s) of the early geometry stream have no known field layout"
            )));
    }
    let unread_tail = scan
        .e5_records
        .as_ref()
        .map_or(0, crate::families::scan::E5RecordStream::unread_early_tail);
    if unread_tail > 0 {
        body.losses
            .push(CatiaLossCode::GeometryE5EarlyRecordUnread.note(format!(
                "{unread_tail} byte(s) after the last readable record of the early geometry stream are not read"
            )));
    }
    let mut source_fidelity =
        SourceFidelity::with_annotations(annotations, Sha256Digest::digest(&scan.data));
    if ctx.depth() == cadmpeg_core::decode::DecodeDepth::Design
        && scan.document_kind == crate::V5DocumentKind::CatPart
    {
        let image = ctx.retained_copy(&scan.data, "retain CATPart source image")?;
        source_fidelity.retain_unknown_records(
            "catia",
            [UnknownRecord::retained(
                crate::ids::source_image_id(),
                0,
                image,
                Vec::new(),
            )],
        )?;
    }
    source_fidelity.attach_native_unknown_records(&mut ir, "catia", unknowns, ctx)?;
    GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
    )?;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn isolate_section<T>(
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    label: &str,
    read: impl FnOnce() -> Result<T, CodecError>,
) -> Result<Option<T>, CodecError> {
    match ctx.run_part(read)? {
        Ok(value) => Ok(Some(value)),
        Err(error) => {
            losses.push(
                cadmpeg_ir::unknown::part::Cause::Unreadable
                    .of(&error)
                    .note(format!("{label}: {error}")),
            );
            Ok(None)
        }
    }
}

fn state_root<'i>(
    ctx: &DecodeContext<'_>,
    ir: &'i mut CadIr,
) -> Result<Option<&'i mut cadmpeg_ir::products::ProductDefinition>, CodecError> {
    ir.state_root_definition(
        ctx,
        crate::design_v11::root_definition_id(),
        cadmpeg_ir::ExternalDocument::default(),
    )
}

struct PresentationSource<'a, 'n> {
    native: &'n CatiaNative,
    named: &'a NamedRecords<'n>,
    displays: &'a [BlockDisplay<'a>],
    scope: &'a ModelingGraphScope,
    face_families: &'a crate::face_family::FaceFamilies,
    product: Option<&'a Structure>,
    selected: &'a crate::design_v11::SelectedFaces,
}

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
        face_families,
        product,
        selected,
    } = *stated;
    let part = presentation::Part::read(native, displays, scope);
    let places = presentation::places(ir, tree, part.as_ref(), face_families);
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
            let slot = unread.entry(*property).or_default();
            *slot = slot.checked_add(1).ok_or_else(|| {
                CodecError::malformed("CATIA unread display property count overflow")
            })?;
        }
    }
    if !colors.unbound.is_empty() || unread_blocks != 0 || !unread.is_empty() {
        let unbound_color_count = colors.unbound.values().try_fold(0_usize, |acc, &n| {
            acc.checked_add(n)
                .ok_or_else(|| CodecError::malformed("CATIA unbound display color count overflow"))
        })?;
        let unread_value_count = unread.values().try_fold(0_usize, |acc, &n| {
            acc.checked_add(n).ok_or_else(|| {
                CodecError::malformed("CATIA unread display property count overflow")
            })
        })?;
        report
            .losses
            .push(CatiaLossCode::AttributesVisualizationUnbound.note(format!(
                "{} of {} display color(s) have no neutral target, by the class and the \
                 attribute set of their record: {}. {} other display value(s) do not transfer, by \
                 property: {}. {unread_blocks} of {} visualization value block(s) have no reading.",
                unbound_color_count,
                colors.decoded(),
                tally(&colors.unbound),
                unread_value_count,
                tally(&unread),
                displays.len(),
            )));
    }
    Ok(places.into_iter().map(|place| place.owner).collect())
}

fn tally<K: std::fmt::Display>(counts: &BTreeMap<K, usize>) -> String {
    if counts.is_empty() {
        return "none".to_owned();
    }
    let entries = counts.iter().map(|(name, count)| format!("{name} {count}"));
    entries.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests;
