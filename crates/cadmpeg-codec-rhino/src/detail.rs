// SPDX-License-Identifier: Apache-2.0
//! Detail-view record decoding.

use std::ops::Range;

use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::scalar::NonNegativeReal;

use crate::chunks::{
    chunk_at, warn_checksum, warn_direct_checksum, ArchiveVersion, BoundedReader, Chunk,
};
use crate::geometry_error::GeometryError;
use crate::loss::Diagnostics;
use crate::settings::MillimeterScale;
use crate::wire::{Uuid, ANONYMOUS};

pub(crate) const CLASS: Uuid = Uuid::from_canonical([
    0xc8, 0xc6, 0x6e, 0xfa, 0xb3, 0xcb, 0x4e, 0x00, 0x94, 0x40, 0x2a, 0xd6, 0x62, 0x03, 0x37, 0x9e,
]);

#[derive(Debug, Clone)]
pub(crate) struct Detail {
    pub(crate) view_chunk: Range<usize>,
    pub(crate) view: Range<usize>,
    pub(crate) boundary: NurbsCurve,
    pub(crate) page_per_model_ratio: Option<NonNegativeReal>,
    pub(crate) warnings: Diagnostics,
}

fn anonymous<'a>(
    data: &'a [u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
    family: &str,
) -> Result<(Chunk, BoundedReader<'a>, i32), GeometryError> {
    let chunk = chunk_at(data, offset, end, archive, false)?;
    if chunk.typecode != ANONYMOUS || chunk.short() {
        return Err(GeometryError::malformed(
            offset,
            format!("{family} is not anonymous"),
        ));
    }
    let mut reader = BoundedReader::new(data, chunk.body().start, chunk.body().end)?;
    let major = reader.i32()?;
    let minor = reader.i32()?;
    if major != 1 {
        return Err(GeometryError::UnsupportedVersion {
            offset: reader.position() - 8,
            message: format!("unsupported {family} version {major}.{minor}"),
        });
    }
    Ok((chunk, reader, minor))
}

