// SPDX-License-Identifier: Apache-2.0
//! Lower operations on bodies.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::ops::body::{DeleteBodies, Retention};
use cadmpeg_ir::design::selection::{Anchor, Picks};
use serde_json::Value;

use super::lower::Lineage;

pub(super) fn remove(
    lineage: &mut Lineage,
    delete: &DeleteBodies,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    let refuse = || {
        CodecError::NotImplemented("SolidCraft remove has unsupported selection or options".into())
    };
    if delete.retain != Some(Retention::DeleteSelected)
        || !delete.native_options.is_empty()
        || !delete.source_settings.is_empty()
        || delete.bodies.at != Anchor::Input
        || delete.bodies.native.is_some()
    {
        return Err(refuse());
    }
    let Picks::Named(picks) = &delete.bodies.picks else {
        return Err(refuse());
    };
    let bodies = picks
        .as_slice()
        .iter()
        .map(|pick| {
            super::extrude::resolve_body(lineage, pick, picks.as_slice().len() == 1)
                .filter(|body| lineage.active_bodies.contains(body))
                .cloned()
                .ok_or_else(refuse)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if bodies.is_empty() {
        return Err(refuse());
    }
    if !suppressed {
        lineage.active_bodies.retain(|body| !bodies.contains(body));
        lineage
            .feature_bodies
            .retain(|_, body| !bodies.contains(body));
        lineage.body_ids.retain(|_, body| !bodies.contains(body));
    }
    Ok(
        json!({"id": id, "name": name, "suppressed": suppressed, "type": "remove", "bodies": bodies}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::selection::{Members, PickTarget, Picked, Selection};

    fn deletion() -> DeleteBodies {
        DeleteBodies {
            bodies: Selection {
                at: Anchor::Input,
                picks: Picks::Named(
                    Members::new(vec![Picked {
                        target: PickTarget::Native { within: None },
                        context: None,
                        native: None,
                        domain: None,
                        witness: None,
                        resolved: None,
                    }])
                    .unwrap(),
                ),
                native: None,
            },
            retain: Some(Retention::DeleteSelected),
            native_options: std::collections::BTreeMap::new(),
            source_settings: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn remove_updates_active_bodies_only_when_unsuppressed() {
        let mut lineage = Lineage {
            active_bodies: vec!["Body1".into()],
            ..Default::default()
        };
        let record = remove(&mut lineage, &deletion(), 2, "Remove", true).unwrap();
        assert_eq!(record["bodies"], json!(["Body1"]));
        assert_eq!(lineage.active_bodies, ["Body1"]);
        remove(&mut lineage, &deletion(), 2, "Remove", false).unwrap();
        assert!(lineage.active_bodies.is_empty());
        assert!(matches!(
            remove(&mut lineage, &deletion(), 3, "Remove", false),
            Err(CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn remove_refuses_keep_selected() {
        let mut delete = deletion();
        delete.retain = Some(Retention::KeepSelected);
        assert!(matches!(
            remove(&mut Lineage::default(), &delete, 1, "Remove", false),
            Err(CodecError::NotImplemented(_))
        ));
    }
}
