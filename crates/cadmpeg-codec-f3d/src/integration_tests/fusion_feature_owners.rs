// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves with a feature of one component stored after the records of
//! another, or with result bodies in another component than the feature.

use std::io::{Cursor, Read};

use cadmpeg_ir::ids::ProductDefinitionId;

use super::configuration_wire::replaced;
use super::decode;
use crate::loss::F3dLossCode;

/// The root definition, and the component of the feature whose scope has the
/// record index `scope`.
fn owner(bytes: &[u8], scope: u32) -> (ProductDefinitionId, Option<ProductDefinitionId>) {
    let result = decode(bytes.to_vec());
    let ir = result.ir();
    let suffix = format!(":{scope}");
    let mut features = ir
        .design
        .features
        .iter()
        .filter(|feature| feature.id.as_str().ends_with(&suffix));
    let feature = features.next().expect("the feature of the scope");
    assert!(features.next().is_none());
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !format!("{:?}", loss.code).contains("scope.owner")));
    (
        ir.design.scopes[0].definition.clone(),
        feature.component.clone(),
    )
}

/// The second occurrence of A is inserted into the root after component B.
#[test]
fn a_copied_occurrence_belongs_to_the_component_it_is_inserted_into() {
    let (root, owner) = owner(
        include_bytes!("../../../../corpus/f3d/occurrence_moved_second_instance.f3d"),
        525,
    );
    assert_eq!(owner, Some(root));
}

/// The target of the Combine is a body of the root, and the new component lists
/// the feature.
#[test]
fn a_combine_into_a_new_component_belongs_to_that_component() {
    let (root, owner) = owner(
        include_bytes!("../../../../corpus/f3d/combine_new_component.f3d"),
        456,
    );
    assert!(owner.is_some_and(|owner| owner != root));
}

/// `bytes` with its one run of `from` replaced by `to`, of the same length.
fn edited(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len());
    let mut places = bytes
        .windows(from.len())
        .enumerate()
        .filter_map(|(at, window)| (window == from).then_some(at));
    let at = places.next().expect("the edited run");
    assert!(places.next().is_none());
    let mut bytes = bytes.to_vec();
    bytes[at..at + to.len()].copy_from_slice(to);
    bytes
}

/// The bytes of a local reference to `target`.
fn reference(target: u64) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend(target.to_le_bytes());
    bytes.extend([0; 2]);
    bytes
}

/// `Comp1` owns the collection 225 of the Sketch scope 429 and the sketch
/// collection 207, which lists the sketches of the scopes 333 and 429. The
/// sketch collection keeps the feature where the scope names the collection 288
/// of `Comp2`, and where the sketch collection names the root component 3 or no
/// component.
#[test]
fn a_sketch_scope_that_contradicts_its_sketch_collection_is_charged() {
    const DESIGN: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";
    let archive = include_bytes!("../../../../corpus/f3d/combine_cross_component.f3d");
    let mut design = Vec::new();
    zip::ZipArchive::new(Cursor::new(&archive[..]))
        .unwrap()
        .by_name(DESIGN)
        .unwrap()
        .read_to_end(&mut design)
        .unwrap();
    let scope = |owner: u64| {
        let mut bytes = 429_u32.to_le_bytes().to_vec();
        bytes.extend([0; 8]);
        bytes.extend(reference(owner));
        bytes
    };
    let sketches = |mut owner: Vec<u8>| {
        owner.extend([3, 0, 0, 0]);
        owner.extend(*b"310");
        owner.extend(208_u32.to_le_bytes());
        owner
    };
    let listed = sketches(reference(202));
    for (name, design, in_component, charged) in [
        ("as saved", design.clone(), true, 0),
        (
            "the scope names Comp2",
            edited(&design, &scope(225), &scope(288)),
            true,
            1,
        ),
        (
            "the sketch collection names the root",
            edited(&design, &listed, &sketches(reference(3))),
            false,
            2,
        ),
        (
            "the sketch collection names no component",
            edited(&design, &listed, &sketches(vec![0; 11])),
            false,
            2,
        ),
    ] {
        let result = decode(replaced(archive, DESIGN, &design));
        let ir = result.ir();
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.id.as_str().ends_with(":429"))
            .expect("the Sketch feature");
        let component = ir
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.label.as_deref() == Some("Comp1"))
            .expect("Comp1");
        let expected = if in_component {
            &component.id
        } else {
            &ir.design.scopes[0].definition
        };
        assert_eq!(feature.component.as_ref(), Some(expected), "{name}");
        let losses = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::ScopeSketchOwnerMismatch.kind())
            .count();
        assert_eq!(losses, charged, "{name}");
    }
}
