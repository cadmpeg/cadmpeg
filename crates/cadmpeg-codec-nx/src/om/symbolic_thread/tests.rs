// SPDX-License-Identifier: Apache-2.0
use super::SymbolicThreadWitness;
use crate::om::operation_record::OperationPayload;

fn payload(sentinel: bool) -> (Vec<u8>, usize) {
    let mut bytes = vec![3, 1, 2];
    // Two zeros and shifted binary64 0.1, copied exactly; point=(0,0,25)mm.
    let tuple = [0, 0, 0x2f, 0xb9, 0x99, 0x99, 0x99, 0x99, 0x99, 0x9a];
    bytes.extend(tuple);
    bytes.extend(tuple);
    bytes.extend([1, 3, 0xf0, 0, 0xf0, 255, 0xf1, 1, 0]);
    if sentinel {
        bytes.push(255);
    }
    let cut = bytes.len();
    bytes.extend(b"\x03\x05Cut\0");
    (bytes, cut)
}

#[test]
fn symbolic_thread_witness_abstains_when_zero_atoms_also_parse_inside_a_scalar() {
    let (mut bytes, cut) = payload(false);
    for start in [5, 15] {
        bytes[start..start + 8].copy_from_slice(&[0x2f, 0xf0, 0, 0, 0, 0, 0, 0]);
    }
    crate::test_support::with_decode_context(|_ctx| {
        // The six terminal zero bytes also spell two zero triples. Neither
        // candidate has a demonstrated tuple-start boundary, so both abstain.
        assert!(SymbolicThreadWitness::read(
            OperationPayload::new(&bytes, 0, "SYMBOLIC_THREAD").unwrap(),
            cut
        )
        .unwrap()
        .is_none());
    });
}
