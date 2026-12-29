// SPDX-License-Identifier: Apache-2.0
//! Cell fields, living hinges, and plate joints.

use super::{error, options, picks, Site};
use cadmpeg_ir::design::ops::fabrication::{
    CellField, CellShape, LivingHinge, PlateJoint, PlateJointKind,
};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::rule_name;

pub(super) fn check_cell_field(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    field: &CellField,
    findings: &mut Vec<Finding>,
) {
    options::check_profile(site, "CellField.region", &field.region, findings);
    if let CellShape::Profile { profile, .. } = &field.cells {
        options::check_profile(site, "CellField.cells.profile", profile, findings);
    }
    if let Some(extent) = &field.extent {
        options::check_length_span(site, "CellField.extent", extent, findings);
    }
    options::check_targets(index, site, field.targets.as_ref(), findings);
}

pub(super) fn check_living_hinge(
    index: &DesignRecords<'_>,
    site: Site<'_, '_>,
    hinge: &LivingHinge,
    findings: &mut Vec<Finding>,
) {
    options::check_profile(site, "LivingHinge.region", &hinge.region, findings);
    options::check_targets(index, site, hinge.targets.as_ref(), findings);
}

pub(super) fn check_plate_joint(
    site: Site<'_, '_>,
    joint: &PlateJoint,
    findings: &mut Vec<Finding>,
) {
    match &joint.kind {
        PlateJointKind::Finger { plates, .. } => {
            check_plates(site, "PlateJoint.plates", plates, findings);
            if picks::count(plates).is_some_and(|count| count != 2) {
                error(
                    findings,
                    site.entity,
                    cadmpeg_ir::rule!(
                        "design.finger-joint-plates-not-two",
                        "a finger joint picks other than two plates"
                    ),
                );
            }
        }
        PlateJointKind::TabSlot(joint) => {
            check_plates(site, "PlateJoint.tabbed", &joint.tabbed, findings);
            check_plates(site, "PlateJoint.slotted", &joint.slotted, findings);
        }
    }
}

fn check_plates(
    site: Site<'_, '_>,
    field: &str,
    plates: &OrderedSelection,
    findings: &mut Vec<Finding>,
) {
    picks::check_class(
        site,
        plates,
        picks::is_body,
        &(
            Check::Design,
            rule_name!("design.plate-joint-picks-not-body"),
        )
            .1,
        format_args!("{field} picks"),
        ", not a body",
        findings,
    );
}
