// SPDX-License-Identifier: Apache-2.0
//! Detail-view boundary carrier decoding.

use std::ops::Range;

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::scalar::NonNegativeReal;

use crate::chunks::{chunk_at, ArchiveVersion, BoundedReader};
use crate::curves::{DecodedCurve, GeometryError};
use crate::wire::Uuid;

const ANONYMOUS: u32 = 0x4000_8000;
pub(crate) const CLASS: Uuid = Uuid::from_canonical([
    0xc8, 0xc6, 0x6e, 0xfa, 0xb3, 0xcb, 0x4e, 0x00, 0x94, 0x40, 0x2a, 0xd6, 0x62, 0x03, 0x37, 0x9e,
]);

#[derive(Debug, Clone)]
pub(crate) struct Detail {
    pub(crate) boundary: DecodedCurve,
    /// Page length per model length.
    pub(crate) page_per_model_ratio: Option<NonNegativeReal>,
}

fn anonymous<'a>(
    data: &'a [u8],
    offset: usize,
    end: usize,
    archive: ArchiveVersion,
    family: &str,
) -> Result<(BoundedReader<'a>, usize, i32), GeometryError> {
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
            offset: chunk.body().start,
            message: format!("unsupported {family} version {major}.{minor}"),
        });
    }
    Ok((reader, chunk.next_offset(), minor))
}

pub(crate) fn decode(
    data: &[u8],
    range: Range<usize>,
    archive: ArchiveVersion,
) -> Result<Detail, GeometryError> {
    let (mut outer, next, minor) = anonymous(data, range.start, range.end, archive, "detail")?;
    if next != range.end || minor < 0 {
        return Err(GeometryError::UnsupportedVersion {
            offset: range.start,
            message: format!("unsupported detail version 1.{minor}"),
        });
    }
    let view_start = outer.position();
    let (_view, view_next, _view_minor) =
        anonymous(data, view_start, outer.end(), archive, "detail view state")?;
    outer.skip(view_next - outer.position())?;

    let boundary_start = outer.position();
    let (mut boundary, boundary_next, _boundary_minor) = anonymous(
        data,
        boundary_start,
        outer.end(),
        archive,
        "detail boundary",
    )?;
    let geometry = crate::surfaces::read_nurbs_curve(
        &mut boundary,
        crate::settings::MillimeterScale::IDENTITY,
    )?;
    boundary.skip_remaining()?;
    outer.skip(boundary_next - outer.position())?;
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
    Ok(Detail {
        boundary: DecodedCurve::leaf(
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(geometry)),
            crate::loss::Diagnostics::new(),
        ),
        page_per_model_ratio,
    })
}

#[cfg(test)]
mod tests {
    use super::{decode, ANONYMOUS};
    use crate::chunks::ArchiveVersion;
    use crate::test_support::test_dump::crc_chunk;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

    fn anonymous(minor: i32, suffix: &[u8]) -> Vec<u8> {
        let mut body = 1_i32.to_le_bytes().to_vec();
        body.extend(minor.to_le_bytes());
        body.extend(suffix);
        crc_chunk(ArchiveVersion::V5, ANONYMOUS, &body)
    }

    fn boundary() -> Vec<u8> {
        let mut bytes = vec![0x11];
        for value in [2_i32, 0, 2, 2, 0, 0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 48]);
        bytes.extend(2_i32.to_le_bytes());
        bytes.extend(0.0_f64.to_le_bytes());
        bytes.extend(1.0_f64.to_le_bytes());
        bytes.extend(2_i32.to_le_bytes());
        for value in [0.0_f64, 0.0, 2.0, 0.0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.push(0);
        bytes
    }

