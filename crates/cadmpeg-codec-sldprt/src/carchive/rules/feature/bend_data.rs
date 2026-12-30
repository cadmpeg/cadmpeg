// SPDX-License-Identifier: Apache-2.0
//! A Convert to Sheet Metal bend element's data (`moSingleBendData_c`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::carchive::reader::{bad, Ptr, Reader, Res, V};
use crate::carchive::rules::sketch::three_sentinel_head_at;
use crate::layout::bend_line_reference_tail as tail;

const BEND_FLAG_MAX: u32 = 1;

/// `moSingleBendData_c`: an f64 radius and a u32 flag.
pub(crate) fn singlebenddata(r: &mut Reader<'_>) -> Res<V> {
    let radius = r.f64()?;
    let flag = r.u32()?;
    if flag > BEND_FLAG_MAX {
        return Err(bad(format!("bend data flag {flag}")));
    }
    Ok(V::map([
        ("radius", V::from(radius)),
        ("flag", V::from(flag)),
    ]))
}

const LINE_RUN_REACH: usize = 128;
const LINE_VALUES: usize = 7;
const LINE_MINUS_ONE_LEN: usize = tail::VALUES_LEAD - tail::MINUS_ONE;
const LINE_VALUES_LEAD_ZEROS: usize = tail::VALUES - tail::VALUES_LEAD;
const LINE_TRAILER_LEN: usize = tail::LEN - tail::TRAILER;

pub(crate) fn line_tail(r: &mut Reader<'_>) -> Res<Option<V>> {
    let Some(limit) = r.p.checked_add(LINE_RUN_REACH) else {
        return Ok(None);
    };
    let Some(run) = r.find(&super::M12345, r.p, limit) else {
        return Ok(None);
    };
    let Some(at) = run.checked_add(super::M12345.len()) else {
        return Ok(None);
    };
    let (Some(minus_one), Some(values_lead), Some(trailer)) = (
        at.checked_add(tail::MINUS_ONE),
        at.checked_add(tail::VALUES_LEAD),
        at.checked_add(tail::TRAILER),
    ) else {
        return Ok(None);
    };
    if !(three_sentinel_head_at(r, run)
        && r.ffs(minus_one, LINE_MINUS_ONE_LEN)
        && r.zeros(values_lead, LINE_VALUES_LEAD_ZEROS)
        && r.zeros(trailer, LINE_TRAILER_LEN))
    {
        return Ok(None);
    }
    let Some(words_len) = run.checked_sub(r.p) else {
        return Ok(None);
    };
    let (Some(version_at), Some(values_at), Some(end)) = (
        at.checked_add(tail::VERSION),
        at.checked_add(tail::VALUES),
        at.checked_add(tail::LEN),
    ) else {
        return Ok(None);
    };
    let words = r.slice(r.p, words_len).to_vec();
    let version = r.pu32(version_at)?;
    r.p = values_at;
    let values = super::f64s(r, LINE_VALUES)?;
    r.p = end;
    Ok(Some(V::map([
        ("words", V::Bytes(words)),
        ("version", V::from(version)),
        ("values", V::from(values)),
    ])))
}

/// The bytes between a bend's null feature component and its display objects: u32 `1`, nine zero
/// bytes, an empty `CString`, u32 `1` and byte `1`.
const NULL_FEATURE_LEAD: usize = 22;

/// The lead before a bend's display objects when the bend has no feature component (`feature` is
/// null): u32 `1` up to the next display object. `None` for a bend that holds the component.
pub(crate) fn null_feature_lead(r: &Reader<'_>, feature: &Ptr) -> Res<Option<usize>> {
    let Some(next) = r.p.checked_add(NULL_FEATURE_LEAD) else {
        return Ok(None);
    };
    Ok((feature.is_null()
        && r.pu32(r.p).is_ok_and(|w| w == 1)
        && super::isclass(r, next, super::dimension::DISPLAY)?)
    .then_some(NULL_FEATURE_LEAD))
}

pub(crate) fn bounds_tail(r: &Reader<'_>, owner: &str) -> bool {
    owner != "moMirrorStock_c" || r.open.last().is_some_and(|(c, _)| &**c == "moOneBend_c")
}
