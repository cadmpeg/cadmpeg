// SPDX-License-Identifier: Apache-2.0
//! An extruded surface, the curve where two surfaces meet, and a sweep along
//! that curve (§5.3, §12.1).
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::surface::CurveDefinition;
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::options::{BodyForm, Boolean, NativeOption, SymmetricMeasure};
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picked, Picks};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::Unstated;

use crate::feature_list::feature_id;
use crate::test_support::missing_readings::{external_record, text_entries, TEXTS};
use crate::test_support::{
    cluster_and_map, document, navigator_body, part_body, profile_group, type_table, Member2d,
    Object, ProfileFrame, SKETCH_CLASSES,
};
use crate::SolidEdgeCodec;

const FIRST_SURFACE: u32 = 20;
const SECOND_SURFACE: u32 = 21;
const CURVE: u32 = 22;
const SWEEP: u32 = 10;

const DOUBLE_FORM: u16 = 15;
const DIMENSION_FORM: u16 = 16;
const CONSTRUCTION_FORM: u16 = 17;
const PROXY_FORM: u16 = 18;
const KEY_POINT_FORM: u16 = 19;
const EXTERNAL_FORM: u16 = 20;

struct Parts<'a> {
    surface_slots: usize,
    depth: bool,
    slots: &'a [(usize, u32)],
    /// The words in front of the slots of the second direction.
    second_header: [u32; 2],
    curve_slots: usize,
    face_set_name: &'static str,
    second_faces_of: u32,
    path_of: u32,
    extent_class: &'static str,
}

impl Default for Parts<'_> {
    fn default() -> Self {
        Self {
            surface_slots: 160,
            depth: true,
            slots: &[],
            second_header: [0x10, 0x8000_0000],
            curve_slots: 100,
            face_set_name: "JMGetAllFacesOfFeature",
            second_faces_of: SECOND_SURFACE,
            path_of: CURVE,
            extent_class: "CLSID_JMKeyPointExtent",
        }
    }
}

