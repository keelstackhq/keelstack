//! `hoist fleet` (spec §18): roll one image digest over the cells of `cells.toml`, wave by
//! wave, health-gated, rolling the failed cell back on the first failure.

pub mod model;
pub mod rollout;
pub mod run;

pub use model::{Cell, CellsFile, DriverKind, FILE};
