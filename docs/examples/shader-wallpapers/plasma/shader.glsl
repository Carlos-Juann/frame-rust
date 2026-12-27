// Plasma: cheap, smooth, good first shader wallpaper. Original code for frame-rust.
void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    vec2 uv = fragCoord / iResolution.xy;
    vec2 p = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;

    float t = iTime * 0.4;
    float v = sin(p.x * 6.0 + t)
            + sin(p.y * 7.0 - t * 1.3)
            + sin((p.x + p.y) * 5.0 + t * 0.7)
            + sin(length(p) * 9.0 - t * 1.6);
    v *= 0.25;

    vec3 col = 0.5 + 0.5 * cos(6.28318 * (v + vec3(0.0, 0.33, 0.67)) + t * 0.5);
    col *= 0.55 + 0.45 * smoothstep(1.2, 0.2, length(p));   // soft vignette
    fragColor = vec4(col, 1.0);
}
