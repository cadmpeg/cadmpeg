// SPDX-License-Identifier: Apache-2.0
//! The guide profiles of a lofted feature
//! (`docs/formats/solidedge.md` §5.3).

use cadmpeg_core::decode::View;

use super::{pattern_profile, sweep_list, LOFT_GUIDE_COUNT_BASE, LOFT_SECTION_STRIDE};
use super::{LOFT_GUIDE_FIRST, PROFILE_AFTER_NAME};
use crate::layout::{operand_end, operand_slot, sweep_list_header};
use crate::psm::{Cluster, Object, TypeTable};

pub(crate) struct LoftGuides {
    pub(crate) words: Vec<Result<u32, ()>>,
    pub(crate) assumed: bool,
}

pub(crate) fn loft_guides(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    sections: usize,
) -> LoftGuides {
    let stated = |words| LoftGuides {
        words,
        assumed: false,
    };
    let Some(shifted) = sections
        .checked_mul(LOFT_SECTION_STRIDE)
        .and_then(|span| span.checked_add(end))
    else {
        return stated(vec![Err(())]);
    };
    let count_at = shifted.checked_add(LOFT_GUIDE_COUNT_BASE);
    let Some((count_at, count)) =
        count_at.and_then(|at| Some((at, View::u32_le_at(object.bytes, at)?)))
    else {
        return stated(Vec::new());
    };
    if has_list_header(object.bytes, count_at, count) {
        return stated(listed_guides(cluster, types, object, count_at, count));
    }
    match shifted
        .checked_add(PROFILE_AFTER_NAME)
        .and_then(|start| operand_guides(cluster, types, object, start))
    {
        Some(guides) => LoftGuides {
            assumed: !guides.is_empty(),
            words: guides.into_iter().map(Ok).collect(),
        },
        None => stated(vec![Err(())]),
    }
}

fn has_list_header(bytes: &[u8], count_at: usize, count: u32) -> bool {
    let Some(header) = count_at.checked_sub(sweep_list_header::COUNT) else {
        return false;
    };
    let closing = header
        .checked_add(sweep_list_header::CLOSING)
        .and_then(|at| View::u32_le_at(bytes, at));
    View::u32_le_at(bytes, header) == Some(sweep_list_header::OPENING_VALUE)
        && (count == 0 || closing == Some(sweep_list_header::CLOSING_VALUE))
}

fn listed_guides(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    count_at: usize,
    count: u32,
) -> Vec<Result<u32, ()>> {
    let mut words = Vec::new();
    let mut at = count_at.checked_add(LOFT_GUIDE_FIRST);
    for _ in 0..count {
        let word = at
            .and_then(|at| View::u32_le_at(object.bytes, at))
            .filter(|id| pattern_profile::names_profile(cluster, types, *id))
            .ok_or(());
        words.push(word);
        if word.is_err() {
            break;
        }
        at = at.and_then(|at| at.checked_add(LOFT_SECTION_STRIDE));
    }
    words
}

fn operand_guides(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    start: usize,
) -> Option<Vec<u32>> {
    let bytes = object.bytes;
    let mut guides = Vec::new();
    let mut at = start;
    loop {
        let opening = View::u32_le_at(bytes, at)?;
        if opening == operand_slot::OPENING_VALUE {
            at = at.checked_add(operand_slot::LEN)?;
            continue;
        }
        if opening != sweep_list_header::OPENING_VALUE {
            break;
        }
        let closing = at.checked_add(sweep_list_header::CLOSING)?;
        if View::u32_le_at(bytes, at.checked_add(sweep_list_header::COUNT)?)? == 0 {
            at = closing;
            continue;
        }
        if View::u32_le_at(bytes, closing)? != sweep_list_header::CLOSING_VALUE {
            return None;
        }
        let (ids, next) = sweep_list(bytes, at)?;
        let profiles = ids
            .iter()
            .filter(|id| pattern_profile::names_profile(cluster, types, **id))
            .count();
        if profiles == ids.len() {
            guides.extend(ids);
        } else if profiles > 0 {
            return None;
        }
        at = next;
    }
    let marker = View::u32_le_at(bytes, at.checked_add(operand_end::MARKER)?)?;
    (marker == operand_end::MARKER_VALUE).then_some(guides)
}
