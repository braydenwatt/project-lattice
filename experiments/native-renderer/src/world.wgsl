struct View {
    view_proj: mat4x4<f32>,
    inverse_view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    params: vec4<f32>, // camera distance, view up/back component, treatment index
    grid: vec4<f32>,  // detailed tile window's world origin and tile size
    mask: array<vec4<u32>, 8>,
    light_matrix: mat4x4<f32>,
    sun: vec4<f32>,
    effects: vec4<f32>,
    lod_bounds: vec4<f32>,
    lod_config: vec4<f32>,
    fade: array<vec4<u32>, 64>,
}

@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var block_textures: texture_2d_array<f32>;
@group(1) @binding(1) var block_sample: sampler;
@group(1) @binding(2) var<storage, read> tile_origins: array<vec4<f32>>;

const HAZE = vec3(0.58, 0.60, 0.70);
const SUN_STRENGTH = 0.97;
const AMBIENT = 0.21;

struct Palette {
    horizon: vec3<f32>,
    zenith: vec3<f32>,
    scatter: vec3<f32>,
    shadow: vec3<f32>,
    sun: vec3<f32>,
    air: vec3<f32>, // near and far distance, then zenith blend elevation
    tone: vec4<f32>, // shadow gain, highlight gain, saturation and shoulder
}

fn palette() -> Palette {
    switch u32(view.params.z) {
        case 1u: {
            return Palette(vec3(.54, .67, .76), vec3(.14, .33, .56), vec3(.145, .08, .03),
                vec3(.87, .97, 1.05), vec3(1.16, 1.10, .98), vec3(181., 505., .41), vec4(.80, 1.15, 1.03, .64));
        }
        case 2u: {
            return Palette(vec3(.43, .54, .65), vec3(.09, .21, .40), vec3(.28, .145, .04),
                vec3(.82, .92, 1.10), vec3(1.30, 1.12, .92), vec3(171., 493., .33), vec4(.68, 1.24, 1.04, .6));
        }
        default: {
            return Palette(vec3(.29, .41, .55), vec3(.055, .13, .28), vec3(.15, .078, .095),
                vec3(.72, .88, 1.19), vec3(1.15, 1.07, .99), vec3(151., 482., .35), vec4(.54, 1.11, 1.02, .55));
        }
    }
}

// The export stores display RGB. BlueMap's saved tint, AO and block/sky light are
// applied first for compatibility. The new grade decodes that baked result once.
fn srgb_to_linear(rgb: vec3<f32>) -> vec3<f32> {
    return select(rgb / 12.92, pow((rgb + .055) / 1.055, vec3(2.4)), rgb > vec3(.04045));
}

fn linear_to_srgb(rgb: vec3<f32>) -> vec3<f32> {
    return select(rgb * 12.92, 1.055 * pow(rgb, vec3(1. / 2.4)) - .055, rgb > vec3(.0031308));
}

fn cinematic_horizon(look: vec3<f32>, p: Palette) -> vec3<f32> {
    let sun_direction = normalize(vec3(.81, .18, -.55));
    return p.horizon + p.scatter * pow(max(dot(look, sun_direction), 0.), 9.);
}

fn cinematic_world(baked: vec3<f32>, sun: f32, position: vec3<f32>) -> vec3<f32> {
    let p = palette();
    let weights = vec3(.2126, .7152, .0722);
    var rgb = srgb_to_linear(clamp(baked, vec3(0.), vec3(1.))) * mix(p.shadow, p.sun, sun);
    rgb *= mix(p.tone.x, p.tone.y, smoothstep(.012, .36, dot(rgb, weights)));
    let peak = max(rgb.r, max(rgb.g, rgb.b));
    let over = max(peak - p.tone.w, 0.);
    rgb *= (peak - over + over / (1. + over * 1.48)) / max(peak, .0001);
    rgb = max(vec3(0.), mix(vec3(dot(rgb, weights)), rgb, p.tone.z));

    let ray = position - view.eye.xyz;
    let distance = length(ray);
    if distance > p.air.x {
        let fog = srgb_to_linear(cinematic_horizon(ray / distance, p));
        rgb = mix(rgb, fog, smoothstep(p.air.x, p.air.y, distance));
    }
    return linear_to_srgb(rgb);
}

