A FreeCAD document whose `Document.xml` references a `.brp` shape file that is not in the ZIP is refused as a whole. The shapes that are in the ZIP don't decode either. This happens at both the design and the geometry depth.

A valid shape shouldn't be refused because a sibling is missing. Expected: decode the shapes that are present, and record one loss that names the missing member.

**Synthetic repro.** A ZIP with this `Document.xml` and one member, `Present.brp`, holding any box `.brp` from cadmpeg's own FreeCAD test files. `Missing.brp` is not in the ZIP.

```xml
<?xml version="1.0"?>
<Document SchemaVersion="4" ProgramVersion="1.1" FileVersion="1">
<Objects Count="2">
<Object type="Part::Feature" name="Present"/>
<Object type="Part::Feature" name="Missing"/>
</Objects>
<ObjectData Count="2">
<Object name="Present"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Present.brp"/></Property>
</Properties></Object>
<Object name="Missing"><Properties Count="1">
<Property name="Shape" type="Part::PropertyPartShape"><Part file="Missing.brp"/></Property>
</Properties></Object>
</ObjectData></Document>
```

Today: the decode fails. Expected: one body with the box's six faces, and a loss that names `Missing.brp` as missing.

