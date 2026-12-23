//! Byte-level parsing for standard nested CATIA V5 B-rep (`FBB`) streams:
//! edge/vertex tables, trim records, packet triangles, and face parsers.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::FiniteVector;

use crate::families::standard::point_run::parse_count;
use crate::families::standard::topology::{EdgeRow, TrimRecord};
use crate::families::standard::trim_packet::{
    chain_budget, read_handle, trim_record, trim_record_layout, TRIM_KINDS,
};
use crate::layout::fbb_face_row as fbb_row;
use crate::layout::standard_edge_table_delimiter as edge_delimiter;
use std::collections::{HashMap, HashSet};

pub(super) const EDGE_DELIMITER: [u8; 8] = [0x10, 0x24, 0x04, 0xff, 0xff, 0x00, 0x00, 0x00];

/// The family digit of the edge-table delimiter at `position`.
fn edge_delimiter_family(bytes: &[u8], position: usize) -> Option<u8> {
    let delimiter = bytes.get(position..position.checked_add(edge_delimiter::LEN)?)?;
    let family = delimiter[edge_delimiter::FAMILY];
    (delimiter[0] == EDGE_DELIMITER[0]
        && family & 0x0f == 0x04
        && family >= 0x14
        && delimiter[edge_delimiter::SUFFIX..edge_delimiter::BLUE]
            == EDGE_DELIMITER[edge_delimiter::SUFFIX..edge_delimiter::BLUE])
        .then_some(family >> 4)
}

/// The delimiter family of a standard spine.
const STANDARD_DELIMITER_FAMILY: u8 = 2;
/// The delimiter family of a compact spine beside the standard one.
const COMPACT_DELIMITER_FAMILY: u8 = 1;
const VERTEX_RECORD_BYTES: usize = 3 + 3 * size_of::<f32>();

/// The counted edge tables between the face rows and the vertex table.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct EdgeTables {
    pub(crate) rows: Vec<EdgeRow>,
    /// Rows of the first table.
    first_table_rows: usize,
    /// Byte offset of the counted vertex table.
    pub(crate) vertex_table: usize,
    /// Bytes of one handle.
    pub(crate) handle_width: usize,
}

