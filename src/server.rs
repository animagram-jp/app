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
    Account(crate::object::Identifier),
    Store { user: crate::object::Identifier, name: alloc::string::String },
    Peer(u64),
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub fn authorize(principal: &Principal, action: Action, resource: &Resource) -> bool {
    let _ = (principal, action, resource);
    true
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub trait Open: crate::file_store::FileStore {
    type Root;

    fn versions(
        root: &Self::Root,
        name: &str,
    ) -> Result<alloc::vec::Vec<crate::Version>, crate::file_store::FileStoreError>;

    fn open(
        root: &Self::Root,
        id: crate::file_store::StoreId,
        create: bool,
    ) -> Result<Self::Handle, crate::file_store::FileStoreError>;
}

#[cfg(all(feature = "server", unix))]
impl Open for crate::file_store::FsStore {
    type Root = std::path::PathBuf;

    fn versions(
        root: &Self::Root,
        name: &str,
    ) -> Result<alloc::vec::Vec<crate::Version>, crate::file_store::FileStoreError> {
        Self::versions(root, name)
    }

    fn open(
        root: &Self::Root,
        id: crate::file_store::StoreId,
        create: bool,
    ) -> Result<Self::Handle, crate::file_store::FileStoreError> {
        Self::open(root, id, create)
    }
}

#[cfg(all(test, feature = "server", not(target_arch = "wasm32")))]
impl Open for crate::file_store::MemoryStore {
    type Root = ();

    fn versions(
        _: &Self::Root,
        name: &str,
    ) -> Result<alloc::vec::Vec<crate::Version>, crate::file_store::FileStoreError> {
        Ok(Self::versions(name))
    }

    fn open(
        _: &Self::Root,
        id: crate::file_store::StoreId,
        create: bool,
    ) -> Result<Self::Handle, crate::file_store::FileStoreError> {
        Self::handles(id, create)
    }
}
