// SPDX-License-Identifier: Apache-2.0
//! Complete spline interpolation rows with stored or preceding-row extents.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;

use super::fillet::{read_named_field_prefix, read_scalars_with, skip_optional_ref, ScalarLane};
use super::row_prefix::positional_body_start;
use super::{surface_array_frames, SplineReplayPrototypes, SurfaceKind, SurfaceRow};
use crate::interpolation_grid::InterpolationGrid;
use crate::psb;

const ARRAYS: [&str; 6] = [
    "i_points",
    "end_u_tangts",
    "end_v_tangts",
    "end_uv_deriv",
    "u_params",
    "v_params",
];
const EPS_POINT_IN_BOX: f64 = 1.0e-9;
type Extents = [usize; 6];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SplineRow {
    pub(crate) grid: InterpolationGrid,
    pub(crate) named: bool,
    pub(crate) inherited_extents: bool,
    end: usize,
}

fn field(body: &[u8], cursor: usize, name: &str, named: bool) -> Option<usize> {
    if named {
        read_named_field_prefix(body, cursor, name).map(|(_, end)| end)
    } else {
        Some(cursor)
    }
}

fn close(body: &[u8], cursor: usize, named: bool) -> Option<()> {
    let cursor = if named {
        body.get(cursor..)?
            .starts_with(&[0xf1, psb::token::ENTITY_REF])
            .then_some(())?;
        skip_optional_ref(body, cursor.checked_add(1)?)?
    } else {
        cursor
    };
    (body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())
}

fn points_in_box(envelope: &[f64], points: &[f64]) -> Option<()> {
    let &[_, _, _, _, x0, y0, z0, x1, y1, z1] = envelope else {
        return None;
    };
    points
        .chunks_exact(3)
        .all(|point| {
            point
                .iter()
                .zip([[x0, x1], [y0, y1], [z0, z1]])
                .all(|(value, [a, b])| {
                    let tolerance = EPS_POINT_IN_BOX * a.abs().max(b.abs()).max(1.0);
                    *value >= a.min(b) - tolerance && *value <= a.max(b) + tolerance
                })
        })
        .then_some(())
}

fn vectors(values: &[f64]) -> Vec<[f64; 3]> {
    values
        .chunks_exact(3)
        .filter_map(|chunk| {
            let &[x, y, z] = chunk else {
                return None;
            };
            Some([x, y, z])
        })
        .collect()
}

struct RowArrays {
    values: [Vec<f64>; 6],
    extents: Extents,
    named: bool,
    inherited: bool,
    end: usize,
}

fn header(body: &[u8]) -> Option<(Vec<f64>, bool, usize)> {
    let (envelope, end) = read_scalars_with(body, 0, 10, ScalarLane::SurfaceRow)?;
    let cursor = skip_optional_ref(body, end)?;
    let named = body.get(cursor) == Some(&psb::token::NAMED_RECORD);
    let cursor = field(body, cursor, "srf_prim_ptr(splsrf)", named)?;
    (body.get(cursor) == Some(&psb::token::COMPOUND_CLOSE)).then_some(())?;
    let mut cursor = field(body, cursor.checked_add(1)?, "tan_cond", named)?;
    if named {
        body.get(cursor..)?.starts_with(&[0xf8, 2]).then_some(())?;
        cursor = cursor.checked_add(2)?;
    }
    body.get(cursor..)?
        .starts_with(&[0x00, 0xe4])
        .then_some(())?;
    cursor = cursor.checked_add(2)?;
    Some((envelope, named, cursor))
}

fn arrays(body: &[u8], previous: Option<Extents>) -> Option<RowArrays> {
    let (envelope, named, mut cursor) = header(body)?;
    let mut values: [Vec<f64>; 6] = Default::default();
    let mut extents = [0; 6];
    let mut inherited = false;
    for (index, name) in ARRAYS.iter().enumerate() {
        cursor = field(body, cursor, name, named)?;
        let vector = index < 4;
        let marker = match (named, vector) {
            (true, true) => psb::token::SCALAR_BODY,
            (false, true) => 0xfc,
            (_, false) => 0xf8,
        };
        let extent = if body.get(cursor) == Some(&marker) {
            let (count, end) = psb::complete_compact_int(body, cursor.checked_add(1)?)?;
            cursor = end;
            usize::try_from(count).ok()?
        } else {
            inherited = true;
            *previous.filter(|_| !named)?.get(index)?
        };
        if named && vector {
            (body.get(cursor) == Some(&3)).then_some(())?;
            cursor = cursor.checked_add(1)?;
        }
        let scalars = extent.checked_mul(if vector { 3 } else { 1 })?;
        let (array, end) = read_scalars_with(body, cursor, scalars, ScalarLane::SurfaceRow)?;
        *values.get_mut(index)? = array;
        *extents.get_mut(index)? = extent;
        cursor = end;
    }
    close(body, cursor, named)?;
    points_in_box(&envelope, values.first()?)?;
    Some(RowArrays {
        values,
        extents,
        named,
        inherited,
        end: cursor,
    })
}

