//! cae: command-line interface for the CAE execution controller.
//!
//! Exit codes (see T-024): 0 success, 1 general error, 2 doctor failure.
//! With `--json`, errors are reported as a JSON object on stderr.

fn main() {
    std::process::exit(cae_cli::run());
}
