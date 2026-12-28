// Smoke and fire on a staggered grid. Velocities lie on the lower faces of the cells, everything else in the middle.
// All sides are open except for the floor. Lengths are in meters, times in seconds, temperatures in kelvins.

struct Emitter {
    // w: 1 for a box, 0 for a ball, 2 for a ring.
    position: vec4f,
    // w: strength.
    half_size: vec4f,
    // Amount, scale, speed, spread.
    noise: vec4f,
    // Smoke, temperature, fuel, lift.
    output: vec4f,
    // Speed along x and z, how uneven the speed is, dust.
    motion: vec4f,
    // Color of the dust.
    color: vec4f,
}

// Dust behind something that flies.
struct Trail {
    // w: radius.
    start: vec4f,
    // w: dust per second.
    end: vec4f,
    color: vec4f,
}

struct Frame {
    origin: vec4f,
    size: vec3u,
    emitter_count: u32,
    force_count: u32,
    burns: u32,
    trail_count: u32,
    has_dust: u32,
    cell: f32,
    step: f32,
    time: f32,
    ambient: f32,
    buoyancy: f32,
    vorticity: f32,
    cooling: f32,
    dissipation: f32,
    ignition: f32,
    burn_rate: f32,
    burn_heat: f32,
    oxygen_need: f32,
    soot_yield: f32,
    expansion: f32,
    dust_weight: f32,
    dust_fall: f32,
    // Color of the dust on the floor, and how much of it fast air lifts per second.
    ground: vec4f,
    ground_threshold: f32,
    dust_fade: f32,
        // Speed along x of all the air. Every velocity in the fields is relative to it.
    wind: f32,
    padding: f32,
    // Strength, scale, speed.
    forces: array<vec4f, 4>,
    emitters: array<Emitter, 8>,
    trails: array<Trail, 48>,
}

struct Piece {
    // First cell along z.
    first: u32,
    // Which half of the cells, like the colors of a chess board.
    parity: u32,
    // How much of the second picture there is when two are mixed.
    share: f32,
    padding: u32,
    // Cells along each side of the level of the pressure solver.
    size: vec4u,
}

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<uniform> piece: Piece;
@group(0) @binding(2) var smooth_sampler: sampler;

// Every kernel uses some of these.
@group(1) @binding(0) var field_a: texture_3d<f32>;
@group(1) @binding(1) var field_b: texture_3d<f32>;
@group(1) @binding(2) var field_c: texture_3d<f32>;
@group(1) @binding(3) var result: texture_storage_3d<rgba16float, write>;
@group(1) @binding(4) var<storage, read_write> cells_a: array<f32>;
@group(1) @binding(5) var<storage, read_write> cells_b: array<f32>;
@group(1) @binding(6) var<storage, read_write> cells_c: array<f32>;
@group(1) @binding(7) var<storage, read_write> cells_d: array<f32>;
@group(1) @binding(8) var<storage, read_write> largest: array<atomic<u32>, 4>;
@group(1) @binding(9) var field_d: texture_3d<f32>;

const GRAVITY: f32 = 9.81;
const FASTEST: f32 = 300.0;
const HOTTEST: f32 = 6000.0;

fn place_of(id: vec3u) -> vec3u {
    return id + vec3u(0u, 0u, piece.first);
}

fn index(p: vec3i, n: vec3i) -> u32 {
    return u32(p.x + n.x * (p.y + n.y * p.z));
}

// ---------------------------------------------------------------- noise

