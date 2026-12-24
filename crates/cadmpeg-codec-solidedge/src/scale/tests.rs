// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]
use super::*;
use crate::psm::SpaceMap;

/// A listed feature before its scale is read.
fn unread_scale() -> cadmpeg_ir::design::feature::Feature {
    cadmpeg_ir::design::feature::Feature {
        id: feature_id(10),
        name: None,
        suppressed: None,
        definition: cadmpeg_ir::design::feature::FeatureDefinition {
            operation: FeatureOperation::TransformBodies(Box::new(TransformBodies {
                bodies: Selection {
                    at: Anchor::Input,
                    picks: Picks::Unread,
                    native: None,
                },
                transformation: Transformation {
                    steps: Vec::new(),
                    resolved: None,
                },
                mode: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            })),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    }
}

#[test]
fn factors_and_origin_survive_an_unresolved_body_and_invalid_axis() {
    let (bytes, map, types) =
        crate::test_support::scale::cluster([2.0, 0.0, -4.0], [0.01, -0.02, 0.03], 101);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&types).unwrap();
    let object = cluster.object(10).unwrap();
    let (_, end) = function_span(&object).unwrap();
    assert_eq!(
        double_slot(&cluster, &types, &object, end, scale_body::SX, "x").unwrap(),
        2.0
    );
    assert_eq!(
        double_slot(&cluster, &types, &object, end, scale_body::SZ, "z").unwrap(),
        -4.0
    );
    let point = origin(cluster.object(21).unwrap().bytes).unwrap();
    assert_eq!(Point3::from(point), Point3::new(10.0, -20.0, 30.0));
    let listed = [Listed {
        object: 10,
        kind: Kind::Function(Some("JMScaleBodyFunction".into())),
        suppressed: Some(false),
    }];
    let mut ir = CadIr::empty();
    ir.design.features.push(unread_scale());
    let mut losses = Vec::new();
    project(
        &cluster,
        &types,
        &listed,
        &BTreeMap::new(),
        &mut ir,
        &mut losses,
    );
    let FeatureOperation::TransformBodies(operation) = &ir.design.features[0].definition.operation
    else {
        panic!("expected body transform");
    };
    let TransformStep::Scale {
        center,
        factors: Some(ScaleFactors::PerAxis { factors, frame }),
    } = &operation.transformation.steps[0]
    else {
        panic!("expected per-axis scale");
    };
    assert!(center.is_some());
    assert_eq!(
        factors[0],
        Some(Dimension::Literal(NonZeroReal::new(2.0).unwrap()))
    );
    assert!(factors[1].is_none());
    assert_eq!(
        factors[2],
        Some(Dimension::Literal(NonZeroReal::new(-4.0).unwrap()))
    );
    assert!(frame.as_ref().unwrap().resolved.is_some());
    let Picks::Named(members) = &operation.bodies.picks else {
        panic!("expected body key");
    };
    assert!(members.as_slice()[0].native.is_some());
    assert!(members.as_slice()[0].resolved.is_none());
    let body = BodyId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "model", "body"),
        cadmpeg_ir::identity_key!("synthetic"),
    );
    let keys = BTreeMap::from([(101, body)]);
    let mut resolved_losses = Vec::new();
    project(
        &cluster,
        &types,
        &listed,
        &keys,
        &mut ir,
        &mut resolved_losses,
    );
    assert_eq!(resolved_losses.len(), 1);
    let FeatureOperation::TransformBodies(operation) = &ir.design.features[0].definition.operation
    else {
        panic!("expected body transform");
    };
    let Picks::Named(members) = &operation.bodies.picks else {
        panic!("expected body key");
    };
    assert_eq!(members.as_slice()[0].resolved, None);
    let report = cadmpeg_ir::validate::validate_neutral(&ir).expect("validate scale feature");
    assert!(!report
        .findings
        .iter()
        .any(|finding| finding.rule.as_str() == "design.resolved-without-stored-state"));

    assert_eq!(losses.len(), 2);
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.scale-factor-invalid"));
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.scale-body-unread"));
}

#[test]
fn origin_rejects_nonfinite_and_truncated_coordinates() {
    let (bytes, map, _) = crate::test_support::scale::cluster([1.0; 3], [f64::NAN, 0.0, 0.0], 1);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    assert!(origin(cluster.object(21).unwrap().bytes).is_none());
    assert!(origin(&[]).is_none());
}