fn haze(direction: vec3<f32>) -> vec3<f32> {
    let morning = normalize(vec3(0.81, 0.18, -0.55));
    return HAZE + vec3(0.19, 0.105, 0.026) * pow(max(dot(direction, morning), 0.0), 7.0);
}

fn with_fog(color: vec3<f32>, position: vec3<f32>) -> vec3<f32> {
    let ray = position - view.eye.xyz;
    return mix(color, haze(normalize(ray)), smoothstep(82.0, 475.0, length(ray)));
}

struct Sky {
    @builtin(position) screen: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex fn sky_vertex(@builtin(vertex_index) i: u32) -> Sky {
    let p = array<vec2<f32>, 3>(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0))[i];
    return Sky(vec4(p, 1.0, 1.0), p);
}

@fragment fn sky_fragment(input: Sky) -> @location(0) vec4<f32> {
    let sample_position = view.inverse_view_proj * vec4(input.ndc, 1.0, 1.0);
    let direction = normalize(sample_position.xyz / sample_position.w - view.eye.xyz);
    let height = max(0.0, direction.y);
    if view.params.z == 4. {
        return vec4(mix(vec3(.76,.84,.99),vec3(.47,.65,1.),smoothstep(0.,.46,height)),1.);
    }
    if view.params.z != 0. && view.effects.w > 0. { return vec4(linear_to_srgb(expose(sky_radiance(direction) + clouds(direction))),1.); }
    if view.params.z != 0. {
        let p = palette();
        return vec4(mix(cinematic_horizon(direction, p), p.zenith, smoothstep(.01, p.air.z, height)), 1.);
    }
    let sky = mix(haze(direction), vec3(0.20, 0.29, 0.52), smoothstep(0.01, 0.62, height));
    let glow = vec3(0.08, 0.035, 0.035) * smoothstep(0.07, 0.30, height) * (1.0 - smoothstep(0.35, 0.72, height));
    return vec4(sky + glow, 1.0);
}

struct DetailInput {
    @location(0) local: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) normal: vec4<f32>,
    @location(3) color_ao: vec4<f32>,
    @location(4) layer_lights: vec2<u32>,
}

struct DetailOutput {
    @builtin(position) screen: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) normal: vec3<f32>,
    @location(3) color_ao: vec4<f32>,
    @location(4) light: vec2<f32>,
    @location(5) @interpolate(flat) material: u32,
    @location(6) @interpolate(flat) fade: u32,
}

fn world_vertex(input: DetailInput, tile: u32) -> DetailOutput {
    let world = input.local + tile_origins[tile].xyz;
    let normal = input.normal.xyz;
    var ao = input.color_ao.a;
    if (view.params.z == 0. || view.effects.w == 0.) && (normal.y != 0.0 || abs(abs(normal.x) - abs(normal.z)) != 0.0) {
        let directional = 1.0 - smoothstep(50.0, 1000.0, view.params.x);
        ao *= 1.0 - abs(dot(normal.xz, normalize(vec2(1.0, 0.5)))) * 0.4 * directional;
        ao *= 1.0 - max(0.0, -normal.y) * 0.6 * directional;
    }
    let lighting = vec2<f32>(f32(input.layer_lights.y & 255u), f32(input.layer_lights.y >> 8u));
    var fade = 255u;
    if view.eye.w > .5 { fade = tile_fade(tile_origins[tile].xz + vec2(16.)); }
    return DetailOutput(view.view_proj * vec4(world, 1.0), world, input.uv, normal, vec4(input.color_ao.rgb, ao), lighting, input.layer_lights.x, fade);
}

@vertex fn detail_vertex(input: DetailInput, @builtin(instance_index) tile: u32) -> DetailOutput {
    return world_vertex(input,tile);
}

@group(1) @binding(7) var grazing_sampler: sampler;

fn block_sample_at(input: DetailOutput, unwrapped: vec2<f32>, texcoord: vec2<f32>) -> vec4<f32> {
    let cutout = (input.material & 32768u) != 0u;
    let width = f32(textureDimensions(block_textures).x);
    let dx = dpdx(unwrapped);
    let dy = dpdy(unwrapped);
    let x = length(dx) * width;
    let y = length(dy) * width;
    let major = max(x,y);
    let minor = max(min(x,y),.24);
    let scale = exp2(select(view.params.w,-10.0,cutout));
    let layer = i32(input.material & 32767u);
    if view.lod_config.y > 0. && !cutout && major > 2.0 && major/minor > 2.5 {
        return textureSampleGrad(block_textures,grazing_sampler,texcoord,layer,dx*scale,dy*scale);
    }
    return textureSampleGrad(block_textures,block_sample,texcoord,layer,dx*scale,dy*scale);
}

