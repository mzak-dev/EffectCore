// Marches a ray through the smoke for every pixel and turns the light into a color for the screen.

@group(1) @binding(1) var<storage, read_write> pixels: array<u32>;

const STEPS: f32 = 256.0;
// The canvas of the editor, #16181c, as light.
const BACKDROP: vec3f = vec3f(0.0080, 0.0091, 0.0116);
// Far away behind the grass.
const HAZE: vec3f = vec3f(0.36, 0.43, 0.5);

// Henyey-Greenstein: how much light turns by an angle.
fn phase(cosine: f32, forward: f32) -> f32 {
    let square = forward * forward;
    return (1.0 - square) / (4.0 * PI * pow(1.0 + square - 2.0 * forward * cosine, 1.5));
}

// Light that was scattered several times has lost less and has forgotten its direction. Every round stands for one
// more turn (Wrenninge et al., "Oz: The Great and Volumetric").
fn sunlight(depth: f32, cosine: f32) -> vec3f {
    var light = 0.0;
    var strength = 1.0;
    for (var i = 0; i < 4; i++) {
        let both = mix(phase(cosine, 0.6 * strength), phase(cosine, -0.25 * strength), 0.35);
        light += strength * both * exp(-depth * strength);
        strength *= 0.45;
    }
    return SUN * scene.sun * light;
}

// Spreads evenly over neighboring pixels, so that steps of the ray show as fine grain instead of rings.
fn grain(pixel: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2f(0.06711056, 0.00583715))));
}

fn line(coordinate: f32, spacing: f32, width: f32, blur: f32) -> f32 {
    let distance = abs(fract(coordinate / spacing - 0.5) - 0.5) * spacing;
    // Lines thinner than a pixel get fainter instead of broken.
    let shown = max(width, blur);
    return (1.0 - smoothstep(shown - blur, shown + blur, distance)) * min(width / blur, 1.0);
}

// Smooth noise between 0 and 1.
fn patches(p: vec2f) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let t = f * f * (3.0 - 2.0 * f);
    let corner = vec4f(cell.x, cell.x + 1.0, cell.x, cell.x + 1.0) * 127.1 + vec4f(cell.y, cell.y, cell.y + 1.0, cell.y + 1.0) * 311.7;
    let values = fract(sin(corner) * 43758.547);
    return mix(mix(values.x, values.y, t.x), mix(values.z, values.w, t.x), t.y);
}

fn grass(position: vec2f, pixel: f32) -> vec3f {
    // Bumps smaller than a pixel would only flicker.
    let fine = mix(patches(position * 9.0), 0.5, smoothstep(0.03, 0.12, pixel));
    let coarse = patches(position * 0.7) * 0.6 + patches(position * 2.3 + 17.0) * 0.4;
    let color = mix(vec3f(0.052, 0.062, 0.022), vec3f(0.115, 0.098, 0.05), smoothstep(0.35, 0.75, coarse));
    return color * (0.65 + 0.7 * fine);
}

fn ground(origin: vec3f, direction: vec3f, distance: f32) -> vec3f {
    let position = origin + direction * distance;
    let pixel = distance * 2.0 * length(scene.camera_up.xyz) / scene.picture_size.y;

    // The place where the light has left the smoke knows how much of it was in the way.
    let box = cross_box(position, scene.light_direction.xyz);
    var shadow = 1.0;
    if box.x < box.y {
        shadow = exp(-depth_to_light(position + scene.light_direction.xyz * box.x));
    }
    let sun = SUN * scene.sun * max(scene.light_direction.y, 0.0) / PI * shadow;
    // Outside of the box the light of the fire fades like that of a lamp in its middle.
    let half = scene.box_size.xz * 0.5;
    let nearest = clamp(position.xz, -half * 0.95, half * 0.95);
    let square = scene.thinness * scene.thinness;
    let far = 1.0 + dot(nearest, nearest) * square;
    let out = position.xz - nearest;
    let near_floor = scene.box_size.y * 0.0125;
    let fire = firelight_at(vec3f(nearest.x, near_floor, nearest.y)) * far / (far + dot(out, out) * 2.0 * square);
    let arriving = sun + SKY * scene.sky + fire * 4.0;
    if scene.has_grass != 0u {
        let size = scene.magnification;
        let haze = smoothstep(60.0, 400.0, distance * size);
        return mix(grass(position.xz * size, pixel * size) * arriving, HAZE * scene.sun, haze);
    }

    let blur = vec2f(pixel) * (1.0 + abs(direction.xz) / max(-direction.y, 0.02));
    // The lines get farther apart in a larger box: 0.5, 1, 2 or more meters.
    let spacing = 0.5 * exp2(max(round(log2(1.0 / scene.thinness)), 0.0));
    let width = 0.008 * spacing;
    let fine = max(line(position.x, spacing, width, blur.x), line(position.z, spacing, width, blur.y));
    let wide = spacing * 5.0;
    let coarse = max(line(position.x, wide, width * 2.0, blur.x), line(position.z, wide, width * 2.0, blur.y));
    let albedo = 0.018 + 0.05 * fine + 0.09 * coarse;
    let fade = exp(-dot(position.xz, position.xz) * 0.012 * square);
    return mix(BACKDROP, albedo * arriving, fade);
}

