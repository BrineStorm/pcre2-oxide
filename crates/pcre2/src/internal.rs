//! Internals that the test driver reads, like pcre2test of the original
//! reads pcre2_internal.h. They are no part of the public interface.

// The optimization flags of a compile context.

pub const PCRE2_OPTIM_AUTO_POSSESS: u32 = 0x0000_0001;
pub const PCRE2_OPTIM_DOTSTAR_ANCHOR: u32 = 0x0000_0002;
pub const PCRE2_OPTIM_START_OPTIMIZE: u32 = 0x0000_0004;

pub const PCRE2_OPTIMIZATION_ALL: u32 =
    PCRE2_OPTIM_AUTO_POSSESS | PCRE2_OPTIM_DOTSTAR_ANCHOR | PCRE2_OPTIM_START_OPTIMIZE;
