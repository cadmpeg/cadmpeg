// SPDX-License-Identifier: Apache-2.0
//! Documents that leave a scope, a configuration or an arrangement in part
//! unstated (CADIR v11 §5.11, Unstated values).

use std::collections::BTreeSet;

use cadmpeg_ir::design::configuration::{
    Arrangement, ArrangementKind, ArrangementRef, OccurrenceOverride,
};
use cadmpeg_ir::design::refs::ConfigurationRef;
use cadmpeg_ir::design::scope::OccurrenceDesign;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::CadIr;

use super::build::{activate, add_configuration, overriding};
use super::documents::{an_arrangement_of_an_instance, documents};
use super::{arrangement, configuration, definition, occurrence, StatedProduct};
use crate::losses::charged;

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

/// The documents of [`documents`], each with one of its scopes,
/// configurations and arrangements marked, for each of these records, and with
/// all of them marked. The set has the ids of the marked records, for a scope
/// that of its definition.
///
/// A mark takes nothing away of what the record states (§3.4), so the records
/// of each document still state its product.
#[must_use]
pub fn partly_stated() -> Vec<(StatedProduct, BTreeSet<String>)> {
    let mut partly = Vec::new();
    for stated in documents() {
        let records = marks(&mut stated.ir.clone()).len();
        let alone = (0..records).map(|at| at..at + 1);
        let all = (records > 1).then_some(0..records);
        for chosen in alone.chain(all) {
            let mut stated = stated.clone();
            let mut marked = BTreeSet::new();
            for (id, mark) in marks(&mut stated.ir).drain(chosen) {
                *mark = Some(Unstated::Members);
                marked.insert(id);
            }
            stated.ir.finalize();
            partly.push((stated, marked));
        }
    }
    partly
}

/// Checks that a write of `ir` names each of its marked scopes, configurations
/// and arrangements as a record that the file cannot state in full (§3.4), in
/// one loss more than a write of the document without the marks. `losses`
/// writes a document. `at` names the case.
///
/// # Panics
///
/// Panics where the write does not.
pub fn assert_marks_named(ir: &CadIr, losses: impl Fn(&CadIr) -> Vec<LossNote>, at: &str) {
    let mut whole = ir.clone();
    let mut marked = marks(&mut whole);
    marked.retain(|(_, mark)| mark.is_some());
    let marked: Vec<_> = (marked.into_iter())
        .map(|(id, mark)| {
            *mark = None;
            id
        })
        .collect();
    assert!(!marked.is_empty(), "{at}");
    let [partly, whole] = [ir, &whole].map(losses);
    for id in marked {
        let [partly, whole] = [&partly, &whole].map(|losses| {
            let unwritable = charged(losses, "export/value.unwritable");
            unwritable.iter().filter(|text| text.contains(&id)).count()
        });
        assert_eq!(partly, whole + 1, "{at}: {id}");
    }
}

/// The mark of each scope, configuration and arrangement of `ir`.
fn marks(ir: &mut CadIr) -> Vec<(String, &mut Option<Unstated>)> {
    let design = &mut ir.design;
    let scopes = design.scopes.iter_mut();
    let scopes = scopes.map(|held| (held.definition.as_str().to_owned(), &mut held.unstated));
    let configurations = design.configurations.iter_mut();
    let configurations =
        configurations.map(|held| (held.id.as_str().to_owned(), &mut held.unstated));
    let arrangements = design.arrangements.iter_mut();
    let arrangements = arrangements.map(|held| (held.id.as_str().to_owned(), &mut held.unstated));
    scopes.chain(configurations).chain(arrangements).collect()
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
