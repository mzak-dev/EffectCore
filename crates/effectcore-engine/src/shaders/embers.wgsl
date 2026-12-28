// Puts the fire together into a few large sources of light.

@group(1) @binding(0) var embers_out: texture_storage_3d<rgba16float, write>;

const SAMPLES: i32 = 5;

@compute @workgroup_size(4, 4, 4)
fn embers(@builtin(global_invocation_id) id: vec3u) {
    let cell = id + vec3u(0u, 0u, scene.first_group * 4u);
    let side = scene.box_size.xyz / vec3f(textureDimensions(embers_out));
    let corner = scene.box_min.xyz + vec3f(cell) * side;
    var sum = vec3f(0.0);
    for (var i = 0; i < SAMPLES * SAMPLES * SAMPLES; i++) {
        let place = vec3f(vec3i(i % SAMPLES, (i / SAMPLES) % SAMPLES, i / (SAMPLES * SAMPLES)));
        let matter = matter_at(corner + (place + 0.5) / f32(SAMPLES) * side);
        // Dense fire hides what glows behind it.
        sum += matter.glow * (1.0 - exp(-matter.all * pow(side.x * side.y * side.z, 1.0 / 3.0)));
    }
    textureStore(embers_out, cell, vec4f(sum / f32(SAMPLES * SAMPLES * SAMPLES), 0.0));
}
