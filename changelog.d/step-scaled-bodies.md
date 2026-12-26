### Highlights

- STEP output states a scaled or mirrored body by its placed geometry, in every
  schema. FreeCAD and other Open CASCADE readers used to read such a body, for
  example one from an ACIS file with a scale in its transform, at a wrong size
  or position. A part that an assembly scales or mirrors still uses a
  transformation operator, and the export reports it as
  `placement.transformation-operator`.
