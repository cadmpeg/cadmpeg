// SPDX-License-Identifier: Apache-2.0
//! Length conversion of face-bound pcurves on plane faces ([`asm.md` §7.1]).
//!
//! A pcurve on a plane stores lengths along the plane's parameter
//! directions in the stream's length unit. The record grammar types a
//! face-bound `exp_par_cur` block before the face that names its support is
//! known, so this pass converts those coordinates once every record is typed.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use super::{length_cm, Record, Token};
use crate::brep::geometry::coedge_pcurve_ref;
use std::collections::{BTreeSet, HashSet};

pub(super) type SegmentScales = [(usize, f64)];

pub(super) fn convert(records: &mut [Record], scales: &SegmentScales) -> Result<Vec<usize>, usize> {
    let (on_plane, elsewhere) = face_bound_pcurves(records);
    let definitions: Vec<_> = crate::nurbs::toks::definitions(records).collect();
    let blocks = |pcurves: &BTreeSet<usize>| -> BTreeSet<(usize, usize)> {
        pcurves
            .iter()
            .filter_map(|pcurve| exp_par_cur_block(records, &definitions, *pcurve))
            .collect()
    };
    let elsewhere_blocks = blocks(&elsewhere);
    let converted = blocks(&on_plane);
    let mut shared = BTreeSet::new();
    for &(owner, _) in converted.intersection(&elsewhere_blocks) {
        if scale_at(scales, owner) != 10.0 {
            shared.insert(owner);
        }
    }
    let mut pending = converted.difference(&elsewhere_blocks).peekable();
    while let Some(&(owner, marker)) = pending.next() {
        let scale = scale_at(scales, owner);
        let record = records.get_mut(owner).ok_or(owner)?;
        let mut tokens = record.tokens.to_vec();
        scale_bs2_block(&mut tokens, marker, scale).ok_or(owner)?;
        while let Some(&(_, marker)) = pending.next_if(|(next, _)| *next == owner) {
            scale_bs2_block(&mut tokens, marker, scale).ok_or(owner)?;
        }
        record.tokens = tokens.into();
    }
    for &index in on_plane.intersection(&elsewhere) {
        if scale_at(scales, index) != 10.0
            && records
                .get(index)
                .filter(|record| record.head() == "pcurve")
                .and_then(trailing_uv_pair)
                .is_some()
        {
            shared.insert(index);
        }
    }
    for &index in on_plane.difference(&elsewhere) {
        let Some(record) = records
            .get_mut(index)
            .filter(|record| record.head() == "pcurve")
        else {
            continue;
        };
        if let Some(pair) = trailing_uv_pair(record) {
            let scale = scale_at(scales, index);
            let mut tokens = record.tokens.to_vec();
            for (position, value) in pair {
                let scaled = length_cm(value, scale).ok_or(index)?;
                if let Some(slot) = tokens.get_mut(position) {
                    *slot = Token::Double(scaled);
                }
            }
            record.tokens = tokens.into();
        }
    }
    Ok(shared.into_iter().collect())
}

fn trailing_uv_pair(record: &Record) -> Option<[(usize, f64); 2]> {
    let mut values = record
        .tokens
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, token)| !token.is_payload_ident());
    match (values.next(), values.next()) {
        (Some((v_index, Token::Double(dv))), Some((u_index, Token::Double(du)))) => {
            Some([(u_index, *du), (v_index, *dv)])
        }
        _ => None,
    }
}

fn scale_at(scales: &SegmentScales, owner: usize) -> f64 {
    let segment = scales.partition_point(|(start, _)| *start <= owner);
    segment
        .checked_sub(1)
        .and_then(|segment| scales.get(segment))
        .map_or(1.0, |(_, scale)| *scale)
}

fn record_at(records: &[Record], reference: Option<i64>) -> Option<&Record> {
    records.get(usize::try_from(reference?).ok()?)
}

#[derive(Default)]
struct BoundPcurves {
    loops: HashSet<i64>,
    coedges: HashSet<i64>,
    pcurves: BTreeSet<usize>,
}