fn read_row(
    body: &[u8],
    previous: Option<Extents>,
) -> Result<Option<(SplineRow, Extents)>, CodecError> {
    let Some(RowArrays {
        values,
        extents,
        named,
        inherited: inherited_extents,
        end,
    }) = arrays(body, previous)
    else {
        return Ok(None);
    };
    let [points, u_derivatives, v_derivatives, mixed, u_parameters, v_parameters] = values;
    let Ok(mixed) = <[[f64; 3]; 4]>::try_from(vectors(&mixed)) else {
        return Ok(None);
    };
    Ok(InterpolationGrid::try_new(
        vectors(&points),
        u_parameters,
        v_parameters,
        vectors(&u_derivatives),
        vectors(&v_derivatives),
        mixed,
    )?
    .map(|grid| {
        (
            SplineRow {
                grid,
                named,
                inherited_extents,
                end,
            },
            extents,
        )
    }))
}

fn complete_rows(
    payload: &[u8],
    bounds: &[(usize, usize)],
    rows: &[SurfaceRow],
) -> Result<BTreeMap<usize, Option<SplineRow>>, CodecError> {
    let mut ordered = rows.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|row| row.offset);
    let mut complete = BTreeMap::new();
    for &(start, end) in bounds {
        let mut previous = None;
        let frame_rows = ordered
            .iter()
            .filter(|row| row.offset >= start && row.offset < end)
            .collect::<Vec<_>>();
        for (index, row) in frame_rows.iter().enumerate() {
            if row.kind != SurfaceKind::Spline {
                continue;
            }
            let limit = frame_rows
                .get(
                    index
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("spline row index overflow"))?,
                )
                .map_or(end, |next| next.offset);
            let body = positional_body_start(payload, row).and_then(|at| payload.get(at..limit));
            let read = match body {
                Some(body) => read_row(body, previous)?,
                None => None,
            };
            previous = read.as_ref().map(|(_, extents)| *extents);
            if body.is_some_and(|body| header(body).is_some()) {
                complete.insert(row.offset, read.map(|(row, _)| row));
            }
        }
    }
    Ok(complete)
}

impl SplineReplayPrototypes {
    pub(crate) fn complete_row(
        &mut self,
        payload: &[u8],
        rows: &[SurfaceRow],
        offset: usize,
    ) -> Result<Option<&SplineRow>, CodecError> {
        let complete = match &mut self.complete_rows {
            Some(complete) => complete,
            slot => {
                let bounds = surface_array_frames(payload)
                    .map(|frame| (frame.start, frame.end))
                    .collect::<Vec<_>>();
                slot.insert(complete_rows(payload, &bounds, rows)?)
            }
        };
        Ok(complete.get(&offset).and_then(Option::as_ref))
    }

    pub(crate) fn owns_row(
        &mut self,
        payload: &[u8],
        rows: &[SurfaceRow],
        offset: usize,
    ) -> Result<bool, CodecError> {
        Ok(self.complete_row(payload, rows, offset)?.is_some()
            || self
                .complete_rows
                .as_ref()
                .is_some_and(|rows| rows.contains_key(&offset)))
    }

    pub(super) fn positional_close(
        &mut self,
        payload: &[u8],
        rows: &[SurfaceRow],
        row: &SurfaceRow,
        body_start: usize,
    ) -> Result<Option<usize>, CodecError> {
        if row.kind != SurfaceKind::Spline {
            return Ok(None);
        }
        Ok(self
            .complete_row(payload, rows, row.offset)?
            .filter(|read| !read.named)
            .and_then(|read| body_start.checked_add(read.end)))
    }
}

#[cfg(test)]
mod tests;
