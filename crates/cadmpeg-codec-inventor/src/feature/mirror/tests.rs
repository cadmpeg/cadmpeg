// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::maps::BodyDecision;
use crate::feature::node::{Node, Nodes};
use crate::feature::operation::{Operations, PatternLaw, Seed};
use crate::feature::tests::{reference, segment};
use crate::feature::WORK_PLANE_TYPE;
use crate::record_identity::{Located, RecordTypeId};
use crate::test_support::mirror::{pattern, property, seed, supplied_form, Fixture};
use cadmpeg_core::decode::{DecodeArena, DecodePolicy, ResourceDimension};

impl MirrorIndex<'_> {
    pub(super) fn resolve(
        &self,
        source: &PmDcPatternFeature,
        label: &PmDcFeatureLabel,
        seed_feature: impl FnMut(u32) -> Option<FeatureId>,
    ) -> Option<ResolvedMirror> {
        self.resolve_with_refusal(source, label, seed_feature, |_| {})
    }
}

#[test]
fn mirrors_keep_ordered_feature_seeds_and_reflect_about_the_offset_plane() {
    for version in [15, 16, 19, 20, 21, 22, 23, 25, 28, 29, 30, 31] {
        let fixture = Fixture::new(false).at_version(version);
        let source = pattern(version, false, &[5, 3], &[]);
        let resolved = fixture
            .index()
            .resolve(&source, &fixture.label, seed)
            .expect("feature mirror");
        let Operation::Pattern { seeds, law } = resolved.operation else {
            panic!("pattern")
        };
        assert!(
            matches!(&seeds[..], [Seed::Feature(first), Seed::Feature(second)]
            if *first == seed(4).expect("seed") && *second == seed(2).expect("seed"))
        );
        let PatternLaw::Mirror(plane) = law else {
            panic!("reflection")
        };
        assert_eq!(plane.origin.get(), Point3::new(20.0, 0.0, 0.0));
        assert_eq!(plane.normal.as_raw(), &Vector3::new(1.0, 0.0, 0.0));
        assert_eq!(plane.record, fixture.planes[0].id());
        assert_eq!(
            resolved.result.expect("result").bodies,
            vec![NonBlankString::new(fixture.properties[3].id()).expect("body id")]
        );
    }
}

#[test]
fn body_mirrors_select_the_listed_body_wrappers_under_the_input_collection() {
    let fixture = Fixture::new(true);
    let source = pattern(19, true, &[], &[]);
    let resolved = fixture
        .index()
        .resolve(&source, &fixture.label, |_| None)
        .expect("body mirror");
    let Operation::Pattern { seeds, .. } = resolved.operation else {
        panic!("pattern")
    };
    assert!(
        matches!(&seeds[..], [Seed::Bodies(operand)] if matches!(&operand.decision,
        BodyDecision::Local { native, names } if *native == fixture.properties[2].id()
            && *names == vec![fixture.properties[3].id()]))
    );
    assert_eq!(
        resolved.result.expect("result").native,
        fixture.properties[2].id()
    );
}

/// Labels that name the seeds at ordinals 2 and 4 with `classes`.
fn seed_labels(classes: [ClassId; 2]) -> Vec<PmDcFeatureLabel> {
    [2, 4]
        .into_iter()
        .zip(classes)
        .map(|(ordinal, class)| crate::feature::tests::test_label(ordinal, 0, class, &[]))
        .collect()
}

#[test]
fn a_mirror_of_fillets_without_a_result_slot_keeps_its_seeds_and_names_no_body() {
    let mut fixture = Fixture::new(false);
    fixture.generated_labels = seed_labels([crate::feature::FILLET_CLASS_ID; 2]);
    let source = pattern(19, false, &[5, 3], &[(9, 0)]);
    let resolved = fixture
        .index()
        .resolve(&source, &fixture.label, seed)
        .expect("fillet mirror");
    assert!(resolved.result.is_none());
    let Operation::Pattern {
        seeds,
        law: PatternLaw::Mirror(plane),
    } = resolved.operation
    else {
        panic!("reflection")
    };
    assert!(
        matches!(&seeds[..], [Seed::Feature(first), Seed::Feature(second)]
        if *first == seed(4).expect("seed") && *second == seed(2).expect("seed"))
    );
    assert_eq!(plane.origin.get(), Point3::new(20.0, 0.0, 0.0));
}

