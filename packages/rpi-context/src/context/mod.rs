//! Only derived counts cross the collection boundary.
mod composition;
pub(crate) mod snapshot;
pub(crate) use composition::{Composition, Prompt};

fn estimate(text: &str) -> u64 {
    composition::units(text).div_ceil(4)
}
