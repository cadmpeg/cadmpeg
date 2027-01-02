// SPDX-License-Identifier: Apache-2.0
//! Assemblies without an instance tree (`docs/formats/sldprt.md` §11.9).

use std::fmt::Write as _;

use super::super::AssemblyProjection;
use super::projection_of;
use crate::loss::SldprtLossCode;
use crate::test_support::container::{make_block, outer_header, scan};
use crate::test_support::mirror::{resolved_features, x_plane};
use crate::test_support::put_class_declaration;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::products::Storage;

const QUARTER_TURN: [f64; 9] = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
const HALF_TURN: [f64; 9] = [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0];
const SHOWN: [u32; 6] = [2, 1, 1, 0, 2, 0];
const LIGHTWEIGHT: [u32; 6] = [2, 1, 1, 0, 1, 0];
const HIDDEN: [u32; 6] = [1, 1, 0, 0, 2, 0];
const SUPPRESSED: [u32; 6] = [2, 1, 1, 0, 0, 0];
const SUPPRESSED_LATER: [u32; 6] = [2, 1, 1, 0, 2, 1];
const PIN: &str = r"C:\work\Pin.SLDPRT";
const CAP: &str = r"C:\work\Cap.SLDPRT";
/// The map index of the first class of the document list.
const FIRST: u16 = 0x15;

#[derive(Clone, Copy, PartialEq)]
enum Document {
    /// The document at this place of the list.
    Listed(usize),
    Null,
    Number(u16),
}

#[derive(Clone, Copy, PartialEq)]
enum Marks {
    Long(u8),
    Short,
    Unknown,
}

#[derive(Clone)]
struct Instance {
    name: String,
    class: &'static str,
    rotation: Option<[f64; 9]>,
    translation: [f64; 3],
    state: [u32; 6],
    document: Document,
    stamp: u32,
    message: Option<&'static str>,
    configuration: &'static str,
    boxed: bool,
    marks: Marks,
    after: Vec<u8>,
}

fn at(name: &str, x: f64, state: [u32; 6]) -> Instance {
    Instance {
        name: name.to_owned(),
        class: "moReference_c",
        rotation: None,
        translation: [x, 0.0, 0.0],
        state,
        document: Document::Listed(0),
        stamp: 0,
        message: None,
        configuration: "Long",
        boxed: false,
        marks: Marks::Long(2),
        after: Vec::new(),
    }
}

fn of(document: usize, name: &str) -> Instance {
    Instance {
        document: Document::Listed(document),
        ..at(name, 0.0, SHOWN)
    }
}

/// An assembly document and the numbers that its streams depend on.
#[derive(Clone)]
struct Assembly {
    version: u32,
    paths: Vec<String>,
    instances: Vec<Instance>,
    /// The entry count, when it is not the number of the instances.
    stated: Option<u16>,
    /// Whether each document of the list declares its classes again.
    redeclared: bool,
    /// Whether each entry declares the class of its name again.
    renamed_class: bool,
    first: u16,
}

fn assembly(paths: &[&str], instances: &[Instance]) -> Assembly {
    Assembly {
        version: 7000,
        paths: paths.iter().map(|path| (*path).to_owned()).collect(),
        instances: instances.to_vec(),
        stated: None,
        redeclared: false,
        renamed_class: false,
        first: FIRST,
    }
}

/// A framed string of any length.
fn put_cstring(out: &mut Vec<u8>, text: &str) {
    let units = text.encode_utf16().collect::<Vec<_>>();
    out.extend([0xff, 0xfe, 0xff]);
    match u8::try_from(units.len()) {
        Ok(count) if count < 0xff => out.push(count),
        _ => {
            out.push(0xff);
            out.extend(u16::try_from(units.len()).expect("a count").to_le_bytes());
        }
    }
    out.extend(units.into_iter().flat_map(u16::to_le_bytes));
}

fn put_words(out: &mut Vec<u8>, words: &[u32]) {
    out.extend(words.iter().flat_map(|word| word.to_le_bytes()));
}

fn put_reference(out: &mut Vec<u8>, index: u32, class: bool) {
    let class_bit = u16::from(class) << 15;
    match u16::try_from(index) {
        Ok(index) if index < 0x7fff => out.extend((index | class_bit).to_le_bytes()),
        _ => {
            out.extend([0xff, 0x7f]);
            out.extend((index | u32::from(class_bit) << 16).to_le_bytes());
        }
    }
}

impl Assembly {
    fn wide(&self) -> bool {
        self.version >= 6000
    }

    /// The document list, and the map index of each document.
    fn list(&self, out: &mut Vec<u8>) -> Vec<u32> {
        put_class_declaration(out, 1, "moExtObjectList_c");
        out.extend(u16::try_from(self.paths.len()).expect("few").to_le_bytes());
        let mut next = u32::from(self.first);
        let (mut document, mut string) = (0, 0);
        let mut documents = Vec::new();
        for (index, path) in self.paths.iter().enumerate() {
            let declares = index == 0 || self.redeclared;
            if declares {
                put_class_declaration(out, 1, "moExtObject_c");
                document = next;
                next += 1;
            } else {
                put_reference(out, document, true);
            }
            documents.push(next);
            next += 1;
            if declares {
                put_class_declaration(out, 1, "moCStringHandle_c");
                string = next;
                next += 1;
            } else {
                put_reference(out, string, true);
            }
            put_cstring(out, path);
            put_reference(out, string, true);
            put_cstring(out, "Title");
            next += 2;
            out.extend([2, 0, 0]);
            out.extend([0; 21]);
            put_cstring(out, "");
            out.extend([0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 1, 2, 3, 4]);
        }
        documents
    }

    fn configuration(&self) -> Vec<u8> {
        let mut out = Vec::new();
        put_class_declaration(&mut out, 1, "moAssembly_c");
        out.extend([0; 9]);
        let documents = if self.paths.is_empty() {
            Vec::new()
        } else {
            self.list(&mut out)
        };
        // The document of the assembly itself.
        out.extend([0x66, 0, 0, 0]);
        put_class_declaration(&mut out, 1, "moExtObject_c");
        put_class_declaration(&mut out, 1, "moCStringHandle_c");
        put_cstring(&mut out, r"C:\work\Frame.SLDASM");
        out.extend([0; 40]);
        put_class_declaration(&mut out, 1, "moNodeName_c");
        put_cstring(&mut out, "Frame");
        put_words(&mut out, &[0, 0x4000_0000, 0]);
        if self.wide() {
            put_words(&mut out, &[0]);
        }
        let stated = self
            .stated
            .unwrap_or_else(|| u16::try_from(self.instances.len()).expect("few"));
        put_words(&mut out, &[u32::from(stated > 0)]);
        if stated > 0 {
            out.extend(stated.to_le_bytes());
        }
        let mut declared = Vec::new();
        for (index, instance) in self.instances.iter().enumerate() {
            // The stream numbers its classes in the order of their declarations.
            let known = declared.iter().position(|class| *class == instance.class);
            if let Some(place) = known {
                out.extend([0x8d + 4 * u8::try_from(place).expect("few"), 0x80]);
            } else {
                put_class_declaration(&mut out, 1, instance.class);
                declared.push(instance.class);
            }
            let id = 21 + u32::try_from(index).expect("few");
            self.entry(&mut out, instance, id, &documents);
        }
        put_class_declaration(&mut out, 1, "moUnitsTable_c");
        // A later named object of the stream is no entry of the root.
        let later = at("Mates-1", 0.0, SHOWN);
        self.entry(&mut out, &later, 900, &[1]);
        out
    }

