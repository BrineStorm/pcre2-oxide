//! The C interface of the PCRE2 port, so that the port can stand in for
//! the libraries of the original. The functions and their arguments are
//! those of pcre2.h, for code units of 8, 16 and 32 bits.
//!
//! This crate is the only part of the port with `unsafe` code. Each
//! exported function trusts the pointers of the caller as pcre2.h
//! describes them, and that is the safety contract of every function here.

#![deny(unsafe_op_in_unsafe_fn)]
#![deny(missing_docs)]
#![allow(clippy::missing_safety_doc)]

// The sizes of the structures of the original that the interface reports,
// and the layout of serialized data, are those of its 64-bit build.
#[cfg(not(all(target_pointer_width = "64", target_endian = "little")))]
compile_error!("the C interface follows the 64-bit little-endian build of the original");

mod caller;
mod compile;
mod context;
mod convert;
pub mod exports;
mod libc;
mod locale;
mod match_data;
mod matcher;
mod memctl;
mod misc;
mod posix;
mod serialize;
mod strings;
mod substitute;
mod substring;
#[cfg(any(test, feature = "unittest"))]
mod unittest;

// Helpers of pcre2test and pcre2grep, which share the C runtime and the
// locales of the interface. They are not part of the API and are outside
// semver.
#[doc(hidden)]
pub use libc::{
    ansi_argument, ansi_to_os, c_isatty, c_stdin_byte, c_stdin_eof, c_stdin_line, c_stdin_read,
    c_stdin_seek, c_stdin_tell, c_stdin_unbuffer, c_write_stdout, console_attributes, find_files,
    fopen_error, set_console_attribute, set_stack_size,
};
#[doc(hidden)]
pub use locale::tables_for_locale;
#[cfg(feature = "unittest")]
#[doc(hidden)]
pub use unittest::unittest;

#[cfg(test)]
mod tests;

// The tests count the requests to the allocator of Rust on each thread.
#[cfg(all(test, not(miri)))]
#[global_allocator]
static COUNTING: tests::Counting = tests::Counting;
