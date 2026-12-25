// SPDX-License-Identifier: Apache-2.0

use std::cell::RefCell;
use std::io::Cursor;
use std::rc::Rc;

use super::*;
use crate::test_support::assembly_fixture::{
    f3d_without_brep, f3z_archive, f3z_with_shared_failing_member,
};
use crate::F3dCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

#[derive(Default)]
struct Events(RefCell<Vec<String>>);

impl F3zMemberObserver for Events {
    fn member_started(&self, path: &str) {
        self.0.borrow_mut().push(format!("start {path}"));
    }

    fn member_finished(&self, path: &str, outcome: Result<(), &CodecError>) {
        let outcome = if outcome.is_ok() { "ok" } else { "err" };
        self.0.borrow_mut().push(format!("finish {path} {outcome}"));
    }
}

#[test]
fn observer_pairs_each_member_decode_with_its_outcome() {
    let archive = f3z_with_shared_failing_member();
    let events = Rc::new(Events::default());
    let decoded = observe_f3z_members(events.clone(), || {
        F3dCodec.decode(&mut Cursor::new(&archive), &DecodeOptions::default())
    });
    assert!(decoded.is_ok());
    let events = events.0.borrow();
    for path in ["root.f3d", "first.f3d", "second.f3d"] {
        assert_eq!(
            events
                .iter()
                .filter(|event| **event == format!("start {path}"))
                .count(),
            1,
            "{path}: {events:?}"
        );
        assert!(events.contains(&format!("finish {path} ok")), "{events:?}");
    }
    let starts = events
        .iter()
        .filter(|event| *event == "start component.f3d")
        .count();
    let failures = events
        .iter()
        .filter(|event| *event == "finish component.f3d err")
        .count();
    assert!(starts >= 1, "{events:?}");
    assert_eq!(starts, failures, "{events:?}");
}

#[test]
fn observer_is_scoped_to_its_call() {
    let archive = f3z_with_shared_failing_member();
    let events = Rc::new(Events::default());
    observe_f3z_members(events.clone(), || ());
    F3dCodec
        .decode(&mut Cursor::new(&archive), &DecodeOptions::default())
        .unwrap();
    assert!(events.0.borrow().is_empty());
}

#[derive(Default)]
struct PhaseEvents(RefCell<Vec<String>>);

impl F3zMemberObserver for PhaseEvents {
    fn phase_started(&self, phase: F3zPhase) {
        self.0.borrow_mut().push(format!("start {phase:?}"));
    }
    fn phase_finished(&self, phase: F3zPhase, outcome: Result<(), &CodecError>) {
        self.0
            .borrow_mut()
            .push(format!("finish {phase:?} {}", outcome.is_ok()));
    }
    fn member_started(&self, _path: &str) {}
    fn member_finished(&self, _path: &str, _outcome: Result<(), &CodecError>) {}
}

#[test]
fn observer_pairs_preparation_phases_including_refusal() {
    let events = Rc::new(PhaseEvents::default());
    observe_f3z_members(events.clone(), || {
        phase(F3zPhase::Scan, || Ok(())).unwrap();
        phase::<()>(F3zPhase::Classify, || {
            Err(CodecError::malformed("invalid member"))
        })
        .unwrap_err();
        phase(F3zPhase::SessionOpen, || Ok(())).unwrap();
    });
    phase(F3zPhase::Scan, || Ok(())).unwrap();
    assert_eq!(
        *events.0.borrow(),
        [
            "start Scan",
            "finish Scan true",
            "start Classify",
            "finish Classify false",
            "start SessionOpen",
            "finish SessionOpen true",
        ]
    );
}

#[derive(Default)]
struct ClassifyEvents(RefCell<Vec<String>>);

impl F3zMemberObserver for ClassifyEvents {
    fn member_classified(
        &self,
        path: &str,
        elapsed: Duration,
        nested_scan: Duration,
        layers: Duration,
        metadata: Duration,
    ) {
        assert!(elapsed >= nested_scan + layers + metadata);
        self.0.borrow_mut().push(path.to_owned());
    }
    fn member_started(&self, _path: &str) {}
    fn member_finished(&self, _path: &str, _outcome: Result<(), &CodecError>) {}
}

#[test]
fn observer_classifies_each_member_once_including_unreadable_members() {
    let model = f3d_without_brep("design", "root.f3d", &[]);
    let bytes = f3z_archive(
        "root.f3d",
        &[("root.f3d", &model), ("unreadable.f3d", b"invalid ZIP")],
    );
    let events = Rc::new(ClassifyEvents::default());
    crate::test_support::with_decode_context(|ctx| {
        observe_f3z_members(events.clone(), || {
            F3dCodec
                .open_archive(ctx, View::over_retained(&bytes))
                .unwrap();
        });
    });
    assert_eq!(*events.0.borrow(), ["root.f3d", "unreadable.f3d"]);
}
