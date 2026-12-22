// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;

use super::{
    double_slot, is, multi_profile_slots, Cluster, Dimension, Object, PlanarCurve, ProfileRun,
    TypeTable,
};

const KEY: &str = "open-profile-side";
const LEFT: &str = "left";
const RIGHT: &str = "right";
const EPS_ENDPOINT: f64 = 1e-6;

/// The stored start and end of a curve that has them. `Ok(None)` is a curve
/// with no end, and an error a curve whose ends are not known.
fn ends(curve: &PlanarCurve) -> Result<Option<[(f64, f64); 2]>, ()> {
    match curve {
        PlanarCurve::Point(_) | PlanarCurve::Circle { .. } => Ok(None),
        PlanarCurve::Line { start, end } => {
            let (a, b) = (start.get(), end.get());
            Ok(Some([(a.u, a.v), (b.u, b.v)]))
        }
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let (c, r) = (center.get(), radius.get());
            let at = |angle: f64| (c.u + r * angle.cos(), c.v + r * angle.sin());
            Ok(Some([at(start.get()), at(end.get())]))
        }
        PlanarCurve::Nurbs(spline) => {
            // The reader takes the order from the first knot, so the start is
            // clamped. The end pole is the curve end only for a clamped end.
            let knots = spline.knots();
            let poles = spline.pole_rows().raw_points();
            let (Some(first), Some(last)) = (poles.first(), poles.last()) else {
                return Err(());
            };
            if knots.get(poles.len()) != knots.last() {
                return Err(());
            }
            Ok(Some([(first.u, first.v), (last.u, last.v)]))
        }
        _ => Err(()),
    }
}

/// Whether a profile of the feature is an open line chain that is stored head
/// to tail. The error is the reason an open profile has no known side.
fn open_chain(cluster: &Cluster<'_>, types: &TypeTable, profiles: &[u32]) -> Result<bool, String> {
    let mut open = false;
    for profile in profiles {
        let Ok((curves, mut unread)) = crate::sketches::profile_curves(cluster, types, *profile)
        else {
            continue;
        };
        let mut nodes: Vec<(f64, f64, usize, usize)> = Vec::new();
        let mut nonline = false;
        let mut edges = Vec::new();
        for curve in &curves {
            let ends = match ends(curve) {
                Ok(Some(ends)) => ends,
                Ok(None) => continue,
                Err(()) => {
                    unread = true;
                    continue;
                }
            };
            nonline |= !matches!(curve, PlanarCurve::Line { .. });
            let mut edge = [0; 2];
            for (slot, (u, v)) in edge.iter_mut().zip(ends) {
                *slot = nodes
                    .iter()
                    .position(|n| (n.0 - u).hypot(n.1 - v) <= EPS_ENDPOINT)
                    .unwrap_or_else(|| {
                        nodes.push((u, v, 0, 0));
                        nodes.len() - 1
                    });
            }
            nodes[edge[0]].2 += 1;
            nodes[edge[1]].3 += 1;
            edges.push(edge);
        }
        // Closed loops, touching ones too, meet every point an even number of
        // times.
        if nodes.iter().all(|n| (n.2 + n.3) % 2 == 0) {
            continue;
        }
        if unread {
            return Err("a profile member does not read, so the profile can be open".into());
        }
        if nonline {
            return Err("an open profile contains a non-line member".into());
        }
        if nodes.iter().any(|n| n.2 > 1 || n.3 > 1) {
            return Err("profile members are not stored head to tail".into());
        }
        for (index, edge) in edges.iter().enumerate() {
            if edges[..index].iter().any(|earlier| earlier[0] == edge[1]) {
                return Err("profile members are not stored in head-to-tail chain order".into());
            }
        }
        open = true;
    }
    Ok(open)
}

pub(super) fn read(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    profiles: &[u32],
    run: &ProfileRun<'_>,
) -> Result<BTreeMap<CodecName, NativeOption>, String> {
    let mut options = BTreeMap::new();
    if !open_chain(cluster, types, profiles)? {
        return Ok(options);
    }
    if run.stored != run.sketches.len() {
        return Err("not every profile reads".into());
    }
    let shift = run
        .stored
        .checked_sub(1)
        .and_then(|n| n.checked_mul(crate::sketches::LOFT_SECTION_STRIDE))
        .and_then(|n| end.checked_add(n))
        .ok_or("profile-side offset overflows")?;
    let value = double_slot(
        cluster,
        types,
        object,
        shift,
        multi_profile_slots::PROFILE_SIDE,
        "open-profile side",
    )?;
    let side = if is(value, 1.0) {
        LEFT
    } else if is(value, 2.0) {
        RIGHT
    } else {
        return Err("the open-profile side value is not 1 or 2".into());
    };
    let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), KEY)
        .ok_or("invalid open-profile side key")?;
    let text = NonBlankString::new(side.to_owned()).ok_or("empty open-profile side token")?;
    options.insert(key, NativeOption::Text(Dimension::Literal(text)));
    Ok(options)
}
