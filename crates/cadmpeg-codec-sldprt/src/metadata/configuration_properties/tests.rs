// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::metadata::saved_properties::tests::{
    i4_value, summary_and_user_stream, text_value, typed_value, UTF8, VT_BOOL,
};
use crate::metadata::tests::appended;
use crate::test_support::container::outer_header;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_test_support::ids::mint;

fn xml(records: &str) -> String {
    format!(
        r#"<ConfigProperties xmlns="http://www.solidworks.com/config-properties" xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><propertySection xmlns="" fmtid="{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}">{records}</propertySection></ConfigProperties>"#
    )
}

fn facts(members: &[(&str, &[u8])]) -> (Vec<SourceAttribute>, Annotations, Vec<LossNote>) {
    appended(members, append)
}

const RECORD: &str = r#"<property name="Designer" pid="3" IsEquation="False"><v:lpstr>Merlin</v:lpstr><FPVals><v:lpstr>unproved cached value</v:lpstr></FPVals></property><propertyNameDictionaryElement name="Designer" pid="3"/>"#;
const MEMBER: &str = "docProps/Config-3-Properties.xml";

#[test]
fn member_scoped_literal_fact_does_not_invent_a_configuration_name_or_cached_value() {
    let source = xml(RECORD);
    let (rows, notes, losses) = facts(&[(MEMBER, source.as_bytes())]);
    assert!(losses.is_empty());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].target, AttributeTarget::Document.into());
    assert_eq!(rows[0].name, CARRIER_FACT);
    assert_eq!(
        rows[0].values,
        vec![
            Some(AttributeValue::String(MEMBER.into())),
            Some(AttributeValue::Integer(3)),
            Some(AttributeValue::String(USER_DEFINED_FMTID.into())),
            Some(AttributeValue::Integer(3)),
            Some(AttributeValue::String("Designer".into())),
            Some(AttributeValue::String("lpstr".into())),
            Some(AttributeValue::String("Merlin".into())),
        ]
    );
    assert_eq!(notes.provenance[rows[0].id.as_str()].stream(), MEMBER);
}

#[test]
fn identical_pids_in_distinct_namespaces_are_separate_carrier_facts() {
    let source = xml(RECORD);
    let (rows, _, losses) = facts(&[
        (MEMBER, source.as_bytes()),
        ("docProps/Config-7-Properties.xml", source.as_bytes()),
    ]);
    assert!(losses.is_empty());
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].id, rows[1].id);
    assert_eq!(rows[0].values[1], Some(AttributeValue::Integer(3)));
    assert_eq!(rows[1].values[1], Some(AttributeValue::Integer(7)));
}

#[test]
fn blank_empty_null_and_missing_remain_distinct() {
    let source = xml(
        r#"<property name="Blank" pid="2" IsEquation="False"><v:lpstr/></property><property name="Empty" pid="3" IsEquation="False"><v:empty/></property><property name="Null" pid="4" IsEquation="False"><v:null/></property><property name="Missing" pid="5" IsEquation="False"/>"#,
    );
    let (rows, _, losses) = facts(&[(MEMBER, source.as_bytes())]);
    assert_eq!(rows.len(), 3);
    let find = |name: &str| {
        rows.iter()
            .find(|row| row.values[4] == Some(AttributeValue::String(name.into())))
            .unwrap()
    };
    assert_eq!(find("Blank").values.len(), 7);
    assert_eq!(
        find("Blank").values[6],
        Some(AttributeValue::String(String::new()))
    );
    assert_eq!(find("Empty").values.len(), 6);
    assert_eq!(find("Null").values.len(), 6);
    assert_ne!(find("Empty").values[5], find("Null").values[5]);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "metadata.configuration-property-value-unsupported"
    );
}

#[test]
fn physical_member_and_root_property_set_must_match() {
    let source = xml(RECORD);
    for name in [
        "Config-3-Properties.xml",
        "nested/docProps/Config-3-Properties.xml",
        "docProps/Config-03-Properties.xml",
        "docProps/Config-+3-Properties.xml",
        "docProps/Config-3-Properties.xml.extra",
    ] {
        let (rows, _, losses) = facts(&[(name, source.as_bytes())]);
        assert!(rows.is_empty());
        assert!(losses.is_empty());
    }
    for wrong in [
        source.replace("config-properties", "other-properties"),
        source.replace(USER_DEFINED_FMTID, "00000000-0000-0000-0000-000000000000"),
        source.replace("ConfigProperties", "Properties"),
    ] {
        let (rows, _, losses) = facts(&[(MEMBER, wrong.as_bytes())]);
        assert!(rows.is_empty());
        assert_eq!(losses.len(), 1);
    }
}

