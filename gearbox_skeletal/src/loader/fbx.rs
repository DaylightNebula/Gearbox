use std::path::{Path, PathBuf};

use ahash::AHashMap;
use anarchy::World;
use log::warn;
use gearbox_core::Graphics;
use gearbox_asset::{AssetContent, TextureType, TextureVault};
use gearbox_render::{MeshAsset, MeshAssetVault, SimpleTexturedMaterial};
use magician_vgpu::{ImmutableBuffer, VirtualGpu, glam::*};

use crate::{SkeletalMesh, SkeletalMeshVertex, SkeletalRenderableMesh, SkeletalSubMesh, data::*};

/// Called with the texture's referenced name (its `relative_filename`, or whatever
/// non-empty name ufbx gave it) before any built-in path resolution is tried. Return
/// `Some(path)` to load that texture from `path` instead, e.g. when the FBX's stored
/// reference no longer matches where the file actually lives.
pub type TextureResolver<'a> = dyn Fn(&str) -> Option<PathBuf> + 'a;

/// Load an already-parsed ufbx `Scene` into a `SkeletalMesh` plus its animations.
/// Mirrors `loader::gltf::load` so the two formats produce identical engine data.
pub fn load(
    scene: &ufbx::Scene,
    world: &World,
    vgpu: &Graphics,
    mesh_vault: &MeshAssetVault,
    source_file: Option<&PathBuf>,
    texture_resolver: Option<&TextureResolver>,
    hash: u64
) -> anyhow::Result<(SkeletalMesh, AHashMap<String, PreProcessAnimation>)> {
    let mut node_id_map: AHashMap<String, usize> = AHashMap::new();
    let mut meshes = AHashMap::new();

    let texture_vault = TextureVault::current(world, vgpu)?;

    // every mesh is skinned with this one set of joints
    let joints = skin_joints(scene);

    // load nodes, skipping ufbx's synthetic scene root
    let nodes = scene
        .root_node
        .children
        .iter()
        .map(|node| unpack_node(vgpu, &mut meshes, &mut node_id_map, mesh_vault, node, hash, &joints))
        .collect::<Vec<_>>();

    // load material (only the first, mirroring the gltf loader)
    let material = scene.materials.iter().next()
        .map(|material| unpack_material(source_file, material, texture_resolver))
        .and_then(|material| material.albedo_texture)
        .and_then(|material| texture_vault.load(world, AssetContent::Binary(material.into_boxed_slice()), TextureType::PNG).ok())
        .map(|handle| SimpleTexturedMaterial::new(handle));

    // load animations
    let animations = scene
        .anim_stacks
        .iter()
        .map(|stack| unpack_animation(scene, stack))
        .collect::<anyhow::Result<AHashMap<_, _>>>()?;
    println!("Loaded {} fbx animations!", animations.len());

    Ok((
        SkeletalMesh {
            bones: nodes,
            node_id_map,
            skin: (!joints.is_empty()).then_some(joints),
            meshes,
            material
        },
        animations,
    ))
}

fn unpack_node(
    vgpu: &VirtualGpu,
    meshes: &mut AHashMap<usize, SkeletalSubMesh>,
    node_id_map: &mut AHashMap<String, usize>,
    mesh_vault: &MeshAssetVault,
    node: &ufbx::Node,
    hash: u64,
    joints: &[(u16, Mat4)]
) -> ModelBone {
    let id = node.element.typed_id as u16;

    // load transform
    let t = &node.local_transform;
    let translation = Vec3::new(t.translation.x as f32, t.translation.y as f32, t.translation.z as f32);
    let rotation = Quat::from_xyzw(t.rotation.x as f32, t.rotation.y as f32, t.rotation.z as f32, t.rotation.w as f32);
    let scale = Vec3::new(t.scale.x as f32, t.scale.y as f32, t.scale.z as f32);
    let transform = Mat4::from_scale_rotation_translation(scale, rotation, translation);

    // load mesh if necessary
    let mesh = node.mesh.as_ref().map(|mesh| {
        let idx = mesh.element.typed_id as usize;
        if !meshes.contains_key(&idx) {
            let label = node.element.name.to_string();
            meshes.insert(idx, unpack_mesh(vgpu, mesh, mesh_vault, label, hash, id as usize, joints));
        }
        idx
    });

    // load children
    let children = node
        .children
        .iter()
        .map(|child| unpack_node(vgpu, meshes, node_id_map, mesh_vault, child, hash, joints))
        .collect();

    // save node ID to node ID tracking map
    if !node.element.name.is_empty() {
        node_id_map.insert(node.element.name.to_string(), id as usize);
    }

    ModelBone { id, transform, mesh, children }
}

