// SPDX-License-Identifier: Apache-2.0
//! The documents and the products they state.
//!
//! A quarter turn about `z` that then moves by (`x`, `y`, `z`) takes the point
//! (`a`, 0, 0) to (`x`, `y` + `a`, `z`). So an instance at x = `a` in a
//! sub-assembly placed by it has the same turn, moved by (`x`, `y` + `a`, `z`).

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::configuration::{
    Arrangement, ArrangementKind, ArrangementRef, NestedArrangement, OccurrenceOverride,
};
use cadmpeg_ir::design::evaluation::{
    Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::{ArrangementId, EvaluationId};
use cadmpeg_ir::design::nested_override::{NestedOverride, RepresentationRef};
use cadmpeg_ir::design::refs::{ConfigurationRef, Evaluated};
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::products::{
    ListedContent, ProductDefinition, Representation, RepresentationContent,
};
use cadmpeg_ir::queries::presence::Absence;
use cadmpeg_ir::CadIr;

use super::build::{
    activate, add_assembly, add_box, add_built_timeline, add_configuration, add_part, arms,
    definition_mut, finished, moved, nested, occurrence_mut, overriding, place, suppressed,
    two_parts,
};
use super::{
    body, configuration, definition, occurrence, occurrence_path, Instance, State, StatedProduct,
};
use crate::assembly::push_placing_timeline;
use crate::ids::mint;
use crate::model::{quarter_turn_z, translate};

const SHORT: &[&str] = &["short"];
const TALL: &[&str] = &["tall"];
const LONG: &[&str] = &["long"];

/// Every document.
#[must_use]
pub fn documents() -> Vec<StatedProduct> {
    vec![
        suppressed_by_the_active_configuration(),
        moved_by_the_active_configuration(),
        swapped_by_the_active_configuration(),
        a_value_of_a_parent_configuration(),
        hidden_by_an_arrangement(),
        an_arrangement_of_an_instance(),
        a_nested_override(),
        nested_overrides_at_two_levels(),
        a_swapped_sub_assembly(),
        a_nested_override_of_a_configuration(),
        two_instances_in_two_configurations(),
        equal_instances(),
        a_current_pose(),
        placed_after_the_rollback(),
        an_inactive_definition(),
        an_unstated_placement(),
        a_stored_evaluation(),
        swapped_from_a_representation_and_a_configuration(),
        two_parts_of_one_definition(),
    ]
}

fn stated(name: &'static str, ir: CadIr, current: Vec<Instance>) -> StatedProduct {
    StatedProduct {
        name,
        ir: finished(ir),
        current,
        named: Vec::new(),
        pending: None,
    }
}

impl StatedProduct {
    fn with(mut self, state: State, instances: Vec<Instance>) -> Self {
        self.named.push((state, instances));
        self
    }
}

fn in_configuration(key: &str) -> State {
    State::Configuration(configuration(key))
}

/// `ir`, whose active configuration `open` states `open`, and whose
/// configuration `closed` states nothing.
fn opened(mut ir: CadIr, open: Vec<(&str, OccurrenceOverride)>) -> CadIr {
    add_configuration(&mut ir, "root", "open", None, open);
    add_configuration(&mut ir, "root", "closed", None, Vec::new());
    activate(&mut ir, "root", "open");
    ir
}

/// Two parts. The active configuration puts `long` in place of `tall`.
fn swapped() -> CadIr {
    let mut ir = two_parts();
    add_part(&mut ir, "long", 30.0);
    let long = OccurrenceOverride {
        prototype: Some(definition("long")),
        ..OccurrenceOverride::default()
    };
    opened(ir, vec![("tall-1", long)])
}

fn short_1() -> Instance {
    Instance::new(&["short-1"], "short", translate(0.0, 0.0, 0.0), SHORT)
}

fn tall_1() -> Instance {
    Instance::new(&["tall-1"], "tall", translate(40.0, 0.0, 0.0), TALL)
}

fn suppressed_by_the_active_configuration() -> StatedProduct {
    let ir = opened(two_parts(), vec![("tall-1", suppressed(true))]);
    stated(
        "suppressed by the active configuration",
        ir,
        vec![short_1(), tall_1().absent(Absence::Suppressed)],
    )
    .with(in_configuration("closed"), vec![short_1(), tall_1()])
}

pub(super) fn moved_by_the_active_configuration() -> StatedProduct {
    let ir = opened(
        two_parts(),
        vec![("tall-1", moved(translate(540.0, 0.0, 0.0)))],
    );
    stated(
        "moved by the active configuration",
        ir,
        vec![
            short_1(),
            Instance::new(&["tall-1"], "tall", translate(540.0, 0.0, 0.0), TALL),
        ],
    )
    .with(in_configuration("closed"), vec![short_1(), tall_1()])
}

fn swapped_by_the_active_configuration() -> StatedProduct {
    let ir = swapped();
    stated(
        "swapped by the active configuration",
        ir,
        vec![
            short_1(),
            Instance::new(&["tall-1"], "long", translate(40.0, 0.0, 0.0), LONG),
        ],
    )
    .with(in_configuration("closed"), vec![short_1(), tall_1()])
}

/// The parent moves `tall-1` and suppresses `short-1`. The active
/// configuration states of the two values only that `short-1` is not
/// suppressed.
fn a_value_of_a_parent_configuration() -> StatedProduct {
    let mut ir = two_parts();
    let far = translate(540.0, 0.0, 0.0);
    add_configuration(
        &mut ir,
        "root",
        "wide",
        None,
        vec![("short-1", suppressed(true)), ("tall-1", moved(far))],
    );
    add_configuration(
        &mut ir,
        "root",
        "open",
        Some("wide"),
        vec![("short-1", suppressed(false))],
    );
    activate(&mut ir, "root", "open");
    let tall = || Instance::new(&["tall-1"], "tall", far, TALL);
    stated(
        "a value of a parent configuration",
        ir,
        vec![short_1(), tall()],
    )
    .with(
        in_configuration("wide"),
        vec![short_1().absent(Absence::Suppressed), tall()],
    )
}

fn hidden_by_an_arrangement() -> StatedProduct {
    let mut ir = two_parts();
    let quiet: ArrangementId = mint("test:product:arrangement#quiet");
    ir.design.arrangements.push(Arrangement {
        name: NonBlankString::new("quiet".to_owned()),
        kind: Some(ArrangementKind::Display),
        ..Arrangement::new(
            quiet.clone(),
            definition("root"),
            overriding(vec![(
                "tall-1",
                OccurrenceOverride {
                    visible: Some(false),
                    ..OccurrenceOverride::default()
                },
            )]),
        )
    });
    ir.scope_entry(&definition("root")).active_arrangements = BTreeSet::from([quiet]);
    stated(
        "hidden by an arrangement",
        ir,
        vec![short_1(), tall_1().hidden()],
    )
}

/// `rig` holds `arm-1` and `rig.short`, and its arrangement `spread` moves
/// `rig.short` to x = 30 mm and the `arm.tall` inside `arm-1` to x = 70 mm.
/// `arm` has no scope, so `spread` states both. `rig-1` uses `spread`, the
/// arrangement in force of the root chooses it for `rig-2`, and `rig-3` uses
/// none.
fn an_arrangement_of_an_instance() -> StatedProduct {
    let mut ir = arms(&[]);
    add_assembly(&mut ir, "rig");
    let turned = quarter_turn_z(100.0, 0.0, 0.0);
    place(&mut ir, "rig", "arm-1", "arm", turned);
    place(
        &mut ir,
        "rig",
        "rig.short",
        "short",
        translate(0.0, 0.0, 0.0),
    );
    for (key, z) in [("rig-1", 100.0), ("rig-2", 500.0), ("rig-3", 900.0)] {
        place(&mut ir, "root", key, "rig", translate(0.0, 0.0, z));
    }
    let spread: ArrangementId = mint("test:product:arrangement#spread");
    let chosen: ArrangementId = mint("test:product:arrangement#chosen");
    let positional = |id: &ArrangementId, scope, overrides| Arrangement {
        kind: Some(ArrangementKind::Positional),
        ..Arrangement::new(id.clone(), definition(scope), overriding(overrides))
    };
    ir.design.arrangements.push(positional(
        &spread,
        "rig",
        vec![
            ("rig.short", moved(translate(30.0, 0.0, 0.0))),
            ("arm.tall", moved(translate(70.0, 0.0, 0.0))),
        ],
    ));
    ir.design.arrangements.push(Arrangement {
        nested: vec![NestedArrangement {
            path: occurrence_path(&["rig-2"]),
            arrangement: ArrangementRef::Local(spread.clone()),
        }],
        ..positional(&chosen, "root", Vec::new())
    });
    ir.scope_entry(&definition("rig"));
    let root = ir.scope_entry(&definition("root"));
    root.active_arrangements = BTreeSet::from([chosen]);
    root.occurrences.insert(
        occurrence("rig-1"),
        OccurrenceDesign {
            arrangements: vec![ArrangementRef::Local(spread)],
            ..OccurrenceDesign::default()
        },
    );
    let rig = |paths: [&'static [&'static str]; 5], z, short, tall| {
        let arm = quarter_turn_z(100.0, 0.0, z);
        let [rig, arm_1, arm_short, arm_tall, rig_short] = paths;
        [
            Instance::new(rig, "rig", translate(0.0, 0.0, z), &[]),
            Instance::new(arm_1, "arm", arm, &[]),
            Instance::new(arm_short, "short", arm, SHORT),
            Instance::new(arm_tall, "tall", quarter_turn_z(100.0, tall, z), TALL),
            Instance::new(rig_short, "short", translate(short, 0.0, z), SHORT),
        ]
    };
    let first = rig(
        [
            &["rig-1"],
            &["rig-1", "arm-1"],
            &["rig-1", "arm-1", "arm.short"],
            &["rig-1", "arm-1", "arm.tall"],
            &["rig-1", "rig.short"],
        ],
        100.0,
        30.0,
        70.0,
    );
    let second = rig(
        [
            &["rig-2"],
            &["rig-2", "arm-1"],
            &["rig-2", "arm-1", "arm.short"],
            &["rig-2", "arm-1", "arm.tall"],
            &["rig-2", "rig.short"],
        ],
        500.0,
        30.0,
        70.0,
    );
    let third = rig(
        [
            &["rig-3"],
            &["rig-3", "arm-1"],
            &["rig-3", "arm-1", "arm.short"],
            &["rig-3", "arm-1", "arm.tall"],
            &["rig-3", "rig.short"],
        ],
        900.0,
        0.0,
        40.0,
    );
    stated(
        "an arrangement of an instance",
        ir,
        [first, second, third].concat(),
    )
}

