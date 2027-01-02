// SPDX-License-Identifier: Apache-2.0

use super::{first_layout_cache, model_views, ModelView, ModelViews, ViewKind};
use crate::om::model_objects::{ModelObjectTable, OmSectionSpan};
use crate::om::TypeDefinition;
use crate::test_support::test_bytes::shifted_f64_bytes;
use crate::test_support::type_definitions;
use cadmpeg_ir::math::Vector3;

const CLASSES: [&str; 11] = [
    "UGS::OM::RootObject",
    "UGS::RM_part",
    "UGS::RM_creation_display_data",
    "UGS::MATRIX",
    "UGS::VIEW_base",
    "UGS::LAYOUT_base",
    "UGS::LAYOUT_member_view",
    "UGS::OM::OptPointerValue",
    "UGS::RM_one_complex_record_area",
    "UGS::RM_one_link_record_area",
    "UGS::NAMREC",
];
const OPTION: u8 = 8;
const NAME: u8 = 9;
const LINK: u8 = 10;
const NAMREC: u8 = 11;
const DEFAULT_ROW: u8 = 3;
const LAYOUT_PLACE: u8 = 7;

/// Saves 0 and 1.
const SAVES: [u8; 2] = [0x01, 0x02];
const NULL: u8 = 0xff;
const PRESENT: u8 = 0x04;

// The objects of a section, by index.
const PART: u8 = 1;
const MATRIX: u8 = 2;
const FIRST_VIEW: u8 = 3;
const SECOND_VIEW: u8 = 4;
const MODEL_LAYOUT: u8 = 5;
const SHEET_LAYOUT: u8 = 6;
const LAYOUT_CACHE: u8 = 7;

fn link(own: u8, target: u8) -> u8 {
    0x40 + target - own
}

fn scalars(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|&value| match value {
            0.0 => vec![0x00],
            value => shifted_f64_bytes(value * 4.0).to_vec(),
        })
        .collect()
}

/// A view that shows `x` to the right and `z` up, twelve high.
struct View {
    own: u8,
    next: u8,
    name: &'static str,
    subtype: u8,
    state: u8,
}

const FRONT: View = View {
    own: FIRST_VIEW,
    next: SECOND_VIEW,
    name: "Front",
    subtype: 0x08,
    state: PRESENT,
};

const CUT: View = View {
    own: SECOND_VIEW,
    next: SECOND_VIEW,
    name: "Cut #1",
    subtype: 0x12,
    state: PRESENT,
};

impl View {
    fn bytes(&self) -> Vec<u8> {
        let next = if self.next == self.own {
            NULL
        } else {
            link(self.own, self.next)
        };
        let mut out = SAVES.to_vec();
        out.extend([next, OPTION, 0x00, 0xf0, 0x02, NAME, LINK, 0x00]);
        out.extend([0xe0, 0x40, 0x01, 0x00, 0x61, link(self.own, MATRIX)]);
        out.extend([0xa7, 0x01, 0x66, NAMREC, 0x03]);
        out.push(u8::try_from(self.name.len() + 2).unwrap());
        out.extend(self.name.as_bytes());
        out.extend([0x00, 0x02]);
        out.extend([0x3d, self.subtype, self.state, 0x01]);
        // The color has a 16-bit form.
        out.extend([0xc0, 0x45, 0x00, 0x00, 0xc0, 0x7f, 0xff, 0x01]);
        out.extend(scalars(&[-3.0, 5.0, 7.0]));
        out.extend(scalars(&[-8.0, 8.0, -6.0, 6.0, -20.0, 20.0, 0.75]));
        out.extend([0xee; 4]);
        out
    }
}

fn layout(own: u8, view: u8, cached: bool, sheets: u8) -> Vec<u8> {
    let mut out = SAVES.to_vec();
    out.extend([NULL, 0x00, 0x3e, 0x02, PRESENT, 0x01]);
    out.extend([0x01, 0x02, LAYOUT_PLACE, 0x00, 0x00, 0x00, 0x00]);
    out.push(link(own, view));
    if cached {
        out.extend([0x01, 0x02, link(own, LAYOUT_CACHE)]);
    } else {
        out.push(0x00);
    }
    out.extend([link(own, view), 0x02, sheets]);
    out
}

