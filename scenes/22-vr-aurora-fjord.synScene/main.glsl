// Aurora Fjord (VR) — Strobe, made for VR's immersive mode (D761).
//
// strobe_VrOrigin() and strobe_VrDir() give each pixel's ray in metres
// (-z ahead, +y up, the origin where your head was when the headset
// started), one per eye. The water is water_depth metres below that.
//
// The aurora lives in a layer from aurora_height up a further 120 m. The
// ray is stopped at AURORA_STEPS heights through it, and at each the
// curtains are a ribbon that meanders across the sky, so looking up you see
// folds one behind another. The mountains and the stars are directions (they
// are far enough that the eyes agree about them); the water reflects all of
// it through ripples.

const int AURORA_STEPS = 28;
const float AURORA_DEPTH = 120.0;

mat3 yaw(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat3(c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c);
}

float auroraClock() {
    return TIME * 0.12 * aurora_speed + syn_MidTime * 0.08 * reactivity;
}

// How far a point of the sky (metres, x and z) is from curtain `k`'s
// centre line, which meanders with z and drifts with time.
float curtainOffset(vec2 xz, float k, float t) {
    float z = xz.y + k * 140.0;
    float line = 70.0 * sin(z * 0.006 + t + k * 2.1)
               + 32.0 * sin(z * 0.017 - t * 1.7 + k)
               + 12.0 * sin(z * 0.043 + t * 2.9);
    return xz.x - line + (k - 1.0) * 90.0;
}

vec3 aurora(vec3 ro, vec3 rd) {
    if (rd.y < 0.015) {
        return vec3(0.0);
    }
    float t = auroraClock();
    float width = 24.0 * aurora_width;
    float lift = clamp(syn_BassHits * reactivity, 0.0, 1.0) * 0.3;
    vec3 sum = vec3(0.0);
    float dh = AURORA_DEPTH / float(AURORA_STEPS);
    for (int i = 0; i < AURORA_STEPS; i++) {
        float v = (float(i) + 0.5) / float(AURORA_STEPS);
        float h = aurora_height + v * AURORA_DEPTH;
        float along = (h - ro.y) / rd.y;
        vec2 xz = ro.xz + rd.xz * along;
        // Curtains rise sharply from their lower edge and fade slowly up.
        float profile = smoothstep(0.0, 0.08, v) * pow(1.0 - v, 1.6);
        float light = 0.0;
        for (int k = 0; k < 3; k++) {
            if (float(k) >= curtains) {
                break;
            }
            float d = curtainOffset(xz, float(k), t);
            float x2 = d * d / (width * width);
            // Past 16 the ribbon is under 1e-7: skip the noise it multiplies.
            if (x2 > 16.0) {
                continue;
            }
            float ribbon = exp(-x2);
            // Fine rays down the curtain, flickering slowly.
            float rays = 0.35 + 0.65 * _noise(vec2(xz.y * 0.06 + float(k) * 7.0, t * 3.0 + v * 1.5));
            light += ribbon * rays;
        }
        vec3 tint = mix(color_low, color_high, clamp(smoothstep(0.3, 0.85, v) + lift, 0.0, 1.0));
        // Far curtains are thinner on the sky: fade them with distance.
        sum += tint * light * profile * exp(-along * 0.0005);
    }
    float mids = 0.7 + 0.8 * syn_MidLevel * reactivity;
    return sum * dh * 0.035 * intensity * mids;
}

// The mountains' height above the horizon, as a sine of elevation.
float ridge(float azimuth) {
    float a = azimuth * 1.7;
    float h = _fbm(vec2(a, 1.3), 5.0);
    return (0.02 + 0.16 * h * h) * mountains;
}

vec3 sky(vec3 ro, vec3 rd) {
    float e = rd.y;
    vec3 col = mix(vec3(0.012, 0.02, 0.045), vec3(0.002, 0.003, 0.012), clamp(e * 2.0, 0.0, 1.0));
    // Stars, from a grid of directions on the cube.
    vec3 s = rd * 150.0;
    vec3 cell = floor(s);
    vec3 rnd = _hash33(cell);
    if (rnd.x > 1.0 - 0.12 * stars && e > 0.0) {
        vec3 centre = cell + 0.3 + 0.4 * rnd;
        float d = length(s - centre - rd * dot(centre - s, rd));
        float twinkle = 0.7 + 0.3 * sin(TIME * (1.0 + 3.0 * rnd.y) + rnd.z * 50.0);
        col += vec3(0.8, 0.85, 1.0) * smoothstep(0.12, 0.0, d) * twinkle * (0.4 + rnd.z);
    }
    vec3 lights = aurora(ro, rd);
    col += lights;
    // The mountains, lit faintly by the aurora, snow on their tops.
    float azimuth = atan(rd.x, -rd.z);
    float h = ridge(azimuth);
    if (e < h && e > -0.02) {
        float below = (h - e) / max(h, 1e-3);
        float snow = smoothstep(0.75, 0.95, 1.0 - below) * smoothstep(0.05, 0.1, h);
        vec3 glow = mix(color_low, color_high, 0.3) * 0.05 * intensity;
        vec3 rock = vec3(0.006, 0.008, 0.014) + glow * (1.0 - below);
        col = mix(rock, vec3(0.35, 0.4, 0.5) * (0.15 + glow * 4.0), snow);
    }
    return col;
}

vec3 shade(vec3 ro, vec3 rd) {
    float waterY = -water_depth;
    if (rd.y >= -1e-4) {
        return sky(ro, rd);
    }
    float tw = (waterY - ro.y) / rd.y;
    vec3 p = ro + rd * tw;
    // Ripples: a few travelling waves, stirred by the bass.
    float amp = ripples * (0.012 + 0.025 * syn_BassLevel * reactivity);
    vec2 q = p.xz;
    float tt = TIME * 0.8;
    vec2 slope = amp * (vec2(cos(q.x * 1.3 + tt), 0.0) * 1.3
                      + vec2(0.0, cos(q.y * 1.7 - tt * 1.2)) * 1.7
                      + vec2(cos(dot(q, vec2(0.7, 0.6)) * 2.3 + tt * 1.6)) * vec2(0.7, 0.6) * 2.3);
    // Far ripples are under a pixel: flatten them out.
    slope *= exp(-tw * 0.02);
    vec3 n = normalize(vec3(-slope.x, 1.0, -slope.y));
    vec3 r = reflect(rd, n);
    r.y = abs(r.y);
    float fresnel = 0.02 + 0.98 * pow(1.0 - max(dot(-rd, n), 0.0), 5.0);
    vec3 water = vec3(0.002, 0.004, 0.008) + sky(p, r) * mix(0.25, 1.0, fresnel);
    return water;
}

vec4 renderMain() {
    vec3 ro = strobe_VrOrigin();
    vec3 rd = strobe_VrDir();
    if (!strobe_VrActive()) {
        // On a screen: look up into the sky a little, turning slowly.
        rd = yaw(TIME * 0.04 * screen_pan) * normalize(rd + vec3(0.0, 0.32, 0.0));
    }
    vec3 col = shade(ro, rd);
    col = col / (1.0 + col * 0.5);
    col = pow(col, vec3(0.88));
    return vec4(col, 1.0);
}
