//! Blocks of the memory functions of the caller, without a header of the
//! port, as the original asks for them.
//!
//! An object of the interface that starts with `pcre2_memctl`, such as a
//! context, is one request of its size, and is given back with the
//! functions at its start. `Memctl` is also the `Memory` of the library for
//! the blocks of a call, which go straight to the functions of the caller.

use std::marker::PhantomData;
use std::mem::{align_of, size_of};
use std::ptr;

use pcre2_oxide::raw::memory::{Block, Chain, Memory, LINK_BYTES};

use crate::libc;
use crate::memctl::Memctl;

impl Memctl {
    /// `memctl.malloc(size)`. Without functions of the caller these are
    /// `malloc()` and `free()` of the C library, as `default_malloc()` of
    /// the original.
    pub fn request(&self, size: usize) -> *mut u8 {
        let malloc = self.malloc.unwrap_or(libc::malloc);
        // SAFETY: the function behaves like malloc(), the caller promised
        // it with the general context.
        unsafe { malloc(size, self.data) }.cast()
    }

    /// `memctl.free(block)`, also for null.
    ///
    /// # Safety
    ///
    /// `block` is null or came from `request` of the same functions and
    /// was not given back.
    pub unsafe fn give_back(&self, block: *mut u8) {
        let free = self.free.unwrap_or(libc::free);
        // SAFETY: the caller promises the block.
        unsafe { free(block.cast(), self.data) }
    }
}

/// An object of the interface whose first field is its `pcre2_memctl`.
///
/// # Safety
///
/// The type is `#[repr(C)]` with a `Memctl` as its first field.
pub unsafe trait CallerObject: Copy {}

/// Makes an object in a block of one request. Returns null when there is
/// no memory, or when the memory of the caller is not aligned for it.
pub fn new_caller_object<T: CallerObject>(memctl: &Memctl, value: T) -> *mut T {
    let block = memctl.request(size_of::<T>()).cast::<T>();
    if block.is_null() {
        return block;
    }
    if !block.is_aligned() {
        // SAFETY: the block came from these functions.
        unsafe { memctl.give_back(block.cast()) };
        return ptr::null_mut();
    }
    // SAFETY: the block has room for a T and is aligned for it.
    unsafe { block.write(value) };
    block
}

/// A copy of an object in a block of its own functions, as the functions
/// that copy a context do. Null gives null.
///
/// # Safety
///
/// `object` is null or a live object of `new_caller_object`.
pub unsafe fn copy_caller_object<T: CallerObject>(object: *const T) -> *mut T {
    // SAFETY: the caller promises a live object.
    match unsafe { object.as_ref() } {
        // SAFETY: the object starts with its functions.
        Some(value) => new_caller_object(unsafe { &*object.cast::<Memctl>() }, *value),
        None => ptr::null_mut(),
    }
}

/// Gives an object back with the functions at its start. Null is ignored.
///
/// # Safety
///
/// `object` is null or a live object of `new_caller_object`.
pub unsafe fn free_caller_object<T: CallerObject>(object: *mut T) {
    if !object.is_null() {
        // SAFETY: the object starts with its functions, which are read
        // before the block goes back.
        unsafe {
            let memctl = object.cast::<Memctl>().read();
            memctl.give_back(object.cast());
        }
    }
}

/// A block of one request for the library.
pub struct CallerBlock<T> {
    start: *mut T,
    capacity: usize,
    ready: usize,
    memctl: Memctl,
}

impl<T> CallerBlock<T> {
    /// A block of `into_raw()` back, with `capacity` values of which the
    /// first `ready` have a value.
    ///
    /// # Safety
    ///
    /// `start` came from `memctl` with room for `capacity` values, its
    /// first `ready` values are written, and nothing else gives it back.
    pub unsafe fn from_raw(start: *mut T, capacity: usize, ready: usize, memctl: Memctl) -> Self {
        CallerBlock {
            start,
            capacity,
            ready,
            memctl,
        }
    }

    /// The address of the block, for a caller that keeps the block and
    /// gives it back itself.
    pub fn into_raw(self) -> *mut T {
        std::mem::ManuallyDrop::new(self).start
    }
}