fn hash(p: vec3i) -> vec3f {
    // PCG3D by Mark Jarzynski and Marc Olano.
    var v = bitcast<vec3u>(p) * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v ^= v >> vec3u(16u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return vec3f(v >> vec3u(8u)) / 16777216.0;
}

// Three independent smooth noises between -1 and 1.
fn noise(p: vec3f) -> vec3f {
    let cell = vec3i(floor(p));
    let f = p - floor(p);
    let t = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    var sum = vec3f(0.0);
    for (var i = 0; i < 8; i++) {
        let corner = vec3i(i & 1, (i >> 1u) & 1, (i >> 2u) & 1);
        let weight = mix(1.0 - t, t, vec3f(corner));
        sum += hash(cell + corner) * weight.x * weight.y * weight.z;
    }
    return sum * 2.0 - 1.0;
}

// Moves the noise along with time without a visible wind: two layers go opposite ways.
fn changing_noise(p: vec3f, shift: f32) -> vec3f {
    let way = vec3f(0.31, 0.83, 0.47) * shift;
    // Turned in two ways, so that the squares of the noise do not show and do not line up with the grid.
    let a = mat3x3f(0.36, 0.48, -0.8, -0.8, 0.6, 0.0, 0.48, 0.64, 0.6) * p;
    let b = mat3x3f(0.6, 0.0, 0.8, 0.64, 0.6, -0.48, -0.48, 0.8, 0.36) * p;
    return (noise(a + way) + noise(b * 1.03 + 31.7 - way)) * 0.6;
}

fn swirls(p: vec3f, shift: f32) -> vec3f {
    let e = 0.1;
    let x = changing_noise(p + vec3f(e, 0.0, 0.0), shift) - changing_noise(p - vec3f(e, 0.0, 0.0), shift);
    let y = changing_noise(p + vec3f(0.0, e, 0.0), shift) - changing_noise(p - vec3f(0.0, e, 0.0), shift);
    let z = changing_noise(p + vec3f(0.0, 0.0, e), shift) - changing_noise(p - vec3f(0.0, 0.0, e), shift);
    return vec3f(y.z - z.y, z.x - x.z, x.y - y.x) / (2.0 * e);
}

// 0 in the middle, 1 at the open sides, where everything calms down so that no box shows.
fn edge(p: vec3f) -> f32 {
    let q = abs(p.xz / vec2f(frame.size.xz) - 0.5) + 0.5;
    return smoothstep(0.88, 1.0, max(q.x, q.y));
}

// ---------------------------------------------------------------- emitters

// 1 inside of an emitter, 0 outside, smooth over about two cells.
fn inside(emitter: Emitter, position: vec3f) -> f32 {
    let p = position - emitter.position.xyz;
    let half_size = max(emitter.half_size.xyz, vec3f(0.01));
    var distance: f32;
    if emitter.position.w > 1.5 {
        distance = length(vec2f(length(p.xz) - half_size.x, p.y)) - half_size.y;
    } else if emitter.position.w > 0.5 {
        let q = abs(p) - half_size;
        distance = length(max(q, vec3f(0.0))) + min(max(q.x, max(q.y, q.z)), 0.0);
    } else {
        distance = (length(p / half_size) - 1.0) * min(half_size.x, min(half_size.y, half_size.z));
    }
    // The noise is slow, and it cannot reach this far.
    if abs(distance) > 1.8 * emitter.noise.x + frame.cell {
        return select(0.0, emitter.half_size.w, distance < 0.0);
    }
    if emitter.noise.x > 0.0 {
        let shift = frame.time * emitter.noise.z;
        let coarse = changing_noise(position * emitter.noise.y, shift).x;
        let fine = changing_noise(position * emitter.noise.y * 2.3 + 7.0, shift * 1.7).y;
        distance += (coarse + 0.5 * fine) * emitter.noise.x;
    }
    return smoothstep(frame.cell, -frame.cell, distance) * emitter.half_size.w;
}

// ---------------------------------------------------------------- pictures

// The rows of a picture on their way into a texture have to be this long.
fn picture_index(p: vec3u) -> u32 {
    let row = (frame.size.x + 63u) / 64u * 64u;
    return p.x + row * (p.y + frame.size.y * p.z);
}

// Soot and temperature as two halves of a number, and the dust with its color in 8 bits each. The temperature is far
// below what would make the number invalid. The root gives thin dust finer steps. field_a: matter; field_d: dust.
@compute @workgroup_size(4, 4, 4)
fn pack(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= frame.size) {
        return;
    }
    let packed = pack2x16float(textureLoad(field_a, cell, 0).xy);
    cells_a[picture_index(cell)] = bitcast<f32>(packed);
    if frame.has_dust != 0u {
        let dust = textureLoad(field_d, cell, 0);
        let root = sqrt(dust.w / (dust.w + 2.0));
        cells_b[picture_index(cell)] = bitcast<f32>(pack4x8unorm(vec4f(dust.rgb / max(dust.w, 1.0e-6), 1.0) * root));
    }
}