    fn entry(&self, out: &mut Vec<u8>, instance: &Instance, id: u32, documents: &[u32]) {
        if self.renamed_class {
            put_class_declaration(out, 1, "moNodeName_c");
        } else {
            out.extend([0x8b, 0x80]);
        }
        put_cstring(out, &instance.name);
        put_words(out, &[u32::from(instance.message.is_some()) * 4]);
        put_words(out, &[0x4000_0000, id]);
        out.extend(vec![0; if self.wide() { 24 } else { 20 }]);
        put_words(out, &[0x65]);
        out.push(u8::from(instance.message.is_some()));
        if let Some(message) = instance.message {
            put_cstring(out, message);
        }
        out.extend([0x5a; 30]);
        put_cstring(out, "");
        match instance.marks {
            Marks::Long(mark) => {
                out.extend([0x5a; 54]);
                out.extend([mark, 0, 1]);
            }
            Marks::Short => {
                out.extend([0x5a; 42]);
                out.extend([0xff, 0xff, 0xff, 0xff, 1]);
            }
            Marks::Unknown => out.extend([9; 57]),
        }
        out.push(u8::from(instance.rotation.is_some()));
        for value in instance
            .rotation
            .iter()
            .flatten()
            .chain(&instance.translation)
            .chain(&[1.0])
        {
            out.extend(value.to_le_bytes());
        }
        if instance.boxed {
            out.extend([0, 1]);
            out.extend([0x11; 80]);
        } else {
            out.extend([0, 0]);
        }
        match instance.document {
            Document::Listed(index) => {
                put_reference(out, documents.get(index).copied().unwrap_or(0x7000), false);
            }
            Document::Null => out.extend([0, 0]),
            Document::Number(number) => out.extend(number.to_le_bytes()),
        }
        out.extend([3, 0, 0, 0, 0x68, 0, 0, 0]);
        put_cstring(out, instance.configuration);
        out.extend([0x5a; 10]);
        out.extend(instance.stamp.to_le_bytes());
        out.extend(&instance.after);
    }

    fn manager(&self) -> Vec<u8> {
        let mut out = Vec::new();
        put_class_declaration(&mut out, 1, "moConfigurationMgr_c");
        for (index, instance) in self.instances.iter().enumerate() {
            let id = 21 + u32::try_from(index).expect("few");
            let holder = if index == 0 {
                Holder::First
            } else {
                Holder::Same
            };
            self.state_of(&mut out, instance.state, &[&instance.name], id, holder);
        }
        out
    }

    /// The state object of the component that `chain` names, one name for each
    /// assembly level.
    fn state(&self, out: &mut Vec<u8>, state: [u32; 6], chain: &[&str]) {
        let entry = self
            .instances
            .iter()
            .position(|instance| chain == [instance.name.as_str()]);
        let id = entry.map_or(0x99, |index| 21 + u32::try_from(index).expect("few"));
        self.state_of(out, state, chain, id, OWN);
    }

    fn state_of(
        &self,
        out: &mut Vec<u8>,
        state: [u32; 6],
        chain: &[&str],
        id: u32,
        holder: Holder,
    ) {
        out.extend([0x07, 0x81]);
        put_words(out, &state);
        put_words(out, &[0, 6, 1, 0]);
        if self.version == 4100 {
            put_cstring(out, "");
            out.extend([0xff; 4]);
        } else {
            put_cstring(out, "Display State-1");
            out.extend(vec![0x5a; if self.wide() { 20 } else { 16 }]);
        }
        out.extend([0x0f, 0x81, 0, 0, 0x11, 0x81, 0, 0, 0x13, 0x81]);
        put_words(out, &[u32::try_from(chain.len()).expect("few")]);
        for name in chain {
            out.extend([0x15, 0x81]);
            match holder {
                Holder::First => {
                    put_class_declaration(out, 1, "moCStringHandle_c");
                    put_cstring(out, OWN_PATH);
                    out.extend([0x17, 0x81]);
                    put_cstring(out, "Frame");
                }
                Holder::Same => out.extend([0x18, 0x01, 0x19, 0x01]),
                Holder::Written(path, title) => {
                    for string in [path, title] {
                        out.extend([0x17, 0x81]);
                        put_cstring(out, string);
                    }
                }
                Holder::Elsewhere => out.extend([0x40, 0x01, 0x41, 0x01]),
            }
            out.extend([3, 0, 0, 1, 2, 3, 4]);
            if id.is_multiple_of(2) {
                put_cstring(out, "Default");
                out.extend([0, 0, 0, 0, 0]);
            } else {
                put_cstring(out, "");
                out.extend([0xff, 0xff, 0xff, 0xff, 0x5a]);
            }
            put_words(out, &[id]);
            if *name == ELSEWHERE {
                out.extend([0x20, 0]);
            } else {
                out.extend([0x17, 0x81]);
                put_cstring(out, name);
            }
            out.extend([0; 10]);
        }
    }

    fn sections(&self) -> Vec<(String, Vec<u8>)> {
        vec![
            (format!("_MO_VERSION_{}/History", self.version), vec![0; 4]),
            ("Contents/Config-0".to_owned(), self.configuration()),
            ("Contents/CMgr".to_owned(), self.manager()),
        ]
    }

    fn projection(&self) -> AssemblyProjection {
        project(&self.sections())
    }
}

/// How a state object names the assembly that lists its component.
#[derive(Clone, Copy)]
enum Holder {
    /// The path declares the string class, which has the number `0x117`.
    First,
    /// The path and the title that [`Self::First`] wrote.
    Same,
    /// A path and a title of its own.
    Written(&'static str, &'static str),
    /// Two strings that another object wrote.
    Elsewhere,
}

const OWN_PATH: &str = r"C:\work\Frame.SLDASM";
const OWN: Holder = Holder::Written(OWN_PATH, "Frame");

/// A component name that a state object does not write itself.
const ELSEWHERE: &str = "";

fn project(sections: &[(String, Vec<u8>)]) -> AssemblyProjection {
    let mut source = outer_header();
    for (section, payload) in sections {
        source.extend(make_block(0x42, section, payload));
    }
    projection_of(&scan(&source))
}

fn document(paths: &[&str], instances: &[Instance]) -> AssemblyProjection {
    assembly(paths, instances).projection()
}

fn codes(projection: &AssemblyProjection) -> Vec<String> {
    super::codes(projection)
}

/// The losses that every document with an external component has.
const COMMON: [&str; 2] = [
    "assembly.components-external",
    "assembly.component-bom-unread",
];

fn message(projection: &AssemblyProjection, code: SldprtLossCode) -> String {
    let mut found = String::new();
    for loss in projection.losses() {
        if loss.code == code.kind() {
            writeln!(found, "{}", loss.message).expect("a string");
        }
    }
    found
}

/// The path of the external document of each occurrence, `None` for another
/// prototype.
fn paths(projection: &AssemblyProjection) -> Vec<(String, Option<String>)> {
    projection
        .occurrences()
        .iter()
        .map(|occurrence| {
            let definition = projection
                .definitions()
                .iter()
                .find(|definition| definition.id == occurrence.prototype)
                .expect("a prototype");
            let path = match &definition.storage {
                Storage::External(document) => {
                    Some(document.path.as_ref().expect("a path").as_str().to_owned())
                }
                _ => None,
            };
            (occurrence.name.clone().expect("a name"), path)
        })
        .collect()
}

fn states(projection: &AssemblyProjection) -> Vec<(Option<bool>, Option<bool>)> {
    projection
        .occurrences()
        .iter()
        .map(|occurrence| (occurrence.visible, occurrence.suppressed))
        .collect()
}

