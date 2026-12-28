// Draws sparks and clods as short strokes on top of the picture, dimmed by the smoke in front of them.

struct Particle {
    // w: radius.
    start: vec4f,
    // w: temperature.
    end: vec4f,
    // w: differs from one to the next.
    color: vec4f,
    // How torn it is, and the two angles by which it has turned.
    look: vec4f,
}

@group(1) @binding(1) var<storage, read_write> particles: array<Particle>;

const SMOKE_STEPS: i32 = 32;
// Pixels a stroke may reach from its middle, so that one right in front of the camera does not take forever.
const FARTHEST: f32 = 160.0;

fn chance(at: vec2f) -> f32 {
    return fract(sin(dot(at, vec2f(127.1, 311.7))) * 43758.547);
}

// How far the edge of a torn piece is from its middle, with straight sides between uneven corners.
fn torn_edge(angle: f32, seed: f32) -> f32 {
    let corners = 7.0;
    let place = fract(angle / (2.0 * PI) + 1.0) * corners;
    let corner = floor(place);
    let near = 0.25 + 0.75 * chance(vec2f(corner, seed));
    let far = 0.25 + 0.75 * chance(vec2f((corner + 1.0) % corners, seed));
    let between = 2.0 * PI / corners;
    let past = (place - corner) * between;
    return near * far * sin(between) / (near * sin(past) + far * sin(between - past));
}

struct Projected {
    pixel: vec2f,
    depth: f32,
}

fn project(position: vec3f) -> Projected {
    let way = position - scene.camera_position.xyz;
    let depth = dot(way, scene.camera_forward.xyz);
    let right = scene.camera_right.xyz;
    let up = scene.camera_up.xyz;
    let place = vec2f(dot(way, right) / dot(right, right), dot(way, up) / dot(up, up)) / max(depth, 1.0e-4);
    let across = (place - scene.lens.xy) / scene.lens.z;
    return Projected((across * vec2f(0.5, -0.5) + 0.5) * scene.picture_size, depth);
}

// Share of the light that gets from a place to the camera.
fn clear_to(position: vec3f) -> f32 {
    let origin = scene.camera_position.xyz;
    let way = position - origin;
    let distance = length(way);
    let direction = way / distance;
    let box = cross_box(origin, direction);
    let last = min(box.y, distance);
    if box.x >= last {
        return 1.0;
    }
    let step = (last - box.x) / f32(SMOKE_STEPS);
    var depth = 0.0;
    for (var i = 0; i < SMOKE_STEPS; i++) {
        depth += matter_at(origin + direction * (box.x + (f32(i) + 0.5) * step)).all * step;
    }
    return exp(-depth);
}

fn is_in_box(position: vec3f) -> bool {
    let place = position - scene.box_min.xyz;
    return all(place >= vec3f(0.0)) && all(place <= scene.box_size.xyz);
}

