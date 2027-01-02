// SPDX-License-Identifier: Apache-2.0
//! The state that the family readers parse from a container scan.
//!
//! [`FamilyScan::read`] frames the file with [`container::scan_bytes`], then
//! selects the E5 record stream, counts the `a9 03` records, and identifies
//! the storage [`Variant`] from the family grammars.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::ops::Deref;

use cadmpeg_core::bytes::find;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;

use crate::container::{
    self, coherent_e5_record_count, count_subslice, e5_record_stream_in_segments, fbb_run_ranges,
    has_counted_vertex_table, has_fbb_face_run, has_framed_analytic_marker,
    has_main_data_stream_name, outer_body_range, outer_preamble_range, property_sets, BodyExtent,
    Census, ContainerScan, FinjplSegment, InnerDir, V5DocumentKind, E5_MARKER,
};
use crate::families::consolidated::records::EdgeBlockCache;
use crate::families::e5::early_form::{self, EarlyRecords};
use crate::families::standard::point_run::PointRunSolid;
use crate::variant::Variant;
use crate::wire::records::{
    consolidated_records_in_image, stream_bytes, ConsolidatedFamily, ConsolidatedFrameFlag,
    LogicalExtents,
};

pub(crate) struct FamilyScan<'a> {
    container: ContainerScan<'a>,
    pub(crate) variant: Variant,
    pub(crate) e5_records: Option<E5RecordStream>,
    pub(crate) edge_blocks: EdgeBlockCache,
    pub(crate) point_run: PointRunSolid,
    inventory: RefCell<Option<crate::object_graph::InventoryScan>>,
}

impl<'a> Deref for FamilyScan<'a> {
    type Target = ContainerScan<'a>;

    fn deref(&self) -> &Self::Target {
        &self.container
    }
}

impl<'a> FamilyScan<'a> {
    pub(crate) fn read(
        ctx: &DecodeContext<'_>,
        data: impl Into<Cow<'a, [u8]>>,
    ) -> Result<Self, CodecError> {
        let mut container = container::scan_bytes(ctx, data)?;
        container.census.a9_records = match outer_preamble_range(&container.data) {
            Some(range) => crate::families::zero_entity::records::zero_entity_records_in_range(
                &container.data,
                range,
            )
            .len(),
            None => 0,
        };
        let outer_body = outer_body_range(&container.data);
        let e5_records = select_e5_records(
            ctx,
            &container.data,
            container.outer.as_ref(),
            outer_body.as_ref(),
            &container.finjpl_segments,
        )?;
        let point_run = PointRunSolid::default();
        let variant = identify_variant(
            ctx,
            container.inner.as_ref(),
            container.brep.as_deref(),
            container.main_data_stream(),
            &container.census,
            e5_records.is_some(),
            &point_run,
        )?;
        let variant = if matches!(variant, Variant::Unknown | Variant::ZeroEntity)
            && outer_geometry_container_holds_faces(ctx, &container)?
        {
            Variant::OuterGeometry
        } else {
            variant
        };
        let mut scan = FamilyScan {
            container,
            variant,
            e5_records,
            edge_blocks: EdgeBlockCache::default(),
            point_run,
            inventory: RefCell::new(None),
        };
        let stores_none = match scan.variant {
            Variant::Unknown => {
                unknown_stores_no_boundary_representation(&scan)
                    || product_stores_no_boundary_representation(&scan)
            }
            Variant::ZeroEntity => product_stores_no_boundary_representation(&scan),
            _ => false,
        };
        if stores_none && scan.has_outer_container_declarations {
            scan.variant = Variant::NoGeometryStore;
        }
        Ok(scan)
    }

