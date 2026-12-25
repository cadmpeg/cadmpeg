// SPDX-License-Identifier: Apache-2.0

use crate::pmdc::PmDcReference;
use crate::sketch::{parse_entity, PmDcSketchEntityKind, SketchEntityTag};
use crate::sketch::{PointTail, PointTailWire};
use crate::test_support::test_fixtures::{content_at, parse};
use cadmpeg_core::decode::View;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::scalar::FiniteReal;

#[derive(serde::Serialize)]
struct Record<'a> {
    id: &'static str,
    value: &'a PointTail,
}

fn pair_header(bytes: &mut Vec<u8>, metadata: [u32; 2]) {
    for value in [0x3000_0002, 2, metadata[0], metadata[1]] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

fn paired_point(version: u8) -> (Vec<u8>, [usize; 4]) {
    let stamps = if version >= 25 {
        &[-1, 2500][..]
    } else if version >= 23 {
        &[-1][..]
    } else {
        &[][..]
    };
    let mut bytes = content_at(3, version, stamps);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&3u32.to_le_bytes());
    for coordinate in [0.0f64, 0.0] {
        bytes.extend_from_slice(&coordinate.to_le_bytes());
    }
    for _ in 0..2 {
        bytes.extend_from_slice(&0x3000_0002u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    let tail = bytes.len();
    bytes.extend_from_slice(&2u32.to_le_bytes());
    let scalar_header = bytes.len();
    pair_header(&mut bytes, [2, 0]);
    for scalar in [0.25f64, 0.75] {
        bytes.extend_from_slice(&scalar.to_le_bytes());
    }
    let operand_header = bytes.len();
    pair_header(&mut bytes, [2, 7]);
    let auxiliary = bytes.len();
    for reference in [0x8000_0008u32, 0x8000_000b] {
        bytes.extend_from_slice(&0x3000_0002u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&reference.to_le_bytes());
    }
    (bytes, [tail, scalar_header, operand_header, auxiliary])
}

#[test]
fn paired_point_tail_has_two_scalars_and_two_operands() {
    for version in [24, 25, 28, 29, 30, 31] {
        let (bytes, [tail_start, ..]) = paired_point(version);
        assert_eq!(bytes.len() - tail_start, 76);
        let point = parse(&bytes, |_, source| {
            parse_entity(SketchEntityTag::Point, source, version).expect("paired point")
        });
        let point_wire = json::to_value(&point.kind).expect("paired point wire");
        assert!(point_wire.get("links").is_none());
        let mut invalid = point_wire.clone();
        invalid["links"] = cadmpeg_core::json!({
            "marker": 2, "metadata": null, "references": []
        });
        assert!(json::from_value::<PmDcSketchEntityKind>(invalid).is_err());
        assert_eq!(
            json::from_value::<PmDcSketchEntityKind>(point_wire).expect("paired point round trip"),
            point.kind
        );
        let PmDcSketchEntityKind::Point {
            position,
            tail: PointTail::Paired(paired),
            ..
        } = point.kind
        else {
            panic!("paired association tail")
        };
        assert_eq!(position.map(FiniteReal::get), [0.0, 0.0]);
        assert_eq!(paired.scalars.map(FiniteReal::get), [0.25, 0.75]);
        assert_eq!(paired.scalar_metadata, [2, 0]);
        assert_eq!(paired.operand_metadata, [2, 7]);
        assert_eq!(
            paired.operands,
            [
                PmDcReference::from_packed(0x8000_0008),
                PmDcReference::from_packed(0x8000_000b),
            ]
        );
        let tail = PointTail::Paired(paired);
        let wire = json::to_value(&tail).expect("tail wire");
        assert_eq!(wire["state"], 2);
        assert!(wire["associations"].is_null());
        assert_eq!(
            json::from_value::<PointTail>(wire.clone()).expect("tail round trip"),
            tail
        );
        let owned = PointTailWire::from(tail.clone());
        assert_eq!(json::to_value(owned).expect("owned tail wire"), wire);
        let record = Record {
            id: "inventor:pmdc:point-tail#1",
            value: &tail,
        };
        cadmpeg_test_support::native_serialization::assert_native_limit(
            &record,
            cadmpeg_core::json!({"id": record.id, "value": wire}),
        );
        let mut invalid = wire.clone();
        invalid["state"] = cadmpeg_core::json!(0);
        assert!(json::from_value::<PointTail>(invalid).is_err());
        let mut invalid = wire.clone();
        invalid["paired"]["scalars"] = cadmpeg_core::json!([0.25]);
        assert!(json::from_value::<PointTail>(invalid).is_err());
        let mut invalid = wire.clone();
        invalid["paired"]["operands"] = cadmpeg_core::json!([]);
        assert!(json::from_value::<PointTail>(invalid).is_err());
        for field in ["scalar_metadata", "operand_metadata"] {
            let mut invalid = wire.clone();
            invalid["paired"][field] = cadmpeg_core::json!([0]);
            assert!(json::from_value::<PointTail>(invalid).is_err());
        }
        let mut invalid = wire.clone();
        invalid["paired"]["scalars"][0] = serde_json::Value::Null;
        assert!(json::from_value::<PointTail>(invalid).is_err());
        let mut invalid = wire.clone();
        invalid["paired"]["operands"][0]["index"] = cadmpeg_core::json!(0x8000_0000u32);
        assert!(json::from_value::<PointTail>(invalid).is_err());
        let mut invalid = wire.clone();
        invalid["paired"] = serde_json::Value::Null;
        assert!(json::from_value::<PointTail>(invalid).is_err());
        let mut invalid = wire;
        invalid["associations"] = cadmpeg_core::json!({
            "marker": 2, "metadata": null, "references": []
        });
        assert!(json::from_value::<PointTail>(invalid).is_err());
    }
}

#[test]
fn paired_point_tail_requires_complete_finite_exact_lists() {
    let (bytes, [tail, scalar_header, operand_header, auxiliary]) = paired_point(25);
    for length in tail + 1..bytes.len() {
        assert!(parse_entity(
            SketchEntityTag::Point,
            View::over_retained(&bytes[..length]),
            25
        )
        .is_err());
    }
    for offset in [scalar_header, operand_header] {
        for (relative, value) in [
            (0, 0x3000_0006u32),
            (0, 2),
            (4, 0),
            (4, 1),
            (4, 3),
            (4, u32::MAX),
        ] {
            let mut invalid = bytes.clone();
            invalid[offset + relative..offset + relative + 4].copy_from_slice(&value.to_le_bytes());
            assert!(
                parse_entity(SketchEntityTag::Point, View::over_retained(&invalid), 25).is_err()
            );
        }
    }
    for offset in [scalar_header + 16, scalar_header + 24] {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut invalid = bytes.clone();
            invalid[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
            assert!(
                parse_entity(SketchEntityTag::Point, View::over_retained(&invalid), 25).is_err()
            );
        }
    }
    for offset in [auxiliary, auxiliary + 12] {
        for (relative, value) in [(0, 0x3000_0006u32), (0, 2), (4, 1), (4, u32::MAX)] {
            let mut invalid = bytes.clone();
            invalid[offset + relative..offset + relative + 4].copy_from_slice(&value.to_le_bytes());
            assert!(
                parse_entity(SketchEntityTag::Point, View::over_retained(&invalid), 25).is_err()
            );
        }
    }
    let mut trailing = bytes;
    trailing.push(0);
    assert!(parse_entity(SketchEntityTag::Point, View::over_retained(&trailing), 25).is_err());
    let (older, _) = paired_point(22);
    assert!(parse_entity(SketchEntityTag::Point, View::over_retained(&older), 22).is_err());
}

#[test]
fn point_entity_deserialization_checks_versioned_tail_forms() {
    use crate::sketch::PmDcSketchEntityPayload;

    let (bytes, _) = paired_point(25);
    let point = parse(&bytes, |_, source| {
        parse_entity(SketchEntityTag::Point, source, 25).expect("paired point")
    });
    let paired = json::to_value(&point).expect("point wire");
    let list = cadmpeg_core::json!({"marker": 2, "metadata": null, "references": []});
    for version in [19, 22, 23, 24, 25, 28, 31] {
        for state in [0, 1, 2, 3] {
            for links in [false, true] {
                let mut wire = paired.clone();
                wire["save_version_major"] = version.into();
                let kind = wire["kind"].as_object_mut().expect("point kind");
                kind.remove("paired");
                kind.insert("state".into(), state.into());
                kind.insert("associations".into(), list.clone());
                if links {
                    kind.insert("links".into(), list.clone());
                }
                let valid = links == (version >= 24) && (state != 2 || version < 24);
                assert_eq!(
                    json::from_value::<PmDcSketchEntityPayload>(wire).is_ok(),
                    valid,
                    "version {version}, state {state}, links {links}"
                );
            }
        }
        let mut wire = paired.clone();
        wire["save_version_major"] = version.into();
        assert_eq!(
            json::from_value::<PmDcSketchEntityPayload>(wire).is_ok(),
            version >= 24
        );
        let mut absent = point.clone();
        absent.save_version_major = version;
        let PmDcSketchEntityKind::Point { tail, .. } = &mut absent.kind else {
            panic!("point kind")
        };
        *tail = PointTail::Absent;
        let wire = json::to_value(&absent).expect("absent point wire");
        assert_eq!(
            json::from_value::<PmDcSketchEntityPayload>(wire).expect("absent point"),
            absent
        );
    }
}

fn arc_points() -> crate::pmdc::PmDcReferenceList {
    crate::pmdc::PmDcReferenceList::new(
        2,
        Some(crate::pmdc::PmDcListMetadata::U32([2, 0])),
        [2, 3]
            .into_iter()
            .map(|index| PmDcReference::new(index, false).expect("reference"))
            .collect(),
    )
    .expect("arc point list")
}

fn place(points: [[f64; 2]; 3]) -> impl Fn(PmDcReference) -> Option<[FiniteReal; 2]> {
    move |reference: PmDcReference| {
        let index = usize::try_from(reference.index().checked_sub(1)?).ok()?;
        let point = *points.get(index)?;
        Some([FiniteReal::new(point[0])?, FiniteReal::new(point[1])?])
    }
}

fn on_arc(radius: f64, sweep: f64, angle: f64) -> bool {
    let points = arc_points();
    let center = PmDcReference::new(1, false).expect("center reference");
    let stored = [
        [0.0, 0.0],
        [radius, 0.0],
        [radius * sweep.cos(), radius * sweep.sin()],
    ];
    let point = [radius * angle.cos(), radius * angle.sin()];
    super::on_circle(&points, center, radius, 0, point, &place(stored))
}

#[test]
fn a_point_on_a_circle_arc_uses_the_linear_tolerance_at_both_ends() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let radius = 5.0;
    assert!(on_arc(radius, quarter, 0.0));
    assert!(on_arc(radius, quarter, quarter));
    assert!(on_arc(radius, quarter, quarter / 2.0));
    // 1e-6 rad past a radius-5 end is 5e-6 cm of arc, outside the tolerance.
    assert!(!on_arc(radius, quarter, quarter + 1e-6));
    // 1e-6 cm before the start is inside the tolerance.
    assert!(on_arc(radius, quarter, -1e-6 / radius));
    // A radius of 0.01 cm needs 1e-4 rad of slack for 1e-6 cm of arc.
    assert!(on_arc(0.01, quarter, quarter + 1e-6 / 0.01));
    let gap = 1e-6;
    let sweep = std::f64::consts::TAU - gap;
    // 5e-6 cm into a 1e-5 cm gap is outside both ends.
    assert!(!on_arc(10.0, sweep, sweep + 5e-6 / 10.0));
    // 5e-7 cm into that gap is within 1e-6 cm of the end.
    assert!(on_arc(10.0, sweep, sweep + 5e-7 / 10.0));
}