#[test]
fn duplicate_owners_and_conflicting_record_identities_do_not_choose_a_value() {
    let source = xml(RECORD);
    let (rows, _, losses) = facts(&[(MEMBER, source.as_bytes()), (MEMBER, source.as_bytes())]);
    assert!(rows.is_empty());
    assert_eq!(losses.len(), 1);
    for (records, refused) in [
        (format!("{RECORD}{RECORD}"), 1),
        (
            format!("{RECORD}{}", RECORD.replace("Designer", "Other")),
            2,
        ),
        (
            format!("{RECORD}{}", RECORD.replace("pid=\"3\"", "pid=\"4\"")),
            1,
        ),
        (
            format!("{RECORD}<property name=\"\" pid=\"3\"><v:lpstr>shadow</v:lpstr></property>"),
            1,
        ),
        (
            RECORD.replace(
                "propertyNameDictionaryElement name=\"Designer\" pid=\"3\"",
                "propertyNameDictionaryElement name=\"Designer\" pid=\"4\"",
            ),
            1,
        ),
    ] {
        let source = xml(&format!(
            r#"{records}<property name="Finish" pid="9"><v:lpstr>Anodized</v:lpstr></property>"#
        ));
        let (rows, _, losses) = facts(&[(MEMBER, source.as_bytes())]);
        assert_eq!(
            rows.iter().map(|row| &row.values[4]).collect::<Vec<_>>(),
            [&Some(AttributeValue::String("Finish".into()))]
        );
        assert_eq!(losses.len(), refused);
        assert!(losses.iter().all(
            |loss| loss.code.local_code() == "metadata.configuration-property-alias-ambiguous"
        ));
    }
}

#[test]
fn a_property_without_an_equation_attribute_transfers_its_literal() {
    let source = xml(&RECORD.replace(" IsEquation=\"False\"", ""));
    let (rows, _, losses) = facts(&[(MEMBER, source.as_bytes())]);
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].values.last(),
        Some(&Some(AttributeValue::String("Merlin".into())))
    );
    assert!(losses.is_empty());
}

#[test]
fn equations_nested_values_and_unsupported_scalars_stay_opaque() {
    for record in [
        RECORD.replace("IsEquation=\"False\"", "IsEquation=\"True\""),
        RECORD.replace("<v:lpstr>Merlin</v:lpstr>", "<v:cy>37.5</v:cy>"),
        RECORD.replace(
            "<v:lpstr>Merlin</v:lpstr>",
            "<v:lpstr><v:lpstr>Merlin</v:lpstr></v:lpstr>",
        ),
        RECORD.replace(
            "<v:lpstr>Merlin</v:lpstr>",
            "<v:lpstr>Merlin</v:lpstr><v:lpstr>Morgan</v:lpstr>",
        ),
    ] {
        let source = xml(&record);
        let (rows, _, losses) = facts(&[(MEMBER, source.as_bytes())]);
        assert!(rows.is_empty());
        assert_eq!(losses.len(), 1);
    }
}

#[test]
fn saved_scalar_children_transfer_their_stored_type_and_value() {
    let source = xml(
        r#"<property name="Count" pid="3" IsEquation="False"><v:i4>37</v:i4></property><property name="Short" pid="4" IsEquation="False"><v:i2>-4</v:i2></property><property name="Flag" pid="5" IsEquation="False"><v:bool>No</v:bool></property><property name="Spaced" pid="6" IsEquation="False"><v:lpstr xml:space="preserve">  a b </v:lpstr></property><property name="Mass" pid="7" IsEquation="False"><v:r8>37.5</v:r8></property>"#,
    );
    let (rows, _, losses) = facts(&[(MEMBER, source.as_bytes())]);
    assert!(losses.is_empty());
    assert_eq!(rows.len(), 5);
    let find = |name: &str| {
        rows.iter()
            .find(|row| row.values[4] == Some(AttributeValue::String(name.into())))
            .unwrap()
    };
    for (name, kind, value) in [
        ("Mass", "r8", AttributeValue::float(37.5).unwrap()),
        ("Count", "i4", AttributeValue::Integer(37)),
        ("Short", "i2", AttributeValue::Integer(-4)),
        ("Flag", "bool", AttributeValue::Boolean(false)),
        ("Spaced", "lpstr", AttributeValue::String("  a b ".into())),
    ] {
        assert_eq!(
            find(name).values[5],
            Some(AttributeValue::String(kind.into()))
        );
        assert_eq!(find(name).values[6], Some(value));
    }
}