#[test]
fn a_mirror_without_a_result_slot_refuses_a_seed_that_is_no_fillet() {
    use crate::feature::{EXTRUSION_CLASS_ID, FILLET_CLASS_ID};
    let source = pattern(19, false, &[5, 3], &[(9, 0)]);
    let mut fixture = Fixture::new(false);
    for labels in [
        Vec::new(),
        seed_labels([FILLET_CLASS_ID, EXTRUSION_CLASS_ID]),
        seed_labels([EXTRUSION_CLASS_ID, FILLET_CLASS_ID]),
    ] {
        fixture.generated_labels = labels;
        assert!(fixture
            .index()
            .resolve(&source, &fixture.label, seed)
            .is_none());
    }
    fixture.generated_labels = seed_labels([FILLET_CLASS_ID; 2]);
    assert!(fixture
        .index()
        .resolve(&pattern(19, false, &[], &[(9, 0)]), &fixture.label, seed)
        .is_none());
}

#[test]
fn mirrors_refuse_missing_duplicate_and_unordered_seed_bindings() {
    let fixture = Fixture::new(false);
    for seeds in [vec![], vec![0], vec![7], vec![3, 3]] {
        assert!(fixture
            .index()
            .resolve(&pattern(19, false, &seeds, &[]), &fixture.label, seed)
            .is_none());
    }
    assert!(fixture
        .index()
        .resolve(&pattern(19, false, &[3], &[]), &fixture.label, |_| None)
        .is_none());
    assert!(Fixture::new(true)
        .index()
        .resolve(&pattern(19, true, &[3], &[]), &fixture.label, seed)
        .is_none());
}

#[test]
fn mirror_seeds_precede_the_mirror_under_the_same_model_root() {
    use crate::feature::history::{History, HistoryNodeKind, HistoryPlacement};

    let source = crate::feature::tests::test_feature(2, 0, &[]);
    let mut history = History::default();
    let before = HistoryPlacement {
        ordinal: 1,
        kind: HistoryNodeKind::Feature,
        below_end_of_part: false,
        model_history: false,
        model_root: 30,
        holder: crate::feature::history::WorkGeometryHolder::User,
    };
    history.placements.insert(2, before);
    history.placements.insert(
        20,
        HistoryPlacement {
            ordinal: 2,
            kind: HistoryNodeKind::Pattern,
            ..before
        },
    );
    assert_eq!(seed_feature_id(&history, 20, &source.identity), seed(2));
    for invalid in [
        HistoryPlacement {
            ordinal: 2,
            ..before
        },
        HistoryPlacement {
            ordinal: 3,
            ..before
        },
        HistoryPlacement {
            model_root: 31,
            ..before
        },
        HistoryPlacement {
            kind: HistoryNodeKind::Sketch,
            ..before
        },
    ] {
        history.placements.insert(2, invalid);
        assert!(seed_feature_id(&history, 20, &source.identity).is_none());
    }
    history.placements.insert(
        2,
        HistoryPlacement {
            kind: HistoryNodeKind::Pattern,
            ..before
        },
    );
    let mut circular = source.identity.clone();
    circular.type_id = RecordTypeId::from_bytes(crate::feature::CIRCULAR_PATTERN_FEATURE_TYPE);
    assert!(seed_feature_id(&history, 20, &circular).is_some());
    history.placements.insert(2, before);
    let mut wrong_type = source.identity.clone();
    wrong_type.type_id = RecordTypeId::from_bytes(WORK_PLANE_TYPE);
    assert!(seed_feature_id(&history, 20, &wrong_type).is_none());
}

#[test]
fn mirror_projection_keeps_resource_refusals() {
    let fixture = Fixture::new(false);
    let source = pattern(19, false, &[3], &[]);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    assert!(matches!(
        fixture.index().project(&ctx, &source, &fixture.label, seed, |_| {}, |_| {}),
        Some(Err(CodecError::ResourceLimit(limit)))
            if limit.dimension == ResourceDimension::Entities
    ));
}