fn assert_structure_lost(projection: &AssemblyProjection) {
    assert!(projection.occurrences().is_empty());
    assert_eq!(codes(projection), ["assembly.structure-not-transferred"]);
}

#[test]
fn a_configuration_stream_places_its_listed_components() {
    let mut turned = at("Pin-2", 0.0, LIGHTWEIGHT);
    turned.rotation = Some(QUARTER_TURN);
    turned.translation = [0.01, 0.02, 0.0];
    let projection = document(
        &[PIN, r"C:\work\Sub.SLDASM"],
        &[at("Pin-1", 0.003, SHOWN), turned, of(1, "Sub-1")],
    );
    let own = |name: &str, path: &str| (name.to_owned(), Some(path.to_owned()));
    assert_eq!(
        paths(&projection),
        [
            own("Pin-1", PIN),
            own("Pin-2", PIN),
            own("Sub-1", r"C:\work\Sub.SLDASM")
        ]
    );
    assert_eq!(states(&projection), [(Some(true), Some(false)); 3]);
    // One definition for the root and one for each document.
    assert_eq!(projection.definitions().len(), 3);
    let root = projection
        .definitions()
        .iter()
        .find(|definition| definition.is_root())
        .expect("a root");
    assert_eq!(root.source_name.as_deref(), Some("Frame"));
    assert_eq!(root.occurrences.len(), 3);
    // The matrix is for row vectors: the part's x axis turns to y.
    let rows = projection.occurrences()[1]
        .transform
        .expect("a placement")
        .affine_rows();
    assert_eq!(
        rows,
        [
            [0.0, -1.0, 0.0, 10.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 0.0]
        ]
    );
    assert_eq!(codes(&projection), COMMON);
}

#[test]
fn visibility_and_suppression_are_read_apart() {
    let words = [
        (SUPPRESSED, (Some(true), Some(true))),
        (SUPPRESSED_LATER, (Some(true), Some(true))),
        (HIDDEN, (Some(false), Some(false))),
        ([1, 1, 0, 0, 0, 0], (Some(false), Some(true))),
        // No reading of the visibility words, and a suppression.
        ([2, 1, 0, 0, 0, 0], (None, Some(true))),
        ([2, 1, 1, 0, 7, 0], (Some(true), None)),
    ];
    let instances = words
        .iter()
        .enumerate()
        .map(|(index, (state, _))| at(&format!("Pin-{index}"), 0.0, *state))
        .collect::<Vec<_>>();
    let projection = document(&[PIN], &instances);
    assert_eq!(states(&projection), words.map(|(_, read)| read));
    let unread = message(&projection, SldprtLossCode::AssemblyComponentStateUnread);
    assert!(
        unread.contains(" 2 component(s): `Pin-4`, `Pin-5`."),
        "{unread}"
    );
}

#[test]
fn a_stream_without_a_root_is_not_an_empty_assembly() {
    let mut sections = assembly(&[], &[]).sections();
    assert_eq!(codes(&project(&sections)), [""; 0]);
    let class = sections[1]
        .1
        .windows(12)
        .position(|window| window == b"moNodeName_c")
        .expect("the root");
    sections[1].1[class] = b'x';
    assert_structure_lost(&project(&sections));
}

#[test]
fn an_assembly_that_states_no_entries_has_an_empty_root() {
    for version in [7000, 5000] {
        let mut empty = assembly(&[], &[]);
        empty.version = version;
        let projection = empty.projection();
        assert!(projection.occurrences().is_empty());
        assert!(projection.losses().is_empty());
        assert_eq!(projection.definitions().len(), 1);
    }
}

#[test]
fn an_entry_that_is_stated_but_not_read_is_reported() {
    let mut more = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]);
    more.stated = Some(3);
    let stream = more.sections();
    let projection = project(&stream);
    assert_eq!(projection.occurrences().len(), 1);
    let omitted = message(&projection, SldprtLossCode::AssemblyPlacementUnresolved);
    assert!(
        omitted.contains("states 3 listed component(s) and folder(s), and 1 are found"),
        "{omitted}"
    );

    let mut none = more;
    none.instances.clear();
    let stream = none.sections();
    assert_structure_lost(&project(&stream));
}

#[test]
fn a_component_with_unknown_bytes_before_its_placement_is_named() {
    let mut unknown = at("Pin-2", 0.0, SHOWN);
    unknown.marks = Marks::Unknown;
    let folder = folder("MateReferences", "moMateReferenceGroupFolder_c");
    let whole = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN), unknown, folder]);
    let mut sections = whole.sections();
    // The configuration manager does not name the component.
    sections[2].1 = assembly(&[PIN], &whole.instances[..1]).manager();
    let projection = project(&sections);
    assert_eq!(projection.occurrences().len(), 1);
    let omitted = message(&projection, SldprtLossCode::AssemblyPlacementUnresolved);
    assert!(omitted.starts_with("1 listed component(s)"), "{omitted}");
    assert!(omitted.contains("Pin-2"));
}

/// An entry without a placement.
fn folder(name: &str, class: &'static str) -> Instance {
    Instance {
        class,
        marks: Marks::Unknown,
        ..at(name, 0.0, SHOWN)
    }
}

/// A named object with the parts of an entry up to the comment.
fn named_object(name: &str) -> Vec<u8> {
    let mut out = vec![0x8b, 0x80];
    put_cstring(&mut out, name);
    put_words(&mut out, &[0, 0x4000_0000, 500]);
    out.extend([0; 24]);
    put_words(&mut out, &[0x65]);
    out.push(0);
    out.extend([0x5a; 30]);
    put_cstring(&mut out, "");
    out.extend([9; 57]);
    out
}

#[test]
fn a_named_object_inside_an_entry_does_not_hide_a_component() {
    let pins = [at("Pin-1", 0.0, SHOWN), at("Pin-2", 0.0, SHOWN)];
    // The object without a class tag before it is no entry.
    let mut group = folder("MateReferences", "moMateReferenceGroupFolder_c");
    group.after = named_object("Reference Face");
    let projection = document(&[PIN], &[&[group.clone()][..], &pins].concat());
    assert_eq!(projection.occurrences().len(), 2);
    assert_eq!(codes(&projection), COMMON);

    // One that has a class tag cannot be told from an entry.
    group.after = [&[0xf0, 0x80][..], &named_object("Reference Face")].concat();
    let projection = document(&[PIN], &[&[group][..], &pins].concat());
    assert_eq!(projection.occurrences().len(), 2);
    let omitted = message(&projection, SldprtLossCode::AssemblyPlacementUnresolved);
    assert!(omitted.contains("states 3"), "{omitted}");
    assert!(omitted.contains("and 4 are found"), "{omitted}");
}

#[test]
fn the_class_of_an_entry_tells_whether_it_is_a_component() {
    let omitted = |instances: &[Instance]| {
        let projection = document(&[PIN], instances);
        assert!(!projection.occurrences().is_empty());
        message(&projection, SldprtLossCode::AssemblyPlacementUnresolved)
    };
    let pin = || at("Pin-1", 0.0, SHOWN);
    // A component does not need a number in its name, and a folder can have one.
    let component = omitted(&[pin(), folder("Bracket", "moReference_c")]);
    assert!(component.contains("no readable placement"), "{component}");
    assert!(component.contains("`Bracket`"), "{component}");
    for class in [
        "moFtrFolder_c",
        "moMateReferenceGroupFolder_c",
        "moPosGroupFolder_c",
    ] {
        assert_eq!(omitted(&[folder("Purchased-2024", class), pin()]), "");
    }
    // The class number of the last folder is below the one of the components.
    let numbered = [
        folder("Purchased-2024", "moFtrFolder_c"),
        pin(),
        at("Pin-2", 0.0, SHOWN),
        folder("Purchased-2025", "moFtrFolder_c"),
    ];
    assert_eq!(omitted(&numbered), "");
    // The number can be the one of either class.
    let either = omitted(&[
        pin(),
        folder("Purchased-2024", "moFtrFolder_c"),
        folder("Purchased-2025", "moFtrFolder_c"),
    ]);
    assert!(either.contains("class that is not read"), "{either}");
    assert!(either.contains("`Purchased-2025`"), "{either}");
    let unknown = omitted(&[pin(), folder("Part", "moOther_c")]);
    assert!(unknown.contains("class that is not read"), "{unknown}");
    assert!(unknown.contains("`Part`"), "{unknown}");
}

