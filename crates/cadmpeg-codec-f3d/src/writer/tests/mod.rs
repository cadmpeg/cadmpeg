// SPDX-License-Identifier: Apache-2.0
//! Writer unit tests and source-less encode suites.

mod act;
mod appearances;
mod design_edits;
mod reductions;
mod sketch_edits;
mod source_less_analytic;
mod source_less_bodies;
mod source_less_design;
mod source_less_nurbs;
mod targets;
mod topology_edits;

mod user_knots;

/// Decode the generated document with its protein assets, apply `edit` to its
/// native arenas, and assert that the patch writer declines the result with
/// `message`.
#[track_caller]
fn assert_protein_native_edit_declined(
    message: &str,
    edit: impl FnOnce(&mut crate::native::F3dNative),
) {
    let source = crate::test_support::zip_fixture::f3d_with_smbh_and_protein(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh(),
    );
    let decoded = crate::test_support::native_fixture::decode_full(&source);
    let (mut edited, _, fidelity) = decoded.into_parts();
    crate::test_support::native_fixture::update_f3d_native(&mut edited, edit);
    crate::test_support::assert_patch_declined(&edited, Some(&fidelity), message);
}
