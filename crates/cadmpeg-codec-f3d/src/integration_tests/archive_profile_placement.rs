// SPDX-License-Identifier: Apache-2.0
//! The placement at the pick of a profile that a document of a `.f3z` archive
//! takes from another component.

use std::io::Cursor;

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::F3dCodec;

const MEMBER: &str = "part.f3d";

fn decode(bytes: &[u8]) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the fixture")
}

/// Each `f3d:ProfilePlacement` with the identity of its feature.
fn placements(result: &DecodeResult) -> Vec<(&str, &FrameValue)> {
    result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| {
            let options = match &feature.definition.operation {
                FeatureOperation::Extrude(extrude) => &extrude.native_options,
                FeatureOperation::Revolve(revolve) => &revolve.native_options,
                _ => return None,
            };
            let (_, option) = options
                .iter()
                .find(|(name, _)| name.as_str() == "f3d:ProfilePlacement")?;
            let NativeOption::Frame(frame) = option else {
                panic!("a frame: {option:?}");
            };
            Some((feature.id.as_str(), frame))
        })
        .collect()
}

#[test]
fn a_document_in_an_archive_states_the_placement_that_it_states_alone() {
    let documents: [&[u8]; 2] = [
        include_bytes!("../../../../corpus/f3d/extrude_root_sketch_nested_moved.f3d"),
        include_bytes!("../../../../corpus/f3d/revolve_root_sketch_moved.f3d"),
    ];
    let root = f3d_without_brep("assembly-design", "root.f3d", &[(MEMBER, XREF_ROLE)]);
    for document in documents {
        let alone = decode(document);
        let archived = decode(&f3z_archive(
            "root.f3d",
            &[("root.f3d", &root), (MEMBER, document)],
        ));
        let validation = cadmpeg_check::validate::validate_neutral(archived.ir()).unwrap();
        assert!(validation.is_ok(), "{validation:#?}");
        let expected = placements(&alone);
        assert!(!expected.is_empty());
        let held = placements(&archived);
        for (_, frame) in expected {
            let (feature, _) = held
                .iter()
                .find(|(_, held)| *held == frame)
                .unwrap_or_else(|| panic!("{frame:?} in {held:?}"));
            assert!(feature.contains(MEMBER), "{feature}");
            assert!(!archived.report().losses.iter().any(|loss| {
                loss.message.contains(feature) && loss.message.contains("the component that holds")
            }));
        }
    }
}