// Lets one picture go over into another one. field_a, field_b: soot and temperature; field_c, field_d: dust.
@compute @workgroup_size(4, 4, 4)
fn mix_pictures(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= frame.size) {
        return;
    }
    let a = textureLoad(field_a, cell, 0).xy;
    let b = textureLoad(field_b, cell, 0).xy;
    // The light of a fire grows with the fourth power, so this keeps its brightness.
    let heat = mix(pow(a.y * 0.001, 4.0), pow(b.y * 0.001, 4.0), piece.share);
    let packed = pack2x16float(vec2f(mix(a.x, b.x, piece.share), pow(heat, 0.25) * 1000.0));
    cells_a[picture_index(cell)] = bitcast<f32>(packed);
    if frame.has_dust != 0u {
        let dust = mix(textureLoad(field_c, cell, 0), textureLoad(field_d, cell, 0), piece.share);
        cells_b[picture_index(cell)] = bitcast<f32>(pack4x8unorm(dust));
    }
}

// ---------------------------------------------------------------- moving with the air

// All positions here are in cells.
fn velocity_at(field: texture_3d<f32>, p: vec3f) -> vec3f {
    let scale = 1.0 / vec3f(frame.size + 1u);
    return vec3f(
        textureSampleLevel(field, smooth_sampler, (p + vec3f(0.5, 0.0, 0.0)) * scale, 0.0).x,
        textureSampleLevel(field, smooth_sampler, (p + vec3f(0.0, 0.5, 0.0)) * scale, 0.0).y,
        textureSampleLevel(field, smooth_sampler, (p + vec3f(0.0, 0.0, 0.5)) * scale, 0.0).z,
    );
}

// Where the air at `p` was some time ago, or will be when the time is negative.
fn trace(p: vec3f, time: f32) -> vec3f {
    let factor = time / frame.cell;
    let wind = vec3f(frame.wind, 0.0, 0.0);
    let middle = p - 0.5 * factor * (velocity_at(field_a, p) + wind);
    var there = p - factor * (velocity_at(field_a, middle) + wind);
    // Air does not come out of the floor.
    there.y = max(there.y, 0.0);
    return there;
}

fn face_of(axis: u32) -> vec3f {
    var offset = vec3f(0.5);
    offset[axis] = 0.0;
    return offset;
}

@compute @workgroup_size(4, 4, 4)
fn start_velocity(@builtin(global_invocation_id) id: vec3u) {
    textureStore(result, place_of(id), vec4f(0.0));
}

@compute @workgroup_size(4, 4, 4)
fn start_matter(@builtin(global_invocation_id) id: vec3u) {
    textureStore(result, place_of(id), fresh_air());
}

@compute @workgroup_size(4, 4, 4)
fn move_velocity(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell > frame.size) {
        return;
    }
    var moved = vec3f(0.0);
    for (var axis = 0u; axis < 3u; axis++) {
        moved[axis] = velocity_at(field_a, trace(vec3f(cell) + face_of(axis), frame.step))[axis];
    }
    textureStore(result, cell, vec4f(moved, 0.0));
}

// The error of going there and back again tells how much was smeared (MacCormack; Selle et al.).
@compute @workgroup_size(4, 4, 4)
fn correct_velocity(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell > frame.size) {
        return;
    }
    let once = textureLoad(field_b, cell, 0).xyz;
    let old = textureLoad(field_a, cell, 0).xyz;
    var corrected = once;
    for (var axis = 0u; axis < 3u; axis++) {
        let place = vec3f(cell) + face_of(axis);
        let back = velocity_at(field_b, trace(place, -frame.step))[axis];
        let value = once[axis] + 0.5 * (old[axis] - back);
        // Beyond the values it came from there is only overshooting.
        let from_place = trace(place, frame.step) - face_of(axis);
        let base = clamp(vec3i(floor(from_place)), vec3i(0), vec3i(frame.size) - 1);
        var low = 1.0e9;
        var high = -1.0e9;
        for (var i = 0; i < 8; i++) {
            let near = textureLoad(field_a, base + vec3i(i & 1, (i >> 1u) & 1, (i >> 2u) & 1), 0)[axis];
            low = min(low, near);
            high = max(high, near);
        }
        if value >= low && value <= high {
            corrected[axis] = value;
        }
    }
    textureStore(result, cell, vec4f(corrected, 0.0));
}

