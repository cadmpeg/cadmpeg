// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::DecodeResult;

use crate::loss::IgesLossCode;
use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
use crate::test_support::{code_count, decode};

type Stated = (AttributeTarget, String, Vec<Option<AttributeValue>>);

fn property_attributes(result: &DecodeResult) -> Vec<Stated> {
    result
        .ir()
        .model
        .attributes
        .iter()
        .filter(|attribute| attribute.name.starts_with("property_form_"))
        .map(|attribute| {
            (
                attribute.target.entity.clone(),
                attribute.name.clone(),
                attribute.values.clone(),
            )
        })
        .collect()
}

fn unprojected(result: &DecodeResult) -> usize {
    code_count(result.report(), IgesLossCode::EntityRetainedUnprojected)
}

fn property(form: i64, status: &'static str, values: &str) -> OwnedTestEntity {
    OwnedTestEntity::new(406, form, "PROP", status, values)
}

#[test]
fn an_implementor_defined_property_states_its_values_on_the_face_that_owns_it() {
    let line = |parameters: &str| OwnedTestEntity::new(110, 0, "LINE", "00010000", parameters);
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        line("110,0,0,0,1,0,0;"),
        line("110,1,0,0,1,1,0;"),
        line("110,1,1,0,0,0,0;"),
        OwnedTestEntity::new(102, 0, "MODEL", "00010000", "102,3,3,5,7;"),
        OwnedTestEntity::new(142, 0, "ONSURF", "00010000", "142,0,1,0,9,2;"),
        OwnedTestEntity::new(144, 0, "TRIMMED", "00000000", "144,1,1,0,11,0,1,15;"),
        property(6007, "00010000", "406,4,2,1.5,,3HABC;"),
    ]));

    let [face] = result.ir().geometry.faces.as_slice() else {
        panic!("one face: {:#?}", result.report().losses);
    };
    let real = cadmpeg_ir::scalar::FiniteReal::new(1.5).expect("a finite value");
    assert_eq!(
        property_attributes(&result),
        [(
            AttributeTarget::Face(face.id.clone()),
            "property_form_6007".to_owned(),
            vec![
                Some(AttributeValue::Integer(2)),
                Some(AttributeValue::Float(real)),
                None,
                Some(AttributeValue::String("ABC".to_owned())),
            ],
        )]
    );
    assert_eq!(unprojected(&result), 0);
}

#[test]
fn a_shared_implementor_defined_property_is_stated_on_each_owner() {
    let result = decode(owned_test_file(&[
        property(5001, "00010000", "406,1,7;"),
        OwnedTestEntity::new(110, 0, "FIRST", "00000000", "110,0,0,0,1,0,0,0,1,1;"),
        OwnedTestEntity::new(110, 0, "SECOND", "00000000", "110,0,1,0,1,1,0,0,1,1;"),
    ]));
    let targets: Vec<_> = property_attributes(&result)
        .into_iter()
        .map(|(target, _, _)| target)
        .collect();
    let curve = |sequence: u32| {
        AttributeTarget::Curve(crate::ids::curve(&crate::ids::Stem::directory(sequence)))
    };
    assert_eq!(targets, [curve(3), curve(5)]);
    assert_eq!(unprojected(&result), 0);
}

#[test]
fn an_independent_implementor_defined_property_without_an_owner_belongs_to_the_document() {
    let result = decode(owned_test_file(&[
        property(9999, "00000000", "406,1,7;"),
        OwnedTestEntity::new(110, 0, "LINE", "00000000", "110,0,0,0,1,0,0;"),
    ]));
    let [(target, _, _)] = property_attributes(&result)
        .try_into()
        .expect("one attribute");
    assert_eq!(target, AttributeTarget::Document);
    assert_eq!(unprojected(&result), 0);
}

#[test]
fn an_implementor_defined_property_without_a_neutral_owner_stays_unprojected() {
    // The first property is dependent and no entity names it. The owner of the
    // second one is a transformation, which has no neutral record.
    let result = decode(owned_test_file(&[
        property(6007, "00010000", "406,1,7;"),
        property(6007, "00010000", "406,1,8;"),
        OwnedTestEntity::new(
            124,
            0,
            "MATRIX",
            "00000000",
            "124,1,0,0,0,0,1,0,0,0,0,1,0,0,1,3;",
        ),
        OwnedTestEntity::new(110, 0, "LINE", "00000000", "110,0,0,0,1,0,0;"),
    ]));
    assert!(property_attributes(&result).is_empty());
    assert!(unprojected(&result) >= 2);
}