    pub(crate) fn inventory_extents(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<[crate::checked::Extents<usize>; 3], CodecError> {
        let mut slot = self.inventory.borrow_mut();
        let inventory = match slot.as_ref() {
            Some(inventory) => inventory,
            None => slot.insert(crate::object_graph::InventoryScan::read(ctx, &self.data)?),
        };
        Ok(inventory.framed_extents())
    }

    pub(crate) fn take_inventory(&self) -> Option<crate::object_graph::InventoryScan> {
        self.inventory.borrow_mut().take()
    }

    pub(crate) fn e5_stream(&self) -> (&[u8], impl Fn(usize) -> usize + '_) {
        let records = self.e5_records.as_ref();
        let bytes = records.map_or(self.data.as_ref(), |records| records.bytes(&self.data));
        let file_offset = move |at| {
            records
                .and_then(|records| records.file_offset(at))
                .unwrap_or(at)
        };
        (bytes, file_offset)
    }
}

#[derive(Debug)]
pub(crate) struct E5RecordStream {
    extents: LogicalExtents,
    content: E5Content,
}

#[derive(Debug)]
enum E5Content {
    InFile,
    Assembled(Vec<u8>),
    /// The records of an early stream form, in the `e5 0d` form.
    Early(EarlyRecords),
}

impl E5RecordStream {
    pub(crate) fn bytes<'s>(&'s self, file: &'s [u8]) -> &'s [u8] {
        match &self.content {
            E5Content::Assembled(bytes) => bytes,
            E5Content::Early(records) => &records.bytes,
            E5Content::InFile => self.extents.borrowed(file).unwrap_or_default(),
        }
    }

    pub(crate) fn file_offset(&self, position: usize) -> Option<usize> {
        self.extents.physical(match &self.content {
            E5Content::Early(records) => records.source_offset(position)?,
            E5Content::InFile | E5Content::Assembled(_) => position,
        })
    }

    pub(crate) fn unread_early_records(&self) -> usize {
        match &self.content {
            E5Content::Early(records) => records.unread,
            E5Content::InFile | E5Content::Assembled(_) => 0,
        }
    }

    pub(crate) fn unread_early_tail(&self) -> usize {
        match &self.content {
            E5Content::Early(records) => records.unread_tail,
            E5Content::InFile | E5Content::Assembled(_) => 0,
        }
    }

    fn stores_no_face_record(&self, file: &[u8]) -> bool {
        self.unread_early_records() == 0
            && self.unread_early_tail() == 0
            && !crate::families::e5::graph::stores_boundary_records(self.bytes(file))
    }
}

pub(crate) fn select_e5_records(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    outer: Option<&InnerDir>,
    body: Option<&BodyExtent<'_>>,
    segments: &[FinjplSegment],
) -> Result<Option<E5RecordStream>, CodecError> {
    let Some(range) =
        body.and_then(|body| e5_record_stream_in_segments(data, body.range(), segments))
    else {
        return early_e5_records(ctx, data, outer);
    };
    let physical = coherent_e5_record_count(&data[range.clone()]);
    let mut best: Option<(usize, E5RecordStream)> = None;
    let mut tied = false;
    let descriptors = outer.into_iter().flat_map(|directory| {
        directory
            .descriptors
            .iter()
            .map(move |one| (directory, one))
    });
    for (directory, descriptor) in descriptors {
        let Some(extents) = descriptor.logical_extents(directory.inner, data.len()) else {
            continue;
        };
        if descriptor.extents.len() < 2 || extents.contiguous_range().is_some() {
            continue;
        }
        if !extents
            .ranges
            .iter()
            .any(|extent| extent.start < range.end && range.start < extent.end)
        {
            continue;
        }
        let bytes = extents
            .read(ctx, data, "catia_e5_stream_bytes")?
            .into_owned();
        let count = coherent_e5_record_count(&bytes);
        let best_count = best.as_ref().map_or(0, |(count, _)| *count);
        if count < physical || count < best_count {
            continue;
        }
        tied = count == best_count;
        best = Some((
            count,
            E5RecordStream {
                extents,
                content: E5Content::Assembled(bytes),
            },
        ));
    }
    if let Some((_, stream)) = best.filter(|_| !tied) {
        let length = stream.bytes(data).len();
        ctx.retain_bytes(u64_from_index(length), "catia_e5_stream_bytes")?;
        return Ok(Some(stream));
    }
    Ok(
        LogicalExtents::from_ranges(vec![range]).map(|extents| E5RecordStream {
            extents,
            content: E5Content::InFile,
        }),
    )
}

fn early_geometry_streams<'a>(
    data: &'a [u8],
    outer: Option<&'a InnerDir>,
) -> impl Iterator<Item = LogicalExtents> + 'a {
    let mut seen = HashSet::new();
    outer
        .into_iter()
        .flat_map(|outer| {
            outer
                .descriptors
                .iter()
                .filter_map(|descriptor| descriptor.logical_extents(outer.inner, data.len()))
        })
        .filter(move |extents| {
            let head = 0..early_form::HEAD.min(extents.len());
            stream_bytes(data, extents.ranges.iter().cloned(), head)
                .is_some_and(|head| early_form::has_header(&head, extents.len()))
                && seen.insert(extents.clone())
        })
}