/// The objects of a section whose display shows `CUT`, although the layout
/// lists `FRONT`.
fn objects() -> Vec<Vec<u8>> {
    let mut part = SAVES.to_vec();
    part.extend([0x01, 0x04, link(PART, MATRIX), link(PART, FIRST_VIEW)]);
    part.push(link(PART, MODEL_LAYOUT));
    part.extend([0x01, 0x02, DEFAULT_ROW, 0xff, 0x7f, 0xff, 0xff, 0xff]);
    part.extend([0x02, 0x08, 0x47, 0x00, 0x01]);
    part.extend([NULL; 3]);
    part.extend([0x01, 0x04, 0x38, 0x3d, 0x3e]);

    let mut matrix = SAVES.to_vec();
    matrix.extend([NULL, 0x00, 0x38, 0x01, 0x03, 0x02]);
    matrix.extend(scalars(&[1.0, 0.0, 0.0, 0.0, 0.0, 1.0]));

    let mut model = layout(MODEL_LAYOUT, FIRST_VIEW, true, 0);
    model[2] = link(MODEL_LAYOUT, SHEET_LAYOUT);
    let sheet = layout(SHEET_LAYOUT, FIRST_VIEW, true, 1);
    let cache = vec![NULL, link(LAYOUT_CACHE, SECOND_VIEW)];
    vec![
        vec![link(0, PART), 0x00],
        part,
        matrix,
        FRONT.bytes(),
        CUT.bytes(),
        model,
        sheet,
        cache,
    ]
}

/// The last object has no object ID, and an unused one closes the table.
fn with_table<T>(
    objects: &[Vec<u8>],
    read: impl FnOnce(&ModelObjectTable<'_>, &[TypeDefinition<'_>]) -> T,
) -> T {
    const MARKER: usize = 12;
    let mut section = vec![0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0];
    section.extend(b"OM\x01\x01");
    section.extend([0xaa; 16]);
    let mut places = Vec::new();
    for object in objects {
        places.push(u32::try_from(section.len() - MARKER).unwrap());
        section.extend(object);
    }
    places.push(u32::try_from(section.len() - MARKER).unwrap());
    section.extend([0; 4]);
    for place in places {
        section.extend(place.to_le_bytes());
    }
    let ids = u32::try_from(objects.len()).unwrap() - 1;
    section.extend(ids.to_le_bytes());
    for id in 0..ids {
        section.extend((100 + id).to_le_bytes());
    }
    section.extend([0x11; 16]);
    let table = ModelObjectTable::parse(OmSectionSpan {
        file_offset: 1000,
        bytes: &section,
    })
    .expect("object table");
    read(&table, &type_definitions(CLASSES))
}

fn read(objects: &[Vec<u8>]) -> Option<ModelViews> {
    with_table(objects, |table, classes| model_views(Some(table), classes))
}

fn names(views: &ModelViews) -> Vec<&str> {
    views.views.iter().map(|view| view.name.as_str()).collect()
}

#[test]
fn a_view_states_its_axes_its_center_and_its_height() {
    let objects = objects();
    let views = read(&objects).unwrap();
    let before = objects[..usize::from(FIRST_VIEW)].iter().map(Vec::len);
    let place = 32 + before.sum::<usize>();
    assert_eq!((views.unread, views.complete), (0, true));
    assert_eq!(names(&views), ["Front", "Cut #1"]);
    assert_eq!(
        views.views[0],
        ModelView {
            source_offset: 1000 + u64::try_from(place).unwrap(),
            name: "Front".to_owned(),
            kind: ViewKind::Model,
            axes: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(0.0, -1.0, 0.0),
            ],
            // The point whose view coordinates are zero:
            // x - 3 = 0, z + 5 = 0, and -y + 7 = 0.
            center: Vector3::new(3.0, 7.0, -5.0),
            height: 12.0,
            depth: 20.0,
            shown: false,
        }
    );
}

