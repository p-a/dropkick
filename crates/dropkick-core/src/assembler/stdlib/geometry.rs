use super::*;
use std::array::from_fn;

type Matrix = [[f64; 4]; 4];

fn identity() -> Matrix {
    from_fn(|r| from_fn(|c| f64::from(u8::from(r == c))))
}
fn multiply(a: Matrix, b: Matrix) -> Matrix {
    from_fn(|r| from_fn(|c| (0..4).map(|i| a[r][i] * b[i][c]).sum()))
}

impl ExecCtx<'_> {
    fn matrix(&mut self, values: Matrix) -> Value {
        self.charge(std::mem::size_of::<Matrix>());
        Value::Matrix(Rc::new(std::cell::Cell::new(values)))
    }
    pub(super) fn geometry(&mut self, op: Geometry, args: &[Value]) -> Value {
        let n = |i: usize| args[i].as_f64().unwrap();
        let mut m = identity();
        match op {
            Geometry::Vector => return Value::Vector(from_fn(n)),
            Geometry::Matrix => (),
            Geometry::Move => {
                for (i, row) in m.iter_mut().take(3).enumerate() {
                    row[3] = n(i);
                }
            }
            Geometry::Scale => {
                for (i, row) in m.iter_mut().take(3).enumerate() {
                    row[i] = n(i);
                }
            }
            Geometry::Perspective => {
                m[2][2] = 0.;
                m[3] = [0., 0., 1. / n(0), 0.];
            }
            Geometry::Rotation => {
                for axis in 0..3 {
                    let mut rotation = identity();
                    let (s, c) = libm::sincos(n(axis));
                    let a = (axis + 1) % 3;
                    let b = (axis + 2) % 3;
                    rotation[a][a] = c;
                    rotation[b][b] = c;
                    rotation[a][b] = -s;
                    rotation[b][a] = s;
                    m = multiply(rotation, m);
                }
            }
        }
        self.matrix(m)
    }

    pub(super) fn vector_method(
        &mut self,
        v: [f64; 3],
        op: VectorMethod,
        args: &[Value],
        span: &SourceSpan,
    ) -> Value {
        match op {
            VectorMethod::X => Value::Number(v[0]),
            VectorMethod::Y => Value::Number(v[1]),
            VectorMethod::Z => Value::Number(v[2]),
            VectorMethod::Get => self
                .index_arg(&args[0], 3, span)
                .map_or(Value::Unresolved, |i| Value::Number(v[i])),
            VectorMethod::Cross => {
                let Value::Vector(w) = self.read_element(args[0].clone()) else {
                    return self.fail_code(DiagnosticCode::TypeMismatch, "Expected a vector", span);
                };
                Value::Vector(from_fn(|i| {
                    let a = (i + 1) % 3;
                    let b = (i + 2) % 3;
                    v[a] * w[b] - v[b] * w[a]
                }))
            }
        }
    }

    pub(super) fn matrix_method(
        &mut self,
        m: Rc<std::cell::Cell<Matrix>>,
        op: MatrixMethod,
        args: &[Value],
        span: &SourceSpan,
    ) -> Value {
        let Some(row) = self.index_arg(&args[0], 4, span) else {
            return Value::Unresolved;
        };
        let Some(col) = self.index_arg(&args[1], 4, span) else {
            return Value::Unresolved;
        };
        let mut data = m.get();
        match op {
            MatrixMethod::Get => Value::Number(data[row][col]),
            MatrixMethod::Set => {
                data[row][col] = args[2].as_f64().unwrap();
                m.set(data);
                Value::Matrix(m)
            }
        }
    }

    pub(in crate::assembler) fn geometric_op(
        &mut self,
        l: &Value,
        op: BinaryOp,
        r: &Value,
    ) -> Option<Value> {
        use BinaryOp::*;
        use Value::*;
        Some(match (l, op, r) {
            (Vector(a), Add, Vector(b)) => Vector(from_fn(|i| a[i] + b[i])),
            (Vector(a), Sub, Vector(b)) => Vector(from_fn(|i| a[i] - b[i])),
            (Vector(a), Mul, Vector(b)) => Number((0..3).map(|i| a[i] * b[i]).sum()),
            (Vector(a), Mul, n) => {
                let n = n.as_f64()?;
                Vector(a.map(|x| x * n))
            }
            (Vector(a), Div, n) => {
                let n = n.as_f64()?;
                Vector(a.map(|x| x / n))
            }
            (Matrix(a), Mul, Matrix(b)) => self.matrix(multiply(a.get(), b.get())),
            (Matrix(m), Mul, Vector(v)) => {
                let p = m
                    .get()
                    .map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2] + row[3]);
                Vector(from_fn(|i| p[i] / p[3]))
            }
            _ => return None,
        })
    }
}
