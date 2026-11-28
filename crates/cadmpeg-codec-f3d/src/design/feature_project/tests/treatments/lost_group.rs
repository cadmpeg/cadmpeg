// SPDX-License-Identifier: Apache-2.0

use crate::design::feature_project::fillet::project;
use crate::design::feature_project::ProjectInputs;
use crate::records::topology::fillet::{DesignFilletRadiusGroup, DesignFilletRadiusLaw};

fn assignment(group_ordinal: u32, group_record_index: u32) -> DesignFilletRadiusGroup {
    DesignFilletRadiusGroup {
        id: format!("f3d:native/BulkStream.dat:design-fillet-radius-group#{group_record_index}"),
        scope_record_index: 12,
        group_ordinal,
        group_record_index,
        edge_operand_record_indices: Vec::new(),
        law: DesignFilletRadiusLaw::Constant {
            radius_parameter_record_index: 11,
        },
        tangency_weight_parameter_record_index: None,
    }
}

/// The losses of the Fillet projection whose second group lists `lost` lost
/// edge references.
fn losses_with_lost(lost: usize) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let scope = super::localized_fillet_scope();
    let mut groups = super::localized_fillet_operand_groups();
    groups[1].lost_edge_references = (0..lost)
        .map(|index| format!("f3d:test:lost-edge-reference#{index}"))
        .collect();
    let assignments = [assignment(0, 100), assignment(1, 101)];
    let parameter = super::localized_fillet_parameter(10, 11, "Radius", Some("mm"), 0.2);
    let inputs = ProjectInputs {
        construction_groups: &groups,
        fillet_radius_groups: &assignments,
        ..Default::default()
    };
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        project(
            ctx,
            &inputs,
            &scope,
            &[(0, &parameter)],
            "f3d:native/BulkStream.dat",
            &mut losses,
        )
    })
    .expect("project the Fillet");
    losses
}

fn members_lost(losses: &[cadmpeg_ir::report::loss::LossNote]) -> Vec<&str> {
    losses
        .iter()
        .filter(|note| note.code.local_code() == "feature.edge-group-members-lost")
        .map(|note| note.message.as_str())
        .collect()
}

#[test]
fn a_fillet_group_whose_every_member_is_lost_reports_it_by_group_ordinal() {
    let losses = losses_with_lost(2);
    let notes = members_lost(&losses);
    assert_eq!(notes.len(), 1, "{losses:?}");
    assert!(notes[0].contains(" group 1 "), "{}", notes[0]);
}

#[test]
fn a_fillet_group_with_a_kept_member_reports_no_lost_group() {
    assert!(members_lost(&losses_with_lost(1)).is_empty());
    assert!(members_lost(&losses_with_lost(0)).is_empty());
}
