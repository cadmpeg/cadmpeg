// SPDX-License-Identifier: Apache-2.0
//! Synthetic legacy design runs.

use crate::legacy_entity::{LegacyEntityRun, RunStreams, StoredRun, CATALOG_OPEN};

/// The runs of `data` whose records follow each other in the file.
pub(crate) fn parse_runs(data: &[u8]) -> Vec<LegacyEntityRun> {
    RunStreams::of(data)
        .runs()
        .iter()
        .filter_map(StoredRun::at_file_offsets)
        .collect()
}

/// The type token `E5 <length> <identity>` of the class that the entity
/// `number` of `document` defines.
pub(crate) fn class_link(document: &[u8; 16], number: u32) -> Vec<u8> {
    let mut identity = vec![0x11, 0x03];
    identity.extend(document);
    identity.extend(7_u32.to_le_bytes());
    identity.extend([5, 0, 0x09]);
    identity.extend(number.to_le_bytes());
    let mut token = vec![0xe5];
    token.extend(
        u32::try_from(identity.len())
            .expect("a short identity")
            .to_le_bytes(),
    );
    token.extend(identity);
    token
}

/// A run whose names are texts at first use and table references after it.
pub(crate) struct Run {
    pub(crate) bytes: Vec<u8>,
    names: Vec<String>,
    version: u8,
    big_endian: bool,
}

impl Run {
    /// A run whose stream header stores `texts`.
    pub(crate) fn new(texts: &[&str]) -> Self {
        Self::in_form(19, false, texts)
    }

    /// A run whose stream header states `version` and the byte order.
    pub(crate) fn in_form(version: u8, big_endian: bool, texts: &[&str]) -> Self {
        let mut run = Self {
            bytes: b"OSMN".to_vec(),
            names: Vec::new(),
            version,
            big_endian,
        };
        for text in texts {
            run.name(text);
        }
        let order = if big_endian { 0x81 } else { 0x82 };
        run.bytes.extend([0x81 + version, order, 0xfe, 0xd1, 0x78]);
        run.head("catalogManager", 0x74b);
        run
    }

    pub(crate) fn name(&mut self, name: &str) -> &mut Self {
        if let Some(index) = self.names.iter().position(|entry| entry == name) {
            if let Some(byte) = u8::try_from(index + 0x34).ok().filter(|byte| *byte < 0xfe) {
                self.bytes.push(byte);
            } else {
                self.bytes.push(0x32);
                let ordinal = u32::try_from(index + 1).expect("ordinal");
                self.bytes.extend(if self.big_endian {
                    ordinal.to_be_bytes()
                } else {
                    ordinal.to_le_bytes()
                });
            }
        } else {
            self.bytes
                .push(u8::try_from(name.len() + 1).expect("short name"));
            self.bytes.extend(name.as_bytes());
            self.names.push(name.to_owned());
        }
        self
    }

    /// The shortest token of `value`.
    pub(crate) fn selector(&mut self, value: u32) -> &mut Self {
        let low = value.to_le_bytes()[0];
        match value {
            0..=79 => self.bytes.push(0x81 + low),
            80..=5119 => {
                let page = u8::try_from(value / 256).expect("page");
                self.bytes.extend([0xd1 + page, low]);
            }
            _ => {
                self.bytes.push(0x80);
                self.bytes.extend(if self.big_endian {
                    value.to_be_bytes()
                } else {
                    value.to_le_bytes()
                });
            }
        }
        self
    }

    pub(crate) fn head(&mut self, class: &str, tag: u32) -> &mut Self {
        self.bytes.push(0x00);
        self.name(class).selector(tag);
        self.head_end();
        self.bytes.extend([0x00, 0x11, 0x00, 0x82]);
        self
    }

    /// A record head without a class.
    pub(crate) fn unnamed_head(&mut self, tag: u32) -> &mut Self {
        self.raw(&[0x00, 0x01]).selector(tag);
        self.head_end();
        self.raw(&[0x00, 0x11, 0x00, 0x82])
    }

    /// The other selectors and the stamp of a record head.
    fn head_end(&mut self) {
        self.selector(0x3f6e_f8dc);
        if self.version >= 14 {
            self.selector(0x3f6e_f843);
        }
        self.selector(0x5ac7_265d);
    }

    pub(crate) fn identity(&mut self, entity_id: u32) -> &mut Self {
        self.identity_with_lead(entity_id, 0x81)
    }

    pub(crate) fn identity_with_lead(&mut self, entity_id: u32, lead: u8) -> &mut Self {
        self.bytes.push(0xea);
        self.bytes.extend(entity_id.to_le_bytes());
        if self.version < 6 {
            return self;
        }
        if self.version >= 26 {
            self.bytes.push(0x00);
        }
        self.bytes.extend([lead, 0xfd, 0x90]);
        self
    }

    pub(crate) fn is_big_endian(&self) -> bool {
        self.big_endian
    }

    /// Append `bytes` as they are.
    pub(crate) fn raw(&mut self, bytes: &[u8]) -> &mut Self {
        self.bytes.extend(bytes);
        self
    }

    /// The bytes of a wide text, after its length.
    pub(crate) fn wide_text(&mut self, text: &str) -> &mut Self {
        self.names.push(text.to_owned());
        self.raw(text.as_bytes())
    }

