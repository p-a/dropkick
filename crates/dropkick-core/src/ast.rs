use std::rc::Rc;

use crate::cpu::ForceMode;
use crate::name::Name;
use crate::span::SourceSpan;
use crate::value::StructLayout;

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: SourceSpan,
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    /// Label definition `name:` or `@name:`
    Label {
        name: Name,
        root: bool,
    },
    /// Multi-label definition `!name:` or `!:`
    MultiLabel {
        name: String,
    },
    /// Scope block `{ ... }` (optionally attached to a preceding label)
    ScopeBlock {
        label: Option<(Name, bool)>,
        body: Vec<Stmt>,
    },
    /// File boundary from preprocessor `#import`
    FileBlock {
        file: String,
        body: Vec<Stmt>,
    },
    /// `* = expr ["name"] [virtual]` or `.pc = expr ["name"] [virtual]`
    SetPc {
        addr: Expr,
        name: Option<Expr>,
        is_virtual: bool,
    },
    /// `.pseudopc expr { ... }`
    PseudoPc {
        addr: Expr,
        body: Vec<Stmt>,
    },
    /// 6502 instruction or pseudocommand call (with optional attached label and inline operand label)
    Instruction {
        label: Option<(Name, bool)>,
        arg_label: Option<(Name, bool)>,
        mnemonic: Name,
        force: Option<ForceMode>,
        force_pseudo: bool,
        args: Vec<CmdArgAst>,
    },
    /// Macro invocation `[label:] [:] Name(args...)`
    MacroCall {
        label: Option<(Name, bool)>,
        name: Expr,
        args: Vec<Expr>,
    },
    /// `.byte`, `.word`, `.dword`, `.text`
    Data {
        kind: DataKind,
        values: Vec<Expr>,
    },
    /// `.fill count, expr` or `.fillword count, expr` or `.lohifill count, expr`
    Fill {
        kind: FillKind,
        count: Expr,
        expr: Vec<Expr>,
    },
    /// `.align expr`
    Align {
        boundary: Expr,
        trail: Option<Expr>,
    },
    /// `.label [@]name = expr [{ body }]`
    LabelAssign {
        name: Name,
        root: bool,
        value: Expr,
        body: Option<Vec<Stmt>>,
    },
    /// `.const [@]name = expr`
    ConstDecl {
        name: Name,
        root: bool,
        value: Expr,
    },
    /// `.var [@]name [= expr]`
    VarDecl {
        name: Name,
        root: bool,
        value: Option<Expr>,
    },
    /// `.eval expr`
    Eval {
        expr: Expr,
    },
    /// `.if (cond) then_stmt [.else else_stmt]`
    If {
        cond: Expr,
        then_body: Vec<Stmt>,
        else_body: Option<Vec<Stmt>>,
    },
    /// `.for (init; cond; step) body`
    For {
        inits: Vec<ForInit>,
        cond: Option<Expr>,
        steps: Vec<Expr>,
        body: Vec<Stmt>,
    },
    /// `.while (cond) body`
    While {
        cond: Expr,
        body: Vec<Stmt>,
    },
    /// `.function [@]name(params...) { body }`
    FunctionDef {
        name: Name,
        root: bool,
        params: Rc<Vec<Name>>,
        body: Rc<Vec<Stmt>>,
    },
    /// `.return [expr]`
    Return {
        value: Option<Expr>,
    },
    /// `.macro [@]name(params...) { body }`
    MacroDef {
        name: Name,
        root: bool,
        params: Rc<Vec<Name>>,
        body: Rc<Vec<Stmt>>,
    },
    /// `.pseudocommand [@]name [p1 [: p2 ...]] { body }`
    PseudoCmdDef {
        name: Name,
        root: bool,
        params: Rc<Vec<Name>>,
        body: Rc<Vec<Stmt>>,
    },
    /// `.namespace name { body }`
    Namespace {
        name: Name,
        body: Vec<Stmt>,
    },
    /// `.filenamespace name`
    FileNamespace {
        name: Name,
    },
    /// `.import binary|c64|text "file" [, start [, length]]`
    ImportData {
        kind: ImportDataKind,
        path: Expr,
        start: Option<Expr>,
        length: Option<Expr>,
    },
    /// `.encoding "name"`
    Encoding {
        name: Expr,
    },
    /// `.segment Name [args]`
    Segment {
        name: String,
        /// `Some` for an inline definition: `.segment Name [start=$1000]`
        params: Option<Vec<(String, Expr)>>,
        /// `.segment Name "Block name"` starts a new named block
        block_name: Option<Expr>,
    },
    /// `.segmentdef Name [...]`
    SegmentDef {
        name: String,
        params: Vec<(String, Expr)>,
    },
    /// Emit the raw bytes of other segments at the current PC.
    SegmentOut {
        params: Vec<(String, Expr)>,
    },
    /// `.file [name="...", segments="...", type="prg"|"bin", ...]`
    FileOut {
        params: Vec<(String, Expr)>,
    },
    /// `.struct Name { field1, field2, ... }`
    StructDef {
        name: Name,
        layout: Rc<StructLayout>,
    },
    /// `.enum { A=0, B, ... }`
    EnumDef {
        entries: Vec<(Name, Option<Expr>)>,
    },
    /// `.print expr` / `.printnow expr`
    Print {
        expr: Expr,
        now: bool,
    },
    /// `.error expr`
    Error {
        expr: Expr,
    },
    /// `.errorif cond, expr`
    ErrorIf {
        cond: Expr,
        msg: Expr,
    },
    /// `.assert "msg", actual, expected` (expression or `{ code }` blocks)
    Assert {
        msg: Expr,
        actual: AssertTarget,
        expected: AssertTarget,
    },
    /// `.asserterror "msg", target` (expression or `{ code }` block)
    AssertError {
        msg: Expr,
        target: AssertTarget,
    },
    /// `.modify Name[(args...)] { body }`
    Modify {
        name: String,
        args: Vec<Expr>,
        body: Vec<Stmt>,
    },
    /// `.plugin [wasm|exec] [Name] "spec"`
    Plugin {
        kind: PluginDeclKind,
        name: Option<String>,
        spec: Expr,
    },
    /// Mark forward references to labels in this block as zero-page operands.
    ZeroPage(Vec<Stmt>),
    Disk {
        params: Vec<(String, Expr)>,
        rows: Vec<Vec<(String, Expr)>>,
    },
    Define {
        names: Vec<Name>,
        body: Vec<Stmt>,
    },
    MemBlock(Expr),
    Cpu {
        selection: Expr,
    },
    /// `.break [cond]` (VICE breakpoint marker)
    Break {
        cond: Option<Expr>,
    },
    /// `.watch addr [, end [, mode]]` (VICE watchpoint marker)
    Watch {
        args: Vec<Option<Expr>>,
    },
}

