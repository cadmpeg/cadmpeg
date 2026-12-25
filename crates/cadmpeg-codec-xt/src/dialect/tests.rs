// SPDX-License-Identifier: Apache-2.0
//! Unit tests for transmit-file dialect classification.

use cadmpeg_core::dialect::Admission;
use cadmpeg_parasolid::test_support::transmit::transmit_file_preamble;
use cadmpeg_parasolid::xt::file::read;

use super::{classify, stream_form, StreamForm};
use crate::dialect::registry_ids::XT_UNKNOWN;

fn form_of(format: &str, stream: &[u8]) -> StreamForm {
    let mut bytes = transmit_file_preamble(format, "\n");
    bytes.extend_from_slice(stream);
    let preamble = read(&bytes).expect("the preamble frames");
    stream_form(&preamble, &bytes[preamble.stream_start..])
}

#[test]
fn an_undeclared_form_without_a_transmit_header_is_unknown() {
    let matched = classify(form_of("other", b"T51 : TRANSMIT FILE"));
    assert_eq!(matched.dialect(), &XT_UNKNOWN);
    assert_eq!(matched.admission(), &Admission::Refused);
}
