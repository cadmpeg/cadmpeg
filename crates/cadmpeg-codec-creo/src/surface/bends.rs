// SPDX-License-Identifier: Apache-2.0
//! Cylinder rows whose angular range ends at a right angle: the quarter turn,
//! which starts at zero, and the bend, which starts above it.

use super::{PositionalCylinderFrame, EPS_SURFACE_AGREEMENT};
use crate::vecmath::local_system_lanes;
use crate::{psb, scalar};
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::Vector3;

struct Envelope {
    angular: [f64; 2],
    axial: [f64; 2],
    corners: [[f64; 3]; 2],
    end: usize,
}

impl Envelope {
    /// Reads `<lower angle> <lower height> 12 <upper height>`, two corners, and
    /// an optional entity reference. `run` reads a repeated scalar at an offset
    /// after the previous value, as the value, its count and its end.
    fn read(
        body: &[u8],
        run: impl Fn(usize, Option<f64>) -> Option<(f64, usize, usize)>,
    ) -> Option<Self> {
        fn values<const N: usize>(
            run: impl Fn(usize, Option<f64>) -> Option<(f64, usize, usize)>,
            cursor: &mut usize,
            mut previous: Option<f64>,
        ) -> Option<[f64; N]> {
            let mut result = [0.0; N];
            let mut slot = 0usize;
            while slot < N {
                let (value, count, end) = run(*cursor, previous)?;
                let next = slot.checked_add(count)?;
                result.get_mut(slot..next)?.fill(value);
                slot = next;
                *cursor = end;
                previous = Some(value);
            }
            Some(result)
        }
        let upper = std::f64::consts::FRAC_PI_2;
        let mut cursor = 0;
        let [lower, axial_lower] = values::<2>(&run, &mut cursor, None)?;
        let mut view = View::over_retained(body);
        view.seek(cursor)?;
        (view.u8()? == 0x12).then_some(())?;
        cursor = view.read_len();
        let [axial_upper, x0, y0, z0, x1, y1, z1] = values::<7>(&run, &mut cursor, Some(upper))?;
        (axial_lower != axial_upper).then_some(())?;
        view.seek(cursor)?;
        if view.u8() == Some(psb::token::ENTITY_REF) {
            cursor = psb::reference_id(body, cursor + 1).ok()?.1;
        }
        Some(Self {
            angular: [lower, upper],
            axial: [axial_lower, axial_upper],
            corners: [[x0, y0, z0], [x1, y1, z1]],
            end: cursor,
        })
    }

    fn quarter_turn(body: &[u8], cache: &scalar::ScalarCache) -> Option<Self> {
        Self::read(body, |cursor, previous| {
            let kind = scalar::StatefulScalarKind::Plane;
            scalar::decode_stateful_scalar_run(body, cursor, previous, cache, kind)
        })
        .filter(|envelope| envelope.angular[0] == 0.0)
    }

    fn bend(body: &[u8], cache: &scalar::ScalarCache) -> Option<Self> {
        // The angular lower bound is an explicit literal. A leading control token
        // reads as zero in the standard cylinder envelope, so it does not open a
        // bend envelope.
        (!matches!(body.first(), Some(0x0f | 0x10 | 0x12 | 0x18 | 0xe4..=0xe7))).then_some(())?;
        Self::read(body, |cursor, previous| {
            scalar::sweep::run(body, cursor, previous, cache)
        })
        .filter(|envelope| {
            let [lower, upper] = envelope.angular;
            lower > 0.0 && lower < upper
        })
    }

    fn height(&self) -> f64 {
        (self.axial[1] - self.axial[0]).abs()
    }

    /// Whether the envelope is the whole body, or a compound close follows it.
    fn is_closed(&self, body: &[u8]) -> bool {
        body.get(self.end)
            .is_none_or(|byte| *byte == psb::token::COMPOUND_CLOSE)
    }

    /// Whether the frame lies on the model axes and its patch fills the box of
    /// the two corners.
    fn agrees(&self, frame: &PositionalCylinderFrame) -> bool {
        let axis = frame.frame().axis();
        let u = frame.frame().ref_direction();
        let v = <[f64; 3]>::from(Vector3::from(axis).cross(Vector3::from(u)));
        let on_model_axes = u
            .into_iter()
            .chain(v)
            .chain(axis)
            .all(|value| matches!(value, -1.0 | 0.0 | 1.0));
        let scale = frame
            .frame()
            .origin()
            .into_iter()
            .chain(self.corners.into_iter().flatten())
            .chain([frame.radius().get()])
            .map(f64::abs)
            .fold(1.0, f64::max);
        let [first, second] = self.corners;
        let patch = frame.patch_box([self.angular, self.axial]);
        on_model_axes
            && patch.into_iter().enumerate().all(|(i, computed)| {
                let stored = [first[i].min(second[i]), first[i].max(second[i])];
                computed
                    .into_iter()
                    .zip(stored)
                    .all(|(a, b)| (a - b).abs() <= EPS_SURFACE_AGREEMENT * scale)
            })
    }

