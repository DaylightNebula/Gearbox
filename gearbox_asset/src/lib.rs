//! `gearbox_asset` is a generic asset-loading and lifecycle system: [`Asset`] defines a loadable
//! asset type, [`AssetVault`] stores and reference-counts loaded instances of that type
//! behind cheap-to-clone [`Handle`]s, and [`BindableAssetVault`] extends a vault with the
//! ability to bind its assets to a GPU render pass. See [`bindless_textures`] for a concrete
//! example vault implementation. Load textures through [`TextureVault`].

#![allow(ambiguous_glob_reexports)]
#![recursion_limit = "256"]

// the plugin macros generate `::gearbox` paths, which are all in `gearbox_core`
extern crate gearbox_core as gearbox;

use std::{collections::LinkedList, hash::{Hash, Hasher}, path::PathBuf};

use anarchy::{Resource, World};
#[cfg(not(target_arch = "wasm32"))]
use anyhow::Context;
use magician_vgpu::{SinglePass, VirtualGpu};
use nebfs::{File, PathElement, VirtualFile};

pub mod atlas_textures;
pub mod bindless_textures;
pub mod handles;
pub mod shaders;
pub mod texture_vault;

pub use atlas_textures::*;
pub use bindless_textures::*;
pub use handles::*;
pub use texture_vault::*;

/// A type of asset that can be loaded into and unloaded from an [`AssetVault`].
///
/// Implementors define how many outstanding [`Handle`]s are needed to keep the
/// asset alive (`unload_threshold`) and what happens when that threshold is
/// crossed (`unload`).
pub trait Asset: 'static {
    type Vault: AssetVault;
    type HandleTracker: Send + Sync + 'static;

    fn unload_threshold() -> usize;
    /// Removes the asset from its vault, called when a handle's count drops to the threshold.
    /// A newer load of the same content may have replaced the handle's asset, so check with
    /// [`HandleKey`] that the handle still owns what is removed.
    fn unload(tracker: &Self::HandleTracker);
}

/// The raw source data used to load an [`Asset`], as passed to [`AssetVault::load`].
///
/// Not every vault is required to support every variant; unsupported variants
/// should be rejected by returning an `Err` from `load`.
///
/// Beware when using raw `Binary` and `Content` variants as they will be hashed so
/// large inpust are not suggested unless absolutely necessary.
///
/// Variants:
/// * Binary: Raw, already-decoded binary content (e.g. the bytes of an image file).
/// * Content: Textual content, such as inline source for a text-based asset format.
/// * File: A file on any `nebfs` backend, such as `"./model.glb".into()` or
///   `"https://example.com/model.glb".into()`.  Use `AssetContent::from(PathBuf)` for absolute
///   local paths, which `VirtualFile`'s string parsing turns into relative ones.
#[derive(Debug, Clone)]
pub enum AssetContent {
    Binary(Box<[u8]>),
    Content(String),
    File(VirtualFile)
}

impl Hash for AssetContent {
    /// Hashes the content by hand, since `VirtualFile` doesn't implement `Hash`.
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            AssetContent::Binary(bytes) => bytes.hash(state),
            AssetContent::Content(text) => text.hash(state),
            AssetContent::File(file) => {
                file.backend().hash(state);
                file.backend_args().hash(state);

                // hash each path element along with which kind of element it is
                for element in file.path_elements() {
                    std::mem::discriminant(element).hash(state);
                    if let PathElement::Path(name) = element { name.hash(state); }
                }
            }
        }
    }
}

impl From<PathBuf> for AssetContent {
    /// Uses the whole path as one element, so absolute paths keep their root.
    fn from(path: PathBuf) -> Self {
        let element = PathElement::Path(path.to_string_lossy().into_owned());
        AssetContent::File(VirtualFile::new("local".to_string(), LinkedList::new(), LinkedList::from([element])))
    }
}

