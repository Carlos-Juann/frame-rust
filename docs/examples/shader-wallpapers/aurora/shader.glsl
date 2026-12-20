// Aurora: layered noise ribbons over a night sky. Original code for frame-rust.
float hash21(vec2 p)
{
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}

float vnoise(vec2 p)
{
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    float a = hash21(i);
    float b = hash21(i + vec2(1.0, 0.0));
    float c = hash21(i + vec2(0.0, 1.0));
    float d = hash21(i + vec2(1.0, 1.0));
    return mix(mix(a, b, f.x), mix(c, d, f.x), f.y);
}

float fbm(vec2 p)
{
    float sum = 0.0;
    float amp = 0.5;
    for (int i = 0; i < 4; i++) {
        sum += amp * vnoise(p);
        p = p * 2.03 + 11.7;
        amp *= 0.5;
    }
    return sum;
}

void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    vec2 uv = fragCoord / iResolution.xy;
    float aspect = iResolution.x / iResolution.y;
    float t = iTime * 0.06;

    vec3 sky = mix(vec3(0.01, 0.02, 0.05), vec3(0.03, 0.06, 0.12), uv.y);

    vec3 glow = vec3(0.0);
    for (int i = 0; i < 3; i++) {
        float fi = float(i);
        float wave = fbm(vec2(uv.x * aspect * 1.6 + fi * 3.1, t + fi * 1.7));
        float ribbon = smoothstep(0.16, 0.0, abs(uv.y - (0.50 + 0.12 * fi) - (wave - 0.5) * 0.45));
        vec3 tint = 0.5 + 0.5 * cos(6.28318 * (vec3(0.30, 0.55, 0.80) + fi * 0.12));
        glow += ribbon * tint * (0.55 - 0.12 * fi);
    }

    // Soft light that follows the cursor (iMouse.xy is in pixels, origin bottom-left).
    vec2 m = iMouse.xy / iResolution.xy;
    glow += 0.12 * exp(-dot((uv - m) * vec2(aspect, 1.0), (uv - m) * vec2(aspect, 1.0)) * 18.0);

    vec2 starCell = floor(fragCoord / 3.0);
    float star = step(0.9985, hash21(starCell)) * (0.5 + 0.5 * sin(iTime * 2.0 + hash21(starCell + 7.0) * 6.28));

    fragColor = vec4(sky + glow + star * 0.8 * (1.0 - clamp(length(glow), 0.0, 1.0)), 1.0);
}