#[test]
fn a_document_of_which_no_component_is_placed_has_no_structure() {
    let unplaced = folder("Pin-1", "moReference_c");
    for entry in [unplaced, folder("Part", "moOther_c")] {
        assert_structure_lost(&document(&[PIN], &[entry]));
    }
    let folders = document(&[PIN], &[folder("Purchased", "moFtrFolder_c")]);
    assert!(folders.occurrences().is_empty());
    assert_eq!(codes(&folders), [""; 0]);

    // Without the units of the root it is not known where the entries end.
    let mut sections = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]).sections();
    let units = sections[1]
        .1
        .windows(14)
        .position(|window| window == b"moUnitsTable_c")
        .expect("the units");
    sections[1].1[units] = b'x';
    assert_structure_lost(&project(&sections));
}

#[test]
fn a_renamed_component_keeps_its_own_document() {
    let projection = document(&[PIN, CAP], &[of(1, "Pin-1"), of(0, "Lid-4")]);
    assert_eq!(
        paths(&projection),
        [
            ("Pin-1".to_owned(), Some(CAP.to_owned())),
            ("Lid-4".to_owned(), Some(PIN.to_owned()))
        ]
    );
    assert_eq!(codes(&projection), COMMON);
}

#[test]
fn a_document_reference_that_names_no_listed_document_is_reported() {
    // Without a reference, to an object that is no document, to a class.
    for document in [
        Document::Null,
        Document::Number(FIRST + 2),
        Document::Number(0x8000 | (FIRST + 1)),
    ] {
        let mut open = at("Pin-2", 0.0, SHOWN);
        open.document = document;
        let projection = self::document(&[PIN], &[at("Pin-1", 0.0, SHOWN), open]);
        assert_eq!(
            paths(&projection),
            [
                ("Pin-1".to_owned(), Some(PIN.to_owned())),
                ("Pin-2".to_owned(), None)
            ]
        );
        assert_eq!(states(&projection), [(Some(true), Some(false)); 2]);
        let unread = message(&projection, SldprtLossCode::AssemblyComponentDocumentUnread);
        assert!(
            unread.contains("Pin-2") && !unread.contains("Pin-1"),
            "{unread}"
        );
    }
}

#[test]
fn a_document_list_above_the_known_versions_is_not_read() {
    for (version, read) in [(8000, true), (9000, false)] {
        let mut whole = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]);
        whole.version = version;
        let projection = whole.projection();
        assert_eq!(paths(&projection)[0].1.is_some(), read, "{version}");
        let unread = message(&projection, SldprtLossCode::AssemblyComponentDocumentUnread);
        assert_eq!(unread.contains("`Pin-1`"), !read, "{unread}");
    }
}

#[test]
fn a_document_list_of_another_layout_leaves_the_components_placed() {
    let mut sections = assembly(&[PIN], &[at("Pin-1", 0.003, SHOWN)]).sections();
    let class = sections[1]
        .1
        .windows(13)
        .position(|window| window == b"moExtObject_c")
        .expect("the first document");
    sections[1].1[class..class + 13].copy_from_slice(b"moObjFile_c_x");
    let projection = project(&sections);
    assert_eq!(paths(&projection), [("Pin-1".to_owned(), None)]);
    assert_eq!(
        codes(&projection),
        [
            "assembly.component-document-unread",
            "assembly.component-bom-unread"
        ]
    );
}

/// The strings of a document stay known where its tail has another length.
#[test]
fn the_strings_of_a_document_list_stand_under_their_map_indices() {
    let first = u32::from(FIRST);
    let strings = |payload: &[u8]| {
        crate::assembly::listed_strings(&super::ctx(), payload).expect("the strings")
    };
    let string = |index, text: &str| (first + index, text.to_owned());
    let listed = [
        string(3, PIN),
        string(4, "Title"),
        string(6, CAP),
        string(7, "Title"),
    ];
    let mut list = Vec::new();
    assembly(&[PIN, CAP], &[]).list(&mut list);
    assert_eq!(strings(&list), listed.clone().into());
    let one = assembly(&[PIN], &[]);
    list.clear();
    one.list(&mut list);
    let [path, name, ..] = listed;
    let in_the_tail = list.len() - 20;
    assert_eq!(strings(&list[..in_the_tail]), [path, name].into());
    assert!(strings(&[]).is_empty());
}

#[test]
fn every_map_index_of_a_document_is_followed() {
    for (first, redeclared) in [
        (FIRST, true),
        (0x0fe, false),
        (0x7ff8, false),
        (0x7ff8, true),
    ] {
        let mut whole = assembly(&[PIN, CAP, r"C:\work\Rod.SLDPRT"], &[of(2, "Rod-1")]);
        whole.first = first;
        whole.redeclared = redeclared;
        assert_eq!(
            paths(&whole.projection()),
            [("Rod-1".to_owned(), Some(r"C:\work\Rod.SLDPRT".to_owned()))],
            "{first:#x} {redeclared}"
        );
    }
}

#[test]
fn paths_that_differ_only_in_case_are_one_document() {
    let lower = r"c:\WORK\pin.sldprt";
    let projection = document(&[PIN, lower], &[of(0, "Pin-1"), of(1, "Pin-2")]);
    assert_eq!(projection.definitions().len(), 2);
    assert_eq!(
        paths(&projection)
            .into_iter()
            .map(|(_, path)| path)
            .collect::<Vec<_>>(),
        [Some(PIN.to_owned()), Some(PIN.to_owned())]
    );
    assert!(
        message(&projection, SldprtLossCode::AssemblyComponentsExternal)
            .contains("1 external document(s)")
    );
}

#[test]
fn a_virtual_component_is_no_external_document() {
    let path = r"C:\Temp\swx1\VC~~\Old\Plate^Old.sldprt";
    let mut sections = assembly(&[PIN, path], &[of(0, "Pin-1"), of(1, "Plate^Old-1")]).sections();
    let open = project(&sections);
    assert_eq!(paths(&open)[1], ("Plate^Old-1".to_owned(), None));
    assert_eq!(
        codes(&open),
        [
            COMMON[0],
            "assembly.virtual-components-not-transferred",
            COMMON[1]
        ]
    );
    assert!(open.virtual_site_keys().is_empty());

    sections.push(("VirtualComp/Plate-sldprt".to_owned(), vec![0; 8]));
    let held = project(&sections);
    assert_eq!(paths(&held)[1], ("Plate^Old-1".to_owned(), None));
    assert_eq!(codes(&held), COMMON);
    assert_eq!(held.virtual_site_keys().len(), 1);
}