fn put(body: &mut [u8], at: usize, value: u32) {
    body[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn construction(function: &str, slots: usize, words: &[(usize, u32)]) -> Vec<u8> {
    let mut body = part_body(function);
    let end = body.len();
    body.resize(end + 412, 0);
    for &(at, value) in words {
        put(&mut body, end + at, value);
    }
    body.truncate(end + slots);
    body
}

fn named_proxy(name: &str, gap: usize, feature: u32, records: &[u8]) -> Vec<u8> {
    let mut proxy = vec![0_u8; 8];
    proxy.extend(u32::try_from(name.len() + 1).unwrap().to_le_bytes());
    proxy.extend(name.as_bytes());
    proxy.push(0);
    proxy.extend(vec![0; gap]);
    proxy.extend(feature.to_le_bytes());
    if !records.is_empty() {
        let count = u32::try_from(
            records
                .windows(10)
                .filter(|w| *w == [0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02])
                .count(),
        )
        .unwrap();
        proxy.extend(count.to_le_bytes());
        proxy.extend([0_u8; 5]);
    }
    proxy.extend(records);
    proxy
}

/// A straight edge of 50 mm from the origin along +X (§7.6).
fn line_record() -> Vec<u8> {
    let mut record = vec![0x74, 0x0c, 0x54, 0x25, 0x15, 0x3a];
    record.extend([0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
    record.push(3);
    for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.050] {
        record.extend(value.to_le_bytes());
    }
    record
}

/// A key-point extent body that names `proxy`; object offsets start 8 bytes
/// before the body.
fn key_point_extent(proxy: u32) -> Vec<u8> {
    let mut body = vec![0_u8; 376 - 8];
    put(&mut body, 200 - 8, proxy);
    body
}

/// A proxy with one vertex record at `point` in metres (§7.6).
fn vertex_proxy(point: [f64; 3]) -> Vec<u8> {
    let mut proxy = vec![0_u8; 16];
    // One record, stated nine bytes before its class identifier (§7.6).
    proxy[7..11].copy_from_slice(&1_u32.to_le_bytes());
    proxy.extend([0x72, 0xc7, 0xd4, 0x1d, 0x15, 0x3a]);
    proxy.extend([0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
    for value in point {
        proxy.extend(value.to_le_bytes());
    }
    proxy
}

/// An external link to a vertex at `point` in metres, with its texts (§6.2).
fn external_vertex(point: [f64; 3]) -> Vec<u8> {
    let mut link = external_record(point, false);
    link.extend(text_entries(&TEXTS));
    link
}

fn object(id: u32, form: u16, body: Vec<u8>) -> Object {
    Object {
        id,
        form,
        flags: 0,
        body,
    }
}

fn decoded(parts: &Parts<'_>) -> DecodeResult {
    let surface_words = |profile, side| {
        [
            (72_usize, profile),
            (100, 400),
            (128, side),
            (156, if parts.depth { 402 } else { 0 }),
        ]
    };
    let mut first_words = surface_words(101, 401).to_vec();
    for slot in [352, 380, 408] {
        first_words.push((slot - 8, parts.second_header[0]));
        first_words.push((slot - 4, parts.second_header[1]));
    }
    first_words.extend_from_slice(parts.slots);
    let mut second_words = surface_words(201, 401).to_vec();
    second_words.push((40, FIRST_SURFACE));
    let mut dimension = vec![0; 182];
    for (at, value) in [(116, 1_u32), (120, 7), (170, 7)] {
        put(&mut dimension, at, value);
    }
    dimension[174..182].copy_from_slice(&0.025_f64.to_le_bytes());

    let mut sweep = part_body("JMMultiSweepProtrusionFunction");
    let end = sweep.len();
    sweep.resize(end + 60, 0);
    put(&mut sweep, end + 40, CURVE);
    for id in [500_u32, 301] {
        for word in [0x8000_0010_u32, 1, 0x8000_0000, id] {
            sweep.extend(word.to_le_bytes());
        }
        sweep.extend([0xab; 16]);
    }
    let lists_end = sweep.len();
    sweep.resize(lists_end + 632, 0);
    for at in [600, 628] {
        put(&mut sweep, lists_end + at, 403);
    }

    let xy = ProfileFrame {
        origin: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let xz = ProfileFrame {
        origin: [0.0; 3],
        normal: [0.0, 1.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let line = [Member2d::Line([0.0, 0.0, 0.050, 0.0])];

    let mut objects: Vec<Object> = (1..=3).map(|id| object(id, 0, vec![0; 8])).collect();
    objects.extend(profile_group(100, &xy, 1, 105, &line));
    objects.extend(profile_group(200, &xz, 1, 205, &line));
    objects.extend(profile_group(300, &xy, 1, 305, &line));
    objects.extend([
        object(SWEEP, 1, sweep),
        object(
            FIRST_SURFACE,
            CONSTRUCTION_FORM,
            construction(
                "JMExtrudedSurfaceAssocFunc",
                parts.surface_slots,
                &first_words,
            ),
        ),
        object(
            SECOND_SURFACE,
            CONSTRUCTION_FORM,
            construction("JMExtrudedSurfaceAssocFunc", 160, &second_words),
        ),
        object(
            CURVE,
            CONSTRUCTION_FORM,
            construction(
                "JMIntersectionCurveAssocFunc",
                parts.curve_slots,
                &[(40, SECOND_SURFACE), (68, 40), (96, 41)],
            ),
        ),
        object(
            40,
            PROXY_FORM,
            named_proxy(parts.face_set_name, 22, FIRST_SURFACE, &[]),
        ),
        object(
            41,
            PROXY_FORM,
            named_proxy("JMGetAllFacesOfFeature", 22, parts.second_faces_of, &[]),
        ),
        object(400, DOUBLE_FORM, 13.0_f64.to_le_bytes().to_vec()),
        object(401, DOUBLE_FORM, 2.0_f64.to_le_bytes().to_vec()),
        object(402, DIMENSION_FORM, dimension),
        object(403, DOUBLE_FORM, 1.0_f64.to_le_bytes().to_vec()),
        object(404, DOUBLE_FORM, 3.0_f64.to_le_bytes().to_vec()),
        object(405, DOUBLE_FORM, 0.010_f64.to_le_bytes().to_vec()),
        object(406, DOUBLE_FORM, 0.004_f64.to_le_bytes().to_vec()),
        object(407, DOUBLE_FORM, 72.0_f64.to_le_bytes().to_vec()),
        object(501, KEY_POINT_FORM, key_point_extent(502)),
        object(502, PROXY_FORM, vertex_proxy([-0.050, -0.030, 0.0])),
        object(503, KEY_POINT_FORM, key_point_extent(504)),
        object(504, PROXY_FORM, vertex_proxy([0.050, 0.030, 0.040])),
        object(505, KEY_POINT_FORM, key_point_extent(506)),
        object(506, EXTERNAL_FORM, external_vertex([0.020, 0.010, 0.060])),
        object(
            500,
            PROXY_FORM,
            named_proxy("JMGetSmoothEdgeSeq", 6, parts.path_of, &line_record()),
        ),
        object(
            5000,
            4,
            navigator_body([1, 2, 3], &[FIRST_SURFACE, SECOND_SURFACE, CURVE, SWEEP]),
        ),
    ]);
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    let mut classes = SKETCH_CLASSES.to_vec();
    classes.extend([
        "Double Value Object",
        "CLSID_JDim",
        "CLSID_JMConstruction",
        "CLSID_JMTopologyProxy",
        parts.extent_class,
        "CLSID_JExtRefObject",
    ]);
    let bytes = document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ]);
    SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

fn feature(result: &DecodeResult, object: u32) -> &Feature {
    result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id == feature_id(object))
        .unwrap()
}

fn charges(result: &DecodeResult, code: &str) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == code)
}

fn only_pick(picks: &Picks<impl cadmpeg_ir::design::selection::MemberOrder>) -> &Picked {
    let Picks::Named(members) = picks else {
        panic!("expected a named selection");
    };
    let [pick] = members.as_slice() else {
        panic!("expected one pick");
    };
    pick
}

#[test]
fn the_three_steps_decode_and_check() {
    let result = decoded(&Parts::default());
    let FeatureOperation::Extrude(extrude) = &feature(&result, FIRST_SURFACE).definition.operation
    else {
        panic!("expected an extrusion");
    };
    assert_eq!(extrude.output.body, Some(BodyForm::Sheet));
    assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
    assert_eq!(
        extrude.span,
        Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Literal(
                Length::new(25.0).unwrap()
            ))),
        })
    );

    let FeatureOperation::Curve(curve) = &feature(&result, CURVE).definition.operation else {
        panic!("expected a curve");
    };
    let CurveDefinition::Intersection { first, second } = &curve.definition else {
        panic!("expected an intersection");
    };
    for (selection, surface) in [(first, FIRST_SURFACE), (second, SECOND_SURFACE)] {
        assert_eq!(
            only_pick(&selection.picks).target,
            PickTarget::FeatureResult(feature_id(surface))
        );
    }

    let FeatureOperation::Sweep(sweep) = &feature(&result, SWEEP).definition.operation else {
        panic!("expected a sweep");
    };
    let path = only_pick(&sweep.path.picks);
    assert_eq!(
        path.target,
        PickTarget::Native {
            within: Some(NativeOwner::Feature(feature_id(CURVE))),
        }
    );
    let ends = path.witness.as_ref().unwrap().endpoints.unwrap();
    assert_eq!(ends[1].get().x, 50.0);
    assert_eq!(feature(&result, SWEEP).unstated, None);

    assert!(charges(&result, "feature.construction-extrude-assumed"));
    assert!(charges(
        &result,
        "feature.construction-intersection-assumed"
    ));
    assert!(charges(&result, "feature.sweep-curve-path-assumed"));
    assert!(!charges(&result, "feature.kind-unknown"));
    assert!(!charges(&result, "sketch.unread"));

    let mut ir = result.ir().clone();
    ir.source = None;
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );
}

