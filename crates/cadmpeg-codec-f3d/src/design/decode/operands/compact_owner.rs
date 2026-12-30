// SPDX-License-Identifier: Apache-2.0
//! Source namespaces selected by compact construction owner carriers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use crate::container::ContainerScan;
use crate::design::decode::meta::{
    metadata_for_bulk_stream, scan_design_primary_frames, DesignPrimaryFrame,
};
use crate::layout::{compact_owner_body_carrier as carrier, compact_owner_body_wrapper as wrapper};
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::{native_scope, native_stream};
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroup, DesignConstructionOperandIdentity,
};
use std::collections::HashMap;

fn typed(frame: &DesignPrimaryFrame<'_>, guid: &str, base: &str, version: u32) -> bool {
    let kind = frame.design_type;
    kind.is_registered_as((guid, version, "EntityTracking")) && kind.has_base(base)
}

fn suffix(
    bytes: &[u8],
    owner: &DesignPrimaryFrame<'_>,
    body: &DesignPrimaryFrame<'_>,
) -> Option<u64> {
    if owner.end.checked_sub(owner.start)? != wrapper::LEN
        || body.end.checked_sub(body.start)? != carrier::LEN
        || owner.end != body.start
        || owner.entity_id.checked_add(1)? != body.entity_id
        || !typed(
            owner,
            "CB4F4CC2-9D6F-48BA-9B1F-20C1992C9C9C",
            "5C069ACB-169F-4555-9792-815B4671DDA0",
            2,
        )
        || !typed(
            body,
            "90055C05-546C-4EE7-B3C9-3DD922AD0C9C",
            "70F5E801-1E8E-436E-8A09-36487F8A2859",
            0,
        )
        || bytes.get(
            owner.start.checked_add(wrapper::ZERO_PREFIX)?
                ..owner.start.checked_add(wrapper::REFERENCE_MARKER)?,
        )? != [0; 10]
        || bytes.get(owner.start.checked_add(wrapper::REFERENCE_MARKER)?) != Some(&1)
        || View::u64_le_at(
            bytes,
            owner.start.checked_add(wrapper::CARRIER_RECORD_INDEX)?,
        )? != body.entity_id
        || bytes.get(owner.start.checked_add(wrapper::ZERO_SUFFIX)?..owner.end)? != [0; 3]
        || bytes.get(
            body.start.checked_add(carrier::ZERO_PREFIX)?
                ..body.start.checked_add(carrier::BODY_SUFFIX)?,
        )? != [0; 10]
    {
        return None;
    }
    View::u64_le_at(bytes, body.start.checked_add(carrier::BODY_SUFFIX)?)
}