/// `arm-1` moves its own `arm.tall` to x = 70 mm. `arm-2` places the same
/// sub-assembly and does not.
pub(super) fn a_nested_override() -> StatedProduct {
    let mut ir = arms(&[
        ("arm-1", quarter_turn_z(100.0, 0.0, 0.0)),
        ("arm-2", translate(200.0, 0.0, 0.0)),
    ]);
    occurrence_mut(&mut ir, "arm-1").overrides =
        vec![nested(&["arm.tall"], translate(70.0, 0.0, 0.0))];
    stated(
        "a nested override",
        ir,
        vec![
            Instance::new(&["arm-1"], "arm", quarter_turn_z(100.0, 0.0, 0.0), &[]),
            Instance::new(
                &["arm-1", "arm.short"],
                "short",
                quarter_turn_z(100.0, 0.0, 0.0),
                SHORT,
            ),
            Instance::new(
                &["arm-1", "arm.tall"],
                "tall",
                quarter_turn_z(100.0, 70.0, 0.0),
                TALL,
            ),
            Instance::new(&["arm-2"], "arm", translate(200.0, 0.0, 0.0), &[]),
            Instance::new(
                &["arm-2", "arm.short"],
                "short",
                translate(200.0, 0.0, 0.0),
                SHORT,
            ),
            Instance::new(
                &["arm-2", "arm.tall"],
                "tall",
                translate(240.0, 0.0, 0.0),
                TALL,
            ),
        ],
    )
}

