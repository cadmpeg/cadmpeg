// SPDX-License-Identifier: Apache-2.0

use super::super::operand::{Links, ReadProfile};
use super::super::{preceding_profile_feature_dependencies, ProfileFeatureOrder};
use crate::design::names::Names;
use crate::native::{
    LinkTarget, LinkTargetWire, ObjectRecord, PropertyBody, PropertyFamily, PropertyRecord,
    RetainedXml,
};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Cursor;

fn sections(
    owner: &str,
    properties: &[&PropertyRecord],
    sketch_ids: &HashMap<&str, cadmpeg_ir::design::ids::SketchId>,
    dependencies: &HashMap<(&str, &str), FeatureId>,
) -> Vec<ReadProfile> {
    Links {
        sketch_ids,
        feature_ids: &HashMap::new(),
        kinds: &HashMap::new(),
        dependencies,
        starts_body: None,
    }
    .sections(owner, properties)
}

fn read_profile(
    owner: &str,
    property: &PropertyRecord,
    dependencies: &HashMap<(&str, &str), FeatureId>,
) -> ReadProfile {
    Links {
        sketch_ids: &HashMap::new(),
        feature_ids: &HashMap::new(),
        kinds: &HashMap::new(),
        dependencies,
        starts_body: None,
    }
    .profile(owner, &[property])
}

fn linked_profile(owner: &str, target: &str) -> PropertyRecord {
    let link = LinkTarget::optional_from_wire(LinkTargetWire {
        document: None,
        document_attribute: None,
        object: Some(target.to_owned()),
        subelements: Vec::new(),
    })
    .expect("valid profile link");
    PropertyRecord {
        id: "native-profile-property".to_owned(),
        owner: owner.to_owned(),
        name: "Base".to_owned(),
        type_name: "App::PropertyLink".to_owned(),
        family: PropertyFamily::Link,
        status: None,
        body: PropertyBody::Persisted {
            values: Vec::new(),
            links: vec![link],
            side_entries: Vec::new(),
            dynamic: None,
        },
        order: 0,
        xml: RetainedXml::from_text("<Property/>".to_owned(), 0).expect("property XML"),
    }
}

fn section_list(owner: &str, id: &str, targets: Vec<LinkTarget>) -> PropertyRecord {
    PropertyRecord {
        id: id.to_owned(),
        owner: owner.to_owned(),
        name: "Sections".to_owned(),
        type_name: "App::PropertyXLinkList".to_owned(),
        family: PropertyFamily::Link,
        status: None,
        body: PropertyBody::Persisted {
            values: Vec::new(),
            links: targets.into_iter().map(Some).collect(),
            side_entries: Vec::new(),
            dynamic: None,
        },
        order: 0,
        xml: RetainedXml::from_text("<Property/>".to_owned(), 0).expect("property XML"),
    }
}

fn profile_link(document: Option<&str>, object: &str) -> LinkTarget {
    LinkTarget::optional_from_wire(LinkTargetWire {
        document: document.map(str::to_owned),
        document_attribute: document.map(|_| "file".to_owned()),
        object: Some(object.to_owned()),
        subelements: Vec::new(),
    })
    .expect("valid profile link")
    .expect("profile link target")
}

fn stays_native(owner: &str, target: &str, dependencies: &HashMap<(&str, &str), FeatureId>) {
    let property = linked_profile(owner, target);
    assert_eq!(
        read_profile(owner, &property, dependencies),
        ReadProfile::Native(property.id)
    );
}

