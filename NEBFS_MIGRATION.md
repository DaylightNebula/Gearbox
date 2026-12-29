# nebfs migration

Runtime file operations that don't go through `nebfs` yet. Mark a row `[x]` once it is switched.
Line numbers are from commit `b10f6ff`.

| Done | Location | Operation | Used for | Needed to switch |
|:---:|---|---|---|---|
| [x] | `gearbox_core/src/frames.rs:54` | `std::fs::create_dir_all` | Screenshot parent folder | `mkdirs()`; `gearbox_core` doesn't depend on `nebfs` yet |
| [x] | `gearbox_core/src/frames.rs:56` | `image::save_buffer` | Writing the screenshot PNG | Encode to memory, then `write()` |
| [ ] | `gearbox_skeletal/src/loader/gltf.rs:383` | `std::fs::read` | External glTF textures | `read()` |
| [ ] | `gearbox_skeletal/src/loader/gltf.rs:414` | `std::fs::read` | External glTF `.bin` buffers | `read()` |
| [ ] | `gearbox_skeletal/src/loader/fbx.rs:235` | `std::fs::read` | Texture path from a caller's `TextureResolver` | `read()`; the resolver returns a `PathBuf` |
| [ ] | `gearbox_skeletal/src/loader/fbx.rs:260` | `std::fs::read` | Texture at the FBX's relative path | `read()` |
| [ ] | `gearbox_skeletal/src/loader/fbx.rs:270` | `std::fs::read` | Fallback: same filename beside the model | `read()` |
| [ ] | `gearbox_asset/src/lib.rs:134` | Browser `fetch` via `fetch_websys_bytes` | All `File` assets on wasm32 | `read()` through the `nebfs` web backend |

Tests are excluded on purpose: they only run locally, so using `std::fs` directly is fine.
