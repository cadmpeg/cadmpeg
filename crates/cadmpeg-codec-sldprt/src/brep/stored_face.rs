// SPDX-License-Identifier: Apache-2.0
//! The copy of a face that a reference stores behind its selection
//! (`docs/formats/sldprt.md` §2.3).
//!
//! The copy is a sheet body with the one face. It stands in the coordinates of
//! the document that holds the reference.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::topology::BodyKind;
use memchr::memmem;

use crate::brep::xt_host::{decode_bodies_for_sketch, BodyStream};
use crate::parasolid::{inflate_kernel_frame, stream_header, ZlibFrame, WRAPPED_PAYLOAD_MAGIC};

/// The bytes before the compressed stream: an i32, four f64, a u32, a zero
/// byte, a u32 length, a zero byte, and a u32 length.
const HEAD_LEN: usize = 50;
/// The four numbers after the i32 `-1` that ends the selection.
const SIGNS: [f64; 4] = [-1.0, 1.0, 1.0, -1.0];
/// The zero byte and the u32 between the two lengths, which the first length
/// counts and the second does not.
const INNER_HEAD_LEN: u32 = 5;

/// A stored face whose lengths agree. Its stream is not inflated yet.
pub(crate) struct StoredFace<'a> {
    /// The compressed stream, from its magic.
    stream: &'a [u8],
    frame: ZlibFrame,
}

/// The stored faces in `record`, in order.
pub(crate) fn stored_faces(record: &[u8]) -> impl Iterator<Item = StoredFace<'_>> {
    memmem::find_iter(record, &WRAPPED_PAYLOAD_MAGIC)
        .filter_map(move |magic_at| StoredFace::before(record, magic_at))
}

impl<'a> StoredFace<'a> {
    /// The stored face whose compressed stream starts at `magic_at`.
    fn before(record: &'a [u8], magic_at: usize) -> Option<Self> {
        let mut head = View::over_retained(record);
        head.seek(magic_at.checked_sub(HEAD_LEN)?)?;
        if head.array::<4>()? != [0xff; 4] {
            return None;
        }
        for sign in SIGNS {
            if head.f64_le()? != sign {
                return None;
            }
        }
        if head.u32_le()? != 1 || head.u8()? != 0 {
            return None;
        }
        let outer = head.u32_le()?;
        if head.u8()? != 0 {
            return None;
        }
        let inner = head.u32_le()?;
        if outer.checked_sub(INNER_HEAD_LEN)? != inner {
            return None;
        }
        let stream = head.take(index_from_u32(inner))?;
        let frame = ZlibFrame::at(stream, WRAPPED_PAYLOAD_MAGIC.len())
            .filter(|frame| !frame.is_empty() && frame.end() <= stream.len())?;
        Some(Self { stream, frame })
    }

    /// The plane of the face, in millimetres. `None` where the face is not
    /// flat, or the stream does not read as a sheet body with one face.
    ///
    /// The normal is the one that the plane states. The side of the face can
    /// be the opposite one.
    pub(crate) fn plane(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Option<PlaneSurface>, CodecError> {
        Ok(ctx.run_part(|| self.read_plane(ctx))?.ok().flatten())
    }

    fn read_plane(&self, ctx: &DecodeContext<'_>) -> Result<Option<PlaneSurface>, CodecError> {
        let Some(bytes) = inflate_kernel_frame(ctx, self.stream, &self.frame)? else {
            return Ok(None);
        };
        let Some(header) = stream_header(&bytes)? else {
            return Ok(None);
        };
        let name = cadmpeg_ir::stream_name!("stored-face");
        let body = BodyStream::new(&bytes, &header, name.clone());
        let brep = decode_bodies_for_sketch(ctx, &body, &name)?;
        let ([body], [face]) = (brep.bodies.as_slice(), brep.faces.as_slice()) else {
            return Ok(None);
        };
        if body.kind != BodyKind::Sheet {
            return Ok(None);
        }
        let surface = brep
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface);
        Ok(match surface.map(|surface| &surface.geometry) {
            Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane))) => Some(*plane),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests;