// Soot, temperature, fuel, oxygen.
fn fresh_air() -> vec4f {
    return vec4f(0.0, frame.ambient, 0.0, 1.0);
}

fn is_outside(p: vec3f) -> bool {
    return any(p.xz < vec2f(0.0)) || any(p > vec3f(frame.size));
}

fn matter_at(field: texture_3d<f32>, p: vec3f) -> vec4f {
    if is_outside(p) {
        return fresh_air();
    }
    return textureSampleLevel(field, smooth_sampler, p / vec3f(frame.size), 0.0);
}

@compute @workgroup_size(4, 4, 4)
fn move_matter(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= frame.size) {
        return;
    }
    let from_place = trace(vec3f(cell) + 0.5, frame.step);
    textureStore(result, cell, matter_at(field_b, from_place));
}

@compute @workgroup_size(4, 4, 4)
fn correct_matter(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= frame.size) {
        return;
    }
    let place = vec3f(cell) + 0.5;
    let once = textureLoad(field_c, cell, 0);
    let from_place = trace(place, frame.step);
    if is_outside(from_place) {
        textureStore(result, cell, once);
        return;
    }
    let back = matter_at(field_c, trace(place, -frame.step));
    let value = once + 0.5 * (textureLoad(field_b, cell, 0) - back);
    let last = vec3i(frame.size) - 1;
    let base = vec3i(floor(from_place - 0.5));
    var low = vec4f(1.0e9);
    var high = vec4f(-1.0e9);
    for (var i = 0; i < 8; i++) {
        let corner = clamp(base + vec3i(i & 1, (i >> 1u) & 1, (i >> 2u) & 1), vec3i(0), last);
        let near = textureLoad(field_b, corner, 0);
        low = min(low, near);
        high = max(high, near);
    }
    let is_possible = (value >= low) & (value <= high);
    textureStore(result, cell, select(once, value, is_possible));
}

// ---------------------------------------------------------------- dust

// Red, green and blue light the dust gives back, times its amount, and the amount.
fn dust_at(field: texture_3d<f32>, p: vec3f) -> vec4f {
    if is_outside(p) {
        return vec4f(0.0);
    }
    return textureSampleLevel(field, smooth_sampler, p / vec3f(frame.size), 0.0);
}

// Dust sinks through the air, so it comes from higher up than the air.
fn trace_dust(p: vec3f, time: f32) -> vec3f {
    return trace(p, time) + vec3f(0.0, frame.dust_fall * time / frame.cell, 0.0);
}

// field_a: velocity; field_b: dust.
@compute @workgroup_size(4, 4, 4)
fn move_dust(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= frame.size) {
        return;
    }
    textureStore(result, cell, dust_at(field_b, trace_dust(vec3f(cell) + 0.5, frame.step)));
}

fn distance_to_line(p: vec3f, a: vec3f, b: vec3f) -> f32 {
    let way = b - a;
    let share = saturate(dot(p - a, way) / max(dot(way, way), 1.0e-9));
    return length(p - a - way * share);
}

