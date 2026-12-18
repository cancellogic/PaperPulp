//! Lightweight live reactive value handles (`Var<T>` and `TextVar`) for zero-boilerplate
//! two-way widget binding.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    static CHANGES: Cell<u64> = const { Cell::new(0) };
}

/// A counter that moves whenever a `Var`, `TextVar`, `PulseVar`, `ScopeVar` or `PlotVar` on this thread really
/// changes (setting a value to what it already was doesn't count). The desk compares it with what it last drew, so
/// an app that sets `psi.set(reading)` from its `on_frame` hook wakes the window exactly when the reading moves.
pub fn changes() -> u64 {
    CHANGES.with(Cell::get)
}

/// Record that something visible changed (for custom shared state outside `Var`).
pub fn note_change() {
    CHANGES.with(|c| c.set(c.get().wrapping_add(1)));
}

/// Shared single-thread mutable handle for `Copy` UI values (`f32`, `usize`, `[f32; 3]`, `bool`). `PartialEq` lets
/// `set` tell a real change (which wakes the desk) from a repeat (which costs nothing).
#[derive(Debug)]
pub struct Var<T: Copy + PartialEq> {
    inner: Rc<Cell<T>>,
    writes: Rc<Cell<u64>>,
}

impl<T: Copy + PartialEq> Clone for Var<T> {
    fn clone(&self) -> Self {
        Self { inner: Rc::clone(&self.inner), writes: Rc::clone(&self.writes) }
    }
}

impl<T: Copy + PartialEq> Var<T> {
    pub fn new(initial: T) -> Self {
        Self { inner: Rc::new(Cell::new(initial)), writes: Rc::new(Cell::new(0)) }
    }

    #[inline]
    pub fn get(&self) -> T {
        self.inner.get()
    }

    /// Monotonic count of `set` / `touch` calls (even when repeating the same value, so stale-timers know a sensor checked in).
    #[inline]
    pub fn writes(&self) -> u64 {
        self.writes.get()
    }

    /// Mark the reading fresh without changing its value (resets stale-signal timers on gauges).
    #[inline]
    pub fn touch(&self) {
        self.writes.set(self.writes.get().wrapping_add(1));
    }

    /// Set the value; a real change wakes the desk (see `changes`).
    #[inline]
    pub fn set(&self, value: T) {
        self.writes.set(self.writes.get().wrapping_add(1));
        if self.inner.get() != value {
            self.inner.set(value);
            note_change();
        }
    }

    /// Set without waking the desk: for a piece that advances its own value every frame and paces its own redraws
    /// (a running stopwatch). Others still see the new value on their next frame.
    #[inline]
    pub fn set_quiet(&self, value: T) {
        self.writes.set(self.writes.get().wrapping_add(1));
        self.inner.set(value);
    }

    #[inline]
    pub fn update(&self, f: impl FnOnce(T) -> T) -> T {
        let next = f(self.inner.get());
        self.set(next);
        next
    }
}

impl<T: Copy + PartialEq + Default> Default for Var<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

#[derive(Debug, Default)]
struct TextState {
    text: String,
    submitted: Option<String>,
    last_submitted: Option<String>,
    focused: bool,
    /// Bumped on every change of `text`, so readers can cache work done on it.
    version: u64,
}

/// A shared list (file paths from an `InTray`, say). Clone handles share it; any change wakes the desk, and `version`
/// counts changes so readers can skip work when nothing moved.
pub struct ListVar<T> {
    inner: Rc<RefCell<ListState<T>>>,
}

struct ListState<T> {
    items: Vec<T>,
    version: u64,
}

impl<T> Clone for ListVar<T> {
    fn clone(&self) -> Self {
        Self { inner: Rc::clone(&self.inner) }
    }
}

impl<T> Default for ListVar<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ListVar<T> {
    pub fn new() -> Self {
        Self { inner: Rc::new(RefCell::new(ListState { items: Vec::new(), version: 0 })) }
    }

    fn changed(st: &mut ListState<T>) {
        st.version += 1;
        note_change();
    }

    pub fn version(&self) -> u64 {
        self.inner.borrow().version
    }

    pub fn len(&self) -> usize {
        self.inner.borrow().items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.borrow().items.is_empty()
    }

    pub fn push(&self, item: T) {
        let mut st = self.inner.borrow_mut();
        st.items.push(item);
        Self::changed(&mut st);
    }

    /// Remove the item at `index`, if there is one.
    pub fn remove(&self, index: usize) -> Option<T> {
        let mut st = self.inner.borrow_mut();
        (index < st.items.len()).then(|| {
            let item = st.items.remove(index);
            Self::changed(&mut st);
            item
        })
    }