/// `rig` holds `arm-1`, which moves its `arm.tall` to x = 55 mm and hides it.
/// The root places `rig` twice, and `rig-1` moves the same part to x = 70 mm.
/// The outer placement holds, and the inner visibility, which the outer entry
/// does not state, holds too.
fn nested_overrides_at_two_levels() -> StatedProduct {
    let mut ir = arms(&[]);
    add_assembly(&mut ir, "rig");
    place(
        &mut ir,
        "rig",
        "arm-1",
        "arm",
        quarter_turn_z(100.0, 0.0, 0.0),
    );
    place(&mut ir, "root", "rig-1", "rig", translate(0.0, 0.0, 500.0));
    place(&mut ir, "root", "rig-2", "rig", translate(0.0, 0.0, 900.0));
    occurrence_mut(&mut ir, "arm-1").overrides = vec![NestedOverride {
        visible: Some(false),
        ..nested(&["arm.tall"], translate(55.0, 0.0, 0.0))
    }];
    occurrence_mut(&mut ir, "rig-1").overrides =
        vec![nested(&["arm-1", "arm.tall"], translate(70.0, 0.0, 0.0))];
    stated(
        "nested overrides at two levels",
        ir,
        vec![
            Instance::new(&["rig-1"], "rig", translate(0.0, 0.0, 500.0), &[]),
            Instance::new(
                &["rig-1", "arm-1"],
                "arm",
                quarter_turn_z(100.0, 0.0, 500.0),
                &[],
            ),
            Instance::new(
                &["rig-1", "arm-1", "arm.short"],
                "short",
                quarter_turn_z(100.0, 0.0, 500.0),
                SHORT,
            ),
            Instance::new(
                &["rig-1", "arm-1", "arm.tall"],
                "tall",
                quarter_turn_z(100.0, 70.0, 500.0),
                TALL,
            )
            .hidden(),
            Instance::new(&["rig-2"], "rig", translate(0.0, 0.0, 900.0), &[]),
            Instance::new(
                &["rig-2", "arm-1"],
                "arm",
                quarter_turn_z(100.0, 0.0, 900.0),
                &[],
            ),
            Instance::new(
                &["rig-2", "arm-1", "arm.short"],
                "short",
                quarter_turn_z(100.0, 0.0, 900.0),
                SHORT,
            ),
            Instance::new(
                &["rig-2", "arm-1", "arm.tall"],
                "tall",
                quarter_turn_z(100.0, 55.0, 900.0),
                TALL,
            )
            .hidden(),
        ],
    )
}

