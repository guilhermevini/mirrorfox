//! Bookmark tree model and one-way diff engine.
//!
//! Chrome is the source of truth; Firefox only reflects it. [`diff`] compares
//! the Chrome tree with the Firefox tree and returns the [`Op`]s that, applied
//! in order to Firefox, make it match Chrome.

mod adopt;
mod diff;
mod model;
pub mod protocol;

pub use adopt::{adopt, root_pairs, CHROME_BAR, CHROME_MOBILE, CHROME_OTHER, CHROME_ROOT};
pub use diff::{diff, placeholder, resolve_placeholders, IdMap, PLACEHOLDER};
pub use model::{Node, Op};