#[test]
fn a_truncated_or_empty_surface_slot_leaves_the_surface_unread() {
    for parts in [
        Parts {
            surface_slots: 159,
            ..Parts::default()
        },
        Parts {
            depth: false,
            ..Parts::default()
        },
    ] {
        let result = decoded(&parts);
        let surface = feature(&result, FIRST_SURFACE);
        assert_eq!(surface.unstated, Some(Unstated::Members));
        assert!(matches!(
            surface.definition.operation,
            FeatureOperation::Unresolved { .. }
        ));
        assert!(charges(&result, "feature.construction-extrude-unread"));
    }
}

#[test]
fn a_truncated_or_unread_face_set_leaves_the_curve_unread() {
    for parts in [
        Parts {
            curve_slots: 99,
            ..Parts::default()
        },
        Parts {
            face_set_name: "JMGetSomeFaces",
            ..Parts::default()
        },
        Parts {
            second_faces_of: SWEEP,
            ..Parts::default()
        },
        Parts {
            second_faces_of: FIRST_SURFACE,
            ..Parts::default()
        },
    ] {
        let result = decoded(&parts);
        let curve = feature(&result, CURVE);
        assert_eq!(curve.unstated, Some(Unstated::Members));
        assert!(matches!(
            curve.definition.operation,
            FeatureOperation::Unresolved { .. }
        ));
        assert!(charges(&result, "feature.construction-intersection-unread"));
    }
}