    fn boundary_3d() -> Vec<u8> {
        let mut bytes = vec![0x11];
        for value in [3_i32, 0, 2, 2, 0, 0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([0; 48]);
        bytes.extend(2_i32.to_le_bytes());
        bytes.extend(0.0_f64.to_le_bytes());
        bytes.extend(1.0_f64.to_le_bytes());
        bytes.extend(2_i32.to_le_bytes());
        for value in [0.0_f64, 0.0, 7.0, 2.0, 0.0, 8.0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.push(0);
        bytes
    }

    fn detail_with_ratio(ratio: f64) -> Vec<u8> {
        let mut content = anonymous(2, &[7, 8, 9]);
        content.extend(anonymous(4, &boundary()));
        content.extend(ratio.to_le_bytes());
        anonymous(4, &content)
    }

    #[test]
    fn a_detail_states_its_ratio_and_boundary() {
        use crate::test_support::{native_feature, native_option, option_picks, real_option};
        for minor in [0, 1] {
            let mut content = anonymous(2, &[7, 8, 9]);
            content.extend(anonymous(4, &boundary()));
            if minor >= 1 {
                content.extend(0.25_f64.to_le_bytes());
            }
            let scan = crate::test_support::test_dump::scan_with_objects(&[
                crate::test_support::test_dump::object_record_with_payload(
                    ArchiveVersion::V5,
                    0x8000,
                    super::CLASS.to_wire(),
                    &anonymous(minor, &content),
                ),
            ]);
            let result = crate::decode::decode_for_test(&scan);
            let feature = native_feature(result.ir(), "detail_view");
            assert_eq!(
                native_option(feature, "page_per_model_ratio").cloned(),
                (minor >= 1).then(|| real_option(0.25))
            );
            let boundary = option_picks(native_option(feature, "boundary"));
            assert!(result.ir().geometry.curves.iter().any(|curve| {
                curve.id.as_str() == format!("rhino:object:curve#{}", boundary[0])
            }));
        }
    }

    #[test]
    fn negative_detail_ratio_is_refused_at_its_source_offset() {
        let bytes = detail_with_ratio(-0.5);
        let offset = bytes
            .windows(8)
            .position(|window| window == (-0.5_f64).to_le_bytes())
            .expect("ratio in fixture");
        let error = decode(&bytes, 0..bytes.len(), ArchiveVersion::V8).expect_err("negative ratio");
        assert!(
            matches!(error, crate::curves::GeometryError::Malformed(crate::chunks::FramingError::Structural { offset: actual, message }) if actual == offset && message == "detail page-to-model ratio is invalid")
        );
    }

    #[test]
    fn nonfinite_detail_ratio_is_refused_at_its_source_offset() {
        let bytes = detail_with_ratio(f64::NAN);
        let offset = bytes
            .windows(8)
            .position(|window| window == f64::NAN.to_le_bytes())
            .expect("ratio in fixture");
        let error =
            decode(&bytes, 0..bytes.len(), ArchiveVersion::V8).expect_err("nonfinite ratio");
        assert!(
            matches!(error, crate::curves::GeometryError::Malformed(crate::chunks::FramingError::Structural { offset: actual, message }) if actual == offset && message == "detail page-to-model ratio is invalid")
        );
    }

    #[test]
    fn decodes_boundary_past_the_native_view_state() {
        let view = anonymous(2, &[7, 8, 9]);
        let mut boundary_body = boundary();
        boundary_body.extend([0xaa, 0xbb]);
        let boundary = anonymous(4, &boundary_body);
        let mut content = view;
        content.extend(boundary);
        content.extend(0.5_f64.to_le_bytes());
        content.extend([0xcc, 0xdd]);
        let bytes = anonymous(4, &content);

        let detail =
            decode(&bytes, 0..bytes.len(), ArchiveVersion::V8).expect("required invariant");
        assert_eq!(detail.page_per_model_ratio.map(f64::from), Some(0.5));
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(boundary)) =
            detail.boundary.reported_geometry()
        else {
            panic!("detail boundary must be NURBS");
        };
        assert_eq!(boundary.control_points()[1].x, 2.0);
    }

    #[test]
    fn minor_zero_stores_no_ratio_and_skips_outer_suffix() {
        let view = anonymous(0, &[7, 8, 9]);
        let boundary = anonymous(0, &boundary());
        let mut content = view;
        content.extend(boundary);
        content.extend([0xcc, 0xdd]);
        let bytes = anonymous(0, &content);

        let detail =
            decode(&bytes, 0..bytes.len(), ArchiveVersion::V8).expect("required invariant");

        assert_eq!(detail.page_per_model_ratio, None);
    }

    #[test]
    fn preserves_three_dimensional_boundary_poles() {
        let view = anonymous(0, &[]);
        let boundary = anonymous(0, &boundary_3d());
        let mut content = view;
        content.extend(boundary);
        let bytes = anonymous(0, &content);

        let detail =
            decode(&bytes, 0..bytes.len(), ArchiveVersion::V5).expect("required invariant");
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(boundary)) =
            detail.boundary.reported_geometry()
        else {
            panic!("detail boundary must be NURBS");
        };
        assert_eq!(boundary.control_points()[0].z, 7.0);
        assert_eq!(boundary.control_points()[1].z, 8.0);
    }
}
