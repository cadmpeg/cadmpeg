// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::{Boolean, BooleanOp, Targets};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picks};

use crate::feature_list::feature_id;
use crate::test_support::bodies::{body_proxy, cutout_bodies, CutoutBodies};
use crate::test_support::decode;

const UNREAD: &str = "feature.boolean-target-unread";
const ASSUMED: &str = "feature.boolean-target-assumed";

fn form<'a>(features: [&'a [u32]; 2], target: Option<&'a [u8]>) -> CutoutBodies<'a> {
    CutoutBodies {
        features,
        target,
        target_class: 18,
        profiles: 1,
        order: &[10, 20, 30],
        owner: true,
        target_slot: true,
        later: None,
        second_creator_read: true,
    }
}

fn readable_cutout(result: &DecodeResult, profiles: usize) -> &Extrude {
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id == feature_id(30))
        .unwrap();
    let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
        panic!("cutout")
    };
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("profiles")
    };
    assert_eq!(picks.as_slice().len(), profiles);
    let Some(Span::Between { start, end }) = &extrude.span else {
        panic!("finite cutout")
    };
    assert_eq!(**start, Limit::AtOrigin);
    let Limit::Amount(Dimension::Literal(depth)) = &**end else {
        panic!("cutout depth")
    };
    assert!((depth.get() - 10.0).abs() < 1e-9);
    assert!(matches!(
        extrude.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            ..
        })
    ));
    assert!(
        crate::test_support::messages(result, "feature.extent-unread")
            .iter()
            .all(|message| !message.contains("0x1e"))
    );
    extrude
}

fn check(form: &CutoutBodies<'_>, expected: &[(u32, i64)], assumed: bool) {
    let result = decode(cutout_bodies(form));
    let ir = result.ir();
    for creator in [10, 20] {
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id == feature_id(creator))
            .unwrap();
        let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
            panic!("extrusion")
        };
        assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
        // The stored body creator record says so, not the order alone.
        assert_eq!(
            result.source_fidelity().annotations.exactness()[feature.id.as_str()]
                .fields()
                .get("definition.operation.value.output.boolean"),
            Some(&cadmpeg_ir::Exactness::Derived)
        );
    }
    let extrude = readable_cutout(&result, form.profiles);
    let Some(Boolean::Apply {
        targets: Some(Targets::Selected(selection)),
        ..
    }) = &extrude.output.boolean
    else {
        panic!("selected targets")
    };
    assert_eq!(selection.at, Anchor::Input);
    if expected.is_empty() {
        assert_eq!(selection.picks, Picks::Unread);
    } else {
        let Picks::Named(picks) = &selection.picks else {
            panic!("named targets")
        };
        let found = picks
            .as_slice()
            .iter()
            .map(|pick| {
                let Some(native) = &pick.native else {
                    panic!("body name")
                };
                let NativeNameValue::Integers(ids) = &native.value else {
                    panic!("body identifier")
                };
                assert_eq!(ids.len(), 1);
                (pick.target.clone(), ids[0])
            })
            .collect::<Vec<_>>();
        let expected = expected
            .iter()
            .map(|(creator, body)| (PickTarget::FeatureResult(feature_id(*creator)), *body))
            .collect::<Vec<_>>();
        assert_eq!(found, expected);
    }
    assert_eq!(
        crate::test_support::messages(&result, UNREAD).len(),
        usize::from(expected.is_empty())
    );
    assert_eq!(
        crate::test_support::messages(&result, ASSUMED).len(),
        usize::from(assumed)
    );
}

#[test]
fn cutout_bodies_follow_the_recorded_active_or_selected_bodies() {
    for (features, expected) in [
        ([&[10, 30][..], &[20][..]], vec![(10, 1)]),
        ([&[10][..], &[20, 30][..]], vec![(20, 101)]),
        ([&[10, 30][..], &[20, 30][..]], vec![(10, 1), (20, 101)]),
    ] {
        check(&form(features, None), &expected, false);
        let proxy = body_proxy(
            &expected
                .iter()
                .map(|(_, id)| u32::try_from(*id).unwrap())
                .collect::<Vec<_>>(),
        );
        check(&form(features, Some(&proxy)), &expected, false);
    }
}

#[test]
fn cutout_bodies_keep_selected_unchanged_bodies_by_assumption() {
    let proxy = body_proxy(&[101, 1]);
    check(
        &form([&[10, 30], &[20]], Some(&proxy)),
        &[(10, 1), (20, 101)],
        true,
    );
    let mut shifted = form([&[10], &[20, 30]], Some(&proxy));
    shifted.profiles = 3;
    check(&shifted, &[(10, 1), (20, 101)], true);
    shifted.target = None;
    check(&shifted, &[(20, 101)], true);
}

