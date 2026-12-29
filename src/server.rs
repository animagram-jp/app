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
use alloc::string::String;
#[cfg(all(feature = "server", unix))]
use std::path::PathBuf;

#[cfg(all(feature = "server", unix))]
use crate::file_store::FsStore;
#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
use crate::file_store::MemoryStore;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use crate::{
    file_store::{self, FileStore, FileStoreError},
    object::Identifier,
};

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
#[derive(Clone, Debug, PartialEq)]
pub struct Principal {
    pub user:   crate::object::Identifier,
    pub device: u16,
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub enum Action {
    Read,
    Write,
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub enum Resource {
    Account(Identifier),
    Store { user: Identifier, name: String },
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

    fn versions(
        root: &Self::Root,
        name: &str,
    ) -> Result<alloc::vec::Vec<crate::Version>, crate::file_store::FileStoreError>;

    fn open(
        root: &Self::Root,
        identifier: file_store::Identifier,
        create: bool,
    ) -> Result<Self::Handle, FileStoreError>;
}

#[cfg(all(feature = "server", unix))]
impl Open for FsStore {
    type Root = PathBuf;

    fn versions(
        root: &Self::Root,
        name: &str,
    ) -> Result<alloc::vec::Vec<crate::Version>, crate::file_store::FileStoreError> {
        Self::versions(root, name)
    }

    fn open(
        root: &Self::Root,
        identifier: file_store::Identifier,
        create: bool,
    ) -> Result<Self::Handle, FileStoreError> {
        Self::open(root, identifier, create)
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
impl Open for MemoryStore {
    type Root = ();

    fn versions(
        _: &Self::Root,
        name: &str,
    ) -> Result<alloc::vec::Vec<crate::Version>, crate::file_store::FileStoreError> {
        Ok(Self::versions(name))
    }

    fn open(
        _: &Self::Root,
        identifier: file_store::Identifier,
        create: bool,
    ) -> Result<Self::Handle, FileStoreError> {
        Self::handles(identifier, create)
    }
}
