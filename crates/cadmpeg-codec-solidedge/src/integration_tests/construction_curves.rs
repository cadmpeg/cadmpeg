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
use cadmpeg_ir::design::options::{BodyForm, Boolean};
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picked, Picks};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::topology::Unstated;

use crate::features::feature_id;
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

/// The parts of the document that a test changes.
struct Parts {
    /// Bytes of the first surface after its function name.
    surface_slots: usize,
    /// Whether the first surface names a depth dimension.
    depth: bool,
    /// Bytes of the curve after its function name.
    curve_slots: usize,
    /// The counted name that the first face set proxy holds.
    face_set_name: &'static str,
    /// The feature that the second face set proxy names.
    second_faces_of: u32,
    /// The feature that the path proxy names.
    path_of: u32,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            surface_slots: 160,
            depth: true,
            curve_slots: 100,
            face_set_name: "JMGetAllFacesOfFeature",
            second_faces_of: SECOND_SURFACE,
            path_of: CURVE,
        }
    }
}

fn put(body: &mut [u8], at: usize, value: u32) {
    body[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn construction(function: &str, slots: usize, words: &[(usize, u32)]) -> Vec<u8> {
    let mut body = part_body(function);
    let end = body.len();
    body.resize(end + 200, 0);
    for &(at, value) in words {
        put(&mut body, end + at, value);
    }
    body.truncate(end + slots);
    body
}

/// A proxy that holds the counted `name` and, `gap` bytes after it, `feature`,
/// followed by `records`.
fn named_proxy(name: &str, gap: usize, feature: u32, records: &[u8]) -> Vec<u8> {
    let mut proxy = vec![0_u8; 8];
    proxy.extend(u32::try_from(name.len() + 1).unwrap().to_le_bytes());
    proxy.extend(name.as_bytes());
    proxy.push(0);
    proxy.extend(vec![0; gap]);
    proxy.extend(feature.to_le_bytes());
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

fn object(id: u32, form: u16, body: Vec<u8>) -> Object {
    Object {
        id,
        form,
        flags: 0,
        body,
    }
}

fn decoded(parts: &Parts) -> DecodeResult {
    let surface_words = |profile, side| {
        [
            (72_usize, profile),
            (100, 400),
            (128, side),
            (156, if parts.depth { 402 } else { 0 }),
        ]
    };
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
                &surface_words(101, 401),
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
    let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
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

#[test]
fn a_path_that_names_no_earlier_intersection_curve_leaves_the_sweep_unread() {
    for path_of in [1, FIRST_SURFACE] {
        let result = decoded(&Parts {
            path_of,
            ..Parts::default()
        });
        assert!(matches!(
            feature(&result, SWEEP).definition.operation,
            FeatureOperation::Unresolved { .. }
        ));
        assert!(charges(&result, "feature.extent-unread"));
        assert!(!charges(&result, "feature.sweep-curve-path-assumed"));
    }
}
