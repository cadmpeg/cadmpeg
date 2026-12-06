// SPDX-License-Identifier: Apache-2.0
//! A sketch that a feature keeps inside its own definition (cadir-v11.md
//! §6.1) and a group beside the timeline (§5.2), as the `Sketch` items of a
//! Fusion timeline.

use cadmpeg_ir::codec::write::MissingStateForm;
use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::container::{Container, Rollback, UnorderedKind};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::ExportReport;

use crate::loss::F3dLossCode;

use super::super::configurations::configuration;
use super::super::sketch::{
    feature, feature_id, frame, picked, point2, principal, sketch_id, Source,
};
use super::super::{fail_records, write, write_bytes_as};
use super::history::decoded_rollback;
use super::{blind, extrude, kinds, loss, sketch_and_extrude, EVALUATION_MISSING, EXTRUDE};

fn extrude_id() -> FeatureId {
    FeatureId::mint(EXTRUDE).expect("identity grammar")
}

fn timeline(ir: &mut CadIr) -> &mut Vec<Member> {
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the cube's timeline");
    };
    members
}

/// Make `owner` keep the sketch `name` inside its definition: the sketch
/// has no feature of its own.
fn keep(ir: &mut CadIr, name: &str, owner: &FeatureId) {
    let own = feature_id(name);
    ir.design.features.retain(|feature| feature.id != own);
    timeline(ir).retain(|member| *member != Member::Feature(own.clone()));
    let sketch = ir
        .design
        .sketches
        .iter_mut()
        .find(|sketch| sketch.id == sketch_id(name))
        .expect("the sketch");
    sketch.owner = owner.clone();
}

/// The cube's extrude with its profile sketch kept inside it.
fn owned_profile() -> CadIr {
    let mut ir = sketch_and_extrude(blind(), false);
    keep(&mut ir, "profile", &extrude_id());
    ir
}

/// A sketch of one line on the `XY` plane.
fn line(name: &'static str) -> Source {
    let mut source = Source::new(
        name,
        picked(principal(PrincipalEntity::XyPlane)),
        frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    );
    source.entity(
        "line",
        PlanarCurve::Line {
            start: point2(1.0, 1.0),
            end: point2(3.0, 2.0),
        },
        &[],
    );
    source
}

/// Add a second extrude of the profile after the cube's, with the timeline
/// rolled back before it.
fn roll_back_before_a_second_extrude(ir: &mut CadIr) {
    let second = feature(
        "second",
        FeatureOperation::Extrude(Box::new(extrude(blind()))),
    );
    let id = second.id.clone();
    ir.design.features.push(second);
    let Some(Container::Ordered {
        members, rollback, ..
    }) = ir.design.containers.first_mut()
    else {
        panic!("the cube's timeline");
    };
    let at = members
        .iter()
        .position(|member| *member == Member::Feature(extrude_id()))
        .expect("the extrude");
    members.insert(at + 1, Member::Feature(id.clone()));
    *rollback = Some(Rollback::Before(Member::Feature(id)));
    ir.design.scopes[0].current[0].at = Position::After(Member::Feature(extrude_id()));
}

/// Move the feature `name` from the timeline to a root group beside it.
fn group(ir: &mut CadIr, name: &str) -> ContainerId {
    let member = Member::Feature(feature_id(name));
    timeline(ir).retain(|candidate| *candidate != member);
    let id = ContainerId::mint("test:design:container#group").expect("identity grammar");
    ir.design.containers.push(Container::Unordered {
        name: None,
        id: id.clone(),
        kind: UnorderedKind::Group,
        members: [member].into_iter().collect(),
    });
    ir.design.scopes[0].roots.push(id.clone());
    id
}

/// The sketch each decoded extrude's profile picks, with whether its
/// feature stands before the extrude, in timeline order.
fn profiles(decoded: &CadIr) -> Vec<(SketchId, bool)> {
    let (_, members) = decoded_rollback(decoded);
    let at = |id: &FeatureId| {
        members
            .iter()
            .position(|member| *member == Member::Feature(id.clone()))
    };
    members
        .iter()
        .filter_map(|member| {
            let Member::Feature(id) = member else {
                return None;
            };
            let record = decoded.design.features.iter().find(|f| &f.id == id)?;
            let FeatureOperation::Extrude(extrude) = &record.definition.operation else {
                return None;
            };
            let Picks::Named(picks) = &extrude.profile.picks else {
                panic!("a named profile: {:?}", extrude.profile);
            };
            let (PickTarget::Sketch(sketch) | PickTarget::SketchRegion { sketch, .. }) =
                &picks.as_slice()[0].target
            else {
                panic!("a sketch profile: {picks:?}");
            };
            let owner = &decoded
                .design
                .sketches
                .iter()
                .find(|record| &record.id == sketch)
                .expect("the picked sketch")
                .owner;
            Some((sketch.clone(), at(owner) < at(id)))
        })
        .collect()
}

fn omitted(report: &ExportReport) -> String {
    loss(
        report,
        &F3dLossCode::WriterDesignRecordOmitted.kind().to_string(),
    )
    .join("\n")
}

#[test]
fn a_sketch_an_extrude_keeps_is_written_before_it_as_its_profile() {
    let (report, decoded) = write(&owned_profile());
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    let profiles = profiles(&decoded);
    assert!(matches!(profiles.as_slice(), [(_, true)]), "{profiles:?}");
    assert!(!omitted(&report).contains("sketch"), "{}", omitted(&report));
    assert!(loss(&report, EVALUATION_MISSING)
        .iter()
        .all(|message| !message.contains(EXTRUDE)));
}

