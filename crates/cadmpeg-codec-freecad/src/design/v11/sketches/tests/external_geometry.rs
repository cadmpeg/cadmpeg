// SPDX-License-Identifier: Apache-2.0
//! The external geometry of a sketch: its source link, its flags and its curve.

use std::io::Cursor;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::LinkState;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, PlanarCurve};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::{Codec, DecodeOptions};

use super::{charges, decode, document, entity, link, native_paths};
use crate::test_support::test_archive::archive;
use crate::FcstdCodec;

#[test]
fn an_external_geometry_of_an_unread_object_picks_its_link_by_native_name() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::FeaturePython" name="Window"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Window" sub="Edge1"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="1" ref="Window.Edge1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Window.Edge1" Flags="0"/></GeoExtensions><LineSegment StartX="2" StartY="3" EndX="4" EndY="3"/></Geometry>
</GeometryList></Property>
</Properties></Object><Object name="Window"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    let entity = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with(":external:0"))
        .unwrap_or_else(|| panic!("{:?}", ir.design.sketch_entities));
    let EntityDefinition::Defined { form, .. } = &entity.definition else {
        panic!("{entity:?}");
    };
    let EntityForm::Derived(derivation) = form.as_ref() else {
        panic!("{entity:?}");
    };
    assert_eq!(
        native_paths(&derivation.source.picks),
        ["Window.Edge1"],
        "{derivation:?}"
    );
    let unread = crate::loss::FreecadLossCode::DesignSketchSourceUnread.note("");
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == unread.code && loss.message.contains(":external:0")),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn an_external_geometry_with_no_stored_curve_picks_its_link_by_native_name() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::FeaturePython" name="Window"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Window" sub="Edge4"/><Link obj="Window" sub="Edge2"/></LinkSubList></Property>
</Properties></Object><Object name="Window"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    let sources = ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| entity.id.as_str().contains(":external:"))
        .map(|entity| {
            let EntityDefinition::Defined { form, solved } = &entity.definition else {
                panic!("{entity:?}");
            };
            let EntityForm::Derived(derivation) = form.as_ref() else {
                panic!("{entity:?}");
            };
            assert!(solved.is_none(), "{entity:?}");
            native_paths(&derivation.source.picks)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        sources,
        [
            vec!["Window.Edge4".to_owned()],
            vec!["Window.Edge2".to_owned()]
        ],
        "{:?}",
        ir.design.sketch_entities
    );
}

#[test]
fn an_external_geometry_is_a_projection_of_its_linked_subelement() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Source" sub="Edge1"/><Link obj="Source" sub="Edge2"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="5">
<Geometry type="Part::GeomLineSegment" id="-1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomCircle" id="1" ref="Source.Edge2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.Edge2" Flags="0"/></GeoExtensions><Circle CenterX="2" CenterY="3" Radius="1"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="2" ref="Source.Edge2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.Edge2" Flags="0"/></GeoExtensions><LineSegment StartX="2" StartY="3" EndX="4" EndY="3"/></Geometry>
<Geometry type="Part::GeomPoint" id="3" ref="Source.Edge1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.Edge1" Flags="3"/></GeoExtensions><GeomPoint X="5" Y="6" Z="0"/></Geometry>
</GeometryList></Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let ir = decode(document);
    let derived = |suffix: &str| {
        let entity = ir
            .design
            .sketch_entities
            .iter()
            .find(|entity| entity.id.as_str().ends_with(suffix))
            .unwrap_or_else(|| panic!("{suffix}: {:?}", ir.design.sketch_entities));
        let EntityDefinition::Defined { form, solved } = &entity.definition else {
            panic!("{entity:?}");
        };
        let EntityForm::Derived(derivation) = form.as_ref() else {
            panic!("{entity:?}");
        };
        assert!(solved.is_some(), "{entity:?}");
        let Picks::Named(members) = &derivation.source.picks else {
            panic!("{derivation:?}");
        };
        let [picked] = members.as_slice() else {
            panic!("{members:?}");
        };
        assert!(
            matches!(picked.target, PickTarget::Native { within: Some(_) }),
            "{picked:?}"
        );
        let Some(NativeNameValue::Text(sub)) = picked.native.as_ref().map(|name| &name.value)
        else {
            panic!("{picked:?}");
        };
        (
            sub.as_str().to_owned(),
            derivation.piece,
            derivation.link,
            entity.construction,
        )
    };
    assert_eq!(
        derived(":external:0"),
        (
            "Edge2".to_owned(),
            Some(0),
            Some(LinkState::Current),
            Some(true)
        )
    );
    assert_eq!(
        derived(":external:1"),
        (
            "Edge2".to_owned(),
            Some(1),
            Some(LinkState::Current),
            Some(true)
        )
    );
    assert_eq!(
        derived(":external:2"),
        (
            "Edge1".to_owned(),
            None,
            Some(LinkState::Locked),
            Some(false)
        )
    );
}