@compute @workgroup_size(64)
fn splat(@builtin(global_invocation_id) id: vec3u) {
    // The work is split along y.
    let at = id.x + (id.y + scene.first_group) * 64u;
    if at >= scene.particle_count {
        return;
    }
    let particle = particles[at];
    let a = project(particle.start.xyz);
    let b = project(particle.end.xyz);
    let is_torn = particle.look.x > 0.5;
    if min(a.depth, b.depth) < 0.05 {
        return;
    }
    let position = (particle.start.xyz + particle.end.xyz) * 0.5;
    let pixels_per_meter = scene.picture_size.y * 0.5 / (length(scene.camera_up.xyz) * scene.lens.z * b.depth);
    let true_radius = particle.start.w * pixels_per_meter;
    // Something thinner than a pixel gets fainter instead of broken.
    let radius = max(true_radius, 0.7);
    let stroke = length(b.pixel - a.pixel);
    let hot = particle.end.w + scene.fire_shift;
    let is_glowing = particle.end.w > 700.0 && !is_torn;
    // What moves is smeared over a longer way.
    var cover = min(true_radius / radius, 1.0);
    if !is_glowing && !is_torn {
        cover *= clamp(2.0 * radius / (stroke + radius), 0.25, 1.0);
    }
    cover *= clear_to(position);
    if cover < 0.004 {
        return;
    }

    var received = vec3f(0.0);
    var shadow = 1.0;
    if !is_glowing {
        if is_in_box(position) {
            shadow = exp(-depth_to_light(position));
            received = firelight_at(position);
        }
        received += SKY * scene.sky * 0.5;
    }
    let sun = SUN * scene.sun * shadow / PI;
    let glow = glow_of(hot) * scene.fire * 2.5;

    let size = scene.picture_size;
    let middle = (a.pixel + b.pixel) * 0.5;
    let reach = min(vec2f(FARTHEST), abs(b.pixel - a.pixel) * 0.5 + radius * 1.4 + 1.0);
    let low = clamp(floor(middle - reach), vec2f(0.0), size);
    let high = clamp(ceil(middle + reach), vec2f(0.0), size);
    // The outline of a torn piece is seen in spite of its speed.
    let way = (b.pixel - a.pixel) * select(1.0, 0.25, is_torn);
    let from_start = (b.pixel - a.pixel - way) * 0.5 + a.pixel;
    let turn = particle.color.w * 6.283;
    let turned = vec2f(cos(particle.look.y), sin(particle.look.y));
    // Seen from its side it is thin.
    let side = cos(particle.look.z);
    let width = max(abs(side), 0.22);
    for (var y = u32(low.y); y < u32(high.y); y++) {
        for (var x = u32(low.x); x < u32(high.x); x++) {
            let pixel = vec2f(f32(x), f32(y)) + 0.5 - from_start;
            let share = saturate(dot(pixel, way) / max(dot(way, way), 1.0e-6));
            let offset = pixel - way * share;
            var distance = length(offset);
            let sheet = vec2f(dot(offset, turned) * 0.75, dot(offset, vec2f(-turned.y, turned.x)) / width);
            var edge = radius;
            if is_torn {
                distance = length(sheet);
                edge *= torn_edge(atan2(sheet.y, sheet.x), particle.color.w);
            } else if !is_glowing && radius > 1.5 {
                // Clods are not round.
                let angle = atan2(offset.y, offset.x) + turn;
                edge *= 1.0 + 0.16 * sin(3.0 * angle + turn) + 0.1 * sin(5.0 * angle + 2.0 * turn);
            }
            let amount = cover * saturate(edge - distance + 0.5);
            if amount < 0.002 {
                continue;
            }
            var color = glow;
            if is_torn {
                // A flat sheet flashes when it turns to the sun, and its thin places stay hot for longer.
                let across = normalize(scene.camera_right.xyz) * turned.x - normalize(scene.camera_up.xyz) * turned.y;
                let slope = sin(particle.look.z);
                let normal = normalize(across * slope - scene.camera_forward.xyz * width);
                let bent = 0.8 + 0.4 * chance(floor(sheet / max(radius, 1.0) * 2.5) + particle.color.w);
                let place = sheet / max(radius, 1.0);
                let uneven = 0.5 + 0.5 * sin(4.0 * place.x + 9.0 * particle.color.w) * sin(3.3 * place.y + turn);
                let rim = saturate(distance / max(edge, 1.0));
                color = bent * particle.color.rgb * (sun * (0.15 + max(dot(normal, scene.light_direction.xyz), 0.0)) + received)
                    + glow_of(hot * (0.55 + 0.35 * uneven + 0.25 * rim * rim)) * scene.fire * 1.5;
            } else if !is_glowing {
                let flat = offset / max(edge, 1.0);
                let normal = normalize(scene.camera_right.xyz) * flat.x - normalize(scene.camera_up.xyz) * flat.y
                    - scene.camera_forward.xyz * sqrt(max(1.0 - dot(flat, flat), 0.0));
                // The bumps of a clod lie in their own shadows.
                color = 0.45 * particle.color.rgb * (sun * max(dot(normal, scene.light_direction.xyz), 0.0) + received);
            }
            let index = 4u * (y * u32(size.x) + x);
            for (var channel = 0u; channel < 3u; channel++) {
                atomicAdd(&splats[index + channel], u32(min(color[channel], 60.0) * amount / SPLAT_STEP));
            }
            atomicAdd(&splats[index + 3u], u32(amount / SPLAT_STEP));
        }
    }
}
