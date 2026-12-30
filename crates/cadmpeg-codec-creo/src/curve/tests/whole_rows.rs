// SPDX-License-Identifier: Apache-2.0
use crate::curve::{self, CurveSection};
use crate::scalar::ScalarCache;
use std::collections::BTreeSet;

fn row(body: &[u8], first_face: &[u8]) -> Vec<u8> {
    let mut bytes = b"topol_ref_data\0".to_vec();
    bytes.extend_from_slice(&[7, 8, 4, 1, 0xf6]);
    bytes.extend_from_slice(body);
    bytes.extend_from_slice(first_face);
    bytes.extend_from_slice(&[11, 7, 7, 0, 0, 0xe3, 0xe1, 0xe3]);
    bytes
}

#[test]
fn complete_replay_selects_the_full_reference_without_surface_rows() {
    let bytes = row(&[0x0f, 0xe6, 0x10, 0xe6, 0x0d, 0xe6], &[0x81, 10]);
    let rows = curve::topology_rows_with_face_ids(&bytes, Some(&BTreeSet::new()));
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0]
            .faces
            .map(|face| face.map(std::num::NonZeroU32::get)),
        [Some(266), Some(11)]
    );
    crate::decode::with_service_context(|ctx| {
        let cache = ScalarCache::default();
        let section = CurveSection::new(&bytes, &cache, Some(&BTreeSet::new()));
        let records = curve::parameter_records_from_section(ctx, &section)?;
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].body, [0x0f, 0xe6, 0x10, 0xe6, 0x0d, 0xe6]);
        assert!(curve::pcurve_endpoints(&records, &rows, &mut Vec::new()).is_empty());
        assert!(
            curve::two_chart_pcurve_samples_from_section(ctx, &section, &mut Vec::new())?
                .0
                .is_empty()
        );
        Ok::<(), cadmpeg_core::CodecError>(())
    })
    .expect("complete row");
}

#[test]
fn incomplete_replays_do_not_select_a_suffix() {
    for body in [vec![0x0f, 0xe6, 0x10, 0xe6, 0x0d], vec![0xe7, 12]] {
        let bytes = row(&body, &[0x81, 10]);
        assert!(curve::topology_rows_with_face_ids(&bytes, Some(&BTreeSet::new())).is_empty());
    }
}

#[test]
fn counted_samples_use_the_same_quarter_value_as_endpoints() {
    let bytes = row(&[0xfc, 3, 0x0d, 0xe6, 0x10, 0xe6, 0x0f, 0xe6], &[10]);
    crate::decode::with_service_context(|ctx| {
        let samples = curve::two_chart_pcurve_samples(
            ctx,
            &bytes,
            Some(&BTreeSet::from([10, 11])),
            &mut Vec::new(),
        )?;
        assert_eq!(samples.len(), 1);
        assert_eq!(
            samples[0].samples,
            vec![[[0.25; 2]; 2], [[-1.0; 2]; 2], [[1.0; 2]; 2]]
        );
        let refused = row(&[0xfc, 3, 0x0d, 0xe6, 0x10, 0xe6, 0x0f], &[10]);
        let mut losses = Vec::new();
        assert!(curve::two_chart_pcurve_samples(
            ctx,
            &refused,
            Some(&BTreeSet::from([10, 11])),
            &mut losses
        )?
        .is_empty());
        assert!(losses.iter().any(
            |loss| loss.code == crate::loss::CreoLossCode::TwoChartScalarFrameUnresolved.kind()
        ));
        Ok::<(), cadmpeg_core::CodecError>(())
    })
    .expect("bounded samples");
}

#[test]
fn two_samples_with_a_revolution_literal_keep_the_signed_chart_coordinates() {
    let samples = |body: &[u8]| {
        let bytes = row(body, &[10]);
        crate::decode::with_service_context(|ctx| {
            curve::two_chart_pcurve_samples(
                ctx,
                &bytes,
                Some(&BTreeSet::from([10, 11])),
                &mut Vec::new(),
            )
        })
        .expect("bounded samples")
        .into_iter()
        .map(|record| record.samples)
        .collect::<Vec<_>>()
    };
    let body = [
        &[0xfc_u8, 2][..],
        &[0x41, 0xc0, 0, 0, 0, 0, 0, 0],
        &[0x18, 0x0f, 0x10],
        &[0x19, 0xb0, 0, 0, 0, 0, 0, 0],
        &[0x58, 0, 0, 0, 0, 0, 0],
        &[0x0f, 0x18],
    ]
    .concat();
    assert_eq!(
        samples(&body),
        [[
            [[-0.125, 0.0], [1.0, -1.0]],
            [[f64::EPSILON, 0.21875], [1.0, 0.0]],
        ]]
    );
    assert!(samples(&body[..body.len() - 1]).is_empty());
}

#[test]
fn five_sample_world_openers_retain_an_arc_only_chart_reading() {
    let mut body = vec![0xfc, 5];
    body.extend_from_slice(&[0x2d, 0x24, 0, 0, 0, 0, 0, 0]);
    body.extend_from_slice(&[0xe7, 19]);
    for complete in [true, false] {
        let bounded = if complete {
            &body[..]
        } else {
            &body[..body.len() - 1]
        };
        let bytes = row(bounded, &[10]);
        let faces = BTreeSet::from([10, 11]);
        crate::decode::with_service_context(|ctx| {
            let cache = ScalarCache::default();
            let section = CurveSection::new(&bytes, &cache, Some(&faces));
            let (ordinary, ..) =
                curve::two_chart_pcurve_samples_from_section(ctx, &section, &mut Vec::new())?;
            assert!(ordinary.is_empty());
            let paths = curve::cap_chart_pcurve_samples_from_section(ctx, &section)?;
            if complete {
                let [path] = paths.as_slice() else {
                    panic!("complete five-row path");
                };
                assert_eq!(path.curve_id, 7);
                assert_eq!(path.faces, [10, 11]);
                assert_eq!(path.samples, vec![[[10.0; 2]; 2]; 5]);
            } else {
                assert!(paths.is_empty());
            }
            Ok::<(), cadmpeg_core::CodecError>(())
        })
        .expect("bounded samples");
    }
}
