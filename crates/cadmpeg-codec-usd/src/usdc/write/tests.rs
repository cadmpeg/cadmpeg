// SPDX-License-Identifier: Apache-2.0

use super::write;
use crate::test_support::{decode, decode_bytes, parse_layer, with_context};

#[test]
fn every_text_fixture_reads_the_same_as_its_crate_form() {
    let harness = cadmpeg_test_support::golden::Harness::new(
        env!("CARGO_MANIFEST_DIR"),
        "usda",
        "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-usd golden",
    );
    for (name, bytes) in harness.fixture_inputs() {
        let text = std::str::from_utf8(&bytes).expect("text");
        let crate_bytes = with_context(text.as_bytes(), |ctx| {
            let layer = parse_layer(ctx, text.as_bytes()).expect("parse");
            write(&layer).expect("write").0
        });
        let from_text = decode(text);
        let from_crate = decode_bytes(&crate_bytes);
        assert_eq!(from_text.ir().geometry, from_crate.ir().geometry, "{name}");
        assert_eq!(from_text.ir().model, from_crate.ir().model, "{name}");
    }
}

#[test]
fn composition_and_animation_statements_survive_the_crate_form() {
    let text = r#"#usda 1.0
(
    defaultPrim = "World"
    metersPerUnit = 0.01
    customLayerData = {
        string author = "test"
        dictionary nested = {
            int[] counts = [1, 2]
        }
    }
)
def Xform "World" (
    kind = "assembly"
    variantSets = ["shape"]
    variants = {
        string shape = "round"
    }
    prepend apiSchemas = ["MaterialBindingAPI"]
    delete apiSchemas = ["Retired"]
)
{
    double3 xformOp:translate.timeSamples = {
        0: (0, 0, 0),
        10: (1, 2, 3),
    }
    uniform token[] xformOpOrder = ["xformOp:translate"]
    variantSet "shape" = {
        "round" {
            def Sphere "Ball"
            {
                double radius = 2
            }
        }
        "square" {
            def Cube "Box"
            {
            }
        }
    }
    def Xform "Part" (
        prepend payload = @./part.usda@</Part>
        append references = </World/Template> (offset = 2; scale = 0.5)
    )
    {
        custom string note = "hello"
        float3[] empty = []
        quatf orientation = (0.5, 0.5, -0.5, 0.5)
        matrix4d xformOp:transform = ((1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (5, 6, 7, 1))
        rel binding = </World/Template>
        token input.connect = </World/Template.outputs:out>
    }
    class Xform "Template"
    {
        token outputs:out
    }
}
"#;
    let crate_bytes = with_context(text.as_bytes(), |ctx| {
        let layer = parse_layer(ctx, text.as_bytes()).expect("parse");
        write(&layer).expect("write").0
    });
    let read = crate::test_support::with_root(&crate_bytes, |ctx, root| {
        crate::usdc::read(ctx, root).expect("read")
    });
    let (layer, unread) = read;
    assert!(unread.is_empty(), "{unread:?}");
    let world = &layer.prims[0];
    assert_eq!(world.name, "World");
    assert_eq!(world.body.variant_sets[0].variants.len(), 2);
    assert_eq!(world.body.children.len(), 2);
    let keys: Vec<&str> = world
        .metadata
        .iter()
        .map(|item| item.key.as_str())
        .collect();
    for key in ["kind", "variantSets", "variants", "apiSchemas"] {
        assert!(keys.contains(&key), "{keys:?}");
    }
    let from_text = decode(text);
    let from_crate = decode_bytes(&crate_bytes);
    assert_eq!(from_text.ir().geometry, from_crate.ir().geometry);
    assert_eq!(from_text.ir().model, from_crate.ir().model);
}

#[test]
fn a_default_relationship_target_is_written_as_its_target_path() {
    use crate::text::syntax::{PathList, PropertySpec, RelationshipField};
    let text = "#usda 1.0\ndef Xform \"World\"\n{\n    rel binding.default = </World/Template>\n    def Xform \"Template\"\n    {\n    }\n}\n";
    let (crate_bytes, left_out) = with_context(text.as_bytes(), |ctx| {
        let layer = parse_layer(ctx, text.as_bytes()).expect("parse");
        write(&layer).expect("write")
    });
    assert!(left_out.is_empty(), "{left_out:?}");
    let (layer, _) = crate::test_support::with_root(&crate_bytes, |ctx, root| {
        crate::usdc::read(ctx, root).expect("read")
    });
    let targets: Vec<_> = layer.prims[0]
        .body
        .properties
        .iter()
        .filter_map(|property| match property {
            PropertySpec::Relationship(relationship) => Some(&relationship.field),
            PropertySpec::Attribute(_) => None,
        })
        .collect();
    assert_eq!(
        targets,
        [&RelationshipField::Targets(PathList::Paths(vec![
            "/World/Template".to_owned()
        ]))]
    );
    assert_eq!(
        decode(text).ir().model,
        decode_bytes(&crate_bytes).ir().model
    );
}

#[test]
fn an_empty_target_and_an_absolute_target_are_written() {
    use crate::text::syntax::{PathList, PropertySpec, RelationshipField};
    let text = "#usda 1.0\ndef Xform \"World\"\n{\n    rel targets = [<>, </Other>]\n}\n";
    let crate_bytes = with_context(text.as_bytes(), |ctx| {
        let layer = parse_layer(ctx, text.as_bytes()).expect("parse");
        write(&layer).expect("write").0
    });
    let (layer, _) = crate::test_support::with_root(&crate_bytes, |ctx, root| {
        crate::usdc::read(ctx, root).expect("read")
    });
    let PropertySpec::Relationship(relationship) = &layer.prims[0].body.properties[0] else {
        panic!("a relationship");
    };
    assert_eq!(
        relationship.field,
        RelationshipField::Targets(PathList::Paths(vec![String::new(), "/Other".to_owned(),]))
    );
}

#[test]
fn a_variant_name_can_hold_a_dot() {
    let text = "#usda 1.0\ndef Xform \"A\" (\n    variantSets = [\"lod\"]\n)\n{\n    variantSet \"lod\" = {\n        \"1.5\" {\n            custom int depth = 3\n        }\n    }\n}\n";
    let crate_bytes = with_context(text.as_bytes(), |ctx| {
        let layer = parse_layer(ctx, text.as_bytes()).expect("parse");
        write(&layer).expect("write").0
    });
    let (layer, _) = crate::test_support::with_root(&crate_bytes, |ctx, root| {
        crate::usdc::read(ctx, root).expect("read")
    });
    let [variant] = layer.prims[0].body.variant_sets[0].variants.as_slice() else {
        panic!("one variant");
    };
    assert_eq!(variant.name, "1.5");
    assert_eq!(variant.body.properties[0].name(), "depth");
}

fn written(text: &str) -> (Vec<u8>, Vec<String>) {
    with_context(text.as_bytes(), |ctx| {
        write(&parse_layer(ctx, text.as_bytes()).expect("parse")).expect("write")
    })
}

#[test]
fn numeric_list_metadata_is_written_with_its_values() {
    use crate::text::syntax::{MetaValue, Value};
    use crate::text::value::typed;
    for (list, type_name) in [
        ("[1, -2, 3]", "int"),
        ("[1, 3000000000]", "int64"),
        ("[0.5, 2]", "double"),
        ("[(1, 2), (3, 4.5)]", "double2"),
        ("[(1, 2, 3, 4)]", "int4"),
        ("[((1, 2), (3, 4.5))]", "matrix2d"),
    ] {
        let text = format!("#usda 1.0\ndef Xform \"A\" (\n    sizes = {list}\n)\n{{\n}}\n");
        let (bytes, left_out) = written(&text);
        assert!(left_out.is_empty(), "{list}: {left_out:?}");
        let (layer, unread) = crate::test_support::with_root(&bytes, |ctx, root| {
            crate::usdc::read(ctx, root).expect("read")
        });
        assert!(unread.is_empty(), "{unread:?}");
        let source = with_context(text.as_bytes(), |ctx| {
            parse_layer(ctx, text.as_bytes()).expect("parse")
        });
        let [expected, read] = [&source, &layer].map(|layer| {
            let MetaValue::Value(value) = &layer.prims[0].metadata[0].value else {
                panic!("{:?}", layer.prims[0].metadata);
            };
            let Value::Packed(packed) = value else {
                panic!("{value:?}");
            };
            (packed.rows, typed(value, type_name, true).expect("typed"))
        });
        assert_eq!(expected, read, "{list}");
    }
}

#[test]
fn a_metadata_list_with_no_written_form_is_left_out() {
    let (_, left_out) =
        written("#usda 1.0\ndef Xform \"A\" (\n    parts = [@a.usd@, @b.usd@]\n)\n{\n}\n");
    assert_eq!(left_out.len(), 1, "{left_out:?}");
}

#[test]
fn sample_times_in_a_double_array_read_as_a_double_vector_does() {
    use super::values::rep;
    use crate::usdc::value::ty;
    const DOUBLE: u8 = 9;
    let text = "#usda 1.0\ndef Xform \"A\"\n{\n    double size.timeSamples = {\n        1: 2,\n        3: 5,\n    }\n}\n";
    let (mut bytes, _) = written(text);
    let vector = rep(ty::DOUBLE_VECTOR, 0, false, false).to_le_bytes();
    let at = bytes
        .windows(16)
        .position(|window| window[..8] == 8_i64.to_le_bytes() && window[14..] == vector[6..])
        .expect("the sample times")
        + 8;
    bytes[at + 6..at + 8].copy_from_slice(&rep(DOUBLE, 0, true, false).to_le_bytes()[6..]);
    let (layer, _) = crate::test_support::with_root(&bytes, |ctx, root| {
        crate::usdc::read(ctx, root).expect("read")
    });
    let source = with_context(text.as_bytes(), |ctx| {
        parse_layer(ctx, text.as_bytes()).expect("parse")
    });
    let [expected, read] = [&source, &layer].map(|layer| {
        use crate::text::syntax::{AttributeField, PropertySpec};
        let PropertySpec::Attribute(attribute) = &layer.prims[0].body.properties[0] else {
            panic!("no attribute");
        };
        let AttributeField::TimeSamples(samples) = &attribute.field else {
            panic!("no samples");
        };
        samples
            .iter()
            .map(|sample| sample.time.float)
            .collect::<Vec<_>>()
    });
    assert_eq!(expected, read);
}
