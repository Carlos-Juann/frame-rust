// Mouse ripples: rings expand from where you click on the desktop. Original code for frame-rust.
// iMouse.xy = cursor, iMouse.zw = click position (z > 0 while the button is held).
void mainImage(out vec4 fragColor, in vec2 fragCoord)
{
    vec2 uv = fragCoord / iResolution.xy;
    vec2 p = (fragCoord - 0.5 * iResolution.xy) / iResolution.y;
    vec2 m = (iMouse.xy - 0.5 * iResolution.xy) / iResolution.y;

    float d = length(p - m);
    float rings = 0.5 + 0.5 * sin(d * 60.0 - iTime * 4.0);
    float falloff = exp(-d * 3.5);
    float held = iMouse.z > 0.0 ? 1.0 : 0.35;      // brighter while the button is down

    vec3 base = mix(vec3(0.04, 0.06, 0.12), vec3(0.10, 0.16, 0.28), uv.y);
    vec3 ring = vec3(0.25, 0.65, 0.95) * rings * falloff * held;
    fragColor = vec4(base + ring, 1.0);
}