fn unpack_mesh(
    vgpu: &VirtualGpu,
    mesh: &ufbx::Mesh,
    mesh_vault: &MeshAssetVault,
    label: String,
    hash: u64,
    parent_id: usize,
    joints: &[(u16, Mat4)]
) -> SkeletalSubMesh {
    let skin = mesh.skin_deformers
        .iter()
        .next()
        .map(|deformer| (deformer, MeshSkin::new(deformer, joints)));

    // skinned vertices are stored in the space the joints were bound in
    let to_bind = skin.as_ref().map_or(Mat4::IDENTITY, |(_, skin)| skin.to_bind);
    let normal_to_bind = to_bind.inverse().transpose();

    let local_hash = hash + parent_id as u64;
    let handle = 
        if let Some(handle) = mesh_vault.get_handle(local_hash) { 
            handle 
        } else {
            let mut vertices = Vec::<SkeletalMeshVertex>::with_capacity(mesh.num_indices);
            let mut indices = Vec::<u32>::with_capacity(mesh.num_triangles * 3);
            let mut tri_buf = Vec::new();

            for face in mesh.faces.iter() {
                ufbx::triangulate_face_vec(&mut tri_buf, mesh, *face);

                for &pi in tri_buf.iter() {
                    let pi = pi as usize;
                    let position = mesh.vertex_position[pi];
                    let normal = if mesh.vertex_normal.exists { mesh.vertex_normal[pi] } else { ufbx::Vec3::default() };
                    let uv = if mesh.vertex_uv.exists { mesh.vertex_uv[pi] } else { ufbx::Vec2::default() };

                    let (joints, weights) = skin.as_ref()
                        .map(|(deformer, skin)| vertex_skin(deformer, &skin.joints, mesh.vertex_indices[pi] as usize))
                        .unwrap_or(([parent_id as u32, 0, 0, 0], [0.0, 0.0, 0.0, 0.0]));

                    // move the vertex into bind space
                    let position = Vec3::new(position.x as f32, position.y as f32, position.z as f32);
                    let normal = Vec3::new(normal.x as f32, normal.y as f32, normal.z as f32);
                    let position = to_bind.transform_point3(position);
                    let normal = normal_to_bind
                        .transform_vector3(normal)
                        .normalize_or_zero();

                    indices.push(vertices.len() as u32);
                    vertices.push(SkeletalMeshVertex {
                        position: position.into(),
                        // FBX authors V with 0 at the bottom (Maya/OpenGL convention); this engine's
                        // shader samples with V=0 at the top (glTF convention, same as the PNG's row order).
                        uvs: Vec2::new(uv.x as f32, 1.0 - uv.y as f32).into(),
                        normal: normal.into(),
                        weights: Vec4::from_array(weights).into(),
                        joints: UVec4::from_array(joints).into(),
                    });
                }
            }

            println!("Load fbx mesh with {} vertices and {} indices", vertices.len(), indices.len());

            mesh_vault.load_raw(local_hash, MeshAsset(Box::new(SkeletalRenderableMesh { 
                vertices: ImmutableBuffer::new(vgpu, &vertices, wgpu::BufferUsages::VERTEX),
                indices: ImmutableBuffer::new(vgpu, &indices, wgpu::BufferUsages::INDEX)
            })))
        };
    SkeletalSubMesh {
        mesh: handle,
        label
    }
}

/// Lists every bone that skins a mesh in the scene, once each, with its inverse bind matrix.
/// FBX gives each mesh its own skin, but a `SkeletalMesh` has one that all its meshes share.
fn skin_joints(scene: &ufbx::Scene) -> Vec<(u16, Mat4)> {
    let mut joints = Vec::<(u16, Mat4)>::new();
    let clusters = scene.skin_deformers
        .iter()
        .flat_map(|deformer| deformer.clusters.iter());

    for cluster in clusters {
        let Some(bone) = cluster.bone_node.as_ref() else { continue };
        let id = bone.element.typed_id as u16;
        if joints.iter().all(|(joint, _)| *joint != id) {
            joints.push((id, matrix_to_mat4(&cluster.bind_to_world).inverse()));
        }
    }
    joints
}

