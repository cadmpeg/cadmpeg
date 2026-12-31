// SPDX-License-Identifier: Apache-2.0
//! Body operation wire-form tests.

mod operations;
mod patterns;
mod unit_variants;

use crate::design::ops::body::{SplitMethod, SplitTool};
use crate::design::ops::shared::tests::generated::face_selection as selection;
use crate::design::selection::{OrderedSelection, SetSelection};

fn faces(key: u32) -> SetSelection {
    selection(key)
}

fn ordered(key: u32) -> OrderedSelection {
    selection(key)
}

#[test]
fn only_a_plane_or_a_surface_fixes_the_method_of_a_split() {
    use crate::design::selection::{Anchor, PickTarget, Picked, Picks, PrincipalEntity, Selection};
    let tool = |target| SplitTool::Geometry {
        tools: Selection::named(Anchor::Input, vec![Picked::new(target)]).unwrap(),
        extend: None,
    };
    assert_eq!(
        tool(PickTarget::Principal {
            entity: PrincipalEntity::XyPlane,
            container: None,
        })
        .crossing_method(),
        Some(SplitMethod::Intersect)
    );
    assert_eq!(
        tool(PickTarget::Native { within: None }).crossing_method(),
        None
    );
    let unread = SplitTool::Geometry {
        tools: Selection::new(Anchor::Input, Picks::Unread),
        extend: None,
    };
    assert_eq!(unread.crossing_method(), None);
}
