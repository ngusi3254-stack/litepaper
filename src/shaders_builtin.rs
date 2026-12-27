//! 16 built-in interactive D3D11 HLSL `ps_4_0` shaders for LitePaper Workshop.
//!
//! Every shader shares the exact constant buffer contract:
//! ```hlsl
//! cbuffer Params : register(b0) {
//!     float4 u_res_time; // xy = resolution (px), z = elapsed time (s), w = intensity
//!     float4 u_mouse;    // xy = normalized cursor [0..1], z = mouse enabled (0/1), w = hue shift (deg)
//!     float4 u_tuning;   // x = speed, yzw = reserved
//! };
//! ```

use crate::workshop::WorkshopCategory;

pub struct BuiltinShader {
    pub id: &'static str,
    pub title_en: &'static str,
    pub title_vi: &'static str,
    pub author: &'static str,
    pub category: WorkshopCategory,
    pub tags: &'static [&'static str],
    #[allow(dead_code)]
    pub default_speed: f32,
    pub hlsl: &'static str,
}

const HLSL_HEADER: &str = r#"
cbuffer Params : register(b0) {
    float4 u_res_time;
    float4 u_mouse;
    float4 u_tuning;
};

struct PSIn {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};

float hash21(float2 p) {
    p = frac(p * float2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return frac(p.x * p.y);
}

float vnoise(float2 p) {
    float2 i = floor(p);
    float2 f = frac(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash21(i);
    float b = hash21(i + float2(1.0, 0.0));
    float c = hash21(i + float2(0.0, 1.0));
    float d = hash21(i + float2(1.0, 1.0));
    return lerp(lerp(a, b, f.x), lerp(c, d, f.x), f.y);
}

float fbm(float2 p) {
    float v = 0.0;
    float a = 0.5;
    float2x2 r = float2x2(0.80, 0.60, -0.60, 0.80);
    for (int i = 0; i < 5; i++) {
        v += a * vnoise(p);
        p = mul(r, p) * 2.02;
        a *= 0.5;
    }
    return v;
}

float3 apply_hue_intensity(float3 col) {
    float rad = u_mouse.w * 0.01745329;
    float cs = cos(rad);
    float sn = sin(rad);
    float3 k = float3(0.57735, 0.57735, 0.57735);
    float3 shifted = col * cs + cross(k, col) * sn + k * dot(k, col) * (1.0 - cs);
    return saturate(max(shifted, 0.0) * u_res_time.w);
}

float2 mouse_offset() {
    return (u_mouse.xy - 0.5) * u_mouse.z;
}
"#;

pub fn build_full_hlsl(body: &str) -> String {
    let mut s = String::with_capacity(HLSL_HEADER.len() + body.len() + 2);
    s.push_str(HLSL_HEADER);
    s.push('\n');
    s.push_str(body);
    s
}

pub fn find_builtin_shader(id: &str) -> Option<&'static BuiltinShader> {
    BUILTIN_SHADERS
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(id.trim()))
}