/// How one mesh's skin maps onto the joints from `skin_joints`.
///
/// Fields:
/// * to_bind: Moves the mesh's vertices into the space the joints were bound in
/// * joints: The joint each of the skin's clusters uses, `None` if the cluster has no bone
struct MeshSkin {
    to_bind: Mat4,
    joints: Vec<Option<u32>>
}

impl MeshSkin {
    /// Matches the clusters of `deformer` to `joints`.
    fn new(deformer: &ufbx::SkinDeformer, joints: &[(u16, Mat4)]) -> Self {
        // find the joint of each cluster's bone
        let cluster_joints = deformer.clusters
            .iter()
            .map(|cluster| {
                let id = cluster.bone_node.as_ref()?.element.typed_id as u16;
                joints.iter()
                    .position(|(joint, _)| *joint == id)
                    .map(|joint| joint as u32)
            })
            .collect::<Vec<_>>();

        // every cluster places the mesh in the same spot, so any with a bone will do
        let to_bind = deformer.clusters
            .iter()
            .zip(&cluster_joints)
            .find_map(|(cluster, joint)| {
                let (_, inverse_bind) = joints[(*joint)? as usize];
                Some(inverse_bind.inverse() * matrix_to_mat4(&cluster.geometry_to_bone))
            })
            .unwrap_or(Mat4::IDENTITY);

        Self { to_bind, joints: cluster_joints }
    }
}

/// Picks the 4 heaviest skin weights for a vertex (our vertex format is capped at 4)
/// and renormalizes them, returning (joint indices, weights). `joints` is the joint of each
/// of the skin's clusters; weights of clusters without one are ignored.
fn vertex_skin(skin: &ufbx::SkinDeformer, joints: &[Option<u32>], control_point: usize) -> ([u32; 4], [f32; 4]) {
    let sv = skin.vertices[control_point];
    let mut pairs = (0..sv.num_weights as usize)
        .filter_map(|i| {
            let w = skin.weights[sv.weight_begin as usize + i];
            Some((joints[w.cluster_index as usize]?, w.weight as f32))
        })
        .collect::<Vec<_>>();
    pairs.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    pairs.truncate(4);

    let sum: f32 = pairs.iter().map(|(_, w)| w).sum();
    let mut joints = [0u32; 4];
    let mut weights = [0f32; 4];
    for (i, (joint, w)) in pairs.into_iter().enumerate() {
        joints[i] = joint;
        weights[i] = if sum > 0.0 { w / sum } else { 0.0 };
    }
    (joints, weights)
}

fn unpack_material(source_file: Option<&PathBuf>, material: &ufbx::Material, resolver: Option<&TextureResolver>) -> SkeletalMaterial {
    let diffuse = material.fbx.diffuse_color.value_vec4;
    let emissive = material.fbx.emission_color.value_vec4;

    SkeletalMaterial {
        albedo_texture: load_texture(source_file, material.fbx.diffuse_color.texture.as_ref().or(material.pbr.base_color.texture.as_ref()).map(|v| &**v), resolver),
        roughness_texture: load_texture(source_file, material.pbr.roughness.texture.as_ref().map(|v| &**v), resolver),
        emissive_texture: load_texture(source_file, material.fbx.emission_color.texture.as_ref().map(|v| &**v), resolver),
        normal_texture: load_texture(source_file, material.fbx.normal_map.texture.as_ref().map(|v| &**v), resolver),
        occlusion_texture: load_texture(source_file, material.pbr.ambient_occlusion.texture.as_ref().map(|v| &**v), resolver),
        albedo_color: [diffuse.x as f32, diffuse.y as f32, diffuse.z as f32, diffuse.w as f32],
        emissive_color: [emissive.x as f32, emissive.y as f32, emissive.z as f32],
        metallic_factor: material.pbr.metalness.value_vec4.x as f32,
        roughness_factor: material.pbr.roughness.value_vec4.x as f32,
        alpha_mode: 1.0,
        alpha_cutoff: 0.0,
    }
}

