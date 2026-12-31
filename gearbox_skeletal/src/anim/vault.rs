use std::sync::Arc;

use ahash::AHashMap;
use anarchy::Resource;
use derive_more::{Deref, DerefMut};
use gearbox_asset::{Asset, AssetVault, Handle, HandleKey, LazyAssetVault};
use mutual::{CowData, DashMap, RefCowData};

use crate::PreProcessAnimation;

#[derive(Resource, Deref, DerefMut, Default)]
pub struct AnimationVault(Arc<AnimationVaultInner>);

impl std::fmt::Debug for AnimationVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnimationVault").field("animations", &self.storage.len()).finish()
    }
}

#[derive(Default)]
pub struct AnimationVaultInner {
    /// Each entry has the key of the handle that owns it.
    storage: DashMap<u64, (HandleKey, CowData<AnimationSet>)>
}

#[derive(Default, Deref, DerefMut, Debug)]
pub struct AnimationSet(pub AHashMap<String, PreProcessAnimation>);

impl Asset for AnimationSet {
    type Vault = AnimationVault;
    type HandleTracker = (u64, Arc<AnimationVaultInner>);

    fn unload_threshold() -> usize { 1 }
    fn unload(tracker: &Self::HandleTracker) {
        let key = HandleKey::of(tracker);
        tracker.1.storage.remove_if(&tracker.0, |_, entry| entry.0 == key);
    }
}

impl AssetVault for AnimationVault {
    type Asset = AnimationSet;
    type Lookup = Handle<AnimationSet>;
    type LookupResult = RefCowData<AnimationSet>;

    fn get(&self, handle: &Self::Lookup) -> Option<Self::LookupResult> {
        let Some(entry) = self.storage.get(&handle.inner().0) else { return None };
        if entry.1.is_null() { return None }
        return Some(entry.1.get_ref());
    }
}

impl LazyAssetVault for AnimationVault {
    type AllocTy = u64;
    type Store = AnimationSet;

    fn allocate(&self, alloc: Self::AllocTy) -> anyhow::Result<Self::Lookup> {
        let handle = Handle::new((alloc, Arc::clone(&self.0)));
        self.storage.insert(alloc, (HandleKey::of(handle.inner()), CowData::null()));
        return Ok(handle);
    }

    fn store(&self, _world: &anarchy::World, handle: Self::Lookup, store: Self::Store) {
        if let Some(entry) = self.storage.get(&handle.inner().0) {
            entry.1.set(store);
        } else {
            self.storage.insert(handle.inner().0, (HandleKey::of(handle.inner()), CowData::new(store)));
        }
    }
}

#[cfg(test)]
mod tests {
    use anarchy::World;

    use super::*;

    #[test]
    fn dropping_an_old_handle_keeps_newer_animations() {
        let (world, vault) = (World::default(), AnimationVault::default());
        let old = vault.allocate(1).unwrap();
        let new = vault.allocate(1).unwrap();
        vault.store(&world, new.clone(), AnimationSet::default());

        drop(old);
        assert!(vault.get(&new).is_some());
        drop(new);
        assert!(vault.storage.is_empty());
    }
}