// The same correction as for the rest of the matter, and then what comes and goes. field_c: moved dust.
@compute @workgroup_size(4, 4, 4)
fn correct_dust(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= frame.size) {
        return;
    }
    let dt = frame.step;
    let place = vec3f(cell) + 0.5;
    var dust = textureLoad(field_c, cell, 0);
    let from_place = trace_dust(place, dt);
    if !is_outside(from_place) {
        let back = dust_at(field_c, trace_dust(place, -dt));
        let value = dust + 0.5 * (textureLoad(field_b, cell, 0) - back);
        let last = vec3i(frame.size) - 1;
        let base = vec3i(floor(from_place - 0.5));
        var low = vec4f(1.0e9);
        var high = vec4f(-1.0e9);
        for (var i = 0; i < 8; i++) {
            let corner = clamp(base + vec3i(i & 1, (i >> 1u) & 1, (i >> 2u) & 1), vec3i(0), last);
            let near = textureLoad(field_b, corner, 0);
            low = min(low, near);
            high = max(high, near);
        }
        // All or nothing, so that the color stays the same.
        if all(value >= low) && all(value <= high) {
            dust = value;
        }
    }
    dust = max(dust, vec4f(0.0));

    let position = frame.origin.xyz + place * frame.cell;
    for (var i = 0u; i < frame.emitter_count; i++) {
        let emitter = frame.emitters[i];
        if emitter.motion.w > 0.0 {
            dust += vec4f(emitter.color.rgb, 1.0) * emitter.motion.w * inside(emitter, position) * dt;
        }
    }
    for (var i = 0u; i < frame.trail_count; i++) {
        let trail = frame.trails[i];
        let radius = max(trail.start.w, frame.cell);
        let distance = distance_to_line(position, trail.start.xyz, trail.end.xyz);
        dust += vec4f(trail.color.rgb, 1.0) * trail.end.w * smoothstep(radius, 0.0, distance) * dt;
    }
    if cell.y < 2u && frame.ground.w > 0.0 {
        let speed = length(velocity_at(field_a, place).xz);
        let patches = 0.6 + 0.8 * changing_noise(position * 0.13 / frame.cell, 0.0).x;
        let lifted = smoothstep(frame.ground_threshold, frame.ground_threshold * 2.0 + 0.1, speed);
        dust += vec4f(frame.ground.rgb, 1.0) * frame.ground.w * lifted * max(patches, 0.0) * dt;
    }
    let top = smoothstep(0.75, 1.0, place.y / f32(frame.size.y));
    dust *= exp(-(frame.dust_fade + 8.0 * max(edge(place), top)) * dt);
    dust *= min(1.0, 60.0 / max(dust.w, 1.0e-6));
    textureStore(result, cell, dust);
}

// ---------------------------------------------------------------- what happens inside of a cell

// field_a: matter; cells_a: how fast the gas expands; cells_b: volume per mass, 1 for the air around.
@compute @workgroup_size(4, 4, 4)
fn react(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= frame.size) {
        return;
    }
    let dt = frame.step;
    let position = frame.origin.xyz + (vec3f(cell) + 0.5) * frame.cell;
    let old = textureLoad(field_a, cell, 0);
    var soot = max(old.x, 0.0);
    var temperature = clamp(old.y, frame.ambient, HOTTEST);
    var fuel = max(old.z, 0.0);
    var oxygen = clamp(old.w, 0.0, 1.0);
    let before = temperature;

    for (var i = 0u; i < frame.emitter_count; i++) {
        let emitter = frame.emitters[i];
        let amount = inside(emitter, position);
        if amount > 0.0 {
            soot += emitter.output.x * amount * dt;
            fuel += emitter.output.z * amount * dt;
            let heated = mix(temperature, emitter.output.y, 1.0 - exp(-20.0 * amount * dt));
            temperature = max(temperature, heated);
        }
    }

    if frame.burns != 0u {
        let heat = smoothstep(frame.ignition, frame.ignition * 1.35, temperature);
        let wanted = fuel * (1.0 - exp(-frame.burn_rate * heat * dt));
        let possible = oxygen / max(frame.oxygen_need, 1.0e-4);
        let burned = min(wanted, possible);
        // Hot fuel without oxygen falls apart into soot.
        let charred = (wanted - burned) * 0.25;
        fuel -= burned + charred;
        oxygen = max(oxygen - burned * frame.oxygen_need, 0.0);
        temperature += burned * frame.burn_heat;
        // Without enough oxygen fuel turns into soot; with oxygen, hot soot burns away.
        let starved = 1.0 - smoothstep(0.1, 0.8, oxygen);
        soot += frame.soot_yield * (burned * mix(0.25, 1.0, starved) + charred);
        let cleared = soot * (1.0 - exp(-6.0 * smoothstep(1300.0, 1900.0, temperature) * oxygen * dt));
        soot -= cleared;
    }

    // Glowing gas loses heat with the fourth power of its temperature, which has an exact solution. Below that,
    // the air around takes the rest away.
    let glow = frame.cooling / (1500.0 * 1500.0 * 1500.0);
    let cooled = pow(pow(temperature, -3.0) + 3.0 * glow * dt, -1.0 / 3.0);
    temperature = mix(frame.ambient, max(cooled, frame.ambient), exp(-0.35 * frame.cooling * dt));
    temperature = min(temperature, HOTTEST);
    // Smoke thins out on its way through the top, but nothing holds it up there.
    let top = smoothstep(0.75, 1.0, (f32(cell.y) + 0.5) / f32(frame.size.y));
    let edge = max(edge(vec3f(cell) + 0.5), top);
    soot *= exp(-(frame.dissipation + 8.0 * edge) * dt);
    temperature = mix(temperature, frame.ambient, 1.0 - exp(-4.0 * edge * dt));

    textureStore(result, cell, vec4f(min(soot, 60.0), temperature, min(fuel, 60.0), oxygen));
    let at = index(vec3i(cell), vec3i(frame.size));
    // At the same pressure a gas needs as much more room as it gets hotter.
    cells_a[at] = clamp(log(temperature / before) / dt * frame.expansion, -200.0, 200.0);
    cells_b[at] = temperature / frame.ambient;
}