fn face_bound_pcurves(records: &[Record]) -> (BTreeSet<usize>, BTreeSet<usize>) {
    let mut on_plane = BoundPcurves::default();
    let mut elsewhere = BoundPcurves::default();
    for face in records.iter().filter(|record| record.head() == "face") {
        let plane =
            record_at(records, face.ref_at(7)).is_some_and(|surface| surface.head() == "plane");
        let bound = if plane { &mut on_plane } else { &mut elsewhere };
        let mut loop_ref = face.ref_at(4);
        while let Some(index) = loop_ref {
            let Some(lp) = record_at(records, Some(index)).filter(|lp| lp.head() == "loop") else {
                break;
            };
            if !bound.loops.insert(index) {
                break;
            }
            let mut coedge_ref = lp.ref_at(4);
            while let Some(index) = coedge_ref {
                let Some(coedge) = record_at(records, Some(index))
                    .filter(|coedge| matches!(coedge.head(), "coedge" | "tcoedge"))
                else {
                    break;
                };
                if !bound.coedges.insert(index) {
                    break;
                }
                if let Some(pcurve) =
                    coedge_pcurve_ref(coedge).and_then(|pcurve| usize::try_from(pcurve).ok())
                {
                    bound.pcurves.insert(pcurve);
                }
                coedge_ref = coedge.ref_at(3);
            }
            loop_ref = lp.ref_at(3);
        }
    }
    (on_plane.pcurves, elsewhere.pcurves)
}

fn exp_par_cur_block(
    records: &[Record],
    definitions: &[(usize, usize)],
    index: usize,
) -> Option<(usize, usize)> {
    let pcurve = records
        .get(index)
        .filter(|record| record.head() == "pcurve")?;
    let open = pcurve
        .tokens
        .iter()
        .position(|token| matches!(token, Token::SubtypeOpen))?;
    let open_next = open.checked_add(1)?;
    let open_after = open.checked_add(2)?;
    let reference = match pcurve.tokens.get(open_next)? {
        Token::Ident(name) | Token::SubIdent(name) if name == "ref" => {
            match pcurve.tokens.get(open_after)? {
                Token::Long(definition) => Some(*definition),
                _ => return None,
            }
        }
        Token::Long(definition) => Some(*definition),
        _ => None,
    };
    let (owner, open) = match reference {
        Some(definition) => *definitions.get(usize::try_from(definition).ok()?)?,
        None => (index, open),
    };
    match records.get(owner)?.tokens.get(open.checked_add(1)?)? {
        Token::Ident(name) | Token::SubIdent(name)
            if matches!(name.as_str(), "exp_par_cur" | "exppc") =>
        {
            Some((owner, open.checked_add(2)?))
        }
        _ => None,
    }
}

fn scale_bs2_block(tokens: &mut [Token], marker: usize, scale: f64) -> Option<()> {
    let Some((first_pole, poles, per_pole)) = pole_block_layout(tokens, marker) else {
        return Some(());
    };
    for pole in 0..poles {
        let pole_start = first_pole.checked_add(pole.checked_mul(per_pole)?)?;
        for coord in [pole_start, pole_start.checked_add(1)?] {
            if let Some(Token::Double(value)) = tokens.get_mut(coord) {
                *value = length_cm(*value, scale)?;
            }
        }
    }
    Some(())
}

fn pole_block_layout(tokens: &[Token], marker: usize) -> Option<(usize, usize, usize)> {
    let rational = match tokens.get(marker)? {
        Token::Ident(name) if name == "nubs" => false,
        Token::Ident(name) if name == "nurbs" => true,
        _ => return None,
    };
    let (Token::Long(degree), Token::Enum(_), Token::Long(knots)) = (
        tokens.get(marker.checked_add(1)?)?,
        tokens.get(marker.checked_add(2)?)?,
        tokens.get(marker.checked_add(3)?)?,
    ) else {
        return None;
    };
    let knots = usize::try_from(*knots).ok()?;
    let first_knot = marker.checked_add(4)?;
    let mut multiplicity = 0i64;
    for knot in 0..knots {
        let knot_offset = first_knot.checked_add(knot.checked_mul(2)?)?;
        let (Token::Double(_), Token::Long(value)) = (
            tokens.get(knot_offset)?,
            tokens.get(knot_offset.checked_add(1)?)?,
        ) else {
            return None;
        };
        multiplicity = multiplicity.checked_add(*value)?;
    }
    let poles = usize::try_from(multiplicity.checked_sub(degree.checked_sub(1)?)?).ok()?;
    let per_pole = 2_usize.checked_add(usize::from(rational))?;
    let first_pole = first_knot.checked_add(knots.checked_mul(2)?)?;
    let end = first_pole.checked_add(poles.checked_mul(per_pole)?)?;
    if !tokens
        .get(first_pole..end)?
        .iter()
        .all(|token| matches!(token, Token::Double(_)))
    {
        return None;
    }
    Some((first_pole, poles, per_pole))
}

#[cfg(test)]
mod tests;
