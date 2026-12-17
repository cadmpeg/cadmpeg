<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Format authoring

Write dense, direct technical prose in ASD-STE100. State each fact once and affirmatively. Do not define by negation.

Specifications record the settled format model as fact—byte semantics and invariants—without corpus, sample, experiment, or provenance qualifiers, research history, project status, implementation bugs, or export behavior.

Put genuine unknowns in `*-open-items.md` using only the fields Question, Known, Need, Conflict, and Note. Finite evidence is not an unknown. When an item is settled, write the answer into the specification and delete the item in the same change. An open-items document may split each item into its own file under a matching directory (for example, [`sldprt-open-items/`](sldprt-open-items/) for `sldprt-open-items/<section>/<ID>.md`) so concurrent additions do not edit the same file. [`scripts/check-doc-anchors.py`](../../scripts/check-doc-anchors.py) and [`scripts/preflight_open_items.py`](../../scripts/preflight_open_items.py) read those files as items of the document.

An open item is self-contained. Describe the stored form in Known: the record or frame, its length, fields and offsets, their values, and relationships between records. Do not send the reader to a file. Describe a form's facts directly without naming, referencing, or paraphrasing a specific file, design, or sample.

Do not locate a fact by an absolute record index, stream offset, entity identity, or feature label that has meaning only in one file. State a relation between records when the specification, layout table, or decoder confirms it. Otherwise give the stored values as an instance of the form without a locator. State what the form stores and the values it takes rather than counting files or records.

Write Need as the save that would settle the question: the model to build, the control to change, and the records to compare.
