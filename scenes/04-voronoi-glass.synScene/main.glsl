// Voronoi Glass — Strobe base library, tier 2.
// Two-pass voronoi (nearest point, then distance to the border) over a 3x3
// and 5x5 neighbourhood: the classic exact-border method.

// Where the feature point of cell c sits, in cell units.
vec2 cellPoint(vec2 c, float t) {
    return 0.5 + 0.5 * sin(t + 6.2831 * _hash22(c));
}

// Distance from the pixel (at f inside its own cell) to the box of the cell
// at offset g: a lower bound on the distance to that cell's feature point.
float boxDist2(vec2 g, vec2 f) {
    vec2 d = max(max(g - f, f - g - 1.0), 0.0);
    return dot(d, d);
}

// How far from a border the glint and the bevel (which starts at the lead's
// edge) still shade the glass, in cell units.
const float GLINT = 0.24;
const float BEVEL = 0.14;

// Both searches reject a cell by distance before hashing it. The rejection
// is exact, not an approximation: the nearest-point search skips a cell whose
// box is already farther than the best point so far, and the border search
// skips a cell that cannot bring the border distance below `reach`, the
// largest value that still changes the picture: the glint and the bevel both
// read further than the lead, which is fully open by edge + lead_softness.
// Border distance to a point at distance |r| from the pixel is at least
// (|r| - |mr|) / 2, with mr the nearest point.
vec3 voronoi(vec2 x, float t, float reach) {
    vec2 n = floor(x);
    vec2 f = fract(x);
    vec2 mg = vec2(0.0);
    vec2 mr = cellPoint(n, t) - f;
    float md = dot(mr, mr);
    for (int j = -1; j <= 1; j++) {
        for (int i = -1; i <= 1; i++) {
            if (i == 0 && j == 0) { continue; }
            vec2 g = vec2(float(i), float(j));
            if (boxDist2(g, f) >= md) { continue; }
            vec2 r = g + cellPoint(n + g, t) - f;
            float d = dot(r, r);
            if (d < md) { md = d; mr = r; mg = g; }
        }
    }
    float lim = sqrt(md) + 2.0 * reach + 0.001;
    float lim2 = lim * lim;
    float mr2 = md;
    md = 8.0;
    for (int j = -2; j <= 2; j++) {
        for (int i = -2; i <= 2; i++) {
            vec2 g = mg + vec2(float(i), float(j));
            if (boxDist2(g, f) > lim2) { continue; }
            vec2 r = g + cellPoint(n + g, t) - f;
            vec2 dr = r - mr;
            float dd = dot(dr, dr);
            if (dd > 0.00001) {
                // dot(0.5 * (mr + r), normalize(r - mr)), without the normalize.
                md = min(md, 0.5 * (dot(r, r) - mr2) * inversesqrt(dd));
            }
        }
    }
    return vec3(md, n + mg);
}

vec4 renderMain(void) {
    // Bass gently breathes the whole window; smooth levels avoid hard kicks.
    float bass = clamp(syn_BassLevel, 0.0, 1.0);
    float mids = clamp(syn_MidLevel, 0.0, 1.0);
    float highs = clamp(syn_HighLevel, 0.0, 1.0);
    // Project the flat window as a tilted plane. The denominator stays
    // positive throughout the control range, even outside the viewport.
    float cs = cos(rotation);
    float sn = sin(rotation);
    vec2 camera = mat2(cs, -sn, sn, cs) * _uvc;
    float perspective = 1.0 + tilt * clamp(camera.y, -1.0, 1.0) * 0.5;
    vec2 p = (camera / (perspective * scale) + pan) * density * (1.0 + 0.06 * reactivity * bass);
    vec3 v = voronoi(p, drift + syn_MidTime * 0.5, max(GLINT, edge + BEVEL));
    // A pane keeps its identity instead of every pane jumping to a new
    // colour on each beat. The mid clock moves the palette continuously.
    float id = _hash12(v.yz);
    float hue = fract(id * color_range + hue_shift + syn_MidTime * 0.025);
    vec3 glass = _hsv2rgb(vec3(hue, saturation, 0.82));
    glass *= 0.65 + 0.25 * mids;
    // A coloured glint inside the pane, driven by highs without adding white.
    float rim = 1.0 - smoothstep(0.0, GLINT, v.x);
    glass *= 1.0 + 0.18 * sheen * rim * (0.4 + 0.6 * highs);
    // The border-distance gradient gives a bevel normal without another
    // Voronoi search. Negative relief reverses the light for recessed panes.
    vec2 grad = vec2(dFdx(v.x), dFdy(v.x));
    vec2 normal = grad * inversesqrt(max(dot(grad, grad), 0.000001));
    float bevel = 1.0 - smoothstep(edge, edge + BEVEL, v.x);
    vec2 light = vec2(cos(light_angle), sin(light_angle));
    glass *= 1.0 + 0.32 * relief * bevel * dot(normal, light);

    float lead = smoothstep(edge, edge + lead_softness, v.x);
    // Highs gently tint the lead rather than flashing the whole border white.
    vec3 litLead = lead_color + vec3(0.08, 0.11, 0.16) * highs * reactivity;
    vec3 col = mix(litLead, glass, lead);
    return vec4(col, 1.0);
}
