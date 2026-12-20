// SPDX-License-Identifier: Apache-2.0
//! A Convert to Sheet Metal bend element's data (`moSingleBendData_c`).

use crate::carchive::reader::{bad, Reader, Res, V};
use crate::layout::bend_line_reference_tail as tail;

/// The largest bend flag: `1` takes the default radius, `0` holds the bend's own radius.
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

/// How far the -12345 run of a bend element's line reference stands from the end of its entry.
const LINE_RUN_REACH: usize = 128;
/// The f64 values of the line: a point, a direction and one more value.
const LINE_VALUES: usize = 7;

/// The tail of a bend element's line reference (`moLineRef_w`) after its entry: bytes up to the
/// -12345 run, then the record `bend_line_reference_tail`. `None` when that layout does not stand
/// at the reader.
pub(crate) fn line_tail(r: &mut Reader<'_>) -> Res<Option<V>> {
    let Some(run) = r.find(&super::M12345, r.p, r.p + LINE_RUN_REACH) else {
        return Ok(None);
    };
    let at = run + super::M12345.len();
    if !(r.zeros(at + tail::ZERO, tail::VERSION - tail::ZERO)
        && super::isver(r, at + tail::VERSION)
        && r.zeros(at + tail::VERSION_GAP, tail::MINUS_ONE - tail::VERSION_GAP)
        && r.ffs(at + tail::MINUS_ONE, tail::VALUES_LEAD - tail::MINUS_ONE)
        && r.zeros(at + tail::VALUES_LEAD, tail::VALUES - tail::VALUES_LEAD)
        && r.zeros(at + tail::TRAILER, tail::LEN - tail::TRAILER))
    {
        return Ok(None);
    }
    let words = r.slice(r.p, run - r.p).to_vec();
    let version = r.pu32(at + tail::VERSION)?;
    r.p = at + tail::VALUES;
    let values = super::f64s(r, LINE_VALUES)?;
    r.p = at + tail::LEN;
    Ok(Some(V::map([
        ("words", V::Bytes(words)),
        ("version", V::from(version)),
        ("values", V::from(values)),
    ])))
}