#[test]
fn mirrors_refuse_nonorthogonal_plane_frames_and_nonidentity_placements() {
    let source = pattern(19, false, &[3], &[]);
    let mut fixture = Fixture::new(false);
    let mut plane = (*fixture.planes[0]).clone();
    plane.u_axis = plane.v_axis;
    fixture.planes[0] = Located::new(
        plane,
        RecordTypeId::from_bytes(WORK_PLANE_TYPE),
        segment(),
        103,
    );
    assert!(fixture
        .index()
        .resolve(&source, &fixture.label, seed)
        .is_none());
    let mut fixture = Fixture::new(false);
    let mut transform = (*fixture.transforms[0]).clone();
    let mut rows = IDENTITY;
    rows[0][3] = 1.0;
    transform.matrix = crate::compact_matrix::CompactMatrix::try_from_rows(0x8429, 0x7bd6, rows)
        .expect("translated matrix");
    fixture.transforms[0] = Located::new(
        transform,
        RecordTypeId::from_bytes(crate::pmdc::inventor_id(0x9087_4d18)),
        segment(),
        100,
    );
    assert!(fixture
        .index()
        .resolve(&source, &fixture.label, seed)
        .is_none());
}

#[test]
fn every_unresolved_mirror_operand_has_a_pinned_loss() {
    for (name, fixture, source) in crate::test_support::mirror::refusal_cases() {
        let mut refusal = None;
        assert!(
            fixture
                .index()
                .resolve_with_refusal(&source, &fixture.label, seed, |value| refusal = Some(value))
                .is_none(),
            "{name}"
        );
        let losses = native_losses(&[source], crate::feature::node::Nodes::EMPTY, &[refusal]);
        assert_eq!(losses.len(), 1, "{name}");
        assert_eq!(
            losses[0].code.local_code(),
            crate::test_support::mirror::refusal_code(&name),
            "{name}"
        );
    }
}

#[test]
fn mirror_boolean_losses_report_the_first_failed_control() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    for version in [19, 21, 29] {
        for (slot7, slot11, first) in [
            (true, None, 7),
            (true, Some(false), 7),
            (true, Some(true), 7),
            (false, Some(true), 11),
        ] {
            let (fixture, source) =
                crate::test_support::mirror::body_boolean_form(version, slot7, slot11);
            let mut refusal = None;
            assert!(fixture
                .index()
                .project(
                    &ctx,
                    &source,
                    &fixture.label,
                    seed,
                    |value| {
                        assert!(refusal.is_none());
                        refusal = Some(value);
                    },
                    |_| {}
                )
                .is_none());
            let losses = native_losses(&[source], crate::feature::node::Nodes::EMPTY, &[refusal]);
            assert_eq!(losses.len(), 1);
            assert_eq!(losses[0].code.local_code(), "feature.mirror-boolean-native");
            assert_eq!(
                losses[0].message,
                format!(
                    "Mirror slot {first} has a true Boolean with an unresolved construction role."
                )
            );
        }
        let (fixture, source) =
            crate::test_support::mirror::body_boolean_form(version, false, Some(false));
        let mut refusal = None;
        let mut operation = None;
        fixture
            .index()
            .project(
                &ctx,
                &source,
                &fixture.label,
                seed,
                |value| {
                    refusal = Some(value);
                },
                |value| operation = Some(value),
            )
            .expect("false controls")
            .expect("body projection");
        let node =
            Node::feature(&source.identity, source.id(), 0, Some(&fixture.label)).expect("node");
        let operations = Operations::from([(source.id(), operation.expect("operation"))]);
        assert!(refusal.is_none());
        assert!(native_losses(
            &[source],
            Nodes {
                nodes: std::slice::from_ref(&node),
                operations: &operations
            },
            &[refusal]
        )
        .is_empty());
    }
    let (mut fixture, source) =
        crate::test_support::mirror::body_boolean_form(19, true, Some(true));
    fixture.properties[7] = property(
        112,
        PmDcFeaturePropertyKind::Mirror {
            definition: Property::Options {
                bytes: [1; 9].into(),
            },
        },
    );
    let mut refusal = None;
    assert!(fixture
        .index()
        .project(
            &ctx,
            &source,
            &fixture.label,
            seed,
            |value| {
                refusal = Some(value);
            },
            |_| {}
        )
        .is_none());
    assert!(refusal.is_none());
    let losses = native_losses(&[source], crate::feature::node::Nodes::EMPTY, &[refusal]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.mirror-operands-native"
    );
}