/// The longest early geometry stream, with its records in the `e5 0d` form.
fn early_e5_records(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    outer: Option<&InnerDir>,
) -> Result<Option<E5RecordStream>, CodecError> {
    let mut best: Option<(LogicalExtents, EarlyRecords)> = None;
    for extents in early_geometry_streams(data, outer) {
        // Descriptors can overlap, and each stream is parsed, so a borrowed one is charged too.
        ctx.retain_bytes(u64_from_index(extents.len()), "catia_e5_stream_bytes")?;
        let bytes = extents.read(ctx, data, "catia_e5_stream_bytes")?;
        let Some(records) = early_form::read(&bytes) else {
            continue;
        };
        if best
            .as_ref()
            .is_none_or(|(_, longest)| records.bytes.len() > longest.bytes.len())
        {
            best = Some((extents, records));
        }
    }
    let Some((extents, records)) = best else {
        return Ok(None);
    };
    ctx.retain_bytes(u64_from_index(records.bytes.len()), "catia_e5_stream_bytes")?;
    Ok(Some(E5RecordStream {
        extents,
        content: E5Content::Early(records),
    }))
}

/// Whether a file stores no boundary-representation records.
///
/// A [`Variant::NoGeometryStore`] file stores none. An `Unknown` file is
/// described by [`unknown_stores_no_boundary_representation`], and a product by
/// [`product_stores_no_boundary_representation`].
/// An E5 file stores none when its stream holds no body record and no face
/// record other than the faces of datum planes, and the file has no FBB face
/// row, no counted vertex table, and no two adjacent `05 08 01` rows.
pub(crate) fn stores_no_boundary_representation(scan: &FamilyScan<'_>) -> bool {
    match (scan.variant, scan.e5_records.as_ref()) {
        (Variant::NoGeometryStore, _) => true,
        (Variant::Unknown, _) => unknown_stores_no_boundary_representation(scan),
        (Variant::E5Stream, Some(stream)) => {
            let mut previous_end = None;
            stream.stores_no_face_record(&scan.data)
                && scan.census.fbb_face_rows == 0
                && !has_fbb_face_run(&scan.data)
                && !has_counted_vertex_table(&scan.data)
                && !crate::wire::records::scan_vertex_record_ranges(&scan.data)
                    .any(|row| previous_end.replace(row.end) == Some(row.start))
        }
        _ => false,
    }
}

/// Whether a document without a nested store keeps face records in the outer
/// container that it declares as its geometry.
fn outer_geometry_container_holds_faces(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
) -> Result<bool, CodecError> {
    if scan.inner.is_some() {
        return Ok(false);
    }
    let Some(bytes) = crate::container::body_selection::declared_bytes(ctx, scan, "CGMGeom")?
    else {
        return Ok(false);
    };
    Ok(consolidated_records_in_image(&bytes)?.iter().any(|record| {
        record.family() == ConsolidatedFamily::B
            && record.class() == 0x5f
            && record.flag() == ConsolidatedFrameFlag::Flag03
    }))
}

fn unknown_stores_no_boundary_representation(scan: &FamilyScan<'_>) -> bool {
    scan.census.a9_records == 0
        && count_subslice(&scan.data, E5_MARKER) == 0
        && !has_framed_analytic_marker(&scan.data)
        && has_no_body_store(scan)
}