#[test]
fn saved_compound_integers_and_booleans_transfer_their_stored_scalars() {
    let (rows, _, losses) = compound_facts(
        &["Config-2-Properties"],
        &summary_and_user_stream(
            &[
                (3, i4_value(37)),
                (4, typed_value(VT_BOOL, &(-1i16).to_le_bytes())),
            ],
            &[(3, "Count"), (4, "Flag")],
        ),
    );
    assert!(losses.is_empty());
    let find = |name: &str| {
        rows.iter()
            .find(|row| row.values[4] == Some(AttributeValue::String(name.into())))
            .unwrap()
    };
    assert_eq!(
        find("Count").values[5],
        Some(AttributeValue::String("i4".into()))
    );
    assert_eq!(find("Count").values[6], Some(AttributeValue::Integer(37)));
    assert_eq!(
        find("Flag").values[5],
        Some(AttributeValue::String("bool".into()))
    );
    assert_eq!(find("Flag").values[6], Some(AttributeValue::Boolean(true)));
}

#[test]
fn empty_codepage_only_namespace_is_not_a_missing_property() {
    let source = xml(
        r#"<property name="" pid="1"><v:i2>65001</v:i2></property><propertyNameDictionaryElement name="" pid="0"/>"#,
    );
    let (rows, _, losses) = facts(&[(MEMBER, source.as_bytes())]);
    assert!(rows.is_empty());
    assert!(losses.is_empty());
}

fn compound_payload() -> Vec<u8> {
    summary_and_user_stream(
        &[
            (3, text_value("stored", UTF8)),
            (4, text_value("", UTF8)),
            (5, text_value("stale", UTF8)),
            (0x0100_0005, text_value("formula", UTF8)),
        ],
        &[(3, "Designer"), (4, "Blank"), (5, "Mass")],
    )
}

/// Adds to `scan` the root compound streams `names`, each of which holds
/// `payload`.
fn push_streams(scan: &mut ContainerScan<'_>, names: &[&str], payload: &[u8]) {
    for (i, name) in names.iter().enumerate() {
        scan.compound_streams
            .push(crate::container::CompoundStream {
                path: cadmpeg_ir::StreamName::try_from((*name).to_owned()).unwrap(),
                directory_id: u32::try_from(19 + i).unwrap(),
                start_sector: 0,
                payload: payload.to_vec(),
                decoded_payload: None,
                ps_streams: Vec::new(),
                ps_probe_capped: false,
                count_mismatch: None,
            });
    }
}

fn compound_facts(
    names: &[&str],
    payload: &[u8],
) -> (Vec<SourceAttribute>, Annotations, Vec<LossNote>) {
    let bytes = outer_header();
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
    let mut scan = crate::container::scan(&ctx, root).unwrap();
    push_streams(&mut scan, names, payload);
    let (mut rows, mut notes, mut losses) = (Vec::new(), Annotations::default(), Vec::new());
    let mut given_up = Vec::new();
    append(
        &ctx,
        &scan,
        &mut rows,
        &mut notes,
        &mut losses,
        &mut given_up,
    )
    .unwrap();
    losses.extend(given_up.iter().map(GivenUpPart::loss));
    (rows, notes, losses)
}

#[test]
fn legacy_compound_saved_strings_keep_physical_namespaces_and_withhold_formula_bases() {
    let (rows, notes, losses) = compound_facts(
        &["Config-7-Properties", "Config-9-Properties"],
        &compound_payload(),
    );
    assert_eq!(rows.len(), 4);
    for row in &rows {
        assert_eq!(row.target, AttributeTarget::Document.into());
        assert_eq!(row.name, CARRIER_FACT);
        assert_ne!(row.values[4], Some(AttributeValue::String("Mass".into())));
        assert_eq!(
            row.values[2],
            Some(AttributeValue::String(USER_DEFINED_FMTID.into()))
        );
        assert_eq!(row.values[5], Some(AttributeValue::String("lpstr".into())));
        let member = if row.values[1] == Some(AttributeValue::Integer(7)) {
            "Config-7-Properties"
        } else {
            "Config-9-Properties"
        };
        assert_eq!(row.values[0], Some(AttributeValue::String(member.into())));
        assert_eq!(notes.provenance[row.id.as_str()].stream(), member);
    }
    assert_eq!(
        rows.iter()
            .filter(|row| row.values[6] == Some(AttributeValue::String(String::new())))
            .count(),
        2
    );
    assert_eq!(losses.len(), 2);
    assert!(losses
        .iter()
        .all(|loss| loss.code.local_code() == "metadata.configuration-property-value-unsupported"));
}

