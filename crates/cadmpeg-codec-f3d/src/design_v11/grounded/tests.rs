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

const STREAM: &str = "f3d:Design/BulkStream.dat";

fn carrier(
    idx: u32,
    guid: &str,
) -> cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence {
    use cadmpeg_f3d_native::records::feature::assembly_features::{
        DesignComponentOccurrence, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement,
    };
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
}

#[test]
fn a_path_continues_with_native_steps_only_after_an_inserted_occurrence() {
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
    use cadmpeg_ir::ExternalDocument;
    const OUTER: &str = "22222222-2222-4222-8222-000000000001";
    const INNER: &str = "22222222-2222-4222-8222-000000000002";
    const INSERTED: &str = "22222222-2222-4222-8222-000000000003";
    const UNKNOWN: &str = "22222222-2222-4222-8222-000000000009";
    let definition =
        |name: &str| ProductDefinitionId::mint(format!("f3d:model:def#{name}")).unwrap();
    let id = |name: &str| OccurrenceId::mint(format!("f3d:model:occ#{name}")).unwrap();
    let mut root = ProductDefinition::root(definition("root"), ExternalDocument::default());
    root.occurrences = vec![id("outer"), id("inserted")];
    let mut sub = ProductDefinition::new(definition("sub"), Storage::Embedded);
    sub.occurrences = vec![id("inner")];
    let leaf = ProductDefinition::new(definition("leaf"), Storage::Embedded);
    let part = ProductDefinition::new(definition("part"), Storage::Embedded);
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#100"),
        DesignFeatureKind::ComponentInsert,
        9,
    )
    .unwrap();
    if let DesignScopePayloadMut::ComponentInsert(slot) = scope.payload_mut() {
        slot.unresolved_placement = Some(
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "occurrence_identity": 17, "matrix": null, "carrier_record_index": 7,
                "occurrence_key": {"value": INSERTED, "offset": 40}
            }))
            .unwrap(),
        );
    }
    let carriers = vec![carrier(1, OUTER), carrier(2, INNER)];
    let mut occurrences = [
        Occurrence::new(id("outer"), definition("sub"), None),
        Occurrence::new(id("inner"), definition("leaf"), None),
        Occurrence::new(id("inserted"), definition("part"), None),
    ];
    let natives = [&carriers[0].id, &carriers[1].id, &scope.id];
    for (occurrence, native) in occurrences.iter_mut().zip(natives) {
        occurrence.native_ref = cadmpeg_ir::native::native_record_id(native.clone());
    }
    let records = Records {
        design_component_occurrences: carriers,
        design_parameter_scopes: vec![scope],
        ..Default::default()
    };
    let definitions = [root, sub, leaf, part];
    let targets = Targets::new(&definitions, &occurrences, &records);
    let steps = |component: &str, keys: &[&str]| {
        let keys = keys.iter().map(|key| (*key).to_owned()).collect::<Vec<_>>();
        let path = targets.path(&definition(component), STREAM, &keys)?;
        Some(
            path.0
                .iter()
                .map(|step| step.occurrence.occurrence_id().cloned())
                .collect::<Vec<_>>(),
        )
    };
    let nested = Some(vec![Some(id("outer")), Some(id("inner"))]);
    assert_eq!(steps("root", &[OUTER]), Some(vec![Some(id("outer"))]));
    assert_eq!(steps("root", &[OUTER, INNER]), nested);
    assert_eq!(steps("root", &[INNER]), nested);
    assert_eq!(steps("sub", &[INNER]), Some(vec![Some(id("inner"))]));
    assert_eq!(steps("leaf", &[OUTER]), None);
    assert_eq!(steps("root", &[OUTER, UNKNOWN]), None);
    assert_eq!(steps("root", &[UNKNOWN]), None);
    assert_eq!(
        steps("root", &[INSERTED, UNKNOWN]),
        Some(vec![Some(id("inserted")), None])
    );
}

#[test]
fn target_of_refuses_ambiguous_key_and_neutral_only_continuation() {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition};
    use cadmpeg_ir::ExternalDocument;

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
    let records = Records {
        design_component_occurrences: carriers.to_vec(),
        ..Default::default()
    };
    let targets = Targets::new(&defs, &occs, &records);

    let dup_chain = vec![
        "22222222-2222-4222-8222-000000000001".to_owned(),
        "22222222-2222-4222-8222-00000000000A".to_owned(),
    ];
    assert!(targets.target(Some(&root_id), STREAM, &dup_chain).is_none());

    let neutral_chain = [
        "22222222-2222-4222-8222-000000000001".to_owned(),
        "alpha".to_owned(),
    ];
    let (named, ambiguous) =
        targets
            .places
            .below_in(&targets.native, &occs[0], &neutral_chain[1..]);
    assert!(named.is_empty());
    assert!(ambiguous.is_none());
}