fn surface_extrusion(result: &DecodeResult) -> (bool, &Span<Length>) {
    let FeatureOperation::Extrude(extrude) = &feature(result, FIRST_SURFACE).definition.operation
    else {
        panic!("expected an extrusion");
    };
    let Some(ExtrudeDirection::ProfileNormal {
        reversed: Some(Dimension::Literal(reversed)),
    }) = &extrude.direction
    else {
        panic!("expected a profile normal direction");
    };
    (*reversed, extrude.span.as_ref().unwrap())
}

fn amount(millimetres: f64) -> Box<Limit<Length>> {
    Box::new(Limit::Amount(Dimension::Literal(
        Length::new(millimetres).unwrap(),
    )))
}

/// The point of a limit at a key point.
fn point_of(limit: &Limit<Length>) -> [f64; 3] {
    let Limit::ToPoint(construction) = limit else {
        panic!("expected a key point limit");
    };
    let point = construction.resolved.unwrap().get();
    [point.x, point.y, point.z]
}

#[test]
fn two_directions_of_a_surface_state_both_depths() {
    let result = decoded(&Parts {
        slots: &[(128, 403), (156, 405), (352, 400), (380, 401), (408, 406)],
        surface_slots: 412,
        ..Parts::default()
    });
    let (reversed, span) = surface_extrusion(&result);
    assert!(reversed);
    assert_eq!(
        span,
        &Span::Between {
            start: amount(4.0),
            end: amount(10.0),
        }
    );
    let Span::Between { start, end } = span else {
        panic!("two limits");
    };
    let extent = |limit: &Limit<Length>| match limit {
        Limit::Amount(Dimension::Literal(value)) => value.get(),
        _ => panic!("finite limit"),
    };
    let profile_length = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == crate::feature_list::sketch_id(101))
        .filter_map(|entity| {
            entity
                .definition
                .solved_curve()
                .and_then(cadmpeg_ir::design::ops::sketch::PlanarCurve::ends)
        })
        .map(|[a, b]| (b.u - a.u).hypot(b.v - a.v))
        .sum::<f64>();
    assert!((profile_length - 50.0).abs() < 1e-9);
    assert!((profile_length * (extent(start) + extent(end)) - 700.0).abs() < 1e-9);
    let mut ir = result.ir().clone();
    ir.source = None;
    let report = cadmpeg_check::validate::validate_neutral(&ir).unwrap();
    assert!(
        !report
            .findings
            .iter()
            .any(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );
}

#[test]
fn a_symmetric_surface_states_the_total_depth() {
    let result = decoded(&Parts {
        slots: &[(128, 404)],
        surface_slots: 412,
        ..Parts::default()
    });
    assert_eq!(
        surface_extrusion(&result).1,
        &Span::Symmetric {
            amount: Some(Dimension::Literal(Length::new(25.0).unwrap())),
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        }
    );
}

#[test]
fn a_surface_ends_at_the_key_point_of_each_direction() {
    let result = decoded(&Parts {
        slots: &[
            (100, 407),
            (128, 403),
            (156, 501),
            (352, 407),
            (380, 401),
            (408, 503),
        ],
        surface_slots: 412,
        ..Parts::default()
    });
    let (reversed, span) = surface_extrusion(&result);
    assert!(reversed);
    let Span::Between { start, end } = span else {
        panic!("expected two limits");
    };
    assert_eq!(point_of(end), [-50.0, -30.0, 0.0]);
    assert_eq!(point_of(start), [50.0, 30.0, 40.0]);
    assert!(charges(&result, "feature.key-point-pick-assumed"));
    assert!(!charges(&result, "feature.key-point-sides-assumed"));
}

#[test]
fn an_extent_of_the_older_class_name_ends_at_its_key_point() {
    let slots: &'static [(usize, u32)] = &[(100, 407), (128, 403), (156, 501)];
    let current = decoded(&Parts {
        slots,
        surface_slots: 412,
        ..Parts::default()
    });
    let older = decoded(&Parts {
        slots,
        surface_slots: 412,
        extent_class: "linear key-point extent Object",
        ..Parts::default()
    });
    assert_eq!(surface_extrusion(&older), surface_extrusion(&current));
    let Span::Between { end, .. } = surface_extrusion(&older).1 else {
        panic!("expected one limit");
    };
    assert_eq!(point_of(end), [-50.0, -30.0, 0.0]);
    assert!(charges(&older, "feature.legacy-operands-assumed"));
    assert!(!charges(&current, "feature.legacy-operands-assumed"));
}

