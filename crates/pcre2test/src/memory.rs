//! The memory functions of the driver, `my_malloc()` and `my_free()` of
//! pcre2test.c. They show each request and each return with `\=memory`,
//! and fail the requests after a count for `-malloc`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use pcre2_oxide::raw::memory::{Block, Chain, Heap, HeapBlock, HeapChain, Memory};

use crate::callout::CalloutState;
use crate::colour::{self, Clr};

/// The count of blocks that the original remembers with their sizes,
/// `MALLOCLISTSIZE`.
const MALLOCLISTSIZE: usize = 20;

/// The count of returned blocks whose addresses the model of the C
/// allocator keeps for reuse.
const FREED_KEPT: usize = 64;

/// The state that all copies of the memory functions share, the globals of
/// pcre2test.c.
struct State {
    /// `show_memory`.
    show: bool,
    /// The addresses of the blocks that were shown, with their sizes,
    /// `malloclist`. A block that is returned while nothing is shown stays
    /// on the list, as in the original.
    remembered: Vec<(u64, usize)>,
    /// The original finds a block on its list by its address, which the C
    /// allocator gives again to a later request that fits in a returned
    /// block. A block here has the address of the last returned block that
    /// it fits in, or a new one. An address keeps the size of its first
    /// block, so a smaller block in it leaves room for a larger one later.
    freed: Vec<(u64, usize)>,
    next_address: u64,
    /// `mallocs_until_failure`, which is `INT_MAX` as `None`.
    until_failure: Option<i64>,
    /// `mallocs_called`.
    called: u32,
    /// The output goes where the callouts write theirs, which keeps the
    /// order of the two during a match.
    sink: Arc<Mutex<CalloutState>>,
}

impl State {
    /// Whether requests and returns are shown. Nothing is shown while the
    /// output of the callouts is dropped, as the original sets `outfile` to
    /// NULL for both.
    fn shown(&self) -> bool {
        self.show
            && !self
                .sink
                .lock()
                .map_or_else(|poisoned| poisoned.into_inner().silent, |sink| sink.silent)
    }

    fn print(&self, clr: Clr, text: &str) {
        let mut sink = self
            .sink
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        colour::cout(&mut sink.out, clr, text.as_bytes());
    }

    /// The start of `my_malloc()`, which counts the request and may fail
    /// it.
    fn request(&mut self) -> bool {
        self.called = self.called.wrapping_add(1);
        match self.until_failure {
            Some(left) => {
                self.until_failure = Some(left - 1);
                left > 0
            }
            None => true,
        }
    }

    /// The rest of `my_malloc()` after the block was got or not. Gives the
    /// address of the block and the room at it.
    fn got(&mut self, bytes: usize, ok: bool) -> Option<(u64, usize)> {
        let show = self.shown();
        if !ok {
            if show {
                self.print(Clr::TestError, &format!("** malloc() failed for {bytes}\n"));
            }
            return None;
        }
        let (address, room) = self.address(bytes);
        if show {
            self.print(Clr::Profiling, &format!("malloc  {bytes:5}"));
            if self.remembered.len() < MALLOCLISTSIZE {
                self.remembered.push((address, bytes));
            } else {
                self.print(Clr::Profiling, " (not remembered)");
            }
            self.print(Clr::None, "\n");
        }
        Some((address, room))
    }

    /// The address of a new block of `bytes` bytes and the room at it. The
    /// last freed address with room enough comes back first. Whether the
    /// heap of C gives a freed address again also depends on what it did
    /// before, so a stale entry of `my_malloc()` after a free that was not
    /// shown is found only in the simple cases of the test files.
    fn address(&mut self, bytes: usize) -> (u64, usize) {
        match self.freed.iter().rposition(|&(_, room)| room >= bytes) {
            Some(index) => self.freed.remove(index),
            None => {
                self.next_address += 1;
                (self.next_address, bytes)
            }
        }
    }