    /// The frame that the compound after the envelope states, absent when its
    /// patch is not the envelope, and the offset of the close of that compound.
    fn inline_frame(
        &self,
        body: &[u8],
        cache: &scalar::ScalarCache,
    ) -> Option<(Option<PositionalCylinderFrame>, usize)> {
        let mut view = View::over_retained(body);
        view.seek(self.end)?;
        (view.u8()? == psb::token::COMPOUND_CLOSE).then_some(())?;
        crate::decode::uniqueness::exactly_one(
            rotation_radius_splits(body, cache, view.read_len()).filter_map(|split| {
                let frame = PositionalCylinderFrame::new(
                    split.origin,
                    split.axis,
                    split.reference,
                    split.radius,
                    Some(self.height()),
                )?;
                Some((Some(frame).filter(|frame| self.agrees(frame)), split.close))
            }),
        )
    }
}

/// The parts of a cylinder frame that a compact rotation and its radius state.
struct RotationRadiusSplit {
    origin: [f64; 3],
    axis: [f64; 3],
    reference: [f64; 3],
    radius: f64,
    /// Offset of the compound close after the radius.
    close: usize,
}

/// Every split of `body` from `start` into a compact plane rotation, an inline
/// radius and a compound close.
fn rotation_radius_splits<'a>(
    body: &'a [u8],
    cache: &'a scalar::ScalarCache,
    start: usize,
) -> impl Iterator<Item = RotationRadiusSplit> + 'a {
    let mut view = View::over_retained(body);
    (start..body.len()).filter_map(move |radius_start| {
        let slots = scalar::decode_compact_plane_rotation(body.get(start..radius_start)?, cache)?
            .ok()?
            .get();
        let (radius, close) =
            scalar::decode_inline_surface_suffix_scalar(body, radius_start, cache)?;
        view.seek(close)?;
        (view.u8() == Some(psb::token::COMPOUND_CLOSE)).then_some(())?;
        let [u, _, v, origin] = local_system_lanes(slots);
        let axis = <[f64; 3]>::from(Vector3::from(u).cross(Vector3::from(v)));
        Some(RotationRadiusSplit {
            origin,
            axis,
            reference: u,
            radius,
            close,
        })
    })
}

/// The frame and the end of a cylinder row that states its rotation and its
/// radius after the envelope.
pub(super) fn inline_body(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<(Option<PositionalCylinderFrame>, usize)> {
    let quarter_turn =
        Envelope::quarter_turn(body, cache).and_then(|envelope| envelope.inline_frame(body, cache));
    quarter_turn.or_else(|| Envelope::bend(body, cache)?.inline_frame(body, cache))
}

pub(super) fn named_frame(
    parameter: &super::SurfaceParameterRecord,
    slots: cadmpeg_ir::units::FiniteVector<12>,
    radius: Option<f64>,
    cache: &scalar::ScalarCache,
) -> Option<super::cylinder_frame_readers::CylinderRotationFrame> {
    let envelope = Envelope::bend(&parameter.body, cache)?;
    (envelope.end == parameter.body.len()).then_some(())?;
    let (u, axis) = scalar::rotation_plane_axes(slots.as_raw())?;
    let m = slots.get();
    Some(
        super::cylinder_frame_readers::CylinderRotationFrame::from_frame((|| {
            let radius = radius?;
            let frame = PositionalCylinderFrame::new(
                [m[9], m[10], m[11]],
                axis,
                u,
                radius,
                Some(envelope.height()),
            )?;
            envelope.agrees(&frame).then_some(frame)
        })()),
    )
}

/// The angular and the axial bounds that the envelope of a cylinder row states
/// for `frame`.
pub(crate) fn parameter_bounds(
    body: &[u8],
    frame: PositionalCylinderFrame,
) -> Option<[[f64; 2]; 2]> {
    let cache = scalar::ScalarCache::default();
    let closed = |envelope: &Envelope| envelope.is_closed(body);
    let envelope = Envelope::quarter_turn(body, &cache)
        .filter(closed)
        .or_else(|| Envelope::bend(body, &cache).filter(closed))?;
    envelope
        .agrees(&frame)
        .then_some([envelope.angular, envelope.axial])
}

pub(super) fn named_boundary(body: &[u8], cache: &scalar::ScalarCache) -> Option<usize> {
    let envelope = Envelope::bend(body, cache)?;
    let marker = b"\xe0\0srf_prim_ptr(cylinder)\0";
    let mut view = View::over_retained(body);
    view.seek(envelope.end)?;
    (view.take(marker.len())? == marker).then_some(envelope.end)
}
