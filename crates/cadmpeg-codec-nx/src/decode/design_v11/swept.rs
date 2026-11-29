// SPDX-License-Identifier: Apache-2.0
//! Projection of swept feature operands.

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::{BodyForm, Boolean, SolidOutput};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::features::extents::{
    ExtrudeDirection, ExtrudeExtent, ExtrudeStart, LinearTermination,
};
use cadmpeg_ir::features::operation_settings::BooleanOp as LegacyBoolean;
use cadmpeg_ir::features::profiles::{PlanarProfileRef, ProfileRef};
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;

pub(super) fn extrude(value: &LegacyOperation) -> Option<FeatureOperation> {
    let LegacyOperation::Extrude {
        profile: ProfileRef::Planar(profile),
        direction: ExtrudeDirection::Unresolved {},
        start: ExtrudeStart::Unresolved {},
        extent: ExtrudeExtent::OneSided { side },
        op,
        solid,
        face_maker: None,
        inner_wire_taper: None,
        length_along_profile_normal: None,
        allow_multi_profile_faces: None,
    } = value
    else {
        return None;
    };
    if !matches!(side.termination, LinearTermination::Unresolved {}) || side.draft.is_some() {
        return None;
    }
    let native = match profile {
        PlanarProfileRef::Native(native) => Some(vec![native.clone()].try_into().ok()?),
        PlanarProfileRef::Unresolved(_) => None,
        _ => return None,
    };
    let boolean = match op {
        LegacyBoolean::Unresolved => None,
        LegacyBoolean::NewBody => Some(Boolean::NewBody),
        LegacyBoolean::Join | LegacyBoolean::Cut | LegacyBoolean::Intersect => return None,
    };
    if native.is_none() && solid.is_none() && boolean.is_none() {
        return None;
    }
    Some(FeatureOperation::Extrude(Box::new(Extrude {
        profile: Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native,
        },
        loops: None,
        direction: None,
        origin: None,
        span: None,
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: solid.map(|solid| {
                if solid {
                    BodyForm::Solid
                } else {
                    BodyForm::Sheet
                }
            }),
            boolean,
        },
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}