#[test]
fn a_later_extrude_picks_the_sketch_an_earlier_one_keeps() {
    let mut ir = owned_profile();
    roll_back_before_a_second_extrude(&mut ir);
    let (report, decoded, _) = write_bytes_as(&ir, MissingStateForm::HistoryTrue);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude", "extrude"],
        "{:#?}",
        report.losses
    );
    let profiles = profiles(&decoded);
    assert!(
        matches!(profiles.as_slice(), [(own, true), (later, true)] if own == later),
        "{profiles:?}"
    );
}

#[test]
fn a_sketch_a_later_extrude_keeps_follows_the_timeline_marker_with_it() {
    let mut ir = sketch_and_extrude(blind(), true);
    roll_back_before_a_second_extrude(&mut ir);
    keep(&mut ir, "later", &feature_id("second"));
    let (report, decoded, _) = write_bytes_as(&ir, MissingStateForm::HistoryTrue);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude", "sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    let (rollback, members) = decoded_rollback(&decoded);
    assert_eq!(rollback, Some(Rollback::Before(members[2].clone())));
    assert!(
        !omitted(&report).contains("rollback (before"),
        "{}",
        omitted(&report)
    );
}

#[test]
fn a_kept_sketch_is_written_where_its_feature_stays_in_the_base_feature() {
    let mut ir = owned_profile();
    let owner = ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id == extrude_id())
        .expect("the extrude");
    owner.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
    owner.name = Some("Protrusion".into());
    let (report, decoded) = write(&ir);
    assert_eq!(kinds(&decoded), ["sketch", "base"], "{:#?}", report.losses);
    assert!(loss(&report, EVALUATION_MISSING)
        .join("\n")
        .contains(EXTRUDE));
    assert!(
        report
            .losses
            .iter()
            .all(|loss| !loss.message.contains("its name Protrusion")),
        "{:#?}",
        report.losses
    );
}

#[test]
fn an_unwritten_kept_sketch_is_named_beside_a_written_one() {
    for (tilted, reason) in [(true, "tilted"), (false, "cannot write its records")] {
        let mut ir = sketch_and_extrude(blind(), true);
        let sketch = sketch_id("later");
        keep(&mut ir, "later", &extrude_id());
        if tilted {
            let record = ir
                .design
                .sketches
                .iter_mut()
                .find(|record| record.id == sketch)
                .expect("the kept sketch");
            let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) = &mut record.plane
            else {
                panic!("a placed sketch");
            };
            plane.inputs.clear();
            plane.resolved = Some(frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.6, 0.8]));
        }
        let failing = (!tilted).then(|| fail_records([sketch.as_str()]));
        let (report, decoded) = write(&ir);
        drop(failing);
        assert_eq!(
            kinds(&decoded),
            ["sketch", "extrude"],
            "{:#?}",
            report.losses
        );
        let omitted = omitted(&report);
        assert!(
            omitted.contains(sketch.as_str()) && omitted.contains(reason),
            "{omitted}"
        );
    }
}

#[test]
fn a_sketch_of_another_definition_of_its_owner_is_named_and_not_written() {
    let mut ir = owned_profile();
    let alternative = feature_id("alternative");
    line("alternative").add_to(&mut ir);
    timeline(&mut ir).push(Member::Feature(alternative));
    keep(&mut ir, "alternative", &extrude_id());
    let definition = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == extrude_id())
        .expect("the extrude")
        .definition
        .clone();
    let mut configuration = configuration("Other");
    configuration.overrides.features.insert(
        extrude_id(),
        FeatureStateOverride {
            definition: Some(definition),
            suppressed: None,
        },
    );
    ir.design.configurations.push(configuration);
    let (report, decoded) = write(&ir);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    assert!(
        omitted(&report).contains(sketch_id("alternative").as_str()),
        "{}",
        omitted(&report)
    );
}

#[test]
fn a_group_beside_the_timeline_keeps_the_timeline_and_its_rollback() {
    let mut ir = sketch_and_extrude(blind(), true);
    roll_back_before_a_second_extrude(&mut ir);
    let group = group(&mut ir, "later");
    let (report, decoded, _) = write_bytes_as(&ir, MissingStateForm::HistoryTrue);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "sketch", "extrude", "extrude"],
        "{:#?}",
        report.losses
    );
    let (rollback, members) = decoded_rollback(&decoded);
    assert_eq!(rollback, Some(Rollback::Before(members[3].clone())));
    let omitted = omitted(&report);
    let timeline = ir.design.containers[0].id();
    assert!(
        omitted.contains(group.as_str()) && !omitted.contains(timeline.as_str()),
        "{omitted}"
    );
}

#[test]
fn a_profile_sketch_of_a_group_is_written_before_the_timeline() {
    let mut ir = sketch_and_extrude(blind(), false);
    group(&mut ir, "profile");
    let (report, decoded) = write(&ir);
    assert_eq!(
        kinds(&decoded),
        ["sketch", "extrude"],
        "{:#?}",
        report.losses
    );
    let profiles = profiles(&decoded);
    assert!(matches!(profiles.as_slice(), [(_, true)]), "{profiles:?}");
}
