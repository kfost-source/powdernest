//! PowderNest nesting engine: the headless core.
//!
//! `pipeline::nest` is the entry point. The engine depends on the data
//! model, the importer, the hardware probes and the independent verifier;
//! it knows nothing about the user interface.

pub mod baseline;
pub mod bits;
pub mod export;
pub mod fft;
pub mod gen;
pub mod grid_choice;
pub mod local;
pub mod lateral;
pub mod metrics;
pub mod pack;
pub mod pipeline;
pub mod prep;
pub mod refine;
pub mod rule;
pub mod selftest;
pub mod shapes;
pub mod vox;

pub use metrics::Metrics;
pub use pipeline::{nest, NestError, NestOptions, NestOutcome, PackerKind, Progress, Stage, StopReason};
pub use shapes::ShapeCache;