#[test]
fn legacy_compound_carriers_require_exact_root_names_and_complete_two_set_identity() {
    let payload = compound_payload();
    for name in [
        "nested/Config-7-Properties",
        "Config-07-Properties",
        "docProps/Config-7-Properties.xml",
        "Config-+7-Properties",
        "Config-7-Properties.extra",
    ] {
        let (rows, _, losses) = compound_facts(&[name], &payload);
        assert!(rows.is_empty());
        assert!(losses.is_empty());
    }
    for (at, byte) in [(24, 1), (28, 5), (48, 2), (64, 0)] {
        let mut malformed = payload.clone();
        malformed[at] = byte;
        let (rows, _, losses) = compound_facts(&["Config-7-Properties"], &malformed);
        assert!(rows.is_empty());
        assert_eq!(losses.len(), 1);
    }
    let (rows, _, losses) =
        compound_facts(&["Config-7-Properties", "Config-7-Properties"], &payload);
    assert!(rows.is_empty());
    assert_eq!(losses.len(), 1);
}

#[test]
fn legacy_compound_identifier_collisions_do_not_admit_an_earlier_good_value() {
    let mut payload = compound_payload();
    let set = usize::try_from(u32::from_le_bytes(payload[64..68].try_into().unwrap())).unwrap();
    payload[set + 24..set + 28].copy_from_slice(&3u32.to_le_bytes());
    let (rows, _, losses) = compound_facts(&["Config-7-Properties"], &payload);
    assert!(rows.is_empty());
    let mut codes = losses
        .iter()
        .map(|loss| loss.code.local_code())
        .collect::<Vec<_>>();
    codes.sort_unstable();
    assert_eq!(
        codes,
        [
            "metadata.configuration-property-alias-ambiguous",
            "metadata.configuration-property-value-unsupported",
            "metadata.configuration-property-value-unsupported",
        ]
    );
}

#[test]
fn two_names_of_one_identifier_state_its_value_under_distinct_ids() {
    let (rows, _, losses) = compound_facts(
        &["Config-2-Properties"],
        &summary_and_user_stream(&[(3, i4_value(37))], &[(3, "Count"), (3, "Anzahl")]),
    );
    assert!(losses.is_empty());
    assert_eq!(
        rows.iter()
            .map(|row| (row.values[4].clone(), row.values[6].clone()))
            .collect::<Vec<_>>(),
        ["Anzahl", "Count"].map(|name| (
            Some(AttributeValue::String(name.into())),
            Some(AttributeValue::Integer(37))
        ))
    );
    assert_ne!(rows[0].id, rows[1].id);
}

#[test]
fn a_utf16_carrier_states_the_properties_of_the_utf8_one() {
    let source = xml(RECORD);
    let mut encoded = vec![0xff, 0xfe];
    encoded.extend(source.encode_utf16().flat_map(u16::to_le_bytes));
    let (expected, ..) = facts(&[(MEMBER, source.as_bytes())]);
    let (rows, _, losses) = facts(&[(MEMBER, &encoded)]);
    assert!(losses.is_empty());
    assert_eq!(rows, expected);
}

/// A history of configurations with the names and stated `id`s `stated`.
fn history(stated: &[(&str, Option<&str>)]) -> FeatureHistory {
    let configurations = stated
        .iter()
        .enumerate()
        .map(|(ordinal, (name, id))| {
            cadmpeg_core::json!({
                "id": format!("sldprt:history:configuration#0:{ordinal}"),
                "parent": "sldprt:history:feature-history#0",
                "ordinal": ordinal,
                "name": name,
                "properties": id.map_or_else(
                    || cadmpeg_core::json!({}),
                    |id| cadmpeg_core::json!({ "id": id }),
                ),
            })
        })
        .collect::<Vec<_>>();
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": "sldprt:history:feature-history#0",
        "configurations": configurations,
    }))
    .unwrap()
}

