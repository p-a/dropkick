//! Script equality and bounded, cycle-aware comparisons between passes.
use super::Value;
use std::rc::Rc;

const MAX_COMPARE_NODES: usize = 20_000_000;
const MAX_PASS_COMPARE_DEPTH: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Unchanged,
    Changed,
    LimitExceeded,
}

struct Comparison {
    across_passes: bool,
    nodes_left: usize,
    limit_exceeded: bool,
    // Only keep the current path. A repeated pair closes a cycle, but
    // siblings of that pair still need to be compared.
    active: Vec<(*const (), *const ())>,
}

impl Comparison {
    fn new(across_passes: bool) -> Self {
        Self {
            across_passes,
            nodes_left: MAX_COMPARE_NODES,
            limit_exceeded: false,
            active: Vec::new(),
        }
    }

    fn result(mut self, a: &Value, b: &Value) -> Change {
        if a.compare(b, 0, &mut self) {
            Change::Unchanged
        } else if self.limit_exceeded {
            Change::LimitExceeded
        } else {
            Change::Changed
        }
    }
}

impl Value {
    /// Script equality (`==`).
    pub fn eq_val(&self, other: &Value) -> bool {
        self.script_compare(other) == Change::Unchanged
    }
    pub(crate) fn script_compare(&self, other: &Value) -> Change {
        Comparison::new(false).result(self, other)
    }

    /// Only a completed comparison can establish that a symbol is unchanged.
    pub fn is_unchanged(&self, other: &Value) -> bool {
        self.change_from(other) == Change::Unchanged
    }

    /// Whether no script can tell this value from another one that `change_from` calls
    /// unchanged. Containers can be modified, and differ in key order or locking. Zero and
    /// NaN have a sign.
    pub(crate) fn equal_is_same(&self) -> bool {
        match self {
            Self::Number(n) => *n != 0.0 && !n.is_nan(),
            Self::Character { .. } | Self::Bool(_) | Self::String(_) | Self::Null => true,
            _ => false,
        }
    }

    /// Whether the value can differ from one that `change_from` calls unchanged, in a way that
    /// `sign_differs` does not find either.
    pub(crate) fn equal_may_hide_change(&self) -> bool {
        match self {
            Self::Number(n) => n.is_nan(),
            Self::Vector(_) => false,
            _ => !self.equal_is_same(),
        }
    }

    pub(crate) fn change_from(&self, other: &Value) -> Change {
        Comparison::new(true).result(self, other)
    }

