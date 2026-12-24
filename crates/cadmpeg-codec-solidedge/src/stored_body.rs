// SPDX-License-Identifier: Apache-2.0
//! Direct-edit and body features (`docs/formats/solidedge.md` §4.2), stated as
//! stored base geometry linked to the body key from `CLSID_JMPartOwner` (§12.3).

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Unstated;

use crate::body_records;
use crate::features::{feature_id, Kind, Listed};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, TypeTable};

/// The function of a feature that holds synchronous edits without history.
pub(crate) const DIRECT_EDIT_FUNCTION: &str = "SEDirectEditFeatureAssocFunc";
/// The function of a base body feature on a part or construction object.
pub(crate) const BODY_FEATURE_FUNCTION: &str = "JMBodyFeatureAssocFunc";

/// Whether `kind` is projected by this module.
pub(crate) fn is_handled(kind: &Kind) -> bool {
    matches!(
        kind,
        Kind::Function(Some(name))
            if name == DIRECT_EDIT_FUNCTION || name == BODY_FEATURE_FUNCTION
    ) || matches!(
        kind,
        Kind::Construction(Some(name)) if name == BODY_FEATURE_FUNCTION
    )
}

/// Replace listed direct-edit and body features with [`FeatureOperation::Stored`]
/// using [`StoredOrigin::Base`], linked to decoded bodies via owner creator keys.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    keys: &BTreeMap<u32, BodyId>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    if !listed.iter().any(|entry| is_handled(&entry.kind)) {
        return;
    }
    let creators = body_records::creator_body_ids(cluster, types);
    let feature_indices = ir
        .design
        .features
        .iter()
        .enumerate()
        .map(|(index, feature)| (feature.id.clone(), index))
        .collect::<BTreeMap<_, _>>();
    for entry in listed {
        if !is_handled(&entry.kind) {
            continue;
        }
        let Some(feature) = feature_indices
            .get(&feature_id(entry.object))
            .and_then(|&index| ir.design.features.get_mut(index))
        else {
            continue;
        };
        let is_construction = matches!(&entry.kind, Kind::Construction(_));
        let owner_record = creators.get(&entry.object).copied();
        let mut native_options = NativeOptions::new();
        if let Some(record) = owner_record {
            if let Some(name) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "body-kind") {
                native_options.insert(
                    name,
                    NativeOption::Integer(Dimension::Literal(record.kind.into())),
                );
            }
            if let Some(name) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "body-key") {
                native_options.insert(
                    name,
                    NativeOption::Integer(Dimension::Literal(record.body_id.into())),
                );
            }
        }
        let bodies = owner_record
            .filter(|record| !record.has_other_features)
            .and_then(|record| keys.get(&record.body_id))
            .map(|body| vec![body.clone()]);
        feature.definition.operation = FeatureOperation::Stored {
            bodies: bodies.clone(),
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
            native_options,
            source_settings: BTreeMap::new(),
        };
        if bodies.is_none() {
            feature.unstated = Some(Unstated::Members);
            let reason = match owner_record {
                None => "no CLSID_JMPartOwner body record names the feature as creator".to_owned(),
                Some(record) if record.has_other_features => format!(
                    "body key {} lists later features in CLSID_JMPartOwner, so the stored body \
                     is not the state after this feature",
                    record.body_id
                ),
                Some(record) => {
                    format!(
                        "body key {} is not decoded in the primary partition",
                        record.body_id
                    )
                }
            };
            losses.push(SolidEdgeLossCode::FeatureStoredBodyUnread.note(format!(
                "stored base feature {:#x}: {reason}; bodies stays absent",
                entry.object
            )));
        }
        if is_construction {
            losses.push(SolidEdgeLossCode::FeatureStoredBodyAssumed.note(format!(
                "construction body feature {:#x} is read as a stored base body from its \
                 CLSID_JMPartOwner kind-2 record",
                entry.object
            )));
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::features::{feature_id, Kind, Listed};
    use crate::psm::Cluster;
    use crate::test_support::{body_record, part_owner_bodies};
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
    use cadmpeg_ir::design::names::CodecName;
    use cadmpeg_ir::ids::BodyId;

    fn test_body(id: u32) -> BodyId {
        BodyId::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "model", "body"),
            id,
        )
    }

    fn base_ir(object: u32, kind: &str) -> CadIr {
        let mut ir = CadIr::empty();
        ir.design.features.push(Feature {
            id: feature_id(object),
            name: None,
            suppressed: Some(Dimension::Literal(false)),
            definition: FeatureDefinition {
                operation: FeatureOperation::native(
                    CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), kind).unwrap(),
                ),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
        });
        ir
    }

    fn with_owner<R>(owner_bytes: &[u8], f: impl FnOnce(&Cluster<'_>, &TypeTable) -> R) -> R {
        use crate::psm::SpaceMap;
        use crate::test_support::{cluster_and_map, type_table, Object};

        let objects = [Object {
            id: 50,
            form: 0,
            flags: 0,
            body: owner_bytes[8..].to_vec(),
        }];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(&["CLSID_JMPartOwner"], &[])).unwrap();
        f(&cluster, &types)
    }

    #[test]
    fn direct_edit_links_decoded_body_without_loss() {
        let owner = part_owner_bodies(1, &[body_record(1, 0x0c, 12, &[12], "")]);
        let body = test_body(1);
        let keys = BTreeMap::from([(1_u32, body.clone())]);
        let listed = [Listed {
            object: 12,
            kind: Kind::Function(Some(DIRECT_EDIT_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir = base_ir(12, DIRECT_EDIT_FUNCTION);
        let mut losses = Vec::new();
        with_owner(&owner, |cluster, types| {
            project(cluster, types, &listed, &keys, &mut ir, &mut losses);
        });
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features[0].unstated, None);
        match &ir.design.features[0].definition.operation {
            FeatureOperation::Stored {
                bodies,
                origin,
                native_options,
                ..
            } => {
                assert_eq!(bodies.as_ref(), Some(&vec![body]));
                assert_eq!(*origin, StoredOrigin::Base {});
                let key_opt =
                    CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "body-key").unwrap();
                assert_eq!(
                    native_options.get(&key_opt),
                    Some(&NativeOption::Integer(Dimension::Literal(1)))
                );
            }
            other => panic!("expected Stored, got {other:?}"),
        }
    }

    #[test]
    fn missing_decoded_body_keeps_key_and_charges_unread() {
        let owner = part_owner_bodies(1, &[body_record(1, 0x0c, 12, &[12], "")]);
        let listed = [Listed {
            object: 12,
            kind: Kind::Function(Some(DIRECT_EDIT_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir = base_ir(12, DIRECT_EDIT_FUNCTION);
        let mut losses = Vec::new();
        with_owner(&owner, |cluster, types| {
            project(
                cluster,
                types,
                &listed,
                &BTreeMap::new(),
                &mut ir,
                &mut losses,
            );
        });
        assert_eq!(ir.design.features[0].unstated, Some(Unstated::Members));
        assert!(matches!(
            ir.design.features[0].definition.operation,
            FeatureOperation::Stored { bodies: None, .. }
        ));
        assert!(losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.stored-body-unread"));
    }

    #[test]
    fn construction_body_feature_links_and_charges_assumed() {
        let mut rec = body_record(2, 0x8000_0024, 15, &[15], "");
        rec[16..20].copy_from_slice(&101_u32.to_le_bytes());
        let owner = part_owner_bodies(1, &[rec]);
        let body = test_body(101);
        let keys = BTreeMap::from([(101_u32, body.clone())]);
        let listed = [Listed {
            object: 15,
            kind: Kind::Construction(Some(BODY_FEATURE_FUNCTION.to_owned())),
            suppressed: None,
        }];
        let mut ir = base_ir(15, "CLSID_JMConstruction");
        let mut losses = Vec::new();
        with_owner(&owner, |cluster, types| {
            project(cluster, types, &listed, &keys, &mut ir, &mut losses);
        });
        assert!(matches!(
            &ir.design.features[0].definition.operation,
            FeatureOperation::Stored {
                bodies: Some(b),
                origin: StoredOrigin::Base {},
                ..
            } if b == &vec![body]
        ));
        assert!(losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.stored-body-assumed"));
    }

    #[test]
    fn direct_edit_with_later_feature_in_owner_record_omits_bodies_and_charges_unread() {
        let owner = part_owner_bodies(1, &[body_record(1, 0x0c, 12, &[12, 19], "")]);
        let body = test_body(1);
        let keys = BTreeMap::from([(1_u32, body)]);
        let listed = [Listed {
            object: 12,
            kind: Kind::Function(Some(DIRECT_EDIT_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir = base_ir(12, DIRECT_EDIT_FUNCTION);
        let mut losses = Vec::new();
        with_owner(&owner, |cluster, types| {
            project(cluster, types, &listed, &keys, &mut ir, &mut losses);
        });
        assert_eq!(ir.design.features[0].unstated, Some(Unstated::Members));
        assert!(matches!(
            &ir.design.features[0].definition.operation,
            FeatureOperation::Stored {
                bodies: None,
                origin: StoredOrigin::Base {},
                native_options,
                ..
            } if native_options.contains_key(
                &CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "body-key").unwrap()
            )
        ));
        assert!(losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.stored-body-unread"));
    }

    #[test]
    fn body_feature_with_absent_owner_record_charges_unread() {
        let owner = part_owner_bodies(1, &[body_record(1, 0x0c, 99, &[99], "")]);
        let listed = [Listed {
            object: 14,
            kind: Kind::Function(Some(BODY_FEATURE_FUNCTION.to_owned())),
            suppressed: Some(false),
        }];
        let mut ir = base_ir(14, BODY_FEATURE_FUNCTION);
        let mut losses = Vec::new();
        with_owner(&owner, |cluster, types| {
            project(
                cluster,
                types,
                &listed,
                &BTreeMap::new(),
                &mut ir,
                &mut losses,
            );
        });
        assert_eq!(ir.design.features[0].unstated, Some(Unstated::Members));
        assert!(losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.stored-body-unread"));
    }
}
