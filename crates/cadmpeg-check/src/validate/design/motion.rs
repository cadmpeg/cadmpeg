// SPDX-License-Identifier: Apache-2.0
//! Motion studies, motion traces, and contact sets.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use super::error;
use super::ops::picks;
use super::selections::check_path;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::motion::{
    ContactMembers, JointTrack, MotionStudy, MotionTrace, TracedMotion,
};
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};
use cadmpeg_ir::report::check::Finding;

pub(super) fn check(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let design = &index.ir.design;
    for study in &design.motion_studies {
        check_study(index, study, findings);
    }
    for trace in &design.motion_traces {
        check_trace(index, trace, findings);
    }
    for set in &design.contact_sets {
        let ContactMembers::Selected(members) = &set.members else {
            continue;
        };
        if let Some(class) = picks::refused(members, picks::is_part) {
            error(
                findings,
                set.id.as_str(),
                cadmpeg_ir::rule!(
                    "design.contact-set-picks-no-part",
                    "a contact set picks {class}, not a component or a body"
                ),
            );
        }
        if picks::count(members).is_some_and(|count| count < 2) {
            error(
                findings,
                set.id.as_str(),
                cadmpeg_ir::rule!(
                    "design.contact-set-fewer-two-parts",
                    "a contact set picks fewer than two parts"
                ),
            );
        }
    }
}

fn check_study(index: &DesignRecords<'_>, study: &MotionStudy, findings: &mut Vec<Finding>) {
    let id = study.id.as_str();
    let mut tracks = BTreeSet::new();
    for track in &study.joints {
        check_joint(index, id, study.scope.as_str(), &track.joint, findings);
        if !tracks.insert((track.joint.as_str(), format!("{:?}", track.axis))) {
            error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.motion-study-repeats-joint-axis",
                    "a motion study keys one freedom of {} twice",
                    track.joint.as_str()
                ),
            );
        }
        check_track(id, track, study.steps, findings);
    }
    let configurations = study.configurations.iter().map(|key| f64::from(key.step));
    check_steps(id, configurations, study.steps, false, findings);
    let mut parameters: std::collections::BTreeMap<&str, Vec<f64>> =
        std::collections::BTreeMap::new();
    for key in &study.parameters {
        let steps = parameters.entry(key.parameter.as_str()).or_default();
        steps.push(f64::from(key.step));
    }
    for steps in parameters.into_values() {
        check_steps(id, steps.into_iter(), study.steps, false, findings);
    }
}

fn check_track(id: &str, track: &JointTrack, last: u32, findings: &mut Vec<Finding>) {
    check_steps(
        id,
        track.keys.iter().map(|key| key.step.get()),
        last,
        true,
        findings,
    );
    if !track.segments.is_empty()
        && track.segments.len().checked_add(1_usize) != Some(track.keys.len())
    {
        error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.motion-study-segments-not-one-per-key-pair",
                "a motion study states {} segments between {} keys",
                track.segments.len(),
                track.keys.len()
            ),
        );
    }
}

/// Steps rise strictly, or, where `steps_may_meet`, a jump may hold two keys
/// at one step.
fn check_steps(
    id: &str,
    steps: impl Iterator<Item = f64>,
    last: u32,
    steps_may_meet: bool,
    findings: &mut Vec<Finding>,
) {
    let mut previous: Option<f64> = None;
    for step in steps {
        if !(0.0..=f64::from(last)).contains(&step) {
            error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.motion-study-key-outside-timeline",
                    "a motion study has a key at step {step}, outside 0 to {last}"
                ),
            );
        }
        if previous.is_some_and(|before| step < before || (step == before && !steps_may_meet)) {
            error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.motion-study-keys-not-by-step",
                    "a motion study's keys are not by increasing step at step {step}"
                ),
            );
        }
        previous = Some(step);
    }
}

fn check_trace(index: &DesignRecords<'_>, trace: &MotionTrace, findings: &mut Vec<Finding>) {
    let id = trace.id.as_str();
    let scope = trace.scope.as_str();
    let moved = index.moved_occurrences();
    check_path(index, Some(scope), &trace.path, moved, id, findings);
    if let TracedMotion::Joint { joint, .. } = &trace.motion {
        check_joint(index, id, scope, joint, findings);
    }
    let studies = &index.ir.design.motion_studies;
    if let TracedMotion::Study { study } = &trace.motion {
        let other = studies.iter().find(|record| &record.id == study);
        if other.is_some_and(|study| study.scope != trace.scope) {
            error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.motion-trace-study-other-scope",
                    "a motion trace follows a study of another scope"
                ),
            );
        }
    }
}

