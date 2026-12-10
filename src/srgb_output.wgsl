// ENCODE_SRGB is prepended by the renderer. It is true only when the swapchain
// format is not sRGB. Artwork is sampled from Rgba8UnormSrgb, so the shader
// already holds linear light. An sRGB target encodes that on write and this
// stays off, which keeps desktop from encoding twice. A non-sRGB target stores
// the shader output unchanged and the present blit does not convert, so the
// encode has to happen here or the display reads linear light as sRGB.
fn linear_to_srgb(rgb: vec3<f32>) -> vec3<f32> {
    let c = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let low = c * 12.92;
    let high = 1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, c <= vec3<f32>(0.0031308));
}

fn srgb_to_linear(rgb: vec3<f32>) -> vec3<f32> {
    let low = rgb / 12.92;
    let high = pow((rgb + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4));
    return select(high, low, rgb <= vec3<f32>(0.04045));
}

fn display_from_linear(color: vec4<f32>) -> vec4<f32> {
    if (ENCODE_SRGB) {
        return vec4<f32>(linear_to_srgb(color.rgb), color.a);
    }
    return color;
}

// Frost copies live in the swapchain format. When that format is sRGB the
// hardware already decoded the sample. When it is not, the scene pass stored
// display bytes and the blur has to undo that before mixing in linear light.
fn linear_from_display(color: vec4<f32>) -> vec4<f32> {
    if (ENCODE_SRGB) {
        return vec4<f32>(srgb_to_linear(color.rgb), color.a);
    }
    return color;
}
