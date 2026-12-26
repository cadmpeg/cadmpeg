// SPDX-License-Identifier: Apache-2.0

use super::{codes, named_block, projection_of, synthetic_scan};
use crate::loss::SldprtLossCode;
use cadmpeg_ir::products::Storage;

const QUARTER_TURN: [f64; 9] = [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
const SHOWN: [u32; 6] = [2, 1, 1, 0, 2, 0];
const LIGHTWEIGHT: [u32; 6] = [2, 1, 1, 0, 1, 0];
const HIDDEN: [u32; 6] = [1, 1, 0, 0, 2, 0];
const SUPPRESSED: [u32; 6] = [2, 1, 1, 0, 0, 0];
const UNREAD: [u32; 6] = [2, 1, 0, 0, 2, 0];

struct Instance {
    name: &'static str,
    rotation: Option<[f64; 9]>,
    translation: [f64; 3],
    state: [u32; 6],
}

fn at(name: &'static str, x: f64, state: [u32; 6]) -> Instance {
    Instance {
        name,
        rotation: None,
        translation: [x, 0.0, 0.0],
        state,
    }
}

fn text(value: &str) -> Vec<u8> {
    let units = value.encode_utf16().collect::<Vec<_>>();
    let mut bytes = vec![0xff, 0xfe, 0xff];
    match u8::try_from(units.len()) {
        Ok(count) if count < 0xff => bytes.push(count),
        _ => {
            bytes.push(0xff);
            bytes.extend(u16::try_from(units.len()).expect("short").to_le_bytes());
        }
    }
    bytes.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
    bytes
}

fn declaration(class: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 1, 0];
    bytes.extend(u16::try_from(class.len()).expect("short").to_le_bytes());
    bytes.extend(class.as_bytes());
    bytes
}

/// The bytes between the fields of a component record.
struct Layout {
    comment: usize,
    head: &'static [u8],
    tail: &'static [u8],
}

const COMMON: Layout = Layout {
    comment: 71,
    head: &[2, 0, 1],
    tail: &[0, 0, 9, 0, 3, 0, 1, 0, 0x69, 0, 0, 0],
};

fn configuration(paths: &[&str], instances: &[Instance]) -> Vec<u8> {
    configuration_as(&COMMON, paths, instances)
}

