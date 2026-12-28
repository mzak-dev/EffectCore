// How much smoke lies between every cell of a coarse grid and the light.

@group(1) @binding(0) var light_out: texture_storage_3d<rgba16float, write>;

const LIGHT_STEPS: i32 = 48;

@compute @workgroup_size(4, 4, 4)
fn light(@builtin(global_invocation_id) id: vec3u) {
    let cell = id + vec3u(0u, 0u, scene.first_group * 4u);
    let size = vec3f(textureDimensions(light_out));
    let position = scene.box_min.xyz + (vec3f(cell) + 0.5) / size * scene.box_size.xyz;
    let way = cross_box(position, scene.light_direction.xyz).y;
    let step = way / f32(LIGHT_STEPS);
    var depth = 0.0;
    for (var i = 0; i < LIGHT_STEPS; i++) {
        depth += matter_at(position + scene.light_direction.xyz * (f32(i) + 0.5) * step).smoke * step;
    }
    textureStore(light_out, cell, vec4f(depth, 0.0, 0.0, 0.0));
}
