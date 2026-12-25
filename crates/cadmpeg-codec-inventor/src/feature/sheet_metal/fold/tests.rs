// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::PmDcFeaturePropertyKind as Kind;
use crate::record_identity::RecordTypeId;
use crate::test_support::sheet_metal::{feature, list, property};
use cadmpeg_core::serde_erase::json;

/// An admitted fold record and its properties, with invented indexes.
struct FoldFixture {
    record: PmDcFeature,
    properties: Vec<PmDcFeatureProperty>,
}

const SLOTS: [u32; 8] = [41, 42, 43, 44, 45, 0, 0, 48];

fn face_item(values: &[u32]) -> Kind {
    json::from_value(cadmpeg_core::json!({
        "form": "face_item",
        "index_references": {
            "marker": 2,
            "metadata": if values.is_empty() {
                serde_json::Value::Null
            } else {
                cadmpeg_core::json!({"values": [values.len(), 268_435_456], "width": "u32"})
            },
            "values": values,
        }
    }))
    .expect("face item")
}

fn typed(index: u32, kind: &Kind, type_id: [u8; 16]) -> PmDcFeatureProperty {
    let mut record = property(index, kind);
    record.identity.type_id = RecordTypeId::try_from(type_id_string(type_id)).expect("type");
    record
}

impl FoldFixture {
    fn new(kind: FoldKind) -> Self {
        let references = |family, items: &[u32]| Kind::References {
            family,
            items: list(items),
        };
        let properties = vec![
            property(
                41,
                &references(PmDcFeatureReferenceFamily::BodySelection, &[7]),
            ),
            property(42, &face_item(&[310])),
            property(
                43,
                &references(PmDcFeatureReferenceFamily::FaceCollection, &[51, 52]),
            ),
            property(
                44,
                &Kind::Boolean {
                    name: String::new(),
                    name_value: 0,
                    value: true,
                },
            ),
            property(
                45,
                &references(PmDcFeatureReferenceFamily::SheetMetalFoldList, &[]),
            ),
            typed(
                48,
                &Kind::SheetMetal {
                    definition: super::super::SheetMetalProperty::Enumeration {
                        type_value: 5,
                        value: 1,
                    },
                },
                kind.mode_type(),
            ),
            property(51, &face_item(&[320])),
            property(52, &face_item(&[330, 331])),
        ];
        Self {
            record: feature(30, &SLOTS),
            properties,
        }
    }

    fn property(&self, reference: PmDcReference) -> Option<&PmDcFeatureProperty> {
        self.properties
            .iter()
            .find(|p| Some(p.identity.record_ordinal) == reference.record_ordinal())
    }

    fn operands(&self, kind: FoldKind) -> Result<FoldOperands, FoldRefusal> {
        operands(&self.record, kind, |r| self.property(r))
    }

    fn replace(&mut self, index: u32, kind: &Kind) {
        let type_id = self
            .properties
            .iter()
            .find(|p| p.identity.record_ordinal == index - 1)
            .map(|p| p.identity.type_id.clone());
        self.properties
            .retain(|p| p.identity.record_ordinal != index - 1);
        let mut record = property(index, kind);
        if let Some(type_id) = type_id {
            record.identity.type_id = type_id;
        }
        self.properties.push(record);
    }
}

fn refusal(edit: impl FnOnce(&mut FoldFixture)) -> FoldRefusal {
    let mut fixture = FoldFixture::new(FoldKind::Unfold);
    edit(&mut fixture);
    fixture
        .operands(FoldKind::Unfold)
        .expect_err("refused fold")
}

#[test]
fn each_failed_fold_check_names_its_refusal() {
    let references = |family, items: &[u32]| Kind::References {
        family,
        items: list(items),
    };
    assert_eq!(
        refusal(|f| f.record = feature(30, &SLOTS[..7])),
        FoldRefusal::PropertyCount
    );
    assert_eq!(
        refusal(|f| f.replace(
            41,
            &references(PmDcFeatureReferenceFamily::BodySelection, &[7, 8])
        )),
        FoldRefusal::Body
    );
    assert_eq!(
        refusal(|f| f.replace(42, &face_item(&[310, 311]))),
        FoldRefusal::Stationary
    );
    assert_eq!(
        refusal(|f| f.replace(
            43,
            &references(PmDcFeatureReferenceFamily::FaceCollection, &[])
        )),
        FoldRefusal::Bends
    );
    assert_eq!(
        refusal(|f| f.replace(52, &face_item(&[]))),
        FoldRefusal::Bends
    );
    assert_eq!(
        refusal(|f| f.replace(
            44,
            &Kind::Boolean {
                name: String::new(),
                name_value: 0,
                value: false,
            }
        )),
        FoldRefusal::Control
    );
    assert_eq!(
        refusal(|f| f.replace(
            45,
            &references(PmDcFeatureReferenceFamily::SheetMetalFoldList, &[51])
        )),
        FoldRefusal::List
    );
    assert_eq!(
        refusal(|f| {
            let mut slots = SLOTS;
            slots[6] = 49;
            f.record = feature(30, &slots);
        }),
        FoldRefusal::ReservedSlot
    );
    assert_eq!(
        refusal(|f| f.replace(
            48,
            &Kind::SheetMetal {
                definition: super::super::SheetMetalProperty::Enumeration {
                    type_value: 5,
                    value: 2,
                },
            }
        )),
        FoldRefusal::Mode
    );
    let unfold = FoldFixture::new(FoldKind::Unfold);
    assert_eq!(unfold.operands(FoldKind::Refold), Err(FoldRefusal::Mode));
}
