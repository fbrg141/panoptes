//! The Panoptes backend, with no UI dependency: the shared model, project
//! counts, folder trees, the project store and the read-only check scanners.
//! Nothing here runs a process, and only `store` writes a file.

pub mod checks;
pub mod counts;
pub mod model;
pub mod store;
pub mod tree;
