//! Stage 3 copy-edit experiment: compares prompt and output variants (a)–(g)
//! over the fixed short regression cases and every long input in
//! `samples/eval/` without changing the app.
//!
//! Run from the repo root:
//!   cargo run --manifest-path experiments/Cargo.toml --release -- --resume
//!
//! Each variant writes its outputs to `experiments/out/<variant>/`; long inputs
//! also get a unified `.diff` against the original for each run.

mod chunking;
mod hints;
mod llm;
mod prompts;
mod redflags;
mod runner;
mod sparse;

#[tokio::main]
async fn main() {
    if let Err(error) = runner::run().await {
        eprintln!("Stage 3 experiment failed: {error}");
        std::process::exit(1);
    }
}
