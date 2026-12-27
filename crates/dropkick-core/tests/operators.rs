//! Each operator has a precedence example executed by compat.rs. An exhaustive
//! match makes a new variant without a corresponding fixture a compile error.
use dropkick_core::ast::{AssignOp, BinaryOp, UnaryOp};

macro_rules! require_cases {
    ($kind:ident { $($op:ident),+ $(,)? }) => {
        for op in [$($kind::$op),+] {
            let name = match op {
                $($kind::$op => concat!("operator ", stringify!($kind), " ", stringify!($op)),)+
            };
            let header = format!("=== {name}\n");
            let (_,rest)=include_str!("compat_cases.txt").split_once(&header)
                .unwrap_or_else(|| panic!("Missing precedence case for {name}"));
            assert!(rest.split("\n=== ").next().unwrap().contains("--> prg: "),"{name}");
        }
    };
}

#[test]
fn operator_precedence_coverage() {
    require_cases!(UnaryOp {
        Neg,
        Pos,
        BitNot,
        LogNot,
        LowByte,
        HighByte
    });
    require_cases!(BinaryOp {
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
    });
    require_cases!(AssignOp {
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
        Shr
    });
}
