// SPDX-License-Identifier: Apache-2.0
//! The prefix of a construction recipe.

/// The token and the Design references of a persistent name.
pub(crate) type Name<'a> = (&'a str, &'a [i32]);

/// The standard recipe prefix of `operands`, with the closing table `table`.
pub(crate) fn recipe_prefix(operands: &[&[Name<'_>]], table: &[&[Name<'_>]]) -> Vec<u8> {
    let mut out = vec![0; 10];
    push(&mut out, 1);
    push(&mut out, 3);
    push_operands(&mut out, operands, &[0; 4]);
    push_operands(&mut out, table, &[0; 4]);
    out
}

/// The grouped recipe prefix of `operands`, with the closing table `table`.
pub(crate) fn grouped_recipe_prefix(operands: &[&[Name<'_>]], table: &[&[Name<'_>]]) -> Vec<u8> {
    let mut out = vec![0; 10];
    push(&mut out, 1);
    push_operands(&mut out, operands, &[]);
    push_operands(&mut out, table, &[]);
    out
}

/// Push the count of `operands` and their names, each of which ends with
/// `discriminator`.
fn push_operands(out: &mut Vec<u8>, operands: &[&[Name<'_>]], discriminator: &[u8]) {
    push(out, operands.len());
    for names in operands {
        push(out, names.len());
        for (token, references) in *names {
            cadmpeg_test_support::bytes::push_lp(out, token);
            push(out, 0);
            push(out, references.len());
            for reference in *references {
                out.extend_from_slice(&reference.to_le_bytes());
            }
            out.extend_from_slice(discriminator);
        }
    }
}

fn push(out: &mut Vec<u8>, count: usize) {
    out.extend_from_slice(&u32::try_from(count).expect("small count").to_le_bytes());
}
