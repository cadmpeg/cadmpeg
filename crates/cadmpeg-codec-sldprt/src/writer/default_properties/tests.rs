// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AttributeId, UnknownId};
use cadmpeg_ir::Annotations;

use super::{carrier_scan, Held, PropertyReads};

/// Each saved-property attribute of `ir` that the write does not write as
/// `ir` states it, against the carriers among `records`.
fn unwritten(
    ir: &CadIr,
    records: &[crate::SourceRecord<'_>],
    notes: &Annotations,
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
) -> Result<std::collections::BTreeMap<String, Held>, cadmpeg_core::CodecError> {
    super::unwritten(
        ir,
        &PropertyReads::default().read(records, notes, None, ctx)?,
        &[],
    )
}

const DEFAULT: &str = "docProps/ISolidWorksInformation.xml";
const DEFAULT_XML: &[u8] = br#"<p:Properties xmlns:p="http://schemas.openxmlformats.org/officeDocument/2006/SolidworksInformation-properties" xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes" SW_UnitsLinear="0"><propertySection fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}"><property pid="2" name="Designer"><v:lpstr>Merlin</v:lpstr></property><property pid="3" name="Mass"><v:r8>-0.0</v:r8></property></propertySection></p:Properties>"#;
const CONFIGURATION: &str = "docProps/Config-3-Properties.xml";
const CONFIGURATION_XML: &[u8] = br#"<ConfigProperties xmlns="http://www.solidworks.com/config-properties" xmlns:v="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><propertySection xmlns="" fmtid="{D5CDD505-2E9C-101B-9397-08002B2CF9AE}"><property name="Finish" pid="3" IsEquation="False"><v:lpstr>Anodized</v:lpstr></property><propertyNameDictionaryElement name="Finish" pid="3"/></propertySection></ConfigProperties>"#;

/// One retained record of `id` with `data`, and its provenance in `stream`.
fn record(
    notes: &mut Annotations,
    id: &str,
    stream: &str,
    data: Option<&'static [u8]>,
) -> crate::SourceRecord<'static> {
    crate::annotations::note(
        notes,
        cadmpeg_ir::ids::Identity::new(id).expect("identity grammar"),
        &cadmpeg_ir::StreamName::try_from(stream.to_owned()).unwrap(),
        0,
        "xml",
        cadmpeg_ir::Exactness::ByteExact,
    )
    .unwrap();
    crate::SourceRecord {
        id: UnknownId::mint(id).unwrap(),
        data,
    }
}

/// The saved-property rows a decode of `records` states.
fn decoded(records: &[crate::SourceRecord<'_>], notes: &Annotations) -> CadIr {
    let scan = carrier_scan(records, notes);
    let mut ir = CadIr::empty();
    ir.model.attributes = crate::metadata::saved_property_rows(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &scan,
    )
    .unwrap();
    ir
}

fn property(id: &str, name: &str, value: AttributeValue) -> SourceAttribute {
    SourceAttribute {
        id: AttributeId::mint(id).unwrap(),
        target: AttributeTarget::Document.into(),
        name: name.into(),
        values: vec![Some(value)],
    }
}

/// The output holds each property of an emitted carrier as stored: an
/// unedited one is written, an edited or removed one is charged as kept,
/// and an added one, or one whose carrier has no bytes, as written nowhere.
#[test]
fn each_property_is_charged_by_the_carrier_bytes_the_write_emits() {
    let mut notes = Annotations::default();
    let records = [
        record(
            &mut notes,
            "sldprt:file:block#40",
            DEFAULT,
            Some(DEFAULT_XML),
        ),
        record(
            &mut notes,
            "sldprt:file:block#41",
            CONFIGURATION,
            Some(CONFIGURATION_XML),
        ),
    ];
    let source = decoded(&records, &notes);
    let id = |name: &str| {
        source
            .model
            .attributes
            .iter()
            .find(|row| row.name == name)
            .unwrap()
            .id
            .as_str()
            .to_owned()
    };
    assert_eq!(source.model.attributes.len(), 4);
    assert!(unwritten(
        &source,
        &records,
        &notes,
        &cadmpeg_core::decode::test_support::service_decode_context()
    )
    .unwrap()
    .is_empty());
    let mut read_back = source.clone();
    for row in &mut read_back.model.attributes {
        if row.name == "Mass" {
            assert!(matches!(
                row.values.as_slice(),
                [Some(AttributeValue::Float(stored))] if stored.get().is_sign_negative()
            ));
            row.values = vec![Some(AttributeValue::float(0.0).unwrap())];
        }
    }
    assert!(unwritten(
        &read_back,
        &records,
        &notes,
        &cadmpeg_core::decode::test_support::service_decode_context()
    )
    .unwrap()
    .is_empty());

    let mut edited = source.clone();
    for row in &mut edited.model.attributes {
        if row.name == "Designer" {
            row.values = vec![Some(AttributeValue::String("edited".into()))];
        }
    }
    edited.model.attributes.retain(|row| row.name != "Mass");
    let added = "sldprt:metadata:default_property#40:9:Added";
    edited
        .model
        .attributes
        .push(property(added, "Added", AttributeValue::Integer(1)));
    let mut expected = vec![
        (id("Designer"), Held::Source),
        (id("Mass"), Held::Source),
        (added.to_owned(), Held::Nothing),
    ];
    expected.sort();
    assert_eq!(
        unwritten(
            &edited,
            &records,
            &notes,
            &cadmpeg_core::decode::test_support::service_decode_context()
        )
        .unwrap()
        .into_iter()
        .collect::<Vec<_>>(),
        expected
    );

    let without_bytes = [
        crate::SourceRecord {
            id: records[0].id.clone(),
            data: None,
        },
        crate::SourceRecord {
            id: records[1].id.clone(),
            data: records[1].data,
        },
    ];
    let mut expected = vec![(id("Designer"), Held::Nothing), (id("Mass"), Held::Nothing)];
    expected.sort();
    assert_eq!(
        unwritten(
            &source,
            &without_bytes,
            &notes,
            &cadmpeg_core::decode::test_support::service_decode_context()
        )
        .unwrap()
        .into_iter()
        .collect::<Vec<_>>(),
        expected
    );
}