    /// `my_free()`.
    fn free(&mut self, address: u64, room: usize) {
        if self.freed.len() == FREED_KEPT {
            self.freed.remove(0);
        }
        self.freed.push((address, room));
        if !self.shown() {
            return;
        }
        self.print(Clr::Profiling, "free");
        match self
            .remembered
            .iter()
            .position(|&(block, _)| block == address)
        {
            Some(index) => {
                let (_, bytes) = self.remembered.remove(index);
                self.print(Clr::Profiling, &format!("    {bytes:5}"));
            }
            None => self.print(Clr::Profiling, " unremembered block"),
        }
        self.print(Clr::None, "\n");
    }
}

/// The memory functions of the general context of the driver, or the
/// default ones of the library, which show and count nothing.
#[derive(Clone)]
pub(crate) struct TestMemory(Option<Rc<RefCell<State>>>);

impl TestMemory {
    /// The functions of the general context, which write to the output of
    /// the callouts.
    pub(crate) fn new(sink: Arc<Mutex<CalloutState>>) -> Self {
        TestMemory(Some(Rc::new(RefCell::new(State {
            show: false,
            remembered: Vec::new(),
            freed: Vec::new(),
            next_address: 0,
            until_failure: None,
            called: 0,
            sink,
        }))))
    }

    /// The default functions of the library, for a call without a context.
    pub(crate) fn malloc() -> Self {
        TestMemory(None)
    }

    fn with<R>(&self, f: impl FnOnce(&mut State) -> R) -> Option<R> {
        self.0.as_ref().map(|state| f(&mut state.borrow_mut()))
    }

    /// Turns the showing of requests and returns on or off, `show_memory`.
    pub(crate) fn set_show(&self, show: bool) {
        self.with(|state| state.show = show);
    }

    /// Fails the requests after `count` more, or none with `None`.
    pub(crate) fn fail_after(&self, count: Option<u32>) {
        self.with(|state| state.until_failure = count.map(i64::from));
    }

    /// Sets the count of requests to zero.
    pub(crate) fn reset_called(&self) {
        self.with(|state| state.called = 0);
    }

    /// The count of requests since the last reset.
    pub(crate) fn called(&self) -> u32 {
        self.with(|state| state.called).unwrap_or(0)
    }

    /// The start of a request. Tells whether it may go on.
    fn request(&self) -> bool {
        self.with(State::request).unwrap_or(true)
    }

    fn got(&self, bytes: usize, ok: bool) -> Option<(u64, usize)> {
        self.with(|state| state.got(bytes, ok))?
    }

    /// `my_free()` of a block that the model does not keep, such as a
    /// context that the original made at the start.
    pub(crate) fn free_unremembered(&self) {
        self.free(Some((0, 0)));
    }

    fn free(&self, block: Option<(u64, usize)>) {
        if let Some((address, room)) = block {
            self.with(|state| state.free(address, room));
        }
    }
}

/// A block of `TestMemory`.
pub(crate) struct TestBlock<T> {
    block: HeapBlock<T>,
    /// The address and size of the block in the model of the allocator.
    id: Option<(u64, usize)>,
    memory: TestMemory,
}

impl<T: Copy + Default> Block<T> for TestBlock<T> {
    fn capacity(&self) -> usize {
        self.block.capacity()
    }
    fn ready(&self) -> &[T] {
        self.block.ready()
    }
    fn ready_mut(&mut self) -> &mut [T] {
        self.block.ready_mut()
    }
    fn extend(&mut self, count: usize) -> &mut [T] {
        self.block.extend(count)
    }
    fn extend_from(&mut self, values: &[T]) {
        self.block.extend_from(values);
    }
}

impl<T> Drop for TestBlock<T> {
    fn drop(&mut self) {
        self.memory.free(self.id);
    }
}

/// A list of blocks of `TestMemory`.
pub(crate) struct TestChain<T> {
    chain: HeapChain<T>,
    ids: VecDeque<Option<(u64, usize)>>,
    memory: TestMemory,
}