@fragment fn detail_fragment(input: DetailOutput) -> @location(0) vec4<f32> {
    let color = block_sample_at(input,input.uv,input.uv);
    if !fade_pass(input.fade, input.screen.xy) {
        discard;
    }
    return material_fragment(input,color);
}

@group(1) @binding(8) var saved_surfaces: texture_2d_array<u32>;

fn unpack_rgb(word: u32) -> vec3<f32> {
    return vec3<f32>(f32(word & 255u),f32((word>>8u)&255u),f32((word>>16u)&255u))/255.;
}

fn match_surface(input: DetailOutput) -> DetailOutput {
    var adjusted = input;
    if view.lod_config.z < .5 { return adjusted; }
    let inside = input.world - input.normal * .31;
    let cell = vec2<i32>(floor(inside.xz - view.lod_bounds.xy));
    let dimensions = vec2<i32>(textureDimensions(saved_surfaces));
    if any(cell < vec2(0)) || any(cell >= dimensions) { return adjusted; }
    let top = i32(textureLoad(saved_surfaces,cell,0,0).r + 256u*textureLoad(saved_surfaces,cell,1,0).r);
    var below = top - 1 - i32(floor(inside.y));
    // On upward surfaces, only borrow a neighboring block where its surface agrees.
    if input.normal.y > .5 {
        if abs(below) > 3 { return adjusted; }
        below = 0;
    }
    if below < 0 || below >= 16 { return adjusted; }
    let kind = textureLoad(saved_surfaces,cell,2+below,0).r;
    if kind == 0u || kind > 10u { return adjusted; }
    let base = u32(view.lod_bounds.z * view.lod_bounds.w)+(kind-1u)*3u;
    let layer = span_coverage[base+select(1u,0u,input.normal.y>.5)];
    if layer == 0xffffffffu { return adjusted; }
    let was_water = material_flags[input.material & 32767u] == 1u;
    let is_water = material_flags[layer & 32767u] == 1u;
    if was_water != is_water { return adjusted; }
    adjusted.material = layer;
    var tint = unpack_rgb(span_coverage[base+2u]);
    if textureLoad(saved_surfaces,cell,21,0).r == kind {
        tint = vec3<f32>(f32(textureLoad(saved_surfaces,cell,18,0).r),f32(textureLoad(saved_surfaces,cell,19,0).r),
            f32(textureLoad(saved_surfaces,cell,20,0).r))/255.;
    }
    adjusted.color_ao = vec4(tint,input.color_ao.a);
    return adjusted;
}

@fragment fn span_fragment(input: DetailOutput) -> @location(0) vec4<f32> {
    var surface = match_surface(input);
    if view.lod_config.z > .5 {
        // The distant canopy has subpixel cutouts. Filter its coverage at range.
        surface.material &= 32767u;
    }
    var projected = input.world.xy;
    if abs(input.normal.y) > .5 { projected = input.world.xz; }
    else if abs(input.normal.x) > .5 { projected = input.world.zy; }
    let uv = projected * select(.5,1.,view.lod_config.z>.5);
    let texel = block_sample_at(surface,uv,fract(uv));
    let column = input.world.xz - input.normal.xz * select(0., .001, view.lod_config.x == 2.);
    if detail_at(column,input.screen.xy) { discard; }
    if view.lod_config.w == 1. {
        let h = clamp((input.world.y-55.)/135.,0.,1.);
        let slope = .72+.28*max(dot(normalize(input.normal),normalize(vec3(-.45,.72,.55))),0.);
        return vec4(vec3(.31+.62*h)*slope,1.);
    }
    if view.lod_config.w == 2. {
        let color = textureSampleLevel(block_textures,block_sample,vec2(.5),i32(surface.material&32767u),7.).rgb;
        return vec4(color*surface.color_ao.rgb,1.);
    }
    return material_fragment(surface,texel);
}

