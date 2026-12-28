/// Compiles the shaders in `src/shaders` to WGSL. Their paths start at that folder, so
/// `crate::common` in a shader is `src/shaders/common.rs`.
fn main() {
    magician_rust::build(
        "src/shaders".into(),
        "shader_out".into(),
        Some("shader_dbg".into())
    );
}