/// Number of face rows in the governing standard topology spine. The spine is
/// the unique largest contiguous stride-eight FBB run; shorter marker runs are
/// not members of this face population. Equal-largest runs leave ownership
/// unresolved.
pub(super) fn standard_face_count(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<usize>, CodecError> {
    let Some(selected) = selected_standard_run(ctx, bytes)? else {
        return Ok(None);
    };
    let layouts = fbb_population_layouts(bytes);
    if layouts.is_empty() || layouts.iter().any(|layout| layout.face_run == selected) {
        Ok(Some(selected.face_count()))
    } else {
        Ok(None)
    }
}

/// Number of physical edge rows in the admitted standard edge-table form.
///
/// The count is available without solving trim incidence or mesh topology,
/// so it can gate the independent `0x60` support-table walk.
pub(crate) fn standard_edge_count(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<usize>, CodecError> {
    let Some(face_run) = selected_standard_run(ctx, bytes)? else {
        return Ok(None);
    };
    let after_faces = face_run.after_faces();
    Ok(parse_standard_edge_tables(bytes, after_faces).map(|tables| tables.rows.len()))
}

/// Number of physical edge rows in the width-selected FBB-only tables.
pub(crate) fn fbb_only_edge_count(bytes: &[u8]) -> Option<usize> {
    let face_run = largest_fbb_run(bytes)?;
    let after_faces = face_run.after_faces();
    parse_fbb_edge_tables(bytes, after_faces).map(|tables| tables.rows.len())
}

/// RGBA display color for each positional standard face row.
pub(crate) fn standard_face_colors(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<Vec<[u8; 4]>>, CodecError> {
    let Some(face_run) = selected_standard_run(ctx, bytes)? else {
        return Ok(None);
    };
    Ok(face_run_colors(
        bytes,
        face_run.face_start(),
        face_run.face_count(),
    ))
}

/// RGBA display color for each face row of a point-run solid, which has the
/// largest run.
pub(crate) fn point_run_face_colors(bytes: &[u8]) -> Option<Vec<[u8; 4]>> {
    let run = largest_fbb_run(bytes)?;
    face_run_colors(bytes, run.face_start(), run.face_count())
}

/// RGBA display colors for each source-ordered standard face population.
pub(crate) fn standard_multi_population_face_colors(bytes: &[u8]) -> Option<Vec<Vec<[u8; 4]>>> {
    let layouts = fbb_population_layouts(bytes);
    let runs: Vec<(usize, usize)> = if layouts.len() >= 2 {
        layouts
            .iter()
            .map(|layout| (layout.face_run.face_start(), layout.face_run.face_count()))
            .collect()
    } else {
        let ranges = crate::container::fbb_run_ranges(bytes);
        if ranges.len() < 2 {
            return None;
        }
        ranges
            .into_iter()
            .map(|range| (range.start, range.len() / fbb_row::LEN))
            .collect()
    };
    let mut populations = Vec::with_capacity(runs.len());
    for (start, count) in runs {
        populations.push(face_run_colors(bytes, start, count)?);
    }
    Some(populations)
}

/// RGBA display colors of every FBB row run, concatenated in stream order.
pub(crate) fn concatenated_face_colors(bytes: &[u8]) -> Option<Vec<[u8; 4]>> {
    let mut colors = Vec::new();
    for range in crate::container::fbb_run_ranges(bytes) {
        colors.extend(face_run_colors(
            bytes,
            range.start,
            range.len() / fbb_row::LEN,
        )?);
    }
    (!colors.is_empty()).then_some(colors)
}

fn face_run_colors(bytes: &[u8], start: usize, count: usize) -> Option<Vec<[u8; 4]>> {
    let marker = bytes
        .get(start..start + fbb_row::ALPHA)
        .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())?;
    let mut colors = Vec::new();
    for index in 0..count {
        let row = bytes.get(start + index * fbb_row::LEN..start + (index + 1) * fbb_row::LEN)?;
        if row[..fbb_row::ALPHA] != marker {
            return None;
        }
        colors.push([
            row[fbb_row::RED],
            row[fbb_row::GREEN],
            row[fbb_row::BLUE],
            row[fbb_row::ALPHA],
        ]);
    }
    Some(colors)
}

/// The frame vectors of the trim packets of one face run. The edge tables
/// after the run give the handle width. A run without readable edge tables
/// takes the only width that reads its packets.
fn trim_frame_vectors(bytes: &[u8], run: &FbbFaceRun) -> Option<Vec<Option<FiniteVector<3>>>> {
    let packets = |width| parse_trim_chain(bytes, run.face_start(), run.face_count(), width);
    let records = if let Some(tables) = parse_edge_tables(bytes, run.after_faces()) {
        packets(tables.handle_width)?
    } else {
        let solutions: Vec<_> = [1, 2, 3].into_iter().filter_map(packets).collect();
        let [records] = <[Vec<TrimRecord>; 1]>::try_from(solutions).ok()?;
        records
    };
    Some(
        records
            .into_iter()
            .map(|record| record.frame_vector)
            .collect(),
    )
}

/// Unit frame vector for each positional standard trim packet. The result is
/// index-aligned with the expected face-roster population; packets without the
/// optional vector retain an empty slot. When every detected FBB population
/// has one unique trim chain and their concatenated length equals
/// `expected_face_count`, the result concatenates those population-local
/// vectors in source order; otherwise it uses the established
/// single-population selection.
pub(super) fn standard_face_frame_vectors(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    expected_face_count: usize,
) -> Result<Vec<Option<FiniteVector<3>>>, CodecError> {
    let runs = crate::container::fbb_run_ranges(bytes);
    if runs.len() > 1 {
        let mut combined = Vec::new();
        let mut complete = true;
        for range in &runs {
            let Some(vectors) = FbbFaceRun::try_new(range.start, range.len() / fbb_row::LEN)
                .and_then(|run| trim_frame_vectors(bytes, &run))
            else {
                complete = false;
                break;
            };
            combined.push(vectors);
        }
        if complete && combined.iter().map(Vec::len).sum::<usize>() == expected_face_count {
            let mut vectors = Vec::new();

            for population in combined {
                vectors.extend(population);
            }
            return Ok(vectors);
        }
    }
    let Some(face_run) = selected_standard_run(ctx, bytes)? else {
        return Ok(Vec::new());
    };
    Ok(trim_frame_vectors(bytes, &face_run).unwrap_or_default())
}

/// Return the counted vertex table of an admitted standard nested spine.
pub(super) fn standard_vertex_points(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<Vec<FinitePoint3>>, CodecError> {
    let Some(face_run) = selected_standard_run(ctx, bytes)? else {
        return Ok(None);
    };
    let after_faces = face_run.after_faces();
    Ok(parse_standard_edge_tables(bytes, after_faces)
        .and_then(|tables| parse_vertex_table(bytes, tables.vertex_table)))
}

/// Coordinates from the counted vertex table following a complete FBB-only
/// edge-table walk.
pub(super) fn fbb_only_vertex_points(bytes: &[u8]) -> Option<Vec<FinitePoint3>> {
    let face_run = largest_fbb_run(bytes)?;
    let after_faces = face_run.after_faces();
    let tables = parse_fbb_edge_tables(bytes, after_faces)?;
    parse_vertex_table(bytes, tables.vertex_table)
}

/// Whether the edges of a face run are one compact table of kind `02`.
pub(crate) fn has_compact_second_kind_table(bytes: &[u8]) -> bool {
    crate::container::fbb_run_ranges(bytes)
        .into_iter()
        .any(|run| {
            bytes
                .get(run.end..)
                .is_some_and(|tables| tables.starts_with(&[0x01, 0x02]))
                && parse_standard_edge_tables(bytes, run.end)
                    .is_some_and(|tables| tables.handle_width != 2)
        })
}

/// Stored `05 08 01` rows of every complete nested FBB population.
pub(crate) fn stored_nested_spine_points(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Vec<FinitePoint3>, CodecError> {
    let layouts = fbb_population_layouts(bytes);
    if !layouts.is_empty() {
        let mut points = Vec::new();
        for layout in &layouts {
            let table = layout
                .edge_table_form
                .parse(bytes, layout.face_run.after_faces())
                .and_then(|tables| parse_vertex_table(bytes, tables.vertex_table));
            if let Some(table) = table {
                points.extend(table);
            }
        }
        if !points.is_empty() {
            return Ok(points);
        }
    }
    if let Some(points) = standard_vertex_points(ctx, bytes)? {
        return Ok(points);
    }
    if let Some(points) = fbb_only_vertex_points(bytes) {
        return Ok(points);
    }
    let vertices = crate::families::standard::point_run::stored_vertices(bytes);
    Ok(vertices
        .into_iter()
        .filter_map(|[x, y, z]| FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, y, z)))
        .collect())
}

/// The two counted edge tables of an FBB-only spine at `position`.
pub(super) fn parse_fbb_edge_tables(bytes: &[u8], position: usize) -> Option<EdgeTables> {
    tables_of_one_width(bytes, |handle_width| {
        parse_fbb_edge_tables_width(bytes, position, handle_width)
    })
}

/// The edge tables of the one handle width whose walk ends at a complete
/// vertex table.
///
/// The first delimiter match does not decide the width, because a wrong width
/// can also reach a delimiter.
fn tables_of_one_width(
    bytes: &[u8],
    parse: impl Fn(usize) -> Option<EdgeTables>,
) -> Option<EdgeTables> {
    let mut solutions = [1, 2, 3]
        .into_iter()
        .filter_map(parse)
        .filter(|tables| vertex_table_end(bytes, tables.vertex_table).is_some());
    let solution = solutions.next()?;
    solutions.next().is_none().then_some(solution)
}

pub(super) fn parse_fbb_edge_tables_width(
    bytes: &[u8],
    mut position: usize,
    handle_width: usize,
) -> Option<EdgeTables> {
    let mut rows = Vec::new();
    let mut first_table_rows = 0;
    let mut table_count = 0;
    let mut delimiter_family = None;
    loop {
        if bytes.get(position) != Some(&0x01) {
            return None;
        }
        let kind = *bytes.get(position + 1)?;
        let expected_kind = u8::try_from(table_count + 1).ok()?;
        if kind != expected_kind {
            return None;
        }
        position += 2;
        let count = parse_count(bytes, &mut position)?;
        for _ in 0..count {
            if bytes.get(position) != Some(&0x02) {
                return None;
            }
            position += 1;
            let arity = parse_count(bytes, &mut position)?;
            if arity < 2 {
                return None;
            }
            if arity > bytes.get(position..).map_or(0, <[u8]>::len) / handle_width {
                return None;
            }
            let mut handles = Vec::new();
            for _ in 0..arity {
                handles.push(read_handle(bytes, position, handle_width)?);
                position += handle_width;
            }
            rows.push(handles);
        }
        if table_count == 0 {
            first_table_rows = rows.len();
        }
        table_count += 1;
        let family = edge_delimiter_family(bytes, position)?;
        if handle_width == 2 && family == STANDARD_DELIMITER_FAMILY {
            return None;
        }
        if delimiter_family
            .replace(family)
            .is_some_and(|value| value != family)
        {
            return None;
        }
        position += EDGE_DELIMITER.len();
        if bytes.get(position..position + 2) == Some(&[0x01, 0x06]) {
            break;
        }
    }
    (table_count == 2).then_some(EdgeTables {
        rows,
        first_table_rows,
        vertex_table: position,
        handle_width,
    })
}

fn pattern_matches_at(cycle: &[u32], pattern: &[u32], start: usize) -> bool {
    let forward = pattern
        .iter()
        .enumerate()
        .all(|(offset, handle)| cycle[(start + offset) % cycle.len()] == *handle);
    let reversed = pattern
        .iter()
        .rev()
        .enumerate()
        .all(|(offset, handle)| cycle[(start + offset) % cycle.len()] == *handle);
    forward || reversed
}

/// Contiguous fixed-width FBB face rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FbbFaceRun {
    face_start: usize,
    after_faces: usize,
}
impl FbbFaceRun {
    /// Constructs a face run with representable byte bounds.
    pub(super) fn try_new(face_start: usize, face_count: usize) -> Option<Self> {
        let after_faces = face_start.checked_add(face_count.checked_mul(fbb_row::LEN)?)?;
        Some(Self {
            face_start,
            after_faces,
        })
    }

    /// Byte offset of the first face row.
    pub(crate) fn face_start(&self) -> usize {
        self.face_start
    }

    /// Number of fixed-width face rows.
    pub(crate) fn face_count(&self) -> usize {
        (self.after_faces - self.face_start) / fbb_row::LEN
    }

    pub(crate) fn after_faces(&self) -> usize {
        self.after_faces
    }

    /// Byte offset of each face row.
    pub(super) fn rows(&self) -> impl Iterator<Item = usize> {
        (self.face_start..self.after_faces).step_by(fbb_row::LEN)
    }
}

/// The part a face row the decode builds no face for is given up as
/// (`catia.md`, Partial decode).
const FACE_ROW_PART: &str = "fbb-face-row";

/// Give up the face rows at offsets `rows` of `spine`, the main data stream
/// that the retained brep payload holds, for `cause`.
pub(super) fn give_up_face_rows(
    ctx: &DecodeContext<'_>,
    spine: &[u8],
    rows: impl IntoIterator<Item = usize>,
    cause: &str,
) -> Result<Vec<cadmpeg_ir::unknown::part::GivenUpPart>, CodecError> {
    use cadmpeg_ir::unknown::part::{DecodeParts, Part};
    let payload = cadmpeg_ir::ids::Identity::from(
        cadmpeg_ir::ids::UnknownId::mint("catia:payload:unknown#brep-stream".to_owned())
            .map_err(CodecError::malformed)?,
    );
    let code = crate::loss::CatiaLossCode::TopologyFbbRowsWithheld.kind();
    rows.into_iter()
        .filter_map(|offset| {
            Some((
                offset,
                spine.get(offset..offset.checked_add(fbb_row::LEN)?)?,
            ))
        })
        .map(|(offset, row)| {
            ctx.give_up_part(
                Part::at(
                    "catia",
                    FACE_ROW_PART,
                    cadmpeg_core::decode::u64_from_index(offset),
                    row,
                    [cadmpeg_core::decode::ArenaClass::Model],
                )
                .in_stream(
                    cadmpeg_ir::stream_name!("catia:").with_suffix("MainDataStream+SurfacicReps"),
                )
                .contained_in(payload.clone())
                .digest_only(),
                cadmpeg_ir::unknown::part::Cause::Undecoded,
                CodecError::malformed(format_args!("{code}: {cause}")),
            )
        })
        .collect()
}

/// Give up the face rows of `main`, the main data stream, outside the face
/// row runs `taken` the standard populations take.
pub(super) fn give_up_untaken_face_rows(
    ctx: &DecodeContext<'_>,
    main: &[u8],
    taken: &[FbbFaceRun],
) -> Result<Vec<cadmpeg_ir::unknown::part::GivenUpPart>, CodecError> {
    let rows = crate::container::fbb_run_ranges(main)
        .into_iter()
        .flat_map(|run| run.step_by(fbb_row::LEN))
        .filter(|row| {
            !taken
                .iter()
                .any(|run| (run.face_start..run.after_faces).contains(row))
        });
    give_up_face_rows(
        ctx,
        main,
        rows,
        "the face row lies outside every face row run a standard population takes",
    )
}

/// Find every independently source-closed standard FBB population.
///
/// The result is intentionally not reduced to the largest run. A caller that
/// has a single result may select it; a caller that has multiple results must
/// bind their carrier and incidence rosters before creating neutral bodies.
pub(super) fn standard_fbb_groups(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Vec<FbbFaceRun>, CodecError> {
    let mut groups = Vec::new();
    for range in crate::container::fbb_run_ranges(bytes) {
        if let Some(group) =
            parse_standard_group(ctx, bytes, range.start, range.len() / fbb_row::LEN)?
        {
            groups.push(group);
        }
    }
    Ok(groups)
}

/// Grammar of a population's edge tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EdgeTableForm {
    Standard,
    FbbOnly,
}

impl EdgeTableForm {
    fn parse(self, bytes: &[u8], position: usize) -> Option<EdgeTables> {
        match self {
            Self::Standard => parse_standard_edge_tables(bytes, position),
            Self::FbbOnly => parse_fbb_edge_tables(bytes, position),
        }
    }
}

/// A source-closed FBB layout. The edge and vertex counts are structural
/// population keys; they are not body selection by themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FbbPopulationLayout {
    pub(super) face_run: FbbFaceRun,
    pub(super) edge_count: usize,
    pub(super) vertex_count: usize,
    pub(crate) edge_table_form: EdgeTableForm,
}