#[test]
fn a_section_that_two_virtual_components_can_have_goes_to_none() {
    let old = r"C:\Temp\VC~~\Old\Plate^Old.sldprt";
    let other = r"C:\Temp\VC~~\Frame\Plate^Frame.sldprt";
    let mut whole = assembly(
        &[old, other],
        &[of(0, "Plate^Old-1"), of(1, "Plate^Frame-1")],
    );
    let held = |whole: &Assembly| {
        let mut sections = whole.sections();
        sections.push(("VirtualComp/Plate-sldprt".to_owned(), vec![0; 8]));
        project(&sections)
    };
    let two = held(&whole);
    assert!(two.virtual_site_keys().is_empty());
    let omitted = message(
        &two,
        SldprtLossCode::AssemblyVirtualComponentsNotTransferred,
    );
    assert!(
        omitted.contains("`Plate^Old-1`, `Plate^Frame-1`"),
        "{omitted}"
    );

    // One document that is listed twice is no second one.
    whole.paths[1] = old.to_uppercase();
    assert_eq!(held(&whole).virtual_site_keys().len(), 1);
    assert_eq!(codes(&held(&whole)), COMMON[1..]);

    // The section is the one of a part.
    whole.paths = vec![r"C:\Temp\VC~~\Frame\Plate^Frame.sldasm".to_owned()];
    whole.instances.truncate(1);
    let sub = held(&whole);
    assert!(sub.virtual_site_keys().is_empty());
    assert_eq!(paths(&sub), [("Plate^Old-1".to_owned(), None)]);
    assert!(codes(&sub).contains(&"assembly.virtual-components-not-transferred".to_owned()));
}

#[test]
fn a_caret_in_a_document_name_does_not_make_it_virtual() {
    let path = r"C:\work\Plate^Frame.sldprt";
    let mut sections = assembly(&[path], &[at("Plate^Frame-1", 0.0, SHOWN)]).sections();
    assert_eq!(
        paths(&project(&sections)),
        [("Plate^Frame-1".to_owned(), Some(path.to_owned()))]
    );
    // The assembly holds the component itself.
    sections.push(("VirtualComp/Plate-sldprt".to_owned(), vec![0; 8]));
    let held = project(&sections);
    assert_eq!(paths(&held), [("Plate^Frame-1".to_owned(), None)]);
    assert_eq!(held.virtual_site_keys().len(), 1);
}

#[test]
fn components_that_a_pattern_made_are_read_like_the_others() {
    let mut copy = at("Pin-2", 0.02, SHOWN);
    copy.class = "moReferencePattern_c";
    let mut again = at("Pin-3", 0.04, SHOWN);
    again.class = "moReferencePattern_c";
    // The first entry can be of either class.
    for instances in [
        vec![at("Pin-1", 0.0, SHOWN), copy.clone(), again.clone()],
        vec![copy, again],
    ] {
        let projection = document(&[PIN], &instances);
        assert_eq!(projection.occurrences().len(), instances.len());
        assert_eq!(codes(&projection), COMMON);
    }
}

#[test]
fn a_component_with_a_message_is_read() {
    for version in [7000, 5000] {
        let mut broken = at("Pin-1", 0.003, SHOWN);
        broken.message = Some("Pin has rebuild errors");
        let mut whole = assembly(&[PIN], &[broken, at("Pin-2", 0.0, SHOWN)]);
        whole.version = version;
        let projection = whole.projection();
        assert_eq!(projection.occurrences().len(), 2);
        assert_eq!(codes(&projection), COMMON);
    }
}

#[test]
fn every_record_layout_gives_the_placement_and_the_configuration() {
    for version in [7000, 6000, 5000, 4400, 4100] {
        for marks in [Marks::Long(0), Marks::Long(2), Marks::Short] {
            for boxed in [false, true] {
                let mut turned = at("Pin-2", 0.01, HIDDEN);
                turned.rotation = Some(QUARTER_TURN);
                let instances = [at("Pin-1", 0.003, SHOWN), turned].map(|instance| Instance {
                    boxed,
                    marks,
                    ..instance
                });
                let mut whole = assembly(&[PIN], &instances);
                whole.version = version;
                let projection = whole.projection();
                let rows = projection
                    .occurrences()
                    .iter()
                    .map(|occurrence| occurrence.transform.expect("a placement").affine_rows()[0])
                    .collect::<Vec<_>>();
                assert_eq!(rows, [[1.0, 0.0, 0.0, 3.0], [0.0, -1.0, 0.0, 10.0]]);
                assert_eq!(
                    states(&projection),
                    [(Some(true), Some(false)), (Some(false), Some(false))]
                );
                let configurations = projection
                    .definitions()
                    .iter()
                    .filter_map(|definition| match &definition.storage {
                        Storage::External(document) => document
                            .object
                            .as_ref()
                            .map(cadmpeg_core::text::NonBlankString::as_str),
                        _ => None,
                    })
                    .collect::<Vec<_>>();
                assert_eq!(configurations, ["Long"]);
            }
        }
    }
}

#[test]
fn a_version_between_the_known_state_layouts_gives_no_state() {
    let mut whole = assembly(&[PIN], &[at("Pin-1", 0.003, SHOWN)]);
    whole.version = 4200;
    let projection = whole.projection();
    assert_eq!(states(&projection), [(None, None)]);
    assert_eq!(
        codes(&projection),
        [COMMON[0], "assembly.component-state-unread", COMMON[1]]
    );
}

#[test]
fn an_entry_can_declare_the_class_of_its_name_again() {
    let mut whole = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN), at("Pin-2", 0.0, SHOWN)]);
    whole.renamed_class = true;
    let projection = whole.projection();
    assert_eq!(projection.occurrences().len(), 2);
    assert_eq!(codes(&projection), COMMON);
}

#[test]
fn a_flexible_sub_assembly_refers_to_the_configuration_of_its_document() {
    let configurations = [
        ("Long", "Long"),
        ("Long-_flexible2", "Long"),
        ("Long-_flexible", "Long-_flexible"),
        ("Long-_flexible2b", "Long-_flexible2b"),
    ];
    for (stored, expected) in configurations {
        let mut sub = at("Sub-1", 0.0, SHOWN);
        sub.configuration = stored;
        let projection = document(&[r"C:\work\Sub.SLDASM"], &[sub]);
        let read = projection
            .definitions()
            .iter()
            .find_map(|definition| match &definition.storage {
                Storage::External(document) => document.object.as_ref(),
                _ => None,
            })
            .expect("a configuration");
        assert_eq!(read.as_str(), expected);
        let flexible = message(
            &projection,
            SldprtLossCode::AssemblyFlexiblePlacementsNotTransferred,
        );
        assert_eq!(flexible.contains("`Sub-1`"), stored != expected, "{stored}");
    }
}

#[test]
fn a_component_whose_state_names_it_elsewhere_does_not_pass_it_on() {
    let whole = assembly(
        &[PIN],
        &[at("Pin-1", 0.0, HIDDEN), at("Pin-2", 0.0, [9; 6])],
    );
    let mut sections = whole.sections();
    let mut manager = Vec::new();
    whole.state(&mut manager, HIDDEN, &[ELSEWHERE]);
    let readable = manager.len();
    whole.state(&mut manager, SHOWN, &["Pin-2"]);
    // The last words of the second state are other ones.
    manager[readable + 2 + 24] = 5;
    sections[2].1 = manager;
    let projection = project(&sections);
    assert_eq!(states(&projection), [(None, None); 2]);
    let unread = message(&projection, SldprtLossCode::AssemblyComponentStateUnread);
    assert!(unread.contains("`Pin-1`, `Pin-2`"), "{unread}");
}

#[test]
fn the_state_of_a_component_of_a_sub_assembly_is_not_the_one_of_the_sub_assembly() {
    let whole = assembly(&[r"C:\work\Sub.SLDASM"], &[at("Sub-1", 0.0, SHOWN)]);
    let mut sections = whole.sections();
    whole.state(&mut sections[2].1, HIDDEN, &["Sub-1", "Pin-1"]);
    let projection = project(&sections);
    assert_eq!(states(&projection), [(Some(true), Some(false))]);
    assert_eq!(codes(&projection), COMMON);
}

