#[cfg(feature = "meet")]
pub mod meet;
#[cfg(feature = "sync")]
pub mod sync;

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod account;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod event;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod handler;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod host;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod http;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod queue;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub mod session;

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use alloc::{string::String, vec::Vec};
#[cfg(all(feature = "server", unix))]
use std::path::PathBuf;

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use crate::Version;
#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
use crate::block_on;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use crate::file_store::{self, FileStore, FileStoreError};
#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
use crate::file_store::{MemoryStore, Mount};
#[cfg(all(feature = "server", unix))]
use crate::server::host::FsStore;

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
#[derive(Clone, Debug, PartialEq)]
pub struct Principal {
    pub user:   u32,
    pub device: u16,
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub enum Action {
    Read,
    Write,
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub enum Resource {
    Account(u32),
    Store { user: u32, name: String },
    Peer(u64),
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub fn authorize(principal: &Principal, action: Action, resource: &Resource) -> bool {
    let _ = (principal, action, resource);
    true
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub trait Open: FileStore {
    type Root;

    fn open(
        root: &Self::Root,
        identifier: file_store::Identifier,
        create: bool,
    ) -> Result<Self::Handle, FileStoreError>;

    fn versions(
        root: &Self::Root,
        identifier: file_store::Identifier,
    ) -> Result<Vec<Version>, FileStoreError>;
}

#[cfg(all(feature = "server", unix))]
impl Open for FsStore {
    type Root = PathBuf;

    fn open(
        root: &Self::Root,
        identifier: file_store::Identifier,
        create: bool,
    ) -> Result<Self::Handle, FileStoreError> {
        Self::open(root, identifier, create)
    }

    fn versions(
        root: &Self::Root,
        identifier: file_store::Identifier,
    ) -> Result<Vec<Version>, FileStoreError> {
        Self::versions(root, identifier)
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
impl Open for MemoryStore {
    type Root = ();

    fn open(
        _: &Self::Root,
        identifier: file_store::Identifier,
        create: bool,
    ) -> Result<Self::Handle, FileStoreError> {
        Self::handles(identifier, create)
    }

    fn versions(
        _: &Self::Root,
        identifier: file_store::Identifier,
    ) -> Result<Vec<Version>, FileStoreError> {
        block_on(<Self as Mount>::versions(identifier.name))
    }
}
