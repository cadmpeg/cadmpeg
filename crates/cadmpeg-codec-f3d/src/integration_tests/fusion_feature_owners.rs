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

/// The scope of the second Sketch of `Comp1`, record 429, names the owner
/// collection of `Comp2` in place of its own: the sketch collection of `Comp1`
/// still lists the sketch.
#[test]
fn a_sketch_scope_that_contradicts_its_sketch_collection_is_charged() {
    const DESIGN: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";
    let archive = include_bytes!("../../../../corpus/f3d/combine_cross_component.f3d");
    let tail = |collection: u64| {
        let mut tail = 429_u32.to_le_bytes().to_vec();
        tail.extend([0; 8]);
        tail.push(1);
        tail.extend(collection.to_le_bytes());
        tail
    };
    let mut design = Vec::new();
    zip::ZipArchive::new(Cursor::new(&archive[..]))
        .unwrap()
        .by_name(DESIGN)
        .unwrap()
        .read_to_end(&mut design)
        .unwrap();
    let (own, other) = (tail(225), tail(288));
    let mut places = design
        .windows(own.len())
        .enumerate()
        .filter_map(|(at, window)| (window == own).then_some(at));
    let at = places.next().expect("the owner of the scope");
    assert!(places.next().is_none());
    design[at..at + other.len()].copy_from_slice(&other);

    for (bytes, charged) in [
        (archive.to_vec(), 0),
        (replaced(archive, DESIGN, &design), 1),
    ] {
        let result = decode(bytes);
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
        assert_eq!(feature.component.as_ref(), Some(&component.id));
        let losses = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::ScopeSketchOwnerMismatch.kind())
            .count();
        assert_eq!(losses, charged);
    }
}
