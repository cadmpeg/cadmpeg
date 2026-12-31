// SPDX-License-Identifier: Apache-2.0
//! Complete rotation frames with sub-unit direction literals.

use super::{
    complete_frame_origins, fill_scalar_runs, grouped_lattice_literal, named_constant,
    rotation_plane_axes, ScalarCache, StatefulScalarKind,
};
use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::FiniteVector;

pub(crate) fn prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<Result<(FiniteVector<12>, usize), &'static str>> {
    rotation_prefix_with(
        body,
        cache,
        StatefulScalarKind::Plane,
        |token| match token {
            0x0f | 0x10 | 0x18 | 0xe4..=0xe6 => Some(false),
            0x19 | 0x32 => Some(true),
            _ => None,
        },
        |_| true,
        "sub-unit rotation requires a right-handed unit matrix and twelve finite slots",
    )
}

pub(crate) fn cylinder_rotation_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<Result<(FiniteVector<12>, usize), &'static str>> {
    rotation_prefix_with(
        body,
        cache,
        StatefulScalarKind::CylinderRotation,
        |token| match token {
            0x0f | 0x10 | 0x18 | 0xe4..=0xe6 => Some(false),
            0x19 | 0x32 => Some(true),
            _ => None,
        },
        |_| true,
        "sub-unit rotation requires a right-handed unit matrix and twelve finite slots",
    )
}

fn rotation_prefix_with(
    body: &[u8],
    cache: &ScalarCache,
    kind: StatefulScalarKind,
    allow_and_mark: impl Fn(u8) -> Option<bool>,
    post_check: impl Fn(&[f64; 12]) -> bool,
    error_msg: &'static str,
) -> Option<Result<(FiniteVector<12>, usize), &'static str>> {
    let mut values = [0.0; 12];
    let mut cursor = 0;
    let mut slot = 0usize;
    let mut marked = false;
    fill_scalar_runs(
        &mut values,
        &mut slot,
        &mut cursor,
        9,
        |cursor, previous| {
            let token = View::over_retained(body).child(cursor, body.len())?.u8()?;
            marked |= allow_and_mark(token)?;
            run(body, cursor, previous, cache, kind)
        },
    )?;
    (slot <= 9 && marked && post_check(&values)).then_some(())?;
    Some(
        rotation_plane_axes(&values)
            .and_then(|_| {
                complete_frame_origins(values, slot, cursor, |cursor, previous| {
                    run(body, cursor, previous, cache, kind)
                })
            })
            .ok_or(error_msg),
    )
}

pub(crate) fn run(
    body: &[u8],
    cursor: usize,
    previous: Option<f64>,
    cache: &ScalarCache,
    kind: StatefulScalarKind,
) -> Option<(f64, usize, usize)> {
    let token = View::over_retained(body).child(cursor, body.len())?.u8()?;
    if matches!(token, 0x19 | 0x1b | 0x32 | 0x34) {
        let (value, end) = grouped_lattice_literal(body, cursor)?;
        return Some((value, 1, end));
    }
    super::decode_stateful_scalar_run(body, cursor, previous, cache, kind)
}

pub(super) fn supports(values: FiniteVector<12>) -> Option<FiniteVector<12>> {
    let [[ux, uy, uz], [vx, vy, vz], _, [ox, oy, oz]] =
        crate::vecmath::local_system_columns(values.get());
    FiniteVector::new([ux, uy, uz, 0.0, 0.0, 0.0, vx, vy, vz, ox, oy, oz])
}

pub(crate) fn parameter_literal(body: &[u8], cursor: usize) -> Option<(f64, usize)> {
    let mut view = View::over_retained(body);
    view.seek(cursor)?;
    let constant = |tag| {
        matches!(tag, 0x0e..=0x17)
            .then(|| named_constant(tag))
            .flatten()
    };
    let value = match view.u8()? {
        0x00 => super::replaced_constant(0x00, &mut view, constant)?,
        tag @ 0x11..=0x17 => constant(tag)?,
        _ => return None,
    };
    Some((value, view.read_len()))
}

pub(crate) fn cylinder_prefix(
    body: &[u8],
    cache: &ScalarCache,
) -> Option<Result<(FiniteVector<12>, usize), &'static str>> {
    if let Some(frame) = cylinder_rotation_prefix(body, cache) {
        return Some(frame);
    }
    rotation_prefix_with(
        body,
        cache,
        StatefulScalarKind::CylinderRotation,
        |token| match token {
            0x0f | 0x10 | 0x18 => Some(false),
            0xe4..=0xe6 => Some(true),
            _ => None,
        },
        super::has_orthonormal_columns,
        "cylinder rotation requires a right-handed unit matrix and twelve finite slots",
    )
}
