//! Blocks of match data for the searches of one `Regex`.

use std::sync::{Arc, Mutex, PoisonError};

use crate::compile::Code;
use crate::match_data::MatchData;

/// Blocks of match data kept between searches, so that the vector of
/// offsets and the frames of the matcher are allocated once for each thread
/// that searches at the same time.
pub(crate) struct Pool {
    code: Arc<Code>,
    free: Mutex<Vec<MatchData>>,
}

impl Pool {
    pub(crate) fn new(code: Arc<Code>) -> Pool {
        Pool {
            code,
            free: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn get(&self) -> PoolGuard<'_> {
        let data = self
            .free
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        PoolGuard {
            pool: self,
            data: Some(data.unwrap_or_else(|| MatchData::from_pattern(&*self.code))),
        }
    }
}

/// A block of match data that goes back to its pool when dropped.
pub(crate) struct PoolGuard<'p> {
    pool: &'p Pool,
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
        if let Some(data) = self.data.take() {
            self.pool
                .free
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(data);
        }
    }
}
