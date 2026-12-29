//! What the port adds to PCRE2 and `docs/IMPROVEMENTS.md` lists. The original
//! has no tests for it, so the port is compared with itself. An addition
//! that is in use gives the results of the plain call, or its own error.

mod corpus;
mod promises;
mod regex;
mod same;
mod stream;
mod times;
