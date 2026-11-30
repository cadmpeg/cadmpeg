// SPDX-License-Identifier: Apache-2.0
//! The design operation of each kind of record (`catia.md` §7.3.2).

use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::sketches::SketchId;

use super::*;
use crate::design_v11::classes;
use crate::operation::{PrincipalPlane, Record};
use crate::sketch::record::SketchRecord;

fn body() -> ContainerId {
    ContainerId::mint("catia:outer:container#body").unwrap()
}

fn feature_id(name: &str) -> FeatureId {
    FeatureId::mint(format!("catia:outer:feature#{name}")).unwrap()
}

fn stated_in(operation: &Operation, container: Option<&ContainerId>, first: bool) -> Stated {
    let place = container.map_or(Place::Unordered, |container| Place::Body {
        container,
        before: &[],
        first,
    });
    design(operation, place, NativeOptions::new()).unwrap()
}

fn stated(operation: &Operation) -> Stated {
    stated_in(operation, Some(&body()), false)
}

fn tool() -> ToolBody {
    ToolBody {
        object_record: "catia:outer:object#tool".to_owned(),
        container: ContainerId::mint("catia:outer:container#tool").unwrap(),
    }
}

fn record(name: &str, operation: Operation) -> Record {
    Record {
        id: feature_id(name),
        native_ref: format!("catia:outer:design-object#{name}"),
        ordinal: 7,
        class: "GSMPlaneOffset".to_owned(),
        operation,
        owner: None,
        parents: Vec::new(),
    }
}

#[test]
fn a_sketch_is_typed_and_its_unread_entities_mark_the_feature() {
    let sketch = SketchId::mint("catia:outer:sketch#0000000000-0000000001").unwrap();
    let stated = stated(&Operation::Sketch(Box::new(SketchRecord {
        id: sketch.clone(),
        feature: feature_id("sketch"),
        native_ref: "catia:outer:design-object#sketch".to_owned(),
        frame: None,
    })));
    assert_eq!(stated.operation, FeatureOperation::Sketch(sketch));
    assert_eq!(stated.unstated, Some(Unstated::Members));
}

#[test]
fn an_origin_plane_is_fully_stated() {
    let stated = stated(&Operation::Origin {
        plane: PrincipalPlane::Yz,
    });
    assert!(matches!(stated.operation, FeatureOperation::Datum(_)));
    assert!(stated.unstated.is_none());
}

/// A class that establishes the kind is typed, its selections are unread
/// and anchored at the state that enters the feature, and the feature is
/// marked.
#[test]
fn a_class_that_establishes_the_kind_is_typed_and_marked() {
    for (class, family) in [
        ("GSMPointCoord", "datum"),
        ("GSMPlaneOffset", "datum"),
        ("AxisSystem", "datum"),
        ("GSMLinePtPt", "curve"),
        ("GSMHelix", "curve"),
        ("GSMSpiral", "curve"),
        ("GSMIntersect", "curve"),
        ("GSMProject", "curve"),
        ("GSMCombine", "curve"),
        ("Pad", "extrude"),
        ("Pocket", "extrude"),
        ("GSMExtrude", "extrude"),
        ("Shaft", "revolve"),
        ("Groove", "revolve"),
        ("Rib", "sweep"),
        ("Slot", "sweep"),
        ("Stiffener", "rib"),
        ("EdgeFillet", "fillet"),
        ("TritangentFillet", "fillet"),
        ("Chamfer", "chamfer"),
        ("Shell", "shell"),
        ("Draft", "draft"),
        ("ThickSurface", "thicken"),
        ("GSMOffset", "offset"),
        ("Thickness", "offset"),
        ("Hole", "hole"),
        ("CATSm_Hole3D", "hole"),
        ("Thread", "thread"),
        ("Split", "split"),
        ("GSMSplit", "split"),
        ("GSMTrim", "split"),
        ("RemoveFace", "delete_faces"),
        ("GSMFill", "patch"),
        ("GSMAssemble", "knit"),
        ("CloseSurface", "knit"),
        ("SewSurface", "graft"),
        ("GSMExtract", "extract"),
        ("GSMBoundary", "extract"),
        ("GSMExtrapol", "extend"),
        ("CATSmd_Wall", "sheet_metal"),
    ] {
        let operation = classes::operation(class);
        for (container, anchor) in [(Some(body()), "input"), (None, "current")] {
            let stated = stated_in(&operation, container.as_ref(), false);
            let json = cadmpeg_core::serde_erase::json::to_value(&stated.operation).unwrap();
            assert_eq!(json["kind"], family, "{class}");
            assert_eq!(stated.unstated, Some(Unstated::Members), "{class}");
            let text = json.to_string();
            let other = if anchor == "input" {
                "current"
            } else {
                "input"
            };
            assert!(
                text.contains(&format!("\"at\":{{\"kind\":\"{anchor}\"}}"))
                    && !text.contains(&format!("\"at\":{{\"kind\":\"{other}\"}}")),
                "{class}: {text}"
            );
        }
    }
}

#[test]
fn a_class_whose_form_is_stored_and_not_read_stays_unresolved_and_is_marked() {
    for (class, family) in [
        ("PRTSketch", OperationFamily::Sketch),
        ("GSMLoft", OperationFamily::Loft),
        ("RectPattern", OperationFamily::Pattern),
        ("Mirror", OperationFamily::Pattern),
        ("UdfFeature", OperationFamily::TemplateInstance),
        ("GSMRotate", OperationFamily::TransformBodies),
        ("CATSmd_Stamp", OperationFamily::SheetMetal),
    ] {
        let stated = stated(&classes::operation(class));
        assert_eq!(stated.operation, FeatureOperation::unresolved(family));
        assert_eq!(stated.unstated, Some(Unstated::Members));
    }
}

