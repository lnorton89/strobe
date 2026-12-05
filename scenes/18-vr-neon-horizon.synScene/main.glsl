// Neon Horizon (VR) — Strobe, made for VR's immersive mode (D761).
//
// Every pixel is a ray. strobe_VrOrigin() and strobe_VrDir() give it in
// metres (-z ahead, +y up, the origin where your head was when the headset
// started), one ray per eye, so the grid, the bars and the sun sit at their
// true depths and move as your head does. On a screen they are Strobe's
// forward camera at the origin, which this scene turns slowly (screen_pan)
// so a projector sees the whole ring.
//
// Nothing is ray-marched: the floor is a plane, the bars a cylinder, the
// sun and the mountains directions. That keeps it sharp at 90 Hz per eye.

#ifdef GL_ES
#define SPEC(x) texture(syn_Spectrum, vec2(x, 0.5)).r
#else
#define SPEC(x) texture(syn_Spectrum, x).r
#endif

const float BARS = 64.0;

const vec3 UP = vec3(0.0, 1.0, 0.0);

// A turn about +y by `a` radians.
mat3 yaw(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat3(c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c);
}

vec3 sunDir() {
    return normalize(vec3(0.0, 0.11, -1.0));
}

// The far mountains' height, as a sine of elevation, round the horizon.
float ridge(float azimuth) {
    float a = azimuth * 2.2;
    float h = 0.5 * _fbm(vec2(a, 3.7), 4.0) + 0.5 * _fbm(vec2(a * 2.3, 9.1), 3.0);
    // Lower straight ahead, so the sun stands clear of them.
    float valley = 0.35 + 0.65 * smoothstep(0.15, 0.9, abs(sin(azimuth * 0.5)));
    return (0.012 + 0.11 * h * h) * valley * mountains;
}

vec3 skyColor(vec3 rd, float flash) {
    float e = rd.y;
    vec3 top = sky_color * 0.25;
    vec3 horizon = mix(vec3(1.0, 0.32, 0.22), grid_color, 0.25);
    vec3 c = mix(horizon, top, pow(clamp(e * 2.4, 0.0, 1.0), 0.55));
    c += sky_color * 0.35 * flash * smoothstep(0.0, 0.6, e);

    // Stars on a grid of directions, twinkling, fading into the haze.
    vec2 sph = vec2(atan(rd.x, -rd.z), asin(clamp(rd.y, -1.0, 1.0))) * 70.0;
    vec2 cell = floor(sph);
    vec3 rnd = _hash32(cell);
    if (rnd.z > 1.0 - 0.16 * stars) {
        vec2 f = fract(sph) - 0.25 - 0.5 * rnd.xy;
        float twinkle = 0.65 + 0.35 * sin(TIME * (2.0 + 3.0 * rnd.x) + rnd.y * 40.0);
        float star = smoothstep(0.16, 0.0, length(f)) * twinkle;
        c += vec3(0.85, 0.9, 1.0) * star * smoothstep(0.04, 0.35, e) * (1.0 + 0.8 * syn_HighLevel * reactivity);
    }

    // The sun: a disc with bands cut through its lower half.
    vec3 s = sunDir();
    vec3 right = vec3(1.0, 0.0, 0.0);
    vec3 sup = normalize(cross(right, s));
    float facing = dot(rd, s);
    if (facing > 0.0) {
        float radius = sun_size * (1.0 + 0.05 * syn_BassLevel * reactivity);
        vec2 sp = vec2(dot(rd, right), dot(rd, sup)) / radius;
        float d = length(sp);
        float aa = fwidth(d) + 1e-4;
        float disc = 1.0 - smoothstep(1.0 - aa, 1.0 + aa, d);
        float band = fract(sp.y * 5.0 - TIME * 0.35);
        float gap = clamp(0.12 - sp.y * 0.65, 0.0, 0.75);
        float cut = sp.y < 0.25 && sun_bands > 0.5 ? smoothstep(gap - 0.04, gap + 0.04, band) : 1.0;
        vec3 sunCol = mix(vec3(1.0, 0.18, 0.55), vec3(1.0, 0.92, 0.35), clamp(sp.y * 0.5 + 0.5, 0.0, 1.0));
        c = mix(c, sunCol * (1.3 + 0.6 * flash), disc * cut);
        c += sunCol * 0.45 * exp(-max(d - 1.0, 0.0) * 2.5) * (1.0 - disc * cut) * glow;
    }

    // The mountains, in front of the sun.
    float azimuth = atan(rd.x, -rd.z);
    float h = ridge(azimuth);
    if (e < h && e > -0.01) {
        float depth = (h - e) / max(h, 1e-3);
        float aa = fwidth(e) * 1.5 + 1e-4;
        float edge = exp(-(h - e) / (aa * 3.0));
        float contour = 1.0 - smoothstep(0.0, aa * 2.0, abs(fract((h - e) * 55.0) - 0.5) / 55.0);
        vec3 rock = vec3(0.025, 0.008, 0.05) + grid_color * 0.12 * contour * (1.0 - depth);
        c = rock + grid_color * edge * (0.9 + 0.6 * flash) * glow;
    }
    return c;
}