/// The document of [`nested_overrides_at_two_levels`], whose active
/// configuration puts `alt` in place of `arm` at `arm-1`. `alt` holds one
/// `short`. Both nested overrides state a part of `arm`, which is gone.
fn a_swapped_sub_assembly() -> StatedProduct {
    let base = nested_overrides_at_two_levels();
    let mut ir = base.ir;
    add_assembly(&mut ir, "alt");
    place(
        &mut ir,
        "alt",
        "alt.short",
        "short",
        translate(0.0, 0.0, 0.0),
    );
    let alt = OccurrenceOverride {
        prototype: Some(definition("alt")),
        ..OccurrenceOverride::default()
    };
    stated(
        "a swapped sub-assembly",
        opened(ir, vec![("arm-1", alt)]),
        vec![
            Instance::new(&["rig-1"], "rig", translate(0.0, 0.0, 500.0), &[]),
            Instance::new(
                &["rig-1", "arm-1"],
                "alt",
                quarter_turn_z(100.0, 0.0, 500.0),
                &[],
            ),
            Instance::new(
                &["rig-1", "arm-1", "alt.short"],
                "short",
                quarter_turn_z(100.0, 0.0, 500.0),
                SHORT,
            ),
            Instance::new(&["rig-2"], "rig", translate(0.0, 0.0, 900.0), &[]),
            Instance::new(
                &["rig-2", "arm-1"],
                "alt",
                quarter_turn_z(100.0, 0.0, 900.0),
                &[],
            ),
            Instance::new(
                &["rig-2", "arm-1", "alt.short"],
                "short",
                quarter_turn_z(100.0, 0.0, 900.0),
                SHORT,
            ),
        ],
    )
    .with(in_configuration("closed"), base.current)
}