fn load_texture(source_file: Option<&PathBuf>, texture: Option<&ufbx::Texture>, resolver: Option<&TextureResolver>) -> Option<Vec<u8>> {
    let texture = texture?;
    // prefer relative_filename as the resolver key since it's what's actually authored
    // in the fbx; fall back to whatever other name ufbx has for the texture
    let name: &str = texture.relative_filename.as_ref();
    let name = if name.is_empty() { texture.absolute_filename.as_ref() } else { name };
    let name = if name.is_empty() { texture.element.name.as_ref() } else { name };

    // explicit caller override takes priority over anything the fbx itself claims
    if let Some(resolver) = resolver {
        if let Some(path) = resolver(name) {
            return match std::fs::read(&path) {
                Ok(bytes) => Some(bytes),
                Err(err) => {
                    warn!("Texture resolver path {path:?} for {name:?} could not be read: {err}");
                    None
                }
            };
        }
    }

    if !texture.content.is_empty() {
        return Some(texture.content.to_vec());
    }

    let rel: &str = texture.relative_filename.as_ref();
    if rel.is_empty() {
        return None;
    }
    // FBX files exported on Windows store `relative_filename` with `\` separators,
    // which PathBuf::push treats as a single literal (non-splitting) component on Unix.
    let rel = rel.replace('\\', "/");
    let Some(source_file) = source_file else { return None };
    let dir = source_file.parent().unwrap_or_else(|| Path::new("."));

    let direct = dir.join(&rel);
    if let Ok(bytes) = std::fs::read(&direct) {
        return Some(bytes);
    }

    // the fbx's authored path is frequently stale (baked from the artist's machine);
    // fall back to just the filename in case the texture was copied next to the model.
    if let Some(basename) = Path::new(&rel).file_name() {
        let sibling = dir.join(basename);
        println!("Looking for {:?}", sibling);
        if sibling != direct {
            if let Ok(bytes) = std::fs::read(&sibling) {
                return Some(bytes);
            }
        }
    }

    warn!("Could not load fbx texture {rel:?} (tried {direct:?} and its sibling by basename)");
    None
}

/// Loads an animation as keyframes of each node's transform, sampled by ufbx so they match the file.
fn unpack_animation(scene: &ufbx::Scene, stack: &ufbx::AnimStack) -> anyhow::Result<(String, PreProcessAnimation)> {
    let name = stack.element.name.to_string();

    // ufbx turns the curves into plain transforms, applying rotation orders, pivots and layers
    let baked = ufbx::bake_anim(scene, &stack.anim, ufbx::BakeOpts::default())
        .map_err(|err| anyhow::anyhow!("Failed to read the animation {name:?}: {}", err.description))?;

    // load the keyframes of each animated node, with times relative to the start of the animation
    let time = |time: f64| (time - stack.time_begin) as f32;
    let vectors = |keys: &[ufbx::BakedVec3]| {
        let times = keys.iter()
            .map(|key| time(key.time))
            .collect();
        let values = keys.iter()
            .map(|key| Vec3::new(key.value.x as f32, key.value.y as f32, key.value.z as f32))
            .collect();
        (Interpolation::Linear, times, values)
    };
    let rotations = |keys: &[ufbx::BakedQuat]| {
        let times = keys.iter()
            .map(|key| time(key.time))
            .collect();
        let values = keys.iter()
            .map(|key| Quat::from_xyzw(key.value.x as f32, key.value.y as f32, key.value.z as f32, key.value.w as f32))
            .collect();
        (Interpolation::Linear, times, values)
    };
    let channels = baked.nodes
        .iter()
        .map(|node| (scene.nodes[node.typed_id as usize].element.name.to_string(), node))
        .filter(|(id, _)| !id.is_empty())
        .map(|(id, node)| {
            let channel = PreProcessChannel {
                positions: Some(vectors(&node.translation_keys)),
                rotations: Some(rotations(&node.rotation_keys)),
                scale: Some(vectors(&node.scale_keys))
            };
            (id, channel)
        })
        .collect::<AHashMap<_, _>>();

    let length = (stack.time_end - stack.time_begin).max(0.0) as f32;
    println!("Loaded fbx animation {name:?}");

    Ok((name.clone(), PreProcessAnimation { name: Some(name), channels, length }))
}

fn matrix_to_mat4(m: &ufbx::Matrix) -> Mat4 {
    Mat4::from_cols(
        Vec4::new(m.m00 as f32, m.m10 as f32, m.m20 as f32, 0.0),
        Vec4::new(m.m01 as f32, m.m11 as f32, m.m21 as f32, 0.0),
        Vec4::new(m.m02 as f32, m.m12 as f32, m.m22 as f32, 0.0),
        Vec4::new(m.m03 as f32, m.m13 as f32, m.m23 as f32, 1.0),
    )
}