fn product_stores_no_boundary_representation(scan: &FamilyScan<'_>) -> bool {
    matches!(
        scan.document_kind,
        V5DocumentKind::CatProduct | V5DocumentKind::CatDrawing
    ) && has_no_body_store(scan)
}

fn has_no_body_store(scan: &FamilyScan<'_>) -> bool {
    scan.inner.is_none()
        && scan.brep.is_none()
        && !has_main_data_stream_name(&scan.data)
        && !has_fbb_face_run(&scan.data)
        && !has_counted_vertex_table(&scan.data)
        && find(&scan.data, &crate::visualization_table::TOKEN).is_none()
        && early_geometry_streams(&scan.data, scan.outer.as_ref())
            .next()
            .is_none()
}

/// Identify the storage variant from container-level evidence ([spec §1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#1-variant-families)).
///
/// The identification is intentionally structural: standard-nested requires an
/// FBB spine plus an admitted standard edge-table grammar; FBB-only requires
/// an admitted two-table FBB edge grammar. The delimiter byte sequence is not
/// sufficient to distinguish them because FBB-only widths one and three reuse
/// the standard delimiter. Zero-entity requires no nested container and an
/// `a9 03` family; the object-stream / E5 families are named from their record
/// census. An admitted standard edge-table grammar is a complete nested FBB
/// spine and owns route selection over a coherent E5 walk. An FBB-only grammar
/// is a partial spine; when it, or a face run without an admitted grammar,
/// coexists with a coherent E5 walk, E5 owns the route. Without that walk, a
/// closed point-run solid is standard nested, and another face run without an
/// admitted grammar leaves the object stream as the topology.
/// Anything that matches no invariant is [`Variant::Unknown`]; [`FamilyScan::read`]
/// then separates the files that store no geometry.
pub(crate) fn identify_variant(
    ctx: &DecodeContext<'_>,
    inner: Option<&InnerDir>,
    brep: Option<&[u8]>,
    main_data_stream: Option<&[u8]>,
    census: &Census,
    coherent_e5: bool,
    point_run: &PointRunSolid,
) -> Result<Variant, CodecError> {
    Ok(match (inner, brep) {
        (Some(_), Some(brep)) if census.fbb_runs > 0 => {
            let main = main_data_stream.unwrap_or(brep);
            match identify_fbb_variant(ctx, main, census)? {
                Some(Variant::StandardNested)
                    if !coherent_e5
                        || !crate::families::standard::fbb::has_compact_second_kind_table(main) =>
                {
                    Variant::StandardNested
                }
                _ if coherent_e5 => Variant::E5Stream,
                Some(variant) => variant,
                None if main_data_stream.is_some_and(|main| point_run.closes(brep, main)) => {
                    Variant::StandardNested
                }
                None => Variant::FloatPackedInnerNoFbb,
            }
        }
        _ if coherent_e5 => Variant::E5Stream,
        (None, _) => {
            if census.a9_records > 0 {
                Variant::ZeroEntity
            } else {
                Variant::Unknown
            }
        }
        (Some(_), None) => Variant::InnerNoDirectory,
        (Some(_), Some(_)) => Variant::FloatPackedInnerNoFbb,
    })
}

pub(crate) fn admitted_fbb_variant(
    ctx: &DecodeContext<'_>,
    stream: &[u8],
    fbb_runs: usize,
) -> Result<Option<Variant>, CodecError> {
    use crate::families::standard::fbb::{
        fbb_only_edge_count, fbb_population_layouts, standard_edge_count, EdgeTableForm,
    };

    let of_populations = || {
        let layouts = fbb_population_layouts(stream);
        let standard = layouts
            .iter()
            .any(|layout| layout.edge_table_form == EdgeTableForm::Standard);
        match (layouts.is_empty(), standard) {
            (true, _) => None,
            (false, true) => Some(Variant::StandardNested),
            (false, false) => Some(Variant::FbbOnly),
        }
    };
    if fbb_runs > 1 {
        if let Some(variant) = of_populations() {
            return Ok(Some(variant));
        }
    }
    if standard_edge_count(ctx, stream)?.is_some() {
        return Ok(Some(Variant::StandardNested));
    }
    if fbb_only_edge_count(stream).is_some() {
        return Ok(Some(Variant::FbbOnly));
    }
    Ok(if fbb_runs > 1 { None } else { of_populations() })
}