fn material_fragment(input: DetailOutput, color: vec4<f32>) -> vec4<f32> {
    if color.a <= 0.01 { discard; }
    if view.params.z == 4. {
        let n = abs(input.normal);
        let face = select(.50,1.,input.normal.y > 0.);
        let shade = n.x*.60 + n.z*.80 + n.y*face;
        let light = clamp(max(input.light.x,input.light.y)/15.,.15,1.);
        let rgb = color.rgb * input.color_ao.rgb * mix(.22,1.,light*light)
          * max(shade,.55) * mix(.73,1.,input.color_ao.a);
        return vec4(mix(rgb,vec3(.76,.84,.99),smoothstep(380.,515.,distance(input.world,view.eye.xyz))),color.a);
    }
    if view.params.z != 0. && view.effects.w > 0. { return detail_radiance(input,color); }
    let block_light = input.light.x;
    let light = mix(block_light, max(input.light.y, block_light), SUN_STRENGTH);
    let sunlight = max(0.0, dot(normalize(input.normal), normalize(vec3(-0.55, 0.64, 0.49))));
    let tint = mix(vec3(0.90, 0.96, 1.06), vec3(1.22, 1.10, 0.95), sunlight);
    let baked = color.rgb * input.color_ao.rgb * input.color_ao.a * mix(AMBIENT, 1.0, light / 15.0);
    if view.params.z != 0. {
        return vec4(cinematic_world(baked, sunlight, input.world), color.a);
    }
    let lit = baked * tint;
    return vec4(with_fog(pow(max(vec3(0.0), lit), vec3(0.86)), input.world), color.a);
}

// The export's low-res PNG has color on top and block light / 16-bit height below.
@group(1) @binding(3) var low_textures: texture_2d_array<f32>;
@group(1) @binding(4) var<storage, read> low_origins: array<vec4<f32>>;

fn low_meta(local: vec2<f32>, tile: i32) -> vec4<f32> {
    let pos = vec2<i32>(floor(local));
    return textureLoad(low_textures, clamp(pos + vec2(0, 501), vec2(0), vec2(500, 1001)), tile, 0);
}

fn elevation(metadata: vec4<f32>) -> f32 {
    let bits = metadata.g * 65280.0 + metadata.b * 255.0;
    return select(bits, bits - 65535.0, bits >= 32768.0);
}

struct LowOutput {
    @builtin(position) screen: vec4<f32>,
    @location(0) local: vec2<f32>,
    @location(1) world: vec3<f32>,
    @location(2) @interpolate(flat) layer: i32,
}

@vertex fn low_vertex(@location(0) local: vec2<f32>, @builtin(instance_index) tile: u32) -> LowOutput {
    let y = elevation(low_meta(local, i32(tile))) + 1.0 - local.x * 0.0001 - local.y * 0.0002;
    let world = vec3(local.x, y, local.y) + low_origins[tile].xyz;
    return LowOutput(view.view_proj * vec4(world, 1.0), local, world, i32(tile));
}

// Ocean color behind saved water where the export has no visible seabed.
@vertex fn ocean_backdrop_vertex(
    @builtin(vertex_index) i: u32,
    @builtin(instance_index) tile: u32
) -> LowOutput {
    let corners = array<vec2<f32>, 6>(
        vec2(0.,0.), vec2(0.,500.), vec2(500.,0.),
        vec2(500.,0.), vec2(0.,500.), vec2(500.,500.)
    );
    let local = corners[i];
    let world = vec3(local.x, 62.875, local.y) + low_origins[tile].xyz;
    let clip = view.view_proj * vec4(world, 1.);
    return LowOutput(vec4(clip.xy, clip.w * .9999, clip.w), local, world, i32(tile));
}

