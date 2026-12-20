// Ripple Bloom: rings that fold into six petals and surge on the bass.

vec4 renderMain(void) {
    vec2 p = _uvc;                                   // centred, aspect-correct
    float r = length(p);
    float a = atan(p.y, p.x) + TIME * spin;
    float petal = abs(fract(a * 6.0 / 6.28318) - 0.5) * 2.0;

    float wave = r * rings - TIME * 0.25 - syn_BassLevel * kick * 0.5;
    float d = abs(fract(wave + petal * 0.5) - 0.5);
    float line = 0.012 / (d + 0.012);                // thin neon line

    vec3 col = _palette(r * 0.6 + tint + TIME * 0.05,
        vec3(0.5), vec3(0.5), vec3(1.0), vec3(0.0, 0.33, 0.67));
    col *= line * smoothstep(1.4, 0.1, r) * (0.6 + syn_BassLevel * kick);
    return vec4(col, 1.0);
}