    /// Whether both are matrices that a script cannot tell apart.
    pub(crate) fn is_same_matrix(&self, other: &Value) -> bool {
        let (Self::Matrix(a), Self::Matrix(b)) = (self, other) else {
            return false;
        };
        let (a, b) = (a.get(), b.get());
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(a, b)| a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan()))
    }

    /// Whether one holds 0 where the other holds -0, which compare as equal.
    pub(crate) fn sign_differs(&self, other: &Value) -> bool {
        let differ = |a: &f64, b: &f64| {
            *a == 0.0 && *b == 0.0 && a.is_sign_negative() != b.is_sign_negative()
        };
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => differ(a, b),
            (Self::Vector(a), Self::Vector(b)) => a.iter().zip(b.iter()).any(|(a, b)| differ(a, b)),
            _ => false,
        }
    }

    fn container_identity(&self) -> Option<*const ()> {
        match self {
            Self::List(list) => Some(Rc::as_ptr(list).cast()),
            Self::Hashtable(map) => Some(Rc::as_ptr(map).cast()),
            Self::StructInstance(fields) => Some(Rc::as_ptr(fields).cast()),
            _ => None,
        }
    }

    fn compare(&self, other: &Value, depth: usize, cmp: &mut Comparison) -> bool {
        let max_depth = MAX_PASS_COMPARE_DEPTH;
        if depth > max_depth || cmp.nodes_left == 0 {
            cmp.limit_exceeded = true;
            return false;
        }
        cmp.nodes_left -= 1;
        {
            if let Some(pair) = self.container_identity().zip(other.container_identity()) {
                if cmp.active.contains(&pair) {
                    return true;
                }
                cmp.active.push(pair);
                let equal = self.compare_contents(other, depth, cmp);
                cmp.active.pop();
                return equal;
            }
        }
        self.compare_contents(other, depth, cmp)
    }

    fn compare_contents(&self, other: &Value, depth: usize, cmp: &mut Comparison) -> bool {
        match (self, other) {
            (Self::Forward(a), b) => a.compare(b, depth, cmp),
            (a, Self::Forward(b)) => a.compare(b, depth, cmp),
            (Self::Character { unit: a, code: x }, Self::Character { unit: b, code: y }) => {
                x == y && (!cmp.across_passes || a == b)
            }
            (Self::Character { code, .. }, Self::Number(n))
            | (Self::Number(n), Self::Character { code, .. }) => {
                !cmp.across_passes && f64::from(*code) == *n
            }
            (Self::Character { unit, .. }, Self::String(s))
            | (Self::String(s), Self::Character { unit, .. }) => {
                !cmp.across_passes && s.units().eq([*unit])
            }
            (v @ (Self::Number(_) | Self::Null), Self::String(s))
            | (Self::String(s), v @ (Self::Number(_) | Self::Null)) => {
                !cmp.across_passes && v.to_script_string() == **s
            }
            (Self::Vector(a), Self::Vector(b)) => a == b,
            (Self::Matrix(a), Self::Matrix(b)) => a.get() == b.get(),
            (Self::Number(a), Self::Number(b)) => {
                a == b || (cmp.across_passes && a.is_nan() && b.is_nan())
            }
            (Self::Bool(a), Self::Bool(b)) => a == b,
            (Self::OutputFile(a), Self::OutputFile(b)) | (Self::String(a), Self::String(b)) => {
                a == b
            }
            (Self::Null, Self::Null) => true,
            (Self::ScopeRef(a, serial_a), Self::ScopeRef(b, serial_b)) => {
                a == b && (cmp.across_passes || serial_a == serial_b)
            }
            (Self::Sid(a), Self::Sid(b)) => Rc::ptr_eq(a, b),
            (Self::Binary(a), Self::Binary(b)) => Rc::ptr_eq(a, b),
            (Self::Picture(a), Self::Picture(b)) => Rc::ptr_eq(a, b),
            (
                Self::CmdArg {
                    arg_type: t1,
                    value: v1,
                },
                Self::CmdArg {
                    arg_type: t2,
                    value: v2,
                },
            ) => t1 == t2 && v1.compare(v2, depth + 1, cmp),
            (Self::List(a), Self::List(b)) => {
                Rc::ptr_eq(a, b)
                    || match (a.try_borrow(), b.try_borrow()) {
                        (Ok(ga), Ok(gb)) => {
                            ga.len() == gb.len()
                                && ga
                                    .iter()
                                    .zip(gb.iter())
                                    .all(|(x, y)| x.compare(y, depth + 1, cmp))
                        }
                        _ => false,
                    }
            }
            (Self::Hashtable(a), Self::Hashtable(b)) => {
                Rc::ptr_eq(a, b)
                    || match (a.try_borrow(), b.try_borrow()) {
                        (Ok(ga), Ok(gb)) => {
                            ga.len() == gb.len()
                                && // Keep traversal deterministic when a comparison reaches its budget.
                                ga.iter_ordered().into_iter().all(|(k, v)| {
                                    gb.get(k).is_some_and(|ov| v.compare(ov, depth + 1, cmp))
                                })
                        }
                        _ => false,
                    }
            }
            (Self::StructInstance(f1), Self::StructInstance(f2)) => {
                f1.name() == f2.name()
                    && (Rc::ptr_eq(f1, f2)
                        || f1.all_fields(f2, |v, ov| v.compare(ov, depth + 1, cmp)))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod comparison_tests {
    use super::*;
    use crate::value::{ContainerTracker, ListData};
    fn nested(value: i64, depth: usize) -> Value {
        (0..depth).fold(Value::int(value), |v, _| {
            Value::List(ListData::new(vec![v]))
        })
    }

    #[test]
    fn convergence_checks_values_beyond_the_print_depth() {
        let left = nested(1, 17);
        assert!(left.eq_val(&nested(1, 17)));
        assert!(left.is_unchanged(&nested(1, 17)));
        assert!(!left.is_unchanged(&nested(2, 17)));
        let mut comparison = Comparison::new(true);
        comparison.nodes_left = 2;
        assert_eq!(
            comparison.result(&left, &nested(1, 17)),
            Change::LimitExceeded
        );
    }

    #[test]
    fn cycles_do_not_hide_different_siblings() {
        let mut tracker = ContainerTracker::default();
        let mut cycle = |n| {
            let list = ListData::new(vec![]);
            tracker.track_list(&list);
            list.borrow_mut()
                .extend([Value::List(list.clone()), Value::int(n)]);
            Value::List(list)
        };
        let left = cycle(1);
        assert!(left.is_unchanged(&cycle(1)));
        assert!(!left.is_unchanged(&cycle(2)));
    }
}