impl<T: Copy + Default> Chain<T> for TestChain<T> {
    fn push(&mut self, bytes: usize) -> bool {
        if !self.memory.request() {
            return false;
        }
        let ok = self.chain.push(bytes);
        let id = self.memory.got(bytes, ok);
        if ok {
            self.ids.push_back(id);
        }
        ok
    }
    fn len(&self) -> usize {
        self.chain.len()
    }
    fn get(&mut self, index: usize) -> &mut [T] {
        self.chain.get(index)
    }
    fn pop_first(&mut self) {
        if let Some(id) = self.ids.pop_front() {
            self.chain.pop_first();
            self.memory.free(id);
        }
    }
}

impl<T> Drop for TestChain<T> {
    fn drop(&mut self) {
        while let Some(id) = self.ids.pop_front() {
            self.memory.free(id);
        }
    }
}

impl Memory for TestMemory {
    type Block<T: Copy + Default> = TestBlock<T>;
    type Chain<T: Copy + Default> = TestChain<T>;

    fn block<T: Copy + Default>(&self, bytes: usize) -> Option<TestBlock<T>> {
        if !self.request() {
            return None;
        }
        let block = Heap.block(bytes);
        let id = self.got(bytes, block.is_some());
        Some(TestBlock {
            block: block?,
            id,
            memory: self.clone(),
        })
    }

    /// A block of `malloc()` has an address that `my_free()` does not
    /// remember.
    fn adopt<T: Copy + Default>(&self, mut block: TestBlock<T>) -> TestBlock<T> {
        if block.id.is_none() {
            let bytes = block.block.capacity() * size_of::<T>();
            block.id = self.with(|state| state.address(bytes));
        }
        block.memory = self.clone();
        block
    }

    fn chain<T: Copy + Default>(&self) -> TestChain<T> {
        TestChain {
            chain: Heap.chain(),
            ids: VecDeque::new(),
            memory: self.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(sink: &Arc<Mutex<CalloutState>>) -> String {
        let mut sink = sink.lock().unwrap();
        String::from_utf8(std::mem::take(&mut sink.out)).unwrap()
    }

    #[test]
    fn requests_and_returns_are_shown_as_in_the_original() {
        let sink = Arc::default();
        let memory = TestMemory::new(Arc::clone(&sink));
        let unseen = memory.block::<u8>(10);
        memory.set_show(true);
        let blocks: Vec<_> = (1..=21).map(|n| memory.block::<u8>(n)).collect();
        drop(unseen);
        drop(blocks);
        let mut chain = memory.chain::<u8>();
        assert!(chain.push(100));
        chain.pop_first();
        let text = output(&sink);
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines[0], "malloc      1");
        assert_eq!(lines[20], "malloc     21 (not remembered)");
        assert_eq!(lines[21], "free unremembered block");
        assert_eq!(lines[22], "free        1");
        assert_eq!(lines[42], "free unremembered block");
        assert_eq!(lines[43..], ["malloc    100", "free      100"]);
    }

    #[test]
    fn requests_fail_after_a_count_without_output() {
        let sink = Arc::default();
        let memory = TestMemory::new(Arc::clone(&sink));
        memory.set_show(true);
        sink.lock().unwrap().silent = true;
        memory.fail_after(Some(1));
        assert!(memory.block::<u8>(8).is_some());
        assert!(memory.block::<u8>(8).is_none());
        assert!(!memory.chain::<u8>().push(32));
        memory.fail_after(None);
        sink.lock().unwrap().silent = false;
        assert_eq!(memory.called(), 3);
        assert_eq!(output(&sink), "");
        let quiet = TestMemory::malloc();
        quiet.set_show(true);
        assert!(quiet.block::<u8>(8).is_some());
        assert_eq!((quiet.called(), output(&sink).as_str()), (0, ""));
    }
}