    pub fn clear(&self) {
        let mut st = self.inner.borrow_mut();
        if !st.items.is_empty() {
            st.items.clear();
            Self::changed(&mut st);
        }
    }

    /// Everything in the list, leaving it empty (a job queue's "take the next batch").
    pub fn take(&self) -> Vec<T> {
        let mut st = self.inner.borrow_mut();
        let items = std::mem::take(&mut st.items);
        if !items.is_empty() {
            Self::changed(&mut st);
        }
        items
    }

    /// Look at the items without copying them.
    pub fn with<R>(&self, f: impl FnOnce(&[T]) -> R) -> R {
        f(&self.inner.borrow().items)
    }
}

impl<T: Clone> ListVar<T> {
    /// A copy of the items.
    pub fn get(&self) -> Vec<T> {
        self.inner.borrow().items.clone()
    }

    pub fn first(&self) -> Option<T> {
        self.inner.borrow().items.first().cloned()
    }

    pub fn set(&self, items: Vec<T>) {
        let mut st = self.inner.borrow_mut();
        st.items = items;
        Self::changed(&mut st);
    }
}

/// Shared live handle for a single-line `TextInput`.
///
/// - `.get()` / `.non_empty()` read live keystrokes as the user types.
/// - `.take_submitted()` returns `None` until the user presses Enter, then returns `Some(text)` once.
#[derive(Clone, Debug, Default)]
pub struct TextVar {
    inner: Rc<RefCell<TextState>>,
}

impl TextVar {
    pub fn new(initial: impl Into<String>) -> Self {
        Self {
            inner: Rc::new(RefCell::new(TextState {
                text: initial.into(),
                submitted: None,
                last_submitted: None,
                focused: false,
                version: 0,
            })),
        }
    }

    /// Changes every time the text does: compare it to skip work (re-wrapping, re-paginating) when nothing changed.
    pub fn version(&self) -> u64 {
        self.inner.borrow().version
    }

    /// Current live contents of the input box (`""` when empty).
    pub fn get(&self) -> String {
        self.inner.borrow().text.clone()
    }

    /// Returns `Some(text)` if non-empty (ignoring pure whitespace), or `None` when empty.
    pub fn non_empty(&self) -> Option<String> {
        let s = self.inner.borrow();
        (!s.text.trim().is_empty()).then(|| s.text.clone())
    }

    /// Overwrite the live text programmatically.
    pub fn set(&self, text: impl Into<String>) {
        let mut st = self.inner.borrow_mut();
        let text = text.into();
        if st.text != text {
            st.text = text;
            st.version += 1;
            note_change();
        }
    }

    /// Consumes and returns `Some(text)` on the frame Enter was pressed; otherwise `None`.
    pub fn take_submitted(&self) -> Option<String> {
        self.inner.borrow_mut().submitted.take()
    }

    /// Returns the most recently submitted value (non-consuming, handy for display).
    pub fn last_submitted(&self) -> Option<String> {
        self.inner.borrow().last_submitted.clone()
    }

    pub fn is_focused(&self) -> bool {
        self.inner.borrow().focused
    }

    pub(crate) fn set_focused(&self, focused: bool) {
        self.inner.borrow_mut().focused = focused;
    }

    pub(crate) fn mark_submitted(&self) {
        let mut s = self.inner.borrow_mut();
        let val = s.text.clone();
        s.submitted = Some(val.clone());
        s.last_submitted = Some(val);
    }
}

/// Shared live handle for an action `Button`.
///
/// - `.take_pressed()` returns `true` once on the frame the button was clicked, then `false`.
/// - `.press_count()` tracks total presses since creation.
#[derive(Clone, Debug)]
pub struct PulseVar {
    inner: Rc<Cell<(bool, u64)>>,
}

impl PulseVar {
    pub fn new() -> Self {
        Self { inner: Rc::new(Cell::new((false, 0))) }
    }

    /// Fire a button press (called by `Button` on click, or programmatically in tests).
    #[inline]
    pub fn trigger(&self) {
        let (_, count) = self.inner.get();
        self.inner.set((true, count.wrapping_add(1)));
        note_change();
    }

    /// Returns `true` once per click, consuming the edge trigger.
    #[inline]
    pub fn take_pressed(&self) -> bool {
        let (pending, count) = self.inner.get();
        if pending {
            self.inner.set((false, count));
        }
        pending
    }

    /// Total number of times this button has been pressed.
    #[inline]
    pub fn press_count(&self) -> u64 {
        self.inner.get().1
    }
}

impl Default for PulseVar {
    fn default() -> Self {
        Self::new()
    }
}