impl AssetContent {
    /// Resolves this content into raw bytes through one uniform async pipeline.
    ///
    /// `Binary`/`Content` resolve immediately with the data they already hold;
    /// `File` waits on file/network I/O, so natively this must run on a tokio runtime, such as
    /// in [`gearbox_core::submit_load`].
    ///
    /// # Errors
    /// * The file's backend isn't registered, or the file can't be read.
    pub async fn into_bytes(self) -> anyhow::Result<Box<[u8]>> {
        Ok(match self {
            AssetContent::Binary(bytes) => bytes,
            AssetContent::Content(text) => text.into_bytes().into_boxed_slice(),
            AssetContent::File(file) => file.read(None).await?.into_boxed_slice()
        })
    }
}

/// Runs slow, non-async work such as decoding an asset, without holding up other async tasks.
///
/// Natively `work` runs on one of tokio's blocking threads, so this must be awaited in a task
/// from `World::submit_async_task` or other code on a tokio runtime. It can't be cancelled once
/// it starts. The web has no other threads, so `work` runs right away there.
///
/// # Parameters
/// * work: The function to run.
///
/// # Errors
/// * `work` returns an error.
/// * `work` panics, or the runtime stops before it starts (native only).
///
/// # Panics
/// * Natively, if awaited outside of a tokio runtime.
pub async fn run_blocking<F, T>(work: F) -> anyhow::Result<T>
    where F: FnOnce() -> anyhow::Result<T> + Send + 'static,
          T: Send + 'static
{
    #[cfg(not(target_arch = "wasm32"))]
    return tokio::task::spawn_blocking(work)
        .await
        .context("Blocking work panicked or was cancelled")?;

    #[cfg(target_arch = "wasm32")]
    return work();
}

/// An ECS [`Resource`] that owns and manages the lifecycle of a single [`Asset`] type.
///
/// A vault deduplicates loads of identical content and hands out reference-counted
/// [`Handle`]s; assets are unloaded automatically once their handle count drops to
/// or below [`Asset::unload_threshold`].
pub trait AssetVault: Resource + 'static {
    type Asset: Asset;
    type Lookup;
    type LookupResult;

    /// Returns a reference to the loaded asset data for `handle`, if it is currently loaded.
    fn get(&self, handle: &Self::Lookup) -> Option<Self::LookupResult>;
}

/// This trait allows [`AssetVault`] resources to load assets via a standard method with standardized types.
pub trait LoadableAssetVault: AssetVault {
    type LoadType;
    type LoadResult;

    /// Loads (or looks up an existing handle for) the asset described by `content`.
    fn load(&self, world: &World, content: AssetContent, ty: Self::LoadType) -> anyhow::Result<Self::LoadResult>;
}

/// An [`AssetVault`] whose loaded assets can be bound to a GPU render pass.
pub trait BindableAssetVault: AssetVault {
    /// Builds the bind group layout expected by [`BindableAssetVault::bind`].
    fn bind_group_layout(&self, vgpu: &VirtualGpu) -> wgpu::BindGroupLayout;

    /// Binds this vault's assets to `bind_group` on `pass`, uploading any
    /// pending assets to the GPU first if needed.
    fn bind(&self, vgpu: &VirtualGpu, pass: &mut SinglePass, bind_group: u32) -> anyhow::Result<()>;
}

/// This trait allows [`AssetVault`] to allocate storage for some asset that is loaded later.
/// This allows for another system to load data for this [`AssetVault`] and use both its own
/// handles and handles from this [`AssetVault`].
pub trait LazyAssetVault: AssetVault {
    type AllocTy;
    type Store;

    /// Allocate a handle given some data `AllocTy` ahead of time.  This should be used to
    /// construct a handle in which its data will be pre-allocated.
    fn allocate(&self, alloc: Self::AllocTy) -> anyhow::Result<Self::Lookup>;

    /// Store some data `Store` for a given handle `Lookup`.
    fn store(&self, world: &World, handle: Self::Lookup, store: Self::Store);
}

/// This trait allows [`AssetVault`] to load from some kind of "raw" input and deliver some
/// kind of raw output.  This is useful for [`AssetVault`] implementations that require some
/// kind of alternative input data to the normal [`LoadableAssetVault`].
pub trait LoadRawAssetVault: AssetVault {
    type LoadRawInput;
    type LoadRawResult;

