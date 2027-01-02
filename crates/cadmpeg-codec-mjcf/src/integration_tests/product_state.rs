// SPDX-License-Identifier: Apache-2.0
//! The product that a written model shows, on documents whose current product
//! is not the one that their stored occurrences show.

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::product_state::{
    self, assert_marks_named, documents, partly_stated, Extent,
};

use crate::MjcfCodec;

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

/// The `pos` and `quat` of an element, in metres.
fn place(node: roxmltree::Node<'_, '_>) -> Rows {
    let mut rows = ORIGIN;
    if let [w, x, y, z] = numbers(node, "quat")[..] {
        let turn = [
            [
                1.0 - 2.0 * (y * y + z * z),
                2.0 * (x * y - z * w),
                2.0 * (x * z + y * w),
            ],
            [
                2.0 * (x * y + z * w),
                1.0 - 2.0 * (x * x + z * z),
                2.0 * (y * z - x * w),
            ],
            [
                2.0 * (x * z - y * w),
                2.0 * (y * z + x * w),
                1.0 - 2.0 * (x * x + y * y),
            ],
        ];
        for (row, turned) in rows.iter_mut().zip(turn) {
            row[..3].copy_from_slice(&turned);
        }
    }
    for (row, value) in rows.iter_mut().zip(numbers(node, "pos")) {
        row[3] = value;
    }
    rows
}

/// What the file that `ir` becomes shows, and the codes of its losses.
fn written(ir: &CadIr) -> (Vec<Extent>, Vec<String>) {
    let plan = Encoder::plan(&MjcfCodec, EncodeInput::new(ir, None)).expect("plan");
    let losses = plan.report().losses.iter();
    let codes = losses
        .map(|loss| loss.code.local_code().to_owned())
        .collect();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write");
    let model = roxmltree::Document::parse(std::str::from_utf8(&bytes).expect("text"));
    let model = model.expect("a model");
    let mut extents: Vec<_> = model
        .descendants()
        .filter(|node| node.has_tag_name("geom"))
        .map(|geom| {
            let mesh = geom.attribute("mesh").expect("the mesh of a body");
            let mut assets = model.descendants();
            let mesh = assets
                .find(|node| node.has_tag_name("mesh") && node.attribute("name") == Some(mesh))
                .expect("a mesh of the model");
            let bodies = geom.ancestors().filter(|node| node.has_tag_name("body"));
            let rows = bodies.fold(place(geom), |inner, body| within(&place(body), &inner));
            let vertices = numbers(mesh, "vertex");
            let points = vertices.chunks_exact(3);
            // The viewer of MuJoCo shows the first three groups.
            let group = numbers(geom, "group").first().copied();
            Extent::of(
                points.map(|point| millimetres(at(&rows, [point[0], point[1], point[2]]))),
                group.unwrap_or_default() < 3.0,
            )
        })
        .collect();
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

/// The configuration that suppresses `tall-1` is marked, so what else it
/// states of an instance is not known (`cadir-v11.md` §5.11).
#[test]
fn a_state_that_the_document_states_in_part_is_named_in_one_loss() {
    let mut stated = documents()
        .into_iter()
        .find(|stated| stated.name == "suppressed by the active configuration")
        .expect("the document");
    product_state::mark(&mut stated.ir, "open");
    let (extents, codes) = written(&stated.ir);
    assert_eq!(extents, product_state::extents(&stated.current));
    for code in ["state.unresolved", "component.absent"] {
        let charged = codes.iter().filter(|held| *held == code);
        assert_eq!(charged.count(), 1, "{code}");
    }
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
            let plan = Encoder::plan(&MjcfCodec, EncodeInput::new(ir, None)).expect("plan");
            plan.report().losses.clone()
        };
        assert_marks_named(&stated.ir, losses, &at);
    }
}