/// A solid feature of a body combines with that body, the first that adds
/// material makes it, and a feature outside a body has unread targets.
#[test]
fn a_solid_feature_combines_with_the_body_that_lists_it() {
    let output = |class: &str, container: Option<&ContainerId>, first: bool| {
        let FeatureOperation::Extrude(extrude) =
            stated_in(&classes::operation(class), container, first).operation
        else {
            panic!("an extrude");
        };
        extrude.output.boolean.unwrap()
    };
    let apply = |op, targets| Boolean::Apply { op, targets };
    let body = body();
    assert_eq!(output("Pad", Some(&body), true), Boolean::NewBody);
    assert_eq!(
        output("Pad", Some(&body), false),
        apply(BooleanOp::Join, None)
    );
    assert_eq!(
        output("Pocket", Some(&body), true),
        apply(BooleanOp::Cut, None)
    );
    assert_eq!(
        output("Pad", None, false),
        apply(BooleanOp::Join, Some(Targets::unread(Anchor::Current)))
    );
}

#[test]
fn a_boolean_picks_its_own_body_and_the_result_of_the_body_it_absorbs() {
    for (kind, op) in [
        (BooleanKind::Add, BooleanOp::Join),
        (BooleanKind::Remove, BooleanOp::Cut),
        (BooleanKind::Intersect, BooleanOp::Intersect),
        (BooleanKind::Assemble, BooleanOp::Assemble),
    ] {
        let stated = stated(&Operation::Boolean {
            kind,
            tool: Some(tool()),
        });
        let FeatureOperation::Combine(combine) = stated.operation else {
            panic!("a combine");
        };
        assert_eq!(combine.op, Some(op));
        assert_eq!(
            combine.target,
            Some(
                selections::named(
                    Anchor::Input,
                    vec![selections::picked(PickTarget::ContainerResult(body()))]
                )
                .unwrap()
            )
        );
        assert_eq!(
            combine.tools.at,
            Anchor::Pinned(Position::After(Member::Container(tool().container)))
        );
        let Picks::Named(picks) = &combine.tools.picks else {
            panic!("a named tool");
        };
        assert_eq!(
            picks.as_slice()[0].target,
            PickTarget::ContainerResult(tool().container)
        );
        assert!(stated.unstated.is_none());
    }
}

#[test]
fn a_boolean_whose_tool_is_unread_keeps_its_kind_and_is_marked() {
    let stated = stated(&Operation::Boolean {
        kind: BooleanKind::Remove,
        tool: None,
    });
    let FeatureOperation::Combine(combine) = stated.operation else {
        panic!("a combine");
    };
    assert_eq!(combine.op, Some(BooleanOp::Cut));
    assert_eq!(combine.tools, selections::unread(Anchor::Input));
    assert_eq!(stated.unstated, Some(Unstated::Members));
}

#[test]
fn a_class_with_no_family_is_native_and_an_unread_member_is_a_marked_placeholder() {
    for (operation, kind, unstated) in [
        (classes::operation("RelationSet"), "catia:RelationSet", None),
        (Operation::Unread, "catia:feature", Some(Unstated::Members)),
    ] {
        let stated = stated(&operation);
        let FeatureOperation::Native {
            kind: stated_kind, ..
        } = stated.operation
        else {
            panic!("a native operation");
        };
        assert_eq!(stated_kind.as_str(), kind);
        assert_eq!(stated.unstated, unstated);
    }
}

/// A feature's owner and parents are options. A pick names a feature that
/// the container orders before it, and a design object elsewhere.
#[test]
fn dependencies_name_the_features_that_precede_and_the_objects_that_do_not() {
    let earlier = record("earlier", Operation::Plane);
    let outside = record("outside", Operation::Plane);
    let child = Record {
        owner: Some(outside.id.clone()),
        parents: vec![earlier.id.clone(), outside.id.clone()],
        ..record("child", Operation::Plane)
    };
    let before = [Member::Feature(earlier.id.clone())];
    let body = body();
    let options = |place| {
        let options = selections::dependencies(&child, place, |id| {
            [&earlier, &outside]
                .into_iter()
                .find(|record| record.id == *id)
        })
        .unwrap();
        ["catia:owner", "catia:parents"].map(|key| {
            let Some((_, NativeOption::OrderedSelection(selection))) =
                options.iter().find(|(name, _)| name.as_str() == key)
            else {
                panic!("{key} is an ordered selection");
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("{key} names its picks");
            };
            (
                selection.at.clone(),
                picks
                    .as_slice()
                    .iter()
                    .map(|pick| pick.target.clone())
                    .collect::<Vec<_>>(),
            )
        })
    };
    let feature = |record: &Record| PickTarget::Feature(record.id.clone());
    let object = || PickTarget::Native { within: None };
    assert_eq!(
        options(Place::Body {
            container: &body,
            before: &before,
            first: false,
        }),
        [
            (Anchor::Input, vec![object()]),
            (Anchor::Input, vec![feature(&earlier), object()]),
        ]
    );
    assert_eq!(
        options(Place::Unordered),
        [
            (Anchor::Current, vec![feature(&outside)]),
            (Anchor::Current, vec![feature(&earlier), feature(&outside)]),
        ]
    );
}