#[test]
fn the_state_of_a_component_of_another_assembly_with_the_same_name_is_not_taken() {
    let whole = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]);
    let mut sections = whole.sections();
    whole.state_of(&mut sections[2].1, SUPPRESSED, &["Pin-1"], 77, OWN);
    let projection = project(&sections);
    assert_eq!(states(&projection), [(Some(true), Some(false))]);
    assert_eq!(codes(&projection), COMMON);

    // The identifier is the same too, and the path or the title is not.
    let others = [
        Holder::Written(r"C:\work\Other.SLDASM", "Other"),
        Holder::Written(r"C:\work\Other.SLDASM", "Frame"),
        Holder::Written("", "Other"),
    ];
    for other in others {
        let mut sections = whole.sections();
        whole.state_of(&mut sections[2].1, SUPPRESSED, &["Pin-1"], 21, other);
        let projection = project(&sections);
        assert_eq!(states(&projection), [(Some(true), Some(false))]);
        assert_eq!(codes(&projection), COMMON);

        sections[2].1.clear();
        whole.state_of(&mut sections[2].1, SUPPRESSED, &["Pin-1"], 21, other);
        let projection = project(&sections);
        assert_eq!(states(&projection), [(None, None)]);
        let unread = message(&projection, SldprtLossCode::AssemblyComponentStateUnread);
        assert!(unread.contains("`Pin-1`"), "{unread}");
    }
}

#[test]
fn a_state_that_does_not_name_a_readable_assembly_is_reported() {
    let whole = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]);
    let mut sections = whole.sections();
    let with = |holder: Holder, sections: &mut Vec<(String, Vec<u8>)>| {
        sections[2].1.clear();
        whole.state_of(&mut sections[2].1, HIDDEN, &["Pin-1"], 21, holder);
        let projection = project(sections);
        assert_eq!(states(&projection), [(Some(false), Some(false))]);
        message(&projection, SldprtLossCode::AssemblyComponentStateUnread)
    };
    for holder in [Holder::Elsewhere, Holder::Same, Holder::Written("", "")] {
        let assumed = with(holder, &mut sections);
        assert!(assumed.contains("by identifier and name only"), "{assumed}");
        assert!(assumed.contains("`Pin-1`"), "{assumed}");
    }
    for holder in [
        Holder::First,
        Holder::Written("", "Frame"),
        Holder::Written(r"D:\old\FRAME.sldasm", ""),
    ] {
        assert_eq!(with(holder, &mut sections), "");
    }
}

#[test]
fn a_name_stated_twice_keeps_only_a_state_that_agrees() {
    let whole = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]);
    let with = |second: [u32; 6]| {
        let mut sections = whole.sections();
        whole.state(&mut sections[2].1, second, &["Pin-1"]);
        states(&project(&sections))[0]
    };
    assert_eq!(with(SHOWN), (Some(true), Some(false)));
    assert_eq!(with(HIDDEN), (None, Some(false)));
    assert_eq!(with(SUPPRESSED), (Some(true), None));
}

#[test]
fn a_state_behind_a_class_declaration_is_read() {
    let whole = assembly(&[PIN], &[at("Pin-1", 0.0, HIDDEN)]);
    let mut sections = whole.sections();
    let reference = sections[2]
        .1
        .windows(2)
        .position(|window| window == [0x07, 0x81])
        .expect("a class tag");
    let mut declared = Vec::new();
    put_class_declaration(&mut declared, 1, "moConfig_c");
    sections[2].1.splice(reference..reference + 2, declared);
    assert_eq!(states(&project(&sections)), [(Some(false), Some(false))]);
}

#[test]
fn placements_do_not_need_a_configuration_manager() {
    let sections = assembly(&[PIN], &[at("Pin-1", 0.003, SHOWN)]).sections();
    let mut conflicting = sections.clone();
    conflicting.push(("Contents/CMgr".to_owned(), vec![1; 40]));
    for sections in [sections[..2].to_vec(), conflicting] {
        let projection = project(&sections);
        assert_eq!(
            paths(&projection),
            [("Pin-1".to_owned(), Some(PIN.to_owned()))]
        );
        assert_eq!(states(&projection), [(None, None)]);
        assert_eq!(
            codes(&projection),
            [COMMON[0], "assembly.component-state-unread", COMMON[1]]
        );
    }
}

#[test]
fn the_bill_of_materials_exclusion_is_reported_as_unread() {
    let projection = document(&[PIN], &[at("Pin-1", 0.0, SHOWN), at("Pin-2", 0.0, SHOWN)]);
    assert!(projection
        .occurrences()
        .iter()
        .all(|occurrence| occurrence.excluded_from_bom.is_none()));
    assert!(
        message(&projection, SldprtLossCode::AssemblyComponentBomUnread).contains("2 component(s)")
    );
}

#[test]
fn the_only_configuration_stream_can_have_any_index() {
    let mut sections = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]).sections();
    sections[1].0 = "Contents/Config-101".to_owned();
    assert_eq!(project(&sections).occurrences().len(), 1);
}

#[test]
fn two_configuration_streams_do_not_tell_which_components_are_placed() {
    let sections = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]).sections();
    let mut two = sections.clone();
    two.push(("Contents/Config-1".to_owned(), sections[1].1.clone()));
    assert_structure_lost(&project(&two));
    // Two different payloads of one name are a configuration too.
    let mut conflicting = two;
    conflicting.push(("Contents/Config-1".to_owned(), vec![1; 40]));
    assert_structure_lost(&project(&conflicting));
}

fn manifest(rows: &[(&str, u32, bool)]) -> (String, Vec<u8>) {
    let mut models = String::new();
    let mut configurations = String::new();
    for (name, index, active) in rows {
        let active = if *active { "YES" } else { "NO" };
        write!(
            models,
            r#"<swModel id="m{index}" swConfigurationName="{name}" swConfigurationId="{index}"/>"#
        )
        .expect("a string");
        write!(
            configurations,
            r#"<swConfiguration swName="{name}" swID="{index}" swModelRef="m{index}" swMostRecentConfiguration="{active}"/>"#
        )
        .expect("a string");
    }
    let xml = format!(
        r#"<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema" swVersion="7000">{models}<swConfigurationList>{configurations}</swConfigurationList></swSolidWorks>"#
    );
    ("swXmlContents/Features".to_owned(), xml.into_bytes())
}

#[test]
fn a_stream_of_another_than_the_active_configuration_is_not_read() {
    let sections = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]).sections();
    let with = |rows: &[(&str, u32, bool)]| {
        let mut sections = sections.clone();
        sections.push(manifest(rows));
        project(&sections)
    };
    assert_structure_lost(&with(&[("Open", 0, false), ("Shut", 1, true)]));
    let one = with(&[("Open", 0, true)]);
    assert_eq!(one.occurrences().len(), 1);
    assert_eq!(codes(&one), COMMON);
    let two = with(&[("Open", 0, true), ("Shut", 1, false)]);
    assert_eq!(two.occurrences().len(), 1);
    assert!(
        message(&two, SldprtLossCode::AssemblyConfigurationsNotTransferred).contains(": `Shut`.")
    );
}

