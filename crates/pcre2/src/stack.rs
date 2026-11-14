//! The stack of the passes over a pattern that the original runs as
//! functions which call themselves, as deep as the pattern nests.
//!
//! A pass keeps the variables of one call in a frame. The frame on top is
//! the call that runs, and the ones below it wait for it. A pass whose
//! calls need no answer keeps the work that is left to do the same way.
//! The first frames have fixed places, so that a pattern that nests little
//! needs no memory for them. The deeper ones are on the heap, so that the
//! depth of a pattern takes no stack of the thread.

/// There is no memory for one more frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NoMemory;

/// A stack of frames, of which the first `N` have fixed places.
pub(crate) struct Stack<T, const N: usize> {
    /// The fixed places, which fill from the first one.
    near: [Option<T>; N],
    /// The count of frames in the fixed places.
    near_len: usize,
    /// The frames above the fixed places. There are none while a fixed
    /// place is free.
    far: Vec<T>,
}

/// The frames below the top one, which wait for it.
pub(crate) struct Below<'a, T> {
    near: &'a [Option<T>],
    far: &'a [T],
}

impl<T> Below<'_, T> {
    pub(crate) fn iter(&self) -> impl Iterator<Item = &T> {
        self.near.iter().flatten().chain(self.far)
    }
}

impl<T, const N: usize> Stack<T, N> {
    pub(crate) fn new() -> Self {
        Stack {
            // Each place is set apart, which writes its mark only. A
            // repeated constant would be copied whole into every place.
            near: std::array::from_fn(|_| None),
            near_len: 0,
            far: Vec::new(),
        }
    }

    /// Puts a frame on top, which then is the one that runs.
    pub(crate) fn push(&mut self, frame: T) -> Result<(), NoMemory> {
        match self.near.get_mut(self.near_len) {
            Some(place) => {
                *place = Some(frame);
                self.near_len += 1;
            }
            None => {
                self.far.try_reserve(1).map_err(|_| NoMemory)?;
                self.far.push(frame);
            }
        }
        Ok(())
    }

    /// Takes the top frame off, after which the one below it runs again.
    pub(crate) fn pop(&mut self) -> Option<T> {
        if let Some(frame) = self.far.pop() {
            return Some(frame);
        }
        let index = self.near_len.checked_sub(1)?;
        self.near_len = index;
        self.near.get_mut(index)?.take()
    }

    /// The top frame.
    pub(crate) fn top(&mut self) -> Option<&mut T> {
        self.split_top().map(|(top, _)| top)
    }

    /// The top frame and the ones below it, for a pass that looks at the
    /// calls that wait.
    pub(crate) fn split_top(&mut self) -> Option<(&mut T, Below<'_, T>)> {
        match self.far.split_last_mut() {
            Some((top, far)) => {
                let near = &self.near[..];
                Some((top, Below { near, far }))
            }
            None => {
                let (top, near) = self.near.get_mut(..self.near_len)?.split_last_mut()?;
                Some((top.as_mut()?, Below { near, far: &[] }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The frames from the top down.
    fn drain<const N: usize>(stack: &mut Stack<u32, N>) -> Vec<u32> {
        std::iter::from_fn(|| stack.pop()).collect()
    }

    #[test]
    fn frames_leave_in_the_reverse_order_at_any_depth() {
        for count in 0..10 {
            let mut stack: Stack<u32, 3> = Stack::new();
            for frame in 0..count {
                assert_eq!(stack.push(frame), Ok(()));
            }
            assert_eq!(drain(&mut stack), (0..count).rev().collect::<Vec<_>>());
            assert_eq!(stack.top(), None);
        }
    }

    #[test]
    fn top_is_the_last_frame_and_the_rest_is_below_it() {
        let mut stack: Stack<u32, 3> = Stack::new();
        assert!(stack.split_top().is_none());
        for frame in 0..8 {
            stack.push(frame).unwrap();
            let (top, below) = stack.split_top().unwrap();
            assert_eq!(*top, frame);
            assert_eq!(
                below.iter().copied().collect::<Vec<_>>(),
                (0..frame).collect::<Vec<_>>()
            );
            // A change of the top frame stays in the stack.
            *top += 100;
            assert_eq!(stack.top(), Some(&mut (frame + 100)));
            *stack.top().unwrap() -= 100;
        }
    }

    #[test]
    fn stack_is_used_again_after_it_went_to_the_heap_and_back() {
        let mut stack: Stack<u32, 2> = Stack::new();
        for frame in 0..5 {
            stack.push(frame).unwrap();
        }
        assert_eq!(stack.pop(), Some(4));
        assert_eq!(stack.pop(), Some(3));
        assert_eq!(stack.pop(), Some(2));
        // The fixed places are in use only, and the next frame goes to the
        // heap again.
        assert_eq!(stack.top(), Some(&mut 1));
        stack.push(7).unwrap();
        stack.push(8).unwrap();
        assert_eq!(drain(&mut stack), [8, 7, 1, 0]);
        stack.push(9).unwrap();
        assert_eq!(drain(&mut stack), [9]);
    }

    #[test]
    fn stack_without_fixed_places_works() {
        let mut stack: Stack<u32, 0> = Stack::new();
        assert_eq!(stack.top(), None);
        stack.push(1).unwrap();
        stack.push(2).unwrap();
        assert_eq!(stack.top(), Some(&mut 2));
        assert_eq!(drain(&mut stack), [2, 1]);
    }
}
