// SPDX-License-Identifier: Apache-2.0
//! Synthetic component mirror streams (`docs/formats/sldprt.md` §11.7).

use super::container::{make_block, outer_header};

/// A plane as the mirror record stores it, in metres: a point, a normal, and
/// the frame rows with their translation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StoredPlane {
    pub(crate) point: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) rows: [[f64; 3]; 3],
    pub(crate) translation: [f64; 3],
}

/// The plane normal to X that holds `x` metres: its frame columns are -Z, Y,
/// and X.
pub(crate) fn x_plane(x: f64) -> StoredPlane {
    StoredPlane {
        point: [x, 0.0, 0.0],
        normal: [1.0, 0.0, 0.0],
        rows: [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]],
        translation: [x, 0.0, 0.0],
    }
}

fn declaration(out: &mut Vec<u8>, schema: u16, class: &str) {
    out.extend([0xff, 0xff]);
    out.extend(schema.to_le_bytes());
    out.extend(
        u16::try_from(class.len())
            .expect("a class name")
            .to_le_bytes(),
    );
    out.extend(class.as_bytes());
}

fn string(out: &mut Vec<u8>, text: &str) {
    let units = text.encode_utf16().collect::<Vec<_>>();
    out.extend([0xff, 0xfe, 0xff]);
    out.push(u8::try_from(units.len()).expect("a short string"));
    out.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
}

fn named_object(out: &mut Vec<u8>, name: &str, id: u32) {
    out.extend(0x8005_u16.to_le_bytes());
    string(out, name);
    for word in [0, 0x4000_0000, id] {
        out.extend(u32::to_le_bytes(word));
    }
}

/// The bytes of a stored plane, its flag set.
pub(crate) fn plane_bytes(plane: StoredPlane) -> Vec<u8> {
    let mut out = Vec::new();
    let doubles = |out: &mut Vec<u8>, values: &[f64]| {
        out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
    };
    doubles(&mut out, &plane.point);
    doubles(&mut out, &plane.normal);
    out.push(1);
    doubles(&mut out, plane.rows.as_flattened());
    doubles(&mut out, &plane.translation);
    doubles(&mut out, &[1.0]);
    out
}

/// A `ResolvedFeatures` stream with one mirror feature record.
pub(crate) fn resolved_features(
    feature: u32,
    plane: StoredPlane,
    code: u16,
    seed_stamps: &[u32],
) -> Vec<u8> {
    let mut out = vec![0; 6];
    declaration(&mut out, 1, "moMirrorCompFeat_c");
    named_object(&mut out, "MirrorComponent1", feature);
    declaration(&mut out, 1, "moPlaneRef_w");
    out.extend([0; 12]);
    out.extend(plane_bytes(plane));
    out.extend([0; 12]);
    declaration(&mut out, 1, "moMirrorCompFeatData_c");
    out.extend(183_u16.to_le_bytes());
    out.extend(code.to_le_bytes());
    out.extend([0; 40]);
    declaration(&mut out, 0, "su_CDWordArray");
    out.extend(
        u16::try_from(seed_stamps.len())
            .expect("a seed count")
            .to_le_bytes(),
    );
    out.extend(seed_stamps.iter().flat_map(|stamp| stamp.to_le_bytes()));
    out.extend([0; 4]);
    out
}

/// A `Config-N` stream with one pattern component, whose instance name and
/// item record name `named` and `item`.
pub(crate) fn configuration(component: u32, named: u32, item: u32) -> Vec<u8> {
    let mut out = vec![0; 8];
    declaration(&mut out, 1, "moReferencePattern_c");
    named_object(&mut out, "Pin-2", component);
    out.extend([0; 20]);
    string(&mut out, "Pin-2");
    out.extend(17_u16.to_le_bytes());
    out.extend(named.to_le_bytes());
    out.extend([0; 20]);
    out.extend([0xff; 8]);
    out.extend(item.to_le_bytes());
    declaration(&mut out, 1, "moLPatternItemId_c");
    out.extend([0; 20]);
    out
}

/// A component tree whose root places the seed (`swID` 24, stamp 578) of
/// model 8 at (60, 30, 15) mm, and the result (`swID` 26) of `result_model`
/// with the `swTransform` `result`.
pub(crate) fn tree(result_model: &str, result: &str) -> String {
    format!(
        r#"<swSolidWorks>
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="6" swDocType="PART" swPath="C:\work\Pin.SLDPRT"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swFileRef="6" swConfigurationName="Default"/>
  <swModel id="9" swFileRef="6" swConfigurationName="Opposite"/>
  <swModel id="2" swFileRef="3">
   <swReference id="4" swName="Pin" swReferenceNumber="1" swID="24" swTransformStamp="578" swModelRef="8" swTransform="1 0 0 0 0 1 0 0 0 0 1 0 0.06 0.03 0.015 1"/>
   <swReference id="7" swName="Pin" swReferenceNumber="2" swID="26" swTransformStamp="104" swModelRef="{result_model}" swTransform="{result}"/>
  </swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
 </swConfigurationList>
</swSolidWorks>"#
    )
}

/// A block-envelope assembly that holds the tree, a `KeyWords` section that
/// lists mirror feature 25, and the two streams of configuration 0.
pub(crate) fn assembly(tree: &str, resolved_features: &[u8], configuration: &[u8]) -> Vec<u8> {
    let keywords = r#"<Keywords id="1" Name="Top"><Feature id="25" Name="MirrorComponent1" Type="MirrorComponent"/></Keywords>"#;
    let mut source = outer_header();
    for (section, payload) in [
        ("swXmlContents/COMPINSTANCETREE", tree.as_bytes()),
        ("swXmlContents/KeyWords", keywords.as_bytes()),
        ("Contents/Config-0", configuration),
        ("Contents/Config-0-ResolvedFeatures", resolved_features),
    ] {
        source.extend(make_block(0x42, section, payload));
    }
    source
}
