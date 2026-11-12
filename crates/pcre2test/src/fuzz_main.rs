//! Runs the cases of `maint/fuzz.py` from the standard input, one answer
//! per line. The format is in the module `fuzz` of the driver.

#![forbid(unsafe_code)]

use std::io::{BufRead, Write};

use pcre2test::fuzz::run_case;

fn main() {
    // A panic is reported on its line. The default message would go to
    // the standard error stream for each one.
    std::panic::set_hook(Box::new(|_| {}));
    let stdin = std::io::stdin();
    let mut out = std::io::BufWriter::new(std::io::stdout());
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let answer =
            std::panic::catch_unwind(|| run_case(line.trim_end())).unwrap_or_else(|payload| {
                let message = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                format!("P {}", message.replace('\n', " "))
            });
        let _ = writeln!(out, "{answer}");
    }
    let _ = out.flush();
}