/// The base list of `arm-1` moves `arm.tall` to x = 50 mm and hides it. The
/// configuration `wide` moves it to x = 60 mm and shows it, and its child
/// `open` moves it to x = 70 mm and states no visibility.
fn a_nested_override_of_a_configuration() -> StatedProduct {
    let mut ir = arms(&[("arm-1", quarter_turn_z(100.0, 0.0, 0.0))]);
    let entry = |x: f64, visible: Option<bool>| NestedOverride {
        visible,
        ..nested(&["arm.tall"], translate(x, 0.0, 0.0))
    };
    occurrence_mut(&mut ir, "arm-1").overrides = vec![entry(50.0, Some(false))];
    for (key, parent, x, visible) in [
        ("wide", None, 60.0, Some(true)),
        ("open", Some("wide"), 70.0, None),
    ] {
        add_configuration(
            &mut ir,
            "root",
            key,
            parent,
            vec![(
                "arm-1",
                OccurrenceOverride {
                    nested: vec![entry(x, visible)],
                    ..OccurrenceOverride::default()
                },
            )],
        );
    }
    add_configuration(&mut ir, "root", "closed", None, Vec::new());
    activate(&mut ir, "root", "open");
    let instances = |tall: f64| {
        vec![
            Instance::new(&["arm-1"], "arm", quarter_turn_z(100.0, 0.0, 0.0), &[]),
            Instance::new(
                &["arm-1", "arm.short"],
                "short",
                quarter_turn_z(100.0, 0.0, 0.0),
                SHORT,
            ),
            Instance::new(
                &["arm-1", "arm.tall"],
                "tall",
                quarter_turn_z(100.0, tall, 0.0),
                TALL,
            ),
        ]
    };
    let mut closed = instances(50.0);
    closed[2].visible = false;
    stated("a nested override of a configuration", ir, instances(70.0))
        .with(in_configuration("wide"), instances(60.0))
        .with(in_configuration("closed"), closed)
}

