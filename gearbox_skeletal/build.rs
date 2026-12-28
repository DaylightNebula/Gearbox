/// Compiles the shaders in `src/shaders` to WGSL.
fn main() {
    magician_rust::build(
        "src/shaders".into(),
        "shader_out".into(),
        Some("shader_dbg".into())
    );
}
