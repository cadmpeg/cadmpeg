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
use crate::layout::stored_face_head as head;
use crate::parasolid::{inflate_kernel_frame, stream_header, ZlibFrame, WRAPPED_PAYLOAD_MAGIC};

/// The four numbers after the i32 `-1` that ends the selection.
const SIGNS: [(usize, f64); 4] = [
    (head::FIRST_SIGN, head::FIRST_SIGN_VALUE),
    (head::FIRST_UNIT, head::FIRST_UNIT_VALUE),
    (head::SECOND_UNIT, head::SECOND_UNIT_VALUE),
    (head::SECOND_SIGN, head::SECOND_SIGN_VALUE),
];
/// The zero byte and the length after the outer length, which the outer length
/// counts and the inner one does not.
const INNER_HEAD_LEN: usize = head::LEN - head::SECOND_ZERO;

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
        let view = View::over_retained(record);
        let start = magic_at.checked_sub(head::LEN)?;
        let field = |offset: usize| {
            let mut field = view;
            field.seek(start.checked_add(offset)?)?;
            Some(field)
        };
        if field(head::MINUS_ONE)?.array()? != head::MINUS_ONE_VALUE {
            return None;
        }
        for (offset, sign) in SIGNS {
            if field(offset)?.f64_le()? != sign {
                return None;
            }
        }
        if field(head::ONE)?.u32_le()? != head::ONE_VALUE
            || field(head::FIRST_ZERO)?.u8()? != head::FIRST_ZERO_VALUE
            || field(head::SECOND_ZERO)?.u8()? != head::SECOND_ZERO_VALUE
        {
            return None;
        }
        let outer = index_from_u32(field(head::OUTER_LENGTH)?.u32_le()?);
        let inner = index_from_u32(field(head::INNER_LENGTH)?.u32_le()?);
        if outer.checked_sub(INNER_HEAD_LEN)? != inner {
            return None;
        }
        let stream = field(head::LEN)?.take(inner)?;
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
