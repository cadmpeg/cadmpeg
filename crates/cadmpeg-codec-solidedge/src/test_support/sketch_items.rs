// SPDX-License-Identifier: Apache-2.0

pub(crate) fn sketch_formula(output: u32, inputs: &[u32], text: &str) -> Vec<u8> {
    let mut body = vec![0; 70 - 8];
    let signature = format!("%>i{}\0", "%<i".repeat(inputs.len()));
    body.extend(u32::try_from(signature.len()).unwrap().to_le_bytes());
    body.extend(signature.bytes());
    body.extend([0; 6]);
    body.extend(u32::try_from(inputs.len() + 1).unwrap().to_le_bytes());
    for (index, member) in std::iter::once(&output).chain(inputs).enumerate() {
        let mut operand = vec![0; 28];
        operand[6..8]
            .copy_from_slice(&(if index == 0 { 0x4000_u16 } else { 0x8000_u16 }).to_le_bytes());
        operand[8..12].copy_from_slice(&member.to_le_bytes());
        body.extend(operand);
    }
    body.extend(
        u32::try_from(text.encode_utf16().count() + 1)
            .unwrap()
            .to_le_bytes(),
    );
    for unit in text.encode_utf16().chain(std::iter::once(0)) {
        body.extend(unit.to_le_bytes());
    }
    body
}

pub(crate) fn sketch_names(names: &[(u32, &str)]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(u32::try_from(names.len()).unwrap().to_le_bytes());
    for (member, name) in names {
        body.extend(member.to_le_bytes());
        body.extend(
            u32::try_from(name.encode_utf16().count())
                .unwrap()
                .to_le_bytes(),
        );
        for unit in name.encode_utf16() {
            body.extend(unit.to_le_bytes());
        }
        body.extend(0_u32.to_le_bytes());
        body.push(0);
    }
    body
}
