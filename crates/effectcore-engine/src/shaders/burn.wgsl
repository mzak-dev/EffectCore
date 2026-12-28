// Work without a use, to find out what a busy graphics card does to the window.

struct Burn {
    rounds: u32,
    padding_a: u32,
    padding_b: u32,
    padding_c: u32,
}

@group(0) @binding(0) var<uniform> burn_size: Burn;
@group(0) @binding(1) var<storage, read_write> result: array<f32>;

@compute @workgroup_size(64)
fn burn(@builtin(global_invocation_id) id: vec3u) {
    var value = f32(id.x) * 0.001;
    for (var i = 0u; i < burn_size.rounds; i++) {
        value = fract(sin(value * 12.9898 + f32(i)) * 43758.547);
    }
    result[id.x % arrayLength(&result)] = value;
}