/// An external geometry of each source kind keeps its link, and a flag that
/// no field states stays in the source settings.
#[test]
fn external_geometry_keeps_its_source_and_its_unread_flags() {
    let external = |sub: &str, flags: u32| {
        format!(
            r#"<Geometry type="Part::GeomPoint" ref="Source.{sub}"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.{sub}" Flags="{flags}"/></GeoExtensions><GeomPoint X="5" Y="6" Z="0"/></Geometry>"#
        )
    };
    let cases = [
        ("Edge1", 0, LinkState::Current, true, None),
        ("Vertex2", 1, LinkState::Current, false, None),
        ("Face3", 2, LinkState::Locked, true, None),
        ("Edge4", 8, LinkState::Broken, true, None),
        ("Edge5", 4, LinkState::Current, true, Some(4)),
        ("Edge6", 7, LinkState::Locked, false, Some(7)),
    ];
    let links = cases
        .iter()
        .map(|(sub, ..)| link("Source", sub))
        .collect::<String>();
    let cached = cases
        .iter()
        .map(|(sub, flags, ..)| external(sub, *flags))
        .collect::<String>();
    let sketch = format!(
        r#"<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property><Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="{}">{links}</LinkSubList></Property><Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="{}"><Geometry type="Part::GeomLineSegment" id="-1"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry><Geometry type="Part::GeomLineSegment" id="-2"><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>{cached}</GeometryList></Property>"#,
        cases.len(),
        cases.len() + 2
    );
    let ir = decode(&document(&[
        ("Sketcher::SketchObject", "Sketch", sketch),
        ("Part::Feature", "Source", String::new()),
    ]));
    for (index, (sub, _, state, construction, unread)) in cases.into_iter().enumerate() {
        let held = entity(&ir, &format!("external:{index}"));
        let EntityDefinition::Defined { form, solved } = &held.definition else {
            panic!("{held:?}")
        };
        let EntityForm::Derived(derivation) = form.as_ref() else {
            panic!("{held:?}")
        };
        assert!(matches!(solved, Some(PlanarCurve::Point(_))), "{held:?}");
        assert_eq!(derivation.link, Some(state), "{sub}");
        assert_eq!(held.construction, Some(construction), "{sub}");
        let Picks::Named(members) = &derivation.source.picks else {
            panic!("{derivation:?}")
        };
        assert!(
            matches!(
                members.as_slice()[0].native.as_ref().map(|name| &name.value),
                Some(NativeNameValue::Text(name)) if name.as_str() == sub
            ),
            "{sub}: {members:?}"
        );
        assert_eq!(
            held.source_settings
                .get(&cadmpeg_ir::codec_name!("fcstd:external_geometry_flags")),
            unread
                .map(|flags| NativeOption::Integer(Dimension::Literal(flags)))
                .as_ref(),
            "{sub}"
        );
    }
}

#[test]
fn an_external_geometry_that_stores_no_link_has_an_unread_source() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="2" StartY="3" EndX="4" EndY="3"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    assert!(charges(
        document,
        crate::loss::FreecadLossCode::DesignSketchSourceUnread,
        "stores no link to its source"
    ));
}