    /// Load an asset from some kind of raw input.
    fn load_raw(&self, world: &World, input: Self::LoadRawInput) -> anyhow::Result<Self::LoadRawResult>;
}

// these use a tokio runtime, the filesystem and a TCP server, none of which exist on wasm32
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use anarchy::{AsyncTaskCreator, AsyncWorldTasks};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Runs `future` to completion on a tokio runtime, which `nebfs` needs for its file and
    /// network I/O.
    fn block_on<F: Future>(future: F) -> F::Output {
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(future)
    }

    #[test]
    fn into_bytes_binary_returns_bytes_unchanged() {
        let bytes = block_on(AssetContent::Binary(Box::new([1, 2, 3])).into_bytes()).unwrap();
        assert_eq!(&*bytes, &[1, 2, 3]);
    }

    #[test]
    fn into_bytes_content_returns_utf8_bytes() {
        let bytes = block_on(AssetContent::Content("hello".to_string()).into_bytes()).unwrap();
        assert_eq!(&*bytes, b"hello");
    }

    #[test]
    fn into_bytes_local_path_reads_file_contents() {
        let path = std::env::temp_dir().join(format!("gearbox_asset_content_test_{:?}", std::thread::current().id()));
        std::fs::write(&path, b"from disk").unwrap();

        let bytes = block_on(AssetContent::from(path.clone()).into_bytes()).unwrap();

        std::fs::remove_file(&path).unwrap();
        assert_eq!(&*bytes, b"from disk");
    }

    #[test]
    fn into_bytes_missing_file_returns_an_error() {
        let content = AssetContent::File("./does/not/exist.png".into());
        assert!(block_on(content.into_bytes()).is_err());
    }

    #[test]
    fn run_blocking_returns_panics_as_errors() {
        assert_eq!(block_on(run_blocking(|| Ok(3))).unwrap(), 3);
        assert!(block_on(run_blocking::<_, ()>(|| anyhow::bail!("failed"))).is_err());
        assert!(block_on(run_blocking::<_, ()>(|| panic!("a decoder panicked"))).is_err());
    }

    #[test]
    fn run_blocking_leaves_async_threads_free() {
        use std::{sync::mpsc, time::Duration};

        let world = World::default();
        world.insert_resource(AsyncWorldTasks::new(2).unwrap());

        // as much blocking work as there are async threads, all of it running
        let (started, wait_for_start) = mpsc::channel();
        let releases: Vec<_> = (0..2).map(|_| {
            let (release, wait_for_release) = mpsc::channel::<()>();
            let started = started.clone();
            world.submit_async_task(|_world| run_blocking(move || {
                started.send(())?;
                Ok(wait_for_release.recv()?)
            })).unwrap();
            release
        }).collect();
        for _ in 0..2 { wait_for_start.recv_timeout(Duration::from_secs(5)).unwrap(); }

        // another task still gets to run
        let (ran, wait_for_run) = mpsc::channel();
        world.submit_async_task(|_world| async move { ran.send(()).unwrap() }).unwrap();
        let result = wait_for_run.recv_timeout(Duration::from_secs(5));
        for release in releases { release.send(()).unwrap(); }
        result.unwrap();
    }

    #[test]
    fn hash_matches_only_for_the_same_file() {
        use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};

        let hash = |path: &str| BuildHasherDefault::<DefaultHasher>::default()
            .hash_one(AssetContent::File(path.into()));
        assert_eq!(hash("./a/b.png"), hash("local://./a/b.png"));
        assert_ne!(hash("./a/b.png"), hash("../a/b.png"));
        assert_ne!(hash("./a/b.png"), hash("./a/c.png"));
        assert_ne!(hash("http://a/b.png"), hash("https://a/b.png"));
    }

    #[test]
    fn into_bytes_url_fetches_content_over_http() {
        // Minimal loopback HTTP server so this test needs neither network access nor mocking crates.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = b"from the network";

        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).unwrap();
            stream.write_all(body).unwrap();
        });

        let bytes = block_on(AssetContent::File(format!("http://{addr}/asset").as_str().into()).into_bytes()).unwrap();

        server.join().unwrap();
        assert_eq!(&*bytes, body);
    }
}
