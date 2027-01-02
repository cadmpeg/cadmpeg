// SPDX-License-Identifier: Apache-2.0
//! The product that a written model shows, on documents whose current product
//! is not the one that their stored occurrences show.

use std::collections::BTreeMap;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::product_state::{
    self, assert_marks_named, documents, partly_stated, Extent,
};

use crate::UrdfCodec;

const UNSTATED: &str = "an unstated placement";

/// A rotation and a translation, by rows.
type Rows = [[f64; 4]; 3];

const ORIGIN: Rows = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
];

fn at(rows: &Rows, [x, y, z]: [f64; 3]) -> [f64; 3] {
    rows.map(|row| row[0] * x + row[1] * y + row[2] * z + row[3])
}

/// `inner` in the frame `outer`.
fn within(outer: &Rows, inner: &Rows) -> Rows {
    outer.map(|row| {
        std::array::from_fn(|column| {
            let turned: f64 = (0..3).map(|axis| row[axis] * inner[axis][column]).sum();
            turned + if column == 3 { row[3] } else { 0.0 }
        })
    })
}

fn numbers(node: roxmltree::Node<'_, '_>, name: &str) -> Vec<f64> {
    let values = node.attribute(name).unwrap_or_default();
    let values = values.split_ascii_whitespace();
    values
        .map(|value| value.parse().expect("a number"))
        .collect()
}

fn millimetres(point: [f64; 3]) -> [f64; 3] {
    point.map(|metres| metres * 1000.0)
}

/// The `origin` of an element: the turns about the fixed axes x, y, and z, in
/// this order, and then the translation in metres.
fn place(node: roxmltree::Node<'_, '_>) -> Rows {
    let Some(origin) = child(node, "origin") else {
        return ORIGIN;
    };
    let turns = numbers(origin, "rpy");
    let mut rows = ORIGIN;
    for (axis, angle) in turns.into_iter().enumerate() {
        let (sine, cosine) = angle.sin_cos();
        let [from, to] = [(axis + 1) % 3, (axis + 2) % 3];
        let mut turn = ORIGIN;
        turn[from][from] = cosine;
        turn[from][to] = -sine;
        turn[to][from] = sine;
        turn[to][to] = cosine;
        rows = within(&turn, &rows);
    }
    for (row, value) in rows.iter_mut().zip(numbers(origin, "xyz")) {
        row[3] = value;
    }
    rows
}

fn child<'a>(node: roxmltree::Node<'a, 'a>, tag: &str) -> Option<roxmltree::Node<'a, 'a>> {
    node.children().find(|child| child.has_tag_name(tag))
}

/// The corners of the triangles of a binary STL file.
fn corners(stl: &[u8]) -> Vec<[f64; 3]> {
    stl[84..]
        .chunks_exact(50)
        .flat_map(|triangle| triangle[12..48].chunks_exact(12))
        .map(|corner| {
            std::array::from_fn(|axis| {
                let lane = &corner[4 * axis..4 * axis + 4];
                f64::from(f32::from_le_bytes(lane.try_into().expect("four bytes")))
            })
        })
        .collect()
}