// ---------------------------------------------------------------- forces

@compute @workgroup_size(4, 4, 4)
fn curl(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= frame.size) {
        return;
    }
    let p = vec3f(cell) + 0.5;
    let x = velocity_at(field_a, p + vec3f(1.0, 0.0, 0.0)) - velocity_at(field_a, p - vec3f(1.0, 0.0, 0.0));
    let y = velocity_at(field_a, p + vec3f(0.0, 1.0, 0.0)) - velocity_at(field_a, p - vec3f(0.0, 1.0, 0.0));
    let z = velocity_at(field_a, p + vec3f(0.0, 0.0, 1.0)) - velocity_at(field_a, p - vec3f(0.0, 0.0, 1.0));
    let turn = vec3f(y.z - z.y, z.x - x.z, x.y - y.x) / (2.0 * frame.cell);
    textureStore(result, cell, vec4f(turn, length(turn)));
}

fn curl_at(p: vec3f) -> vec4f {
    return textureSampleLevel(field_c, smooth_sampler, p / vec3f(frame.size), 0.0);
}

// The acceleration at a place in cells. field_b: matter; field_c: curl; field_d: dust.
fn acceleration(p: vec3f) -> vec3f {
    let position = frame.origin.xyz + p * frame.cell;
    let matter = textureSampleLevel(field_b, smooth_sampler, p / vec3f(frame.size), 0.0);
    var dust = 0.0;
    if frame.has_dust != 0u {
        dust = textureSampleLevel(field_d, smooth_sampler, p / vec3f(frame.size), 0.0).w;
    }
    let hot = max(matter.y / frame.ambient - 1.0, 0.0);
    // Soot is a little heavier than air.
    var sum = vec3f(0.0, GRAVITY * (hot * frame.buoyancy - 0.012 * (matter.x + frame.dust_weight * dust)), 0.0);
    if frame.vorticity > 0.0 {
        let slope = vec3f(
            curl_at(p + vec3f(1.0, 0.0, 0.0)).w - curl_at(p - vec3f(1.0, 0.0, 0.0)).w,
            curl_at(p + vec3f(0.0, 1.0, 0.0)).w - curl_at(p - vec3f(0.0, 1.0, 0.0)).w,
            curl_at(p + vec3f(0.0, 0.0, 1.0)).w - curl_at(p - vec3f(0.0, 0.0, 1.0)).w,
        );
        let towards = slope / (length(slope) + 1.0e-3);
        sum += cross(towards, curl_at(p).xyz) * frame.vorticity * frame.cell * 10.0;
    }
    // Only smoke and hot gas are stirred, so that the air around stays calm.
    let share = saturate((matter.x + dust) * 2.0 + hot * 2.0 + matter.z);
    if share > 0.0 {
        for (var i = 0u; i < frame.force_count; i++) {
            let force = frame.forces[i];
            sum += swirls(position * force.y, frame.time * force.z) * force.x * share;
        }
    }
    return sum * (1.0 - edge(p));
}