/// `arm` has its own scope. Its active configuration `open` states nothing,
/// and `closed` moves `arm.tall` to x = 15 mm and suppresses `arm.short`.
/// `arm-2` selects `closed`.
fn two_instances_in_two_configurations() -> StatedProduct {
    let mut ir = arms(&[
        ("arm-1", translate(0.0, 100.0, 0.0)),
        ("arm-2", quarter_turn_z(100.0, 0.0, 0.0)),
    ]);
    add_configuration(&mut ir, "arm", "open", None, Vec::new());
    add_configuration(
        &mut ir,
        "arm",
        "closed",
        None,
        vec![
            ("arm.short", suppressed(true)),
            ("arm.tall", moved(translate(15.0, 0.0, 0.0))),
        ],
    );
    activate(&mut ir, "arm", "open");
    select(&mut ir, "arm-2", "closed");
    stated(
        "two instances in two configurations",
        ir,
        vec![
            Instance::new(&["arm-1"], "arm", translate(0.0, 100.0, 0.0), &[]),
            Instance::new(
                &["arm-1", "arm.short"],
                "short",
                translate(0.0, 100.0, 0.0),
                SHORT,
            ),
            Instance::new(
                &["arm-1", "arm.tall"],
                "tall",
                translate(40.0, 100.0, 0.0),
                TALL,
            ),
            Instance {
                configuration: Some("closed"),
                ..Instance::new(&["arm-2"], "arm", quarter_turn_z(100.0, 0.0, 0.0), &[])
            },
            Instance::new(
                &["arm-2", "arm.short"],
                "short",
                quarter_turn_z(100.0, 0.0, 0.0),
                SHORT,
            )
            .absent(Absence::Suppressed),
            Instance::new(
                &["arm-2", "arm.tall"],
                "tall",
                quarter_turn_z(100.0, 15.0, 0.0),
                TALL,
            ),
        ],
    )
}

fn select(ir: &mut CadIr, placed: &str, key: &str) {
    ir.scope_entry(&definition("root")).occurrences.insert(
        occurrence(placed),
        OccurrenceDesign {
            configuration: Some(ConfigurationRef::Local(configuration(key))),
            ..OccurrenceDesign::default()
        },
    );
}

/// `arm-1` states for `arm.tall` the placement it has without the override,
/// and `arm-2` selects the configuration that is active. Both show the same
/// content, so one definition holds it.
fn equal_instances() -> StatedProduct {
    let mut ir = arms(&[
        ("arm-1", translate(0.0, 0.0, 0.0)),
        ("arm-2", translate(200.0, 0.0, 0.0)),
    ]);
    occurrence_mut(&mut ir, "arm-1").overrides =
        vec![nested(&["arm.tall"], translate(40.0, 0.0, 0.0))];
    add_configuration(&mut ir, "arm", "open", None, Vec::new());
    activate(&mut ir, "arm", "open");
    select(&mut ir, "arm-2", "open");
    stated(
        "equal instances",
        ir,
        vec![
            Instance::new(&["arm-1"], "arm", translate(0.0, 0.0, 0.0), &[]),
            Instance::new(
                &["arm-1", "arm.short"],
                "short",
                translate(0.0, 0.0, 0.0),
                SHORT,
            ),
            Instance::new(
                &["arm-1", "arm.tall"],
                "tall",
                translate(40.0, 0.0, 0.0),
                TALL,
            ),
            Instance {
                configuration: Some("open"),
                ..Instance::new(&["arm-2"], "arm", translate(200.0, 0.0, 0.0), &[])
            },
            Instance::new(
                &["arm-2", "arm.short"],
                "short",
                translate(200.0, 0.0, 0.0),
                SHORT,
            ),
            Instance::new(
                &["arm-2", "arm.tall"],
                "tall",
                translate(240.0, 0.0, 0.0),
                TALL,
            ),
        ],
    )
}

/// The current state poses `tall-1`, and inside `arm-1` the part that a nested
/// override also places. The pose holds, in the active configuration alone.
fn a_current_pose() -> StatedProduct {
    let mut ir = arms(&[("arm-1", quarter_turn_z(100.0, 0.0, 0.0))]);
    place(&mut ir, "root", "tall-1", "tall", translate(0.0, 0.0, 0.0));
    occurrence_mut(&mut ir, "arm-1").overrides =
        vec![nested(&["arm.tall"], translate(60.0, 0.0, 0.0))];
    add_configuration(&mut ir, "root", "open", None, Vec::new());
    add_configuration(&mut ir, "root", "closed", None, Vec::new());
    activate(&mut ir, "root", "open");
    add_built_timeline(&mut ir, "tall-1");
    ir.scope_entry(&definition("root")).current[0].poses = [
        (&["tall-1"][..], translate(0.0, 0.0, 90.0)),
        (&["arm-1", "arm.tall"], translate(75.0, 0.0, 0.0)),
    ]
    .map(|(path, at)| (occurrence_path(path), at))
    .into();
    let instances = |nested: f64, own: f64| {
        vec![
            Instance::new(&["arm-1"], "arm", quarter_turn_z(100.0, 0.0, 0.0), &[]),
            Instance::new(
                &["arm-1", "arm.short"],
                "short",
                quarter_turn_z(100.0, 0.0, 0.0),
                SHORT,
            ),
            Instance::new(
                &["arm-1", "arm.tall"],
                "tall",
                quarter_turn_z(100.0, nested, 0.0),
                TALL,
            ),
            Instance::new(&["tall-1"], "tall", translate(0.0, 0.0, own), TALL),
        ]
    };
    stated("a current pose", ir, instances(75.0, 90.0))
        .with(in_configuration("closed"), instances(60.0, 0.0))
}