impl<T: Copy + Default> Block<T> for CallerBlock<T> {
    fn capacity(&self) -> usize {
        self.capacity
    }

    fn ready(&self) -> &[T] {
        // SAFETY: the first `ready` values were written.
        unsafe { std::slice::from_raw_parts(self.start, self.ready) }
    }

    fn ready_mut(&mut self) -> &mut [T] {
        // SAFETY: as above, and the block is not shared.
        unsafe { std::slice::from_raw_parts_mut(self.start, self.ready) }
    }

    fn extend(&mut self, count: usize) -> &mut [T] {
        let count = count.min(self.capacity);
        while self.ready < count {
            // SAFETY: the place is inside the block.
            unsafe { self.start.add(self.ready).write(T::default()) };
            self.ready += 1;
        }
        self.ready_mut()
    }

    fn extend_from(&mut self, values: &[T]) {
        for &value in values.iter().take(self.capacity - self.ready) {
            // SAFETY: the place is inside the block.
            unsafe { self.start.add(self.ready).write(value) };
            self.ready += 1;
        }
    }
}

impl<T> Drop for CallerBlock<T> {
    fn drop(&mut self) {
        // SAFETY: the block came from these functions.
        unsafe { self.memctl.give_back(self.start.cast()) }
    }
}

/// A list of blocks for the library. Each block starts with the address
/// of the next one and the count of its values, which follow.
pub struct CallerChain<T> {
    first: *mut u8,
    last: *mut u8,
    count: usize,
    memctl: Memctl,
    values: PhantomData<T>,
}

impl<T> CallerChain<T> {
    /// The address of the block after `block`.
    ///
    /// # Safety
    ///
    /// `block` is a live block of the list.
    unsafe fn next(block: *mut u8) -> *mut u8 {
        // SAFETY: each block starts with the link.
        unsafe { block.cast::<*mut u8>().read() }
    }
}

impl<T: Copy + Default> Chain<T> for CallerChain<T> {
    fn push(&mut self, bytes: usize) -> bool {
        // The values start after two words, which keeps them aligned in a
        // block that is aligned for a word.
        const { assert!(align_of::<T>() <= align_of::<usize>()) };
        if bytes < LINK_BYTES {
            return false;
        }
        let block = self.memctl.request(bytes);
        if block.is_null() {
            return false;
        }
        if !block.cast::<*mut u8>().is_aligned() {
            // SAFETY: the block came from these functions.
            unsafe { self.memctl.give_back(block) };
            return false;
        }
        let count = (bytes - LINK_BYTES) / size_of::<T>().max(1);
        // SAFETY: the block has room for the link, the count and the
        // values, which start with their default.
        unsafe {
            block.cast::<*mut u8>().write(ptr::null_mut());
            block.add(size_of::<usize>()).cast::<usize>().write(count);
            let values = block.add(LINK_BYTES).cast::<T>();
            for index in 0..count {
                values.add(index).write(T::default());
            }
            if self.last.is_null() {
                self.first = block;
            } else {
                self.last.cast::<*mut u8>().write(block);
            }
        }
        self.last = block;
        self.count += 1;
        true
    }

    fn len(&self) -> usize {
        self.count
    }

    fn get(&mut self, index: usize) -> &mut [T] {
        if index >= self.count {
            return &mut [];
        }
        let mut block = self.first;
        for _ in 0..index {
            // SAFETY: the list has more than `index` blocks.
            block = unsafe { Self::next(block) };
        }
        // SAFETY: the block has its count of values after the link, and
        // the list is not shared.
        unsafe {
            let count = block.add(size_of::<usize>()).cast::<usize>().read();
            std::slice::from_raw_parts_mut(block.add(LINK_BYTES).cast::<T>(), count)
        }
    }

    fn last(&mut self) -> &mut [T] {
        if self.last.is_null() {
            return &mut [];
        }
        // SAFETY: the last block is live, has its count of values after
        // the link, and the list is not shared.
        unsafe {
            let count = self.last.add(size_of::<usize>()).cast::<usize>().read();
            std::slice::from_raw_parts_mut(self.last.add(LINK_BYTES).cast::<T>(), count)
        }
    }

