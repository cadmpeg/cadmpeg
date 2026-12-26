# Split into two pull requests

The change is about 1,800 lines, of which about 700 are tests.

1. **`step: read the saved 3D views of a model`**
   - `reader/drawing.rs`, `reader/drawing/saved.rs`, `reader/mod.rs`, `reader/pmi.rs`, `reader/presentation.rs`, `reader/product.rs`, `loss.rs`
   - Tests: `reader/drawing/tests.rs`, `reader/drawing/tests/saved.rs`, `integration_tests.rs`, `integration_tests/saved_views.rs` without `the_views_of_a_specimen_read_back`
   - Docs: the section "Saved views" of `docs/formats/step.md`, and the first paragraph of "Saved views" in the codec README
2. **`step: write the saved 3D views of a model`** (after 1, because its tests read back what they write)
   - `export/drawing.rs`, `export/drawing/camera.rs`, `export/drawing/saved.rs`
   - Tests: `writer/tests/drawings.rs`, `writer/tests/drawings/saved.rs`, and `the_views_of_a_specimen_read_back`
   - Docs: the export bullet "Saved views" of `docs/formats/step.md`, and the second paragraph in the codec README

Paths without a folder are under `crates/cadmpeg-codec-step/src/`.
