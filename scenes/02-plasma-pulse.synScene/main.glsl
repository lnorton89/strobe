// Plasma Pulse — Strobe base library, tier 1.

vec4 renderMain(void) {
    vec2 p = _uvc * (scale + syn_MidLevel * 2.0);
    float t = TIME * 0.7 + syn_MidTime * 0.3;

    float v = sin(p.x + t);
    v += sin((p.y + t) * 0.5);
    v += sin((p.x + p.y + t) * 0.5);
    vec2 c = p + vec2(sin(t / 3.0), cos(t / 2.0)) * 2.5;
    v += sin(sqrt(dot(c, c) + 1.0) + t);
    v *= 0.5;

    vec3 col = vec3(sin(v * PI), sin(v * PI + 2.094), sin(v * PI + 4.188)) * 0.5 + 0.5;
    col = mix(col, col * tint * 1.6, 0.6);
    col = _invert(col, invert);
    // 0.2, not more: at 0.35 the hits of a 120 BPM track flashed a quarter of
    // the picture 3.3 times a second, over the limit of three (D1189).
    col += (syn_Hits * 0.2 + flash) * vec3(1.0);
    return vec4(col, 1.0);
}
