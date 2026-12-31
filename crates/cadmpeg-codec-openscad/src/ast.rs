// SPDX-License-Identifier: Apache-2.0
//! Abstract syntax tree for `OpenSCAD` `.csg` and `.scad` documents.

use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::OpenScadKind;

/// Source byte span `[start, end)` within the UTF-8 document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// Modifier prefix characters on a module or primitive invocation (`*`, `!`, `#`, `%`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct CallModifiers(u8);

impl CallModifiers {
    const DISABLE: u8 = 1 << 0;
    const SHOW_ONLY: u8 = 1 << 1;
    const HIGHLIGHT: u8 = 1 << 2;
    const BACKGROUND: u8 = 1 << 3;

    pub(crate) const fn set_disable(&mut self) {
        self.0 |= Self::DISABLE;
    }

    pub(crate) const fn set_show_only(&mut self) {
        self.0 |= Self::SHOW_ONLY;
    }

    pub(crate) const fn set_highlight(&mut self) {
        self.0 |= Self::HIGHLIGHT;
    }

    pub(crate) const fn set_background(&mut self) {
        self.0 |= Self::BACKGROUND;
    }

    pub(crate) const fn is_disabled(self) -> bool {
        (self.0 & Self::DISABLE) != 0
    }

    pub(crate) const fn any(self) -> bool {
        self.0 != 0
    }

    pub(crate) fn as_tags(self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if (self.0 & Self::DISABLE) != 0 {
            out.push("disable");
        }
        if (self.0 & Self::SHOW_ONLY) != 0 {
            out.push("show_only");
        }
        if (self.0 & Self::HIGHLIGHT) != 0 {
            out.push("highlight");
        }
        if (self.0 & Self::BACKGROUND) != 0 {
            out.push("background");
        }
        out
    }
}

/// Formal parameter in a `module` or `function` declaration.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FormalParam {
    pub(crate) name: String,
    pub(crate) default: Option<Expr>,
}

/// Positional or named argument in a call or control header.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CallArg {
    pub(crate) name: Option<String>,
    pub(crate) value: Expr,
}

/// Control-flow statement kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControlKind {
    If,
    For,
    IntersectionFor,
    Let,
    AssignLegacy,
}

impl ControlKind {
    pub(crate) const fn keyword(self) -> &'static str {
        match self {
            Self::If => "if",
            Self::For => "for",
            Self::IntersectionFor => "intersection_for",
            Self::Let => "let",
            Self::AssignLegacy => "assign",
        }
    }
}

/// One `OpenSCAD` module or primitive call statement.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CallStmt {
    pub(crate) modifiers: CallModifiers,
    pub(crate) name: String,
    pub(crate) args: Vec<CallArg>,
    pub(crate) children: Vec<Stmt>,
    pub(crate) span: Span,
}

/// Top-level or nested `OpenSCAD` statement.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Stmt {
    Include {
        path: String,
        span: Span,
    },
    Use {
        path: String,
        span: Span,
    },
    Assign {
        name: String,
        value: Expr,
        raw_expr: String,
        span: Span,
    },
    ModuleDecl {
        name: String,
        params: Vec<FormalParam>,
        body: Vec<Stmt>,
        span: Span,
    },
    FunctionDecl {
        name: String,
        params: Vec<FormalParam>,
        body: Expr,
        raw_body: String,
        span: Span,
    },
    Call(CallStmt),
    Control {
        kind: ControlKind,
        header_args: Vec<CallArg>,
        body: Vec<Stmt>,
        else_body: Option<Vec<Stmt>>,
        span: Span,
    },
    Block {
        statements: Vec<Stmt>,
        span: Span,
    },
}

/// Unary operator in an `OpenSCAD` expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnaryOp {
    Plus,
    Neg,
    Not,
}

/// Binary operator in an `OpenSCAD` expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

/// Element inside an `OpenSCAD` list comprehension `[ ... ]`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ListCompElem {
    Value(Expr),
    Each(Expr),
    For {
        bindings: Vec<CallArg>,
        body: Box<Self>,
    },
    Let {
        bindings: Vec<CallArg>,
        body: Box<Self>,
    },
    If {
        cond: Expr,
        then_elem: Box<Self>,
        else_elem: Option<Box<Self>>,
    },
}

