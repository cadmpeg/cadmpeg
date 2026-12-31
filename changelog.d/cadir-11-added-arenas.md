### Highlights

#### New lists in CADIR 11

CADIR JSON can hold welds, cable routes, motion studies, motion traces, contact sets, configuration rules, and saved views. The version stays 11, and `.cadir.json` files and decode sidecars of 0.7 releases stay valid. A document has one of these lists only when the list holds a record.

An earlier release that reads a document with such a list ignores the list and reports `read/member.ignored`. Read the document with this release to keep those records.
