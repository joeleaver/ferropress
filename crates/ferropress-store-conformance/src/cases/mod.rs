//! The shared cases. Each takes the store under test as a trait object (plus,
//! for the plugin ports, the port) and asserts only the port contract, so the
//! same function runs against both adapters.

pub mod author_slug;
pub mod bootstrap;
pub mod crud;
pub mod feed;
pub mod filter;
pub mod form_usage;
pub mod links;
pub mod media_usage;
pub mod origin;
pub mod ports;
pub mod publish;
pub mod redirects;
pub mod seed;
pub mod txn;
pub mod txn_links;
pub mod typography;
pub mod vector;