@fragment fn ocean_backdrop_fragment(input: LowOutput) -> @location(0) vec4<f32> {
    if distance(view.eye.xyz,input.world) > 515. { discard; }
    let pos = clamp(vec2<i32>(floor(input.local)), vec2(0), vec2(499));
    let color = textureLoad(low_textures, pos, input.layer, 0);
    let sea_level = elevation(low_meta(input.local, input.layer)) == 62.;
    let water_color = color.a > 0. && color.b > color.g * 1.22 && color.b > color.r * 1.35;
    var water = sea_level && water_color;
    if view.lod_config.z > .5 {
        let cell = vec2<i32>(floor(input.world.xz - view.lod_bounds.xy));
        let dimensions = vec2<i32>(textureDimensions(saved_surfaces));
        if all(cell >= vec2(0)) && all(cell < dimensions) {
            let top = textureLoad(saved_surfaces,cell,0,0).r + 256u*textureLoad(saved_surfaces,cell,1,0).r;
            if top != 0u {
                water = top == 63u && textureLoad(saved_surfaces,cell,2,0).r == 5u;
            }
        }
    }
    if !water { discard; }
    // Match the distant water colors, with the ordinary atmosphere for this view.
    let base = select(vec3(.125,.227,.424), color.rgb, water_color);
    if view.params.z == 4. {
        return vec4(mix(base,vec3(.76,.84,.99),smoothstep(380.,515.,distance(input.world,view.eye.xyz))),1.);
    }
    if view.params.z != 0. && view.effects.w > 0. {
        let ambient = mix(vec3(.26,.34,.54),vec3(.83,.92,1.),daylight());
        return vec4(linear_to_srgb(expose(in_air(srgb_to_linear(base)*ambient,input.world))),1.);
    }
    if view.params.z != 0. {
        return vec4(cinematic_world(base,.56,input.world),1.);
    }
    return vec4(with_fog(base,input.world),1.);
}

fn detail_loaded(position: vec2<f32>) -> bool {
    let tile = vec2<i32>(floor((position - view.grid.xy) / view.grid.zw));
    if any(tile < vec2(0)) || any(tile >= vec2(32)) { return false; }
    let row = u32(tile.y);
    return (view.mask[row / 4u][row % 4u] & (1u << u32(tile.x))) != 0u;
}

fn tile_fade(position: vec2<f32>) -> u32 {
    let tile = vec2<i32>(floor((position - view.grid.xy) / view.grid.zw));
    if any(tile < vec2(0)) || any(tile >= vec2(32)) { return 0u; }
    let x = u32(tile.x);
    return (view.fade[u32(tile.y)*2u+x/16u][(x%16u)/4u] >> ((x%4u)*8u)) & 255u;
}

fn fade_pass(fade: u32, screen: vec2<f32>) -> bool {
    if fade == 255u { return true; }
    let pattern = array<u32,16>(0u,8u,2u,10u,12u,4u,14u,6u,3u,11u,1u,9u,15u,7u,13u,5u);
    let pixel = vec2<u32>(screen) % vec2(4u);
    return fade > pattern[pixel.y*4u+pixel.x]*16u + 8u;
}

fn detail_at(position: vec2<f32>, screen: vec2<f32>) -> bool {
    if view.eye.w < .5 { return detail_loaded(position); }
    return fade_pass(tile_fade(position), screen);
}

@fragment fn low_fragment(input: LowOutput) -> @location(0) vec4<f32> {
    if detail_at(input.world.xz,input.screen.xy) || span_loaded(input.world.xz) { discard; }
    let pos = clamp(vec2<i32>(floor(input.local)), vec2(0), vec2(500));
    let color = textureLoad(low_textures, pos, input.layer, 0);
    if color.a == 0.0 { discard; }
    let metadata = low_meta(input.local, input.layer);
    let height = elevation(metadata);
    let relative_x = elevation(low_meta(input.local + vec2(1.0, 0.0), input.layer));
    let relative_z = elevation(low_meta(input.local + vec2(0.0, 1.0), input.layer));
    let shade = clamp(((height - relative_x) + (height - relative_z)) * 0.06, -0.2, 0.04);
    let tilt = acos(-clamp(view.params.y, 0.0, 1.0));
    let ao_strength = smoothstep(3.14159265 - 0.8, 3.14159265 - 0.2, tilt) * (1.0 - smoothstep(200.0, 600.0, view.params.x));
    var ao = 0.0;
    if ao_strength > 0.0 {
        for (var z = -5; z <= 5; z++) {
            for (var x = -5; x <= 5; x++) {
                let other = elevation(low_meta(input.local + vec2<f32>(f32(x), f32(z)) * 0.2, input.layer));
                if other > height { ao -= 0.02; }
            }
        }
    }
    let light = mix(metadata.r * 255.0, 15.0, SUN_STRENGTH);
    let lit = (color.rgb + mix(shade, shade * 0.3 + ao, ao_strength)) * mix(AMBIENT, 1.0, light / 15.0);
    if view.params.z == 4. { return vec4(mix(lit,vec3(.76,.84,.99),smoothstep(380.,515.,distance(input.world,view.eye.xyz))),1.); }
    if view.params.z != 0. && view.effects.w > 0. {
        let rgb = srgb_to_linear(clamp(lit,vec3(0.),vec3(1.)));
        let ambient = mix(vec3(.26,.34,.54),vec3(.83,.92,1.0),daylight());
        return vec4(linear_to_srgb(expose(in_air(rgb*ambient,input.world))),1.);
    }
    if view.params.z != 0. {
        let p = palette();
        let baked = mix(p.horizon * SUN_STRENGTH * SUN_STRENGTH, lit, color.a);
        return vec4(cinematic_world(baked, clamp(.56 + shade * 2.2, .25, .78), input.world), 1.);
    }
    return vec4(with_fog(mix(HAZE * SUN_STRENGTH * SUN_STRENGTH, lit, color.a), input.world), 1.0);
}