fn vertex_table_end(bytes: &[u8], position: usize) -> Option<usize> {
    if bytes.get(position..position + 2) != Some(&[0x01, 0x06]) {
        return None;
    }
    let mut cursor = position + 2;
    let count = parse_count(bytes, &mut cursor)?;
    let end = cursor.checked_add(count.checked_mul(VERTEX_RECORD_BYTES)?)?;
    let records = bytes.get(cursor..end)?;
    for record in records.chunks_exact(VERTEX_RECORD_BYTES) {
        if record.get(..3) != Some(&[0x05, 0x08, 0x01][..]) {
            return None;
        }
        for offset in [3, 7, 11] {
            let value = View::f32_le_at(record, offset)?;
            FiniteReal::new(f64::from(value))?;
        }
    }
    Some(end)
}

/// Return one source-closed FBB population as a self-contained topology
/// spine. The slice starts at its complete trim chain and ends after its
/// counted vertex table, so the existing single-population parsers can be
/// reused without seeing neighboring populations.
pub(super) fn population_spine<'a>(
    bytes: &'a [u8],
    layout: &FbbPopulationLayout,
) -> Option<&'a [u8]> {
    let tables = layout
        .edge_table_form
        .parse(bytes, layout.face_run.after_faces())?;
    let (trim_start, _) = parse_trim_chain_start(
        bytes,
        layout.face_run.face_start(),
        layout.face_run.face_count(),
        tables.handle_width,
    )?;
    let end = vertex_table_end(bytes, tables.vertex_table)?;
    bytes.get(trim_start..end)
}

