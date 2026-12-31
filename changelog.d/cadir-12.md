### Breaking

- The CADIR version is 12. cadmpeg refuses `.cadir.json` documents and command reports that an earlier release saved, also CADIR 11 documents that the previous release reads. Decode the source CAD file again, and keep the source files: no tool converts a CADIR 11 document to CADIR 12.
- Earlier releases cannot read CADIR 12. Use the same release to write and to read a document.
- CADIR 12 adds the lists `design.welds`, `design.cable_routes`, `design.motion_studies`, `design.motion_traces`, `design.contact_sets`, `design.configuration_rules`, and `model.saved_views`. A document always holds each one, also when it is empty.
