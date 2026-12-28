//! `gearbox_asset` is a generic asset-loading and lifecycle system: [`Asset`] defines a loadable
//! asset type, [`AssetVault`] stores and reference-counts loaded instances of that type
//! behind cheap-to-clone [`Handle`]s, and [`BindableAssetVault`] extends a vault with the
//! ability to bind its assets to a GPU render pass. See [`bindless_textures`] for a concrete
//! example vault implementation. Load textures through [`TextureVault`].

#![allow(ambiguous_glob_reexports)]
#![recursion_limit = "256"]

// the plugin macros generate `::gearbox` paths, which are all in `gearbox_core`
extern crate gearbox_core as gearbox;

use std::path::PathBuf;

use anarchy::{Resource, World};
use magician_vgpu::{SinglePass, VirtualGpu};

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
    fn unload(tracker: &Self::HandleTracker);
}

/// The raw source data used to load an [`Asset`], as passed to [`AssetVault::load`].
///
/// Not every vault is required to support every variant; unsupported variants
/// should be rejected by returning an `Err` from `load`.
/// 
/// Beware when using raw `Binary` and `Content` variants as they will be hashed so
/// large inpust are not suggested unless absolutely necessary.
#[derive(Debug, Clone, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum AssetContent {
    /// Raw, already-decoded binary content (e.g. the bytes of an image file).
    Binary(Box<[u8]>),
    /// Textual content, such as inline source for a text-based asset format.
    Content(String),
    /// A path to the asset's content on the local filesystem.
    LocalPath(PathBuf),
    /// A URL to fetch the asset's content from over the network.
    Url(String)
}

impl AssetContent {
    /// Resolves this content into raw bytes through one uniform async pipeline.
    ///
    /// `Binary`/`Content` resolve immediately with the data they already hold;
    /// `LocalPath`/`Url` perform blocking file/network I/O. Callers should drive
    /// this future off the calling thread (e.g. [`gearbox_core::run_async`])
    /// since the I/O variants block whichever thread polls them.
    pub async fn into_bytes(self) -> anyhow::Result<Box<[u8]>> {
        Ok(match self {
            AssetContent::Binary(bytes) => bytes,
            AssetContent::Content(text) => text.into_bytes().into_boxed_slice(),
            #[cfg(not(target_arch = "wasm32"))]
            AssetContent::LocalPath(path) => std::fs::read(path)?.into_boxed_slice(),
            #[cfg(target_arch = "wasm32")]
            AssetContent::LocalPath(path) => {
                let bytes = fetch_websys_bytes(path.to_str().unwrap()).await;
                if bytes.is_ok() {
                    bytes.unwrap().into_boxed_slice()
                } else {
                    anyhow::bail!("JS Value: {:?}", bytes.unwrap_err())
                }
            },
            // AssetContent::LocalPath(path) => fetch_websys_bytes(path.to_str().unwrap())
            //     .await
            //     .map_err(|error| anyhow::anyhow!("JS error: {:?}", error))?
            //     .into_boxed_slice(),
            #[cfg(not(target_arch = "wasm32"))]
            AssetContent::Url(url) => ureq::get(&url).call()?.body_mut().read_to_vec()?.into_boxed_slice(),
            #[cfg(target_arch = "wasm32")]
            AssetContent::Url(_url) => anyhow::bail!("URL asset loading is not supported on wasm32"),
        })
    }
}

#[cfg(target_arch = "wasm32")]
fn resolve_relative(relative: &str) -> String {
    let location = web_sys::window().unwrap().location();
    let origin = location.origin().unwrap();      // "http://localhost:8080"
    let pathname = location.pathname().unwrap();   // "/test"
    let base = pathname.trim_end_matches('/');     // "/test"
    format!("{origin}{base}/{relative}")           // "http://localhost:8080/test/texture/1.png"
}

#[cfg(target_arch = "wasm32")]
async fn fetch_websys_bytes(relative_path: &str) -> Result<Vec<u8>, wasm_bindgen::JsValue> {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{Request, RequestInit, RequestMode, Response};

    let url = resolve_relative(relative_path);

    let opts = RequestInit::new();
    opts.set_method("GET");
    opts.set_mode(RequestMode::Cors);

    let request = Request::new_with_str_and_init(&url, &opts)?;
    let win = web_sys::window().unwrap();
    let resp_value = JsFuture::from(win.fetch_with_request(&request)).await?;
    let resp: Response = resp_value.dyn_into()?;

    let buf = JsFuture::from(resp.array_buffer()?).await?;
    Ok(js_sys::Uint8Array::new(&buf).to_vec())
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

// these use pollster, the filesystem and a TCP server, none of which exist on wasm32
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn into_bytes_binary_returns_bytes_unchanged() {
        let bytes = pollster::block_on(AssetContent::Binary(Box::new([1, 2, 3])).into_bytes()).unwrap();
        assert_eq!(&*bytes, &[1, 2, 3]);
    }

    #[test]
    fn into_bytes_content_returns_utf8_bytes() {
        let bytes = pollster::block_on(AssetContent::Content("hello".to_string()).into_bytes()).unwrap();
        assert_eq!(&*bytes, b"hello");
    }

    #[test]
    fn into_bytes_local_path_reads_file_contents() {
        let path = std::env::temp_dir().join(format!("gearbox_asset_content_test_{:?}", std::thread::current().id()));
        std::fs::write(&path, b"from disk").unwrap();

        let bytes = pollster::block_on(AssetContent::LocalPath(path.to_string_lossy().into_owned().into()).into_bytes()).unwrap();

        std::fs::remove_file(&path).unwrap();
        assert_eq!(&*bytes, b"from disk");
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

        let bytes = pollster::block_on(AssetContent::Url(format!("http://{addr}/asset")).into_bytes()).unwrap();

        server.join().unwrap();
        assert_eq!(&*bytes, body);
    }
}