#[test]
fn the_cache_of_the_model_layout_names_the_view_on_the_display() {
    let shown = |objects: &[Vec<u8>]| {
        let views = read(objects).unwrap().views;
        let shown = views.into_iter().filter(|view| view.shown);
        shown.map(|view| view.name).collect::<Vec<_>>()
    };
    let mut objects = objects();
    assert_eq!(shown(&objects), ["Cut #1"]);
    objects[usize::from(MODEL_LAYOUT)] = layout(MODEL_LAYOUT, FIRST_VIEW, false, 0);
    assert!(shown(&objects).is_empty());
}

#[test]
fn the_subtype_states_the_kind_of_a_view() {
    for (subtype, kind) in [
        (0x08, ViewKind::Model),
        (0x12, ViewKind::Section),
        (0x0b, ViewKind::Other),
    ] {
        let mut objects = objects();
        objects[usize::from(SECOND_VIEW)] = View { subtype, ..CUT }.bytes();
        assert_eq!(read(&objects).unwrap().views[1].kind, kind);
    }
}

#[test]
fn an_unknown_form_leaves_out_its_view_and_no_other() {
    let place = usize::from(FIRST_VIEW);
    // The class of an option, the class of an area, a null link to the matrix,
    // and the type.
    let forms: [(usize, u8); 4] = [(3, 7), (7, 12), (15, NULL), (29, 0x3e)];
    for (at, byte) in forms {
        let mut objects = objects();
        objects[place][at] = byte;
        let views = read(&objects).unwrap();
        assert_eq!(names(&views), ["Cut #1"], "{at}");
        assert_eq!((views.unread, views.complete), (1, true), "{at}");
    }
    let after_box = objects()[place].len() - 12;
    for len in 3..after_box {
        let mut objects = objects();
        objects[place].truncate(len);
        assert_eq!(names(&read(&objects).unwrap()), ["Cut #1"], "{len}");
    }
}

#[test]
fn a_view_that_the_part_does_not_have_now_is_not_an_unread_one() {
    for state in [0x01, 0x03, 0x07] {
        let mut objects = objects();
        objects[usize::from(FIRST_VIEW)] = View { state, ..FRONT }.bytes();
        let views = read(&objects).unwrap();
        assert_eq!(names(&views), ["Cut #1"], "{state}");
        assert_eq!((views.unread, views.complete), (0, true), "{state}");
    }
}

#[test]
fn a_chain_that_does_not_end_is_not_complete() {
    let mut objects = objects();
    objects[usize::from(SECOND_VIEW)][2] = link(SECOND_VIEW, FIRST_VIEW);
    let views = read(&objects).unwrap();
    assert_eq!(names(&views), ["Front", "Cut #1"]);
    assert!(!views.complete);

    let mut objects = self::objects();
    objects[usize::from(PART)][2] = 0x07;
    let views = read(&objects).unwrap();
    assert!(views.views.is_empty() && !views.complete);

    let views = model_views(None, &type_definitions(CLASSES)).unwrap();
    assert!(views.views.is_empty() && !views.complete);
    assert_eq!(model_views(None, &type_definitions(["UGS::MATRIX"])), None);
}

#[test]
fn the_first_cache_is_the_lowest_one_that_a_layout_lists() {
    let first = |objects: &[Vec<u8>]| with_table(objects, first_layout_cache);
    let mut objects = objects();
    assert_eq!(first(&objects), Some(usize::from(LAYOUT_CACHE)));

    // One of two layouts lists an object before the cache.
    let sheet = objects[usize::from(SHEET_LAYOUT)].clone();
    let listed = sheet.len() - 4;
    objects[usize::from(SHEET_LAYOUT)][listed] = link(SHEET_LAYOUT, SECOND_VIEW);
    assert_eq!(first(&objects), Some(usize::from(SECOND_VIEW)));

    // Without a layout that reads, nothing states the place.
    objects[usize::from(SHEET_LAYOUT)] = sheet[..listed].to_vec();
    assert_eq!(first(&objects), None);
}