@group(2) @binding(0) var sunlight_map: texture_depth_2d;
@group(2) @binding(1) var sunlight_compare: sampler_comparison;
@group(1) @binding(5) var<storage, read> material_flags: array<u32>;

@vertex fn shadow_vertex(input: DetailInput, @builtin(instance_index) tile: u32) -> DetailOutput {
    var output = world_vertex(input, tile);
    output.screen = view.light_matrix * vec4(output.world, 1.);
    return output;
}

@fragment fn shadow_fragment(input: DetailOutput) {
    let texel = textureSample(block_textures, block_sample, input.uv, i32(input.material & 32767u));
    if texel.a < .48 { discard; }
}

fn direct_visibility(position: vec3<f32>, normal: vec3<f32>) -> f32 {
    if view.effects.x < 2. || view.sun.w < .001 { return 1.; }
    let clip = view.light_matrix * vec4(position + normal * .095, 1.);
    let uv = clip.xy * vec2(.5,-.5) + .5;
    if any(uv < vec2(0.)) || any(uv > vec2(1.)) || clip.z < 0. || clip.z > 1. { return 1.; }
    let edge = smoothstep(0., .055, min(min(uv.x, uv.y), min(1.-uv.x, 1.-uv.y)));
    // A linearly filtered comparison sample supplies a 2×2 tap footprint.
    return mix(1., textureSampleCompareLevel(sunlight_map, sunlight_compare, uv, clip.z - .00015), edge);
}

fn daylight() -> f32 { return smoothstep(-.12, .40, view.sun.y); }
fn evening() -> f32 { return (1. - smoothstep(.09, .62, view.sun.y)) * smoothstep(-.10,.18,view.sun.y); }

fn horizon(direction: vec3<f32>) -> vec3<f32> {
    let dusk = vec3(.048,.077,.178);
    let day = vec3(.27,.43,.68);
    let forward = pow(max(dot(direction, view.sun.xyz),0.), 9.);
    return mix(dusk, day, daylight()) + evening() * (.44 + .56*forward) * vec3(.66,.22,.058);
}

fn sky_radiance(direction: vec3<f32>) -> vec3<f32> {
    let height = max(0.,direction.y);
    let zenith = mix(vec3(.012,.023,.071), vec3(.047,.17,.49), daylight());
    let air = mix(horizon(direction), zenith, 1. - exp(-height*4.6));
    let alignment = max(dot(direction,view.sun.xyz),0.);
    let aureole = pow(alignment, 98.) * smoothstep(-.07,.14,view.sun.y);
    let disk = smoothstep(.99983,.99996,alignment) * smoothstep(-.015,.025,view.sun.y);
    return air + (aureole*.23 + disk*8.) * mix(vec3(1.,.43,.14), vec3(1.,.86,.66),1.-evening());
}

fn expose(linear: vec3<f32>) -> vec3<f32> {
    let color = max(vec3(0.),linear)*mix(1.04,1.12,daylight());
    let peak = max(max(color.r,color.g),color.b);
    let excess = max(peak-.52,0.);
    return color * ((peak-excess + excess/(1.+2.1*excess))/max(peak,.00001));
}