fn identify_fbb_variant(
    ctx: &DecodeContext<'_>,
    brep: &[u8],
    census: &Census,
) -> Result<Option<Variant>, CodecError> {
    if let Some(variant) = admitted_fbb_variant(ctx, brep, census.fbb_runs)? {
        return Ok(Some(variant));
    }
    Ok((census.edge_delimiters == 0 && census.vertex_markers > 0).then_some(Variant::FbbOnly))
}

pub(crate) fn admitted_nested_spine_variant(
    ctx: &DecodeContext<'_>,
    scan: &FamilyScan<'_>,
) -> Result<Option<Variant>, CodecError> {
    let Some(main) = scan.main_data_stream() else {
        return Ok(None);
    };
    let runs = fbb_run_ranges(main).len();
    if runs == 0 {
        return Ok(None);
    }
    let admitted = admitted_fbb_variant(ctx, main, runs)?;
    let point_run = admitted.is_none()
        && scan
            .brep
            .as_deref()
            .is_some_and(|brep| scan.point_run.closes(brep, main));
    Ok(admitted.or_else(|| point_run.then_some(Variant::StandardNested)))
}

pub(crate) fn notes(scan: &FamilyScan) -> Vec<String> {
    let mut notes = Vec::new();
    let outer_dir_end =
        match u64::from(scan.outer_dir_offset).checked_add(u64::from(scan.outer_dir_length)) {
            Some(end) => end.to_string(),
            None => "overflow".to_owned(),
        };
    let outer = format!(
        "outer V5_CFV2 container: directory offset {} + length {} = {} (file size {}); document kind: {}; variant: {}",
        scan.outer_dir_offset,
        scan.outer_dir_length,
        outer_dir_end,
        scan.data.len(),
        scan.document_kind.as_str(),
        scan.variant.description(),
    );
    notes.push(outer);

    if let Some(dir) = &scan.outer {
        let note = format!(
            "outer CATIA_V5 CB0001 directory with {} stream(s)",
            dir.descriptors.len()
        );
        notes.push(note);
    }

    match &scan.inner {
        Some(dir) => {
            let note = format!(
                "nested V5_CFV2 at file offset {} with a CATIA_V5 CB0001 directory of {} stream(s)",
                dir.header_offset,
                dir.descriptors.len(),
            );
            notes.push(note);
        }
        None => {
            let note =
                "no nested V5_CFV2 sub-container (outer-preamble record families only)".to_owned();
            notes.push(note);
        }
    }

    if scan.brep.is_some() {
        let note = format!(
            "MainDataStream census: {} FBB group(s) \
                 containing {} face row(s), {} vertex record(s), {} edge-table delimiter(s)",
            scan.census.fbb_runs,
            scan.census.fbb_face_rows,
            scan.census.vertex_markers,
            scan.census.edge_delimiters,
        );
        notes.push(note);
    }
    if scan.census.a9_records > 0 || scan.census.e5_markers > 0 {
        let note = format!(
            "record-family census: {} a9 03, {} e5 0d 03",
            scan.census.a9_records, scan.census.e5_markers
        );
        notes.push(note);
    }
    if let Some(version) = scan
        .summary
        .as_ref()
        .and_then(|summary| summary.last_save_version.as_ref())
    {
        let note = match version {
            property_sets::SaveVersion::Tagged { build_date, .. } if !build_date.is_empty() => {
                format!("last saved by CATIA {} ({build_date})", version.summary())
            }
            _ => format!("last saved by CATIA {}", version.summary()),
        };
        notes.push(note);
    }
    let note = "container-level enumeration; `decode` applies the identified storage family's \
     standard, freeform, E5, zero-entity, or metadata-fallback route"
        .to_owned();
    notes.push(note);
    notes
}