fn placed_after_the_rollback() -> StatedProduct {
    let mut ir = two_parts();
    push_placing_timeline(&mut ir, &occurrence("tall-1"), false);
    stated(
        "placed after the rollback",
        ir,
        vec![short_1(), tall_1().absent(Absence::RolledBack)],
    )
}

/// The occurrence states that it is not suppressed, which does not bring an
/// inactive definition back.
pub(super) fn an_inactive_definition() -> StatedProduct {
    let mut ir = arms(&[("arm-1", translate(100.0, 0.0, 0.0))]);
    place(
        &mut ir,
        "root",
        "short-1",
        "short",
        translate(0.0, 0.0, 0.0),
    );
    definition_mut(&mut ir, "arm").active = Some(false);
    occurrence_mut(&mut ir, "arm-1").suppressed = Some(false);
    stated(
        "an inactive definition",
        ir,
        vec![
            Instance::new(&["arm-1"], "arm", translate(100.0, 0.0, 0.0), &[])
                .absent(Absence::Inactive),
            Instance::new(
                &["arm-1", "arm.short"],
                "short",
                translate(100.0, 0.0, 0.0),
                SHORT,
            )
            .absent(Absence::Inactive),
            Instance::new(
                &["arm-1", "arm.tall"],
                "tall",
                translate(140.0, 0.0, 0.0),
                TALL,
            )
            .absent(Absence::Inactive),
            short_1(),
        ],
    )
}

fn an_unstated_placement() -> StatedProduct {
    let mut ir = arms(&[]);
    place(&mut ir, "root", "arm-1", "arm", None);
    place(
        &mut ir,
        "root",
        "short-1",
        "short",
        translate(0.0, 0.0, 0.0),
    );
    stated(
        "an unstated placement",
        ir,
        vec![
            Instance::new(&["arm-1"], "arm", None, &[]),
            Instance::new(&["arm-1", "arm.short"], "short", None, SHORT),
            Instance::new(&["arm-1", "arm.tall"], "tall", None, TALL),
            short_1(),
        ],
    )
}

