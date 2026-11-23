//! Blocks of match data for the searches of one `Regex`.

use std::sync::{Arc, Mutex, PoisonError};

use crate::compile::Code;
use crate::match_data::MatchData;

/// The number of lists of free blocks, so that several threads search one
/// pattern without waiting for a lock.
const SHARDS: usize = 8;

/// The most free blocks that one list keeps. A thread needs more than one
/// only for searches inside the loop of an iterator.
const KEPT: usize = 4;

/// Frames of the matcher above this size are freed when a block goes back,
/// so that one search that needed many frames does not keep them.
const KEPT_FRAMES: usize = 1 << 20;

/// One list of free blocks, alone in its line of the cache so that threads
/// on different lists do not slow each other down.
#[repr(align(128))]
struct Shard(Mutex<Vec<MatchData>>);

/// Blocks of match data kept between searches, so that the vector of
/// offsets and the frames of the matcher are allocated once for each thread
/// that searches at the same time.
pub(crate) struct Pool {
    code: Arc<Code>,
    shards: [Shard; SHARDS],
}

/// The first list that the current thread tries, picked by the block of
/// 2 MiB that its stack lies in. Threads have stacks of 2 MiB or more one
/// after another, so the adding of higher bits spreads them over the lists
/// for steps of 8 MiB too. A thread local would give each thread its own
/// list, but on x86_64-pc-windows-gnu it takes a lock of the C runtime, and
/// eight threads searching at once ran three times slower with it.
fn shard_index() -> usize {
    let marker = 0u8;
    let block = std::ptr::addr_of!(marker) as usize >> 21;
    (block + (block >> 2) + (block >> 4)) % SHARDS
}

impl Pool {
    pub(crate) fn new(code: Arc<Code>) -> Pool {
        Pool {
            code,
            shards: std::array::from_fn(|_| Shard(Mutex::new(Vec::new()))),
        }
    }

    pub(crate) fn get(&self) -> PoolGuard<'_> {
        let first = shard_index();
        // A list that another thread has locked is passed over for the next
        // one, and a new block is made when all of them are busy. Both cost
        // less than the wait.
        for step in 0..SHARDS {
            let shard = (first + step) % SHARDS;
            if let Ok(mut free) = self.shards[shard].0.try_lock() {
                let data = free.pop();
                return PoolGuard {
                    pool: self,
                    shard,
                    data: Some(data.unwrap_or_else(|| MatchData::from_pattern(&*self.code))),
                };
            }
        }
        PoolGuard {
            pool: self,
            shard: first,
            data: Some(MatchData::from_pattern(&*self.code)),
        }
    }
}

/// A block of match data that goes back to its pool when dropped.
pub(crate) struct PoolGuard<'p> {
    pool: &'p Pool,
    shard: usize,
    data: Option<MatchData>,
}

impl PoolGuard<'_> {
    pub(crate) fn data(&mut self) -> &mut MatchData {
        self.data
            .get_or_insert_with(|| MatchData::from_pattern(&*self.pool.code))
    }
}

impl Drop for PoolGuard<'_> {
    fn drop(&mut self) {
        let Some(mut data) = self.data.take() else {
            return;
        };
        if data.heapframes_size() > KEPT_FRAMES {
            data.reset_heapframes();
        }
        let mut free = self.pool.shards[self.shard]
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if free.len() < KEPT {
            free.push(data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;

    #[test]
    fn large_frames_are_freed_and_lists_stay_short() {
        let code = Arc::new(compile(b"(a|b)*c", 0, None).unwrap());
        let pool = Pool::new(Arc::clone(&code));
        {
            let mut guard = pool.get();
            let data = guard.data();
            let mut subject = b"ab".repeat(50_000);
            subject.push(b'c');
            crate::r#match::match_pattern(&*code, &subject, 0, 0, data, None);
            assert!(data.heapframes_size() > KEPT_FRAMES);
        }
        let lists = |pool: &Pool| -> Vec<usize> {
            pool.shards
                .iter()
                .map(|s| s.0.lock().unwrap().len())
                .collect()
        };
        let kept = pool.shards.iter().find_map(|s| s.0.lock().unwrap().pop());
        assert_eq!(kept.unwrap().heapframes_size(), 0);
        let guards: Vec<_> = (0..KEPT + 3).map(|_| pool.get()).collect();
        drop(guards);
        assert_eq!(lists(&pool).iter().sum::<usize>(), KEPT);
        assert_eq!(lists(&pool).iter().max(), Some(&KEPT));
    }
}
