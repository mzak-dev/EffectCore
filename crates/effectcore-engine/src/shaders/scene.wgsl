// Shared by the light and the picture: the box with the smoke and everything the editor can change.

struct Scene {
    camera_position: vec4f,
    // Right and up reach from the middle of the picture to its edges.
    camera_right: vec4f,
    camera_up: vec4f,
    camera_forward: vec4f,
    // Points towards the light.
    light_direction: vec4f,
    box_min: vec4f,
    box_size: vec4f,
    picture_size: vec2f,
    density: f32,
    exposure: f32,
    // The part of the picture or of the light grid this piece of work does.
    first_group: u32,
    fire: f32,
    fire_shift: f32,
    ambient: f32,
    sun: f32,
    sky: f32,
    // Part of the light smoke gives back.
    brightness: f32,
    // Density of the smoke compared with that in the usual box, so that a large cloud is not black.
    thinness: f32,
    has_grass: u32,
    particle_count: u32,
    // How much smaller the world around the effect looks, because the effect is larger than it was simulated.
    magnification: f32,
    // Whether there is nothing behind the effect, and the alpha of the picture tells how much would be seen.
    is_transparent: u32,
    // The part of the view that fills the picture: its middle and half of its size.
    lens: vec4f,
}

@group(0) @binding(0) var<uniform> scene: Scene;
@group(0) @binding(1) var smoke: texture_3d<f32>;
@group(0) @binding(2) var smooth_sampler: sampler;
@group(0) @binding(3) var dust: texture_3d<f32>;

// Light lost per meter in smoke of density 1.
const EXTINCTION: f32 = 9.0;

// Light lost per meter in burning gas without soot.
const FLAME: f32 = 2.5;

struct Matter {
    // Light lost per meter in soot and dust, and in all of the matter.
    smoke: f32,
    all: f32,
    // Light it gives off itself.
    glow: vec3f,
    // Part of the light that soot and dust give back.
    albedo: vec3f,
}

// The color of a glowing body by Planck, for red, green and blue light, with an easier growth of the brightness: the
// true one is far more than a screen can show.
fn glow_of(temperature: f32) -> vec3f {
    let t = max(temperature, 500.0);
    let waves = vec3f(0.610, 0.549, 0.468);
    let light = pow(waves, vec3f(-5.0)) / (exp(vec3f(14388.0) / (waves * t)) - 1.0);
    // Deeper than the true color, as cameras show it.
    let color = pow(light / max(light.r, max(light.g, light.b)), vec3f(1.5));
    return color * 1.6 * pow(t / 2000.0, 4.0) * smoothstep(800.0, 1450.0, t);
}

fn matter_at(position: vec3f) -> Matter {
    let place = (position - scene.box_min.xyz) / scene.box_size.xyz;
    // The top of the box does not cut the smoke off.
    let shown = 1.0 - smoothstep(0.86, 1.0, place.y);
    let cell = textureSampleLevel(smoke, smooth_sampler, place, 0.0);
    let extinction = shown * scene.density * EXTINCTION * scene.thinness;
    let soot = cell.r * extinction;
    let powder = textureSampleLevel(dust, smooth_sampler, place, 0.0);
    let square = min(powder.a * powder.a, 0.97);
    let dirt = 2.0 * square / (1.0 - square) * extinction;
    let smoke = soot + dirt;
    let color = powder.rgb / max(powder.a, 1.0e-4);
    let albedo = (soot * scene.brightness + dirt * color) / max(smoke, 1.0e-6);
    let temperature = cell.g + scene.fire_shift;
    if temperature < 700.0 || scene.fire <= 0.0 {
        return Matter(smoke, smoke, vec3f(0.0), albedo);
    }
    let flame = FLAME * scene.thinness * shown * smoothstep(900.0, 1500.0, temperature);
    return Matter(smoke, smoke + flame, glow_of(temperature) * scene.fire, albedo);
}

// Where a ray enters and leaves the box; it misses when the first number is larger.
fn cross_box(origin: vec3f, direction: vec3f) -> vec2f {
    let inverse = 1.0 / direction;
    let a = (scene.box_min.xyz - origin) * inverse;
    let b = (scene.box_min.xyz + scene.box_size.xyz - origin) * inverse;
    let near = min(a, b);
    let far = max(a, b);
    return vec2f(max(max(near.x, near.y), max(near.z, 0.0)), min(far.x, min(far.y, far.z)));
}
