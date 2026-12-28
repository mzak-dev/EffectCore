struct Globals {
    viewport: vec2<f32>,
    padding: vec2<f32>,
}

struct Clip {
    rect: vec4<f32>,
    radii: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var<storage, read> clips: array<Clip>;
@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var picture_sampler: sampler;

const KIND_QUAD: u32 = 0u;
const KIND_SHADOW: u32 = 1u;
const KIND_OUTLINE: u32 = 2u;
const KIND_IMAGE: u32 = 3u;
const KIND_DOTS: u32 = 4u;
const KIND_GRADIENT: u32 = 5u;

struct Instance {
    @location(0) rect: vec4<f32>,
    @location(1) color: vec4<f32>,
    @location(2) extra: vec4<f32>,
    @location(3) a: vec4<f32>,
    @location(4) b: vec4<f32>,
    @location(5) data: vec4<u32>,
}

struct Varying {
    @builtin(position) position: vec4<f32>,
    @location(0) @interpolate(flat) rect: vec4<f32>,
    @location(1) @interpolate(flat) color: vec4<f32>,
    @location(2) @interpolate(flat) extra: vec4<f32>,
    @location(3) @interpolate(flat) a: vec4<f32>,
    @location(4) @interpolate(flat) b: vec4<f32>,
    @location(5) @interpolate(flat) data: vec4<u32>,
}

@vertex
fn vertex(@builtin(vertex_index) index: u32, instance: Instance) -> Varying {
    let clip = clips[instance.data.x >> 8u].rect;
    var margin = 1.0;
    if (instance.data.x & 0xffu) == KIND_SHADOW {
        margin = instance.a.y * 3.0;
    }
    let corner = vec2(f32(index & 1u), f32(index >> 1u));
    let low = max(instance.rect.xy - margin, clip.xy - 1.0);
    let high = max(min(instance.rect.xy + instance.rect.zw + margin, clip.xy + clip.zw + 1.0), low);
    let place = mix(low, high, corner) / globals.viewport;
    var out: Varying;
    out.position = vec4(place.x * 2.0 - 1.0, 1.0 - place.y * 2.0, 0.0, 1.0);
    out.rect = instance.rect;
    out.color = instance.color;
    out.extra = instance.extra;
    out.a = instance.a;
    out.b = instance.b;
    out.data = instance.data;
    return out;
}

/// Distance to the edge of a rounded rectangle centered at zero, negative inside.
fn rounded_distance(position: vec2<f32>, half_size: vec2<f32>, radius: f32) -> f32 {
    let corner = abs(position) - half_size + radius;
    return length(max(corner, vec2(0.0))) + min(max(corner.x, corner.y), 0.0) - radius;
}

/// Picks the radius of the nearest corner; order is top-left, top-right, bottom-right, bottom-left.
fn corner_radius(position: vec2<f32>, radii: vec4<f32>) -> f32 {
    if position.y < 0.0 {
        return select(radii.x, radii.y, position.x > 0.0);
    }
    return select(radii.w, radii.z, position.x > 0.0);
}

fn quad(in: Varying) -> vec4<f32> {
    let half_size = in.rect.zw * 0.5;
    let position = in.position.xy - in.rect.xy - half_size;
    let limit = min(half_size.x, half_size.y);
    let radius = min(corner_radius(position, in.a), limit);
    let outer = saturate(0.5 - rounded_distance(position, half_size, radius));
    // Border widths are top, right, bottom, left.
    let widths = in.b;
    if all(widths == vec4(0.0)) {
        return in.color * outer;
    }
    let low = -half_size + widths.wx;
    let high = half_size - widths.yz;
    let center = (low + high) * 0.5;
    let inner_half = max((high - low) * 0.5, vec2(0.0));
    let beside = select(widths.w, widths.y, position.x > 0.0);
    let above = select(widths.x, widths.z, position.y > 0.0);
    let inner_radius = max(radius - max(beside, above), 0.0);
    let inner = min(saturate(0.5 - rounded_distance(position - center, inner_half, inner_radius)), outer);
    return in.color * inner + in.extra * (outer - inner);
}

/// Colors along a line through the center. The line is so long that the corners get the colors of its ends, as in CSS.
fn gradient(in: Varying) -> vec4<f32> {
    let half_size = in.rect.zw * 0.5;
    let position = in.position.xy - in.rect.xy - half_size;
    let radius = min(corner_radius(position, in.a), min(half_size.x, half_size.y));
    let direction = in.b.xy;
    let half_length = max(dot(abs(direction), half_size), 0.5);
    let along = clamp(0.5 + 0.5 * dot(position, direction) / half_length, 0.0, 1.0);
    let is_outside = along < in.b.z || (along >= in.b.w && in.b.w < 1.0);
    let share = saturate((along - in.b.z) / max(in.b.w - in.b.z, 0.0001));
    let color = mix(in.color, in.extra, share);
    return select(color, vec4(0.0), is_outside) * saturate(0.5 - rounded_distance(position, half_size, radius));
}

fn error_function(x: vec2<f32>) -> vec2<f32> {
    let s = sign(x);
    let a = abs(x);
    var r = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    r = r * r;
    return s - s / (r * r);
}

/// Blurred rounded rectangle after Evan Wallace, "Fast Rounded Rectangle Shadows" (CC0).
fn shadow(in: Varying) -> vec4<f32> {
    let half_size = in.rect.zw * 0.5;
    let position = in.position.xy - in.rect.xy - half_size;
    let radius = min(in.a.x, min(half_size.x, half_size.y));
    let sigma = max(in.a.y, 0.25);
    let low = position.y - half_size.y;
    let high = position.y + half_size.y;
    let start = clamp(-3.0 * sigma, low, high);
    let end = clamp(3.0 * sigma, low, high);
    let width = (end - start) / 4.0;
    var y = start + width * 0.5;
    var value = 0.0;
    for (var i = 0; i < 4; i++) {
        let delta = min(half_size.y - radius - abs(position.y - y), 0.0);
        let curved = half_size.x - radius + sqrt(max(0.0, radius * radius - delta * delta));
        let integral = 0.5 + 0.5 * error_function((position.x + vec2(-curved, curved)) * (0.70710678 / sigma));
        let gaussian = exp(-(y * y) / (2.0 * sigma * sigma)) / (2.50662827 * sigma);
        value += (integral.y - integral.x) * gaussian * width;
        y += width;
    }
    return in.color * saturate(value);
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4<f32> {
    let pixel = in.position.xy;
    let clip = clips[in.data.x >> 8u];
    let clip_half = clip.rect.zw * 0.5;
    let clip_position = pixel - clip.rect.xy - clip_half;
    let clip_radius = min(corner_radius(clip_position, clip.radii), min(clip_half.x, clip_half.y));
    let visible = saturate(0.5 - rounded_distance(clip_position, clip_half, clip_radius));
    var color = vec4(0.0);
    switch in.data.x & 0xffu {
        case KIND_QUAD: {
            color = quad(in);
        }
        case KIND_GRADIENT: {
            color = gradient(in);
        }
        case KIND_SHADOW: {
            color = shadow(in);
        }
        case KIND_OUTLINE: {
            let position = (pixel - in.a.xy) * in.a.z;
            let coverage = outline_coverage(position, in.extra, 1.0 / in.a.z, in.data.z, in.data.w);
            // `a.w` lifts partial coverage to make thin stems of small text heavier.
            color = in.color * saturate(coverage + in.a.w * coverage * (1.0 - coverage));
        }
        case KIND_IMAGE: {
            let half_size = in.rect.zw * 0.5;
            let edge = rounded_distance(pixel - in.rect.xy - half_size, half_size, in.a.x);
            let uv = (pixel - in.rect.xy) / in.rect.zw;
            let across = vec2(1.0 / in.rect.z, 0.0);
            let down = vec2(0.0, 1.0 / in.rect.w);
            let sampled = textureSampleGrad(picture, picture_sampler, uv, across, down);
            color = sampled * in.color.a * saturate(0.5 - edge);
        }
        case KIND_DOTS: {
            let cell = fract((pixel - in.a.xy) / in.a.z + 0.5) - 0.5;
            let inside = saturate(0.5 + in.a.w - length(cell) * in.a.z);
            let half_size = in.rect.zw * 0.5;
            let edge = saturate(0.5 - rounded_distance(pixel - in.rect.xy - half_size, half_size, 0.0));
            color = in.color * inside * edge;
        }
        default: {}
    }
    return color * visible;
}
