use std::{any::TypeId, sync::Arc};

use anarchy::{EntityID, Resource, World};
use anyhow::bail;
use derive_more::{Deref, DerefMut};
use magician_vgpu::{PipelineBuilder, SinglePass, VirtualGpu};
use mutual::{CowData, DashMap, RefCowData};

use gearbox_asset::{Asset, AssetVault, Handle, HandleKey, LazyAssetVault};
use crate::{Camera, Material};

#[derive(Resource, Deref, DerefMut, Default)]
pub struct MaterialVault(Arc<MaterialVaultInner>);

impl std::fmt::Debug for MaterialVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MaterialVault").finish_non_exhaustive()
    }
}

#[derive(Default)]
pub struct MaterialVaultInner {
    /// Each entry has the key of the handle that owns it.
    storage: DashMap<u64, (HandleKey, CowData<Box<dyn Material>>)>
}

impl Asset for Box<dyn Material> {
    type Vault = MaterialVault;
    type HandleTracker = (u64, Arc<MaterialVaultInner>, CowData<TypeId>);

    fn unload_threshold() -> usize { 1 }
    fn unload(tracker: &Self::HandleTracker) {
        let key = HandleKey::of(tracker);
        tracker.1.storage.remove_if(&tracker.0, |_, entry| entry.0 == key);
    }
}

impl AssetVault for MaterialVault {
    type Asset = Box<dyn Material>;
    type Lookup = Handle<Box<dyn Material>>;
    type LookupResult = RefCowData<Box<dyn Material>>;

    fn get(&self, handle: &Self::Lookup) -> Option<Self::LookupResult> {
        let Some(entry) = self.storage.get(&handle.inner().0) else { return None };
        if entry.1.is_null() { return None }
        return Some(entry.1.get_ref());
    }
}

impl LazyAssetVault for MaterialVault {
    type AllocTy = u64;
    type Store = Box<dyn Material>;

    fn allocate(&self, alloc: Self::AllocTy) -> anyhow::Result<Self::Lookup> {
        let handle = Handle::new((alloc, Arc::clone(&self.0), CowData::new(TypeId::of::<Self::Store>())));
        self.storage.insert(alloc, (HandleKey::of(handle.inner()), CowData::null()));
        return Ok(handle);
    }

    fn store(&self, _world: &World, handle: Self::Lookup, store: Self::Store) {
        if let Some(entry) = self.storage.get(&handle.inner().0) {
            handle.inner().2.set(store.id());
            entry.1.set(store);
        } else {
            handle.inner().2.set(store.id());
            self.storage.insert(handle.inner().0, (HandleKey::of(handle.inner()), CowData::new(store)));
        }
    }
}

impl Material for Handle<Box<dyn Material>> {
    fn id(&self) -> TypeId {
        *self.inner().2.get_ref()
    }

    fn create_pipeline<'a>(
        &self, 
        vgpu: &VirtualGpu,
        world: &World
    ) -> anyhow::Result<PipelineBuilder<'a>> {
        let Some(material) = world.resource::<MaterialVault>().ok()
            .and_then(|material| material.get(self))
            else { bail!("Failed to get material, either vault is missing or not loaded") };
        material.create_pipeline(vgpu, world)
    }

    fn prep_render_entity(
        &self, 
        vgpu: &VirtualGpu, 
        pass: &mut SinglePass, 
        world: &World,
        camera: &Camera, 
        entity: EntityID
    ) -> anyhow::Result<()> {
        let Some(material) = world.resource::<MaterialVault>().ok()
            .and_then(|material| material.get(self))
            else { bail!("Failed to get material, either vault is missing or not loaded") };
        material.prep_render_entity(vgpu, pass, world, camera, entity)
    }
}

#[cfg(test)]
mod tests {
    use gearbox_core::glam::Vec4;

    use crate::BasicMaterial;
    use super::*;

    #[test]
    fn dropping_an_old_handle_keeps_a_newer_material() {
        let (world, vault) = (World::default(), MaterialVault::default());
        let old = vault.allocate(1).unwrap();
        let new = vault.allocate(1).unwrap();
        vault.store(&world, new.clone(), Box::new(BasicMaterial::new(Vec4::ONE)));

        drop(old);
        assert!(vault.get(&new).is_some());
        drop(new);
        assert!(vault.storage.is_empty());
    }
}