// Filmic curve by Krzysztof Narkowicz, fitted to ACES.
fn tone_map(color: vec3f) -> vec3f {
    return saturate(color * (2.51 * color + 0.03) / (color * (2.43 * color + 0.59) + 0.14));
}

fn encode_srgb(color: vec3f) -> vec3f {
    let bright = 1.055 * pow(max(color, vec3f(0.0031308)), vec3f(1.0 / 2.4)) - 0.055;
    return select(bright, color * 12.92, color <= vec3f(0.0031308));
}

@compute @workgroup_size(8, 8)
fn picture(@builtin(global_invocation_id) id: vec3u) {
    let pixel = id.xy + vec2u(0u, scene.first_group * 8u);
    let size = vec2u(scene.picture_size);
    if pixel.x >= size.x || pixel.y >= size.y {
        return;
    }
    let across = (vec2f(pixel) + 0.5) / scene.picture_size * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0);
    let place = scene.lens.xy + across * scene.lens.z;
    let origin = scene.camera_position.xyz;
    let direction = normalize(
        scene.camera_forward.xyz + scene.camera_right.xyz * place.x + scene.camera_up.xyz * place.y
    );
    let noise = grain(vec2f(pixel));

    var background = select(BACKDROP, HAZE * scene.sun, scene.has_grass != 0u);
    var end = 1.0e6;
    if scene.is_transparent != 0u {
        background = vec3f(0.0);
    } else if direction.y < -0.0001 {
        end = -origin.y / direction.y;
        background = ground(origin, direction, end);
    }

    var light = vec3f(0.0);
    var clear = 1.0;
    let box = cross_box(origin, direction);
    let last = min(box.y, end);
    let step = length(scene.box_size.xyz) / STEPS;
    let cosine = dot(direction, scene.light_direction.xyz);
    for (var t = box.x + noise * step; t < last; t += step) {
        let position = origin + direction * t;
        let matter = matter_at(position);
        if matter.all > 0.001 {
            let height = saturate((position.y - scene.box_min.y) / scene.box_size.y);
            let received = sunlight(depth_to_light(position), cosine) + SKY * scene.sky * mix(0.08, 0.24, height) + firelight_at(position);
            // Beer-Lambert over the whole step, so that the result does not depend on its length.
            let kept = exp(-matter.all * step);
            let source = received * matter.albedo * matter.smoke / matter.all + matter.glow;
            light += clear * source * (1.0 - kept);
            clear *= kept;
            if clear < 0.005 {
                clear = 0.0;
                break;
            }
        }
    }

    var seen = light + clear * background;
    if scene.particle_count > 0u {
        var shown = 1.0;
        if scene.is_transparent != 0u {
            // What flies out of the picture is not cut off at its edge.
            let edge = min(vec2f(pixel) + 0.5, scene.picture_size - vec2f(pixel) - 0.5) / scene.picture_size;
            shown = smoothstep(0.005, 0.06, min(edge.x, edge.y));
        }
        // The smoke in front of the particles is already taken into account.
        let at = 4u * (pixel.y * size.x + pixel.x);
        let color = vec3f(
            f32(atomicLoad(&splats[at])),
            f32(atomicLoad(&splats[at + 1u])),
            f32(atomicLoad(&splats[at + 2u])),
        ) * SPLAT_STEP * shown;
        let cover = f32(atomicLoad(&splats[at + 3u])) * SPLAT_STEP * shown;
        seen = seen * (1.0 - min(cover, 1.0)) + color / max(cover, 1.0);
        clear *= 1.0 - min(cover, 1.0);
    }
    if scene.is_transparent != 0u {
        // Fire is brighter than what it covers, so it needs more alpha than that to keep its light.
        let bright = tone_map(seen * scene.exposure);
        let alpha = max(1.0 - clear, max(bright.r, max(bright.g, bright.b)));
        let straight = encode_srgb(tone_map(seen * scene.exposure / max(alpha, 1.0e-4)));
        pixels[pixel.y * size.x + pixel.x] = pack4x8unorm(vec4f(straight, alpha));
        return;
    }
    let color = encode_srgb(tone_map(seen * scene.exposure));
    // Half a step of grain hides the steps of 8 bits.
    let dithered = saturate(color + (noise - 0.5) / 255.0);
    pixels[pixel.y * size.x + pixel.x] = pack4x8unorm(vec4f(dithered, 1.0));
}