@compute @workgroup_size(4, 4, 4)
fn push(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell > frame.size) {
        return;
    }
    var velocity = textureLoad(field_a, cell, 0).xyz;
    for (var axis = 0u; axis < 3u; axis++) {
        let p = vec3f(cell) + face_of(axis);
        velocity[axis] = (velocity[axis] + acceleration(p)[axis] * frame.step) * exp(-3.0 * edge(p) * frame.step);
        let position = frame.origin.xyz + p * frame.cell;
        for (var i = 0u; i < frame.emitter_count; i++) {
            let emitter = frame.emitters[i];
            let amount = inside(emitter, position);
            if amount > 0.0 {
                let offset = position - emitter.position.xyz;
                let away = offset / max(length(emitter.half_size.xyz), 0.01);
                var wanted = vec3f(emitter.motion.x, emitter.output.w, emitter.motion.y) + away * emitter.noise.w * 1.7;
                if emitter.motion.z > 0.0 {
                    // Fingers: some directions are much faster than others.
                    let way = offset / max(length(offset), 1.0e-4);
                    let finger = changing_noise(way * 2.7 + f32(i) * 5.3, 0.0).x;
                    wanted *= max(1.0 + emitter.motion.z * 1.7 * finger, 0.0);
                }
                velocity[axis] = mix(velocity[axis], wanted[axis], 1.0 - exp(-20.0 * amount * frame.step));
            }
        }
    }
    velocity = clamp(velocity, vec3f(-FASTEST), vec3f(FASTEST));
    if cell.y == 0u {
        velocity.y = 0.0;
    }
    textureStore(result, cell, vec4f(velocity, 0.0));
}

// ---------------------------------------------------------------- pressure

// field_a: velocity; cells_a: expansion; cells_b: what the pressure has to make up for.
@compute @workgroup_size(4, 4, 4)
fn divergence(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= frame.size) {
        return;
    }
    let low = textureLoad(field_a, cell, 0).xyz;
    let high = vec3f(
        textureLoad(field_a, cell + vec3u(1u, 0u, 0u), 0).x,
        textureLoad(field_a, cell + vec3u(0u, 1u, 0u), 0).y,
        textureLoad(field_a, cell + vec3u(0u, 0u, 1u), 0).z,
    );
    let spread = high - low;
    let at = index(vec3i(cell), vec3i(frame.size));
    cells_b[at] = (spread.x + spread.y + spread.z) / frame.cell - cells_a[at];
}

struct Neighbors {
    // Pressure of the neighbors times how easily gas flows to them, and the sum of the latter.
    sum: f32,
    weight: f32,
}

// Adds the neighbor with the index `at`. The pressure is 0 on the open faces, half a cell away from the middle, which
// stays the same place on every level.
fn add_neighbor(all: ptr<function, Neighbors>, own: f32, is_open: bool, at: u32) {
    if is_open {
        (*all).weight += 2.0 * own;
        return;
    }
    let flow = 0.5 * (own + cells_c[at]);
    (*all).sum += flow * cells_a[at];
    (*all).weight += flow;
}

// cells_a: pressure; cells_c: volume per mass.
fn neighbors(p: vec3i, n: vec3i) -> Neighbors {
    let at = index(p, n);
    let row = u32(n.x);
    let layer = row * u32(n.y);
    let last = n - 1;
    let own = cells_c[at];
    var all = Neighbors(0.0, 0.0);
    // Written out, because a loop over the sides takes much longer.
    add_neighbor(&all, own, p.x == 0, at - 1u);
    add_neighbor(&all, own, p.x == last.x, at + 1u);
    if p.y > 0 {
        add_neighbor(&all, own, false, at - row);
    }
    add_neighbor(&all, own, p.y == last.y, at + row);
    add_neighbor(&all, own, p.z == 0, at - layer);
    add_neighbor(&all, own, p.z == last.z, at + layer);
    return all;
}

fn level_cell() -> f32 {
    return frame.cell * f32(frame.size.x) / f32(piece.size.x);
}

// Gauss-Seidel on every other cell, so that no cell reads one that changes at the same time. cells_b: right side.
@compute @workgroup_size(4, 4, 4)
fn smooth_pressure(@builtin(global_invocation_id) id: vec3u) {
    var cell = place_of(id);
    cell.x = cell.x * 2u + ((cell.y + cell.z + piece.parity) & 1u);
    if any(cell >= piece.size.xyz) {
        return;
    }
    let p = vec3i(cell);
    let n = vec3i(piece.size.xyz);
    let h = level_cell();
    let around = neighbors(p, n);
    let at = index(p, n);
    cells_a[at] = (around.sum - cells_b[at] * h * h) / around.weight;
}