fn configuration_as(layout: &Layout, paths: &[&str], instances: &[Instance]) -> Vec<u8> {
    let mut bytes = declaration("moAssembly_c");
    bytes.extend(declaration("moExtObjectList_c"));
    for path in paths {
        bytes.extend(text(path));
        bytes.extend([0; 12]);
    }
    for (index, instance) in instances.iter().enumerate() {
        if index == 0 {
            bytes.extend(declaration("moReference_c"));
        } else {
            bytes.extend([0x0d, 0x80]);
        }
        bytes.extend([0x0b, 0x80]);
        bytes.extend(text(instance.name));
        let mut node = vec![0; layout.comment];
        node[7] = 0x40;
        let id = 21 + u32::try_from(index).expect("few");
        node[8..12].copy_from_slice(&id.to_le_bytes());
        bytes.extend(node);
        bytes.extend(text(""));
        bytes.extend(vec![0; if layout.head.len() == 3 { 54 } else { 42 }]);
        bytes.extend(layout.head);
        bytes.push(u8::from(instance.rotation.is_some()));
        for value in instance
            .rotation
            .iter()
            .flatten()
            .chain(&instance.translation)
            .chain(&[1.0])
        {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(layout.tail);
        bytes.extend(text("Long"));
        bytes.extend([0; 16]);
    }
    // A folder of the tree has the same name object without a placement.
    bytes.extend([0x0b, 0x80]);
    bytes.extend(text("Mates-1"));
    bytes.extend([0; 160]);
    bytes
}

fn manager(own: &str, instances: &[Instance]) -> Vec<u8> {
    let mut bytes = declaration("moConfigurationMgr_c");
    for instance in instances {
        bytes.extend([0x0a, 0x80, 0x07, 0x80]);
        for word in instance.state.iter().chain(&[0, 6, 1, 0]) {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend(text(""));
        bytes.extend([0; 20]);
        bytes.extend(text(own));
        bytes.extend(text(instance.name));
        bytes.extend([0; 10]);
        bytes.extend(text(""));
        bytes.extend([0xff, 0xff, 0xff, 0xff, 0xcb, 0, 0, 0]);
    }
    bytes
}

const OWN: &str = r"C:\work\Frame.SLDASM";

fn document(paths: &[&str], instances: &[Instance]) -> super::super::AssemblyProjection {
    projection_of(&synthetic_scan(
        vec![
            named_block("Contents/Config-0", configuration(paths, instances)),
            named_block("Contents/CMgr", manager(OWN, instances)),
        ],
        Vec::new(),
    ))
}

#[test]
fn a_configuration_stream_places_its_listed_components() {
    let mut turned = at("Pin-2", 0.0, LIGHTWEIGHT);
    turned.rotation = Some(QUARTER_TURN);
    turned.translation = [0.01, 0.02, 0.0];
    let projection = document(
        &[
            r"C:\work\Pin.SLDPRT",
            r"C:\work\Sub.SLDASM",
            OWN,
            r"C:\work\Frame.SLDPRT",
        ],
        &[
            at("Pin-1", 0.003, SHOWN),
            turned,
            at("Sub-1", 0.0, HIDDEN),
            at("Frame-1", 0.0, SUPPRESSED),
        ],
    );
    let found = projection
        .occurrences()
        .iter()
        .map(|occurrence| {
            let definition = projection
                .definitions()
                .iter()
                .find(|definition| definition.id == occurrence.prototype)
                .expect("a prototype");
            let Storage::External(document) = &definition.storage else {
                panic!("an external document");
            };
            (
                occurrence.name.as_deref().expect("a name"),
                document.path.as_ref().expect("a path").as_str(),
                occurrence.visible,
                occurrence.suppressed,
            )
        })
        .collect::<Vec<_>>();
    let pin = r"C:\work\Pin.SLDPRT";
    assert_eq!(
        found,
        [
            ("Pin-1", pin, Some(true), Some(false)),
            ("Pin-2", pin, Some(true), Some(false)),
            ("Sub-1", r"C:\work\Sub.SLDASM", Some(false), Some(false)),
            ("Frame-1", r"C:\work\Frame.SLDPRT", Some(false), Some(true)),
        ]
    );
    // One definition for the root and one for each document.
    assert_eq!(projection.definitions().len(), 4);
    let root = projection
        .definitions()
        .iter()
        .find(|definition| definition.is_root())
        .expect("a root");
    assert_eq!(root.source_name.as_deref(), Some("Frame"));
    assert_eq!(root.occurrences.len(), 4);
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
    assert_eq!(
        codes(&projection),
        [SldprtLossCode::AssemblyComponentsExternal
            .kind()
            .local_code()
            .to_string()]
    );
}

#[test]
fn a_component_without_a_state_or_a_document_is_named_in_a_loss() {
    let projection = document(
        &[r"C:\work\Pin.SLDPRT"],
        &[at("Pin-1", 0.0, UNREAD), at("Cap-1", 0.0, SHOWN)],
    );
    let [pin] = projection.occurrences() else {
        panic!("one occurrence: {:?}", projection.occurrences());
    };
    assert_eq!((pin.visible, pin.suppressed), (None, None));
    let losses = projection.losses();
    let of = |code: SldprtLossCode| {
        losses
            .iter()
            .find(|loss| loss.code == code.kind())
            .expect("the loss")
            .message
            .clone()
    };
    assert!(of(SldprtLossCode::AssemblyComponentStateUnread).contains("Pin-1"));
    assert!(of(SldprtLossCode::AssemblyPlacementUnresolved).contains("Cap-1"));
}

#[test]
fn an_assembly_that_lists_no_component_has_an_empty_root() {
    let projection = document(&[], &[]);
    assert!(projection.occurrences().is_empty());
    assert!(projection.losses().is_empty());
    assert_eq!(projection.definitions().len(), 1);
}

#[test]
fn a_component_that_only_the_manager_names_is_not_passed_over() {
    let both = [at("Pin-1", 0.0, SHOWN), at("Pin-2", 0.0, SHOWN)];
    let paths = [r"C:\work\Pin.SLDPRT"];
    let scan = synthetic_scan(
        vec![
            named_block("Contents/Config-0", configuration(&paths, &both[..1])),
            named_block("Contents/CMgr", manager(OWN, &both)),
        ],
        Vec::new(),
    );
    let projection = projection_of(&scan);
    assert_eq!(projection.occurrences().len(), 1);
    assert!(projection.losses().iter().any(|loss| loss.code
        == SldprtLossCode::AssemblyPlacementUnresolved.kind()
        && loss.message.contains("Pin-2")));
}

#[test]
fn two_configuration_streams_do_not_tell_which_components_are_placed() {
    let instances = [at("Pin-1", 0.0, SHOWN)];
    let stream = configuration(&[r"C:\work\Pin.SLDPRT"], &instances);
    let scan = synthetic_scan(
        vec![
            named_block("Contents/Config-0", stream.clone()),
            named_block("Contents/Config-1", stream),
            named_block("Contents/CMgr", manager(OWN, &instances)),
        ],
        Vec::new(),
    );
    let projection = projection_of(&scan);
    assert!(projection.occurrences().is_empty());
    assert_eq!(
        codes(&projection),
        [SldprtLossCode::AssemblyStructureNotTransferred
            .kind()
            .local_code()
            .to_string()]
    );
}

fn read(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    stream: &[u8],
    manager: &[u8],
) -> Result<super::super::native::NativeAssembly, cadmpeg_core::CodecError> {
    super::super::listed::read(ctx, stream, Some(manager)).map(|native| native.expect("a layout"))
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

fn framed(units: u16, content: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe, 0xff, 0xff];
    bytes.extend(units.to_le_bytes());
    bytes.extend(content);
    bytes
}

#[test]
fn markers_inside_a_string_are_not_read_again() {
    // Each four bytes are a marker with a count, and two code units of text.
    let content = [0xff, 0xfe, 0xff, 0x20].repeat(500);
    let long = framed(1000, &content);
    let (strings, charged) = retained(SCAN, || {
        super::super::listed::strings(&super::ctx(), &long, 0)
            .collect::<Result<Vec<_>, _>>()
            .expect("read")
    });
    assert_eq!(strings.len(), 1);
    assert_eq!(strings[0].2, long.len());
    assert_eq!(charged, 2000);
}

#[test]
fn a_string_longer_than_a_name_is_not_decoded() {
    let long = framed(2000, &[b'a', 0].repeat(2000));
    let (strings, charged) = retained(SCAN, || {
        super::super::listed::strings(&super::ctx(), &long, 0).count()
    });
    assert_eq!((strings, charged), (0, 0));
}

#[test]
fn strings_that_do_not_decode_are_charged_until_the_session_refuses() {
    // A lone surrogate behind every marker: each string fails at its first unit.
    let hostile = [0xff, 0xfe, 0xff, 0xfe, 0x00, 0xd8].repeat(4096);
    let (count, charged) = retained(SCAN, || {
        super::super::listed::strings(&super::ctx(), &hostile, 0).count()
    });
    assert_eq!(count, 0);
    assert!(charged > 4000 * 508, "{charged}");
    let refused = cadmpeg_core::decode::test_support::with_decode_context_over(
        b"",
        |policy| policy.limits.max_retained_bytes = 100_000,
        |ctx| super::super::listed::strings(ctx, &hostile, 0).collect::<Result<Vec<_>, _>>(),
    );
    assert!(matches!(
        refused,
        Err(cadmpeg_core::CodecError::ResourceLimit(_))
    ));
}

#[test]
fn many_components_share_one_document_path() {
    const COUNT: usize = 500;
    let stem = "p".repeat(1000);
    let path = format!(r"C:\{stem}.SLDPRT");
    let names = (1..=COUNT)
        .map(|number| &*Box::leak(format!("{stem}-{number}").into_boxed_str()))
        .collect::<Vec<_>>();
    let instances = names
        .iter()
        .map(|name| at(name, 0.0, SHOWN))
        .collect::<Vec<_>>();
    let stream = configuration(&[&path], &instances);
    let manager = manager(OWN, &instances);
    let (native, charged) = retained(DEFINE, || {
        read(&super::ctx(), &stream, &manager).expect("read")
    });
    assert_eq!(native.placements().len(), COUNT);
    let documents = native
        .placements()
        .iter()
        .map(|placement| match placement.prototype() {
            super::super::native::NativePrototype::External { document, .. } => document,
            other => panic!("an external document: {other:?}"),
        })
        .collect::<Vec<_>>();
    assert!(documents
        .iter()
        .all(|document| std::sync::Arc::ptr_eq(document, documents[0])));
    assert_eq!(charged, u64::try_from(path.len() * 5 + 4).expect("small"));
}

#[test]
fn every_configuration_of_a_document_is_charged() {
    let instances = [at("Pin-1", 0.0, SHOWN), at("Pin-2", 0.0, SHOWN)];
    let path = r"C:\work\Pin.SLDPRT";
    let mut stream = configuration(&[path], &instances);
    let last = stream
        .windows(text("Long").len())
        .rposition(|window| window == text("Long"))
        .expect("a configuration name");
    stream[last + 4] = b'S';
    let (native, charged) = retained(DEFINE, || {
        read(&super::ctx(), &stream, &manager(OWN, &instances)).expect("read")
    });
    assert_eq!(native.into_projection().definitions().len(), 3);
    assert_eq!(
        charged,
        2 * u64::try_from(path.len() * 5 + 4).expect("small")
    );
}

#[test]
fn every_record_layout_gives_the_placement_and_the_configuration() {
    let mut boxed = vec![0, 1];
    boxed.extend([0x11; 80]);
    boxed.extend([0x42, 0, 4, 0, 1, 0, 0xc3, 0, 0, 0]);
    let boxed: &'static [u8] = boxed.leak();
    let long = &[0, 0, 0xff, 0x7f, 0x59, 0, 0, 0, 3, 0, 1, 1, 0x66, 0, 0, 0];
    let old: &[u8] = &[0xff, 0xff, 0xff, 0xff, 1];
    for (comment, head, tail) in [
        (71, &[0_u8, 0, 1][..], &long[..]),
        (71, COMMON.head, boxed),
        (67, COMMON.head, boxed),
        (67, old, boxed),
        (67, old, COMMON.tail),
    ] {
        let layout = Layout {
            comment,
            head,
            tail,
        };
        let mut turned = at("Pin-2", 0.01, SHOWN);
        turned.rotation = Some(QUARTER_TURN);
        let instances = [at("Pin-1", 0.003, SHOWN), turned];
        let stream = configuration_as(&layout, &[r"C:\work\Pin.SLDPRT"], &instances);
        let native = read(&super::ctx(), &stream, &manager(OWN, &instances)).expect("read");
        assert!(native.placements().iter().all(|placement| matches!(
            placement.prototype(),
            super::super::native::NativePrototype::External { object, .. }
                if object.as_deref() == Some("Long")
        )));
        let found = native.into_projection();
        let rows = found
            .occurrences()
            .iter()
            .map(|occurrence| occurrence.transform.expect("a placement").affine_rows()[0])
            .collect::<Vec<_>>();
        assert_eq!(rows, [[1.0, 0.0, 0.0, 3.0], [0.0, -1.0, 0.0, 10.0]]);
    }
}

#[test]
fn a_bare_file_name_beside_its_path_is_the_same_document() {
    let projection = document(
        &[r"C:\work\Pin.SLDPRT", "pin.sldprt", "Cap.SLDPRT"],
        &[at("Pin-1", 0.0, SHOWN), at("Cap-1", 0.0, SHOWN)],
    );
    let mut paths = projection
        .definitions()
        .iter()
        .filter_map(|definition| match &definition.storage {
            Storage::External(document) => document
                .path
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str),
            _ => None,
        })
        .collect::<Vec<_>>();
    paths.sort_unstable();
    assert_eq!(paths, [r"C:\work\Pin.SLDPRT", "Cap.SLDPRT"]);
}

#[test]
fn a_name_stated_twice_keeps_only_a_state_that_agrees() {
    let paths = [r"C:\work\Pin.SLDPRT"];
    let shown = [at("Pin-1", 0.0, SHOWN)];
    let visible = |second: [u32; 6]| {
        let mut twice = manager(OWN, &shown);
        twice.extend(manager(OWN, &[at("Pin-1", 0.0, second)]));
        read(&super::ctx(), &configuration(&paths, &shown), &twice)
            .expect("read")
            .into_projection()
            .occurrences()[0]
            .visible
    };
    assert_eq!(visible(SHOWN), Some(true));
    assert_eq!(visible(HIDDEN), None);
    assert_eq!(visible(UNREAD), None);
}

#[test]
fn a_state_behind_a_class_declaration_is_read() {
    let hidden = [at("Pin-1", 0.0, HIDDEN)];
    let mut declared = manager(OWN, &hidden);
    let reference = declared
        .windows(2)
        .position(|window| window == [0x07, 0x80])
        .expect("a class reference");
    declared.splice(reference..reference + 2, declaration("moConfig_c"));
    let stream = configuration(&[r"C:\work\Pin.SLDPRT"], &hidden);
    let native = read(&super::ctx(), &stream, &declared).expect("read");
    assert_eq!(
        native.into_projection().occurrences()[0].visible,
        Some(false)
    );
}
