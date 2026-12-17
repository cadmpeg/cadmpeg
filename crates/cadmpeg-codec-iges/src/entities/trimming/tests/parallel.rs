// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::decode::ResourceDimension;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::closed_ring_linear_nurbs_parameters;
use crate::loss::IgesLossCode;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::IgesCodec;

fn multi_trimmed_planar_faces_file(face_count: usize) -> Vec<u8> {
    let mut entities = Vec::with_capacity(face_count * 4);
    let ring = closed_ring_linear_nurbs_parameters(9);
    for i in 0..face_count {
        let base = i * 4;
        let plane_seq = base * 2 + 1;
        let ring_seq = (base + 1) * 2 + 1;
        let onsurf_seq = (base + 2) * 2 + 1;
        entities.push(OwnedTestEntity {
            entity_type: 108,
            form: 0,
            label: format!("PL{i}"),
            status: "00010000",
            parameters: "108,0,0,1,0,0,0,0,0,0;".into(),
        });
        entities.push(OwnedTestEntity {
            entity_type: 126,
            form: 0,
            label: format!("RG{i}"),
            status: "00010000",
            parameters: ring.clone(),
        });
        entities.push(OwnedTestEntity {
            entity_type: 142,
            form: 0,
            label: format!("OS{i}"),
            status: "00010000",
            parameters: format!("142,0,{plane_seq},0,{ring_seq},2;"),
        });
        entities.push(OwnedTestEntity {
            entity_type: 144,
            form: 0,
            label: format!("TR{i}"),
            status: "00000000",
            parameters: format!("144,{plane_seq},1,0,{onsurf_seq};"),
        });
    }
    owned_test_file(&entities)
}

#[test]
fn trimmed_parallel_staging_matches_serial_and_refuses_deterministically() {
    let face_count = 36;
    let bytes = multi_trimmed_planar_faces_file(face_count);

    let full = IgesCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .unwrap();
    assert_eq!(full.ir().geometry.faces.len(), face_count);
    assert!(
        full.report().losses.is_empty(),
        "{:#?}",
        full.report().losses
    );

    // Budget allows 20 faces (20 * 81 = 1620 pairs), forcing the snapshot-to-live
    // fallback at chunk 1 (faces 16..32) and deterministic refusal of faces 20..36.
    let limited = crate::reader::decode_with_test_limits(
        &bytes,
        &DecodeOptions::default(),
        crate::reader::DecodeLimits::with_projection(crate::entities::geometry::ProjectionLimits {
            planar_point_pairs: 20 * 81,
            ..crate::entities::geometry::ProjectionLimits::DEFAULT
        }),
    )
    .unwrap();
    assert_eq!(limited.ir().geometry.faces.len(), 20);
    let budget_losses = limited
        .report()
        .losses
        .iter()
        .filter(|loss| {
            crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
                && loss.message.contains("MAX_PLANAR_POINT_PAIRS")
        })
        .count();
    assert_eq!(budget_losses, face_count - 20);

    // Trigger entity-limit refusal inside the parallel Type 144 pass.
    let mut options = DecodeOptions::default();
    let count = u64::try_from(face_count).unwrap();
    options.policy.limits.max_entities = count * 4 + count * 7 + 50;
    let err = IgesCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap_err();
    assert!(
        matches!(
            err,
            cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "iges_geometry_trimming"
        ),
        "{err:?}"
    );
}
