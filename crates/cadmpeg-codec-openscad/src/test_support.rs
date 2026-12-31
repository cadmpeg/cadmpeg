// SPDX-License-Identifier: Apache-2.0
//! Synthetic `OpenSCAD` `.csg` and `.scad` test fixtures.

pub(crate) fn csg_evaluated_bracket() -> Vec<u8> {
    br"// Evaluated CSG tree fixture
group() {
  difference() {
    multmatrix([[1, 0, 0, 10], [0, 1, 0, 20], [0, 0, 1, 0], [0, 0, 0, 1]]) {
      cube(size = [30, 20, 10], center = true);
    }
    multmatrix([[1, 0, 0, 10], [0, 1, 0, 20], [0, 0, 1, -1], [0, 0, 0, 1]]) {
      cylinder($fn = 32, $fa = 12, $fs = 2, h = 12, r1 = 4, r2 = 4, center = false);
    }
  }
  union() {
    sphere($fn = 24, r = 5);
    cylinder(h = 8, r1 = 6, r2 = 2, center = true);
  }
}
"
    .to_vec()
}

pub(crate) fn csg_polyhedron_box() -> Vec<u8> {
    br"color([0.2, 0.6, 0.8, 1.0]) {
  multmatrix([[1, 0, 0, 5], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]]) {
    polyhedron(
      points = [
        [0, 0, 0], [10, 0, 0], [10, 10, 0], [0, 10, 0],
        [0, 0, 10], [10, 0, 10], [10, 10, 10], [0, 10, 10]
      ],
      faces = [
        [0, 1, 2, 3],
        [4, 5, 1, 0],
        [7, 6, 5, 4],
        [5, 6, 2, 1],
        [6, 7, 3, 2],
        [7, 4, 0, 3]
      ],
      convexity = 1
    );
  }
}
"
    .to_vec()
}

pub(crate) fn scad_parametric_assembly() -> Vec<u8> {
    br#"/* Parametric OpenSCAD script fixture */
include <lib/standards.scad>
use <lib/fasteners.scad>

$fn = 48;
width = 40;
width = 50;
depth = width / 2 + sin(90);
height = 12;
label = "bracket";
hollow = true;
dims = [width, depth, height];

function hole_radius(d) = d / 2;

module boss(r = 5, h = 10) {
  cylinder(h = h, r = r);
}

difference() {
  translate([5, 0, 0])
    rotate([0, 0, 90])
      cube([width, depth, height], center = false);
  translate([10, 10, 0])
    cylinder(h = height + 2, d = 8, center = true);
}

linear_extrude(height = 6, twist = 15, slices = 10) {
  square([12, 8], center = true);
}

rotate_extrude(angle = 180, $fn = 32) {
  translate([15, 0, 0]) circle(r = 3);
}

hull() {
  sphere(r = 4);
  translate([20, 0, 0]) sphere(r = 4);
}

minkowski() {
  cube([10, 10, 2]);
  cylinder(r = 1, h = 1);
}

projection(cut = true) {
  cube([4, 4, 4], center = true);
}

scale([2, 1, 1]) cube([3, 3, 3]);
mirror([1, 0, 0]) polyhedron(
  points = [[0, 0, 0], [4, 0, 0], [0, 4, 0], [0, 0, 4]],
  triangles = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]]
);

import("external/mesh.stl", convexity = 3);

if (hollow) {
  for (i = [0 : 2 : 6]) {
    translate([i * 10, 0, 0]) boss(r = 2, h = 4);
  }
} else {
  cube(5);
}
"#
    .to_vec()
}

pub(crate) fn scad_malformed_and_degenerate() -> Vec<u8> {
    br"// Malformed script with degenerate polyhedron and syntax errors
$fn = 16
cube([10, 10, 10]);
polyhedron(
  points = [[0, 0, 0], [1, 0, 0], [0, 1, 0]],
  faces = [[0, 1, 99], [0, 1]]
);
/* unterminated block comment
"
    .to_vec()
}
