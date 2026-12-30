enable f16;
// Winograd F(4x4,3x3) input transform (Lavin & Gray, points 0, +-1, +-2, inf): V[xi][ci][tile] = (B^T d B)[xi],
// d = the 6x6 input patch at (4 ty - 1, 4 tx - 1). V is stored in the tensor type (f16 on the f16 path, half the
// traffic of the transform's largest buffer); the transform and the GEMM run in f32. B^T scales values by up to 10x
// per axis, so on the f16 path a value is clamped to f16's range first (vmax 65504; an infinity would turn into NaN
// in the GEMM); the f32 path passes vmax 0 and stores every value as before
struct P { cin: u32, h: u32, w: u32, tw: u32, tiles: u32, tiles_p: u32, cinp: u32, zskip: u32, vmax: f32, _a: u32, _b: u32, _c: u32 };
@group(0) @binding(0) var<storage, read> inp: array<f16>;
@group(0) @binding(1) var<storage, read_write> V: array<f16>;
@group(0) @binding(2) var<uniform> p: P;
fn ld(ci: u32, y: i32, x: i32) -> f32 {
    if (y < 0 || y >= i32(p.h) || x < 0 || x >= i32(p.w)) { return 0.0; }
    return f32(inp[(ci * p.h + u32(y)) * p.w + u32(x)]);
}
fn vh(v: f32) -> f16 {
    if (p.vmax > 0.0) { return f16(clamp(v, -p.vmax, p.vmax)); }
    return f16(v);
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) gid: vec3<u32>) {
    let tile = gid.x; let ci = gid.y;
    if (tile >= p.tiles_p) { return; }
    // the GEMM skips these 16-channel groups (known zeros) and never reads their rows
    let zg = ci / 16u;
    if (zg >= (p.zskip & 0xffffu) && zg < (p.zskip >> 16u)) { return; }
    let st = p.cinp * p.tiles_p; let o = ci * p.tiles_p + tile;
    if (ci >= p.cin || tile >= p.tiles) {
        for (var i: u32 = 0u; i < 36u; i = i + 1u) { V[i * st + o] = f16(0.0); }
        return;
    }
    let ty = tile / p.tw; let tx = tile - ty * p.tw;
    let y0 = i32(ty * 4u) - 1; let x0 = i32(tx * 4u) - 1;
    let d00 = ld(ci, y0 + 0, x0 + 0); let d01 = ld(ci, y0 + 0, x0 + 1); let d02 = ld(ci, y0 + 0, x0 + 2); let d03 = ld(ci, y0 + 0, x0 + 3); let d04 = ld(ci, y0 + 0, x0 + 4); let d05 = ld(ci, y0 + 0, x0 + 5);
    let d10 = ld(ci, y0 + 1, x0 + 0); let d11 = ld(ci, y0 + 1, x0 + 1); let d12 = ld(ci, y0 + 1, x0 + 2); let d13 = ld(ci, y0 + 1, x0 + 3); let d14 = ld(ci, y0 + 1, x0 + 4); let d15 = ld(ci, y0 + 1, x0 + 5);
    let d20 = ld(ci, y0 + 2, x0 + 0); let d21 = ld(ci, y0 + 2, x0 + 1); let d22 = ld(ci, y0 + 2, x0 + 2); let d23 = ld(ci, y0 + 2, x0 + 3); let d24 = ld(ci, y0 + 2, x0 + 4); let d25 = ld(ci, y0 + 2, x0 + 5);
    let d30 = ld(ci, y0 + 3, x0 + 0); let d31 = ld(ci, y0 + 3, x0 + 1); let d32 = ld(ci, y0 + 3, x0 + 2); let d33 = ld(ci, y0 + 3, x0 + 3); let d34 = ld(ci, y0 + 3, x0 + 4); let d35 = ld(ci, y0 + 3, x0 + 5);
    let d40 = ld(ci, y0 + 4, x0 + 0); let d41 = ld(ci, y0 + 4, x0 + 1); let d42 = ld(ci, y0 + 4, x0 + 2); let d43 = ld(ci, y0 + 4, x0 + 3); let d44 = ld(ci, y0 + 4, x0 + 4); let d45 = ld(ci, y0 + 4, x0 + 5);
    let d50 = ld(ci, y0 + 5, x0 + 0); let d51 = ld(ci, y0 + 5, x0 + 1); let d52 = ld(ci, y0 + 5, x0 + 2); let d53 = ld(ci, y0 + 5, x0 + 3); let d54 = ld(ci, y0 + 5, x0 + 4); let d55 = ld(ci, y0 + 5, x0 + 5);
    let t00 = 4.0 * d00 - 5.0 * d20 + d40;
    let t01 = 4.0 * d01 - 5.0 * d21 + d41;
    let t02 = 4.0 * d02 - 5.0 * d22 + d42;
    let t03 = 4.0 * d03 - 5.0 * d23 + d43;
    let t04 = 4.0 * d04 - 5.0 * d24 + d44;
    let t05 = 4.0 * d05 - 5.0 * d25 + d45;
    let t10 = -4.0 * d10 - 4.0 * d20 + d30 + d40;
    let t11 = -4.0 * d11 - 4.0 * d21 + d31 + d41;
    let t12 = -4.0 * d12 - 4.0 * d22 + d32 + d42;
    let t13 = -4.0 * d13 - 4.0 * d23 + d33 + d43;
    let t14 = -4.0 * d14 - 4.0 * d24 + d34 + d44;
    let t15 = -4.0 * d15 - 4.0 * d25 + d35 + d45;
    let t20 = 4.0 * d10 - 4.0 * d20 - d30 + d40;
    let t21 = 4.0 * d11 - 4.0 * d21 - d31 + d41;
    let t22 = 4.0 * d12 - 4.0 * d22 - d32 + d42;
    let t23 = 4.0 * d13 - 4.0 * d23 - d33 + d43;
    let t24 = 4.0 * d14 - 4.0 * d24 - d34 + d44;
    let t25 = 4.0 * d15 - 4.0 * d25 - d35 + d45;
    let t30 = -2.0 * d10 - d20 + 2.0 * d30 + d40;
    let t31 = -2.0 * d11 - d21 + 2.0 * d31 + d41;
    let t32 = -2.0 * d12 - d22 + 2.0 * d32 + d42;
    let t33 = -2.0 * d13 - d23 + 2.0 * d33 + d43;
    let t34 = -2.0 * d14 - d24 + 2.0 * d34 + d44;
    let t35 = -2.0 * d15 - d25 + 2.0 * d35 + d45;
    let t40 = 2.0 * d10 - d20 - 2.0 * d30 + d40;
    let t41 = 2.0 * d11 - d21 - 2.0 * d31 + d41;
    let t42 = 2.0 * d12 - d22 - 2.0 * d32 + d42;
    let t43 = 2.0 * d13 - d23 - 2.0 * d33 + d43;
    let t44 = 2.0 * d14 - d24 - 2.0 * d34 + d44;
    let t45 = 2.0 * d15 - d25 - 2.0 * d35 + d45;
    let t50 = 4.0 * d10 - 5.0 * d30 + d50;
    let t51 = 4.0 * d11 - 5.0 * d31 + d51;
    let t52 = 4.0 * d12 - 5.0 * d32 + d52;
    let t53 = 4.0 * d13 - 5.0 * d33 + d53;
    let t54 = 4.0 * d14 - 5.0 * d34 + d54;
    let t55 = 4.0 * d15 - 5.0 * d35 + d55;
    V[0u * st + o] = vh(4.0 * t00 - 5.0 * t02 + t04);
    V[1u * st + o] = vh(-4.0 * t01 - 4.0 * t02 + t03 + t04);
    V[2u * st + o] = vh(4.0 * t01 - 4.0 * t02 - t03 + t04);
    V[3u * st + o] = vh(-2.0 * t01 - t02 + 2.0 * t03 + t04);
    V[4u * st + o] = vh(2.0 * t01 - t02 - 2.0 * t03 + t04);
    V[5u * st + o] = vh(4.0 * t01 - 5.0 * t03 + t05);
    V[6u * st + o] = vh(4.0 * t10 - 5.0 * t12 + t14);
    V[7u * st + o] = vh(-4.0 * t11 - 4.0 * t12 + t13 + t14);
    V[8u * st + o] = vh(4.0 * t11 - 4.0 * t12 - t13 + t14);
    V[9u * st + o] = vh(-2.0 * t11 - t12 + 2.0 * t13 + t14);
    V[10u * st + o] = vh(2.0 * t11 - t12 - 2.0 * t13 + t14);
    V[11u * st + o] = vh(4.0 * t11 - 5.0 * t13 + t15);
    V[12u * st + o] = vh(4.0 * t20 - 5.0 * t22 + t24);
    V[13u * st + o] = vh(-4.0 * t21 - 4.0 * t22 + t23 + t24);
    V[14u * st + o] = vh(4.0 * t21 - 4.0 * t22 - t23 + t24);
    V[15u * st + o] = vh(-2.0 * t21 - t22 + 2.0 * t23 + t24);
    V[16u * st + o] = vh(2.0 * t21 - t22 - 2.0 * t23 + t24);
    V[17u * st + o] = vh(4.0 * t21 - 5.0 * t23 + t25);
    V[18u * st + o] = vh(4.0 * t30 - 5.0 * t32 + t34);
    V[19u * st + o] = vh(-4.0 * t31 - 4.0 * t32 + t33 + t34);
    V[20u * st + o] = vh(4.0 * t31 - 4.0 * t32 - t33 + t34);
    V[21u * st + o] = vh(-2.0 * t31 - t32 + 2.0 * t33 + t34);
    V[22u * st + o] = vh(2.0 * t31 - t32 - 2.0 * t33 + t34);
    V[23u * st + o] = vh(4.0 * t31 - 5.0 * t33 + t35);
    V[24u * st + o] = vh(4.0 * t40 - 5.0 * t42 + t44);
    V[25u * st + o] = vh(-4.0 * t41 - 4.0 * t42 + t43 + t44);
    V[26u * st + o] = vh(4.0 * t41 - 4.0 * t42 - t43 + t44);
    V[27u * st + o] = vh(-2.0 * t41 - t42 + 2.0 * t43 + t44);
    V[28u * st + o] = vh(2.0 * t41 - t42 - 2.0 * t43 + t44);
    V[29u * st + o] = vh(4.0 * t41 - 5.0 * t43 + t45);
    V[30u * st + o] = vh(4.0 * t50 - 5.0 * t52 + t54);
    V[31u * st + o] = vh(-4.0 * t51 - 4.0 * t52 + t53 + t54);
    V[32u * st + o] = vh(4.0 * t51 - 4.0 * t52 - t53 + t54);
    V[33u * st + o] = vh(-2.0 * t51 - t52 + 2.0 * t53 + t54);
    V[34u * st + o] = vh(2.0 * t51 - t52 - 2.0 * t53 + t54);
    V[35u * st + o] = vh(4.0 * t51 - 5.0 * t53 + t55);
}
