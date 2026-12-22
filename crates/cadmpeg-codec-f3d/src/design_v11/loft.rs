// SPDX-License-Identifier: Apache-2.0
//! Lofts in the v11 design layer (§6.3).

use cadmpeg_ir::design::construction::{Relation, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{
    Guide, Loft, LoftShape, PointCondition, PointSection, Section, SectionForm, Spine,
};
use cadmpeg_ir::design::options::{NativeOptions, SectionCondition, Targets};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::body::{construction, input, output, Source};
use crate::design::feature_project::sweep_loft::{loft_groups, LoftGroups};
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::{DesignLoftConstruction, DesignLoftEndCondition};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// A loft whose lists name a group for each section and each rail, and whose
/// marked reference before the scope body names the centerline.
pub(super) fn loft(
    stored: &DesignLoftConstruction,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let groups = source.read.groups(source.scope);
    // The timeline charges the loss of groups that the lists do not assign.
    let LoftGroups {
        sections,
        rails,
        centerline,
    } = loft_groups(stored, groups).ok()?;
    let is_point =
        |group: &DesignConstructionOperandGroup| group.role() == DesignOperandRole::ROLE_0X21;
    let (start, sections) = match sections.as_slice() {
        [first, rest @ ..] if is_point(first) => (
            Some(point(
                first,
                stored.first_condition,
                FIRST_CONDITION,
                source,
            )),
            rest,
        ),
        all => (None, all),
    };
    let (end, sections) = match sections {
        [rest @ .., last] if is_point(last) => (
            Some(point(last, stored.last_condition, LAST_CONDITION, source)),
            rest,
        ),
        all => (None, all),
    };
    if sections.iter().any(|group| is_point(group)) {
        source.unstated("a point between two sections");
    }
    let (open_start, open_end) = (start.is_none(), end.is_none());
    let mut sections: Vec<Section> = sections
        .iter()
        .filter(|group| !is_point(group))
        .map(|group| Section {
            form: SectionForm::Profile(match source.read.profile(source.scope, group, None) {
                Some(profile) => profile,
                None => source.unread("a section"),
            }),
            flip: None,
            seam: None,
            condition: None,
            trim_support: None,
            spine_point: None,
        })
        .collect();
    if let Some(first) = sections.first_mut().filter(|_| open_start) {
        first.condition = section_condition(stored.first_condition, FIRST_CONDITION, source);
    }
    if let Some(last) = sections.last_mut().filter(|_| open_end) {
        last.condition = section_condition(stored.last_condition, LAST_CONDITION, source);
    }
    let body = source.stored_form(stored.operation, stored.solid_flag);
    let closed = match stored
        .closed_flag
        .map(crate::records::feature::path_features::DesignStoredFlag::set)
    {
        Some(Some(closed)) => Some(Dimension::Literal(closed)),
        Some(None) => {
            source.unstated("the closed setting");
            None
        }
        None => None,
    };
    let scope_start = source.scope.byte_offset();
    if stored.merge_flag.is_none() && !stored.has_four_flags(scope_start) {
        source.unstated(MERGE_SETTING);
    }
    let merge_tangent = stored.merge_flag.and_then(|flag| {
        let merge = flag.set();
        if merge.is_none() {
            source.unstated(MERGE_SETTING);
        } else if stored.has_compact_prefix(scope_start) {
            source.assume(
                F3dLossCode::FeatureLoftMergeFlagAssumed,
                "its compact scope prefix stores the tangent-edge merge flag before the result operation, as the standard prefix does (DR-331)",
            );
        }
        merge
    });
    let targets = match stored.operation {
        DesignExtrudeOperation::NewBody => Targets::unread(Anchor::Input),
        _ => Targets::Selected(source.role_members(
            |role| {
                matches!(
                    role,
                    DesignOperandRole::BODIES_A | DesignOperandRole::BODIES_B
                )
            },
            "the target bodies",
        )),
    };
    let spine = centerline.map(|centerline| Spine::Centerline {
        path: source.members(Some(centerline), "the centerline"),
        sections: None,
        stations: Vec::new(),
    });
    if let [rail] = rails.as_slice() {
        if rail.role() == DesignOperandRole::ROLE_0X7 {
            source.assume(
                F3dLossCode::FeatureLoftRailRoleAssumed,
                format_args!(
                    "the rail list names one group {} of role 0x7, which is read as a rail (DR-332)",
                    rail.record_index
                ),
            );
        }
    }
    let guides = rails
        .iter()
        .map(|rail| Guide {
            path: source.members(Some(rail), "a rail"),
            tangency: None,
            influence: None,
        })
        .collect();
    Some(FeatureOperation::Loft(Box::new(Loft {
        start,
        sections,
        end,
        cross: Vec::new(),
        spine,
        guides,
        correspondence: None,
        shape: LoftShape {
            style: None,
            max_degree: None,
            rebuild: None,
            ruled: None,
            closed,
            relimit: None,
            merge_tangent_faces: merge_tangent.map(Dimension::Literal),
            smoothing: None,
            section_law: None,
        },
        output: output(stored.operation, body, targets),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

const CONDITION_FREE: u32 = 0;
const CONDITION_TANGENT: u32 = 1;
const CONDITION_SMOOTH: u32 = 2;
const CONDITION_DIRECTION: u32 = 3;
const CONDITION_POINT_SHARP: u32 = 4;
const CONDITION_POINT_TANGENT: u32 = 5;
const FIRST_CONDITION: &str = "the end condition of its first section (DR-331)";
const LAST_CONDITION: &str = "the end condition of its last section (DR-331)";

const MERGE_SETTING: &str = "the tangent-edge merge setting (DR-331)";

/// Charge an edge alignment other than the default.
fn alignment(stored: Option<DesignLoftEndCondition>, source: &mut Source<'_>) {
    if stored.is_some_and(|stored| stored.alignment != 0) {
        source.unstated("the edge alignment of a section (DR-331)");
    }
}

/// The parameter of `quantity` that the owner record `record` holds.
fn owned<T>(
    record: Option<u32>,
    quantity: Quantity,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Option<Dimension<T>> {
    let parameter = record
        .and_then(|record| source.owner(record, &ValueKind::Quantity(quantity)))
        .map(|parameter| Dimension::Parameter(parameter.id.clone()));
    if parameter.is_none() {
        source.unstated(operand);
    }
    parameter
}

/// The condition of a profile section, whose lost condition is `operand`.
fn section_condition(
    stored: Option<DesignLoftEndCondition>,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Option<SectionCondition> {
    let Some(stored) = stored else {
        source.unstated(operand);
        return None;
    };
    alignment(Some(stored), source);
    let weight = |source: &mut Source<'_>| {
        owned(
            stored.weight_owner,
            Quantity::REAL,
            "the weight of a section",
            source,
        )
    };
    match stored.value {
        CONDITION_FREE => Some(SectionCondition::Free { support: None }),
        CONDITION_TANGENT => Some(SectionCondition::Tangent {
            support: None,
            weight: weight(source),
            flip: None,
        }),
        CONDITION_SMOOTH => Some(SectionCondition::Curvature {
            support: None,
            weight: weight(source),
            flip: None,
        }),
        CONDITION_DIRECTION => Some(SectionCondition::NormalToProfile {
            angle: owned(
                stored.angle_owner,
                Quantity::ANGLE,
                "the takeoff angle of a section",
                source,
            ),
            weight: weight(source),
        }),
        _ => {
            source.unstated(operand);
            None
        }
    }
}

/// The condition of a point section, whose lost condition is `operand`.
fn point_condition(
    stored: Option<DesignLoftEndCondition>,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Option<PointCondition> {
    alignment(stored, source);
    match stored {
        Some(stored) if stored.value == CONDITION_POINT_SHARP => Some(PointCondition::Sharp),
        Some(stored) if stored.value == CONDITION_POINT_TANGENT => Some(PointCondition::Tangent {
            weight: owned(
                stored.weight_owner,
                Quantity::REAL,
                "the weight of a point section",
                source,
            ),
        }),
        _ => {
            source.unstated(operand);
            None
        }
    }
}

fn point(
    group: &DesignConstructionOperandGroup,
    condition: Option<DesignLoftEndCondition>,
    operand: &'static str,
    source: &mut Source<'_>,
) -> PointSection {
    let selection = source.members(Some(group), "a point section");
    let resolved = source.read.point_position(&selection);
    PointSection {
        point: construction(
            vec![input(
                selection,
                Some((Subject::Whole, Relation::Coincident)),
            )],
            resolved,
        ),
        condition: point_condition(condition, operand, source),
    }
}

#[cfg(test)]
mod tests;
