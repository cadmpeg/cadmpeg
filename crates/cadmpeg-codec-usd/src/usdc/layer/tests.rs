// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use super::build;
use crate::test_support::with_root;
use crate::text::syntax::Layer;
use crate::usdc::sections::{
    Field, PathNode, Spec, Structure, ATTRIBUTE, FIELD_RUN_END, PRIM, PSEUDO_ROOT, RELATIONSHIP,
};
use crate::usdc::write::values::rep;

const BOOL: u8 = 1;
const TOKEN: u8 = 11;

/// A spec: parent path, element, whether a property, spec type, and fields.
type SpecRow<'t> = (usize, &'t str, bool, u32, &'t [(&'t str, u64)]);

/// Reads a layer of `specs`. Path 0 is the root path. A parent is a path index.
fn read(specs: &[SpecRow<'_>], without_spec: &[usize]) -> (Layer, BTreeSet<&'static str>) {
    with_root(&[0; 8], |ctx, file| {
        let mut structure = Structure {
            version: [0, 8, 0],
            file,
            tokens: Vec::new(),
            strings: Vec::new(),
            fields: Vec::new(),
            field_sets: vec![FIELD_RUN_END],
            paths: vec![Some(PathNode {
                parent: None,
                element: 0,
                property: false,
            })],
            specs: vec![Spec {
                path: 0,
                field_set: 0,
                kind: PSEUDO_ROOT,
            }],
        };
        for (parent, element, property, kind, fields) in specs {
            let path = structure.paths.len();
            structure.paths.push(Some(PathNode {
                parent: Some(*parent),
                element: structure.tokens.len(),
                property: *property,
            }));
            structure.tokens.push((*element).to_owned());
            let field_set = structure.field_sets.len();
            for (name, value) in *fields {
                structure
                    .field_sets
                    .push(u32::try_from(structure.fields.len()).unwrap());
                structure.fields.push(Field {
                    token: structure.tokens.len(),
                    rep: *value,
                });
                structure.tokens.push((*name).to_owned());
            }
            structure.field_sets.push(FIELD_RUN_END);
            if !without_spec.contains(&path) {
                structure.specs.push(Spec {
                    path,
                    field_set,
                    kind: *kind,
                });
            }
        }
        build(ctx, &structure).unwrap()
    })
}

#[test]
fn a_spec_outside_the_spec_tree_is_reported() {
    let world = (0, "World", false, PRIM, &[][..]);
    let part = (1, "Part", false, PRIM, &[][..]);
    let (layer, unread) = read(&[world, part], &[]);
    assert_eq!(layer.prims[0].body.children.len(), 1);
    assert!(unread.is_empty(), "{unread:?}");
    let (layer, unread) = read(&[world, part], &[1]);
    assert!(layer.prims.is_empty());
    assert!(!unread.is_empty());
    // A property of the pseudo-root has no place in a layer.
    let (_, unread) = read(&[(0, "size", true, ATTRIBUTE, &[])], &[]);
    assert!(!unread.is_empty());
}

#[test]
fn a_known_field_with_a_value_of_another_type_is_reported() {
    let flag = rep(BOOL, 1, false, true);
    let token = rep(TOKEN, 0, false, true);
    let prim = [
        ("specifier", flag),
        ("typeName", flag),
        ("primChildren", flag),
        ("properties", flag),
        ("variantSetChildren", flag),
        ("primOrder", flag),
        ("propertyOrder", flag),
        ("documentation", flag),
        ("comment", flag),
        ("displayUnit", flag),
    ];
    let attribute = [
        ("typeName", flag),
        ("custom", token),
        ("variability", flag),
        ("timeSamples", flag),
        ("connectionPaths", flag),
    ];
    let relationship = [
        ("custom", token),
        ("variability", flag),
        ("targetPaths", flag),
    ];
    for (kind, fields) in [
        (PRIM, &prim[..]),
        (ATTRIBUTE, &attribute[..]),
        (RELATIONSHIP, &relationship[..]),
    ] {
        for field in fields {
            let fields = std::slice::from_ref(field);
            let (_, unread) = if kind == PRIM {
                read(&[(0, "A", false, PRIM, fields)], &[])
            } else {
                read(
                    &[(0, "A", false, PRIM, &[]), (1, "p", true, kind, fields)],
                    &[],
                )
            };
            assert!(!unread.is_empty(), "{kind} {}", field.0);
        }
    }
}