    fn pop_first(&mut self) {
        if self.first.is_null() {
            return;
        }
        // SAFETY: the first block is live and has its link.
        unsafe {
            let next = Self::next(self.first);
            self.memctl.give_back(self.first);
            self.first = next;
        }
        if self.first.is_null() {
            self.last = ptr::null_mut();
        }
        self.count -= 1;
    }
}

impl<T> Drop for CallerChain<T> {
    fn drop(&mut self) {
        while !self.first.is_null() {
            // SAFETY: as in `pop_first`.
            unsafe {
                let next = Self::next(self.first);
                self.memctl.give_back(self.first);
                self.first = next;
            }
        }
    }
}

impl Memory for Memctl {
    type Block<T: Copy + Default> = CallerBlock<T>;
    type Chain<T: Copy + Default> = CallerChain<T>;

    fn block<T: Copy + Default>(&self, bytes: usize) -> Option<CallerBlock<T>> {
        // The original asks for no empty block. `malloc(0)` differs between
        // C libraries.
        if bytes == 0 {
            return None;
        }
        let start = self.request(bytes).cast::<T>();
        if start.is_null() {
            return None;
        }
        if !start.is_aligned() {
            // SAFETY: the block came from these functions.
            unsafe { self.give_back(start.cast()) };
            return None;
        }
        Some(CallerBlock {
            start,
            capacity: bytes / size_of::<T>().max(1),
            ready: 0,
            memctl: *self,
        })
    }

    fn chain<T: Copy + Default>(&self) -> CallerChain<T> {
        CallerChain {
            first: ptr::null_mut(),
            last: ptr::null_mut(),
            count: 0,
            memctl: *self,
            values: PhantomData,
        }
    }