#[test]
fn profile_features_require_emitted_wire_outputs_and_preceding_dependencies() {
    let bytes =
        include_bytes!("../../../../../corpus/freecad_fcstd/fixtures/core_operations.FCStd");
    let decoded = crate::FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("authored operation fixture");
    let ir = decoded.ir();
    let native = ir.native.namespace_any("fcstd").unwrap();
    let objects = native.arena_as::<ObjectRecord>("objects").unwrap();
    let properties = native.arena_as::<PropertyRecord>("properties").unwrap();
    let payloads = crate::test_support::shape_payloads(ir)
        .into_iter()
        .map(crate::brep::ShapePayloadRecord::into_meta)
        .collect::<Vec<_>>();
    let mut properties_by_owner = HashMap::new();
    for property in &properties {
        properties_by_owner
            .entry(property.owner.as_str())
            .or_insert_with(Vec::new)
            .push(property);
    }
    let feature_ids = objects
        .iter()
        .filter(|object| super::super::is_design_object(&object.type_name))
        .map(|object| {
            (
                object.id().as_str(),
                super::super::feature_id(object).unwrap(),
            )
        })
        .collect::<HashMap<_, _>>();
    let (ordinals, _) = super::super::feature_ordinals(
        &objects,
        &properties_by_owner,
        &Names::new(&objects, &properties),
        &HashMap::new(),
        &HashSet::new(),
    )
    .unwrap();
    let empty_cycles = BTreeSet::new();
    let empty_attachments = HashSet::new();
    let dependencies = preceding_profile_feature_dependencies(
        &objects,
        &properties_by_owner,
        &payloads,
        &ir.geometry,
        ProfileFeatureOrder {
            feature_ids: &feature_ids,
            ordinals: &ordinals,
        },
        &empty_cycles,
        &empty_attachments,
    );

    let extrusion = crate::native::native_id("object", "SymmetricExtrusion");
    let profile = crate::native::native_id("object", "ExtrusionProfile");
    assert_eq!(
        dependencies.get(&(extrusion.as_str(), profile.as_str())),
        feature_ids.get(profile.as_str())
    );
    let profile_property = properties_by_owner
        .get(extrusion.as_str())
        .unwrap()
        .iter()
        .find(|property| property.name == "Base")
        .unwrap();
    assert!(matches!(
        read_profile(extrusion.as_str(), profile_property, &dependencies),
        ReadProfile::Feature(_)
    ));

    let owner_ordinal = ordinals[extrusion.as_str()];
    let mut forward_ordinals = ordinals.clone();
    forward_ordinals.insert(profile.as_str(), owner_ordinal + 1);
    let forward = preceding_profile_feature_dependencies(
        &objects,
        &properties_by_owner,
        &payloads,
        &ir.geometry,
        ProfileFeatureOrder {
            feature_ids: &feature_ids,
            ordinals: &forward_ordinals,
        },
        &empty_cycles,
        &empty_attachments,
    );
    stays_native(extrusion.as_str(), profile.as_str(), &forward);

    for cyclic in [extrusion.clone(), profile.clone()] {
        let cycles = BTreeSet::from([cyclic]);
        let cyclic_dependencies = preceding_profile_feature_dependencies(
            &objects,
            &properties_by_owner,
            &payloads,
            &ir.geometry,
            ProfileFeatureOrder {
                feature_ids: &feature_ids,
                ordinals: &ordinals,
            },
            &cycles,
            &empty_attachments,
        );
        stays_native(extrusion.as_str(), profile.as_str(), &cyclic_dependencies);
    }

    let mirror_base = crate::native::native_id("object", "MirrorBase");
    let mut with_noncurve_dependency = objects.clone();
    with_noncurve_dependency
        .iter_mut()
        .find(|object| object.id() == &extrusion)
        .unwrap()
        .dependencies
        .push(mirror_base.clone());
    let mut noncurve_ordinals = ordinals.clone();
    noncurve_ordinals.insert(extrusion.as_str(), 1);
    noncurve_ordinals.insert(mirror_base.as_str(), 0);
    let noncurve = preceding_profile_feature_dependencies(
        &with_noncurve_dependency,
        &properties_by_owner,
        &payloads,
        &ir.geometry,
        ProfileFeatureOrder {
            feature_ids: &feature_ids,
            ordinals: &noncurve_ordinals,
        },
        &empty_cycles,
        &empty_attachments,
    );
    assert!(!noncurve.contains_key(&(extrusion.as_str(), mirror_base.as_str())));
    stays_native(extrusion.as_str(), mirror_base.as_str(), &noncurve);

    let mut omitted_features = feature_ids.clone();
    omitted_features.remove(profile.as_str());
    let omitted = preceding_profile_feature_dependencies(
        &objects,
        &properties_by_owner,
        &payloads,
        &ir.geometry,
        ProfileFeatureOrder {
            feature_ids: &omitted_features,
            ordinals: &ordinals,
        },
        &empty_cycles,
        &empty_attachments,
    );
    stays_native(extrusion.as_str(), profile.as_str(), &omitted);
}

#[test]
fn external_section_links_do_not_alias_local_sketches_or_features() {
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("fcstd:model:sketch#Section")
        .expect("valid sketch identity");
    let feature =
        FeatureId::mint("fcstd:design:feature#SectionResult").expect("valid feature identity");
    let sketches = HashMap::from([("Section", sketch.clone())]);
    let feature_dependencies = HashMap::from([(("owner", "Section"), feature.clone())]);

    let sketch_property = section_list(
        "owner",
        "fcstd:native:property#sketch-sections",
        vec![
            profile_link(Some("external.FCStd"), "Section"),
            profile_link(None, "Section"),
        ],
    );
    assert_eq!(
        sections(
            "owner",
            &[&sketch_property],
            &sketches,
            &feature_dependencies
        ),
        [
            ReadProfile::Native(sketch_property.id.clone()),
            ReadProfile::Sketch(sketch),
        ]
    );

    let feature_property = section_list(
        "owner",
        "fcstd:native:property#feature-sections",
        vec![
            profile_link(Some("external.FCStd"), "Section"),
            profile_link(None, "Section"),
        ],
    );
    assert_eq!(
        sections(
            "owner",
            &[&feature_property],
            &HashMap::new(),
            &feature_dependencies
        ),
        [
            ReadProfile::Native(feature_property.id.clone()),
            ReadProfile::Feature(feature),
        ]
    );
}

#[test]
fn a_malformed_non_sketch_profile_frame_gives_up_the_frame_and_keeps_the_pocket() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Part2DObjectPython" name="Profile"/><Object type="PartDesign::Pocket" name="Pocket"/></Objects>
<ObjectData Count="2">
 <Object name="Profile"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0"/></Property></Properties></Object>
 <Object name="Pocket"><Properties Count="3"><Property name="Profile" type="App::PropertyLinkSub"><LinkSub value="Profile" count="0"/></Property><Property name="Length" type="App::PropertyLength"><Float value="5"/></Property><Property name="Type" type="App::PropertyEnumeration"><Integer value="0"/></Property></Properties></Object>
</ObjectData></Document>"#;
    let result = crate::FcstdCodec
        .decode(
            &mut Cursor::new(crate::test_support::test_archive::archive(document)),
            &DecodeOptions::default(),
        )
        .expect("a pocket whose profile frame is malformed");
    let given_up = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.message
                .starts_with("record fcstd:native:property#Profile:Placement given up")
        })
        .count();
    assert_eq!(given_up, 1, "{:?}", result.report().losses);
    let pocket = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Pocket"))
        .expect("pocket feature");
    let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
        &pocket.definition.operation
    else {
        panic!("expected pocket extrusion")
    };
    assert_eq!(
        extrude.direction,
        Some(
            cadmpeg_ir::design::ops::swept::ExtrudeDirection::ProfileNormal {
                reversed: Some(cadmpeg_ir::design::dimension::Dimension::Literal(true)),
            }
        )
    );
    crate::test_support::test_archive::assert_valid_document(result.ir());
}
