// How much light of the fire arrives in every cell of a coarse grid.

@group(1) @binding(0) var fire_out: texture_storage_3d<rgba16float, write>;
@group(1) @binding(1) var embers: texture_3d<f32>;

const PI: f32 = 3.14159265;
const SMOKE_STEPS: i32 = 4;

@compute @workgroup_size(4, 4, 4)
fn firelight(@builtin(global_invocation_id) id: vec3u) {
    let cell = id + vec3u(0u, 0u, scene.first_group * 4u);
    let position = scene.box_min.xyz + (vec3f(cell) + 0.5) / vec3f(textureDimensions(fire_out)) * scene.box_size.xyz;
    let count = vec3i(textureDimensions(embers));
    let side = scene.box_size.xyz / vec3f(count);
    let area = pow(side.x * side.y * side.z, 2.0 / 3.0);
    var sum = vec3f(0.0);
    for (var i = 0; i < count.x * count.y * count.z; i++) {
        let ember = vec3i(i % count.x, (i / count.x) % count.y, i / (count.x * count.y));
        let glow = textureLoad(embers, ember, 0).rgb;
        if glow.r < 0.002 {
            continue;
        }
        let way = scene.box_min.xyz + (vec3f(ember) + 0.5) * side - position;
        let square = dot(way, way);
        var smoke = 0.0;
        for (var step = 0; step < SMOKE_STEPS; step++) {
            smoke += matter_at(position + way * (f32(step) + 0.5) / f32(SMOKE_STEPS)).smoke;
        }
        // Light that is scattered on the way still arrives, so only a part of the smoke counts.
        let kept = exp(-0.35 * smoke * sqrt(square) / f32(SMOKE_STEPS));
        // The part of all directions the source takes up.
        sum += glow * kept * area / (4.0 * PI * square + area);
    }
    textureStore(fire_out, cell, vec4f(sum, 0.0));
}
