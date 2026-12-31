// SPDX-License-Identifier: Apache-2.0
//! Body operation wire-form tests.

mod operations;
mod patterns;
mod unit_variants;

use crate::design::ops::shared::tests::generated::face_selection as selection;
use crate::design::selection::{OrderedSelection, SetSelection};

fn faces(key: u32) -> SetSelection {
    selection(key)
}

fn ordered(key: u32) -> OrderedSelection {
    selection(key)
}

#[test]
fn only_a_datum_or_origin_plane_alone_is_a_plane_tool() {
    use super::SplitTool;
    use crate::design::selection::{
        Anchor, Members, PickTarget, Picked, Picks, PrincipalEntity, Selection,
    };

    let tool = |entity| {
        let pick = Picked::new(PickTarget::Principal {
            entity,
            container: None,
        });
        let tools: SetSelection = Selection::new(Anchor::Current, Picks::Named(Members::one(pick)));
        SplitTool::of(tools, None)
    };
    assert!(matches!(
        tool(PrincipalEntity::XyPlane),
        SplitTool::Plane(_)
    ));
    for entity in [
        PrincipalEntity::XAxis,
        PrincipalEntity::Origin,
        PrincipalEntity::Frame,
    ] {
        assert!(
            matches!(tool(entity), SplitTool::Geometry { .. }),
            "{entity:?}"
        );
    }
}
