// SPDX-License-Identifier: Apache-2.0
//! The `SWEPT_SURF` header sense against the model normal of a face.

use crate::test_support::mesh::profile;
use cadmpeg_ir::topology::Sense;

use super::{example_cube, framed, read_back};
use crate::records::node_type::SWEPT_SURF;
use crate::test_support::derived::{derived_model, linear_sweep};
use crate::xt::encode::write_transmit_stream;
use crate::xt::node_kind::NodeKind;

/// The stream of the cube whose first face lies with `face_sense` on a
/// linear sweep, with the `SWEPT_SURF` header sense byte set to `header`.
fn swept_face_stream(face_sense: Sense, header: u8) -> Vec<u8> {
    let mut ir = derived_model(example_cube(), |ir| linear_sweep(ir, [0.0, 0.6, 0.8]));
    ir.geometry.faces[0].surface = ir.geometry.surfaces.last().expect("the sweep").id.clone();
    ir.geometry.faces[0].sense = face_sense;
    let mut stream = write_transmit_stream(&ir, &profile()).expect("the sweep writes");
    let at = framed(&stream)
        .nodes()
        .find(|node| node.kind() == SWEPT_SURF)
        .and_then(|node| node.field_range("sense"))
        .expect("a SWEPT_SURF sense")
        .start;
    stream[at] = header;
    stream
}

/// The model sense the decoder reads for the first FACE of `stream`.
fn decoded_sense(stream: &[u8]) -> Sense {
    let graph = read_back(stream);
    let fields = graph
        .of_kind(NodeKind::Face)
        .next()
        .and_then(crate::xt::topology::Node::face_fields)
        .expect("FACE fields");
    crate::xt::project::face_sense(&graph, &fields)
}

#[test]
fn a_minus_swept_header_reverses_the_face_against_the_section_then_sweep_normal() {
    for (face_sense, opposite) in [
        (Sense::Forward, Sense::Reversed),
        (Sense::Reversed, Sense::Forward),
    ] {
        assert_eq!(
            decoded_sense(&swept_face_stream(face_sense, b'+')),
            face_sense,
            "a + header keeps the FACE sense"
        );
        assert_eq!(
            decoded_sense(&swept_face_stream(face_sense, b'-')),
            opposite,
            "a - header reverses the FACE sense"
        );
    }
}