/// Find every FBB face run with a complete local trim, edge-table, and vertex
/// walk.
pub(crate) fn fbb_population_layouts(bytes: &[u8]) -> Vec<FbbPopulationLayout> {
    let mut layouts = Vec::new();
    for range in crate::container::fbb_run_ranges(bytes) {
        let Some(face_run) = FbbFaceRun::try_new(range.start, range.len() / fbb_row::LEN) else {
            continue;
        };
        let after_faces = face_run.after_faces();
        let Some((tables, edge_table_form)) = [EdgeTableForm::Standard, EdgeTableForm::FbbOnly]
            .into_iter()
            .find_map(|form| Some((form.parse(bytes, after_faces)?, form)))
        else {
            continue;
        };
        let mut count_position = tables.vertex_table + 2;
        let Some(vertex_count) = parse_count(bytes, &mut count_position) else {
            continue;
        };
        if parse_trim_chain(
            bytes,
            face_run.face_start(),
            face_run.face_count(),
            tables.handle_width,
        )
        .is_none()
        {
            continue;
        }
        layouts.push(FbbPopulationLayout {
            face_run,
            edge_count: tables.rows.len(),
            vertex_count,
            edge_table_form,
        });
    }
    layouts
}

fn parse_standard_group(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    face_start: usize,
    face_count: usize,
) -> Result<Option<FbbFaceRun>, CodecError> {
    let Some(face_run) = FbbFaceRun::try_new(face_start, face_count) else {
        return Ok(None);
    };
    let after_faces = face_run.after_faces();
    let Some(tables) = parse_standard_edge_tables(bytes, after_faces) else {
        return Ok(None);
    };
    let Some(trims) = parse_trim_chain(bytes, face_start, face_count, tables.handle_width) else {
        return Ok(None);
    };
    Ok(rows_cover_trims(ctx, &tables.rows, &trims)?.then_some(face_run))
}