pub(crate) fn decode(
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
    scale: MillimeterScale,
) -> Result<Detail, GeometryError> {
    let mut warnings = Diagnostics::new();
    let (outer_chunk, mut outer, minor) =
        anonymous(data, range.start, range.end, archive, "detail")?;
    if outer_chunk.next_offset() != range.end || minor < 0 {
        return Err(GeometryError::UnsupportedVersion {
            offset: range.start,
            message: format!("unsupported detail version 1.{minor}"),
        });
    }
    let view_start = outer.position();
    let (view_chunk, view, _view_minor) =
        anonymous(data, view_start, outer.end(), archive, "detail view state")?;
    outer.skip(view_chunk.next_offset() - outer.position())?;

    let boundary_start = outer.position();
    let (boundary_chunk, mut boundary, _boundary_minor) = anonymous(
        data,
        boundary_start,
        outer.end(),
        archive,
        "detail boundary",
    )?;
    warn_checksum(data, &boundary_chunk, "detail boundary", &mut warnings)?;
    let geometry = crate::surfaces::read_nurbs_curve(&mut boundary, scale)?;
    boundary.skip_remaining()?;
    outer.skip(boundary_chunk.next_offset() - outer.position())?;
    let page_per_model_ratio = if minor >= 1 {
        let ratio = NonNegativeReal::new(outer.f64()?).ok_or_else(|| {
            GeometryError::malformed(
                outer.position() - 8,
                "detail page-to-model ratio is invalid",
            )
        })?;
        Some(ratio)
    } else {
        None
    };
    outer.skip_remaining()?;
    warn_direct_checksum(
        data,
        &outer_chunk,
        &[view_chunk.range(), boundary_chunk.range()],
        "detail",
        &mut warnings,
    )?;
    Ok(Detail {
        view_chunk: view_chunk.range(),
        view: view.position()..view.end(),
        boundary: geometry,
        page_per_model_ratio,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::decode;
    use crate::test_support::test_archive::segment_curve_payload;
    use crate::test_support::test_dump::anonymous_chunk;

    use crate::chunks::ArchiveVersion;
    use crate::settings::MillimeterScale;
    fn boundary() -> Vec<u8> {
        segment_curve_payload(2, &[0.0, 0.0, 2.0, 0.0])
    }

    fn boundary_3d() -> Vec<u8> {
        segment_curve_payload(3, &[0.0, 0.0, 7.0, 2.0, 0.0, 8.0])
    }

    fn detail_with_ratio(ratio: f64) -> Vec<u8> {
        let mut content = anonymous_chunk(ArchiveVersion::V5, 2, &[7, 8, 9]);
        content.extend(anonymous_chunk(ArchiveVersion::V5, 4, &boundary()));
        content.extend(ratio.to_le_bytes());
        anonymous_chunk(ArchiveVersion::V5, 4, &content)
    }

    #[track_caller]
    fn assert_ratio_refused(ratio: f64, expectation: &str) {
        let bytes = detail_with_ratio(ratio);
        let offset = bytes
            .windows(8)
            .position(|window| window == ratio.to_le_bytes())
            .expect("ratio in fixture");
        let error = decode(
            &bytes,
            0..bytes.len(),
            ArchiveVersion::V8,
            MillimeterScale::IDENTITY,
        )
        .expect_err(expectation);
        assert!(
            matches!(error, crate::geometry_error::GeometryError::Malformed(crate::chunks::FramingError::Structural { offset: actual, message }) if actual == offset && message == "detail page-to-model ratio is invalid")
        );
    }

    #[test]
    fn negative_detail_ratio_is_refused_at_its_source_offset() {
        assert_ratio_refused(-0.5, "negative ratio");
    }

    #[test]
    fn nonfinite_detail_ratio_is_refused_at_its_source_offset() {
        assert_ratio_refused(f64::NAN, "nonfinite ratio");
    }

    #[test]
    fn preserves_three_dimensional_boundary_poles() {
        let view = anonymous_chunk(ArchiveVersion::V5, 0, &[]);
        let boundary = anonymous_chunk(ArchiveVersion::V5, 0, &boundary_3d());
        let mut content = view;
        content.extend(boundary);
        let bytes = anonymous_chunk(ArchiveVersion::V5, 0, &content);

        let detail = decode(
            &bytes,
            0..bytes.len(),
            ArchiveVersion::V5,
            MillimeterScale::IDENTITY,
        )
        .expect("required invariant");
        assert_eq!(detail.boundary.control_points()[0].z, 7.0);
        assert_eq!(detail.boundary.control_points()[1].z, 8.0);
    }

    #[test]
    fn detail_checks_nested_anonymous_checksums() {
        let archive = ArchiveVersion::V5;
        let view = anonymous_chunk(archive, 0, &[]);
        let boundary = anonymous_chunk(archive, 0, &boundary_3d());
        let mut payload = 1_i32.to_le_bytes().to_vec();
        payload.extend(0_i32.to_le_bytes());
        let view_start = payload.len();
        payload.extend(&view);
        let view_end = payload.len();
        let boundary_start = payload.len();
        payload.extend(&boundary);
        let boundary_end = payload.len();
        let valid = crate::test_support::test_dump::crc_chunk_excluding(
            archive,
            0x4000_8000,
            &payload,
            &[view_start..view_end, boundary_start..boundary_end],
        );
        let detail = decode(&valid, 0..valid.len(), archive, MillimeterScale::IDENTITY)
            .expect("valid detail");
        assert!(detail.warnings.is_empty(), "{:?}", detail.warnings);
        assert_eq!(detail.view_chunk, (12 + view_start)..(12 + view_end));

        let mut bad_boundary = valid.clone();
        let header_len = 12;
        bad_boundary[header_len + boundary_end - 1] ^= 1;
        let detail = decode(
            &bad_boundary,
            0..bad_boundary.len(),
            archive,
            MillimeterScale::IDENTITY,
        )
        .expect("corrupted boundary CRC still decodes");
        assert_eq!(
            detail
                .warnings
                .iter()
                .filter(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure))
                .count(),
            1
        );

        let mut bad_outer = valid;
        let last = bad_outer.len() - 1;
        bad_outer[last] ^= 1;
        let detail = decode(
            &bad_outer,
            0..bad_outer.len(),
            archive,
            MillimeterScale::IDENTITY,
        )
        .expect("corrupted outer CRC still decodes");
        assert_eq!(
            detail
                .warnings
                .iter()
                .filter(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure))
                .count(),
            1
        );
    }
}