#[test]
fn a_symmetric_surface_to_a_key_point_charges_the_sides() {
    let result = decoded(&Parts {
        slots: &[(100, 407), (128, 404), (156, 501)],
        surface_slots: 412,
        ..Parts::default()
    });
    let Span::Symmetric {
        limit: Some(limit), ..
    } = surface_extrusion(&result).1
    else {
        panic!("expected a symmetric limit");
    };
    assert_eq!(point_of(limit), [-50.0, -30.0, 0.0]);
    assert!(charges(&result, "feature.key-point-pick-assumed"));
    assert!(charges(&result, "feature.key-point-sides-assumed"));
}

#[test]
fn an_external_key_point_of_a_surface_direction_keeps_its_link_texts() {
    for (extents, prefix, point) in [
        ([(156, 505), (408, 503)], "", [50.0, 30.0, 40.0]),
        ([(156, 501), (408, 505)], "second-", [20.0, 10.0, 60.0]),
    ] {
        let mut slots = vec![(100, 407), (128, 403), (352, 407), (380, 401)];
        slots.extend(extents);
        let result = decoded(&Parts {
            slots: &slots,
            surface_slots: 412,
            ..Parts::default()
        });
        let Span::Between { start, .. } = surface_extrusion(&result).1 else {
            panic!("expected two limits");
        };
        assert_eq!(point_of(start), point);
        assert!(charges(&result, "feature.external-vertex-assumed"));
        let FeatureOperation::Extrude(extrude) =
            &feature(&result, FIRST_SURFACE).definition.operation
        else {
            panic!("expected an extrusion");
        };
        let found: Vec<_> = extrude
            .native_options
            .iter()
            .filter(|(name, _)| name.as_str().contains("key-point-"))
            .map(|(name, value)| {
                let NativeOption::Text(Dimension::Literal(text)) = value else {
                    panic!("expected a text");
                };
                (name.as_str(), text.as_str())
            })
            .collect();
        let expected = [
            ("own-occurrence", TEXTS[2]),
            ("source-document", TEXTS[0]),
            ("source-occurrence", TEXTS[1]),
        ]
        .map(|(name, text)| (format!("solidedge:{prefix}key-point-{name}"), text));
        assert_eq!(
            found,
            expected
                .each_ref()
                .map(|(name, text)| (name.as_str(), *text))
        );
    }
}

#[test]
fn an_unread_second_direction_keeps_the_first_and_charges() {
    let one_side = Span::one_side(*amount(25.0));
    let total = Span::symmetric(
        Dimension::Literal(Length::new(25.0).unwrap()),
        SymmetricMeasure::Total,
    );
    for (slots, surface_slots, expected) in [
        (&[(408, 406)][..], 412, &one_side),
        (&[][..], 411, &one_side),
        (&[(352, 400), (380, 401), (408, 406)][..], 412, &one_side),
        (
            &[(128, 404), (352, 400), (380, 401), (408, 406)][..],
            412,
            &total,
        ),
    ] {
        let result = decoded(&Parts {
            surface_slots,
            slots,
            ..Parts::default()
        });
        assert_eq!(surface_extrusion(&result).1, expected);
        let surface = feature(&result, FIRST_SURFACE);
        assert_eq!(surface.unstated, Some(Unstated::Members));
        assert!(charges(&result, "feature.construction-extrude-unread"));
    }
}

#[test]
fn words_without_a_slot_header_state_no_second_direction() {
    let result = decoded(&Parts {
        surface_slots: 412,
        slots: &[(352, 0x000b_07d1), (380, 0x0034_002f), (408, 0x0033_0030)],
        second_header: [0, 1],
        ..Parts::default()
    });
    assert_eq!(surface_extrusion(&result).1, &Span::one_side(*amount(25.0)));
    assert_eq!(feature(&result, FIRST_SURFACE).unstated, None);
    assert!(!charges(&result, "feature.construction-extrude-unread"));
}

#[test]
fn an_invalid_key_point_of_the_first_direction_is_refused() {
    let result = decoded(&Parts {
        surface_slots: 412,
        slots: &[(100, 407), (156, 502)],
        ..Parts::default()
    });
    assert!(matches!(
        feature(&result, FIRST_SURFACE).definition.operation,
        FeatureOperation::Unresolved {
            family: cadmpeg_ir::design::feature::OperationFamily::Extrude,
            ..
        }
    ));
    assert!(charges(&result, "feature.construction-extrude-unread"));
}
