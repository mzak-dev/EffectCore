// Coverage of shapes made of quadratic curves.
//
// WGSL port of the reference pixel shader for the Slug algorithm, which is
// made available under the MIT License. Copyright 2017, by Eric Lengyel.
// https://github.com/EricLengyel/Slug
//
// Changes from the reference: data comes from storage buffers instead of
// textures and the pixel size is passed in instead of using derivatives.

@group(0) @binding(2) var<storage, read> points: array<vec2<f32>>;
@group(0) @binding(3) var<storage, read> bands: array<u32>;

const NEARLY_LINEAR: f32 = 1.0 / 65536.0;

/// Which roots of a curve count, in bits 0 and 8, from the signs of the control points.
fn root_code(y1: f32, y2: f32, y3: f32) -> u32 {
    let i1 = bitcast<u32>(y1) >> 31u;
    let i2 = bitcast<u32>(y2) >> 30u;
    let i3 = bitcast<u32>(y3) >> 29u;
    var shift = (i2 & 2u) | (i1 & ~2u);
    shift = (i3 & 4u) | (shift & ~4u);
    return (0x2e74u >> shift) & 0x0101u;
}

/// Where the curve crosses the axis `v = 0`, as positions along `u`.
fn crossings(u: vec3<f32>, v: vec3<f32>) -> vec2<f32> {
    let au = u.x - u.y * 2.0 + u.z;
    let av = v.x - v.y * 2.0 + v.z;
    let bu = u.x - u.y;
    let bv = v.x - v.y;
    var t: vec2<f32>;
    if abs(av) < NEARLY_LINEAR {
        t = vec2(v.x * 0.5 / bv);
    } else {
        let d = sqrt(max(bv * bv - av * v.x, 0.0));
        t = vec2(bv - d, bv + d) / av;
    }
    return (au * t - bu * 2.0) * t + u.x;
}

/// Signed coverage and its weight from the curves of one band, along the axis `along`.
fn band_coverage(band: u32, position: vec2<f32>, pixels_per_unit: f32, vertical: bool) -> vec2<f32> {
    let first = bands[band];
    let count = bands[band + 1u];
    var coverage = 0.0;
    var weight = 0.0;
    for (var i = 0u; i < count; i++) {
        let curve = bands[first + i];
        let p1 = points[curve] - position;
        let p2 = points[curve + 1u] - position;
        let p3 = points[curve + 2u] - position;
        var u = vec3(p1.x, p2.x, p3.x);
        var v = vec3(p1.y, p2.y, p3.y);
        if vertical {
            let swap = u;
            u = v;
            v = swap;
        }
        // Curves are sorted by their far edge, so the rest cannot reach this pixel either.
        if max(max(u.x, u.y), u.z) * pixels_per_unit < -0.5 {
            break;
        }
        let code = root_code(v.x, v.y, v.z);
        if code != 0u {
            let r = crossings(u, v) * pixels_per_unit;
            if (code & 1u) != 0u {
                coverage += saturate(r.x + 0.5);
                weight = max(weight, saturate(1.0 - abs(r.x) * 2.0));
            }
            if code > 1u {
                coverage -= saturate(r.y + 0.5);
                weight = max(weight, saturate(1.0 - abs(r.y) * 2.0));
            }
        }
    }
    return vec2(coverage, weight);
}

/// Part of the pixel at `position` covered by an outline; `bounds` is its box as origin and size.
fn outline_coverage(position: vec2<f32>, bounds: vec4<f32>, pixels_per_unit: f32, base: u32, counts: u32) -> f32 {
    let horizontal = counts & 0xffu;
    let vertical = (counts >> 8u) & 0xffu;
    let place = (position - bounds.xy) / bounds.zw;
    let row = u32(clamp(place.y * f32(horizontal), 0.0, f32(horizontal - 1u)));
    let column = u32(clamp(place.x * f32(vertical), 0.0, f32(vertical - 1u)));
    let x = band_coverage(base + row * 2u, position, pixels_per_unit, false);
    var y = band_coverage(base + (horizontal + column) * 2u, position, pixels_per_unit, true);
    y.x = -y.x;
    let combined = abs(x.x * x.y + y.x * y.y) / max(x.y + y.y, NEARLY_LINEAR);
    let coverage = max(combined, min(abs(x.x), abs(y.x)));
    if (counts & 0x10000u) != 0u {
        return 1.0 - abs(1.0 - fract(coverage * 0.5) * 2.0);
    }
    return saturate(coverage);
}
