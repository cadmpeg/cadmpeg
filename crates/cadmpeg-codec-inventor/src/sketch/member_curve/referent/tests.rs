// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::test_support::carrier::{
    put_double, put_fields, put_header, put_int, put_name, put_plain, put_state, INT, REF,
};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::math::Point3;

use super::attach;
use crate::kernel::{keyed_curves, parse_carrier, KeyedCurve};
use crate::sketch::SketchInventory;
use crate::test_support::history_carrier::framed_carrier;

const WIDTH: RefWidth = RefWidth::Four;

struct Intcurve {
    key: i64,
    reversed: bool,
    poles: [[f64; 3]; 3],
    range: [f64; 2],
}

fn put_intcurve(out: &mut Vec<u8>, curve: &Intcurve) {
    put_fields(
        out,
        WIDTH,
        "intcurve-curve",
        &[(REF, -1), (INT, curve.key), (REF, -1)],
    );
    out.push(if curve.reversed { 0x0a } else { 0x0b });
    out.push(0x0f);
    put_name(out, "exact_int_cur");
    put_int(out, WIDTH, INT, 23_200);
    put_int(out, WIDTH, 0x15, 0);
    put_name(out, "nubs");
    put_int(out, WIDTH, INT, 2);
    put_int(out, WIDTH, 0x15, 0);
    put_int(out, WIDTH, INT, 2);
    for knot in [0.0, 1.0] {
        put_double(out, knot);
        put_int(out, WIDTH, INT, 2);
    }
    for coordinate in curve.poles.as_flattened() {
        put_double(out, *coordinate);
    }
    put_double(out, 0.001);
    out.push(0x10);
    for end in curve.range {
        out.push(0x0a);
        put_double(out, end);
    }
    out.push(0x11);
}

fn read(records: &[Intcurve], keys: &[u32]) -> BTreeMap<u32, KeyedCurve> {
    let mut kernel = Vec::new();
    put_header(&mut kernel, WIDTH);
    put_plain(&mut kernel, WIDTH, "asmheader", &[]);
    for curve in records {
        put_intcurve(&mut kernel, curve);
    }
    put_state(&mut kernel, WIDTH, (13, -1, -1, 0), &[]);
    let payload = framed_carrier(&kernel);
    let arena = DecodeArena::new();
    let (ctx, view) = DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::default())
        .expect("synthetic carrier fits policy");
    let carrier = parse_carrier(view, &cadmpeg_ir::identity_key!("segment"), 7, 100, 18)
        .expect("carrier parses");
    let header = carrier.header.as_deref().expect("header");
    let keys = keys.iter().copied().collect::<BTreeSet<_>>();
    ctx.scratch(payload.len(), |scratch| {
        keyed_curves(scratch, &carrier, header, &keys)
    })
    .expect("records frame")
    .expect("records fit")
}

fn arch(key: i64) -> Intcurve {
    Intcurve {
        key,
        reversed: false,
        poles: [[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0]],
        range: [0.0, 1.0],
    }
}

fn ends(keyed: &KeyedCurve) -> [Point3; 2] {
    let poles = keyed.curve.control_points();
    [
        poles.first().expect("first pole").get(),
        poles.last().expect("last pole").get(),
    ]
}

pub(crate) fn attach_arch(inventory: &mut SketchInventory, key: u32, shift: [f64; 3]) {
    let poles = arch(0)
        .poles
        .map(|pole| std::array::from_fn(|axis| pole[axis] + shift[axis]));
    let curves = read(
        &[Intcurve {
            poles,
            ..arch(i64::from(key))
        }],
        &[key],
    );
    attach(inventory, &HashMap::from([("segment".to_owned(), curves)]));
}

#[test]
fn a_key_selects_its_one_spline_curve_record() {
    let curves = read(&[arch(5), arch(6), arch(6)], &[5, 6, 7]);
    assert_eq!(curves.keys().copied().collect::<Vec<_>>(), [5]);
    let curve = &curves[&5];
    assert_eq!(
        ends(curve),
        [Point3::new(0.0, 0.0, 0.0), Point3::new(20.0, 0.0, 0.0)]
    );
    assert!((curve.fit_tolerance_mm - 0.01).abs() < 1.0e-12);
}

#[test]
fn the_stored_range_cuts_the_curve() {
    let curves = read(
        &[Intcurve {
            range: [0.0, 0.5],
            ..arch(5)
        }],
        &[5],
    );
    let [start, end] = ends(&curves[&5]);
    assert!(start.distance(Point3::new(0.0, 0.0, 0.0)) < 1.0e-9);
    assert!(end.distance(Point3::new(10.0, 5.0, 0.0)) < 1.0e-9);
}

#[test]
fn a_reversed_record_runs_backward_over_the_negated_parameter() {
    let curves = read(
        &[Intcurve {
            reversed: true,
            range: [-1.0, -0.5],
            ..arch(5)
        }],
        &[5],
    );
    let [start, end] = ends(&curves[&5]);
    assert!(start.distance(Point3::new(20.0, 0.0, 0.0)) < 1.0e-9);
    assert!(end.distance(Point3::new(10.0, 5.0, 0.0)) < 1.0e-9);
}