pub(crate) fn source_selectors(
    scan: &ContainerScan<'_>,
    groups: &[DesignConstructionOperandGroup],
    identities: &[DesignConstructionOperandIdentity],
    bindings: &[DesignBodyBinding],
) -> Result<HashMap<String, Vec<String>>, CodecError> {
    let mut groups_by_record = HashMap::<_, Vec<_>>::new();
    for group in groups {
        if let Some(stream) = native_stream(&group.id) {
            let key = (stream, group.record_index);
            groups_by_record.entry(key).or_default().push(group);
        }
    }
    let mut out = HashMap::<String, Vec<String>>::new();
    for entry in scan.entries.iter().filter(|entry| {
        scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
    }) {
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let stream = native_scope(&entry.name);
        let bytes = scan.entry_bytes(&entry.name)?;
        let frames = scan_design_primary_frames(scan, &entry.name, &meta)?;
        let mut frame_at = HashMap::new();
        for (index, frame) in frames.iter().enumerate() {
            if let Ok(start) = u64::try_from(frame.start) {
                frame_at.entry((frame.entity_id, start)).or_insert(index);
            }
        }
        for identity in identities
            .iter()
            .filter(|identity| native_stream(&identity.id) == Some(stream.as_str()))
        {
            let Some(&index) = frame_at.get(&(
                u64::from(identity.following_record_index()),
                identity.following_byte_offset(),
            )) else {
                continue;
            };
            let Some(owner) = frames.get(index) else {
                continue;
            };
            let Some(body) = index.checked_add(1_usize).and_then(|next| frames.get(next)) else {
                continue;
            };
            let Some(body_suffix) = suffix(bytes, owner, body) else {
                continue;
            };
            let named = groups_by_record.get(&(stream.as_str(), identity.group_record_index));
            for group in named.into_iter().flatten() {
                for binding in bindings.iter().filter(|binding| {
                    native_stream(binding.id()) == Some(stream.as_str())
                        && binding.entity_suffix == body_suffix
                }) {
                    if let Some(source) = binding.blob_name().strip_prefix("BREP.") {
                        out.entry(group.id.clone())
                            .or_default()
                            .push(source.to_owned());
                    }
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{source_selectors, suffix};
    use crate::design::decode::meta::DesignPrimaryFrame;
    use crate::design::test_support::design_type;
    use crate::test_support::streams_fixture::{
        design_metastream_with_records, generated_design_bulkstream, generated_design_types,
        GeneratedDesignMetastreamVariant,
    };
    use crate::test_support::zip_fixture::{
        f3d_with_smbh_and_instance_properties_and_design_with_metastream, with_scan,
    };
    use cadmpeg_f3d_native::records::entity_header::SegmentTypeData;
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use cadmpeg_f3d_native::records::topology::construction::{
        DesignConstructionOperandGroup, DesignConstructionOperandGroupDraft,
        DesignConstructionOperandGroupFrame, DesignConstructionOperandGroupFrameDraft,
        DesignConstructionOperandIdentity, DesignConstructionOperandIdentityDraft,
        DesignConstructionOperandRole,
    };

    const OWNER: (&str, &str) = (
        "CB4F4CC2-9D6F-48BA-9B1F-20C1992C9C9C",
        "5C069ACB-169F-4555-9792-815B4671DDA0",
    );
    const BODY: (&str, &str) = (
        "90055C05-546C-4EE7-B3C9-3DD922AD0C9C",
        "70F5E801-1E8E-436E-8A09-36487F8A2859",
    );

    #[test]
    fn a_wrapper_chain_that_ends_at_an_owner_binds_the_scope_to_the_history_of_its_body() {
        const GROUP: u32 = 7000;
        const SUFFIX: u64 = 1234;
        let mut types = generated_design_types(GeneratedDesignMetastreamVariant::Base);
        let owner_tag = (256 + types.len()).to_string();
        let body_tag = (257 + types.len()).to_string();
        types.push((OWNER.0, OWNER.1, 2, "EntityTracking", &[7040]));
        types.push((BODY.0, BODY.1, 0, "EntityTracking", &[7041]));
        let (mut bulk, mut primary) = generated_design_bulkstream();
        let owner_at = u64::try_from(bulk.len()).unwrap();
        primary.push((7040, owner_at));
        crate::test_support::indexed_header(
            &mut bulk,
            owner_tag.as_bytes().try_into().unwrap(),
            7040,
        );
        bulk.extend_from_slice(&[0; 10]);
        bulk.push(1);
        bulk.extend_from_slice(&7041_u64.to_le_bytes());
        bulk.extend_from_slice(&[0; 3]);
        primary.push((7041, u64::try_from(bulk.len()).unwrap()));
        crate::test_support::indexed_header(
            &mut bulk,
            body_tag.as_bytes().try_into().unwrap(),
            7041,
        );
        bulk.extend_from_slice(&[0; 10]);
        bulk.extend_from_slice(&SUFFIX.to_le_bytes());
        let archive = f3d_with_smbh_and_instance_properties_and_design_with_metastream(
            &crate::test_support::smbh_header_fixture::synthetic_smbh(),
            &[],
            &bulk,
            &design_metastream_with_records(&types, &primary),
        );
        with_scan(&archive, |scan| {
            let entry = scan
                .entries
                .iter()
                .find(|entry| {
                    scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
                })
                .unwrap();
            let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
            let group =
                DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
                    id: format!("{stream}:construction-group#90"),
                    scope_record_index: 80,
                    scope_reference_ordinal: 0,
                    record_index: GROUP,
                    byte_offset: 1000,
                    class_tag: "289".to_owned().try_into().unwrap(),
                    members: vec![cadmpeg_f3d_native::records::identity::Located {
                        value: 100,
                        offset: 1026,
                    }],
                    lost_edge_references: Vec::new(),
                    frame: DesignConstructionOperandGroupFrame::try_from(
                        DesignConstructionOperandGroupFrameDraft {
                            trailing_records: vec![cadmpeg_f3d_native::records::identity::Located {
                                value: 300,
                                offset: 1100,
                            }],
                            opaque_index: 100,
                            opaque_scalar: 0.5,
                            ..crate::test_support::operand_group_frame(1021, 1128)
                        },
                    )
                    .unwrap(),
                    operand_role: DesignConstructionOperandRole::Other(
                        cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole::PROFILE,
                    ),
                    role_offset: 1110,
                    paired_class_tag: "259".to_owned().try_into().unwrap(),
                    paired_byte_offset: 1200,
                })
                .unwrap();
            let identity = DesignConstructionOperandIdentity::try_new(
                DesignConstructionOperandIdentityDraft {
                    id: format!("{stream}:operand-identity#1000"),
                    group_record_index: GROUP,
                    wrappers: Vec::new(),
                    following_record_index: 7040,
                    following_byte_offset: owner_at,
                    following_class_tag: owner_tag.clone().try_into().unwrap(),
                    tracking_path: None,
                    persistent_identity: None,
                },
            )
            .unwrap();
            let binding = |suffix: u64, offset: u64, blob: &str| {
                cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                    "id": format!("{stream}:design-body-binding#{offset}"),
                    "stream": entry.name.clone(),
                    "pair_count": 1,
                    "pair_ordinal": 0,
                    "asm_body_key": 11,
                    "asm_body_key_offset": offset,
                    "entity_suffix": suffix,
                    "entity_suffix_offset": offset + 8,
                    "blob_name": blob,
                    "blob_name_offset": offset + 32,
                }))
                .unwrap()
            };
            let bindings = [
                binding(SUFFIX, 0, "BREP.owner.smbh"),
                binding(SUFFIX + 1, 100, "BREP.other.smbh"),
            ];
            let selected =
                source_selectors(scan, std::slice::from_ref(&group), &[identity], &bindings)
                    .unwrap();
            assert_eq!(
                selected,
                std::collections::HashMap::from([(
                    group.id.clone(),
                    vec!["owner.smbh".to_owned()]
                )])
            );

            let mut scope = DesignParameterScope::try_empty(
                &format!("{stream}:design-parameter-scope#80"),
                DesignFeatureKind::Fillet,
                80,
            )
            .unwrap();
            scope
                .try_edit(|draft| {
                    draft.previous_history_state_id = Some(7);
                    draft.layout_fixture_tail();
                })
                .unwrap();
            let operand = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "id": format!("{stream}:edge-identity#100"),
                "scope_record_index": 80,
                "group_record_index": GROUP,
                "group_member_ordinal": 0,
                "record_index": 100,
                "byte_offset": 0,
                "class_tag": "277",
                "compact_layout": true,
                "local_id": 1,
                "local_id_offset": 23,
                "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
                "asset_id_offset": 41,
                "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e",
                "context_id_offset": 117,
            }))
            .unwrap();
            let histories = ["owner", "other"].map(|blob| {
                crate::test_support::history::state_pair(
                    &format!("f3d:Breps.BlobParts/BREP.{blob}.smbh:asm-history#0"),
                    8,
                    7,
                )
            });
            let mut draft = crate::history::scope_histories::HistoryDraft::default();
            let bound = crate::history::compact_lineage::bind(
                crate::history::compact_lineage::Inputs {
                    scopes: std::slice::from_ref(&scope),
                    groups: std::slice::from_ref(&group),
                    identities: &[],
                    operands: &[operand],
                    recipes: &[],
                    owners: &selected,
                    histories: &histories,
                    primary_brep: None,
                },
                &mut draft,
            );
            assert_eq!(draft.of(&scope.id), Some(histories[0].id.as_str()));
            assert_eq!(bound.into_iter().collect::<Vec<_>>(), [scope.id.clone()]);
        });
    }

    fn kind(guid: &str, base: &str, version: u32) -> SegmentTypeData {
        design_type(guid, Some(base), version, "EntityTracking", Vec::new())
    }

    #[test]
    fn compact_owner_body_requires_adjacent_typed_frames_and_matching_reference() {
        fn body(kind: &SegmentTypeData) -> DesignPrimaryFrame<'_> {
            DesignPrimaryFrame {
                entity_id: 41,
                class_tag: "531".to_owned().try_into().unwrap(),
                start: 33,
                member_end: 62,
                end: 62,
                design_type: kind,
            }
        }
        let owner_type = kind(OWNER.0, OWNER.1, 2);
        let mut body_type = kind(BODY.0, BODY.1, 0);
        let owner = DesignPrimaryFrame {
            entity_id: 40,
            class_tag: "264".to_owned().try_into().unwrap(),
            start: 0,
            member_end: 33,
            end: 33,
            design_type: &owner_type,
        };
        let mut bytes = vec![0; 62];
        bytes[21] = 1;
        bytes[22..30].copy_from_slice(&41u64.to_le_bytes());
        bytes[54..62].copy_from_slice(&1234u64.to_le_bytes());
        assert_eq!(suffix(&bytes, &owner, &body(&body_type)), Some(1234));
        bytes[22..30].copy_from_slice(&42u64.to_le_bytes());
        assert_eq!(suffix(&bytes, &owner, &body(&body_type)), None);
        bytes[22..30].copy_from_slice(&41u64.to_le_bytes());
        bytes[53] = 1;
        assert_eq!(suffix(&bytes, &owner, &body(&body_type)), None);
        bytes[53] = 0;
        body_type.version = 2;
        assert_eq!(suffix(&bytes, &owner, &body(&body_type)), None);
        body_type.version = 0;
        body_type.module = "Fusion".into();
        assert_eq!(suffix(&bytes, &owner, &body(&body_type)), None);
        body_type.module = "EntityTracking".into();
        let mut separated = body(&body_type);
        separated.start += 1;
        separated.end += 1;
        assert_eq!(suffix(&bytes, &owner, &separated), None);
    }
}