/// The configuration `closed` moves `short-1`. Its stored state holds the body
/// `drilled` in place of `tall`, and poses `tall-1`.
pub(super) fn a_stored_evaluation() -> StatedProduct {
    let mut ir = two_parts();
    add_configuration(&mut ir, "root", "open", None, Vec::new());
    add_configuration(
        &mut ir,
        "root",
        "closed",
        None,
        vec![("short-1", moved(translate(100.0, 0.0, 0.0)))],
    );
    activate(&mut ir, "root", "open");
    let at = add_built_timeline(&mut ir, "tall-1");
    ir.finalize();
    let mut closed = Topology::default();
    add_box(&mut closed, "short", 10.0);
    add_box(&mut closed, "drilled", 15.0);
    closed.finalize();
    let evaluation: EvaluationId = mint("test:product:evaluation#closed");
    ir.design.evaluations.push(Evaluation {
        configuration: Some(configuration("closed")),
        content: Some(StateContent {
            base: StateBase::Current(at.clone()),
            delta: StateDelta {
                owners: [
                    (body("drilled"), Some(definition("tall"))),
                    (body("tall"), None),
                ]
                .into(),
                poses: [(
                    occurrence_path(&["tall-1"]),
                    Some(translate(40.0, 0.0, 50.0)),
                )]
                .into(),
                ..StateDelta::between_topologies(&closed, &ir.geometry)
            },
        }),
        ..Evaluation::new(
            evaluation.clone(),
            definition("root"),
            Evaluated::State(at),
            EvaluationStatus::Current,
        )
    });
    stated("a stored evaluation", ir, vec![short_1(), tall_1()]).with(
        State::Evaluation(evaluation),
        vec![
            Instance::new(&["short-1"], "short", translate(100.0, 0.0, 0.0), SHORT),
            Instance::new(
                &["tall-1"],
                "tall",
                translate(40.0, 0.0, 50.0),
                &["drilled"],
            ),
        ],
    )
}

fn listing(name: &str, key: &str) -> Representation {
    Representation {
        content: Some(RepresentationContent::Listed(ListedContent {
            bodies: vec![body(key)],
            ..ListedContent::new()
        })),
        ..Representation::new(NonBlankString::new(name.to_owned()).expect("a name"))
    }
}

fn showing(name: &str) -> Option<RepresentationRef> {
    NonBlankString::new(name.to_owned()).map(RepresentationRef::Named)
}

/// `tall-1` shows the representation `solid` of `tall` and selects its
/// configuration `tall.plain`. The active configuration puts `long` in place
/// of `tall`, and neither applies to `long`.
fn swapped_from_a_representation_and_a_configuration() -> StatedProduct {
    let mut ir = swapped();
    definition_mut(&mut ir, "tall").representations = Some(vec![listing("solid", "tall")]);
    occurrence_mut(&mut ir, "tall-1").representation = showing("solid");
    add_configuration(&mut ir, "tall", "tall.plain", None, Vec::new());
    activate(&mut ir, "tall", "tall.plain");
    select(&mut ir, "tall-1", "tall.plain");
    stated(
        "swapped from a representation and a configuration",
        ir,
        vec![
            short_1(),
            Instance::new(&["tall-1"], "long", translate(40.0, 0.0, 0.0), LONG),
        ],
    )
    .with(
        in_configuration("closed"),
        vec![
            short_1(),
            Instance {
                configuration: Some("tall.plain"),
                representation: Some("solid"),
                ..tall_1()
            },
        ],
    )
}

/// `studio` holds the bodies `short` and `tall` and lists each in a
/// representation. Each of the root's two occurrences shows one.
fn two_parts_of_one_definition() -> StatedProduct {
    let mut ir = arms(&[]);
    ir.model
        .product_definitions
        .retain(ProductDefinition::is_root);
    ir.model.occurrences.clear();
    add_assembly(&mut ir, "studio");
    let studio = definition_mut(&mut ir, "studio");
    studio.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Part);
    studio.bodies = vec![body("short"), body("tall")];
    studio.representations = Some(vec![listing("short", "short"), listing("tall", "tall")]);
    for (key, x, name) in [("studio-1", 0.0, "short"), ("studio-2", 40.0, "tall")] {
        place(&mut ir, "root", key, "studio", translate(x, 0.0, 0.0));
        occurrence_mut(&mut ir, key).representation = showing(name);
    }
    StatedProduct {
        pending: Some(6228),
        ..stated(
            "two parts of one definition",
            ir,
            vec![
                Instance {
                    representation: Some("short"),
                    ..Instance::new(&["studio-1"], "studio", translate(0.0, 0.0, 0.0), SHORT)
                },
                Instance {
                    representation: Some("tall"),
                    ..Instance::new(&["studio-2"], "studio", translate(40.0, 0.0, 0.0), TALL)
                },
            ],
        )
    }
}