#[test]
fn mirror_refusal_indices_include_other_pattern_families() {
    let source = pattern(19, true, &[], &[]);
    let mut payload = (*source).clone();
    payload.family = PmDcPatternFamily::Rectangular;
    let rectangular = Located::new(
        payload,
        RecordTypeId::from_bytes(crate::feature::RECTANGULAR_PATTERN_FEATURE_TYPE),
        segment(),
        19,
    );
    let losses = native_losses(
        &[rectangular, source],
        crate::feature::node::Nodes::EMPTY,
        &[None, Some(Refusal::Slot11)],
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code.local_code(), "feature.mirror-boolean-native");
    assert_eq!(
        losses[0].message,
        "Mirror slot 11 has a true Boolean with an unresolved construction role."
    );
}

#[test]
fn multi_operation_sheet_metal_parent_seeds_keep_the_pinned_native_loss() {
    use crate::feature::history::{History, HistoryNodeKind, HistoryPlacement};
    let fixture = Fixture::new(false);
    let source = pattern(19, false, &[3], &[]);
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    assert!(fixture
        .index()
        .project(&ctx, &source, &fixture.label, seed, |_| {}, |_| {})
        .is_some());
    let mut history = History::default();
    let before = HistoryPlacement {
        ordinal: 1,
        kind: HistoryNodeKind::Feature,
        below_end_of_part: false,
        model_history: true,
        model_root: 30,
        holder: crate::feature::history::WorkGeometryHolder::User,
    };
    history.placements.insert(2, before);
    history.placements.insert(
        20,
        HistoryPlacement {
            ordinal: 2,
            kind: HistoryNodeKind::Pattern,
            ..before
        },
    );
    for type_id in [
        "904bc1c4d311ff2860004da99dccefb0",
        "08dcddc3d311d0976000a7a99dccefb0",
    ] {
        let parent = crate::record_identity::RecordIdentity {
            segment_token: segment(),
            record_ordinal: 2,
            type_id: RecordTypeId::try_from(type_id.to_owned()).expect("type identity"),
        };
        assert!(fixture
            .index()
            .project(
                &ctx,
                &source,
                &fixture.label,
                |_| seed_feature_id(&history, 20, &parent),
                |_| {},
                |_| {},
            )
            .is_none());
        let losses = native_losses(
            std::slice::from_ref(&source),
            crate::feature::node::Nodes::EMPTY,
            &[],
        );
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "feature.mirror-operands-native"
        );
    }
}

fn mirror_plane_reference(fixture: &Fixture, source: &PmDcPatternFeature) -> String {
    let resolved = fixture
        .index()
        .resolve(source, &fixture.label, |_| None)
        .expect("body mirror");
    let Operation::MirrorBodies { plane, .. } = resolved.operation else {
        panic!("mirror shape")
    };
    plane.record
}

#[test]
fn a_plane_supplied_by_a_work_plane_keeps_the_native_reference() {
    let (plain, source) = crate::test_support::mirror::replacement_form();
    let native = plain.planes[0].id();
    assert_eq!(mirror_plane_reference(&plain, &source), native);
    let (fixture, source) = supplied_form();
    assert_eq!(mirror_plane_reference(&fixture, &source), native);
}

fn with_supplier(
    change: impl FnOnce(&mut crate::feature::PmDcWorkPlanePayload),
) -> (Fixture, PmDcPatternFeature) {
    let (mut fixture, source) = supplied_form();
    let mut payload = (*fixture.planes[1]).clone();
    change(&mut payload);
    fixture.planes[1] = Located::new(
        payload,
        fixture.planes[1].identity.type_id.clone(),
        segment(),
        Fixture::SUPPLIER,
    );
    (fixture, source)
}

#[test]
fn a_plane_reference_that_does_not_prove_the_plane_stays_native() {
    let real = |value: f64| cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite");
    let mut cases = vec![
        (
            "offset supplier",
            with_supplier(|plane| plane.origin[0] = real(2.5)),
        ),
        (
            "tilted supplier",
            with_supplier(|plane| plane.u_axis[0] = real(1.0e-6)),
        ),
    ];
    let (mut fixture, source) = supplied_form();
    fixture.planes[1] = Located::new(
        (*fixture.planes[1]).clone(),
        RecordTypeId::from_bytes(crate::feature::SURFACE_TYPE),
        segment(),
        Fixture::SUPPLIER,
    );
    cases.push(("supplier of another record type", (fixture, source)));
    for (name, owner, target) in [
        ("record owned by another plane", 106, Fixture::SUPPLIER + 1),
        ("record targeting its owner", 104, 104),
    ] {
        let (mut fixture, source) = supplied_form();
        let last = fixture.properties.len() - 1;
        fixture.properties[last] = property(
            109,
            PmDcFeaturePropertyKind::Mirror {
                definition: Property::PlaneReference {
                    owner: reference(owner),
                    target: reference(target),
                    role: 4,
                },
            },
        );
        cases.push((name, (fixture, source)));
    }
    let (mut fixture, source) = supplied_form();
    fixture.planes.pop();
    cases.push(("missing supplier", (fixture, source)));
    for (name, (fixture, source)) in cases {
        assert_eq!(
            mirror_plane_reference(&fixture, &source),
            fixture.planes[0].id(),
            "{name}"
        );
    }
}