#[test]
fn configurations_without_an_index_are_not_called_other_ones() {
    let mut sections = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]).sections();
    sections.push(("swXmlContents/KeyWords".to_owned(), Vec::new()));
    let mut with = |keywords: &str| {
        sections[3].1 = format!("<Keywords>{keywords}</Keywords>").into_bytes();
        let projection = project(&sections);
        assert_eq!(projection.occurrences().len(), 1);
        message(
            &projection,
            SldprtLossCode::AssemblyConfigurationsNotTransferred,
        )
    };
    let none = with(r#"<Configuration Name="Open"/><Configuration Name="Shut"/>"#);
    assert!(
        none.contains("2 configuration(s) without a readable index"),
        "{none}"
    );
    assert!(!none.contains("other configuration(s)"), "{none}");
    let known = with(r#"<Configuration Name="Open" SourceIndex="0"/><Configuration Name="Shut"/>"#);
    assert!(
        known.contains("1 other configuration(s) are not transferred: `Shut`."),
        "{known}"
    );
    assert!(!known.contains("without a readable index"), "{known}");
}

#[test]
fn a_longer_class_name_is_not_the_one_of_an_assembly() {
    let mut sections = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]).sections();
    let read = |sections: &[(String, Vec<u8>)]| {
        let mut source = outer_header();
        for (section, payload) in sections {
            source.extend(make_block(0x42, section, payload));
        }
        crate::assembly::read(&super::ctx(), &scan(&source))
            .expect("read")
            .is_some()
    };
    assert!(read(&sections));
    let intact = sections[1].1.clone();
    // The name length and the name of a longer class.
    sections[1].1[4] += 1;
    sections[1].1.insert(18, b'x');
    assert!(!read(&sections));
    // Text that is no class declaration.
    sections[1].1 = intact;
    sections[1].1[0] = 0;
    assert!(!read(&sections));
}

#[test]
fn a_mirrored_component_without_an_instance_tree_states_its_operands() {
    let mut seed = at("Pin-1", 0.0, SHOWN);
    seed.translation = [0.06, 0.03, 0.015];
    seed.stamp = 578;
    let mut copy = at("Pin-2", 0.0, SHOWN);
    copy.class = "moReferencePattern_c";
    copy.rotation = Some(HALF_TURN);
    copy.translation = [-0.06, 0.03, 0.04];
    let mut item = Vec::new();
    put_cstring(&mut item, "Pin-2");
    item.extend([17, 0]);
    put_words(&mut item, &[25]);
    item.extend([0; 20]);
    item.extend([0xff; 8]);
    put_words(&mut item, &[25]);
    put_class_declaration(&mut item, 1, "moLPatternItemId_c");
    item.extend([0; 20]);
    copy.after = item;
    let mut sections = assembly(&[PIN], &[seed, copy]).sections();
    sections.push((
        "Contents/Config-0-ResolvedFeatures".to_owned(),
        resolved_features(25, x_plane(0.0), 0, &[578]),
    ));
    sections.push((
        "swXmlContents/KeyWords".to_owned(),
        br#"<Keywords id="1" Name="Frame"><Feature id="25" Name="MirrorComponent1" Type="MirrorComponent"/></Keywords>"#
            .to_vec(),
    ));
    let projection = project(&sections);
    assert_eq!(codes(&projection), COMMON);
    let [mirror] = projection.mirrors.as_slice() else {
        panic!("one mirror: {:?}", projection.mirrors);
    };
    let FeatureOperation::MirrorComponents(operands) = &mirror.feature.definition.operation else {
        panic!("a typed mirror: {mirror:?}");
    };
    assert_eq!(operands.results.len(), 1);
    assert!(operands.results[0].orientation.is_some());

    // The feature of the design is that mirror, and gets its operands.
    let mut source = outer_header();
    for (section, payload) in &sections {
        source.extend(make_block(0x42, section, payload));
    }
    let result = crate::test_support::decode_bytes(source);
    let features = result
        .ir()
        .design
        .features
        .iter()
        .filter(|feature| feature.name.as_deref() == Some("MirrorComponent1"))
        .map(|feature| &feature.definition.operation)
        .collect::<Vec<_>>();
    assert_eq!(features, [&mirror.feature.definition.operation]);
    let losses = |sections: &[(String, Vec<u8>)]| {
        let mut source = outer_header();
        for (section, payload) in sections {
            source.extend(make_block(0x42, section, payload));
        }
        let result = crate::test_support::decode_bytes(source);
        let code = SldprtLossCode::DesignNativeValueOmitted.kind();
        let losses = &result.report().losses;
        losses
            .iter()
            .filter(|loss| loss.code == code)
            .map(|loss| loss.message.clone())
            .collect::<String>()
    };
    assert_eq!(losses(&sections), "");

    // A value that the mirror has no place for is reported.
    let keywords = sections.last_mut().expect("the keywords");
    keywords.1 = br#"<Keywords id="1" Name="Frame"><Feature id="25" Name="MirrorComponent1" Type="MirrorComponent" Seed="Pin"><Dimension Name="D1">5mm</Dimension></Feature></Keywords>"#.to_vec();
    let omitted = losses(&sections);
    assert!(omitted.contains("D1"), "{omitted}");
    assert!(omitted.contains("Seed"), "{omitted}");
}

/// The names of the design features and the number of occurrences of the
/// document of `sections`.
fn decoded(sections: &[(String, Vec<u8>)]) -> (Vec<String>, usize) {
    let mut source = outer_header();
    for (section, payload) in sections {
        source.extend(make_block(0x42, section, payload));
    }
    let result = crate::test_support::decode_bytes(source);
    let ir = result.ir();
    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validate");
    assert!(report.is_ok(), "{:?}", report.findings);
    let names = ir
        .design
        .features
        .iter()
        .filter_map(|feature| feature.name.as_deref().map(ToOwned::to_owned))
        .collect();
    (names, ir.model.occurrences.len())
}

#[test]
fn the_design_of_an_assembly_without_other_assembly_sections_is_kept() {
    let mut sections = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]).sections();
    sections.push((
        "swXmlContents/KeyWords".to_owned(),
        br#"<Keywords><Sketch Name="Sketch1" Type="Sketch" id="1"/><Extrusion Name="Extrude" Type="BossExtrude" id="31" Profile="1" Operation="Join" EndCondition="Blind"><Dimension Name="Depth">1m</Dimension></Extrusion><Feature id="35" Name="MirrorComponent1" Type="MirrorComponent"/></Keywords>"#
            .to_vec(),
    ));
    let (features, occurrences) = decoded(&sections);
    assert_eq!(occurrences, 1);
    for name in ["Sketch1", "Extrude", "MirrorComponent1"] {
        // The mirror that the assembly types is the one of the timeline.
        let count = features.iter().filter(|feature| *feature == name).count();
        assert_eq!(count, 1, "{name}: {features:?}");
    }
    // The document as a part, which has the same features.
    sections[1].1[6] = b'x';
    let (part, none) = decoded(&sections);
    assert_eq!(none, 0);
    assert!(part.iter().all(|feature| features.contains(feature)));
}

#[test]
fn a_mirror_that_is_not_typed_keeps_its_native_definition() {
    let mut sections = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]).sections();
    // An identity holds the place of its section, so this one comes first.
    sections.insert(
        0,
        (
        "swXmlContents/KeyWords".to_owned(),
        br#"<Keywords><Feature id="35" Name="MirrorComponent1" Type="MirrorComponent" Seed="Pin" Suppressed="1"><Dimension Name="D1">5mm</Dimension></Feature></Keywords>"#
            .to_vec(),
    ),
    );
    let mirror = |sections: &[(String, Vec<u8>)]| {
        let mut source = outer_header();
        for (section, payload) in sections {
            source.extend(make_block(0x42, section, payload));
        }
        let result = crate::test_support::decode_bytes(source);
        let features = &result.ir().design.features;
        let [feature] = features.as_slice() else {
            panic!("one feature: {features:?}");
        };
        assert_eq!(feature.name.as_deref(), Some("MirrorComponent1"));
        (feature.suppressed.clone(), feature.definition.clone())
    };
    let read = mirror(&sections);
    let FeatureOperation::Native { native_options, .. } = &read.1.operation else {
        panic!("a native mirror: {:?}", read.1);
    };
    assert_eq!(native_options.len(), 2, "{native_options:?}");
    // The document as a part has the same feature.
    sections[2].1[6] = b'x';
    assert_eq!(read, mirror(&sections));
}

