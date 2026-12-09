# SolidWorks `.sldprt`: Open Items

This document lists the parts of the SolidWorks `.sldprt` format that we do not know. The specification `sldprt.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

Each item has an identifier. Use the identifier in commit messages and in code comments.

Each item is in its own file, `sldprt-open-items/<section>/<ID>.md`, in the folder of its section below. The file name is the identifier of the item, and the file holds only that item. To add an item, add a new file. To resolve an item, delete its file. Two changes that add or edit different items then change different files.

This document uses ASD-STE100 Simplified Technical English. Record names, field names, and token values are technical names. They keep their source spelling.

## 1. Body classification

Items: [`sldprt-open-items/1-body-classification/`](sldprt-open-items/1-body-classification/)

## 2. Geometry carriers

Items: [`sldprt-open-items/2-geometry-carriers/`](sldprt-open-items/2-geometry-carriers/)

## 3. Container metadata

Items: [`sldprt-open-items/3-container-metadata/`](sldprt-open-items/3-container-metadata/)

## 4. Auxiliary lanes

Items: [`sldprt-open-items/4-auxiliary-lanes/`](sldprt-open-items/4-auxiliary-lanes/)

## 5. Design intent

Items: [`sldprt-open-items/5-design-intent/`](sldprt-open-items/5-design-intent/)

## 6. Container record semantics

Items: [`sldprt-open-items/6-container-record-semantics/`](sldprt-open-items/6-container-record-semantics/)

## 7. Assembly documents

Items: [`sldprt-open-items/7-assembly-documents/`](sldprt-open-items/7-assembly-documents/)

## 8. Edited parts

Items: [`sldprt-open-items/8-edited-parts/`](sldprt-open-items/8-edited-parts/)
