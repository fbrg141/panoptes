//! The Panoptes backend, with no UI dependency: the shared model, the folder
//! index, folder trees, the project store and the read-only check scanners.
//! Nothing here runs a process, and only `store` writes a file.

pub mod checks;
pub mod folders;
pub mod model;
pub mod ownership;
pub mod store;
#[cfg(test)]
mod test_support;
pub mod tree;