#[test]
fn cutout_bodies_refuse_conflicting_absent_or_future_targets() {
    let first = body_proxy(&[1]);
    let unknown = body_proxy(&[1, 7]);
    for form in [
        form([&[10], &[20]], Some(&first)),
        form([&[10], &[20]], None),
        form([&[10], &[20, 30]], Some(&first)),
        form([&[10, 30], &[20]], Some(&unknown)),
    ] {
        check(&form, &[], false);
    }
    let mut future = form([&[10], &[20, 30]], None);
    future.order = &[10, 30, 20];
    check(&future, &[], false);
    let mut missing = form([&[10, 30], &[20]], Some(&first));
    missing.owner = false;
    let result = decode(cutout_bodies(&missing));
    readable_cutout(&result, missing.profiles);
    assert_eq!(crate::test_support::messages(&result, UNREAD).len(), 1);
}

#[test]
fn cutout_bodies_refuse_a_changed_body_without_a_readable_creator() {
    let both = body_proxy(&[1, 101]);
    let first = body_proxy(&[1]);
    for target in [None, Some(&both[..]), Some(&first[..])] {
        let mut stored = form([&[10, 30], &[20, 30]], target);
        stored.second_creator_read = false;
        let result = decode(cutout_bodies(&stored));
        let extrude = readable_cutout(&result, stored.profiles);
        assert!(!matches!(
            &extrude.output.boolean,
            Some(Boolean::Apply {
                targets: Some(Targets::Selected(selection)),
                ..
            }) if matches!(selection.picks, Picks::Named(_))
        ));
        assert!(crate::test_support::messages(&result, UNREAD)
            .iter()
            .any(|message| message.contains("0x1e")));
    }
}

#[test]
fn cutout_bodies_refuse_unread_operands_instead_of_guessing_from_records() {
    let good = body_proxy(&[1]);
    for class in [0, 6] {
        let mut wrong = form([&[10, 30], &[20]], Some(&good));
        wrong.target_class = class;
        check(&wrong, &[], false);
    }
    let mut truncated = form([&[10, 30], &[20]], None);
    truncated.target_slot = false;
    check(&truncated, &[], false);
    let mut malformed = body_proxy(&[1, 101]);
    malformed.pop();
    for proxy in [malformed, body_proxy(&[]), body_proxy(&[1, 1]), vec![0; 34]] {
        check(&form([&[10, 30], &[20]], Some(&proxy)), &[], false);
    }
}

#[test]
fn cutout_bodies_respect_later_unknown_effects_and_charge_possible_merges() {
    let proxy = body_proxy(&[1]);
    let mut later = form([&[10, 30], &[20]], None);
    later.order = &[10, 20, 30, 40];
    later.later = Some("JMBodyStateToggleAssocFunction");
    check(&later, &[], false);
    later.target = Some(&proxy);
    check(&later, &[(10, 1)], false);
    later.target = None;
    later.later = Some("JMProtrusionFunction");
    check(&later, &[(10, 1)], true);
}

#[test]
fn cutout_after_an_unreadable_feature_keeps_its_extent_and_target_reading() {
    let proxy = body_proxy(&[101]);
    for order in [&[9, 10, 20, 30][..], &[10, 20, 9, 30]] {
        let mut stored = form([&[10], &[20, 30]], Some(&proxy));
        stored.order = order;
        check(&stored, &[(20, 101)], false);
        stored.target_slot = false;
        check(&stored, &[], false);
        stored.owner = false;
        let result = decode(cutout_bodies(&stored));
        readable_cutout(&result, stored.profiles);
        assert_eq!(crate::test_support::messages(&result, UNREAD).len(), 1);
        assert_eq!(
            crate::test_support::messages(&result, "feature.storage-unread").len(),
            1
        );
        for creator in [10, 20] {
            let feature = result
                .ir()
                .design
                .features
                .iter()
                .find(|feature| feature.id == feature_id(creator))
                .unwrap();
            let FeatureOperation::Extrude(extrude) = &feature.definition.operation else {
                panic!("extrusion")
            };
            if order[0] == creator {
                assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
            } else {
                assert!(matches!(
                    extrude.output.boolean,
                    Some(Boolean::Apply {
                        op: BooleanOp::Join,
                        ..
                    })
                ));
            }
        }
    }
}
