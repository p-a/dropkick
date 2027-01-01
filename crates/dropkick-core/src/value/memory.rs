//! Thread-local accounting and shared storage for script strings.
use std::cell::Cell;
use std::rc::Rc;

thread_local! {
    static VALUE_BYTES: Cell<usize> = const { Cell::new(0) };
    /// Most texts made by a script are short and soon gone. The last one is used again.
    static SPARE: Cell<Option<Text>> = const { Cell::new(None) };
}

/// Approximate memory used by all live strings, lists, hashtables and structs on this thread.
pub fn live_value_bytes() -> usize {
    VALUE_BYTES.get()
}

/// Approximate memory held by one value; given back when the value is dropped.
#[derive(Debug, Default)]
pub(crate) struct Footprint(Cell<usize>);

impl Footprint {
    pub(crate) fn new(bytes: usize) -> Self {
        let footprint = Self::default();
        footprint.grow(bytes);
        footprint
    }

    pub(super) fn grow(&self, bytes: usize) {
        self.0.set(self.0.get().saturating_add(bytes));
        VALUE_BYTES.set(VALUE_BYTES.get().saturating_add(bytes));
    }

    pub(super) fn shrink(&self, bytes: usize) {
        let bytes = bytes.min(self.0.get());
        self.0.set(self.0.get() - bytes);
        VALUE_BYTES.set(VALUE_BYTES.get().saturating_sub(bytes));
    }
}

impl Drop for Footprint {
    fn drop(&mut self) {
        self.shrink(self.0.get());
    }
}

/// Script string. Copies share the text, and its size counts towards the memory limit.
#[derive(Debug, Clone)]
pub struct Text(Rc<TextData>);

#[derive(Debug)]
struct TextData {
    text: String,
    // Java substring can split a surrogate pair. Keep the exact units only
    // when the slice cannot be represented by a Rust string.
    raw: Option<Vec<u16>>,
    footprint: Footprint,
}

/// Longer buffers are not kept.
const MAX_SPARE: usize = 64;

impl Text {
    pub fn into_string(self) -> String {
        Rc::try_unwrap(self.0).map_or_else(|shared| shared.text.clone(), |data| data.text)
    }
    /// A new text with `room` for more to be added.
    pub(crate) fn copy(text: &str, room: usize) -> Self {
        Self::with_capacity(text.len() + room).append(text)
    }
    /// `text` followed by a whole number.
    pub(crate) fn with_integer(text: &str, n: i32) -> Self {
        let (digits, first) = super::formatting::digits(n);
        let digits = &digits[first..];
        // As large as the buffer of `text` would become, had the parts been added one by one
        let mut size = text.len();
        let mut capacity = size;
        for part in [usize::from(n < 0), digits.len()] {
            size += part;
            if size > capacity {
                capacity = size.max(capacity * 2).max(8);
            }
        }
        Self::with_capacity(capacity).edit(0, |out| {
            out.push_str(text);
            super::formatting::write_integer(out, n);
        })
    }
    /// An empty text. It may stay in use for long, so a kept buffer must not be larger than asked.
    fn with_capacity(capacity: usize) -> Self {
        let mut empty = match SPARE.take() {
            Some(spare) if spare.0.text.capacity() <= capacity => spare,
            spare => {
                SPARE.set(spare);
                String::new().into()
            }
        };
        if let Some(data) = Rc::get_mut(&mut empty.0) {
            data.text.reserve_exact(capacity);
        }
        empty
    }
    /// Drop this text, but keep its memory for the next one if nothing else holds it.
    pub(crate) fn recycle(mut self) {
        let Some(data) = Rc::get_mut(&mut self.0) else {
            return;
        };
        if data.text.capacity() <= MAX_SPARE && data.raw.is_none() {
            data.text.clear();
            data.footprint = Footprint::default();
            SPARE.set(Some(self));
        }
    }
    /// Add to the end, in place if nothing else holds this text. Neither may have raw units.
    pub(crate) fn append(self, more: &str) -> Self {
        self.edit(more.len(), |text| text.push_str(more))
    }
    pub(crate) fn append_number(self, n: f64) -> Self {
        self.edit(24, |text| super::formatting::write_number(text, n))
    }
    fn edit(mut self, room: usize, add: impl FnOnce(&mut String)) -> Self {
        if Rc::get_mut(&mut self.0).is_none() {
            self = Self::copy(&self, room);
        }
        let Some(data) = Rc::get_mut(&mut self.0) else {
            unreachable!("nothing else holds a new text");
        };
        let old_len = data.text.len();
        add(&mut data.text);
        data.footprint.grow(data.text.len() - old_len);
        self
    }
    pub(crate) fn from_units(units: Vec<u16>) -> Self {
        match String::from_utf16(&units) {
            Ok(text) => text.into(),
            Err(_) => {
                let text = String::from_utf16_lossy(&units);
                let footprint = Footprint::new(text.len() + units.capacity() * 2);
                Self(Rc::new(TextData {
                    text,
                    raw: Some(units),
                    footprint,
                }))
            }
        }
    }
    /// Whether these two are the only ones that hold this text. Text with raw units is always
    /// rebuilt, so it does not count.
    pub(crate) fn is_only_shared_with(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) && Rc::strong_count(&self.0) == 2 && !self.has_raw_units()
    }
    pub(crate) fn has_raw_units(&self) -> bool {
        self.0.raw.is_some()
    }
    pub(crate) fn units(&self) -> impl Iterator<Item = u16> + '_ {
        let text = if self.has_raw_units() {
            ""
        } else {
            self.0.text.as_str()
        };
        text.encode_utf16()
            .chain(self.0.raw.iter().flatten().copied())
    }
}

impl From<String> for Text {
    fn from(text: String) -> Self {
        let footprint = Footprint::new(text.len());
        Self(Rc::new(TextData {
            text,
            raw: None,
            footprint,
        }))
    }
}

impl std::ops::Deref for Text {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0.text
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || (**self == **other && self.0.raw == other.0.raw)
    }
}

#[test]
fn texts_get_no_larger_buffers_than_they_ask_for() {
    Text::copy(&"x".repeat(60), 0).recycle();
    ["", "ab", "abcdefghijklmnopq"]
        .into_iter()
        .for_each(|text| {
            assert_eq!(Text::copy(text, 0).0.text.capacity(), text.len());
            for n in [0, 7, -7, 1_234_567, -1_234_567, i32::MIN] {
                let expected = Text::copy(text, 0).append_number(f64::from(n));
                let found = Text::with_integer(text, n);
                assert_eq!(*found, *expected);
                assert_eq!(found.0.text.capacity(), expected.0.text.capacity());
            }
        });
    assert_eq!(SPARE.take().map(|spare| spare.0.text.capacity()), Some(60));
}
