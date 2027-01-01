//! Maps and sets keyed by what Ligma makes itself, ids and hashes of images,
//! which take a fraction of the time to look in of what the standard ones do,
//! made to stand up to keys chosen to slow them down

pub type HashMap<K, V> = std::collections::HashMap<K, V, rustc_hash::FxBuildHasher>;
pub type HashSet<K> = std::collections::HashSet<K, rustc_hash::FxBuildHasher>;

/// An image's key, a hash or a node's effects, copied for each place it's
/// drawn in each tile, thousands of times a view
pub type Name = std::sync::Arc<str>;
