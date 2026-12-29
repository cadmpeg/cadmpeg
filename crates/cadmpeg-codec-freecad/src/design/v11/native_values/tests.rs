// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::FreecadLossCode;
use crate::test_support::test_archive::{archive_entries, assert_valid_document};

fn decode_native(
    properties: &str,
    property_count: usize,
    side_entries: &[(&str, &[u8])],
) -> (cadmpeg_ir::design::options::NativeOptions, String) {
    let doc = format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="PartDesign::FeatureBase" name="Native"/></Objects>
<ObjectData Count="1"><Object name="Native"><Properties Count="{property_count}">{properties}</Properties></Object></ObjectData></Document>"#
    );
    let mut entries = vec![("Document.xml", doc.as_bytes())];
    entries.extend_from_slice(side_entries);
    let result = crate::FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&entries)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(result.ir());
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str().ends_with("#Native"))
        .unwrap();
    let FeatureOperation::Native { native_options, .. } = &feature.definition.operation else {
        panic!("native")
    };
    let omitted_code = FreecadLossCode::FeatureNativeValueOmitted.note("").code;
    let omitted = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == omitted_code)
        .map(|loss| loss.message.as_str())
        .collect::<String>();
    (native_options.clone(), omitted)
}

#[test]
fn proxy_state_and_empty_map_keep_or_omit_strictly() {
    let (options, omitted) = decode_native(
        r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="eyJhIjogMX0=" encoded="yes" module="Gear" class="Spur"/></Property>"#,
        1,
        &[],
    );
    assert_eq!(omitted, "");
    assert_eq!(options["fcstd:Proxy.class"], NativeOption::text("Spur"));
    assert_eq!(options["fcstd:Proxy.module"], NativeOption::text("Gear"));
    assert_eq!(
        options["fcstd:Proxy.value"],
        NativeOption::text("eyJhIjogMX0=")
    );
    assert_eq!(options["fcstd:Proxy.encoded"], NativeOption::text("yes"));

    let (_, omitted) = decode_native(
        r#"<Property name="Proxy" type="App::PropertyPythonObject"><Python value="eyJhIjogMX0=" encoded="yes" module="Gear" class="Spur" extra="1"/></Property>"#,
        1,
        &[],
    );
    assert!(omitted.ends_with(": Proxy are not stated in the design operation."));

    let (options, omitted) = decode_native(
        r#"<Property name="EmptyMap" type="App::PropertyMap"><Map count="0"></Map></Property>"#,
        1,
        &[],
    );
    assert_eq!(omitted, "");
    assert_eq!(options["fcstd:EmptyMap"], NativeOption::List(Vec::new()));

    let (_, omitted) = decode_native(
        r#"<Property name="BadMap" type="App::PropertyMap"><Map count="0"><Item key="a" value="b"/></Map></Property>"#,
        1,
        &[],
    );
    assert!(omitted.ends_with(": BadMap are not stated in the design operation."));
}

#[test]
fn vector_list_side_entries_retain_valid_lists_and_omit_malformed_ones() {
    let mut two_vectors = Vec::new();
    two_vectors.extend_from_slice(&2u32.to_le_bytes());
    for component in [1.0f64, 2.0, 3.0, -4.5, 0.0, 6.25] {
        two_vectors.extend_from_slice(&component.to_le_bytes());
    }
    let zero_vectors = 0u32.to_le_bytes().to_vec();
    let truncated_vectors = 1u32.to_le_bytes().to_vec();
    let (options, omitted) = decode_native(
        concat!(
            r#"<Property name="ExclusionPoints" type="App::PropertyVectorList"><VectorList file="ExclusionPoints"/></Property>"#,
            r#"<Property name="Nodes" type="App::PropertyVectorList"><VectorList file="Nodes"/></Property>"#,
            r#"<Property name="Broken" type="App::PropertyVectorList"><VectorList file="Broken"/></Property>"#,
        ),
        3,
        &[
            ("ExclusionPoints", &zero_vectors),
            ("Nodes", &two_vectors),
            ("Broken", &truncated_vectors),
        ],
    );
    assert_eq!(
        options["fcstd:ExclusionPoints"],
        NativeOption::List(Vec::new())
    );
    assert_eq!(
        options["fcstd:Nodes"],
        NativeOption::List(vec![
            NativeOption::Vector(
                FiniteVector3::new(Vector3 {
                    x: 1.0,
                    y: 2.0,
                    z: 3.0,
                })
                .unwrap()
            ),
            NativeOption::Vector(
                FiniteVector3::new(Vector3 {
                    x: -4.5,
                    y: 0.0,
                    z: 6.25,
                })
                .unwrap()
            ),
        ])
    );
    assert!(
        omitted.ends_with(": Broken are not stated in the design operation."),
        "{omitted}"
    );
}