/// The carrier index and the configuration record of each owner that `scan`
/// and `history` give.
fn owner_records(scan: &ContainerScan<'_>, history: FeatureHistory) -> Vec<(u32, String)> {
    owners(scan, &[history])
        .unwrap()
        .into_iter()
        .map(|(index, id)| (index, id.as_str().rsplit(':').next().unwrap().to_owned()))
        .collect()
}

fn scan_of(members: &[&str]) -> Vec<u8> {
    let mut source = outer_header();
    for member in members {
        source.extend(crate::test_support::container::make_block(
            0x43,
            member,
            xml(RECORD).as_bytes(),
        ));
    }
    source
}

#[test]
fn the_configuration_with_the_canonical_id_owns_the_carrier() {
    let source = scan_of(&[MEMBER, "docProps/Config-7-Properties.xml"]);
    let scan = crate::test_support::container::scan(&source);
    for (stated, expected) in [
        (
            vec![("First", Some("7")), ("Second", Some("3"))],
            vec![(3, "1"), (7, "0")],
        ),
        (vec![("First", Some("03")), ("Second", Some("8"))], vec![]),
        (vec![("First", Some("3")), ("Second", Some("3"))], vec![]),
        (vec![("First", None)], vec![]),
    ] {
        let expected = expected
            .into_iter()
            .map(|(index, record): (u32, &str)| (index, record.to_owned()))
            .collect::<Vec<_>>();
        assert_eq!(
            owner_records(&scan, history(&stated)),
            expected,
            "{stated:?}"
        );
    }
}

#[test]
fn a_manifest_that_names_another_configuration_leaves_the_carrier_unowned() {
    let manifest = |name: &str| {
        format!(
            r#"<swSolidWorks><swModel id="1" swConfigurationName="{name}" swConfigurationId="3"/><swConfiguration swName="{name}" swID="3" swModelRef="1"/></swSolidWorks>"#
        )
    };
    for (name, expected) in [("First", vec![(3, "0".to_owned())]), ("Other", vec![])] {
        let mut source = scan_of(&[MEMBER]);
        source.extend(crate::test_support::container::make_block(
            0x44,
            "swXmlContents/Features",
            manifest(name).as_bytes(),
        ));
        let scan = crate::test_support::container::scan(&source);
        assert!(crate::container::has_manifest_configuration_rows(&scan));
        assert_eq!(
            owner_records(&scan, history(&[("First", Some("3"))])),
            expected,
            "{name}"
        );
    }
}

#[test]
fn the_sole_configuration_without_an_id_owns_the_sole_compound_carrier() {
    let bytes = outer_header();
    let payload = compound_payload();
    for (names, stated, expected) in [
        (
            &["Config-0-Properties"][..],
            &[("Default", None)][..],
            vec![(0, "0".to_owned())],
        ),
        (&["Config-1-Properties"], &[("Default", None)], vec![]),
        (
            &["Config-0-Properties", "Config-1-Properties"],
            &[("Default", None)],
            vec![],
        ),
        (
            &["Config-0-Properties"],
            &[("Default", None), ("Other", None)],
            vec![],
        ),
    ] {
        let mut scan = crate::test_support::container::scan(&bytes);
        push_streams(&mut scan, names, &payload);
        assert_eq!(owner_records(&scan, history(stated)), expected, "{names:?}");
    }
}

#[test]
fn a_bound_property_has_its_own_name_and_value_on_its_configuration() {
    let source = xml(
        r#"<property name="Designer" pid="3"><v:lpstr>Ada</v:lpstr></property><property name="Empty" pid="4"><v:empty/></property>"#,
    );
    let (facts, ..) = facts(&[(MEMBER, source.as_bytes())]);
    let mut rows = facts.clone();
    let configuration = mint::<ConfigurationId>("sldprt:model:configuration#0:0");
    bind(&mut rows, &BTreeMap::from([(7, configuration.clone())]));
    assert_eq!(rows, facts);
    bind(&mut rows, &BTreeMap::from([(3, configuration.clone())]));
    let stated = rows
        .iter()
        .map(|row| (row.name.as_str(), row.values.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        stated,
        [
            ("Designer", vec![Some(AttributeValue::String("Ada".into()))]),
            ("Empty", vec![]),
        ]
    );
    for (row, fact) in rows.iter().zip(&facts) {
        assert_eq!(row.id, fact.id);
        assert_eq!(
            row.target,
            AttributeTarget::Configuration(configuration.clone()).into()
        );
    }
}