// The ring of bars: the far side of a cylinder of radius ring_radius about
// the vertical through the origin. Returns colour and coverage; `t` is how
// far along the ray it stands, or -1 for a miss.
vec4 bars(vec3 ro, vec3 rd, float floorY, out float t) {
    t = -1.0;
    float a = dot(rd.xz, rd.xz);
    float b = dot(ro.xz, rd.xz);
    float c = dot(ro.xz, ro.xz) - ring_radius * ring_radius;
    float disc = b * b - a * c;
    if (a < 1e-6 || disc < 0.0) {
        return vec4(0.0);
    }
    t = (-b + sqrt(disc)) / a;
    if (t <= 0.0) {
        return vec4(0.0);
    }
    vec3 p = ro + t * rd;
    float s = (atan(p.x, -p.z) / (2.0 * PI) + 0.5) * BARS;
    float index = floor(s);
    // Bass straight ahead, the highs behind you, mirrored left and right.
    float k = abs(index + 0.5 - 0.5 * BARS) / (0.5 * BARS);
    float level = SPEC(0.015 + 0.85 * pow(1.0 - k, 1.6));
    float height = 0.12 + (0.35 + 2.6 * level * reactivity) * bar_height;
    float y = p.y - floorY;
    float fs = fwidth(s) + 1e-4;
    float across = 1.0 - smoothstep(0.31 - fs, 0.31 + fs, abs(fract(s) - 0.5));
    float fy = fwidth(y) + 1e-4;
    float along = (1.0 - smoothstep(height - fy, height + fy, y)) * smoothstep(-fy, fy, y);
    float cover = across * along;
    vec3 col = mix(bar_color, grid_color, 1.0 - k);
    // Lit segments, like an LED strip, and a hot cap.
    float segment = 0.55 + 0.45 * smoothstep(0.1, 0.3, abs(fract(y * 6.0) - 0.5));
    float cap = smoothstep(height - 0.12, height, y);
    col *= (0.55 + 1.5 * cap) * segment * glow;
    return vec4(col, cover);
}

vec3 shade(vec3 ro, vec3 rd) {
    float flash = clamp(syn_BassHits * reactivity, 0.0, 1.5);
    // The floor is below where the head started, so it stays put as you
    // crouch or stand: measured from the origin, not the eye.
    float floorY = -floor_depth;
    float barT;
    vec4 bar = bars(ro, rd, floorY, barT);

    vec3 col;
    float floorT = rd.y < -1e-4 ? (floorY - ro.y) / rd.y : -1.0;
    if (floorT > 0.0) {
        vec3 p = ro + rd * floorT;
        float travel = flow * (TIME * 1.2 + syn_BassTime * 1.5 * reactivity);
        vec2 g = (p.xz + vec2(0.0, travel)) / cell_size;
        vec2 fw = fwidth(g) + 1e-5;
        vec2 d = abs(fract(g - 0.5) - 0.5);
        const float w = 0.025;
        vec2 l = 1.0 - smoothstep(vec2(w) - fw, vec2(w) + fw, d);
        float line = max(l.x, l.y);
        // Far away a cell is under a pixel: show its average instead.
        float blur = smoothstep(0.15, 0.6, max(fw.x, fw.y));
        line = mix(line, 4.0 * w, blur);
        float halo = exp(-min(d.x, d.y) * 18.0) * (1.0 - blur);
        vec3 lines = grid_color * (line * 1.6 + halo * 0.35) * (0.8 + 0.9 * syn_BassLevel * reactivity) * glow;
        // A wet sheen: the sun and the sky in the floor.
        vec3 r = reflect(rd, UP);
        float fresnel = 0.04 + 0.6 * pow(1.0 - abs(rd.y), 5.0);
        vec3 sheen = skyColor(r, flash) * fresnel * reflections;
        // The bars in the floor, under the near ones.
        float reflT;
        vec4 mirrored = bars(p, r, floorY, reflT);
        sheen += mirrored.rgb * mirrored.a * 0.7 * reflections;
        col = vec3(0.012, 0.004, 0.025) + lines + sheen;
        // Haze towards the horizon.
        float haze = 1.0 - exp(-floorT * 0.025);
        col = mix(col, skyColor(vec3(rd.x, 0.0, rd.z), flash) * 0.8, haze);
    } else {
        col = skyColor(rd, flash);
    }
    if (barT > 0.0 && (floorT < 0.0 || barT < floorT)) {
        col = mix(col, bar.rgb, bar.a);
    }
    return col;
}

vec4 renderMain() {
    vec3 ro = strobe_VrOrigin();
    vec3 rd = strobe_VrDir();
    if (!strobe_VrActive()) {
        // On a screen: a little above the floor's eye line, turning slowly.
        rd = yaw(TIME * 0.06 * screen_pan * PI) * normalize(rd + vec3(0.0, -0.08, 0.0));
    }
    vec3 col = shade(ro, rd);
    // Filmic shoulder, so the hot cores roll off instead of clipping.
    col = col / (1.0 + col * 0.55);
    col = pow(col, vec3(0.92));
    return vec4(col, 1.0);
}
