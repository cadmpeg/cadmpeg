// SPDX-License-Identifier: Apache-2.0
//! Assembly joints recovered without executing Python proxy payloads.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use crate::enumeration::Enumeration;
use crate::loss::FreecadLossCode;
use crate::native::frame::FiniteFrame;
use crate::native::joint::{
    JointBody, JointConnectorRecord, JointParameter, JointRecord, PairedJointFamily, ParameterKind,
};
use crate::native::{stored_property, LinkTarget, ObjectRecord, PropertyRecord};
use crate::product::{give_up, readable_property, stored_frame};
use crate::property_type::StoredKind;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;

pub(crate) fn transfer(
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<JointRecord>, CodecError> {
    let by_owner = crate::native::properties_by_owner(properties);
    let mut output = Vec::new();
    for object in objects {
        let owned = by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        let id = crate::native::native_id("joint", object.name());
        let grounded = stored_property(owned, "ObjectToGround");
        let paired = stored_property(owned, "JointType");
        let Some(carrier) = grounded.or(paired) else {
            continue;
        };
        let kind = match (grounded, paired) {
            (Some(_), Some(_)) => Err(CodecError::malformed(
                "a joint carries both ObjectToGround and JointType",
            )),
            (Some(property), None) => grounded_object(property).map(Kind::Grounded),
            (None, _) => family(carrier).map(Kind::Pair),
        };
        let kind = match kind {
            Ok(kind) => kind,
            Err(error) => {
                give_up(losses, carrier, error, Some(&id))?;
                continue;
            }
        };
        let mut frame = |name| -> Result<FiniteFrame, CodecError> {
            Ok(stored_frame(losses, owned, name)?.unwrap_or_default())
        };
        let body = match kind {
            Kind::Grounded(reference) => JointBody::Grounded {
                reference,
                placement: frame("Placement")?,
            },
            Kind::Pair(kind) => {
                let frames = [
                    [frame("Placement1")?, frame("Offset1")?],
                    [frame("Placement2")?, frame("Offset2")?],
                ];
                let mut side = |name, [placement, offset]: [FiniteFrame; 2]| {
                    let reference =
                        readable_property(losses, stored_property(owned, name), connector)?;
                    Ok::<_, CodecError>(JointConnectorRecord {
                        reference: reference.flatten(),
                        placement,
                        offset,
                    })
                };
                let [first, second] = frames;
                JointBody::Pair {
                    kind,
                    connectors: Box::new([side("Reference1", first)?, side("Reference2", second)?]),
                }
            }
        };
        let mut parameters = BTreeMap::new();
        for property in owned.iter().copied() {
            let Some(kind) = ParameterKind::of(&property.name) else {
                continue;
            };
            if property.name == "Activated" {
                match parameter(kind, property) {
                    Ok(value) => {
                        parameters.insert(property.name.clone(), value);
                    }
                    Err(_) => losses.push(FreecadLossCode::FeatureJointFlagUnread.note(format!(
                        "joint {} has an unreadable Activated flag; the property stays native",
                        object.id()
                    ))),
                }
                continue;
            }
            let stored = stored_property(owned, &property.name);
            if let Some(value) =
                readable_property(losses, stored, |property| parameter(kind, property))?
            {
                parameters.insert(property.name.clone(), value);
            }
        }
        output.push(
            JointRecord::try_new(id, object.id().to_owned(), body, parameters)
                .map_err(CodecError::Malformed)?,
        );
    }
    Ok(output)
}

enum Kind {
    Grounded(Option<LinkTarget>),
    Pair(PairedJointFamily),
}

pub(crate) fn solved_angle(degrees: f64) -> f64 {
    let turn = degrees.abs().to_radians() % TAU;
    if turn > PI {
        TAU - turn
    } else {
        turn
    }
}

fn grounded_object(property: &PropertyRecord) -> Result<Option<LinkTarget>, CodecError> {
    let whole = |link: &Option<LinkTarget>| {
        link.as_ref()
            .is_none_or(|link| link.subelements().iter().all(String::is_empty))
    };
    match (property.type_name.as_str(), property.links()) {
        ("App::PropertyLinkGlobal" | "App::PropertyLink", [link]) => Ok(link.clone()),
        ("App::PropertyLinkSub", [link]) if whole(link) => Ok(link.clone()),
        (type_name, _) => Err(CodecError::malformed(format_args!(
            "ObjectToGround of type {type_name} does not name one object"
        ))),
    }
}

fn family(property: &PropertyRecord) -> Result<PairedJointFamily, CodecError> {
    let selected = Enumeration::of(property);
    let family = selected.and_then(|selected| {
        if selected.has_own_entries() {
            selected.label().map(str::to_owned)
        } else {
            selected.index.map(|index| index.to_string())
        }
    });
    let family = family.ok_or_else(|| {
        CodecError::malformed(format_args!(
            "JointType of type {} selects no joint family",
            property.type_name
        ))
    })?;
    PairedJointFamily::new(family).map_err(CodecError::Malformed)
}

fn parameter_tag(kind: ParameterKind, type_name: &str) -> Option<&'static str> {
    let spec = crate::property_type::property_type(type_name)?;
    let float = type_name == "App::PropertyFloat";
    let matches = match kind {
        ParameterKind::Angle => float || spec.value == StoredKind::Quantity(Some(Quantity::ANGLE)),
        ParameterKind::Length => float || type_name == "App::PropertyLength",
        ParameterKind::Boolean => spec.value == StoredKind::Boolean,
    };
    matches.then_some(spec.root).flatten()
}

