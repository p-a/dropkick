//! Mutable containers, iterative destruction and cycle cleanup at the end of a build.
use super::{memory::Footprint, JavaMap, Value};
use std::cell::{BorrowError, Cell, Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

impl Value {
    /// Capture this when binding a value. Locking it through another alias
    /// later does not retroactively make an earlier binding safe across passes.
    pub(crate) fn pass_stable(&self) -> bool {
        match self {
            Self::List(list) => list.is_locked(),
            Self::Hashtable(map) => map.pass_stable.get(),
            Self::StructInstance { fields, .. } => fields.pass_stable.get(),
            Self::Forward(inner) => inner.pass_stable(),
            _ => true,
        }
    }

    // Visit each shared object once, even in cyclic or deeply nested graphs.
    // 5.25 locks lists reached through structs and maps but leaves maps writable.
    pub(crate) fn lock_graph(&self, strict: bool) {
        let mut pending = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut enqueue = |mut item: &Value, stack: &mut Vec<Value>| {
            while let Value::Forward(inner) = item {
                item = inner;
            }
            let ptr = match item {
                Value::List(v) => Rc::as_ptr(v).cast::<()>(),
                Value::Hashtable(v) => Rc::as_ptr(v).cast::<()>(),
                Value::StructInstance { fields, .. } => Rc::as_ptr(fields).cast::<()>(),
                _ => return,
            };
            if seen.insert(ptr) {
                stack.push(item.clone());
            }
        };
        enqueue(self, &mut pending);
        while let Some(value) = pending.pop() {
            let visit = |item: &Value| enqueue(item, &mut pending);
            match value {
                Value::List(list) => {
                    list.lock();
                    list.borrow().iter().for_each(visit);
                }
                Value::Hashtable(map) => {
                    map.pass_stable.set(true);
                    if !strict {
                        map.lock();
                    }
                    map.borrow().entries().map(|(_, item)| item).for_each(visit);
                }
                Value::StructInstance { fields, .. } => {
                    fields.pass_stable.set(true);
                    fields.fields().values().for_each(visit);
                }
                _ => unreachable!(),
            }
        }
    }
}

const SLOT_BYTES: usize = std::mem::size_of::<Value>();

/// Nested containers are released iteratively, so a million-deep list cannot overflow the stack.
fn release(mut stack: Vec<Value>) {
    while let Some(value) = stack.pop() {
        match value {
            Value::List(rc) => {
                if let Some(mut data) = Rc::into_inner(rc) {
                    stack.append(data.items.get_mut());
                }
            }
            Value::Hashtable(rc) => {
                if let Some(mut data) = Rc::into_inner(rc) {
                    stack.extend(data.items.get_mut().take_values());
                }
            }
            Value::StructInstance { fields, .. } => {
                if let Some(mut data) = Rc::into_inner(fields) {
                    stack.extend(std::mem::take(data.fields.get_mut()).into_values());
                }
            }
            Value::CmdArg { value, .. } | Value::Forward(value) => stack.push(*value),
            _ => {}
        }
    }
}

#[derive(Debug, Default)]
pub struct ListData {
    items: RefCell<Vec<Value>>,
    locked: Cell<bool>,
    depends_on_later: Cell<bool>,
    footprint: Footprint,
}

impl ListData {
    pub fn new(items: Vec<Value>) -> Rc<Self> {
        Rc::new(Self {
            footprint: Footprint::new(items.len() * SLOT_BYTES),
            items: RefCell::new(items),
            locked: Cell::new(false),
            depends_on_later: Cell::new(false),
        })
    }

    /// Count elements that are about to be added.
    pub fn grow(&self, count: usize) {
        self.footprint.grow(count * SLOT_BYTES);
    }

    /// Count an element that was removed.
    pub fn shrink(&self) {
        self.footprint.shrink(SLOT_BYTES);
    }

    /// The size or the position of elements depends on a symbol defined later in the source.
    /// A dependency of a single element is kept with that element instead.
    pub fn depends_on_later(&self) -> bool {
        self.depends_on_later.get()
    }

    pub fn set_depends_on_later(&self) {
        self.depends_on_later.set(true);
    }

    pub fn borrow(&self) -> Ref<'_, Vec<Value>> {
        self.items.borrow()
    }

    pub fn try_borrow(&self) -> Result<Ref<'_, Vec<Value>>, BorrowError> {
        self.items.try_borrow()
    }

    pub fn borrow_mut(&self) -> RefMut<'_, Vec<Value>> {
        self.items.borrow_mut()
    }

    pub fn lock(&self) {
        self.locked.set(true);
    }

    pub fn is_locked(&self) -> bool {
        self.locked.get()
    }
}

impl Drop for ListData {
    fn drop(&mut self) {
        release(std::mem::take(self.items.get_mut()));
    }
}

#[derive(Debug, Default)]
pub struct HashData {
    pass_stable: Cell<bool>,
    items: RefCell<JavaMap>,
    locked: Cell<bool>,
    depends_on_later: Cell<bool>,
    footprint: Footprint,
}

impl HashData {
    pub fn new() -> Rc<Self> {
        Rc::new(Self::default())
    }

    /// Add or replace an entry. Count the key once, plus space for its value and table metadata.
    pub fn put(&self, key: String, value: Value) {
        let bytes = key.len() + 2 * SLOT_BYTES;
        let old = self.items.borrow_mut().insert(key, value);
        if old.is_none() {
            self.footprint.grow(bytes);
        }
        // `old` is dropped here, after the map was released: it may refer back to this map
    }

