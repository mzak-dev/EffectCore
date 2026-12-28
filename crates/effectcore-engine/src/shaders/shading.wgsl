// Shared by the smoke and the particles: how much light arrives at a place.

@group(1) @binding(0) var light_grid: texture_3d<f32>;
@group(1) @binding(2) var fire_grid: texture_3d<f32>;
@group(1) @binding(3) var<storage, read_write> splats: array<atomic<u32>>;

const PI: f32 = 3.14159265;
const SUN: vec3f = vec3f(1.0, 0.93, 0.82) * 9.0;
const SKY: vec3f = vec3f(0.42, 0.5, 0.64) * 0.75;
// One step of a number in `splats`.
const SPLAT_STEP: f32 = 1.0 / 1024.0;

fn depth_to_light(position: vec3f) -> f32 {
    let place = (position - scene.box_min.xyz) / scene.box_size.xyz;
    return textureSampleLevel(light_grid, smooth_sampler, place, 0.0).r;
}

fn firelight_at(position: vec3f) -> vec3f {
    let place = (position - scene.box_min.xyz) / scene.box_size.xyz;
    return textureSampleLevel(fire_grid, smooth_sampler, place, 0.0).rgb;
}
