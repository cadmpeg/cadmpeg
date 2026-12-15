// SPDX-License-Identifier: Apache-2.0
//! Lofts in the v11 design layer (§6.3).

use cadmpeg_ir::design::construction::{Relation, Subject};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{
    Guide, Loft, LoftShape, PointSection, Section, SectionForm, Spine,
};
use cadmpeg_ir::design::options::{NativeOptions, Targets};
use cadmpeg_ir::design::selection::Anchor;

use super::body::{construction, input, output, Source};
use crate::design::feature_project::sweep_loft::{loft_groups, LoftGroups};
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::DesignLoftConstruction;
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

/// A loft whose lists name a group for each section and each rail. The one
/// group of role 0x7 that a rail list names is the centerline.
pub(super) fn loft(
    stored: &DesignLoftConstruction,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let groups = source.read.groups(source.scope);
    // The timeline charges the loss of groups that the lists do not assign.
    let LoftGroups { sections, rails } = loft_groups(stored, groups).ok()?;
    let is_point =
        |group: &DesignConstructionOperandGroup| group.role() == DesignOperandRole::ROLE_0X21;
    let (start, sections) = match sections.as_slice() {
        [first, rest @ ..] if is_point(first) => (Some(point(first, source)), rest),
        all => (None, all),
    };
    let (end, sections) = match sections {
        [rest @ .., last] if is_point(last) => (Some(point(last, source)), rest),
        all => (None, all),
    };
    if sections.iter().any(|group| is_point(group)) {
        source.unstated("a point between two sections");
    }
    let sections = sections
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
    let body = source.stored_form(stored.operation, stored.solid_flag);
    let closed = match stored
        .closed_flag
        .map(crate::records::feature::path_features::DesignStoredFlag::set)
    {
        Some(Some(closed)) => Some(cadmpeg_ir::design::dimension::Dimension::Literal(closed)),
        Some(None) => {
            source.unstated("the closed setting");
            None
        }
        None => None,
    };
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
    let mut spine = None;
    let mut guides = Vec::new();
    match rails.as_slice() {
        [rail]
            if rail.role() == DesignOperandRole::ROLE_0X7 && stored.reference_target.is_none() =>
        {
            source.assume(
                F3dLossCode::FeatureLoftCenterlineAssumed,
                format_args!(
                    "the rail list names one group {} of role 0x7, which is read as a centerline (DR-332)",
                    rail.record_index
                ),
            );
            spine = Some(Spine::Centerline {
                path: source.members(Some(rail), "the centerline"),
                sections: None,
                stations: Vec::new(),
            });
        }
        rails => guides.extend(rails.iter().map(|rail| Guide {
            path: source.members(Some(rail), "a rail"),
            tangency: None,
            influence: None,
        })),
    }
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
            merge_tangent_faces: None,
            smoothing: None,
            section_law: None,
        },
        output: output(stored.operation, body, targets),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

fn point(group: &DesignConstructionOperandGroup, source: &mut Source<'_>) -> PointSection {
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
        condition: None,
    }
}

#[cfg(test)]
mod tests;