fn parameter(kind: ParameterKind, property: &PropertyRecord) -> Result<JointParameter, CodecError> {
    let raw = parameter_tag(kind, &property.type_name)
        .and_then(|tag| property.sole_value(tag)?.attributes.get("value"))
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{} of type {} is not one value of a joint parameter",
                property.name, property.type_name
            ))
        })?;
    JointParameter::from_raw(&property.name, raw.clone()).map_err(CodecError::Malformed)
}

fn connector(property: &PropertyRecord) -> Result<Option<LinkTarget>, CodecError> {
    match (property.type_name.as_str(), property.links()) {
        ("App::PropertyXLinkSub" | "App::PropertyXLinkSubHidden", [target]) => Ok(target.clone()),
        (type_name, _) => Err(CodecError::malformed(format_args!(
            "{} of type {type_name} is not one connector",
            property.name
        ))),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::test_support::test_archive::{archive, assert_valid_document};
    use crate::FcstdCodec;
    use cadmpeg_core::serde_erase::json;

    fn diagnostic_property(
        name: &str,
        type_name: &str,
        xml: &str,
    ) -> crate::native::PropertyRecord {
        crate::native::PropertyRecord {
            id: "property".into(),
            owner: "joint".into(),
            name: name.into(),
            type_name: type_name.into(),
            family: crate::property_type::PropertyFamily::Unknown,
            status: None,
            body: crate::native::PropertyBody::Transient,
            order: 0,
            xml: crate::native::RetainedXml::from_text(xml.into(), 0).expect("valid retained span"),
        }
    }

    fn scalar_property(type_name: &str, xml: &str) -> crate::native::PropertyRecord {
        let mut property = diagnostic_property("Angle", type_name, xml);
        let document = roxmltree::Document::parse(xml).expect("valid scalar property XML");
        let root = document.root_element();
        let values = root
            .descendants()
            .filter(|node| node.is_element() && *node != root)
            .enumerate()
            .map(|(order, node)| crate::native::ValueRecord {
                tag: node.tag_name().name().into(),
                order,
                attributes: node
                    .attributes()
                    .map(|attribute| (attribute.name().into(), attribute.value().into()))
                    .collect(),
                text: None,
                raw_xml: xml[node.range()].into(),
            })
            .collect();
        property.body = crate::native::PropertyBody::Persisted {
            values,
            links: Vec::new(),
            side_entries: Vec::new(),
            dynamic: None,
        };
        property
    }

    use cadmpeg_ir::{Codec, DecodeOptions};
    use std::io::Cursor;

    #[test]
    fn joint_quantity_and_float_scalar_carriers_preserve_values() {
        for (name, quantity_type) in [
            ("Angle", "App::PropertyAngle"),
            ("AngleMin", "App::PropertyAngle"),
            ("AngleMax", "App::PropertyAngle"),
            ("Distance", "App::PropertyLength"),
            ("Distance2", "App::PropertyLength"),
            ("LengthMin", "App::PropertyLength"),
            ("LengthMax", "App::PropertyLength"),
        ] {
            for type_name in [quantity_type, "App::PropertyFloat"] {
                let mut property =
                    scalar_property(type_name, r#"<Property><Float value="-12.75"/></Property>"#);
                property.name = name.into();
                let kind = super::ParameterKind::of(name).expect("joint parameter");
                let read = super::parameter(kind, &property).expect("scalar carrier");
                assert!(matches!(
                    read,
                    super::JointParameter::Scalar { raw, value }
                        if raw == "-12.75" && value.get() == -12.75
                ));
                for value in ["NaN", "inf", "bad"] {
                    let xml = format!(r#"<Property><Float value="{value}"/></Property>"#);
                    let mut property = scalar_property(type_name, &xml);
                    property.name = name.into();
                    assert!(matches!(
                        super::parameter(kind, &property),
                        Err(cadmpeg_core::CodecError::Malformed(_))
                    ));
                }
            }
        }
    }

    #[test]
    fn custom_joint_labels_keep_source_case_through_neutral_transfer() {
        for family in ["CustomCoupling", "My Joint V2"] {
            let document = format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Assembly::AssemblyObject" name="Base"/><Object type="App::FeaturePython" name="Joint"/></Objects>
<ObjectData Count="2">
<Object name="Base"><Properties Count="0"/></Object>
<Object name="Joint"><Properties Count="3">
<Property name="JointType" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="{family}"/></CustomEnumList></Property>
<Property name="Reference1" type="App::PropertyXLinkSub"><XLink file="" name="Base"/></Property>
<Property name="Reference2" type="App::PropertyXLinkSub"><XLink file="" name="Base"/></Property>
</Properties></Object></ObjectData></Document>"#
            );
            let result = FcstdCodec
                .decode(
                    &mut Cursor::new(archive(&document)),
                    &DecodeOptions::default(),
                )
                .expect("custom joint family");
            let native = result
                .ir()
                .native
                .namespace_any("fcstd")
                .unwrap()
                .arena_as::<crate::native::joint::JointRecord>("joints")
                .unwrap();
            assert_eq!(native.len(), 1);
            assert_eq!(native[0].kind(), family);
            let feature = result
                .ir()
                .design
                .features
                .iter()
                .find(|feature| crate::test_support::of_object(feature, "Joint"))
                .expect("design joint");
            let cadmpeg_ir::design::feature::FeatureOperation::Joint(joint) =
                &feature.definition.operation
            else {
                panic!("{:?}", feature.definition.operation);
            };
            assert!(
                matches!(
                    &joint.kind,
                    cadmpeg_ir::design::ops::shared::JointKind::Native(name) if name.as_str() == family
                ),
                "{:?}",
                joint.kind
            );
            assert_valid_document(result.ir());
            let wire = json::to_string(result.ir()).unwrap();
            let restored = cadmpeg_ir::CadIr::from_json(&wire).unwrap();
            assert_valid_document(&restored);
        }
    }

    #[test]
    pub(crate) fn recovers_assembly_joint_operands_frames_and_state() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Assembly::AssemblyObject" name="Assembly" id="1"/>
 <Object type="App::FeaturePython" name="Joint" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Assembly"><Properties Count="0"/></Object>
 <Object name="Joint"><Properties Count="14">
  <Property name="JointType" type="App::PropertyEnumeration"><Integer value="1" CustomEnum="true"/><CustomEnumList count="2"><Enum value="Fixed"/><Enum value="Revolute"/></CustomEnumList></Property>
  <Property name="Reference1" type="App::PropertyXLinkSubHidden"><XLink file="" name="Assembly" count="2"><Sub value="A.Face1"/><Sub value="A.Edge2"/></XLink></Property>
  <Property name="Reference2" type="App::PropertyXLinkSubHidden"><XLink file="" name="Assembly" count="1"><Sub value="B.Edge3"/></XLink></Property>
  <Property name="Placement1" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Placement2" type="App::PropertyPlacement"><PropertyPlacement Px="2" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Suppressed" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="15"/></Property>
  <Property name="AngleMin" type="App::PropertyAngle"><Float value="-30"/></Property>
  <Property name="AngleMax" type="App::PropertyAngle"><Float value="45"/></Property>
  <Property name="EnableAngleMin" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="EnableAngleMax" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Detach1" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Offset1" type="App::PropertyPlacement"><PropertyPlacement Px="0.5" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Offset2" type="App::PropertyPlacement"><PropertyPlacement Px="1.5" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("joint");
        let joints = result
            .ir()
            .native
            .namespace_any("fcstd")
            .expect("native")
            .arena_as::<crate::native::joint::JointRecord>("joints")
            .expect("joints");
        assert_eq!(joints.len(), 1);
        assert_eq!(joints[0].kind(), "Revolute");
        assert_eq!(joints[0].references().count(), 2);
        assert_eq!(
            joints[0]
                .references()
                .next()
                .and_then(crate::native::LinkTarget::object),
            Some("fcstd:native:object#Assembly")
        );
        let first_reference = joints[0]
            .references()
            .next()
            .expect("first joint reference");
        assert_eq!(first_reference.subelements(), ["A.Face1", "A.Edge2"]);
        assert_eq!(joints[0].placements()[1][0][3], 2.0);
        assert_eq!(joints[0].parameters().raw("Suppressed"), Some("true"));
        assert!(crate::test_support::validate_native(result.ir()).is_empty());
        assert_valid_document(result.ir());
    }

    #[test]
    fn primary_bool_values_are_retained_and_projected_exactly() {
        for (raw, expected) in [
            ("true", Some(true)),
            ("false", Some(false)),
            ("1", Some(false)),
            ("0", Some(false)),
            ("TRUE", Some(false)),
            ("maybe", None),
        ] {
            let document = format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
    <Objects Count="2"><Object type="Assembly::AssemblyObject" name="Base"/><Object type="App::FeaturePython" name="Joint"/></Objects>
    <ObjectData Count="2">
    <Object name="Base"><Properties Count="0"/></Object>
    <Object name="Joint"><Properties Count="4">
    <Property name="JointType" type="App::PropertyEnumeration"><Integer value="0" CustomEnum="true"/><CustomEnumList count="1"><Enum value="Revolute"/></CustomEnumList></Property>
    <Property name="Reference1" type="App::PropertyXLinkSub"><XLink file="" name="Base"/></Property>
    <Property name="Reference2" type="App::PropertyXLinkSub"><XLink file="" name="Base"/></Property>
    <Property name="Suppressed" type="App::PropertyBool"><Bool value="{raw}"/></Property>
    </Properties></Object>
    </ObjectData></Document>"#
            );
            let result = FcstdCodec
                .decode(
                    &mut Cursor::new(archive(&document)),
                    &DecodeOptions::default(),
                )
                .expect("primary bool values remain source-admissible");
            let joints = result
                .ir()
                .native
                .namespace_any("fcstd")
                .expect("native")
                .arena_as::<crate::native::joint::JointRecord>("joints")
                .expect("joints");
            assert_eq!(joints[0].parameters().bool_value("Suppressed"), expected);
            if expected.is_some() {
                assert_eq!(joints[0].parameters().raw("Suppressed"), Some(raw));
                let restored = cadmpeg_ir::CadIr::from_json(
                    &json::to_string(result.ir()).expect("CADIR serialization"),
                )
                .expect("complete CADIR admission");
                let restored_joints = restored
                    .native
                    .namespace_any("fcstd")
                    .expect("native")
                    .arena_as::<crate::native::joint::JointRecord>("joints")
                    .expect("joints");
                assert_eq!(restored_joints[0].parameters().raw("Suppressed"), Some(raw));
            } else {
                assert_eq!(joints[0].parameters().raw("Suppressed"), None);
                assert!(result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code.to_string() == "decode/record.unreadable"));
            }
        }
    }

    #[test]
    fn custom_enum_index_past_end_is_rejected() {
        for (xml, count) in [
            (
                r#"<Property name="JointType" type="App::PropertyEnumeration"><Integer value="1" CustomEnum="true"/><CustomEnumList count="1"><Enum value="Fixed"/></CustomEnumList></Property>"#,
                1,
            ),
            (
                r#"<Property name="JointType" type="App::PropertyEnumeration"><Integer value="1" CustomEnum="true"/><CustomEnumList count="0"/></Property>"#,
                0,
            ),
        ] {
            let document = roxmltree::Document::parse(xml).expect("valid XML");
            assert_eq!(
                crate::enumeration::check(document.root_element()),
                Err(crate::enumeration::EnumerationFault::Range { index: 1, count }),
                "out-of-range custom enum index must fail check() for count={count}"
            );
            let property = scalar_property("App::PropertyEnumeration", xml);
            assert!(
                matches!(
                    super::family(&property),
                    Err(cadmpeg_core::CodecError::Malformed(_))
                ),
                "out-of-range custom enum index must not become a joint family name for count={count}: {:?}",
                super::family(&property)
            );
        }
    }
}