// The plain method the fast one is compared with. cells_d: the new pressure.
@compute @workgroup_size(4, 4, 4)
fn jacobi(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= piece.size.xyz) {
        return;
    }
    let p = vec3i(cell);
    let n = vec3i(piece.size.xyz);
    let h = level_cell();
    let around = neighbors(p, n);
    let at = index(p, n);
    cells_d[at] = (around.sum - cells_b[at] * h * h) / around.weight;
}

// What is still wrong with the pressure, into cells_d.
@compute @workgroup_size(4, 4, 4)
fn remainder(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= piece.size.xyz) {
        return;
    }
    let p = vec3i(cell);
    let n = vec3i(piece.size.xyz);
    let h = level_cell();
    let around = neighbors(p, n);
    let at = index(p, n);
    cells_d[at] = cells_b[at] - (around.sum - around.weight * cells_a[at]) / (h * h);
}

// Averages cells_a into the next coarser level cells_b, whose size is in the piece.
@compute @workgroup_size(4, 4, 4)
fn coarsen(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= piece.size.xyz) {
        return;
    }
    let p = vec3i(cell) * 2;
    let n = vec3i(piece.size.xyz) * 2;
    var sum = 0.0;
    for (var i = 0; i < 8; i++) {
        sum += cells_a[index(p + vec3i(i & 1, (i >> 1u) & 1, (i >> 2u) & 1), n)];
    }
    cells_b[index(vec3i(cell), vec3i(piece.size.xyz))] = sum / 8.0;
}

// The coarse pressure cells_b, going on beyond the edge so that it is 0 on open faces and flat at the floor.
fn coarse_pressure(p: vec3i, n: vec3i) -> f32 {
    let inner = clamp(p, vec3i(0), n - 1);
    var value = cells_b[index(inner, n)];
    if p.x != inner.x { value = -value; }
    if p.y > inner.y { value = -value; }
    if p.z != inner.z { value = -value; }
    return value;
}

// Adds the pressure of the next coarser level to cells_a.
@compute @workgroup_size(4, 4, 4)
fn refine(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell >= piece.size.xyz) {
        return;
    }
    let p = vec3i(cell);
    let n = vec3i(piece.size.xyz);
    let base = p / 2;
    let way = (p & vec3i(1)) * 2 - 1;
    var sum = 0.0;
    for (var i = 0; i < 8; i++) {
        let far = vec3i(i & 1, (i >> 1u) & 1, (i >> 2u) & 1);
        let weight = mix(vec3f(0.75), vec3f(0.25), vec3f(far));
        sum += coarse_pressure(base + far * way, n / 2) * weight.x * weight.y * weight.z;
    }
    cells_a[index(p, n)] += sum;
}

// field_a: velocity; cells_a: pressure; cells_c: volume per mass.
@compute @workgroup_size(4, 4, 4)
fn project(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if any(cell > frame.size) {
        return;
    }
    let n = vec3i(frame.size);
    var velocity = vec3f(0.0);
    for (var axis = 0u; axis < 3u; axis++) {
        // Beyond the last cell the velocity of the last one goes on.
        var p = min(vec3i(cell), n - 1);
        p[axis] = i32(cell[axis]);
        var value = textureLoad(field_a, p, 0)[axis];
        var before = p;
        before[axis] -= 1;
        if p[axis] == 0 {
            let at = index(p, n);
            value -= cells_c[at] * 2.0 * cells_a[at] / frame.cell;
        } else if p[axis] == n[axis] {
            let at = index(before, n);
            value += cells_c[at] * 2.0 * cells_a[at] / frame.cell;
        } else {
            let a = index(before, n);
            let b = index(p, n);
            value -= 0.5 * (cells_c[a] + cells_c[b]) * (cells_a[b] - cells_a[a]) / frame.cell;
        }
        velocity[axis] = value;
    }
    if cell.y == 0u {
        velocity.y = 0.0;
    }
    textureStore(result, cell, vec4f(velocity, 0.0));
}

// The fastest speed in centimeters per second, which decides about the length of the next steps.
@compute @workgroup_size(4, 4, 4)
fn find_fastest(@builtin(global_invocation_id) id: vec3u) {
    let cell = place_of(id);
    if all(cell < frame.size) {
        let velocity = abs(textureLoad(field_a, cell, 0).xyz);
        atomicMax(&largest[0], u32(max(velocity.x, max(velocity.y, velocity.z)) * 100.0));
    }
}
