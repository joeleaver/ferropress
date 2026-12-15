//! WordPress import: reading a WXR export (Tools → Export) and turning what it
//! holds into what Ferropress stores.
//!
//! This crate is pure: it parses ([`wxr`]), decodes PHP-serialized meta
//! ([`phpser`]), works out every URL an upload was known by ([`media`],
//! [`urls`]), converts post bodies to block trees ([`content`]), knows a form plugin's
//! blocks, shortcodes and post types ([`forms`]), names a page's
//! template ([`page_template`]) and collects what
//! could not be carried over exactly ([`report`]). Writing to a store is the
//! caller's job, through the same services the admin uses. The design and every
//! mapping choice are in `docs/import.md`.

pub mod content;
pub mod forms;
pub mod media;
pub mod page_template;
pub mod phpser;
pub mod report;
pub mod urls;
pub mod wxr;
