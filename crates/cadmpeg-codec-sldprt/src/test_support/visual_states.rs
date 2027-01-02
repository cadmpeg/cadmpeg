// SPDX-License-Identifier: Apache-2.0
//! `ThirdPtyStore/VisualStates` streams for crate tests.

use std::collections::HashMap;

use super::{cstring, put_class_declaration};
use cadmpeg_test_support::bytes::push_fields;

const VERSION: u32 = 14_000;
/// A `swVersion` whose colours can end as those of an earlier version do.
const MIXED_VERSION: u32 = 12_000;
const COLOUR: &str = "visStateVisualPropertiesAttribute_c";
const VISIBILITY: &str = "visStateVisualStateAttribute_c";

/// The colour that a component has in one display state.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Shown {
    /// No colour of its own.
    Nothing,
    /// A colour written in place.
    Rgb([u8; 3]),
    /// The colour of the appearance that a cosmetic thread has.
    Thread([u8; 3]),
    /// The attribute that the component before states at this place of its list.
    Before(usize),
    /// The base colour of a texture image with this path.
    Image([u8; 3], &'static str),
    /// No entry for the display state.
    Absent,
}

/// A display state: its key and its name.
pub(crate) type State<'a> = (u32, &'a str);

/// A stream that numbers its classes and its objects as an MFC archive does.
#[derive(Clone)]
pub(crate) struct VisualStates {
    version: u32,
    /// Whether a colour of [`MIXED_VERSION`] ends as an earlier one does.
    earlier_end: bool,
    /// Whether each colour has an appearance.
    appearance: bool,
    bytes: Vec<u8>,
    classes: HashMap<&'static str, u16>,
    next: u16,
    keys: Vec<u32>,
    states_at: usize,
    count_at: usize,
    count: u32,
    before: Vec<u16>,
    /// The bytes that the end of the stream lacks.
    cut: usize,
    /// How far the stated number of components is above the real one.
    excess: i32,
    /// Whether the end of a face stands before its table.
    face_end: bool,
    /// The number of strings that the end of the stream states.
    strings: u32,
}

