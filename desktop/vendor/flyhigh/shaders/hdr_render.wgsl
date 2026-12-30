fn ana(c: vec3<f32>) -> vec3<f32> { return view(dec(hp.wdom, c, hp.wwhite)); }
fn lim(c: vec3<f32>) -> vec3<f32> { return max(c, vec3<f32>(0.0)); }
// the residual is in sRGB levels, the render's own only when it works in sRGB (wdom 0)
fn add_res(c: vec3<f32>, r: vec3<f32>) -> vec3<f32> {
    if (hp.wdom == 0u) { return c + r; }
    return enc(hp.wdom, srgb_lin(lin_srgb(dec(hp.wdom, c, hp.wwhite)) + r), hp.wwhite);
}
// no clamp: a float frame may hold colours outside BT.709 as negative values, a 10-bit one clamps as it is stored
fn pix(c: vec3<f32>) -> vec4<f32> {
    if (hp.rt == 0u) { return vec4<f32>(c, 1.0); }
    return vec4<f32>(enc(hp.enc, dec(hp.wdom, c, hp.wwhite), hp.white), 1.0);
}