fn decode(factors: [Option<f64>; 3]) -> cadmpeg_ir::codec::DecodeResult {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let result = crate::SolidEdgeCodec
        .decode(
            &mut std::io::Cursor::new(crate::test_support::scale::document(factors)),
            &DecodeOptions::default(),
        )
        .expect("decode");
    assert!(cadmpeg_ir::validate::validate_neutral(result.ir())
        .expect("validate decoded design")
        .is_ok());
    result
}

fn charged(result: &cadmpeg_ir::codec::DecodeResult, code: SolidEdgeLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.note("").code)
}

#[test]
fn decoded_scale_feature_states_per_axis_factors_and_reports_the_selection() {
    let result = decode([Some(2.0), Some(3.0), Some(4.0)]);
    let FeatureOperation::TransformBodies(transform) =
        &result.ir().design.features[0].definition.operation
    else {
        panic!("expected body transform");
    };
    let [TransformStep::Scale {
        center: None,
        factors: Some(ScaleFactors::PerAxis { factors, frame }),
    }] = transform.transformation.steps.as_slice()
    else {
        panic!("expected one per-axis scale");
    };
    assert_eq!(
        *factors,
        [2.0_f64, 3.0, 4.0].map(|value| Some(Dimension::Literal(NonZeroReal::new(value).unwrap())))
    );
    assert!(frame.as_ref().unwrap().resolved.is_some());
    assert_eq!(transform.bodies.picks, Picks::Unread);
    assert!(charged(&result, SolidEdgeLossCode::ScaleBodyUnread));
    assert!(charged(&result, SolidEdgeLossCode::ScaleOriginUnread));
    assert!(!charged(&result, SolidEdgeLossCode::ScaleFactorInvalid));
    assert_eq!(
        result.ir().design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
}

#[test]
fn only_a_scale_with_an_unread_operand_is_marked_as_incomplete() {
    use cadmpeg_ir::topology::Unstated;
    for (factors, at, marked) in [
        ([2.0, 3.0, -4.0], [0.01, -0.02, 0.03], None),
        (
            [2.0, 3.0, -4.0],
            [f64::NAN, 0.0, 0.0],
            Some(Unstated::Members),
        ),
        (
            [2.0, 0.0, -4.0],
            [0.01, -0.02, 0.03],
            Some(Unstated::Members),
        ),
    ] {
        let (bytes, map, types) = crate::test_support::scale::cluster(factors, at, 101);
        let map = SpaceMap::parse(&map).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
        let types = TypeTable::parse(&types).unwrap();
        let listed = [Listed {
            object: 10,
            kind: Kind::Function(Some("JMScaleBodyFunction".into())),
            suppressed: Some(false),
        }];
        let mut ir = CadIr::empty();
        ir.design.features.push(unread_scale());
        project(
            &cluster,
            &types,
            &listed,
            &BTreeMap::new(),
            &mut ir,
            &mut Vec::new(),
        );
        assert_eq!(ir.design.features[0].unstated, marked);
    }
}

#[test]
fn unresolved_scale_factor_keeps_the_feature_untyped_and_reports_it() {
    for factors in [
        [None, Some(3.0), Some(4.0)],
        [Some(2.0), None, Some(4.0)],
        [Some(2.0), Some(3.0), None],
        [Some(0.0), Some(3.0), Some(4.0)],
    ] {
        let result = decode(factors);
        assert_eq!(
            result.ir().design.features[0].unstated,
            Some(cadmpeg_ir::topology::Unstated::Members)
        );
        let FeatureOperation::TransformBodies(transform) =
            &result.ir().design.features[0].definition.operation
        else {
            panic!("expected retained body transform");
        };
        let [TransformStep::Scale {
            factors:
                Some(ScaleFactors::PerAxis {
                    factors: decoded, ..
                }),
            ..
        }] = transform.transformation.steps.as_slice()
        else {
            panic!("expected retained per-axis scale");
        };
        assert_eq!(
            *decoded,
            factors.map(|factor| factor.and_then(NonZeroReal::new).map(Dimension::Literal))
        );
        assert!(charged(&result, SolidEdgeLossCode::ScaleFactorInvalid));
        assert!(charged(&result, SolidEdgeLossCode::ScaleBodyUnread));
        assert!(charged(&result, SolidEdgeLossCode::ScaleOriginUnread));
    }
}
