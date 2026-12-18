// SPDX-License-Identifier: Apache-2.0
//! Lanes whose edge-selection vectors hold identity hops, and a lane that holds
//! an identity-reference object (`sldprt.md` §2.3).

use crate::layout::identity_reference_header::MARKER_VALUE;
use crate::records::{FeatureInputClass, FeatureInputEdgeSelection, FeatureInputLane};

/// The class tag of `moFR_c` in the lane.
const RECORD_TAG: u16 = 0x8123;

/// The tag of the `moFR_c` object that a reference's one hop declares in place.
const FR_RECORD_TAG: u16 = 290;

/// The hop count of an identity-reference object of one hop.
const FACE_REF_HOPS: u32 = 1;

/// The selector that an identity-reference object of a face writes.
const FACE_REF_SELECTOR: u32 = 0x0000_0200;

/// The map index of the one `moExtObject_c` object.
const DOCUMENT: u16 = 0x0131;

/// How a hop writes its class: in place, or by its map index.
#[derive(Clone, Copy)]
pub(crate) enum Class<'a> {
    Declared(&'a str),
    Tag(u16),
}

/// A hop: its class, its producer and time stamp, and its own words.
pub(crate) type Hop<'a> = (Class<'a>, [u32; 2], &'a [u32]);

/// The lane under construction.
pub(crate) struct EdgeLane(FeatureInputLane);

impl EdgeLane {
    pub(crate) fn new() -> Self {
        Self(FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: Vec::new().into(),
            classes: Vec::new(),
            names: Vec::new(),
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        })
    }

    /// Open the stream as a compound-file part's `ResolvedFeatures` stream
    /// does: a u16 and the declaration of `class`.
    pub(crate) fn compound_opening(&mut self, class: &str) -> &mut Self {
        self.0.native_payload.extend([0; 2]);
        self.declare(class)
    }

    pub(crate) fn declare(&mut self, name: &str) -> &mut Self {
        let at = self.stream_len();
        self.0.classes.push(FeatureInputClass {
            id: format!("class:{at}"),
            parent: "lane".into(),
            ordinal: u32::try_from(self.0.classes.len()).unwrap(),
            offset: u64::try_from(at).unwrap(),
            name: name.into(),
        });
        self.record(name)
    }

    /// Write the declaration of the record class `name`, which takes no class
    /// index.
    fn record(&mut self, name: &str) -> &mut Self {
        let payload = &mut self.0.native_payload;
        payload.extend([0xff, 0xff, 1, 0]);
        payload.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
        payload.extend(name.bytes());
        self
    }

    fn words(&mut self, words: &[u32]) {
        for word in words {
            self.0.native_payload.extend(word.to_le_bytes());
        }
    }

    /// Append the words `words` to the stream.
    pub(crate) fn append_words(&mut self, words: &[u32]) -> &mut Self {
        self.words(words);
        self
    }

    /// Append the bytes `bytes` to the stream.
    pub(crate) fn append_bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.native_payload.extend_from_slice(bytes);
        self
    }

    /// The length of the stream.
    pub(crate) fn stream_len(&self) -> usize {
        self.0.native_payload.len()
    }

    /// Pad the stream with zeros to `len` bytes.
    pub(crate) fn pad_to(&mut self, len: usize) -> &mut Self {
        let at = self.stream_len();
        assert!(at <= len, "a stream of {at} bytes cannot pad back to {len}");
        self.0.native_payload.resize(len, 0);
        self
    }

    /// Write the identity-reference object `class` at the end of the stream. Its
    /// one hop is of the class `hop`, declared in place, and its `moFR_c` object
    /// names the producer `producer` at the time stamp `timestamp` with the own
    /// words `own`.
    pub(crate) fn face_ref(
        &mut self,
        class: &str,
        hop: &str,
        [producer, timestamp]: [u32; 2],
        own: &[u32],
    ) {
        self.declare(class);
        // The 38-byte header: u32 `1`, u32 `0`, the hop count, the selector,
        // the record identifier, the marker and u16 `0`.
        self.words(&[1, 0, FACE_REF_HOPS, FACE_REF_SELECTOR, 0]);
        self.0.native_payload.extend(MARKER_VALUE);
        self.0.native_payload.extend(0_u16.to_le_bytes());
        self.declare(hop);
        self.0.native_payload.extend(0_u16.to_le_bytes());
        self.record("moFR_c");
        self.0.native_payload.extend(FR_RECORD_TAG.to_le_bytes());
        self.words(&[producer, timestamp]);
        self.words(own);
    }

    /// The vector of the record `record` whose entries are `hops`, a null
    /// one where `None`, whose path holds `locals` and whose edge lies in the
    /// result of the record `owner`.
    pub(crate) fn vector(
        &mut self,
        record: &str,
        owner: Option<&str>,
        locals: &[u32],
        hops: &[Option<Hop<'_>>],
    ) -> &mut Self {
        self.words(&[1, 0, u32::try_from(hops.len()).unwrap(), 0x0204, 7]);
        let offset = self.0.native_payload.len();
        self.0.native_payload.extend(MARKER_VALUE);
        self.0.native_payload.extend([0; 2]);
        for hop in hops {
            let Some((class, [producer, timestamp], own)) = hop else {
                self.0.native_payload.extend([0; 2]);
                continue;
            };
            match class {
                Class::Declared(name) => {
                    self.declare(name);
                }
                Class::Tag(index) => self.0.native_payload.extend((0x8000 | index).to_le_bytes()),
            }
            for half in [0, RECORD_TAG, DOCUMENT] {
                self.0.native_payload.extend(half.to_le_bytes());
            }
            self.words(&[*producer, *timestamp]);
            self.words(own);
        }
        self.words(&[0, 0]);
        self.0.edge_selections.push(FeatureInputEdgeSelection {
            id: format!("vector:{offset}"),
            parent: "lane".into(),
            ordinal: u32::try_from(self.0.edge_selections.len()).unwrap(),
            offset: u64::try_from(offset).unwrap(),
            object_name_ref: "name".into(),
            feature_ref: record.into(),
            local_edge_ids: locals.to_vec(),
            components: Vec::new(),
            references: Vec::new(),
            producer_feature_refs: Vec::new(),
            terminal_feature_ref: owner.map(str::to_owned),
            mark_reference: false,
        });
        self
    }

    pub(crate) fn lane(&self) -> FeatureInputLane {
        self.0.clone()
    }
}
