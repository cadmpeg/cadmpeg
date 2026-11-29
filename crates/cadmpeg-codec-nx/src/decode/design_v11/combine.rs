// SPDX-License-Identifier: Apache-2.0
//! Projection of Boolean body operations.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::body::Combine;
use cadmpeg_ir::design::ops::shared::ToolDisposition;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::features::operation_settings::{BooleanKind, CombineDestination};
use cadmpeg_ir::features::selections::BodySelection;
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;

fn picked(name: &str, resolved: Option<Vec<EntityRef>>) -> Option<Picked> {
    Some(Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("nx"),
            value: NativeNameValue::Text(NonBlankString::new(name)?),
        }),
        domain: None,
        witness: None,
        resolved,
    })
}

fn selection<O: MemberOrder>(value: &BodySelection) -> Option<Selection<O>> {
    let (picks, native) = match value {
        BodySelection::Unresolved => (Picks::Unread, None),
        BodySelection::Native(native) => {
            (Picks::Unread, Some(vec![native.clone()].try_into().ok()?))
        }
        BodySelection::Local { bodies, native } => {
            let picks = bodies
                .iter()
                .map(|name| picked(name, None))
                .collect::<Option<Vec<_>>>()?;
            (
                Picks::Named(Members::new(picks).ok()?),
                Some(vec![native.as_str().to_owned()].try_into().ok()?),
            )
        }
        BodySelection::Resolved { bodies, native } => {
            let resolved = bodies.iter().cloned().map(EntityRef::Body).collect();
            (
                Picks::Named(Members::new(vec![picked(native, Some(resolved))?]).ok()?),
                Some(vec![native.clone()].try_into().ok()?),
            )
        }
        _ => return None,
    };
    Some(Selection {
        at: Anchor::Input,
        picks,
        native,
    })
}

pub(super) fn operation(value: &LegacyOperation) -> Option<FeatureOperation> {
    let LegacyOperation::Combine {
        operands,
        op,
        keep_tools: false,
        destination: CombineDestination::TargetComponent,
    } = value
    else {
        return None;
    };
    Some(FeatureOperation::Combine(Box::new(Combine {
        target: Some(selection(operands.target())?),
        tools: selection(operands.tools())?,
        op: Some(match op {
            BooleanKind::Join => BooleanOp::Join,
            BooleanKind::Cut => BooleanOp::Cut,
            BooleanKind::Intersect => BooleanOp::Intersect,
        }),
        tools_after: if matches!(operands.tools(), BodySelection::Resolved { .. }) {
            None
        } else {
            Some(ToolDisposition::Consumed)
        },
        new_component: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    })))
}