pub const BUILTIN_SHADERS: &[BuiltinShader] = &[
    BuiltinShader {
        id: "aurora-borealis",
        title_en: "Aurora Borealis",
        title_vi: "Cực quang phương Bắc",
        author: "LitePaper Studio",
        category: WorkshopCategory::Nature,
        tags: &["aurora", "night", "stars", "sky"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z;
    float2 uv = i.uv;
    float2 m = mouse_offset();
    float2 p = float2((uv.x - 0.5) * (res.x / res.y), 1.0 - uv.y) - float2(m.x * 0.28, m.y * 0.12);

    float3 col = lerp(float3(0.015, 0.03, 0.07), float3(0.03, 0.07, 0.14), pow(saturate(p.y), 0.8));

    float2 sp = floor(uv * res * 0.45);
    float star = step(0.9965, hash21(sp)) * (0.4 + 0.6 * sin(t * 2.0 + hash21(sp + 9.0) * 6.283));
    col += float3(0.75, 0.86, 1.0) * star * smoothstep(0.18, 0.85, p.y);

    for (int k = 0; k < 4; k++) {
        float fk = (float)k;
        float wave = sin(p.x * (1.8 + fk * 0.35) + t * (0.28 + fk * 0.07) + fk * 1.4);
        float ribbon = p.y - (0.42 + fk * 0.07 + 0.12 * wave + 0.08 * fbm(float2(p.x * 1.6 + fk, t * 0.12)));
        float band = exp(-abs(ribbon) * (7.0 + fk * 1.6)) * smoothstep(0.05, 0.32, p.y);
        float vertical = 0.55 + 0.45 * fbm(float2(p.x * 6.0 + t * 0.18 + fk * 3.0, p.y * 1.5 - t * 0.08));
        float3 ac = lerp(float3(0.08, 0.92, 0.62), float3(0.32, 0.52, 0.98), saturate(fk * 0.32 + ribbon * 1.8));
        col += ac * band * vertical * (0.55 - fk * 0.08);
    }

    float ridge = 0.12 + 0.07 * fbm(float2(p.x * 2.3 + 4.0, 1.2)) + 0.025 * sin(p.x * 7.0);
    col = lerp(float3(0.01, 0.016, 0.03), col, smoothstep(ridge - 0.01, ridge + 0.015, p.y));
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "cyber-grid",
        title_en: "Cyberpunk Synth Grid",
        title_vi: "Lưới Synthwave Cyberpunk",
        author: "LitePaper Studio",
        category: WorkshopCategory::Cyberpunk,
        tags: &["synthwave", "retro", "neon", "grid"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z;
    float2 m = mouse_offset();
    float2 uv = float2((i.uv.x - 0.5) * (res.x / res.y), 0.5 - i.uv.y);
    float horizon = -0.02 + m.y * 0.06;
    float2 sp = uv - float2(m.x * 0.18, horizon);

    float3 col = lerp(float3(0.05, 0.01, 0.12), float3(0.24, 0.04, 0.32), saturate(1.0 - abs(sp.y) * 2.8));

    float sun_d = length(sp - float2(0.0, 0.24));
    float sun_mask = smoothstep(0.255, 0.245, sun_d);
    float stripes = smoothstep(0.08, 0.22, frac((sp.y + 0.02) * 14.0 - t * 0.18) + saturate((sp.y - 0.14) * 3.0));
    float3 sun_col = lerp(float3(1.0, 0.2, 0.55), float3(1.0, 0.82, 0.25), saturate((sp.y - 0.02) / 0.44));
    col += sun_col * exp(-sun_d * 4.5) * 0.55;
    col = lerp(col, sun_col * 1.15, sun_mask * stripes * step(0.0, sp.y));

    if (sp.y < 0.0) {
        float z = 0.28 / max(-sp.y, 0.012);
        float2 g = float2(sp.x * z, z + t * 2.6);
        float2 f = abs(frac(g - 0.5) - 0.5) / max(fwidth(g), float2(0.008, 0.008));
        float line_m = 1.0 - saturate(min(f.x, f.y));
        float fade = exp(-z * 0.16);
        float3 ground = float3(0.03, 0.01, 0.06);
        float3 neon = lerp(float3(0.0, 0.92, 1.0), float3(1.0, 0.16, 0.72), saturate(abs(sp.x) * 0.9));
        col = ground + neon * line_m * fade * 1.35 + float3(0.45, 0.08, 0.42) * exp(sp.y * 12.0) * 0.6;
    }

    float vig = 1.0 - smoothstep(0.5, 1.45, length(uv * float2(0.85, 1.0)));
    return float4(apply_hue_intensity(col * (0.65 + 0.35 * vig)), 1.0);
}"#,
    },
    BuiltinShader {
        id: "black-hole",
        title_en: "Event Horizon",
        title_vi: "Hố đen Chân trời Sự kiện",
        author: "LitePaper Studio",
        category: WorkshopCategory::Space,
        tags: &["space", "blackhole", "gravity", "cosmos"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z;
    float2 m = mouse_offset();
    float2 p = float2((i.uv.x - 0.5) * (res.x / res.y), 0.5 - i.uv.y) * 2.1 - m * 0.45;

    float r = length(p);
    float ang = atan2(p.y, p.x);

    float warp = 1.0 + 0.14 / (r * r + 0.12);
    float2 sg1 = p * warp * 18.0;
    float2 id1 = floor(sg1);
    float2 f1 = frac(sg1) - 0.5;
    float r1 = hash21(id1);
    float2 j1 = float2(r1 - 0.5, hash21(id1 + 3.7) - 0.5) * 0.6;
    float s1 = smoothstep(0.085, 0.012, length(f1 - j1)) * step(0.84, r1);
    float2 sg2 = p * warp * 36.0 + 11.3;
    float2 id2 = floor(sg2);
    float2 f2 = frac(sg2) - 0.5;
    float r2 = hash21(id2);
    float s2 = smoothstep(0.11, 0.02, length(f2 - float2(r2 - 0.5, hash21(id2 + 9.1) - 0.5) * 0.55)) * step(0.89, r2);
    float star_mask = smoothstep(0.32, 0.65, r);
    float3 col = float3(0.008, 0.01, 0.022) + (s1 * 0.85 + s2 * 0.45) * float3(0.82, 0.88, 1.0) * star_mask;

    float tilt = p.y * 3.8 + sin(ang * 2.0 + t * 0.3) * 0.04;
    float disk_r = length(float2(p.x, tilt));
    float swirl = fbm(float2(disk_r * 6.0 - t * 0.45, ang * 2.4 + disk_r * 5.0 - t * 0.8));
    float disk = exp(-abs(disk_r - 0.68) * 5.2) * (0.45 + 0.85 * swirl) * smoothstep(0.28, 0.38, r);
    float halo = exp(-abs(r - 0.37) * 16.0) * (0.85 + 0.35 * sin(ang * 3.0 - t * 1.2));
    float lens = exp(-abs(r - 0.42) * 8.5) * smoothstep(0.0, 0.35, p.y + 0.25) * 0.55;

    float3 warm = lerp(float3(1.0, 0.42, 0.12), float3(1.0, 0.88, 0.62), swirl);
    float3 hot = lerp(float3(0.55, 0.68, 1.0), warm, saturate(1.1 - p.x * 0.5));
    col += warm * disk * 1.25 + hot * (halo * 1.15 + lens * 0.85);

    col *= smoothstep(0.30, 0.335, r);
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "sakura-drift",
        title_en: "Sakura Night Drift",
        title_vi: "Hoa anh đào bay đêm",
        author: "LitePaper Studio",
        category: WorkshopCategory::Anime,
        tags: &["sakura", "anime", "petals", "spring"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z;
    float2 m = mouse_offset();
    float2 uv = i.uv;
    float2 p = float2((uv.x - 0.5) * (res.x / res.y), 1.0 - uv.y);

    float3 sky = lerp(float3(0.18, 0.10, 0.22), float3(0.05, 0.05, 0.12), saturate(p.y * 1.1));
    float moon_d = length(p - float2(0.38 - m.x * 0.1, 0.72 + m.y * 0.06));
    float3 col = sky + float3(1.0, 0.88, 0.90) * (exp(-moon_d * 4.5) * 0.35 + smoothstep(0.16, 0.148, moon_d) * 0.85);
    col += float3(0.88, 0.48, 0.68) * exp(-abs(p.y - 0.12) * 3.8) * 0.22;

    for (int layer = 0; layer < 3; layer++) {
        float fl = (float)layer;
        float scale = 5.5 + fl * 3.8;
        float2 q = p * scale;
        q.x -= t * (0.28 + fl * 0.08) + m.x * (0.6 - fl * 0.15);
        q.y += t * (0.34 + fl * 0.11);
        float2 cell = floor(q);
        float2 f = frac(q) - 0.5;
        float rnd = hash21(cell + fl * 17.3);
        float rnd2 = hash21(cell + fl * 31.7 + 4.1);
        float2 off = float2(sin(t * (1.2 + rnd) + rnd2 * 6.28) * 0.24, cos(t * 0.9 + rnd * 6.28) * 0.16);
        float2 d = f - off;
        float a = t * (1.5 + rnd * 1.2) + rnd2 * 6.28;
        float2 rd = float2(d.x * cos(a) - d.y * sin(a), d.x * sin(a) + d.y * cos(a));
        rd.x *= 1.65;
        float petal = smoothstep(0.14, 0.05, length(rd) - 0.03 * sin(atan2(rd.y, rd.x) * 2.0));
        float keep = step(0.42, rnd);
        float3 pc = lerp(float3(1.0, 0.64, 0.78), float3(1.0, 0.90, 0.94), rnd2);
        col = lerp(col, pc, petal * keep * (0.85 - fl * 0.2));
    }

    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "rain-glass",
        title_en: "Rain on Glass",
        title_vi: "Mưa đêm trên kính",
        author: "LitePaper Studio",
        category: WorkshopCategory::Lofi,
        tags: &["rain", "lofi", "window", "cozy"],
        default_speed: 1.0,
        hlsl: r#"
float4 bokeh_bg(float2 p, float t) {
    float3 col = lerp(float3(0.03, 0.05, 0.09), float3(0.08, 0.06, 0.11), saturate(p.y + 0.5));
    for (int k = 0; k < 8; k++) {
        float fk = (float)k;
        float2 bp = float2(sin(fk * 2.13 + t * 0.04) * 0.78, cos(fk * 1.71) * 0.34 - 0.05);
        float r = 0.09 + 0.06 * frac(fk * 0.37);
        float d = length(p - bp);
        float3 bc = (k % 2 == 0) ? float3(1.0, 0.68, 0.32) : float3(0.28, 0.66, 0.98);
        col += bc * smoothstep(r, r * 0.35, d) * 0.19;
    }
    return float4(col, 1.0);
}

float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z;
    float2 m = mouse_offset();
    float2 p = float2((i.uv.x - 0.5) * (res.x / res.y), 0.5 - i.uv.y);

    float2 g = float2(p.x * 16.0, p.y * 5.2);
    float col_id = floor(g.x);
    float rnd = hash21(float2(col_id, 3.7));
    float y_shift = t * (0.55 + rnd * 0.55) + rnd * 12.0;
    float2 f = float2(frac(g.x) - 0.5, frac(g.y + y_shift) - 0.5);
    float wobble = sin((g.y + y_shift) * 5.0 + rnd * 6.28) * 0.09;
    float2 d = float2(f.x - wobble, f.y * 1.9);
    float drop = smoothstep(0.26, 0.07, length(d));
    float trail = smoothstep(0.08, 0.015, abs(f.x - wobble)) * smoothstep(0.5, -0.1, f.y) * 0.35;

    float2 g2 = i.uv * float2(42.0, 24.0);
    float2 f2 = frac(g2) - 0.5;
    float mist_drop = smoothstep(0.22, 0.08, length(f2)) * step(0.58, hash21(floor(g2)));

    float2 refract = -d * drop * 0.085 - f2 * mist_drop * 0.025 + m * 0.06;
    float3 col = bokeh_bg(p + refract, t).rgb;
    col += float3(0.75, 0.86, 1.0) * (drop * 0.22 + trail * 0.14 + mist_drop * 0.06);
    col *= 1.0 - 0.25 * length(p * float2(0.85, 1.0));
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "liquid-obsidian",
        title_en: "Liquid Obsidian",
        title_vi: "Đá Obsidian lỏng",
        author: "LitePaper Studio",
        category: WorkshopCategory::Minimal,
        tags: &["minimal", "dark", "fluid", "sleek"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z * 0.28;
    float2 m = mouse_offset();
    float2 p = float2((i.uv.x - 0.5) * (res.x / res.y), 0.5 - i.uv.y) * 2.2 - m * 0.5;

    float2 q = float2(fbm(p + float2(0.0, t)), fbm(p + float2(5.2, -t * 0.8)));
    float2 r = float2(fbm(p + 2.4 * q + float2(1.7, 9.2) + t * 0.5), fbm(p + 2.4 * q + float2(8.3, 2.8) - t * 0.4));
    float h = fbm(p + 2.1 * r);

    float spec = pow(saturate(sin(h * 12.0 + r.x * 4.0) * 0.5 + 0.5), 10.0);
    float rim = smoothstep(0.45, 0.85, length(q - 0.5) * 1.9);
    float3 base = lerp(float3(0.025, 0.028, 0.038), float3(0.09, 0.11, 0.15), h);
    float3 col = base + float3(0.88, 0.66, 0.36) * spec * 0.28 + float3(0.42, 0.56, 0.82) * rim * 0.18;
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "starfield-warp",
        title_en: "Hyperspace Warp",
        title_vi: "Bước nhảy Siêu không gian",
        author: "LitePaper Studio",
        category: WorkshopCategory::Space,
        tags: &["stars", "warp", "space", "scifi"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z * 0.42;
    float2 m = mouse_offset();
    float2 uv = float2((i.uv.x - 0.5) * (res.x / res.y), 0.5 - i.uv.y) - m * 0.35;

    float3 col = float3(0.012, 0.016, 0.038) + float3(0.06, 0.10, 0.22) * exp(-length(uv) * 2.2);
    for (int k = 0; k < 4; k++) {
        float fk = (float)k;
        float depth = frac(t + fk * 0.25);
        float scale = lerp(16.0, 1.6, depth);
        float fade = smoothstep(0.0, 0.25, depth) * smoothstep(1.0, 0.72, depth);
        float2 g = uv * scale + fk * 13.7;
        float2 id = floor(g);
        float2 f = frac(g) - 0.5;
        float rnd = hash21(id);
        float2 jitter = float2(rnd - 0.5, hash21(id + 7.1) - 0.5) * 0.55;
        float d = length(f - jitter);
        float star = smoothstep(0.11, 0.015, d) * step(0.55, rnd);
        float3 sc = lerp(float3(0.62, 0.80, 1.0), float3(1.0, 0.88, 0.72), hash21(id + 2.3));
        col += sc * star * fade * 1.4;
    }
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "tokyo-neon",
        title_en: "Tokyo Neon Rain",
        title_vi: "Phố Tokyo Neon",
        author: "LitePaper Studio",
        category: WorkshopCategory::Cyberpunk,
        tags: &["tokyo", "cyberpunk", "neon", "city"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z;
    float2 m = mouse_offset();
    float2 uv = float2((i.uv.x - 0.5) * (res.x / res.y), 1.0 - i.uv.y);

    float3 col = lerp(float3(0.06, 0.02, 0.14), float3(0.01, 0.04, 0.10), saturate(uv.y * 1.2));
    float reflect = uv.y < 0.28 ? 1.0 : 0.0;
    float py = reflect > 0.5 ? (0.56 - uv.y) : uv.y;
    float px = uv.x + m.x * 0.12 + (reflect > 0.5 ? sin(uv.y * 90.0 + t * 5.0) * 0.008 : 0.0);

    float bx = floor((px + 1.5) * 9.0);
    float bh = 0.28 + 0.42 * hash21(float2(bx, 1.3));
    float in_b = step(py, bh);
    float2 wf = frac(float2((px + 1.5) * 36.0, py * 32.0));
    float2 wid = floor(float2((px + 1.5) * 36.0, py * 32.0));
    float win = step(0.28, wf.x) * step(wf.x, 0.72) * step(0.25, wf.y) * step(wf.y, 0.78);
    float lit = step(0.55, hash21(wid + floor(t * 0.35 + bx) * 0.0));
    float3 wcol = hash21(wid + 9.2) > 0.45 ? float3(1.0, 0.24, 0.68) : float3(0.18, 0.92, 1.0);
    float3 city = float3(0.02, 0.02, 0.05) + wcol * win * lit * 0.78;
    float sign = exp(-abs(py - bh + 0.04) * 55.0) * step(0.4, hash21(float2(bx, 8.8)));
    city += lerp(float3(1.0, 0.22, 0.62), float3(0.15, 0.95, 1.0), hash21(float2(bx, 2.2))) * sign * 0.85;

    col = lerp(col, city, in_b);
    if (reflect > 0.5) {
        col *= 0.55 + 0.45 * saturate(uv.y / 0.28);
    }

    float2 rq = float2(uv.x * 48.0 + uv.y * 8.0, uv.y * 10.0 + t * 6.5);
    float rain = smoothstep(0.08, 0.01, abs(frac(rq.x) - 0.5)) * smoothstep(0.6, 0.0, frac(rq.y)) * step(0.65, hash21(floor(rq)));
    col += float3(0.55, 0.82, 1.0) * rain * 0.32;
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "plasma-nebula",
        title_en: "Plasma Nebula",
        title_vi: "Tinh vân Plasma",
        author: "LitePaper Studio",
        category: WorkshopCategory::Space,
        tags: &["nebula", "cosmos", "clouds", "glow"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z * 0.16;
    float2 m = mouse_offset();
    float2 p = float2((i.uv.x - 0.5) * (res.x / res.y), 0.5 - i.uv.y) * 2.5 - m * 0.4;

    float n1 = fbm(p + float2(t, -t * 0.5));
    float n2 = fbm(p * 1.4 + float2(n1 * 2.2 - t, n1 + t * 0.7));
    float n3 = fbm(p * 2.1 - float2(n2 * 1.8, -n1 * 1.4));

    float3 col = float3(0.02, 0.015, 0.05);
    col += float3(0.45, 0.14, 0.78) * pow(n2, 1.8) * 1.15;
    col += float3(0.10, 0.62, 0.96) * pow(n3, 2.2) * 1.1;
    col += float3(1.0, 0.42, 0.58) * smoothstep(0.52, 0.92, n1 * n2 * 2.1) * 0.9;

    float star = step(0.994, hash21(floor(i.uv * res * 0.4)));
    col += float3(0.92, 0.95, 1.0) * star * 0.75;
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "matrix-stream",
        title_en: "Digital Stream",
        title_vi: "Dòng dữ liệu số",
        author: "LitePaper Studio",
        category: WorkshopCategory::Abstract,
        tags: &["matrix", "code", "cyber", "stream"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z;
    float2 m = mouse_offset();
    float2 grid = float2(64.0, 36.0);
    float2 uv = float2(i.uv.x + m.x * 0.04, 1.0 - i.uv.y);
    float2 cell = floor(uv * grid);
    float2 f = frac(uv * grid);

    float spd = 3.0 + hash21(float2(cell.x, 1.1)) * 7.5;
    float offset = hash21(float2(cell.x, 7.9)) * 40.0;
    float y_pos = frac((cell.y + t * spd + offset) / 36.0);
    float head = pow(saturate(y_pos), 14.0);
    float trail = pow(saturate(y_pos), 2.6);

    float glyph_seed = hash21(cell + floor(t * (2.5 + hash21(cell) * 4.0)) * 0.17);
    float seg = smoothstep(0.18, 0.28, f.x) * smoothstep(0.82, 0.72, f.x)
              * smoothstep(0.12, 0.22, f.y) * smoothstep(0.88, 0.78, f.y);
    float bars = step(0.32, frac(glyph_seed * 13.7 + f.y * 2.1));

    float3 col = float3(0.01, 0.03, 0.02);
    col += float3(0.08, 0.92, 0.45) * trail * seg * (0.45 + 0.55 * bars) * 0.85;
    col += float3(0.76, 1.0, 0.86) * head * seg * 1.2;
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "ocean-caustics",
        title_en: "Ocean Caustics",
        title_vi: "Sóng sáng đáy biển",
        author: "LitePaper Studio",
        category: WorkshopCategory::Nature,
        tags: &["ocean", "water", "caustics", "blue"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z * 0.5;
    float2 m = mouse_offset();
    float2 p = float2((i.uv.x - 0.5) * (res.x / res.y), 0.5 - i.uv.y) * 3.8 - m * 0.55;

    float c = 0.0;
    float2 q = p;
    for (int k = 0; k < 4; k++) {
        float fk = (float)k;
        q += float2(sin(q.y * 1.35 + t + fk), cos(q.x * 1.25 - t * 0.9 + fk)) * 0.52;
        c += 1.0 / (abs(sin(q.x + t * 0.4) + cos(q.y - t * 0.35)) + 0.32);
    }
    c = pow(saturate(c * 0.145), 2.4);

    float3 deep = lerp(float3(0.01, 0.07, 0.16), float3(0.02, 0.24, 0.38), saturate(0.55 + p.y * 0.16));
    float3 col = deep + float3(0.24, 0.86, 0.96) * c * 0.95;
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "sunset-horizon",
        title_en: "Velvet Sunset",
        title_vi: "Hoàng hôn mượt",
        author: "LitePaper Studio",
        category: WorkshopCategory::Minimal,
        tags: &["sunset", "minimal", "warm", "calm"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z * 0.35;
    float2 m = mouse_offset();
    float2 p = float2((i.uv.x - 0.5) * (res.x / res.y), 1.0 - i.uv.y);

    float3 sky = lerp(float3(0.95, 0.44, 0.28), float3(0.14, 0.12, 0.30), smoothstep(0.32, 0.96, p.y));
    float sun_d = length(p - float2(0.0 - m.x * 0.18, 0.44 + m.y * 0.06));
    sky += float3(1.0, 0.82, 0.48) * (exp(-sun_d * 3.6) * 0.5 + smoothstep(0.145, 0.135, sun_d) * 0.9);

    float w_y = 0.34;
    if (p.y < w_y) {
        float rip = sin(p.x * 16.0 + t * 1.4 + 3.0 * fbm(float2(p.x * 4.0, (w_y - p.y) * 18.0 - t * 0.5)));
        float3 water = lerp(float3(0.08, 0.06, 0.16), float3(0.76, 0.34, 0.26), saturate(p.y / w_y));
        float glint = exp(-abs(p.x + m.x * 0.18) * (4.0 + (w_y - p.y) * 14.0)) * (0.5 + 0.5 * rip);
        sky = water + float3(1.0, 0.78, 0.42) * glint * 0.65;
    }

    float hill = 0.34 + 0.045 * sin(p.x * 2.8 + 0.8) + 0.025 * fbm(float2(p.x * 5.0, 1.0));
    float h_mask = step(p.y, hill) * step(w_y, p.y);
    sky = lerp(sky, float3(0.07, 0.05, 0.11), h_mask);
    return float4(apply_hue_intensity(sky), 1.0);
}"#,
    },
    BuiltinShader {
        id: "vapor-ring",
        title_en: "Chromatic Ring",
        title_vi: "Vòng quang phổ",
        author: "LitePaper Studio",
        category: WorkshopCategory::Abstract,
        tags: &["ring", "abstract", "chromatic", "glow"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z;
    float2 m = mouse_offset();
    float2 p = float2((i.uv.x - 0.5) * (res.x / res.y), 0.5 - i.uv.y) * 2.0 - m * 0.42;

    float ang = atan2(p.y, p.x);
    float r = length(p);
    float wob = 0.06 * sin(ang * 4.0 + t * 1.1) + 0.04 * cos(ang * 7.0 - t * 1.5);
    float d_r = abs(r - (0.56 + wob));
    float d_g = abs(r - (0.56 + wob * 0.7 + 0.022 * sin(t + ang)));
    float d_b = abs(r - (0.56 + wob * 0.4 - 0.022 * cos(t - ang)));

    float3 col = float3(0.02, 0.02, 0.035);
    col.r += exp(-d_r * 22.0) * 1.15 + exp(-d_r * 5.0) * 0.25;
    col.g += exp(-d_g * 22.0) * 1.05 + exp(-d_g * 5.0) * 0.22;
    col.b += exp(-d_b * 22.0) * 1.25 + exp(-d_b * 5.0) * 0.28;
    col *= 1.0 - smoothstep(0.9, 1.9, r) * 0.45;
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "forest-fireflies",
        title_en: "Forest Fireflies",
        title_vi: "Đom đóm rừng đêm",
        author: "LitePaper Studio",
        category: WorkshopCategory::Nature,
        tags: &["forest", "fireflies", "calm", "green"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z;
    float2 m = mouse_offset();
    float2 uv = i.uv;
    float2 p = float2((uv.x - 0.5) * (res.x / res.y), 1.0 - uv.y);

    float3 col = lerp(float3(0.02, 0.07, 0.06), float3(0.01, 0.03, 0.04), saturate(p.y * 1.1));
    col += float3(0.08, 0.26, 0.22) * exp(-abs(p.x - 0.05) * 2.2) * smoothstep(0.0, 0.75, p.y) * 0.45;

    for (int k = 0; k < 18; k++) {
        float fk = (float)k;
        float rx = hash21(float2(fk, 1.7));
        float ry = hash21(float2(fk, 4.9));
        float2 fp = float2(
            (rx - 0.5) * 1.65 + sin(t * (0.28 + rx * 0.22) + fk) * 0.14 + m.x * (0.18 + ry * 0.15),
            0.14 + ry * 0.72 + cos(t * (0.35 + ry * 0.25) + fk * 1.7) * 0.09
        );
        float d = length(p - fp);
        float pulse = 0.35 + 0.65 * pow(saturate(sin(t * (1.2 + rx * 1.6) + fk * 2.3) * 0.5 + 0.5), 2.0);
        col += float3(0.82, 1.0, 0.38) * (exp(-d * 34.0) * 1.2 + exp(-d * 9.0) * 0.28) * pulse;
    }

    float trunk = abs(frac((p.x + 1.2) * 3.1) - 0.5);
    float tree = smoothstep(0.08, 0.055, trunk) * smoothstep(0.0, 0.02, p.y);
    col = lerp(col, float3(0.01, 0.022, 0.022), tree * 0.75);
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "lofi-moon",
        title_en: "Lofi Cloud Moon",
        title_vi: "Trăng mây Lo-fi",
        author: "LitePaper Studio",
        category: WorkshopCategory::Lofi,
        tags: &["lofi", "moon", "clouds", "chill"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z * 0.18;
    float2 m = mouse_offset();
    float2 p = float2((i.uv.x - 0.5) * (res.x / res.y), 1.0 - i.uv.y);

    float3 col = lerp(float3(0.14, 0.12, 0.24), float3(0.04, 0.05, 0.13), saturate(p.y * 1.15));
    float2 mp = p - float2(0.0 - m.x * 0.12, 0.62 + m.y * 0.06);
    float md = length(mp);
    float moon = smoothstep(0.17, 0.16, md);
    float crater = 0.88 + 0.12 * fbm(mp * 22.0 + 3.0);
    col += float3(0.95, 0.88, 0.78) * exp(-md * 3.8) * 0.42;
    col = lerp(col, float3(0.98, 0.94, 0.86) * crater, moon);

    float star = step(0.996, hash21(floor(i.uv * res * 0.45)));
    col += float3(0.9, 0.92, 1.0) * star * (1.0 - moon) * 0.7;

    float c1 = fbm(float2(p.x * 2.2 + t, p.y * 3.4 + 1.2));
    float band1 = smoothstep(0.45, 0.76, c1) * smoothstep(0.05, 0.35, p.y) * smoothstep(0.66, 0.28, p.y);
    col = lerp(col, float3(0.36, 0.28, 0.46), band1 * 0.78);

    float c2 = fbm(float2(p.x * 3.1 - t * 1.4, p.y * 4.5 + 5.7));
    float band2 = smoothstep(0.48, 0.78, c2) * smoothstep(0.42, 0.08, p.y);
    col = lerp(col, float3(0.20, 0.16, 0.30), band2 * 0.88);
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
    BuiltinShader {
        id: "crystal-prism",
        title_en: "Crystal Prism",
        title_vi: "Lăng kính Pha lê",
        author: "LitePaper Studio",
        category: WorkshopCategory::Abstract,
        tags: &["prism", "crystal", "glass", "geometry"],
        default_speed: 1.0,
        hlsl: r#"
float4 PSMain(PSIn i) : SV_Target {
    float2 res = max(u_res_time.xy, float2(1.0, 1.0));
    float t = u_res_time.z * 0.35;
    float2 m = mouse_offset();
    float2 p = float2((i.uv.x - 0.5) * (res.x / res.y), 0.5 - i.uv.y) * 2.4 - m * 0.4;

    float2 g = p;
    float min_d = 10.0;
    float cell_v = 0.0;
    for (int y = -1; y <= 1; y++) {
        for (int x = -1; x <= 1; x++) {
            float2 n = float2((float)x, (float)y);
            float2 id = floor(g) + n;
            float2 rnd = float2(hash21(id), hash21(id + 17.3));
            float2 pt = n + 0.5 + 0.38 * sin(t + 6.283 * rnd) - frac(g);
            float d = length(pt);
            if (d < min_d) {
                min_d = d;
                cell_v = rnd.x;
            }
        }
    }

    float edge = smoothstep(0.0, 0.18, 1.0 - min_d);
    float sheen = pow(saturate(sin(min_d * 10.0 - t * 2.0 + cell_v * 6.28) * 0.5 + 0.5), 4.0);
    float3 pal = 0.5 + 0.5 * cos(6.283 * (cell_v + min_d * 0.45 + float3(0.0, 0.33, 0.67)));
    float3 col = float3(0.03, 0.04, 0.07) + pal * (0.28 + 0.52 * sheen) * edge;
    return float4(apply_hue_intensity(col), 1.0);
}"#,
    },
];