    pub fn remove(&self, key: &str) -> Option<Value> {
        let old = self.items.borrow_mut().remove(key);
        if old.is_some() {
            self.footprint.shrink(key.len() + 2 * SLOT_BYTES);
        }
        old
    }

    /// The size or the position of elements depends on a symbol defined later in the source.
    /// A dependency of a single element is kept with that element instead.
    pub fn depends_on_later(&self) -> bool {
        self.depends_on_later.get()
    }

    pub fn set_depends_on_later(&self) {
        self.depends_on_later.set(true);
    }

    pub fn borrow(&self) -> Ref<'_, JavaMap> {
        self.items.borrow()
    }

    pub fn try_borrow(&self) -> Result<Ref<'_, JavaMap>, BorrowError> {
        self.items.try_borrow()
    }

    pub fn borrow_mut(&self) -> RefMut<'_, JavaMap> {
        self.items.borrow_mut()
    }

    pub fn lock(&self) {
        self.locked.set(true);
    }

    pub fn is_locked(&self) -> bool {
        self.locked.get()
    }
}

impl Drop for HashData {
    fn drop(&mut self) {
        release(self.items.get_mut().take_values());
    }
}

#[derive(Debug, Default)]
pub struct StructData {
    pass_stable: Cell<bool>,
    pub(crate) order: Vec<String>,
    fields: RefCell<HashMap<String, Value>>,
    /// Held only so that the memory is given back when the struct is dropped.
    _footprint: Footprint,
}

impl StructData {
    pub(super) fn fields(&self) -> Ref<'_, HashMap<String, Value>> {
        self.fields.borrow()
    }

    pub fn new(name: &str, fields: HashMap<String, Value>) -> Rc<Self> {
        let mut order = fields.keys().cloned().collect::<Vec<_>>();
        order.sort();
        Self::ordered(name, order, fields)
    }
    pub(crate) fn ordered(
        name: &str,
        order: Vec<String>,
        fields: HashMap<String, Value>,
    ) -> Rc<Self> {
        let keys: usize = fields.keys().map(|k| k.len() + SLOT_BYTES).sum();
        let footprint = Footprint::new(name.len() + 2 * keys);
        Rc::new(Self {
            order,
            pass_stable: Cell::new(false),
            fields: RefCell::new(fields),
            _footprint: footprint,
        })
    }

    pub fn get(&self, field: &str) -> Option<Value> {
        self.fields.borrow().get(field).cloned()
    }

    pub fn set(&self, field: &str, value: Value) {
        let old = self.fields.borrow_mut().insert(field.to_string(), value);
        drop(old);
    }
}

impl Drop for StructData {
    fn drop(&mut self) {
        release(
            std::mem::take(self.fields.get_mut())
                .into_values()
                .collect(),
        );
    }
}

enum WeakContainer {
    List(Weak<ListData>),
    Hash(Weak<HashData>),
    Struct(Weak<StructData>),
}

impl WeakContainer {
    fn is_alive(&self) -> bool {
        match self {
            Self::List(w) => w.strong_count() > 0,
            Self::Hash(w) => w.strong_count() > 0,
            Self::Struct(w) => w.strong_count() > 0,
        }
    }
}

/// Tracks created containers via weak references so self-referential `Rc` cycles
/// are broken deterministically when an assembly finishes (preventing leaks in
/// long-lived hosts such as WASM or `--watch`).
pub struct ContainerTracker {
    tracked: Vec<WeakContainer>,
    prune_at: usize,
}

impl Default for ContainerTracker {
    fn default() -> Self {
        Self {
            tracked: Vec::new(),
            prune_at: 4096,
        }
    }
}

impl ContainerTracker {
    pub fn track_list(&mut self, rc: &Rc<ListData>) {
        self.push(WeakContainer::List(Rc::downgrade(rc)));
    }

    pub fn track_hash(&mut self, rc: &Rc<HashData>) {
        self.push(WeakContainer::Hash(Rc::downgrade(rc)));
    }

    pub fn track_struct(&mut self, rc: &Rc<StructData>) {
        self.push(WeakContainer::Struct(Rc::downgrade(rc)));
    }

    fn push(&mut self, item: WeakContainer) {
        self.tracked.push(item);
        if self.tracked.len() >= self.prune_at {
            self.tracked.retain(WeakContainer::is_alive);
            self.prune_at = (self.tracked.len().saturating_mul(2)).max(4096);
        }
    }

    /// Clear any containers still alive after all scopes have been dropped (which can only be cycles).
    pub fn break_cycles(&mut self) {
        for weak in std::mem::take(&mut self.tracked) {
            match weak {
                WeakContainer::List(w) => {
                    if let Some(rc) = w.upgrade() {
                        let items = std::mem::take(&mut *rc.items.borrow_mut());
                        release(items);
                    }
                }
                WeakContainer::Hash(w) => {
                    if let Some(rc) = w.upgrade() {
                        let vals = rc.items.borrow_mut().take_values();
                        release(vals);
                    }
                }
                WeakContainer::Struct(w) => {
                    if let Some(rc) = w.upgrade() {
                        let vals: Vec<Value> = std::mem::take(&mut *rc.fields.borrow_mut())
                            .into_values()
                            .collect();
                        release(vals);
                    }
                }
            }
        }
    }
}

impl Drop for ContainerTracker {
    fn drop(&mut self) {
        self.break_cycles();
    }
}