    fn free_null(&self) {
        // SAFETY: free() takes null.
        unsafe { self.give_back(ptr::null_mut()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;
    use std::sync::Mutex;

    /// The calls of the functions below, with sizes, in the order of the
    /// calls. The tests that use them hold the lock.
    static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

    unsafe extern "C" fn noting_malloc(size: usize, data: *mut c_void) -> *mut c_void {
        EVENTS.lock().unwrap().push(format!("+{size}"));
        // SAFETY: an ordinary request of the C library.
        unsafe { libc::malloc(size, data) }
    }

    unsafe extern "C" fn noting_free(block: *mut c_void, data: *mut c_void) {
        let event = if block.is_null() { "-null" } else { "-" };
        EVENTS.lock().unwrap().push(String::from(event));
        // SAFETY: the block came from `noting_malloc`.
        unsafe { libc::free(block, data) }
    }

    const NOTING: Memctl = Memctl {
        malloc: Some(noting_malloc),
        free: Some(noting_free),
        data: ptr::null_mut(),
    };

    fn events() -> String {
        std::mem::take(&mut *EVENTS.lock().unwrap()).join(" ")
    }

    #[derive(Clone, Copy)]
    #[repr(C)]
    struct Object {
        memctl: Memctl,
        value: u32,
    }

    // SAFETY: the type starts with its functions.
    unsafe impl CallerObject for Object {}

    static SERIAL: Mutex<()> = Mutex::new(());

    #[test]
    fn objects_go_back_with_the_functions_at_their_start() {
        let _serial = SERIAL.lock().unwrap();
        events();
        let object = new_caller_object(
            &NOTING,
            Object {
                memctl: NOTING,
                value: 5,
            },
        );
        // SAFETY: the object is live, and so is its copy.
        unsafe {
            let copy = copy_caller_object(object);
            assert_eq!((*copy).value, 5);
            free_caller_object(object);
            free_caller_object(copy);
            free_caller_object::<Object>(ptr::null_mut());
            assert!(copy_caller_object::<Object>(ptr::null()).is_null());
        }
        let size = size_of::<Object>();
        assert_eq!(events(), format!("+{size} +{size} - -"));
    }

    /// Functions that give blocks one byte past an aligned address.
    unsafe extern "C" fn odd_malloc(size: usize, data: *mut c_void) -> *mut c_void {
        EVENTS.lock().unwrap().push(format!("+{size}"));
        // SAFETY: an ordinary request of the C library, one byte larger.
        unsafe { libc::malloc(size + 1, data).cast::<u8>().add(1).cast() }
    }

    unsafe extern "C" fn odd_free(block: *mut c_void, data: *mut c_void) {
        EVENTS.lock().unwrap().push(String::from("-"));
        // SAFETY: the block came from `odd_malloc`.
        unsafe { libc::free(block.cast::<u8>().sub(1).cast(), data) }
    }

    /// Functions that refuse every request after the first one.
    unsafe extern "C" fn once_malloc(size: usize, data: *mut c_void) -> *mut c_void {
        let mut events = EVENTS.lock().unwrap();
        if events.iter().any(|event| event.starts_with('+')) {
            events.push(format!("+{size}!"));
            return ptr::null_mut();
        }
        events.push(format!("+{size}"));
        // SAFETY: an ordinary request of the C library.
        unsafe { libc::malloc(size, data) }
    }

    #[test]
    fn blocks_that_are_not_aligned_go_back_at_once() {
        let _serial = SERIAL.lock().unwrap();
        events();
        let odd = Memctl {
            malloc: Some(odd_malloc),
            free: Some(odd_free),
            data: ptr::null_mut(),
        };
        let object = new_caller_object(
            &odd,
            Object {
                memctl: odd,
                value: 1,
            },
        );
        assert!(object.is_null());
        assert!(odd.block::<u32>(16).is_none());
        assert!(!odd.chain::<u32>().push(32));
        assert!(crate::memctl::new_with_memctl(&odd, 8).is_null());
        let (object, with_memctl) = (size_of::<Object>(), size_of::<Memctl>() + 8);
        assert_eq!(
            events(),
            format!("+{object} - +16 - +32 - +{with_memctl} -")
        );
        assert!(NOTING.block::<u8>(0).is_none());
        assert_eq!(events(), "");
    }

    #[test]
    fn a_list_that_cannot_grow_keeps_its_blocks() {
        let _serial = SERIAL.lock().unwrap();
        events();
        let once = Memctl {
            malloc: Some(once_malloc),
            free: Some(noting_free),
            data: ptr::null_mut(),
        };
        let mut chain = once.chain::<usize>();
        assert!(chain.push(LINK_BYTES + 16));
        assert!(!chain.push(LINK_BYTES + 32));
        assert_eq!(chain.len(), 1);
        assert_eq!(chain.get(0), [0; 16 / size_of::<usize>()]);
        drop(chain);
        assert_eq!(events(), "+32 +48! -");
    }

    #[test]
    fn blocks_and_lists_ask_the_functions_of_the_caller() {
        let _serial = SERIAL.lock().unwrap();
        events();
        let mut block = NOTING.block::<u32>(40).expect("a block");
        assert_eq!(block.capacity(), 10);
        block.extend(3)[2] = 7;
        assert_eq!(block.ready(), [0, 0, 7]);
        let mut chain = NOTING.chain::<u32>();
        assert!(chain.push(LINK_BYTES + 8));
        assert!(chain.push(LINK_BYTES + 12));
        assert!(!chain.push(4));
        chain.get(1)[2] = 9;
        assert_eq!(chain.get(0), [0, 0]);
        assert_eq!(chain.get(1), [0, 0, 9]);
        assert_eq!(chain.last(), [0, 0, 9]);
        assert!(chain.get(2).is_empty());
        chain.pop_first();
        assert_eq!(chain.get(0), [0, 0, 9]);
        chain.last()[0] = 4;
        assert_eq!(chain.get(0), [4, 0, 9]);
        assert!(NOTING.chain::<u32>().last().is_empty());
        drop(block);
        NOTING.free_null();
        drop(chain);
        assert_eq!(events(), "+40 +24 +28 - - -null -");
    }
}
