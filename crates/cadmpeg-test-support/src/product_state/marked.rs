// SPDX-License-Identifier: Apache-2.0
//! Documents that leave an arrangement in part unstated (CADIR v11 §5.11,
//! Unstated values), one for each way in which an arrangement comes into force.

use std::collections::BTreeSet;

use cadmpeg_ir::design::configuration::{
    Arrangement, ArrangementKind, ArrangementRef, OccurrenceOverride,
};
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;

use super::build::{activate, add_configuration, overriding};
use super::documents::an_arrangement_of_an_instance;
use super::{arrangement, configuration, definition, occurrence};

/// A document whose arrangement `spread` of the definition `rig` is marked.
#[derive(Debug, Clone)]
pub struct MarkedArrangement {
    /// The way in which `spread` comes into force, or does not.
    pub name: &'static str,
    /// The document. Its root places `rig` as `rig-1`, `rig-2` and `rig-3`.
    pub ir: CadIr,
    /// The instances of `rig` in which `spread` is in force. What is inside
    /// them is open, and the document settles every other instance.
    pub open: Vec<OccurrenceId>,
}

/// Every document with a marked arrangement.
#[must_use]
pub fn marked_arrangements() -> Vec<MarkedArrangement> {
    vec![
        marked("an occurrence uses it", &["rig-1"], |ir| {
            arrangement_mut(ir, "chosen").nested.clear();
        }),
        marked("an arrangement above names it", &["rig-2"], |ir| {
            let root = ir.scope_entry(&definition("root"));
            root.occurrences.remove(&occurrence("rig-1"));
        }),
        marked("its scope names it", &["rig-1", "rig-2", "rig-3"], |ir| {
            ir.scope_entry(&definition("rig")).active_arrangements =
                BTreeSet::from([arrangement("spread")]);
        }),
        marked(
            "a configuration names it",
            &["rig-1", "rig-2", "rig-3"],
            |ir| {
                add_configuration(ir, "rig", "still", None, Vec::new());
                activate(ir, "rig", "still");
                add_configuration(ir, "rig", "spreading", None, Vec::new());
                let mut configurations = ir.design.configurations.iter_mut();
                let spreading = configurations.find(|held| held.id == configuration("spreading"));
                spreading.expect("the configuration").active_arrangements =
                    BTreeSet::from([arrangement("spread")]);
                let selected = ConfigurationRef::Local(configuration("spreading"));
                uses(
                    ir,
                    "rig-3",
                    OccurrenceDesign {
                        configuration: Some(selected),
                        ..OccurrenceDesign::default()
                    },
                );
            },
        ),
        marked("another one replaces it", &["rig-2", "rig-3"], replaced),
    ]
}

/// The scope of `rig` names `spread` and `quiet`, which hides `rig.short`.
/// `rig-1` uses `plain` in place of `spread`, which is of its kind, so `quiet`
/// stays in force there.
fn replaced(ir: &mut CadIr) {
    let hidden = OccurrenceOverride {
        visible: Some(false),
        ..OccurrenceOverride::default()
    };
    for (key, kind, overrides) in [
        ("plain", ArrangementKind::Positional, Vec::new()),
        (
            "quiet",
            ArrangementKind::Display,
            vec![("rig.short", hidden)],
        ),
    ] {
        ir.design.arrangements.push(Arrangement {
            kind: Some(kind),
            ..Arrangement::new(arrangement(key), definition("rig"), overriding(overrides))
        });
    }
    ir.scope_entry(&definition("rig")).active_arrangements =
        BTreeSet::from(["spread", "quiet"].map(arrangement));
    uses(
        ir,
        "rig-1",
        OccurrenceDesign {
            arrangements: vec![ArrangementRef::Local(arrangement("plain"))],
            ..OccurrenceDesign::default()
        },
    );
}

fn marked(name: &'static str, open: &[&str], state: impl FnOnce(&mut CadIr)) -> MarkedArrangement {
    let mut ir = an_arrangement_of_an_instance().ir;
    arrangement_mut(&mut ir, "spread").unstated = Some(Unstated::Members);
    state(&mut ir);
    ir.finalize();
    MarkedArrangement {
        name,
        ir,
        open: open.iter().map(|key| occurrence(key)).collect(),
    }
}

fn arrangement_mut<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut Arrangement {
    let id = arrangement(key);
    let mut arrangements = ir.design.arrangements.iter_mut();
    arrangements
        .find(|held| held.id == id)
        .expect("an arrangement of the document")
}

fn uses(ir: &mut CadIr, placed: &str, design: OccurrenceDesign) {
    let root = ir.scope_entry(&definition("root"));
    root.occurrences.insert(occurrence(placed), design);
}