/// What the files that `ir` becomes show, and the codes of their losses.
fn written(ir: &CadIr) -> (Vec<Extent>, Vec<String>) {
    let plan = Encoder::plan(&UrdfCodec, EncodeInput::new(ir, None)).expect("plan");
    let losses = plan.report().losses.iter();
    let codes = losses
        .map(|loss| loss.code.local_code().to_owned())
        .collect();
    let mut files = BTreeMap::new();
    plan.write_each(|output, bytes| {
        let name = output.name.as_ref().map(ToString::to_string);
        files.insert(name, bytes.to_vec());
        Ok(())
    })
    .expect("write");
    let model = std::str::from_utf8(&files[&None]).expect("text");
    let model = roxmltree::Document::parse(model).expect("a model");
    let elements = |tag| {
        let children = model.root_element().children();
        children.filter(move |node| node.has_tag_name(tag))
    };
    // A model states a joint after the link that holds it.
    let mut links: BTreeMap<&str, Rows> = BTreeMap::new();
    for joint in elements("joint") {
        let link = |tag| child(joint, tag)?.attribute("link");
        let parent = link("parent").expect("a parent");
        let above = links.get(parent).copied().unwrap_or(ORIGIN);
        links.insert(
            link("child").expect("a child"),
            within(&above, &place(joint)),
        );
    }
    let mut extents = Vec::new();
    for link in elements("link") {
        let name = link.attribute("name").expect("a name");
        let frame = links.get(name).copied().unwrap_or(ORIGIN);
        let shapes = |tag| {
            let shapes = link.children().filter(move |node| node.has_tag_name(tag));
            shapes.map(|shape| {
                let mesh = child(shape, "geometry").and_then(|form| child(form, "mesh"));
                let file = mesh.and_then(|mesh| mesh.attribute("filename"));
                (file.expect("the mesh of a body"), place(shape))
            })
        };
        let shown: Vec<_> = shapes("visual").collect();
        // A hidden body has a collision and no visual.
        let hidden = shapes("collision").filter(|shape| !shown.contains(shape));
        for ((file, own), visible) in (shown.iter().copied().map(|shape| (shape, true)))
            .chain(hidden.map(|shape| (shape, false)))
        {
            let rows = within(&frame, &own);
            let points = corners(&files[&Some(file.to_owned())]);
            extents.push(Extent::of(
                points
                    .into_iter()
                    .map(|point| millimetres(at(&rows, point))),
                visible,
            ));
        }
    }
    extents.sort_unstable();
    (extents, codes)
}

#[test]
fn a_written_model_shows_the_product_the_document_states() {
    for stated in documents() {
        if stated.name == UNSTATED {
            continue;
        }
        let (extents, codes) = written(&stated.ir);
        assert_eq!(
            extents,
            product_state::extents(&stated.current),
            "{}",
            stated.name
        );
        let absent = stated.current.iter().any(|held| held.absence.is_some());
        assert_eq!(
            codes.contains(&"component.absent".to_owned()),
            absent,
            "{}",
            stated.name
        );
        assert!(!codes.contains(&"placement.assumed".to_owned()));
    }
}

/// The sub-assembly `arm-1` states no placement, and the model takes the
/// origin of the root for it.
#[test]
fn a_component_without_a_placement_stands_at_the_origin_of_its_owner_with_a_loss() {
    let stated = documents()
        .into_iter()
        .find(|stated| stated.name == UNSTATED)
        .expect("the document");
    let (extents, codes) = written(&stated.ir);
    let [mm_10, mm_20, mm_40, mm_50] = [10_000, 20_000, 40_000, 50_000];
    let short = Extent {
        low: [0; 3],
        high: [mm_10, mm_20, mm_10],
        visible: true,
    };
    let tall = Extent {
        low: [mm_40, 0, 0],
        high: [mm_50, mm_20, mm_20],
        visible: true,
    };
    assert_eq!(extents, [short, short, tall]);
    assert!(codes.contains(&"placement.assumed".to_owned()));
}

/// A marked record leaves values open and keeps what it states
/// (`cadir-v11.md` §3.4), so the model shows what the document without the
/// marks shows.
#[test]
fn a_document_with_marked_records_shows_what_they_state_with_a_loss_for_each() {
    for (stated, marked) in partly_stated() {
        if stated.name == UNSTATED {
            continue;
        }
        let at = format!("{}: {marked:?}", stated.name);
        let (extents, _) = written(&stated.ir);
        assert_eq!(extents, product_state::extents(&stated.current), "{at}");
        let losses = |ir: &CadIr| {
            let plan = Encoder::plan(&UrdfCodec, EncodeInput::new(ir, None)).expect("plan");
            plan.report().losses.clone()
        };
        assert_marks_named(&stated.ir, losses, &at);
    }
}
