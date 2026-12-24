// SPDX-License-Identifier: Apache-2.0

use std::io::{Cursor, Write};

use super::*;
use crate::records::entity_header::{BaseTypeGuid, SegmentTypeData};
use crate::records::identity::ReferenceRun;
use crate::test_support::{indexed_header, push_reference_u64};

const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
/// Where [`DesignParameterScope::empty`] places its paired record.
const PAIRED: usize = 128;
const SCOPE: u32 = 90;
const COMPANION: u32 = 80;
const PART: Owner = Owner {
    component: 20,
    context: 21,
    collection: 22,
};
const LAST: Owner = Owner {
    component: 30,
    context: 31,
    collection: 32,
};

/// The three records that link an owner collection to its component.
#[derive(Clone, Copy)]
struct Owner {
    component: u32,
    context: u32,
    collection: u32,
}

/// A stream of one joint scope and two components, the scope in the
/// collection of [`PART`].
#[derive(Clone, Copy)]
struct Stream {
    typed: bool,
    named: u32,
    /// The last of the eight bytes before the owner reference of the scope.
    separator: u8,
    /// The bytes between a context and its collection.
    gap: usize,
    owners: [Owner; 2],
    context_version: u32,
    collection_version: u32,
}

const STORED: Stream = Stream {
    typed: false,
    named: PART.collection,
    separator: 0,
    gap: 0,
    owners: [PART, LAST],
    context_version: 2,
    collection_version: 0,
};

impl Stream {
    fn reference(&self, out: &mut Vec<u8>, target: u32, guid: &str) {
        if !self.typed {
            return push_reference_u64(out, u64::from(target));
        }
        out.push(1);
        out.extend(u64::from(target).to_le_bytes());
        out.extend(36_u32.to_le_bytes());
        out.extend(guid.as_bytes());
        out.extend([0; 2]);
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = Vec::new();
        indexed_header(&mut out, *b"285", SCOPE);
        out.resize(PAIRED, 0);
        indexed_header(&mut out, *b"286", SCOPE);
        out.extend([0; 7]);
        out.push(self.separator);
        self.reference(&mut out, self.named, OWNER_TYPE);
        for owner in self.owners {
            indexed_header(&mut out, *b"290", owner.component);
            out.extend([0; 40]);
            indexed_header(&mut out, *b"291", owner.context);
            out.extend([0; 60]);
            self.reference(&mut out, owner.collection, OWNER_TYPE);
            self.reference(&mut out, COMPANION, CONTEXT_TYPE);
            indexed_header(&mut out, *b"292", owner.context);
            out.extend([0; 8]);
            self.reference(&mut out, owner.component, COMPONENT_TYPE);
            out.resize(out.len() + self.gap, 0);
            indexed_header(&mut out, *b"293", owner.collection);
            out.extend([0; 40]);
        }
        out
    }

    fn types(&self) -> Vec<SegmentType> {
        self.owners
            .iter()
            .flat_map(|owner| {
                [
                    (owner.component, COMPONENT_TYPE, 23),
                    (owner.context, CONTEXT_TYPE, self.context_version),
                    (owner.collection, OWNER_TYPE, self.collection_version),
                ]
            })
            .zip(0..)
            .map(|((entity, guid, version), offset)| {
                SegmentType::try_new(
                    format!(
                        "f3d:FusionAssetName[Active]/Design1/MetaStream.dat:design-type#{offset}"
                    ),
                    SegmentTypeData {
                        byte_offset: offset,
                        type_guid: guid.to_owned().try_into().unwrap(),
                        type_guid_offset: offset,
                        base_type_guid: BaseTypeGuid::Absent,
                        version,
                        version_offset: offset,
                        module: "Fusion".into(),
                        entities: ReferenceRun::unlocated(vec![u64::from(entity)]),
                    },
                )
                .unwrap()
            })
            .collect()
    }

    /// The component of each scope, where the one scope is a `kind`.
    fn components(&self, kind: DesignFeatureKind) -> Vec<Option<u32>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, options);
        zip.start_file(STREAM, options).unwrap();
        zip.write_all(&self.bytes()).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        let scopes = [DesignParameterScope::empty(
            &format!("f3d:{STREAM}:design-parameter-scope#0"),
            kind,
            SCOPE,
        )];
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            scope_components(scan, &scopes, &self.types())
        })
        .unwrap()
        .into_values()
        .collect()
    }
}

#[test]
fn a_scope_belongs_to_the_component_whose_context_names_its_owner_collection() {
    for kind in [
        DesignFeatureKind::Assemble,
        DesignFeatureKind::AsBuilt,
        DesignFeatureKind::GeometricRelationship,
        DesignFeatureKind::Extrude,
        DesignFeatureKind::BaseFeature,
        DesignFeatureKind::JointOrigin,
    ] {
        for typed in [false, true] {
            for owner in [PART, LAST] {
                let stream = Stream {
                    typed,
                    named: owner.collection,
                    ..STORED
                };
                assert_eq!(
                    stream.components(kind.clone()),
                    [Some(owner.component)],
                    "typed {typed}"
                );
            }
        }
    }
}

#[test]
fn a_scope_without_one_owner_collection_of_a_component_has_no_component() {
    let cases = [
        ("the reference names no collection", {
            let named = PART.component;
            Stream { named, ..STORED }
        }),
        ("the paired record holds another byte", {
            let separator = 1;
            Stream {
                separator,
                ..STORED
            }
        }),
        ("the collection does not follow its context", {
            let gap = 1;
            Stream { gap, ..STORED }
        }),
        ("the context has another version", {
            let context_version = 3;
            Stream {
                context_version,
                ..STORED
            }
        }),
        ("the collection has another version", {
            let collection_version = 1;
            Stream {
                collection_version,
                ..STORED
            }
        }),
        ("the reference names the context", {
            let named = PART.context;
            Stream { named, ..STORED }
        }),
    ];
    for (case, stream) in cases {
        assert_eq!(
            stream.components(DesignFeatureKind::Assemble),
            [None],
            "{case}"
        );
    }
}