#[derive(Debug, Clone)]
pub enum AssertTarget {
    Expr(Expr),
    Block(Vec<Stmt>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginDeclKind {
    Auto,
    Wasm,
    Exec,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataKind {
    Byte,
    Word,
    Dword,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FillKind {
    Byte,
    Word,
    LoHi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportDataKind {
    Binary,
    C64,
    Text,
}

#[derive(Debug, Clone)]
pub enum ForInit {
    VarDecl(Name, Expr),
    Expr(Expr),
}

/// Addressing mode syntax for a 6502 instruction or pseudocommand argument.
#[derive(Debug, Clone)]
pub enum CmdArgAst {
    Immediate(Expr),
    Absolute(Expr),
    AbsoluteX(Expr),
    AbsoluteY(Expr),
    Indirect(Expr),
    IndirectX(Expr), // (expr,x)
    IndirectY(Expr), // (expr),y
    /// An expression that evaluates to a `CmdArgument` value (inside pseudocommands)
    Dynamic(Expr),
    Extended(crate::cpu::AddrMode, Expr),
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: SourceSpan,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    Int(i64),
    Float(f64),
    StringLit(String),
    CharLit(char),
    Bool(bool),
    /// Current program counter `*`
    Pc,
    /// Identifier (possibly rooted with `@`)
    Ident {
        name: Name,
        root: bool,
    },
    /// Multi-label reference `!name+`, `!name-`, `!++`, `!--`
    MultiLabelRef {
        name: String,
        /// positive = forward (+1, +2...), negative = backward (-1, -2...)
        offset: i32,
    },
    Unary {
        op: UnaryOp,
        expr: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Ternary {
        cond: Box<Expr>,
        then_expr: Box<Expr>,
        else_expr: Box<Expr>,
    },
    Assign {
        op: AssignOp,
        target: Box<Expr>,
        value: Box<Expr>,
    },
    /// Postfix `x++` / `x--` or prefix `++x` / `--x`
    IncDec {
        target: Box<Expr>,
        inc: bool,
        prefix: bool,
    },
    Call {
        callee: Box<Expr>,
        args: Vec<Expr>,
    },
    Member {
        object: Box<Expr>,
        field: Name,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Pos,
    BitNot,
    LogNot,
    LowByte,  // <
    HighByte, // >
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Shl,
    Shr,
    BitAnd,
    BitOr,
    BitXor,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    LogAnd,
    LogOr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Set,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

impl BinaryOp {
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Mod => "%",
            Self::Shl => "<<",
            Self::Shr => ">>",
            Self::BitAnd => "&",
            Self::BitOr => "|",
            Self::BitXor => "^",
            Self::Eq => "==",
            Self::Ne => "!=",
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::LogAnd => "&&",
            Self::LogOr => "||",
        }
    }
}

impl AssignOp {
    /// The operator applied by a compound assignment such as `+=`; `None` for plain `=`.
    pub fn binary_op(self) -> Option<BinaryOp> {
        Some(match self {
            Self::Set => return None,
            Self::Add => BinaryOp::Add,
            Self::Sub => BinaryOp::Sub,
            Self::Mul => BinaryOp::Mul,
            Self::Div => BinaryOp::Div,
            Self::Mod => BinaryOp::Mod,
            Self::BitAnd => BinaryOp::BitAnd,
            Self::BitOr => BinaryOp::BitOr,
            Self::BitXor => BinaryOp::BitXor,
            Self::Shl => BinaryOp::Shl,
            Self::Shr => BinaryOp::Shr,
        })
    }
}