const SCAN: &str = "read SolidWorks component string";
const DEFINE: &str = "define SolidWorks listed document";

/// The bytes that `run` charges as retained under `operation`.
fn retained<T>(operation: &str, run: impl FnOnce() -> T) -> (T, u64) {
    cadmpeg_core::decode::test_support::charged_at(
        cadmpeg_core::decode::ResourceDimension::RetainedBytes,
        operation,
        run,
    )
}

/// Whether the decoder refuses the document of `sections` with few bytes left.
fn refused(sections: &[(String, Vec<u8>)]) -> bool {
    let mut source = outer_header();
    for (section, payload) in sections {
        source.extend(make_block(0x42, section, payload));
    }
    let scan = scan(&source);
    let read = cadmpeg_core::decode::test_support::with_decode_context_over(
        b"",
        |policy| policy.limits.max_retained_bytes = 100_000,
        |ctx| crate::assembly::read(ctx, &scan).map(|_| ()),
    );
    matches!(read, Err(cadmpeg_core::CodecError::ResourceLimit(_)))
}

/// A framed string of 1000 units that does not decode.
fn undecodable() -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe, 0xff, 0xff];
    bytes.extend(1000_u16.to_le_bytes());
    bytes.extend([0x00, 0xd8].repeat(1000));
    bytes
}

#[test]
fn strings_that_do_not_decode_are_charged_until_the_session_refuses() {
    let whole = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]);
    let plain = whole.sections();
    assert!(!refused(&plain));
    // State objects whose display state name is no text.
    let mut states = plain.clone();
    for _ in 0..200 {
        states[2].1.extend([0x07, 0x81]);
        put_words(&mut states[2].1, &SHOWN);
        put_words(&mut states[2].1, &[0, 6, 1, 0]);
        states[2].1.extend(undecodable());
    }
    let (projection, charged) = retained(SCAN, || project(&states));
    assert_eq!(projection.occurrences().len(), 1);
    assert!(charged > 200 * 2000, "{charged}");
    assert!(refused(&states));
    // Entries whose message is no text.
    let mut entries = Assembly {
        stated: Some(300),
        ..whole
    }
    .sections();
    let end = entries[1]
        .1
        .windows(14)
        .position(|window| window == b"moUnitsTable_c")
        .expect("the end of the entries");
    // The declaration has six bytes before the class name.
    let units = entries[1].1.split_off(end - 6);
    for _ in 0..200 {
        entries[1].1.extend([0x8d, 0x80, 0x8b, 0x80]);
        put_cstring(&mut entries[1].1, "Pin-2");
        put_words(&mut entries[1].1, &[4, 0x4000_0000, 30]);
        entries[1].1.extend([0; 24]);
        put_words(&mut entries[1].1, &[0x65]);
        entries[1].1.push(1);
        entries[1].1.extend(undecodable());
    }
    entries[1].1.extend(units);
    let (projection, charged) = retained(SCAN, || project(&entries));
    assert_eq!(projection.occurrences().len(), 1);
    assert!(
        message(&projection, SldprtLossCode::AssemblyPlacementUnresolved)
            .contains("states 300 listed component(s) and folder(s), and 1 are found")
    );
    assert!(charged > 200 * 2000, "{charged}");
    assert!(refused(&entries));
}

#[test]
fn a_string_longer_than_a_name_is_not_decoded() {
    let name = "p".repeat(2000);
    let sections = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN), at(&name, 0.0, SHOWN)]).sections();
    let (projection, charged) = retained(SCAN, || project(&sections));
    assert_eq!(projection.occurrences().len(), 1);
    assert!(charged < 4000, "{charged}");
}

#[test]
fn many_components_share_one_document_path() {
    const COUNT: usize = 500;
    let stem = "p".repeat(1000);
    let path = format!(r"C:\{stem}.SLDPRT");
    let instances = (1..=COUNT)
        .map(|number| at(&format!("p-{number}"), 0.0, SHOWN))
        .collect::<Vec<_>>();
    let (projection, charged) = retained(DEFINE, || document(&[&path], &instances));
    assert_eq!(projection.occurrences().len(), COUNT);
    assert_eq!(projection.definitions().len(), 2);
    assert_eq!(charged, u64::try_from(path.len() * 5 + 4).expect("small"));
}

#[test]
fn every_configuration_of_a_document_is_charged() {
    let mut sections =
        assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN), at("Pin-2", 0.0, SHOWN)]).sections();
    let mut name = Vec::new();
    put_cstring(&mut name, "Long");
    let first = sections[1]
        .1
        .windows(name.len())
        .position(|window| window == name)
        .expect("a configuration name");
    sections[1].1[first + 4] = b'S';
    let (projection, charged) = retained(DEFINE, || project(&sections));
    assert_eq!(projection.definitions().len(), 3);
    assert_eq!(
        charged,
        2 * u64::try_from(PIN.len() * 5 + 4).expect("small")
    );
}

#[test]
fn many_declared_classes_do_not_slow_each_entry_down() {
    const COUNT: u16 = 20_000;
    let mut sections = Assembly {
        stated: Some(2 + 2 * COUNT),
        ..assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN), at("Pin-2", 0.0, SHOWN)])
    }
    .sections();
    let end = sections[1]
        .1
        .windows(14)
        .position(|window| window == b"moUnitsTable_c")
        .expect("the end of the entries");
    // The declaration has six bytes before the class name.
    let units = sections[1].1.split_off(end - 6);
    let stream = &mut sections[1].1;
    for index in 0..2 * COUNT {
        if index < COUNT {
            put_class_declaration(stream, 1, "moFtrFolder_c");
        } else {
            put_reference(stream, 0x7000, true);
        }
        stream.extend([0x8b, 0x80]);
        put_cstring(stream, "Bolts");
        put_words(stream, &[0, 0x4000_0000, 1000 + u32::from(index)]);
        stream.extend([0; 24]);
        put_words(stream, &[0x65]);
        stream.push(0);
        stream.extend([0x5a; 30]);
        put_cstring(stream, "");
    }
    stream.extend(units);
    let projection = project(&sections);
    assert_eq!(projection.occurrences().len(), 2);
    // The second component gives the number of its class, so each later class
    // is one of a folder. Each other entry is a folder, so none is left out.
    assert!(!codes(&projection)
        .iter()
        .any(|code| code == "assembly.placement-unresolved"));
}

#[test]
fn keywords_copies_that_differ_are_reported() {
    let mut sections = assembly(&[PIN], &[at("Pin-1", 0.0, SHOWN)]).sections();
    let listing = |name: &str| {
        format!(r#"<Keywords><Feature id="25" Name="{name}" Type="MirrorComponent"/></Keywords>"#)
            .into_bytes()
    };
    sections.push((
        "swXmlContents/KeyWords".to_owned(),
        listing("MirrorComponent1"),
    ));
    let one = codes(&project(&sections));
    sections.push((
        "swXmlContents/KeyWords".to_owned(),
        listing("MirrorComponent2"),
    ));
    let two = project(&sections);
    assert_eq!(codes(&two).len(), one.len() + 1, "{:?}", two.losses());
}