    /// Close the run and open its object records.
    pub(crate) fn open_objects(&mut self) -> &mut Self {
        self.bytes.extend(CATALOG_OPEN);
        self.names.push("CATCatalogManager".to_owned());
        self.raw(&[0xfe; 3])
    }

    /// An identity whose record states the type token `stated`. An early
    /// version stores no lead before the token.
    pub(crate) fn typed_identity(&mut self, entity_id: u32, stated: &[u8]) -> &mut Self {
        self.raw(&[0xea]).raw(&entity_id.to_le_bytes());
        match self.version {
            0..=9 => {}
            10..=25 => self.bytes.push(0x81),
            _ => self.bytes.extend([0x00, 0x81]),
        }
        self.raw(stated)
    }

    /// A field that selects a record.
    pub(crate) fn object(&mut self, role: &str, tag: u32, flags: u8) -> &mut Self {
        self.name(role).selector(tag);
        self.bytes.extend([0xe8, flags, 0x17, 0x01, 0xfe, 0xfe]);
        self
    }

    /// The run and the catalog opener that closes it.
    pub(crate) fn closed(&self) -> Vec<u8> {
        let mut bytes = self.bytes.clone();
        bytes.extend(CATALOG_OPEN);
        bytes
    }

    /// The head of the value record that the next identity opens.
    pub(crate) fn value_head(&mut self, name: &str, tag: u32) -> &mut Self {
        self.bytes.push(0x02);
        self.name(name).selector(tag);
        self.head_end();
        self.bytes.extend([0x00, 0x01, 0x00, 0x82]);
        self
    }

    /// `FE <selector> <type>` and the byte that later versions store.
    pub(crate) fn descriptor(&mut self, kind: u8) -> &mut Self {
        self.bytes.extend([0xfe, 0x84, kind]);
        if self.version >= 13 {
            self.bytes.push(0x82);
        }
        self
    }

    pub(crate) fn real_value(&mut self, type_name: &str, value: f64) -> &mut Self {
        self.descriptor(0x96);
        self.name(type_name).real(value);
        self.bytes.push(0xfe);
        self
    }

    pub(crate) fn integer_value(&mut self, type_name: &str, value: u32) -> &mut Self {
        self.descriptor(0x92);
        self.name(type_name).selector(value);
        self.bytes.push(0xfe);
        self
    }

    /// A real, an integer, or a string that names no type.
    pub(crate) fn plain_real(&mut self, value: f64) -> &mut Self {
        self.descriptor(0x88);
        self.bytes.push(0xfe);
        self.real(value);
        self.bytes.push(0xfe);
        self
    }

    pub(crate) fn plain_integer(&mut self, value: u32) -> &mut Self {
        self.descriptor(0x9d);
        self.bytes.push(0xfe);
        self.selector(value);
        self.bytes.push(0xfe);
        self
    }

    pub(crate) fn string(&mut self, value: Option<&str>) -> &mut Self {
        self.descriptor(0x93);
        self.bytes.push(0xfe);
        match value {
            Some(value) => {
                self.name(value);
            }
            None => self.bytes.push(0x01),
        }
        self.bytes.push(0xfe);
        self
    }

    /// The short form where the value has one.
    fn real(&mut self, value: f64) {
        match [(1.0_f64, 0xe7), (0.0, 0xe8), (-1.0, 0xe9)]
            .into_iter()
            .find(|(unit, _)| unit.to_bits() == value.to_bits())
        {
            Some((_, byte)) => self.bytes.push(byte),
            None => {
                self.bytes.push(0xe6);
                self.bytes.extend(if self.big_endian {
                    value.to_be_bytes()
                } else {
                    value.to_le_bytes()
                });
            }
        }
    }

    pub(crate) fn reals(&mut self, role: &str, values: &[f64]) -> &mut Self {
        self.name(role).selector(7);
        self.bytes.extend([0xe8, 0xe0, 0x07, 0x01]);
        self.count(values.len());
        for value in values {
            self.real(*value);
        }
        self.bytes.push(0xfe);
        self
    }

    pub(crate) fn octets(&mut self, role: &str, octets: &[u8]) -> &mut Self {
        self.name(role).selector(7);
        self.bytes.extend([0xe8, 0xe0, 0x0a, 0x01]);
        self.count(octets.len());
        self.bytes.extend(octets);
        self.bytes.push(0xfe);
        self
    }

    fn count(&mut self, count: usize) {
        self.selector(u32::try_from(count).expect("count"));
        self.bytes.push(0x81);
    }

    pub(crate) fn integer(&mut self, role: &str, value: u32) -> &mut Self {
        self.name(role).selector(7);
        self.bytes.extend([0xe8, 0xc0, 0x1c, 0x01]);
        self.selector(value);
        self.bytes.push(0xfe);
        self
    }

    /// A field that stores one real.
    pub(crate) fn field_real(&mut self, role: &str, value: f64) -> &mut Self {
        self.name(role).selector(7);
        self.bytes.extend([0xe8, 0xc0, 0x07, 0x01]);
        self.real(value);
        self.bytes.push(0xfe);
        self
    }

    /// A field that stores one text.
    pub(crate) fn text(&mut self, role: &str, value: &str) -> &mut Self {
        self.name(role).selector(7);
        self.bytes.extend([0xe8, 0x00, 0x12, 0x01]);
        self.name(value);
        self.bytes.push(0xfe);
        self
    }
}
