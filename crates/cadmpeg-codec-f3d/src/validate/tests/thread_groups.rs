// SPDX-License-Identifier: Apache-2.0
//! The face-selection groups of a Thread with a counted trailer.

use super::findings_of;
use crate::design::test_support::{located_members, operand_group_draft};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::feature::thread::DesignThreadConstruction;
use cadmpeg_f3d_native::records::identity::ReferenceRun;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
    DesignConstructionOperandRole,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: u32 = 40;

/// A Thread of `form` that states `groups` of the pairs `70, 71` and `80, 81`.
fn thread(form: &str, groups: &[u32]) -> DesignParameterScope {
    let construction: DesignThreadConstruction = json::from_value(cadmpeg_core::json!({
        "form": form, "class": "6g", "designation_offset": 38,
        "designation": "M10x1.5", "nominal_size_text": "10", "nominal_size": 10.0,
        "profile": "ISO Metric profile", "major_diameter": 1.0,
        "minor_diameter": 0.8, "pitch_diameter": 0.9, "pitch": 0.15,
        "modeled": true, "angle": 60.0, "face_group_record_indices": groups
    }))
    .unwrap();
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#0"),
        DesignScopePayload::Thread(Some(construction)),
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![70, 71, 80, 81]);
            draft.layout_fixture_frame();
        })
        .unwrap();
    scope
}

fn group(ordinal: u32, record: u32, members: &[u32]) -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        scope_reference_ordinal: ordinal,
        ..operand_group_draft(
            format!("{STREAM}:group#{record}"),
            SCOPE,
            record,
            located_members(members, 0),
            DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X10),
        )
    })
    .unwrap()
}

fn thread_link_holds(
    scope: DesignParameterScope,
    groups: Vec<DesignConstructionOperandGroup>,
) -> bool {
    let native = cadmpeg_f3d_native::native::F3dNative {
        design_parameter_scopes: vec![scope],
        design_construction_operand_groups: groups,
        ..Default::default()
    };
    !findings_of(&native, |ctx, findings| {
        crate::validate::validate_parameter_scopes(ctx, findings).expect("validate the scopes");
    })
    .iter()
    .any(|finding| finding.message.contains("thread_link"))
}

#[test]
fn each_group_of_a_counted_thread_has_the_member_of_its_pair() {
    for form in ["standard_legacy", "standard_compact"] {
        let holds =
            |second| thread_link_holds(thread(form, &[70, 80]), vec![group(0, 70, &[71]), second]);
        assert!(holds(group(2, 80, &[81])), "{form}");
        assert!(!holds(group(2, 80, &[71])), "{form}");
        assert!(!holds(group(2, 80, &[81, 71])), "{form}");
        assert!(!holds(group(0, 80, &[81])), "{form}");
        assert!(
            !thread_link_holds(thread(form, &[70, 80]), vec![group(0, 70, &[71])]),
            "{form}"
        );
    }
}
