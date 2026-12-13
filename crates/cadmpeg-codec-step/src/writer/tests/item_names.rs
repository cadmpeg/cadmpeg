// SPDX-License-Identifier: Apache-2.0
//! Representation item names given to emitted instances.

use crate::writer::Emitter;

#[test]
fn an_unset_name_is_replaced_in_place() {
    let mut emitter = Emitter::new();
    let line = emitter.emit("LINE", "'',#2,#3");
    assert_eq!(emitter.named(line, "axis's line"), Some(line));
    assert_eq!(emitter.into_lines(), ["#1 = LINE('axis''s line',#2,#3);"]);
}

#[test]
fn a_complex_instance_takes_the_name_of_its_representation_item() {
    let mut emitter = Emitter::new();
    let curve = emitter.emit_raw(
        "B_SPLINE_CURVE",
        "( B_SPLINE_CURVE(1,(#2,#3),.UNSPECIFIED.,.F.,.F.) CURVE() GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('') )",
    );
    assert_eq!(emitter.named(curve, "edge"), Some(curve));
    assert_eq!(
        emitter.into_lines(),
        ["#1 = ( B_SPLINE_CURVE(1,(#2,#3),.UNSPECIFIED.,.F.,.F.) CURVE() GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('edge') );"]
    );
}

#[test]
fn the_last_interned_instance_is_named_in_place_and_no_longer_interned() {
    let mut emitter = Emitter::new();
    let point = emitter.emit_interned("CARTESIAN_POINT", "'',(1.,2.,3.)");
    assert_eq!(emitter.named(point, "mark"), Some(point));
    let unnamed = emitter.emit_interned("CARTESIAN_POINT", "'',(1.,2.,3.)");
    assert_ne!(unnamed, point);
    assert_eq!(
        emitter.into_lines(),
        [
            "#1 = CARTESIAN_POINT('mark',(1.,2.,3.));",
            "#2 = CARTESIAN_POINT('',(1.,2.,3.));",
        ]
    );
}

#[test]
fn an_interned_instance_that_a_later_instance_uses_keeps_its_name() {
    let mut emitter = Emitter::new();
    let point = emitter.emit_interned("CARTESIAN_POINT", "'',(1.,2.,3.)");
    emitter.emit("VERTEX_POINT", &format!("'',{point}"));
    let named = emitter.named(point, "mark").expect("named copy");
    assert_ne!(named, point);
    assert_eq!(
        emitter.emit_interned("CARTESIAN_POINT", "'',(1.,2.,3.)"),
        point
    );
    assert_eq!(
        emitter.into_lines(),
        [
            "#1 = CARTESIAN_POINT('',(1.,2.,3.));",
            "#2 = VERTEX_POINT('',#1);",
            "#3 = CARTESIAN_POINT('mark',(1.,2.,3.));",
        ]
    );
}

#[test]
fn interned_instances_distinguish_types_and_parameters() {
    let mut emitter = Emitter::new();
    let point = emitter.emit_interned("CARTESIAN_POINT", "'',(1.,2.,3.)");
    let direction = emitter.emit_interned("DIRECTION", "'',(1.,2.,3.)");
    let other_point = emitter.emit_interned("CARTESIAN_POINT", "'',(1.,2.,4.)");
    assert_ne!(point, direction);
    assert_ne!(point, other_point);
    assert_eq!(
        emitter.emit_interned("CARTESIAN_POINT", "'',(1.,2.,3.)"),
        point
    );
    assert_eq!(
        emitter.emit_interned("DIRECTION", "'',(1.,2.,3.)"),
        direction
    );
    assert_eq!(
        emitter.emit_interned("CARTESIAN_POINT", "'',(1.,2.,4.)"),
        other_point
    );
}

#[test]
fn a_set_name_is_kept() {
    let mut emitter = Emitter::new();
    let line = emitter.emit("LINE", "'kept',#2,#3");
    assert_eq!(emitter.named(line, "other"), None);
    assert_eq!(emitter.into_lines(), ["#1 = LINE('kept',#2,#3);"]);
}
