# Autodesk Fusion 360 `.f3d`: Open Items

This document lists the parts of the F3D format that we do not know. The specification `f3d.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

Each item has an identifier. Use the identifier in commit messages and in code comments.

A reference to the specification gives the section number and the start of the paragraph. An example is `f3d.md` §3.1 "**The ACT segment.**". Do not use line numbers. Line numbers become incorrect when the specification changes. The `scripts/check-doc-anchors.py` command makes sure that each reference finds exactly one paragraph.

Each item is in its own file, `f3d-open-items/<section>/<ID>.md`, in the folder of its section below. The file name is the identifier of the item, and the file holds only that item. To add an item, add a new file. To resolve an item, delete its file. Two changes that add or edit different items then change different files.

This document uses ASD-STE100 Simplified Technical English. Record names, field names, and token values are technical names. They keep their source spelling.

## 1. Container, header, and design records

Items: [`f3d-open-items/1-container-header-and-design-records/`](f3d-open-items/1-container-header-and-design-records/)

## 2. External references

Items: [`f3d-open-items/2-external-references/`](f3d-open-items/2-external-references/)

## 3. Material assets

Items: [`f3d-open-items/3-material-assets/`](f3d-open-items/3-material-assets/)

## 4. T-splines

Items: [`f3d-open-items/4-t-splines/`](f3d-open-items/4-t-splines/)
