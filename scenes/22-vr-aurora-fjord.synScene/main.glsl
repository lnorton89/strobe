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

// Curtain `k`'s centre line meanders with z and drifts with time: the sum of
// three sine waves, whose sizes these are and whose pitches are WAVE_PITCH.
const vec3 WAVE_SIZE = vec3(70.0, 32.0, 12.0);
const vec3 WAVE_PITCH = vec3(0.006, 0.017, 0.043);

// Where curtain `k` starts along each wave.
vec3 curtainPhase(float k) {
    return k * 140.0 * WAVE_PITCH + k * vec3(2.1, 1.0, 0.0);
}

vec3 aurora(vec3 ro, vec3 rd) {
    if (rd.y < 0.015) {
        return vec3(0.0);
    }
    float t = auroraClock();
    float width = 24.0 * aurora_width;
    float perWidth2 = 1.0 / (width * width);
    float lift = clamp(syn_BassHits * reactivity, 0.0, 1.0) * 0.3;
    vec3 sum = vec3(0.0);
    float dh = AURORA_DEPTH / float(AURORA_STEPS);
    // The heights are evenly spaced, so the ray's z is too, and each wave's
    // phase moves on by a fixed angle a step: its (sin, cos) is turned on by
    // that angle rather than taken again. A curtain is the same waves from
    // another phase, which is a mix of the same sin and cos (D1151).
    float alongStep = dh / rd.y;
    float along = (aurora_height + 0.5 * dh - ro.y) / rd.y;
    vec3 wave = (ro.z + rd.z * along) * WAVE_PITCH + t * vec3(1.0, -1.7, 2.9);
    vec3 waveStep = rd.z * alongStep * WAVE_PITCH;
    vec3 sw = sin(wave);
    vec3 cw = cos(wave);
    vec3 ss = sin(waveStep);
    vec3 cs = cos(waveStep);
    vec3 sin1 = WAVE_SIZE * cos(curtainPhase(1.0));
    vec3 cos1 = WAVE_SIZE * sin(curtainPhase(1.0));
    vec3 sin2 = WAVE_SIZE * cos(curtainPhase(2.0));
    vec3 cos2 = WAVE_SIZE * sin(curtainPhase(2.0));
    for (int i = 0; i < AURORA_STEPS; i++) {
        float v = (float(i) + 0.5) / float(AURORA_STEPS);
        vec2 xz = ro.xz + rd.xz * along;
        // How far this point is from each curtain's centre line.
        vec3 d = vec3(xz.x) - vec3(dot(WAVE_SIZE, sw),
                                   dot(sin1, sw) + dot(cos1, cw),
                                   dot(sin2, sw) + dot(cos2, cw)) + vec3(-90.0, 0.0, 90.0);
        vec3 x2 = d * d * perWidth2;
        float light = 0.0;
        for (int k = 0; k < 3; k++) {
            if (float(k) >= curtains) {
                break;
            }
            // Past 12 the ribbon is under 1e-5: skip the noise it multiplies.
            // A `continue`, not an `if` round the rest, which Direct3D's
            // compiler flattens into always taking the noise.
            float near = k == 0 ? x2.x : (k == 1 ? x2.y : x2.z);
            if (near > 12.0) {
                continue;
            }
            // Fine rays down the curtain, flickering slowly.
            float rays = 0.35 + 0.65 * _noise(vec2(xz.y * 0.06 + float(k) * 7.0, t * 3.0 + v * 1.5));
            light += exp(-near) * rays;
        }
        if (light > 0.0) {
            // Curtains rise sharply from their lower edge and fade slowly up.
            float profile = smoothstep(0.0, 0.08, v) * pow(1.0 - v, 1.6);
            vec3 tint = mix(color_low, color_high, clamp(smoothstep(0.3, 0.85, v) + lift, 0.0, 1.0));
            // Far curtains are thinner on the sky: fade them with distance.
            sum += tint * (light * profile * exp(-along * 0.0005));
        }
        along += alongStep;
        vec3 next = sw * cs + cw * ss;
        cw = cw * cs - sw * ss;
        sw = next;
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
    // The mountains first: they hide the sky behind them, so nothing up there
    // is worked out for a pixel they cover. _fbm stays under 1, so no ridge is
    // higher than 0.18.
    float h = -1.0;
    if (e > -0.02 && e < 0.18 * mountains) {
        h = ridge(atan(rd.x, -rd.z));
    }
    if (e < h) {
        // Lit faintly by the aurora, snow on their tops.
        float below = (h - e) / max(h, 1e-3);
        float snow = smoothstep(0.75, 0.95, 1.0 - below) * smoothstep(0.05, 0.1, h);
        vec3 glow = mix(color_low, color_high, 0.3) * 0.05 * intensity;
        vec3 rock = vec3(0.006, 0.008, 0.014) + glow * (1.0 - below);
        return mix(rock, vec3(0.35, 0.4, 0.5) * (0.15 + glow * 4.0), snow);
    }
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
    return col + aurora(ro, rd);
}

vec3 shade(vec3 ro, vec3 rd) {
    // Above the horizon the sky itself, below it the sky the water mirrors:
    // one ray either way, so one call and one copy of the march to compile.
    vec3 base = vec3(0.0);
    float share = 1.0;
    if (rd.y < -1e-4) {
        float waterY = -water_depth;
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
        base = vec3(0.002, 0.004, 0.008);
        share = mix(0.25, 1.0, fresnel);
        ro = p;
        rd = r;
    }
    return base + sky(ro, rd) * share;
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