pub(crate) fn selected_standard_run(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<FbbFaceRun>, CodecError> {
    let ranges = crate::container::fbb_run_ranges(bytes);
    if let [range] = ranges.as_slice() {
        // A single marker run has no competing population to disambiguate.
        return Ok(FbbFaceRun::try_new(range.start, range.len() / fbb_row::LEN));
    }
    let groups = standard_fbb_groups(ctx, bytes)?;
    Ok(match groups.as_slice() {
        [group] => Some(*group),
        [] => largest_fbb_run(bytes),
        _ => None,
    })
}

pub(crate) fn largest_fbb_run(bytes: &[u8]) -> Option<FbbFaceRun> {
    let mut best: Option<FbbFaceRun> = None;
    let mut tied = false;
    let mut position = 0;
    while position + fbb_row::LEN <= bytes.len() {
        if crate::container::is_fbb_row(&bytes[position..]) {
            let start = position;
            let mut count = 0;
            while position + fbb_row::LEN <= bytes.len()
                && crate::container::is_fbb_row(&bytes[position..])
            {
                count += 1;
                position += fbb_row::LEN;
            }
            if best.is_none_or(|run| count > run.face_count()) {
                best = Some(FbbFaceRun::try_new(start, count)?);
                tied = false;
            } else if best.is_some_and(|run| count == run.face_count()) {
                tied = true;
            }
        } else {
            position += 1;
        }
    }
    if tied {
        None
    } else {
        best
    }
}

#[cfg(test)]
mod appearance_tests {
    use super::{standard_face_colors, standard_multi_population_face_colors};

    #[test]
    fn face_colors_are_abgr_and_require_one_marker_family() {
        let bytes = [
            0xb0, 4, 4, 0xff, 0x99, 0x1f, 0x1a, 0xd1, 0xb0, 4, 4, 0xff, 0xff, 0xe0, 0x3d, 0x14,
        ];
        assert_eq!(
            crate::test_support::with_service_context(|ctx| standard_face_colors(ctx, &bytes))
                .expect("compute the standard face colors"),
            Some(vec![[0xd1, 0x1a, 0x1f, 0x99], [0x14, 0x3d, 0xe0, 0xff]])
        );
        let mut mixed = bytes;
        mixed[8] = 0x30;
        assert_eq!(
            crate::test_support::with_service_context(|ctx| standard_face_colors(ctx, &mixed))
                .expect("compute the standard face colors"),
            None
        );
    }

    #[test]
    fn population_face_colors_follow_source_ordered_runs() {
        let mut bytes = vec![
            0xb0, 4, 4, 0xff, 0xff, 0, 0, 0xd2, 0xb0, 4, 4, 0xff, 0xff, 0, 0, 0xd2,
        ];
        bytes.push(0x00);
        bytes.extend([
            0x30, 4, 4, 0xff, 0x99, 0x1f, 0x1a, 0xd1, 0x30, 4, 4, 0xff, 0xff, 0xe0, 0x3d, 0x14,
        ]);
        assert_eq!(
            standard_multi_population_face_colors(&bytes),
            Some(vec![
                vec![[0xd2, 0, 0, 0xff], [0xd2, 0, 0, 0xff]],
                vec![[0xd1, 0x1a, 0x1f, 0x99], [0x14, 0x3d, 0xe0, 0xff]],
            ])
        );
    }
}

/// The edge tables at `position` in either grammar.
pub(crate) fn parse_edge_tables(bytes: &[u8], position: usize) -> Option<EdgeTables> {
    parse_standard_edge_tables(bytes, position).or_else(|| parse_fbb_edge_tables(bytes, position))
}

/// The counted edge tables of a standard spine at `position`.
pub(super) fn parse_standard_edge_tables(bytes: &[u8], position: usize) -> Option<EdgeTables> {
    // The full standard spine uses u16be rows and may contain one or more
    // counted tables. Keep that grammar first so a malformed standard walk
    // cannot silently enter the compact form below.
    if let Some(tables) = parse_standard_edge_tables_width(bytes, position, 2) {
        if vertex_table_end(bytes, tables.vertex_table).is_some() {
            return Some(tables);
        }
    }

    // One table is the compact standard form. Two tables are the FBB-only
    // grammar.
    tables_of_one_width(bytes, |handle_width| {
        parse_standard_edge_tables_width(bytes, position, handle_width)
    })
    .filter(|tables| !tables.rows.is_empty() && tables.first_table_rows == tables.rows.len())
}

fn parse_standard_edge_tables_width(
    bytes: &[u8],
    mut position: usize,
    handle_width: usize,
) -> Option<EdgeTables> {
    let mut rows = Vec::new();
    let mut first_table_rows = None;
    loop {
        if bytes.get(position) != Some(&0x01) {
            return None;
        }
        let kind = *bytes.get(position + 1)?;
        if !matches!(kind, 0x01 | 0x02) {
            return None;
        }
        position += 2;
        let count = parse_count(bytes, &mut position)?;
        for _ in 0..count {
            if bytes.get(position) != Some(&0x02) {
                return None;
            }
            position += 1;
            let arity = parse_count(bytes, &mut position)?;
            if arity < 2 {
                return None;
            }
            if arity > bytes.get(position..).map_or(0, <[u8]>::len) / handle_width {
                return None;
            }
            let mut handles = Vec::new();
            for _ in 0..arity {
                handles.push(read_handle(bytes, position, handle_width)?);
                position += handle_width;
            }
            rows.push(handles);
        }
        let family = edge_delimiter_family(bytes, position)?;
        let compact = handle_width == 1 && first_table_rows.is_none() && kind == 0x01 && count > 0;
        let first_table_rows = *first_table_rows.get_or_insert(rows.len());
        if family == COMPACT_DELIMITER_FAMILY && compact {
            position += edge_delimiter::LEN;
            vertex_table_end(bytes, position)?;
            return Some(EdgeTables {
                rows,
                first_table_rows,
                vertex_table: position,
                handle_width,
            });
        }
        if family != STANDARD_DELIMITER_FAMILY {
            return None;
        }
        while edge_delimiter_family(bytes, position) == Some(STANDARD_DELIMITER_FAMILY) {
            position += edge_delimiter::LEN;
        }
        if bytes.get(position..position + 2) == Some(&[0x01, 0x06]) {
            return Some(EdgeTables {
                rows,
                first_table_rows,
                vertex_table: position,
                handle_width,
            });
        }
    }
}

/// The counted `05 08 01` vertex table at `position`, every coordinate
/// admitted finite.
pub(crate) fn parse_vertex_table(bytes: &[u8], mut position: usize) -> Option<Vec<FinitePoint3>> {
    let rest = bytes.get(position..)?;
    if !rest.starts_with(&[0x01, 0x06]) {
        return None;
    }
    position += 2;
    let count = parse_count(bytes, &mut position)?;
    if count > bytes.get(position..).map_or(0, <[u8]>::len) / VERTEX_RECORD_BYTES {
        return None;
    }
    let mut points = Vec::new();

    for _ in 0..count {
        if bytes.get(position..position + 3) != Some(&[0x05, 0x08, 0x01][..]) {
            return None;
        }
        position += 3;
        let mut coordinates = [FiniteReal::ZERO; 3];
        for coordinate in &mut coordinates {
            let value = View::f32_le_at(bytes, position)?;
            let finite = FiniteReal::new(f64::from(value))?;
            *coordinate = finite;
            position += 4;
        }
        let [x, y, z] = coordinates;
        points.push(FinitePoint3::from_coordinates(x, y, z));
    }
    Some(points)
}

pub(crate) fn parse_trim_chain(
    bytes: &[u8],
    end: usize,
    record_count: usize,
    width: usize,
) -> Option<Vec<TrimRecord>> {
    parse_trim_chain_start(bytes, end, record_count, width).map(|(_, records)| records)
}

fn parse_trim_chain_start(
    bytes: &[u8],
    end: usize,
    record_count: usize,
    width: usize,
) -> Option<(usize, Vec<TrimRecord>)> {
    let compact = parse_trim_chain_with_length_encoding(bytes, end, record_count, width, false);
    let wide_u16be = if width == 2 {
        parse_trim_chain_with_length_encoding(bytes, end, record_count, width, true)
    } else {
        None
    };
    match (compact, wide_u16be) {
        (Some((compact_start, compact)), Some((wide_start, wide)))
            if compact_start == wide_start && compact == wide =>
        {
            Some((compact_start, compact))
        }
        (Some(records), None) | (None, Some(records)) => Some(records),
        (None, None) | (Some(_), Some(_)) => None,
    }
}

fn parse_trim_chain_with_length_encoding(
    bytes: &[u8],
    end: usize,
    record_count: usize,
    width: usize,
    wide_u16be: bool,
) -> Option<(usize, Vec<TrimRecord>)> {
    struct Frame {
        end: usize,
        remaining: usize,
        next_predecessor: usize,
    }

    fn backtrack(frames: &mut Vec<Frame>, reversed: &mut Vec<TrimRecord>) {
        let had_parent = frames.len() > 1;
        frames.pop();
        if had_parent {
            reversed.pop();
        }
    }

    let prefix = bytes.get(..end)?;
    let budget = chain_budget(prefix.len());
    let mut predecessors = HashMap::<usize, Vec<usize>>::new();
    for start in memchr::memchr_iter(0x01, prefix) {
        let Some(&kind) = prefix.get(start + 1) else {
            continue;
        };
        if !TRIM_KINDS.contains(&kind) {
            continue;
        }
        if let Some(layout) = trim_record_layout(prefix, start, width, wide_u16be, &budget) {
            let starts = predecessors.entry(layout.end).or_default();
            starts.push(start);
        }
    }

    let mut solutions = Vec::new();
    let mut reversed = Vec::<TrimRecord>::new();
    let mut dead_states = HashSet::<(usize, usize)>::new();

    let mut frames = Vec::new();
    frames.push(Frame {
        end,
        remaining: record_count,
        next_predecessor: 0,
    });
    let mut frame_had_solution = vec![false];
    while !frames.is_empty() && solutions.len() <= 1 {
        let frame = frames.len() - 1;
        if frames[frame].remaining == 0 {
            let chain_start = frames[frame].end;
            let records = reversed.iter().rev().cloned().collect();
            solutions.push((chain_start, records));
            frame_had_solution.fill(true);
            backtrack(&mut frames, &mut reversed);
            frame_had_solution.pop();
            continue;
        }
        let predecessor = predecessors
            .get(&frames[frame].end)
            .and_then(|records| records.get(frames[frame].next_predecessor))
            .copied();
        let Some(start) = predecessor else {
            let solved = frame_had_solution.pop().unwrap_or(false);
            if !solved {
                dead_states.insert((frames[frame].end, frames[frame].remaining));
            }
            backtrack(&mut frames, &mut reversed);
            continue;
        };
        frames[frame].next_predecessor += 1;
        let remaining = frames[frame].remaining - 1;
        if dead_states.contains(&(start, remaining)) {
            continue;
        }
        let Some((record, _)) = trim_record(prefix, start, width, wide_u16be, &budget) else {
            continue;
        };
        reversed.push(record);
        frames.push(Frame {
            end: start,
            remaining,
            next_predecessor: 0,
        });
        frame_had_solution.push(false);
    }
    // An interrupted search has not shown that its one chain is unique.
    if budget.exhausted() {
        return None;
    }
    <[(usize, Vec<TrimRecord>); 1]>::try_from(solutions)
        .ok()
        .map(|[solution]| solution)
}

pub(crate) fn boundary_cycles(triangles: &[[u32; 3]]) -> Option<Vec<Vec<u32>>> {
    type FastBuildHasher = cadmpeg_ir::index::FastBuildHasher;
    let mut edge_directions = HashMap::<(u32, u32), u8, _>::with_capacity_and_hasher(
        triangles
            .len()
            .checked_mul(3)
            .map_or(triangles.len(), |edges| edges / 2 + 1),
        FastBuildHasher::default(),
    );
    // Map each oriented edge `(a, b)` to the third vertex `c` of its unique
    // oriented triangle `[a, b, c]` so pinch vertices can be decomposed by
    // walking the local triangle fan.
    let mut half_edge_opp = HashMap::<(u32, u32), u32, _>::with_capacity_and_hasher(
        triangles
            .len()
            .checked_mul(3)
            .map_or(triangles.len(), |edges| edges),
        FastBuildHasher::default(),
    );
    for &[a, b, c] in triangles {
        for (start, end, opp) in [(a, b, c), (b, c, a), (c, a, b)] {
            if start == end {
                return None;
            }
            let (edge, direction) = if start < end {
                ((start, end), 1)
            } else {
                ((end, start), 2)
            };
            if let Some(directions) = edge_directions.get_mut(&edge) {
                if *directions & direction != 0 {
                    return None;
                }
                *directions |= direction;
            } else {
                edge_directions.insert(edge, direction);
            }
            half_edge_opp.insert((start, end), opp);
        }
    }
    let mut boundary_edges = HashSet::<(u32, u32), _>::with_capacity_and_hasher(
        edge_directions.len(),
        FastBuildHasher::default(),
    );
    let mut out_map = HashMap::<u32, Vec<u32>, _>::with_capacity_and_hasher(
        edge_directions.len(),
        FastBuildHasher::default(),
    );
    for (&(low, high), &directions) in &edge_directions {
        let boundary = match directions {
            1 => Some((low, high)),
            2 => Some((high, low)),
            3 => None,
            _ => return None,
        };
        if let Some((start, end)) = boundary {
            boundary_edges.insert((start, end));
            out_map.entry(start).or_default().push(end);
        }
    }
    // Pair every incoming boundary half-edge `(prev, v)` with its unique
    // outgoing boundary half-edge `(v, next)`: directly when `out_deg(v) == 1`,
    // or by walking the oriented triangle fan around `v` across shared interior
    // edges when `out_deg(v) > 1` (pinch vertex).
    let mut next_edge = HashMap::<(u32, u32), (u32, u32), _>::with_capacity_and_hasher(
        boundary_edges.len(),
        FastBuildHasher::default(),
    );
    let mut used_out = HashSet::<(u32, u32), _>::with_capacity_and_hasher(
        boundary_edges.len(),
        FastBuildHasher::default(),
    );
    for &(prev, v) in &boundary_edges {
        let outs = out_map.get(&v)?;
        let next = if outs.len() == 1 {
            outs[0]
        } else {
            let mut cur_other = *half_edge_opp.get(&(prev, v))?;
            let mut steps = 0usize;
            loop {
                if boundary_edges.contains(&(v, cur_other)) {
                    break cur_other;
                }
                steps += 1;
                if steps > triangles.len() {
                    return None;
                }
                // Cross interior edge `(v, cur_other)` to twin `(cur_other, v)`.
                cur_other = *half_edge_opp.get(&(cur_other, v))?;
            }
        };
        if !used_out.insert((v, next)) {
            return None;
        }
        next_edge.insert((prev, v), (v, next));
    }
    let mut seen = HashSet::<(u32, u32), _>::with_capacity_and_hasher(
        boundary_edges.len(),
        FastBuildHasher::default(),
    );
    let mut sorted_edges: Vec<(u32, u32)> = boundary_edges.into_iter().collect();
    sorted_edges.sort_unstable();
    let mut cycles = Vec::new();
    for start_edge in sorted_edges {
        if !seen.insert(start_edge) {
            continue;
        }
        let mut cycle = Vec::new();
        let mut current = start_edge;
        loop {
            cycle.push(current.0);
            let &following = next_edge.get(&current)?;
            if following == start_edge {
                break;
            }
            if !seen.insert(following) {
                return None;
            }
            current = following;
        }
        let minimum = cycle
            .iter()
            .enumerate()
            .min_by_key(|(_, handle)| *handle)
            .map(|(index, _)| index)?;
        cycle.rotate_left(minimum);
        cycles.push(cycle);
    }
    cycles.sort_by(Ord::cmp);
    (!cycles.is_empty()).then_some(cycles)
}

/// Edge rows keyed by each distinct handle of their boundary pattern.
///
/// Built once for a row slice. A cycle then tests only the rows that share
/// one of its handles; a row whose pattern misses the cycle cannot place.
struct BoundaryRowIndex {
    by_handle: HashMap<u32, Vec<usize>>,
}

/// Index `rows` by boundary-pattern handle for repeated cycle covers.
fn boundary_row_index(rows: &[EdgeRow]) -> BoundaryRowIndex {
    let mut by_handle: HashMap<u32, Vec<usize>> = HashMap::new();
    for (row_index, row) in rows.iter().enumerate() {
        let mut handles = boundary_pattern(row).to_vec();
        handles.sort_unstable();
        handles.dedup();
        for handle in handles {
            by_handle.entry(handle).or_default().push(row_index);
        }
    }
    BoundaryRowIndex { by_handle }
}

fn rows_touching_cycle(
    index: &BoundaryRowIndex,
    positions: &HashMap<u32, Vec<usize>>,
) -> Vec<usize> {
    let mut seen = HashSet::new();
    let mut row_ids = Vec::new();
    for handle in positions.keys() {
        let Some(hits) = index.by_handle.get(handle) else {
            continue;
        };
        for &row_index in hits {
            if seen.insert(row_index) {
                row_ids.push(row_index);
            }
        }
    }
    row_ids.sort_unstable();
    row_ids
}

/// The part of an edge row that matches a trim boundary.
///
/// A row of two handles is a complete boundary run. The first and the last
/// handle of a longer row are flanking corners, and the handles between them
/// match the boundary.
fn boundary_pattern(row: &[u32]) -> &[u32] {
    match row {
        [_, interior @ .., _] if !interior.is_empty() => interior,
        _ => row,
    }
}

/// Whether the edge rows cover every step of every trim boundary once.
pub(super) fn rows_cover_trims(
    ctx: &DecodeContext<'_>,
    rows: &[EdgeRow],
    trims: &[TrimRecord],
) -> Result<bool, CodecError> {
    let row_index = boundary_row_index(rows);
    for trim in trims {
        let Some(cycles) = boundary_cycles(trim.packet.triangles()) else {
            return Ok(false);
        };
        for cycle in cycles {
            if !rows_cover_cycle(ctx, &cycle, rows, &row_index)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn rows_cover_cycle(
    ctx: &DecodeContext<'_>,
    cycle: &[u32],
    rows: &[EdgeRow],
    row_index: &BoundaryRowIndex,
) -> Result<bool, CodecError> {
    let length = cycle.len();
    let positions = cycle_handle_positions(cycle);
    let mut covered = ctx.alloc_filled(length, false, "catia FBB boundary coverage")?;
    for edge_row in rows_touching_cycle(row_index, &positions) {
        let row = &rows[edge_row];
        let pattern = boundary_pattern(row);
        let start = match unique_pattern_start(cycle, &positions, pattern) {
            PatternStart::Absent => continue,
            PatternStart::Ambiguous => return Ok(false),
            PatternStart::Unique(start) => start,
        };
        let first_step = if pattern.len() == row.len() {
            start
        } else {
            start + length - 1
        };
        for step in first_step..first_step + row.len() - 1 {
            if std::mem::replace(&mut covered[step % length], true) {
                return Ok(false);
            }
        }
    }
    Ok(covered.into_iter().all(|covered| covered))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PatternStart {
    Absent,
    Ambiguous,
    Unique(usize),
}

fn cycle_handle_positions(cycle: &[u32]) -> HashMap<u32, Vec<usize>> {
    let mut positions: HashMap<u32, Vec<usize>> = HashMap::with_capacity(cycle.len());
    for (index, &handle) in cycle.iter().enumerate() {
        positions.entry(handle).or_default().push(index);
    }
    positions
}

/// The one cycle start where the nonempty `pattern` reads in either direction.
fn unique_pattern_start(
    cycle: &[u32],
    positions: &HashMap<u32, Vec<usize>>,
    pattern: &[u32],
) -> PatternStart {
    let length = cycle.len();
    let mut anchor_at = 0;
    let mut anchor_count = usize::MAX;
    for (index, handle) in pattern.iter().enumerate() {
        let count = positions.get(handle).map_or(0, Vec::len);
        if count == 0 {
            return PatternStart::Absent;
        }
        if count < anchor_count {
            anchor_count = count;
            anchor_at = index;
        }
    }
    let Some(anchor_positions) = positions.get(&pattern[anchor_at]) else {
        return PatternStart::Absent;
    };
    let reverse_at = pattern.len() - 1 - anchor_at;
    let mut found = None;
    for &position in anchor_positions {
        for index in [anchor_at, reverse_at] {
            let start = start_for_anchor(length, position, index);
            if found == Some(start) || !pattern_matches_at(cycle, pattern, start) {
                continue;
            }
            if found.replace(start).is_some() {
                return PatternStart::Ambiguous;
            }
        }
    }
    found.map_or(PatternStart::Absent, PatternStart::Unique)
}

const fn start_for_anchor(length: usize, position: usize, pattern_index: usize) -> usize {
    let shift = pattern_index % length;
    if position >= shift {
        position - shift
    } else {
        position + length - shift
    }
}

#[cfg(test)]
mod cycle_cover_tests {
    use super::{
        boundary_row_index, cycle_handle_positions, rows_cover_cycle, rows_touching_cycle,
        unique_pattern_start, PatternStart,
    };

    fn aligned(cycle: &[u32], pattern: &[u32]) -> PatternStart {
        let positions = cycle_handle_positions(cycle);
        unique_pattern_start(cycle, &positions, pattern)
    }

    #[test]
    fn a_pattern_reads_in_either_direction_and_two_starts_reject() {
        assert_eq!(aligned(&[1, 2, 3, 4], &[2, 3]), PatternStart::Unique(1));
        assert_eq!(aligned(&[1, 2, 3, 4], &[1, 4]), PatternStart::Unique(3));
        assert_eq!(aligned(&[1, 2, 3, 2], &[2, 3, 2]), PatternStart::Unique(1));
        assert_eq!(
            aligned(&[1, 2, 3], &[1, 2, 3, 1, 2]),
            PatternStart::Unique(0)
        );
        assert_eq!(aligned(&[1, 2, 1, 2], &[1, 2]), PatternStart::Ambiguous);
        assert_eq!(aligned(&[1, 2], &[1, 2, 1, 2]), PatternStart::Ambiguous);
        assert_eq!(aligned(&[1, 2, 3, 4], &[9, 9]), PatternStart::Absent);
        assert_eq!(aligned(&[1, 2, 3], &[1, 2, 3, 1, 1]), PatternStart::Absent);
        assert_eq!(
            aligned(&[5, 6, 7, 5, 6, 8], &[8, 5, 6]),
            PatternStart::Unique(5)
        );
    }

    #[test]
    fn touching_rows_follow_row_order_and_skip_disjoint_patterns() {
        let rows = vec![vec![4, 5], vec![8, 9], vec![5, 6], vec![1, 4]];
        let index = boundary_row_index(&rows);
        let cycle = [4_u32, 5, 6, 7];
        assert_eq!(
            rows_touching_cycle(&index, &cycle_handle_positions(&cycle)),
            vec![0, 2, 3]
        );
        let disjoint = [7_u32, 7];
        assert!(rows_touching_cycle(&index, &cycle_handle_positions(&disjoint)).is_empty());
    }

    #[test]
    fn rows_cover_a_cycle_when_each_step_has_one_row() {
        let covers = |rows: &[Vec<u32>]| {
            crate::test_support::with_service_context(|ctx| {
                rows_cover_cycle(ctx, &[4, 5, 6, 7], rows, &boundary_row_index(rows))
            })
            .expect("bounded coverage")
        };
        // The ends of a row of three or more handles are flanking corners.
        let flanked = vec![90, 5, 6, 91];
        assert!(covers(&[flanked.clone(), vec![4, 7]]));
        assert!(covers(&[vec![6, 5], vec![6, 7], vec![4, 7], vec![5, 4]]));
        assert!(!covers(std::slice::from_ref(&flanked)));
        assert!(!covers(&[flanked, vec![4, 7], vec![4, 5]]));
        assert!(!covers(&[]));
    }
}

#[cfg(test)]
mod tests {
    use super::{boundary_cycles, fbb_row, FbbFaceRun};

    #[test]
    fn face_run_admission_checks_byte_bounds() {
        assert!(FbbFaceRun::try_new(0, usize::MAX).is_none());
        assert!(FbbFaceRun::try_new(usize::MAX, 1).is_none());
        let run = FbbFaceRun::try_new(7, 2).expect("bounded face run");
        assert_eq!(run.face_start(), 7);
        assert_eq!(run.face_count(), 2);
        assert_eq!(run.after_faces(), 7 + 2 * fbb_row::LEN);
        let empty = FbbFaceRun::try_new(usize::MAX, 0).expect("empty face run");
        assert_eq!(empty.face_count(), 0);
        assert_eq!(empty.after_faces(), usize::MAX);
    }

    #[test]
    fn boundary_cycles_cancel_opposite_triangle_edges() {
        let triangles = [[0, 1, 2], [0, 2, 3]];
        assert_eq!(boundary_cycles(&triangles), Some(vec![vec![0, 1, 2, 3]]));
    }

    #[test]
    fn boundary_cycles_reject_duplicate_directed_edges() {
        let triangles = [[0, 1, 2], [0, 1, 3]];
        assert_eq!(boundary_cycles(&triangles), None);
    }

    #[test]
    fn boundary_cycles_decompose_pinch_vertex_fan_into_disjoint_loops() {
        // Two triangles sharing only pinch vertex 0 form two separate loops
        // around the pinch vertex.
        let triangles = [[0, 1, 2], [0, 3, 4]];
        let mut cycles = boundary_cycles(&triangles).expect("pinch vertex loops decompose cleanly");
        cycles.sort();
        assert_eq!(cycles, vec![vec![0, 1, 2], vec![0, 3, 4]]);
    }
}

#[cfg(test)]
mod delimiter_tests {
    use super::{
        parse_fbb_edge_tables_width, parse_standard_edge_tables, parse_standard_edge_tables_width,
        parse_vertex_table, EDGE_DELIMITER,
    };
    use cadmpeg_ir::units::FinitePoint3;

    fn table(width: usize, kinds: &[u8], family: u8, arity: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        for &kind in kinds {
            bytes.extend_from_slice(&[1, kind, 1, 2, arity]);
            for handle in 0..arity {
                let encoded = u32::from(handle).to_be_bytes();
                bytes.extend_from_slice(&encoded[4 - width..]);
            }
            let mut delimiter = EDGE_DELIMITER;
            delimiter[1] = (family << 4) | 4;
            bytes.extend_from_slice(&delimiter);
        }
        bytes.extend_from_slice(&[1, 6, 1, 5, 8, 1]);
        bytes.extend_from_slice(&[0; 12]);
        bytes
    }

    #[test]
    fn family_one_closes_one_byte_kind_one_table_into_vertices() {
        for arity in [2, 3, 5] {
            let bytes = table(1, &[1], 1, arity);
            let tables = parse_standard_edge_tables(&bytes, 0).expect("closed one-byte table");
            assert_eq!(tables.handle_width, 1);
            assert_eq!(tables.rows, [(0..u32::from(arity)).collect::<Vec<_>>()]);
            assert_eq!(
                parse_vertex_table(&bytes, tables.vertex_table),
                Some(vec![FinitePoint3::ZERO])
            );
            assert!(parse_fbb_edge_tables_width(&bytes, 0, 1).is_none());
        }
    }

    #[test]
    fn standard_delimiter_closes_one_byte_full_form_rows() {
        for arity in [2, 3, 5] {
            let bytes = table(1, &[1], 2, arity);
            let tables = parse_standard_edge_tables(&bytes, 0).expect("closed one-byte table");
            assert_eq!(tables.handle_width, 1);
            assert_eq!(tables.rows.len(), 1);
            assert_eq!(
                parse_vertex_table(&bytes, tables.vertex_table),
                Some(vec![FinitePoint3::ZERO])
            );
        }
        assert!(parse_standard_edge_tables(&table(1, &[1, 2], 2, 3), 0).is_none());
        let mut points = vec![0x01, 0x01, 0x01, 0x03, 0x02, 0x01];
        points.extend_from_slice(&[0; 24]);
        points.extend_from_slice(&EDGE_DELIMITER);
        points.extend_from_slice(&[0x01, 0x06, 0x01, 0x05, 0x08, 0x01]);
        points.extend_from_slice(&[0; 12]);
        assert!(parse_standard_edge_tables(&points, 0).is_none());
    }

    #[test]
    fn one_table_of_either_kind_holds_three_byte_full_form_rows() {
        for kind in [1, 2] {
            for arity in [2, 3, 5] {
                let bytes = table(3, &[kind], 2, arity);
                let tables =
                    parse_standard_edge_tables(&bytes, 0).expect("closed three-byte table");
                assert_eq!((tables.handle_width, tables.first_table_rows), (3, 1));
                assert_eq!(tables.rows, [(0..u32::from(arity)).collect::<Vec<_>>()]);
            }
        }
    }

    #[test]
    fn family_one_requires_one_table_one_byte_handles_and_closed_vertices() {
        for (width, kinds) in [(2, vec![1]), (3, vec![1]), (1, vec![2]), (1, vec![1, 2])] {
            let bytes = table(width, &kinds, 1, 2);
            assert!(parse_standard_edge_tables_width(&bytes, 0, width).is_none());
        }
        let bytes = table(1, &[1], 1, 3);
        for end in bytes.len() - 15..bytes.len() {
            assert!(parse_standard_edge_tables(&bytes[..end], 0).is_none());
        }
        for offset in 8..13 {
            let mut invalid = bytes.clone();
            invalid[offset] ^= 1;
            assert!(parse_standard_edge_tables(&invalid, 0).is_none());
        }
    }

    #[test]
    fn delimiter_color_does_not_select_the_grammar() {
        for bytes in [table(1, &[1], 1, 3), table(1, &[1], 2, 3)] {
            let expected = parse_standard_edge_tables(&bytes, 0);
            assert!(expected.is_some());
            let mut colored = bytes;
            colored[13..16].copy_from_slice(&[0x80, 0xff, 0x40]);
            assert_eq!(parse_standard_edge_tables(&colored, 0), expected);
        }
    }

    #[test]
    fn one_table_of_either_kind_and_any_width_is_a_compact_spine() {
        for (width, kind) in [(1, 2), (3, 1), (3, 2)] {
            let bytes = table(width, &[kind], 2, 3);
            let tables = parse_standard_edge_tables(&bytes, 0).expect("closed compact table");
            assert_eq!(tables.handle_width, width);
            assert_eq!(tables.rows, [[0, 1, 2]]);
        }
    }

    #[test]
    fn canonical_and_fbb_only_delimiters_keep_their_grammars() {
        for width in [1, 2, 3] {
            let compact = table(width, &[1], 2, 2);
            let tables = parse_standard_edge_tables(&compact, 0).expect("canonical compact table");
            assert_eq!(tables.handle_width, width);
            let family = if width == 2 { 1 } else { 2 };
            let paired = table(width, &[1, 2], family, 3);
            let tables =
                parse_fbb_edge_tables_width(&paired, 0, width).expect("separate two-table grammar");
            assert_eq!(tables.handle_width, width);
            assert_eq!([tables.first_table_rows, tables.rows.len()], [1, 2]);
        }
        let full = table(2, &[1, 2], 2, 3);
        let tables = parse_standard_edge_tables(&full, 0).expect("full standard grammar");
        assert_eq!(tables.handle_width, 2);
        assert_eq!([tables.first_table_rows, tables.rows.len()], [1, 2]);
    }
}
