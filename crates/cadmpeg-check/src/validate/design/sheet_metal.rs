// SPDX-License-Identifier: Apache-2.0
//! Attached sheet-metal operands (§6.6).

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picks};
use cadmpeg_ir::report::check::Finding;

use super::index::{DesignIndex, StateAt};

pub(super) fn check(index: &DesignIndex<'_>, findings: &mut Vec<Finding>) {
    for (holder, _, definition) in index.records.ir.design.feature_definitions() {
        let FeatureOperation::SheetMetal(sheet) = &definition.operation else {
            continue;
        };
        match &sheet.kind {
            SheetMetalKind::AttachedPlate {
                profile,
                attachment,
                ..
            } => {
                selection(holder, profile, findings);
                attachment_selection(holder, attachment, findings);
            }
            SheetMetalKind::AttachedBend {
                plate, attachment, ..
            } => {
                reference(index, holder, plate.as_str(), Role::Plate, findings);
                attachment_selection(holder, attachment, findings);
            }
            SheetMetalKind::UnchangedBend { plate } => {
                reference(index, holder, plate.as_str(), Role::Wall, findings);
            }
            SheetMetalKind::UnchangedCorner { bend } => {
                reference(index, holder, bend.as_str(), Role::Bend, findings);
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy)]
enum Role {
    Plate,
    Wall,
    Bend,
}

impl Role {
    fn holds(self, kind: &SheetMetalKind) -> bool {
        match self {
            Self::Plate => matches!(kind, SheetMetalKind::AttachedPlate { .. }),
            Self::Wall => matches!(kind, SheetMetalKind::Wall { .. }),
            Self::Bend => matches!(kind, SheetMetalKind::AttachedBend { .. }),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Plate => "attached plate",
            Self::Wall => "wall",
            Self::Bend => "attached bend",
        }
    }
}

fn reference<'a>(
    index: &DesignIndex<'a>,
    holder: &'a str,
    target: &str,
    role: Role,
    findings: &mut Vec<Finding>,
) {
    let kind = index.records.features.get(target).and_then(|feature| {
        match &feature.definition.operation {
            FeatureOperation::SheetMetal(sheet) => Some(&sheet.kind),
            _ => None,
        }
    });
    let owner = index
        .owner_definition(holder)
        .or_else(|| {
            index
                .records
                .configurations
                .get(holder)
                .map(|configuration| &configuration.scope)
        })
        .or_else(|| {
            index
                .records
                .arrangements
                .get(holder)
                .map(|arrangement| &arrangement.scope)
        });
    let same_scope = owner == index.owner_definition(target);
    let precedes = !index.records.features.contains_key(holder)
        || index
            .state_features(StateAt::Entering(holder))
            .is_some_and(|features| features.contains(target));
    if !same_scope || !precedes || !kind.is_some_and(|kind| role.holds(kind)) || holder == target {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.attached-sheet-metal-reference-preceding",
                "attached sheet-metal reference {target} requires a preceding {}",
                role.name()
            ),
        );
    }
}

fn selection(holder: &str, value: &OrderedSelection, findings: &mut Vec<Finding>) {
    if !matches!(&value.picks, Picks::Named(items) if !items.as_slice().is_empty()) {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.attached-sheet-metal-selection-resolved",
                "attached sheet-metal selection requires resolved members"
            ),
        );
    }
}

fn attachment_selection(holder: &str, value: &OrderedSelection, findings: &mut Vec<Finding>) {
    selection(holder, value, findings);
    if !matches!(value.at, Anchor::Input) {
        super::error(
            findings,
            holder,
            cadmpeg_ir::rule!(
                "design.attached-sheet-metal-attachment-input-state",
                "attached sheet-metal attachment requires the input state"
            ),
        );
    }
    if let Picks::Named(items) = &value.picks {
        for pick in items.as_slice() {
            let edge = match &pick.target {
                PickTarget::Entity(name) => name.kinds().contains(&NameKind::Edge),
                PickTarget::Native { .. } => pick.native.is_some(),
                _ => false,
            };
            if !edge {
                super::error(
                    findings,
                    holder,
                    cadmpeg_ir::rule!(
                        "design.attached-sheet-metal-attachment-edge-picks",
                        "attached sheet-metal attachment requires edge picks"
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