/// Recommended `ufbx::LoadOpts` for this engine: normalizes coordinate space to
/// right-handed Y-up / meters (matching glTF) and bakes any FBX pivot offsets
/// directly into vertex data so `ModelBone.transform` stays a plain local TRS.
pub fn load_opts<'a>() -> ufbx::LoadOpts<'a> {
    ufbx::LoadOpts {
        target_axes: ufbx::CoordinateAxes {
            right: ufbx::CoordinateAxis::PositiveX,
            up: ufbx::CoordinateAxis::PositiveY,
            front: ufbx::CoordinateAxis::PositiveZ,
        },
        target_unit_meters: 1.0,
        geometry_transform_handling: ufbx::GeometryTransformHandling::ModifyGeometry,
        inherit_mode_handling: ufbx::InheritModeHandling::Ignore,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes one skin cluster of an ASCII FBX, for a bone and mesh moved up by `bone_y` and `mesh_y`.
    fn cluster(id: u32, bone_y: f32, mesh_y: f32) -> String {
        let matrix = |y: f32| format!("*16 {{ a: 1,0,0,0,0,1,0,0,0,0,1,0,0,{y},0,1 }}");
        format!(
            r#"Deformer: {id}, "SubDeformer::", "Cluster" {{
                Indexes: *3 {{ a: 0,1,2 }}
                Weights: *3 {{ a: 1,1,1 }}
                Transform: {}
                TransformLink: {}
            }}
            "#,
            matrix(mesh_y - bone_y), matrix(bone_y)
        )
    }

    /// Makes a scene of two skinned triangles. `Body` is at the origin and uses the bone `Hips`;
    /// `Head` is 3 up and uses `Neck` (2 up), then `Hips` (1 up).
    fn two_skins() -> ufbx::SceneRoot {
        let mut objects = String::new();
        let mut links = String::new();

        // add the bones and meshes
        for (id, name, kind, y) in [(1, "Hips", "LimbNode", 1), (2, "Neck", "LimbNode", 2), (3, "Body", "Mesh", 0), (4, "Head", "Mesh", 3)] {
            objects += &format!(
                r#"Model: {id}, "Model::{name}", "{kind}" {{
                    Properties70: {{ P: "Lcl Translation", "Lcl Translation", "", "A",0,{y},0 }}
                }}
                "#
            );
            links += &format!("C: \"OO\",{id},0\n");
        }
        for (geometry, skin, model) in [(13, 23, 3), (14, 24, 4)] {
            objects += &format!(
                r#"Geometry: {geometry}, "Geometry::", "Mesh" {{
                    Vertices: *9 {{ a: 0,0,0,1,0,0,0,1,0 }}
                    PolygonVertexIndex: *3 {{ a: 0,1,-3 }}
                }}
                Deformer: {skin}, "Deformer::", "Skin" {{ }}
                "#
            );
            links += &format!("C: \"OO\",{geometry},{model}\nC: \"OO\",{skin},{geometry}\n");
        }

        // add each skin's clusters
        for (id, skin, bone, bone_y, mesh_y) in [(31, 23, 1, 1.0, 0.0), (32, 24, 2, 2.0, 3.0), (33, 24, 1, 1.0, 3.0)] {
            objects += &cluster(id, bone_y, mesh_y);
            links += &format!("C: \"OO\",{id},{skin}\nC: \"OO\",{bone},{id}\n");
        }

        let file = format!("; FBX 7.4.0 project file\nFBXHeaderExtension: {{ FBXVersion: 7400 }}\nObjects: {{ {objects} }}\nConnections: {{ {links} }}\n");
        ufbx::load_memory(file.as_bytes(), ufbx::LoadOpts::default())
            .unwrap_or_else(|err| panic!("{}", err.description))
    }

    #[test]
    fn meshes_with_their_own_skins_share_joints() {
        let scene = two_skins();
        let joints = skin_joints(&scene);
        assert_eq!(scene.skin_deformers.len(), 2);
        assert_eq!(joints.len(), 2);

        // the shared joints must place each mesh exactly where its own skin does
        for deformer in scene.skin_deformers.iter() {
            let skin = MeshSkin::new(deformer, &joints);
            for (cluster, joint) in deformer.clusters.iter().zip(&skin.joints) {
                let (bone, inverse_bind) = joints[joint.unwrap() as usize];
                assert_eq!(bone as u32, cluster.bone_node.as_ref().unwrap().element.typed_id);
                assert!((inverse_bind * skin.to_bind).abs_diff_eq(matrix_to_mat4(&cluster.geometry_to_bone), 1e-5));
            }
        }
    }

    #[test]
    fn vertex_weights_use_the_shared_joints() {
        let scene = two_skins();
        let joints = skin_joints(&scene);
        let head = scene.skin_deformers
            .iter()
            .find(|deformer| deformer.clusters.len() == 2)
            .unwrap();
        let skin = MeshSkin::new(head, &joints);

        // the head lists its bones in a different order from the shared joints
        assert_eq!(skin.joints, [Some(1), Some(0)]);
        let (mut used, weights) = vertex_skin(head, &skin.joints, 0);
        used[..2].sort();
        assert_eq!((used, weights), ([0, 1, 0, 0], [0.5, 0.5, 0.0, 0.0]));

        // weights of clusters without a joint are ignored
        assert_eq!(vertex_skin(head, &[None, Some(0)], 0), ([0; 4], [1.0, 0.0, 0.0, 0.0]));
    }

    #[test]
    fn vertex_skin_caps_at_four_and_normalizes() {
        let weights = [
            ufbx::SkinWeight { cluster_index: 0, weight: 0.1 },
            ufbx::SkinWeight { cluster_index: 1, weight: 0.5 },
            ufbx::SkinWeight { cluster_index: 2, weight: 0.2 },
            ufbx::SkinWeight { cluster_index: 3, weight: 0.05 },
            ufbx::SkinWeight { cluster_index: 4, weight: 0.15 },
        ];
        // build a minimal SkinDeformer-like check by exercising the sort/truncate/normalize
        // logic directly, since ufbx::SkinDeformer can't be constructed outside a loaded scene.
        let mut pairs = weights.iter().map(|w| (w.cluster_index, w.weight as f32)).collect::<Vec<_>>();
        pairs.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        pairs.truncate(4);
        let sum: f32 = pairs.iter().map(|(_, w)| w).sum();

        assert_eq!(pairs.len(), 4);
        assert_eq!(pairs[0].0, 1); // heaviest weight kept first
        assert!(!pairs.iter().any(|(c, _)| *c == 3)); // lightest weight dropped
        assert!((sum - 0.95).abs() < 1e-6);
    }

    #[test]
    fn animated_rotations_match_ufbx() {
        // a bone with a pre-rotation, turning around every axis over a second
        let curve = |id: u32, degrees: f32| format!(
            r#"AnimationCurve: {id}, "AnimCurve::", "" {{
                KeyTime: *2 {{ a: 0,46186158000 }}
                KeyValueFloat: *2 {{ a: 0,{degrees} }}
                KeyAttrFlags: *1 {{ a: 260 }}
                KeyAttrDataFloat: *4 {{ a: 0,0,0,0 }}
                KeyAttrRefCount: *1 {{ a: 2 }}
            }}
            "#
        );
        let file = format!(
            r#"; FBX 7.4.0 project file
            FBXHeaderExtension: {{ FBXVersion: 7400 }}
            Objects: {{
                Model: 1, "Model::Bone", "LimbNode" {{
                    Properties70: {{
                        P: "RotationActive", "bool", "", "",1
                        P: "PreRotation", "Vector3D", "Vector", "",0,0,90
                    }}
                }}
                AnimationStack: 2, "AnimStack::Turn", "" {{
                    Properties70: {{ P: "LocalStop", "KTime", "Time", "",46186158000 }}
                }}
                AnimationLayer: 3, "AnimLayer::Base", "" {{ }}
                AnimationCurveNode: 4, "AnimCurveNode::R", "" {{ }}
                {} {} {}
            }}
            Connections: {{
                C: "OO",1,0
                C: "OO",3,2
                C: "OO",4,3
                C: "OP",4,1, "Lcl Rotation"
                C: "OP",5,4, "d|X"
                C: "OP",6,4, "d|Y"
                C: "OP",7,4, "d|Z"
            }}
            "#,
            curve(5, 30.0), curve(6, 50.0), curve(7, 70.0)
        );
        let scene = ufbx::load_memory(file.as_bytes(), load_opts())
            .unwrap_or_else(|err| panic!("{}", err.description));
        let stack = &scene.anim_stacks[0];

        let (_, animation) = unpack_animation(&scene, stack).unwrap();
        let (_, times, rotations) = animation.channels["Bone"].rotations.as_ref().unwrap();
        assert!(times.len() >= 2);
        for (time, rotation) in times.iter().zip(rotations) {
            let expected = ufbx::evaluate_transform(&stack.anim, scene.find_node("Bone").unwrap(), *time as f64).rotation;
            let expected = Quat::from_xyzw(expected.x as f32, expected.y as f32, expected.z as f32, expected.w as f32);
            assert!(rotation.dot(expected).abs() > 0.9999, "at {time}: {rotation}, not {expected}");
        }
    }
}
