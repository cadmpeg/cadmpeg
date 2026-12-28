// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_f3d_native::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use cadmpeg_f3d_native::records::identity::ReferenceRun;

#[test]
fn unread_pins_keep_their_registered_entity_ids() {
    const STREAM: &str = "f3d:Design/MetaStream.dat";
    let records = Records {
        design_types: vec![SegmentType::try_new(
            format!("{STREAM}:design-type#0"),
            SegmentTypeData {
                byte_offset: 0,
                type_guid: PIN_TYPE_GUID.to_owned().try_into().unwrap(),
                type_guid_offset: 0,
                base_type_guid: BaseTypeGuid::Absent,
                version: 1,
                version_offset: 0,
                module: "Fusion".to_owned(),
                entities: ReferenceRun::unlocated(vec![900, 901]),
            },
        )
        .unwrap()],
        ..Default::default()
    };
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut losses = Vec::new();
    let native = pins(&mut ir, &records, &mut losses);
    assert_eq!(
        native.unread,
        BTreeMap::from([(
            String::new(),
            NamedRecords::from_iter([
                "f3d:Design/MetaStream.dat entity 900",
                "f3d:Design/MetaStream.dat entity 901",
            ]),
        )])
    );
    assert!(native.fixed.is_empty());
    assert!(losses.is_empty());
    let empty = pins(&mut ir, &Records::default(), &mut losses);
    assert!(empty.unread.is_empty());
}

#[test]
fn target_of_refuses_ambiguous_key_and_neutral_only_continuation() {
    use crate::tree::operand_keys::{KeyMode, OperandKeys};
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition};
    use cadmpeg_ir::provenance::ExternalDocument;

    const STREAM: &str = "f3d:Design/BulkStream.dat";
    let root_id = ProductDefinitionId::mint("f3d:model:def#root").unwrap();
    let sub_id = ProductDefinitionId::mint("f3d:model:def#sub").unwrap();
    let leaf_id = ProductDefinitionId::mint("f3d:model:def#leaf").unwrap();
    let occ_start = OccurrenceId::mint("f3d:model:occ#start").unwrap();
    let occ_a = OccurrenceId::mint("f3d:model:occ#alpha").unwrap();
    let occ_b = OccurrenceId::mint("f3d:model:occ#beta").unwrap();
    let mut root = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root.occurrences = vec![occ_start.clone()];
    let mut sub = ProductDefinition::new(sub_id.clone(), cadmpeg_ir::products::Storage::Embedded);
    sub.occurrences = vec![occ_a.clone(), occ_b.clone()];
    let leaf = ProductDefinition::new(leaf_id.clone(), cadmpeg_ir::products::Storage::Embedded);
    let defs = [root, sub, leaf];
    let carrier = |idx: u32, guid: &str| {
        DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
            id: format!("{STREAM}:component-occurrence#{idx}"),
            class_tag: "318".to_owned().try_into().unwrap(),
            record_index: idx,
            byte_offset: 0,
            component_record_index: 3,
            component_guid: "11111111-1111-4111-8111-111111111111"
                .to_owned()
                .try_into()
                .unwrap(),
            occurrence_guid: guid.to_owned().try_into().unwrap(),
            placement: DesignComponentOccurrencePlacement::Base,
            owner_entity: 4,
        })
        .unwrap()
    };
    let carriers = [
        carrier(1, "22222222-2222-4222-8222-000000000001"),
        carrier(2, "22222222-2222-4222-8222-00000000000A"),
        carrier(3, "22222222-2222-4222-8222-00000000000a"),
    ];
    let mut occs = [
        Occurrence::new(occ_start.clone(), sub_id.clone(), None),
        Occurrence::new(occ_a, leaf_id.clone(), None),
        Occurrence::new(occ_b, leaf_id, None),
    ];
    for (occ, c) in occs.iter_mut().zip(&carriers) {
        occ.native_ref = cadmpeg_ir::native::native_record_id(c.id.clone());
    }
    let keys = OperandKeys::new(&carriers, &[], &[]);
    let places = Places::new(&defs, &occs, &keys);
    let native = keys.index_with(
        KeyMode::NativeOnly,
        occs.iter()
            .enumerate()
            .filter_map(|(at, child)| Some((places.owner(&child.id)?, at, child))),
    );
    let paths = LocalOccurrencePaths::new(&carriers, &[], &defs, &occs, &[]);

    let dup_chain = vec![
        "22222222-2222-4222-8222-000000000001".to_owned(),
        "22222222-2222-4222-8222-00000000000A".to_owned(),
    ];
    assert!(Target::of(&paths, &places, &native, Some(&root_id), STREAM, &dup_chain).is_none());

    let neutral_chain = [
        "22222222-2222-4222-8222-000000000001".to_owned(),
        "alpha".to_owned(),
    ];
    let (named, ambiguous) = places.below_in(&native, &occs[0], &neutral_chain[1..]);
    assert!(named.is_empty());
    assert!(ambiguous.is_none());
}