fn check_joint(
    index: &DesignRecords<'_>,
    id: &str,
    scope: &str,
    joint: &FeatureId,
    findings: &mut Vec<Finding>,
) {
    let Some(feature) = index.features.get(joint.as_str()) else {
        return;
    };
    let is_joint = matches!(
        feature.definition.operation,
        FeatureOperation::Joint(_)
            | FeatureOperation::Unresolved {
                family: OperationFamily::Joint,
                ..
            }
            | FeatureOperation::Native { .. }
    );
    let owner = index.scope_of(MemberKey::Feature(joint.as_str()));
    if !is_joint || owner.is_some_and(|owner| owner != scope) {
        error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.motion-names-no-joint-of-scope",
                "a motion names {}, which is no Joint feature of its scope",
                joint.as_str()
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use crate::validate::design::fixture::{assert_finding, assert_no_finding, with_scope_records};
    use cadmpeg_ir::design::motion::ContactMembers;
    use cadmpeg_ir::design::selection::Picks;
    use cadmpeg_ir::scalar::FiniteReal;
    use cadmpeg_ir::test_support::design::id;

    /// Part 10: two keys of a joint may share a step, which is a jump.
    #[test]
    fn a_study_keys_a_joint_by_step_inside_its_timeline() {
        let ir = with_scope_records();
        assert_no_finding(&ir, "design.motion-study-keys-not-by-step");
        assert_no_finding(&ir, "design.motion-study-key-outside-timeline");
        assert_no_finding(&ir, "design.motion-study-segments-not-one-per-key-pair");

        let mut falling = ir.clone();
        falling.design.motion_studies[0].joints[0].keys.swap(0, 1);
        assert_finding(&falling, "design.motion-study-keys-not-by-step");

        let mut late = ir.clone();
        late.design.motion_studies[0].joints[0].keys[2].step = FiniteReal::new(20.5).unwrap();
        assert_finding(&late, "design.motion-study-key-outside-timeline");

        let mut twice = ir.clone();
        let study = &mut twice.design.motion_studies[0];
        study.parameters.push(study.parameters[0].clone());
        assert_finding(&twice, "design.motion-study-keys-not-by-step");

        let mut short = ir;
        short.design.motion_studies[0].joints[0].segments.pop();
        assert_finding(&short, "design.motion-study-segments-not-one-per-key-pair");
    }

    #[test]
    fn a_motion_names_each_freedom_of_a_joint_of_its_scope_once() {
        let mut ir = with_scope_records();
        assert_no_finding(&ir, "design.motion-names-no-joint-of-scope");
        assert_no_finding(&ir, "design.motion-study-repeats-joint-axis");
        let study = &mut ir.design.motion_studies[0];
        study.joints.push(study.joints[0].clone());
        assert_finding(&ir, "design.motion-study-repeats-joint-axis");
        ir.design.motion_studies[0].joints[1].joint = id("feature", "extrude");
        assert_finding(&ir, "design.motion-names-no-joint-of-scope");
    }

    #[test]
    fn a_trace_follows_a_study_of_its_scope() {
        use cadmpeg_ir::design::motion::TracedMotion;

        let mut ir = with_scope_records();
        ir.design.motion_traces[0].motion = TracedMotion::Study {
            study: ir.design.motion_studies[0].id.clone(),
        };
        assert_no_finding(&ir, "design.motion-trace-study-other-scope");
        ir.design.motion_studies[0].scope = id("definition", "other");
        assert_finding(&ir, "design.motion-trace-study-other-scope");
    }

    #[test]
    fn a_contact_set_picks_two_parts() {
        let ir = with_scope_records();
        assert_no_finding(&ir, "design.contact-set-fewer-two-parts");
        assert_no_finding(&ir, "design.contact-set-picks-no-part");
        let changed = |change: fn(&mut Vec<cadmpeg_ir::design::selection::Picked>)| {
            let mut ir = ir.clone();
            let ContactMembers::Selected(set) = &mut ir.design.contact_sets[0].members else {
                panic!("the fixture picks its parts")
            };
            let Picks::Named(picks) = &set.picks else {
                panic!("the fixture names its parts")
            };
            let mut picked = picks.as_slice().to_vec();
            change(&mut picked);
            set.picks = Picks::Named(picked.try_into().unwrap());
            ir
        };
        assert_finding(
            &changed(|picks| picks.truncate(1)),
            "design.contact-set-fewer-two-parts",
        );
        assert_finding(
            &changed(|picks| {
                picks[1].target =
                    cadmpeg_ir::design::selection::PickTarget::Sketch(id("sketch", "path"));
            }),
            "design.contact-set-picks-no-part",
        );
        assert_finding(
            &changed(|picks| {
                picks[1].target =
                    cadmpeg_ir::design::selection::PickTarget::Feature(id("feature", "extrude"));
            }),
            "design.contact-set-picks-no-part",
        );
    }
}
