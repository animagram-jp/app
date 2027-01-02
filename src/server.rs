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
#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
use std::thread_local;

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use crate::Version;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
use crate::file_store::{FileStore, FileStoreError};
#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
use crate::file_store::{MemoryFile, MemoryRoot, MemoryStore};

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
pub type Handles<S> =
    fn(
        &str,
        Version,
    )
        -> (Version, Result<(<S as FileStore>::Handle, <S as FileStore>::Handle), FileStoreError>);

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
thread_local! {
    static MEMORY: MemoryRoot = MemoryRoot::new();
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
pub(crate) fn handles(
    name: &str,
    version: Version,
) -> (Version, Result<(MemoryFile, MemoryFile), FileStoreError>) {
    MEMORY.with(|root| MemoryStore::handles(root, name, version))
}