/// `OpenSCAD` expression node.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Expr {
    Number(f64),
    Bool(bool),
    String(String),
    Undef,
    Ident(String),
    Vector(Vec<Self>),
    ListComp(Vec<ListCompElem>),
    Range {
        start: Box<Self>,
        step: Option<Box<Self>>,
        end: Box<Self>,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Self>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Self>,
        right: Box<Self>,
    },
    Ternary {
        cond: Box<Self>,
        then_expr: Box<Self>,
        else_expr: Box<Self>,
    },
    Call {
        name: String,
        args: Vec<CallArg>,
    },
    CallValue {
        callee: Box<Self>,
        args: Vec<CallArg>,
    },
    FunctionLiteral {
        params: Vec<FormalParam>,
        body: Box<Self>,
    },
    Index {
        target: Box<Self>,
        index: Box<Self>,
    },
    Member {
        target: Box<Self>,
        field: String,
    },
    Let {
        bindings: Vec<CallArg>,
        body: Box<Self>,
    },
    Unsupported(String),
}

/// Structural inventory counters collected during parsing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ParseStats {
    pub(crate) token_count: usize,
    pub(crate) statement_count: usize,
    pub(crate) expr_node_count: usize,
    pub(crate) include_count: usize,
    pub(crate) use_count: usize,
    pub(crate) assign_count: usize,
    pub(crate) special_assign_count: usize,
    pub(crate) module_decl_count: usize,
    pub(crate) function_decl_count: usize,
    pub(crate) call_count: usize,
    pub(crate) control_count: usize,
    pub(crate) noncanonical_count: usize,
    pub(crate) capped: bool,
}

/// Fully parsed `OpenSCAD` document.
#[derive(Debug, Clone)]
pub(crate) struct ParsedDocument {
    pub(crate) kind: OpenScadKind,
    pub(crate) statements: Vec<Stmt>,
    pub(crate) stats: ParseStats,
    pub(crate) losses: Vec<LossNote>,
}

/// Built-in CSG node classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuiltinKind {
    // 3D primitives
    Cube,
    Sphere,
    Cylinder,
    Polyhedron,
    // 2D primitives
    Square,
    Circle,
    Polygon,
    Text,
    Surface,
    // Transforms / grouping / display
    Multmatrix,
    Translate,
    Rotate,
    Scale,
    Mirror,
    Resize,
    Color,
    Offset,
    Render,
    Group,
    // Booleans & constructive operators
    Union,
    Difference,
    Intersection,
    Hull,
    Minkowski,
    LinearExtrude,
    RotateExtrude,
    Projection,
    // External geometry import
    Import,
    // Diagnostic / utility modules
    Echo,
    Assert,
    Children,
}

impl BuiltinKind {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "cube" => Self::Cube,
            "sphere" => Self::Sphere,
            "cylinder" => Self::Cylinder,
            "polyhedron" => Self::Polyhedron,
            "square" => Self::Square,
            "circle" => Self::Circle,
            "polygon" => Self::Polygon,
            "text" => Self::Text,
            "surface" => Self::Surface,
            "multmatrix" => Self::Multmatrix,
            "translate" => Self::Translate,
            "rotate" => Self::Rotate,
            "scale" => Self::Scale,
            "mirror" => Self::Mirror,
            "resize" => Self::Resize,
            "color" => Self::Color,
            "offset" => Self::Offset,
            "render" => Self::Render,
            "group" => Self::Group,
            "union" => Self::Union,
            "difference" => Self::Difference,
            "intersection" => Self::Intersection,
            "hull" => Self::Hull,
            "minkowski" => Self::Minkowski,
            "linear_extrude" => Self::LinearExtrude,
            "rotate_extrude" => Self::RotateExtrude,
            "projection" => Self::Projection,
            "import" => Self::Import,
            "echo" => Self::Echo,
            "assert" => Self::Assert,
            "children" => Self::Children,
            _ => return None,
        })
    }

    /// Whether this built-in appears in evaluated `.csg` output (as opposed to
    /// script-level transforms that `OpenSCAD` flattens into `multmatrix`).
    pub(crate) const fn is_csg_evaluated(self) -> bool {
        !matches!(
            self,
            Self::Translate
                | Self::Rotate
                | Self::Scale
                | Self::Mirror
                | Self::Echo
                | Self::Assert
                | Self::Children
        )
    }

    /// Whether this built-in is a geometry-producing or CSG-combining node
    /// strong enough to serve as a format-detection marker.
    pub(crate) const fn is_csg_marker(self) -> bool {
        !matches!(self, Self::Echo | Self::Assert | Self::Children)
    }
}
