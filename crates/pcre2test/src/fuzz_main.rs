//! Runs the cases of `maint/fuzz.py` from the standard input, one answer
//! per line. The format is in the module `fuzz` of the driver.
//!
//! With `--damage <corpus> [width] [mutations] [step] [first] [first round]
//! [seconds]` it damages serialized patterns instead, as the module `damage`
//! describes, prints the counts and the places of failures, and exits with
//! 1 when a reader panicked or hung.

#![forbid(unsafe_code)]

use std::io::{BufRead, Write};

use pcre2test::damage;
use pcre2test::fuzz::run_case;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--damage") {
        std::process::exit(run_damage(&args[1..]));
    }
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

fn run_damage(args: &[String]) -> i32 {
    let Some(settings) = damage::Settings::parse(args) else {
        eprintln!(
            "usage: pcre2fuzz --damage <corpus> [8|16|32] [mutations] [step] [first] \
             [first round] [seconds]"
        );
        return 2;
    };
    let corpus = match std::fs::read_to_string(&settings.corpus) {
        Ok(corpus) => corpus,
        Err(error) => {
            eprintln!("pcre2fuzz: {}: {error}", settings.corpus);
            return 2;
        }
    };
    let report = damage::run(&settings, &corpus);
    print!("{}", report.text());
    let _ = std::io::stdout().flush();
    // Threads that hang are left behind, and the exit ends them.
    i32::from(report.panics > 0 || !report.hangs.is_empty())
}
