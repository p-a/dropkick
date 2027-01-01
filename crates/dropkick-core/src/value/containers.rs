//! Mutable containers, iterative destruction and cycle cleanup at the end of a build.
use super::{memory::Footprint, JavaMap, Value};
use crate::name::{Name, NameMap};
use std::borrow::Cow;
use std::cell::{BorrowError, Cell, Ref, RefCell, RefMut};
use std::rc::{Rc, Weak};

impl Value {
    /// Capture this when binding a value. Locking it through another alias
    /// later does not retroactively make an earlier binding safe across passes.
    pub(crate) fn pass_stable(&self) -> bool {
        match self {
            Self::List(list) => list.is_locked(),
            Self::Hashtable(map) => map.pass_stable.get(),
            Self::StructInstance(fields) => fields.pass_stable.get(),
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
                Value::StructInstance(fields) => Rc::as_ptr(fields).cast::<()>(),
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
                Value::StructInstance(fields) => {
                    fields.pass_stable.set(true);
                    fields.fields().iter().for_each(visit);
                }
                _ => unreachable!(),
            }
        }
    }
}

const SLOT_BYTES: usize = std::mem::size_of::<Value>();

thread_local! {
    /// The empty field list of the last struct that was dropped, for the next one.
    static SPARE_FIELDS: Cell<Vec<Value>> = const { Cell::new(Vec::new()) };
}

/// Longer field lists are not kept, and the next struct must have as many fields.
const MAX_SPARE_FIELDS: usize = 16;

/// Nested containers are released iteratively, so a million-deep list cannot overflow the stack.
fn release(mut stack: Vec<Value>) {
    release_from(&mut stack);
}

fn release_from(stack: &mut Vec<Value>) {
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
            Value::StructInstance(fields) => {
                if let Some(mut data) = Rc::into_inner(fields) {
                    stack.append(data.fields.get_mut());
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
        self.put_cow(key.into(), value);
    }

    /// Like `put`, but copies a borrowed key only if it is a new one.
    pub(crate) fn put_cow(&self, key: Cow<'_, str>, value: Value) {
        let bytes = key.len() + 2 * SLOT_BYTES;
        let old = self.items.borrow_mut().put(key, value);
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

/// The fields of one `.struct` definition, shared by all its instances.
#[derive(Debug)]
pub struct StructLayout {
    names: Vec<Name>,
    /// The names without repetitions. A field's slot is its position here.
    unique: Vec<Name>,
    slots: NameMap<usize>,
    /// Counted for each instance.
    bytes: usize,
}

impl StructLayout {
    pub(crate) fn new(names: Vec<Name>) -> Rc<Self> {
        let mut slots = NameMap::default();
        let unique: Vec<Name> = names
            .iter()
            .filter(|name| {
                let next = slots.len();
                let slot = *slots.entry((*name).clone()).or_insert(next);
                slot == next
            })
            .cloned()
            .collect();
        let keys: usize = unique.iter().map(|k| k.len() + SLOT_BYTES).sum();
        Rc::new(Self {
            names,
            unique,
            slots,
            bytes: 2 * keys,
        })
    }

    /// As written in the source.
    pub fn names(&self) -> &[Name] {
        &self.names
    }

    /// Of two values for the same name, the last one counts.
    fn arrange(&self, given: &mut Vec<Value>) -> Vec<Value> {
        let mut values = SPARE_FIELDS.take();
        if values.capacity() != self.names.len() {
            values = Vec::with_capacity(self.names.len());
        }
        values.append(given);
        values.resize(self.names.len(), Value::Null);
        if self.slots.len() == self.names.len() {
            return values;
        }
        let mut fields = vec![Value::Null; self.slots.len()];
        self.names
            .iter()
            .zip(values)
            .for_each(|(name, value)| fields[self.slots[name]] = value);
        fields
    }
}

#[derive(Debug)]
pub struct StructData {
    pass_stable: Cell<bool>,
    name: Name,
    layout: Rc<StructLayout>,
    /// One value for each slot in the layout.
    fields: RefCell<Vec<Value>>,
    is_tracked: Cell<bool>,
    /// Held only so that the memory is given back when the struct is dropped.
    _footprint: Footprint,
}

impl StructData {
    pub(crate) fn fields(&self) -> Ref<'_, Vec<Value>> {
        self.fields.borrow()
    }

    /// Fields without a value are null.
    pub(crate) fn new(name: &Name, layout: Rc<StructLayout>, values: &mut Vec<Value>) -> Rc<Self> {
        Rc::new(Self {
            pass_stable: Cell::new(false),
            fields: RefCell::new(layout.arrange(values)),
            is_tracked: Cell::new(false),
            _footprint: Footprint::new(name.len() + layout.bytes),
            name: name.clone(),
            layout,
        })
    }

    /// The name of the `.struct`.
    pub fn name(&self) -> &Name {
        &self.name
    }

    pub(crate) fn layout(&self) -> &Rc<StructLayout> {
        &self.layout
    }

    pub(crate) fn names(&self) -> &[Name] {
        self.layout.names()
    }

    pub(crate) fn slot(&self, field: &Name) -> Option<usize> {
        self.layout.slots.get(field).copied()
    }

    pub(crate) fn get(&self, slot: usize) -> Value {
        self.fields.borrow()[slot].clone()
    }

    fn set(&self, slot: usize, value: Value) {
        let old = std::mem::replace(&mut self.fields.borrow_mut()[slot], value);
        drop(old);
    }

    /// Compare fields by name: two definitions may list the same fields in a different order.
    pub(super) fn all_fields(
        &self,
        other: &Self,
        mut same: impl FnMut(&Value, &Value) -> bool,
    ) -> bool {
        let (a, b) = (self.fields(), other.fields());
        // Ordered, so that a comparison that hits its limit always does so at the same place
        a.len() == b.len()
            && self
                .layout
                .unique
                .iter()
                .zip(a.iter())
                .all(|(name, value)| other.slot(name).is_some_and(|slot| same(value, &b[slot])))
    }
}

impl Drop for StructData {
    fn drop(&mut self) {
        let mut fields = std::mem::take(self.fields.get_mut());
        release_from(&mut fields);
        if (1..=MAX_SPARE_FIELDS).contains(&fields.capacity()) {
            // There is no place for it any more when the thread ends
            let _ = SPARE_FIELDS.try_with(|spare| spare.set(fields));
        }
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

    /// A struct can only be a part of a cycle once a field holds another container.
    pub fn track_struct(&mut self, rc: &Rc<StructData>) {
        if !rc.is_tracked.get() && rc.fields().iter().any(Value::may_hold_container) {
            rc.is_tracked.set(true);
            self.push(WeakContainer::Struct(Rc::downgrade(rc)));
        }
    }

    pub(crate) fn set_field(&mut self, rc: &Rc<StructData>, slot: usize, value: Value) {
        let may_hold_container = value.may_hold_container();
        rc.set(slot, value);
        if may_hold_container {
            self.track_struct(rc);
        }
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
                        let vals = std::mem::take(&mut *rc.fields.borrow_mut());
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