fn in_air(rgb: vec3<f32>, position: vec3<f32>) -> vec3<f32> {
    let ray = position-view.eye.xyz;
    let distance = length(ray);
    return mix(rgb, horizon(ray / max(distance,.01)), max(.31 * smoothstep(160.,450.,distance), smoothstep(415.,513.,distance)));
}

fn detail_radiance(input: DetailOutput, texel: vec4<f32>) -> vec4<f32> {
    let normal = normalize(input.normal);
    let n_dot_l = max(dot(normal,view.sun.xyz),0.);
    let sky_access = clamp(input.light.y/15.,0.,1.);
    let block = pow(input.light.x/15.,2.6);
    let ao = pow(clamp(input.color_ao.a,.10,1.), 1.3);
    let sky = mix(vec3(.12,.17,.30),vec3(.50,.60,.70),daylight());
    let hemisphere = mix(.66,1.,normal.y*.5+.5);
    var direct = 0.;
    if n_dot_l > .001 && sky_access > .4 && view.sun.w > .001 {
        direct = n_dot_l * view.sun.w * smoothstep(.4,1.,sky_access) * direct_visibility(input.world,normal);
    }
    let key = mix(vec3(.94,.96,1.),vec3(1.22,.71,.34),evening());
    let lighting = sky * ao * hemisphere * mix(.12,1.,sky_access) + key*direct*.97 + vec3(1.,.57,.24)*block*.48;
    var rgb = srgb_to_linear(clamp(texel.rgb*input.color_ao.rgb,vec3(0.),vec3(1.))) * lighting;
    var alpha = texel.a;
    if view.effects.y > 0. && material_flags[input.material & 32767u] == 1u && normal.y > .45 {
        let phase = view.effects.z;
        let pos = input.world.xz;
        let ripple = vec2(cos(dot(pos,vec2(.67,.37))+phase*1.4),sin(dot(pos,vec2(.28,-.92))+phase*1.17));
        let wave = normalize(vec3(ripple.x*.025,1.,ripple.y*.025));
        let to_eye = normalize(view.eye.xyz-input.world);
        let facing = max(dot(to_eye,wave),0.);
        let mirror = reflect(-to_eye,wave);
        let fresnel = .022 + .56*pow(1.-facing,4.);
        let reflection = sky_radiance(mirror);
        rgb = mix(rgb*vec3(.52,.88,.94),reflection,fresnel);
        alpha = min(.93, texel.a*.80 + fresnel*.55);
    }
    return vec4(linear_to_srgb(expose(in_air(rgb,input.world))), alpha);
}

fn cloud_hash(p: vec2<f32>) -> f32 {
    let q = fract(vec3(p.xyx) * vec3(.1031,.11369,.13787));
    let t = q + dot(q,q.yzx + 19.19);
    return fract((t.x+t.y)*t.z);
}

fn cloud_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f*f*(3.-2.*f);
    return mix(mix(cloud_hash(i),cloud_hash(i+vec2(1.,0.)),u.x),
        mix(cloud_hash(i+vec2(0.,1.)),cloud_hash(i+vec2(1.,1.)),u.x),u.y);
}

fn clouds(direction: vec3<f32>) -> vec3<f32> {
    if view.effects.w < 2. || direction.y < .018 { return vec3(0.); }
    let point = view.eye.xz*.012 + direction.xz / max(direction.y,.025) * vec2(1.28,1.9) + vec2(view.effects.z*.007,0.);
    let puff = cloud_noise(point)*.56 + cloud_noise(point*2.13)*.30 + cloud_noise(point*4.23)*.14;
    let density = smoothstep(.51,.81,puff)*smoothstep(.018,.18,direction.y)*.63;
    let cloud_light = mix(vec3(.078,.105,.21),vec3(.47,.52,.62),daylight())
        + evening()*vec3(.44,.18,.064);
    return density*cloud_light;
}


@group(1) @binding(6) var<storage, read> span_coverage: array<u32>;

fn span_loaded(position: vec2<f32>) -> bool {
    if view.lod_config.x < 1. { return false; }
    let cell = vec2<i32>(floor((position-view.lod_bounds.xy)/view.lod_config.x));
    if any(cell < vec2(0)) || any(cell >= vec2<i32>(view.lod_bounds.zw)) { return false; }
    return span_coverage[u32(cell.y)*u32(view.lod_bounds.z)+u32(cell.x)] != 0u;
}
