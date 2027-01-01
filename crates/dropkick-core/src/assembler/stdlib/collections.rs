use super::*;

impl ExecCtx<'_> {
    pub(super) fn call_struct_method(
        &mut self,
        fields: Rc<StructData>,
        op: StructMethod,
        args: &[Value],
        span: &SourceSpan,
    ) -> Value {
        match op {
            StructMethod::Name => self.text(fields.name().to_string()),
            StructMethod::Count => Value::int(fields.names().len() as i64),
            StructMethod::Fields => {
                let names = fields.names().iter().map(|f| Value::text(f.as_str()));
                self.new_list(names.collect())
            }
            StructMethod::Lock => {
                let value = Value::StructInstance(fields);
                value.lock_graph(self.strict_kickass);
                value
            }
            StructMethod::Get | StructMethod::Set => {
                let key = self.read_element(args[0].clone());
                let slot = if let Value::String(field) = &key {
                    let Some(slot) = Name::find(field).and_then(|name| fields.slot(&name)) else {
                        return self.fail_code(
                            DiagnosticCode::UnknownMember,
                            format!("Unknown field name: {}", &**field),
                            span,
                        );
                    };
                    slot
                } else if let Some(i) = self.index_arg(&key, fields.names().len(), span) {
                    // The slot of its name: a name can be listed twice
                    fields.slot(&fields.names()[i]).unwrap_or(i)
                } else {
                    return self.fail_code(
                        DiagnosticCode::TypeMismatch,
                        "Expected field name or index",
                        span,
                    );
                };
                if op == StructMethod::Set {
                    self.containers.set_field(&fields, slot, args[1].clone());
                    Value::Null
                } else {
                    self.read_element(fields.get(slot))
                }
            }
        }
    }
    pub(super) fn call_list_method(
        &mut self,
        list: Rc<ListData>,
        method: ListMethod,
        args: &mut Vec<Value>,
        span: &SourceSpan,
    ) -> Value {
        // A forward-dependent index can shift every following element.
        if matches!(method, ListMethod::Set | ListMethod::Remove)
            && matches!(args.first(), Some(Value::Forward(_)))
        {
            list.set_depends_on_later();
        }
        self.pass.forward |= list.depends_on_later();
        let len = list.borrow().len();
        match method {
            ListMethod::Add | ListMethod::AddAll => {
                let mut others = match args.first() {
                    Some(Value::List(other)) if method == ListMethod::AddAll => {
                        if other.depends_on_later() {
                            list.set_depends_on_later();
                        }
                        Some(other.borrow().clone())
                    }
                    _ => None,
                };
                let items = others.as_mut().unwrap_or(args);
                if len.saturating_add(items.len()) > MAX_LIST_SIZE {
                    return self.fail_code(
                        DiagnosticCode::ResourceLimit,
                        format!("List size exceeded limit ({MAX_LIST_SIZE})"),
                        span,
                    );
                }
                list.grow(items.len());
                self.check_memory();
                list.borrow_mut().append(items);
            }
            ListMethod::Get => {
                let Some(i) = self.index_arg(&args[0], len, span) else {
                    return Value::Unresolved;
                };
                let item = list.borrow()[i].clone();
                return self.read_element(item);
            }
            ListMethod::Set => {
                let Some(i) = self.index_arg(&args[0], len, span) else {
                    return Value::Unresolved;
                };
                let old = std::mem::replace(&mut list.borrow_mut()[i], args[1].clone());
                drop(old);
            }
            ListMethod::Remove => {
                let Some(i) = self.index_arg(&args[0], len, span) else {
                    return Value::Unresolved;
                };
                list.borrow_mut().remove(i);
                list.shrink();
            }
            ListMethod::Size => return Value::int(len as i64),
            ListMethod::Contains => {
                return Value::Bool(list.borrow().iter().any(|v| v.eq_val(&args[0])));
            }
            ListMethod::Shuffle => {
                // Reset the sequence each pass so layout and emission use the same permutation.
                let mut items = list.borrow_mut();
                for i in (1..len).rev() {
                    items.swap(i, self.pass.random.index(i + 1));
                }
            }
            ListMethod::Reverse => list.borrow_mut().reverse(),
            ListMethod::Sort => {
                // Taken out while sorting, since a list can contain itself
                let mut items = std::mem::take(&mut *list.borrow_mut());
                if self.strict_kickass {
                    // In 5.25 nonnumbers share the largest finite numeric key.
                    // Stable sorting preserves their input order, before +Inf and NaN.
                    items.sort_by(|a, b| {
                        compare_numbers(
                            a.as_f64().unwrap_or(f64::MAX),
                            b.as_f64().unwrap_or(f64::MAX),
                        )
                    });
                } else {
                    items.sort_by(compare_for_sort);
                }
                *list.borrow_mut() = items;
            }
            ListMethod::Lock => Value::List(list.clone()).lock_graph(self.strict_kickass),
        }
        Value::List(list)
    }

    pub(super) fn call_hashtable_method(
        &mut self,
        map: Rc<HashData>,
        method: MapMethod,
        args: &mut Vec<Value>,
        span: &SourceSpan,
    ) -> Value {
        if matches!(method, MapMethod::Put | MapMethod::Remove)
            && args
                .iter()
                .step_by(2)
                .any(|key| matches!(key, Value::Forward(_)))
        {
            map.set_depends_on_later();
        }
        self.pass.forward |= map.depends_on_later();
        match method {
            MapMethod::Put if args.len() == 2 => {
                let value = args.pop().unwrap_or(Value::Null);
                let Some(key) = self.key_text(&args[0], span) else {
                    return Value::Unresolved;
                };
                map.put_cow(key, value);
                // The map has a copy of the key, so this one must not count any more
                args.drain(..).for_each(Value::recycle);
                self.check_memory();
            }
            MapMethod::Put => {
                // Validate all keys before modifying the map, including in .asserterror.
                let keys = args
                    .iter()
                    .step_by(2)
                    .map(|key| self.checked_text(key, span));
                let Some(keys) = keys.collect::<Option<Vec<_>>>() else {
                    return Value::Unresolved;
                };
                for (key, value) in keys.into_iter().zip(args.drain(..).skip(1).step_by(2)) {
                    map.put(key, value);
                }
                self.check_memory();
            }
            MapMethod::Get | MapMethod::Remove | MapMethod::ContainsKey => {
                let Some(key) = self.key_text(&args[0], span) else {
                    return Value::Unresolved;
                };
                if matches!(method, MapMethod::ContainsKey) {
                    return Value::Bool(map.borrow().contains_key(&key));
                }
                if matches!(method, MapMethod::Remove) {
                    let item = map.remove(&key).unwrap_or(Value::Null);
                    return self.read_element(item);
                }
                let item = map.borrow().get(&key).cloned().unwrap_or(Value::Null);
                return self.read_element(item);
            }
            MapMethod::Keys => {
                let keys: Vec<Value> = map
                    .borrow()
                    .iter_ordered()
                    .into_iter()
                    .map(|(k, _)| Value::text(k))
                    .collect();
                return self.new_list(keys);
            }
            MapMethod::Size => return Value::int(map.borrow().len() as i64),
            MapMethod::Lock => Value::Hashtable(map.clone()).lock_graph(self.strict_kickass),
        }
        Value::Hashtable(map)
    }

    pub(super) fn new_list(&mut self, items: Vec<Value>) -> Value {
        let list = ListData::new(items);
        self.containers.track_list(&list);
        if self.pass.forward {
            list.set_depends_on_later();
        }
        self.check_memory();
        Value::List(list)
    }
}
/// Numbers sort before everything else, which sorts as text.
/// Any NaN (regardless of sign bit or payload) sorts after all other numbers, matching Java's
/// `Double.compare` and keeping sort order identical across x86_64, ARM64, and WASM.
fn compare_for_sort(a: &Value, b: &Value) -> Ordering {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => compare_numbers(x, y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => a.to_script_string().cmp(&b.to_script_string()),
    }
}

fn compare_numbers(x: f64, y: f64) -> Ordering {
    match (x.is_nan(), y.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => x.total_cmp(&y),
    }
}