impl VisualStates {
    /// `shown` has the identifier of each configuration and the key of the state that it shows.
    pub(crate) fn new(shown: &[(u32, u32)], states: &[State<'_>]) -> Self {
        Self::of_version(VERSION, shown, states)
    }

    pub(crate) fn of_version(version: u32, shown: &[(u32, u32)], states: &[State<'_>]) -> Self {
        let mut stream = Self {
            version,
            earlier_end: false,
            appearance: false,
            bytes: Vec::new(),
            classes: HashMap::new(),
            next: 1,
            keys: states.iter().map(|(key, _)| *key).collect(),
            states_at: 0,
            count_at: 0,
            count: 0,
            before: Vec::new(),
            cut: 0,
            excess: 0,
            face_end: true,
            strings: 0,
        };
        stream.words(&[version, 0]);
        stream.object("visStateKeyData_c");
        stream.words(&[5, 1, u32::try_from(shown.len()).unwrap()]);
        for (configuration, key) in shown {
            stream.words(&[*configuration, *key, 1]);
        }
        stream.states_at = stream.bytes.len();
        stream.words(&[u32::try_from(states.len()).unwrap()]);
        for (key, name) in states {
            stream.words(&[*key]);
            stream.bytes.extend(cstring(name));
            let words = match version {
                8000.. => 3,
                6000.. => 2,
                _ => 1,
            };
            stream.words(&[0; 3][..words]);
        }
        stream.words(&[0]);
        stream.count_at = stream.bytes.len();
        stream.words(&[0]);
        stream
    }

    /// One configuration that shows one display state.
    pub(crate) fn single() -> Self {
        Self::new(&[(0, 1)], &[(1, "<Default>_Display State 1")])
    }

    pub(crate) fn without_the_last(mut self, bytes: usize) -> Self {
        self.cut = bytes;
        self
    }

    /// States a number of display states that the stream cannot hold.
    pub(crate) fn with_unread_list(mut self) -> Self {
        self.bytes[self.states_at..self.states_at + 4].fill(0xff);
        self
    }

    pub(crate) fn with_excess_count(mut self, excess: i32) -> Self {
        self.excess = excess;
        self
    }

    /// The table of each face that comes after this follows the object of the face at once.
    pub(crate) fn without_face_end(mut self) -> Self {
        self.face_end = false;
        self
    }

    pub(crate) fn with_string_count(mut self, strings: u32) -> Self {
        self.strings = strings;
        self
    }

    /// A component of a class that the reader does not know.
    pub(crate) fn unknown(mut self) -> Self {
        self.count += 1;
        self.object("moCompUnknown_c");
        self.words(&[7; 9]);
        self
    }

    pub(crate) fn with_earlier_end(mut self) -> Self {
        assert!(self.version >= MIXED_VERSION);
        self.earlier_end = true;
        self
    }

    pub(crate) fn with_appearance(mut self) -> Self {
        self.appearance = true;
        self
    }

    pub(crate) fn part(mut self, shown: &[Shown]) -> Self {
        self.component("moCompHolder_c", 0, 0);
        self.table(shown);
        self
    }

    pub(crate) fn feature(mut self, source: u32, timestamp: u32, shown: &[Shown]) -> Self {
        self.component("moCompFeature_c", 0, 0);
        self.words(&[source, timestamp]);
        self.table(shown);
        self
    }

    /// A body without a reference that lists `bodies`.
    pub(crate) fn body(self, bodies: &[u32], shown: &[Shown]) -> Self {
        self.body_of("moCompSolidBody_c", 0, 0, bodies, shown)
    }

    /// The solid body with `identity`.
    pub(crate) fn solid_body(self, identity: u32, shown: &[Shown]) -> Self {
        self.body_of("moCompSolidBody_c", 0, identity, &[], shown)
    }

    /// The surface body with `identity`.
    pub(crate) fn surface_body(self, identity: u32, shown: &[Shown]) -> Self {
        self.body_of("moCompSurfaceBody_c", 4, identity, &[], shown)
    }

    fn body_of(
        mut self,
        class: &'static str,
        kind: u8,
        identity: u32,
        bodies: &[u32],
        shown: &[Shown],
    ) -> Self {
        self.component(class, kind, identity);
        self.bytes.extend([0; 2]);
        self.words(&[u32::try_from(bodies.len()).unwrap()]);
        self.words(bodies);
        self.words(&[u32::MAX, 0, 0]);
        self.table(shown);
        self
    }

    /// The face that the end face identity with `producer`, `timestamp` and the words `own` names.
    pub(crate) fn face(
        mut self,
        [producer, timestamp]: [u32; 2],
        own: [u32; 3],
        shown: &[Shown],
    ) -> Self {
        self.component("moCompFace_c", 0, 9);
        self.bytes.push(0);
        self.object("moFaceRef_c");
        push_fields(
            &mut self.bytes,
            "u32:1 u32:0 u32:1 00 02 00 00 u32:7 7d c3 94 25 ad 49 b2 54 7d c3 94 25 ad 49 b2 54 00 00",
        );
        self.object("moEndFace3IntSurfIdRep_c");
        self.bytes.extend([0; 2]);
        self.object("moFR_c");
        self.object("moExtObject_c");
        self.object("moCStringHandle_c");
        self.bytes.extend(cstring("C:\\part.SLDPRT"));
        self.object("moCStringHandle_c");
        self.bytes.extend(cstring("part"));
        self.bytes.extend([2, 0, 0]);
        self.words(&[timestamp]);
        if self.version >= 9_000 {
            self.bytes.extend(cstring(""));
            self.bytes.extend(cstring(""));
        }
        self.bytes.extend([0; 17]);
        self.bytes.extend(cstring("Default"));
        let end = if self.version < 17_000 { 12 } else { 16 };
        self.bytes.resize(self.bytes.len() + end, 0);
        self.words(&[producer, timestamp]);
        self.words(&own);
        if self.version < 10_000 {
            self.bytes.extend([0; 8]);
        } else if self.version < VERSION {
            self.bytes.extend([0; 12]);
        } else {
            self.bytes.extend([0; 10]);
            self.words(&[VERSION]);
            self.bytes.extend([0; 8]);
        }
        if self.face_end {
            self.bytes.extend([0; 2]);
        }
        self.table(shown);
        self
    }

    /// A face in the form that the search for records finds: the identity object stands directly
    /// before the table of colours. The first component has to state a colour.
    pub(crate) fn searched_face(
        mut self,
        [producer, timestamp]: [u32; 2],
        own: [u32; 3],
        shown: &[Shown],
    ) -> Self {
        self.count += 1;
        self.object("moCompFace_c");
        self.words(&[0]);
        push_fields(&mut self.bytes, "u16:0 u16:0x8041 u16:0x0044");
        self.words(&[producer, timestamp]);
        self.words(&own);
        self.words(&[0; 3]);
        self.table(shown);
        self
    }

    pub(crate) fn bytes(mut self) -> Vec<u8> {
        let count = self.count.checked_add_signed(self.excess).unwrap();
        self.bytes[self.count_at..self.count_at + 4].copy_from_slice(&count.to_le_bytes());
        self.words(&[0, self.strings]);
        self.bytes.truncate(self.bytes.len() - self.cut);
        self.bytes
    }

    fn words(&mut self, words: &[u32]) {
        for word in words {
            self.bytes.extend(word.to_le_bytes());
        }
    }

    /// Opens an object of `class` and gives its index.
    fn object(&mut self, class: &'static str) -> u16 {
        if let Some(index) = self.classes.get(class) {
            self.bytes.extend((0x8000 | index).to_le_bytes());
        } else {
            put_class_declaration(&mut self.bytes, 1, class);
            self.classes.insert(class, self.next);
            self.next += 1;
        }
        let index = self.next;
        self.next += 1;
        index
    }

    fn component(&mut self, class: &'static str, kind: u8, identity: u32) {
        self.count += 1;
        self.object(class);
        self.object("moUnitComponent_c");
        self.bytes.extend([0, 0, 0, kind, 0, 0, 0]);
        self.words(&[identity, identity]);
        self.bytes.extend([0; 28]);
        if self.version < 11_000 {
            return;
        }
        self.bytes.extend([0xff; 16]);
        self.bytes.extend(match self.version {
            13_000.. => &[0; 20][..],
            12_000.. => &[0; 16],
            _ => &[0; 8],
        });
        if self.version >= 17_000 {
            self.words(&[self.version]);
        }
    }

    fn table(&mut self, shown: &[Shown]) {
        assert_eq!(shown.len(), self.keys.len());
        let keys = self.keys.clone();
        let absent = |shown: &Shown| matches!(shown, Shown::Absent);
        let entries = shown.iter().filter(|shown| !absent(shown)).count();
        self.words(&[u32::try_from(entries).unwrap()]);
        let before = std::mem::take(&mut self.before);
        for (key, shown) in keys.into_iter().zip(shown) {
            if absent(shown) {
                continue;
            }
            self.words(&[key, 2]);
            let attribute = match shown {
                Shown::Absent => continue,
                Shown::Before(place) => {
                    self.bytes.extend(before[*place].to_le_bytes());
                    before[*place]
                }
                Shown::Nothing => {
                    let index = self.object(COLOUR);
                    self.words(&[1]);
                    self.bytes.extend([0; 2]);
                    index
                }
                Shown::Rgb(rgb) => {
                    let index = self.object(COLOUR);
                    self.words(&[1]);
                    self.colour(*rgb, "", None);
                    index
                }
                Shown::Thread(rgb) => {
                    let index = self.object(COLOUR);
                    self.words(&[1]);
                    self.colour(*rgb, "Thread", None);
                    index
                }
                Shown::Image(rgb, image) => {
                    let index = self.object(COLOUR);
                    self.words(&[1]);
                    self.colour(*rgb, "", Some(image));
                    index
                }
            };
            self.before.push(attribute);
            self.object(VISIBILITY);
            self.words(&[1, 1, 6, 1, 0]);
        }
    }

    fn colour(&mut self, [r, g, b]: [u8; 3], name: &str, image: Option<&str>) {
        self.object("moVisualProperties_c");
        self.bytes.extend([r, g, b, 0]);
        self.words(&[0, 0x00c0_c0c0]);
        self.bytes.extend(cstring(name));
        self.bytes.extend(cstring("Steel"));
        self.bytes.extend([0; 48]);
        self.words(&[u32::from(image.is_some())]);
        if let Some(image) = image {
            self.bytes.extend([0; 16 + 88]);
            self.bytes.extend(cstring(image));
            self.bytes.extend([0; 6 + 16]);
        }
        let words = if image.is_some() && self.version >= 15_000 {
            6
        } else {
            5
        };
        self.words(&[0; 6][..words]);
        self.bytes.extend(cstring(""));
        self.words(&[1, u32::from(self.appearance)]);
        if self.appearance {
            self.words(&[1, 8]);
            self.bytes.extend(cstring("satin steel"));
            self.bytes.extend([0; 81]);
            self.bytes.extend(cstring("steel.p2m"));
            self.bytes.extend([0; 12]);
            self.bytes.extend(cstring(""));
            let gap = if self.version < 6000 { 68 } else { 76 };
            self.bytes.extend(&[0; 76][..gap]);
            if self.version >= 13_000 {
                self.bytes.extend(cstring(""));
                self.words(&[0]);
            }
            if (13_000..19_000).contains(&self.version) {
                self.bytes
                    .extend([cstring(""), cstring(""), cstring("")].concat());
                self.bytes.extend([0; 92]);
            }
        }
        if self.version < MIXED_VERSION || self.earlier_end {
            self.words(&[0]);
        } else {
            self.bytes.extend(cstring(""));
            self.words(&[0]);
            if !(13_000..15_000).contains(&self.version) {
                self.words(&[0]);
            }
        }
        self.bytes.extend(cstring(""));
        self.words(&[0, 1]);
        self.bytes.extend(cstring(""));
        let end = [0, 0, u32::MAX, 0, 0];
        self.words(match self.version {
            11_000.. => &end,
            10_000.. => &end[..4],
            6000.. => &end[..3],
            _ => &end[..2],
        });
        if self.version >= 17_000 {
            self.words(&[0]);
        }
    }
}