fn sheet_metal_parent(
    type_id: [u8; 16],
    ordinal: u32,
    children: &[u32],
) -> crate::feature::sheet_metal::flange::Flange {
    let mut bytes = crate::test_support::test_fixtures::content_at(73, 19, &[]);
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    bytes.extend_from_slice(&2_u16.to_le_bytes());
    bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
    let count = u32::try_from(children.len()).expect("count");
    bytes.extend_from_slice(&count.to_le_bytes());
    if count != 0 {
        for value in [1_u32, 0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    for child in children {
        bytes.extend_from_slice(&(0x8000_0000 | (child + 1)).to_le_bytes());
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    let payload = crate::test_support::test_fixtures::parse(&bytes, |ctx, view| {
        crate::feature::sheet_metal::flange::parse(ctx, view, 19)
    })
    .expect("sheet-metal parent");
    Located::new(
        payload,
        RecordTypeId::from_bytes(type_id),
        segment(),
        ordinal,
    )
}

#[test]
fn sheet_metal_parent_seeds_stand_for_their_ordered_child_features() {
    use crate::feature::sheet_metal::flange::{CONTOUR_TYPE, FACE_TYPE, TYPE};
    let fixture = Fixture::new(false);
    let token = segment();
    for type_id in [FACE_TYPE, TYPE, CONTOUR_TYPE] {
        let parent = sheet_metal_parent(type_id, 6, &[4, 2]);
        let index = fixture
            .index()
            .with_sheet_metal_parents(std::iter::once(&parent));
        assert_eq!(index.seed_ordinals(token.as_str(), 6), [4, 2]);
        assert_eq!(index.seed_ordinals(token.as_str(), 5), [5]);
        let source = pattern(19, false, &[7], &[]);
        let resolved = index
            .resolve(&source, &fixture.label, seed)
            .expect("parent mirror");
        let Operation::Pattern { seeds, .. } = resolved.operation else {
            panic!("pattern")
        };
        assert!(
            matches!(&seeds[..], [Seed::Feature(first), Seed::Feature(second)]
            if *first == seed(4).expect("seed") && *second == seed(2).expect("seed"))
        );
    }
    let parent = sheet_metal_parent(FACE_TYPE, 6, &[4, 2]);
    let index = fixture
        .index()
        .with_sheet_metal_parents(std::iter::once(&parent));
    // A child that is also listed, or listed twice, repeats a seed.
    assert!(index
        .resolve(&pattern(19, false, &[7, 5], &[]), &fixture.label, seed)
        .is_none());
    let twice = sheet_metal_parent(FACE_TYPE, 6, &[4, 4]);
    assert!(fixture
        .index()
        .with_sheet_metal_parents(std::iter::once(&twice))
        .resolve(&pattern(19, false, &[7], &[]), &fixture.label, seed)
        .is_none());
    // A child that is not an earlier feature, or a parent without children.
    let missing = sheet_metal_parent(FACE_TYPE, 6, &[4, 7]);
    assert!(fixture
        .index()
        .with_sheet_metal_parents(std::iter::once(&missing))
        .resolve(&pattern(19, false, &[7], &[]), &fixture.label, seed)
        .is_none());
    let empty = sheet_metal_parent(FACE_TYPE, 6, &[]);
    assert!(fixture
        .index()
        .with_sheet_metal_parents(std::iter::once(&empty))
        .resolve(&pattern(19, false, &[7], &[]), &fixture.label, seed)
        .is_none());
    // A record of another type is no parent.
    let other = sheet_metal_parent([0; 16], 6, &[4, 2]);
    assert!(fixture
        .index()
        .with_sheet_metal_parents(std::iter::once(&other))
        .resolve(&pattern(19, false, &[7], &[]), &fixture.label, seed)
        .is_none());
}
