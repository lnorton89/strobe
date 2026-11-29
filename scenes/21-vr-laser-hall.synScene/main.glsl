// Laser Hall (VR) — Strobe, made for VR's immersive mode (D578).
//
// strobe_VrOrigin() and strobe_VrDir() give each pixel's ray in metres
// (-z ahead, +y up, the origin where your head was when the headset
// started), one per eye. A ring of emitters stands hall_radius metres
// round you, 1.6 m above your head, each firing two beams.
//
// A beam is a half-line from its emitter to where it meets the floor. Its
// light in the haze comes from the closest approach of the eye's ray and
// that line, so each beam is exact at any distance and costs a handful of
// dot products: with 16 emitters, 32 beams a pixel and no ray marching.

const int MAX_EMITTERS = 16;
const float FAR = 60.0;

mat3 yaw(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat3(c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c);
}

float floorY() {
    return -floor_depth;
}

float emitterY() {
    return 1.6;
}

// The show's clock: steady time plus a push from the bass.
float clock() {
    return TIME * 0.6 * speed + syn_BassTime * 0.35 * reactivity;
}

vec3 emitterAt(float i, float count) {
    float a = 2.0 * PI * (i + 0.5) / count;
    return vec3(hall_radius * sin(a), emitterY(), -hall_radius * cos(a));
}

// Beam `k` (0 or 1) of emitter `i`: its direction, by the pattern.
vec3 beamDir(float i, float count, float k, vec3 e) {
    float t = clock();
    vec3 inward = normalize(vec3(-e.x, 0.0, -e.z));
    vec3 side = vec3(-inward.z, 0.0, inward.x);
    float sign = k < 0.5 ? -1.0 : 1.0;
    vec3 dir;
    if (pattern < 0.5) {
        // Fan: two beams swing across the room, tilted down onto the floor.
        float swing = sin(t + i * 0.7) * spread * 1.1 + sign * (0.15 + 0.35 * spread);
        dir = inward * cos(swing) + side * sin(swing) + vec3(0.0, -0.28, 0.0);
    } else if (pattern < 1.5) {
        // Tunnel: beams aim at a turning ring above you and one at your feet,
        // closing a cone of light around you.
        float a = 2.0 * PI * (i + 0.5) / count + t * 0.5 * sign;
        float r = 0.4 + 1.6 * spread;
        vec3 target = k < 0.5 ? vec3(r * sin(a), 3.2, -r * cos(a))
                              : vec3(r * 1.5 * sin(-a), floorY(), -r * 1.5 * cos(-a));
        dir = target - e;
    } else if (pattern < 2.5) {
        // Cross: each emitter aims across the hall at one the beat moves on.
        float across = floor(mod(syn_BeatTime * 0.5, count)) + count * 0.5 + sign * (1.0 + 3.0 * spread);
        vec3 other = emitterAt(mod(i + across, count), count);
        dir = other - e + vec3(0.0, -1.8 - 0.6 * sin(t + i), 0.0);
    } else {
        // Scan: beams sweep up and down the walls in a travelling wave.
        float lift = sin(t * 1.3 + i * 0.9 + sign) * (0.25 + 0.45 * spread) - 0.2;
        dir = inward + side * sign * (0.1 + 0.5 * spread) + vec3(0.0, lift, 0.0);
    }
    return normalize(dir);
}

vec3 beamColor(float i, float count) {
    float x = fract(i / count + syn_BeatTime * 0.125 * color_cycle);
    float tri = 1.0 - abs(2.0 * x - 1.0);
    return mix(color_a, color_b, smoothstep(0.2, 0.8, tri));
}

vec3 shade(vec3 ro, vec3 rd) {
    float count = emitters;
    float fy = floorY();
    float viewEnd = rd.y < -1e-4 ? (fy - ro.y) / rd.y : FAR;
    viewEnd = min(viewEnd, FAR);
    float hits = clamp(syn_BassHits * reactivity, 0.0, 1.5);
    float width = 0.012 * beam_width * (1.0 + 0.9 * hits);
    // Hits brighten the beams; they never blink, since a strobe that fills
    // a headset is a seizure risk.
    float blink = 1.0 + hit_flash * hits;

    vec3 col = vec3(0.0);
    vec3 floorPoint = ro + rd * viewEnd;
    vec3 spots = vec3(0.0);
    for (int n = 0; n < MAX_EMITTERS; n++) {
        float i = float(n);
        if (i >= count) {
            break;
        }
        vec3 e = emitterAt(i, count);
        vec3 tint = beamColor(i, count) * brightness * blink;
        for (int kk = 0; kk < 2; kk++) {
            float k = float(kk);
            vec3 b = beamDir(i, count, k, e);
            float beamEnd = b.y < -1e-4 ? (fy - e.y) / b.y : FAR;
            beamEnd = min(beamEnd, FAR);
            // Closest approach of the eye's ray (ro + s rd) and the beam
            // (e + t b), both unit directions.
            vec3 w0 = ro - e;
            float bd = dot(rd, b);
            float dw = dot(rd, w0);
            float bw = dot(b, w0);
            float denom = max(1.0 - bd * bd, 1e-5);
            float t = clamp((bw - bd * dw) / denom, 0.0, beamEnd);
            float s = clamp(dot(e + b * t - ro, rd), 0.0, viewEnd);
            float dist = length(ro + rd * s - (e + b * t));
            // Never thinner than a pixel at that distance.
            float wide = max(width * (1.0 + 0.02 * t), s * 0.0014);
            float core = exp(-dist * dist / (wide * wide)) * (width / wide);
            float glow = haze * 0.0025 / (dist * dist + 0.0025) * 0.08;
            float fade = exp(-t * 0.03);
            col += tint * (core * 1.8 + glow) * fade * (s > 0.0 ? 1.0 : 0.0);
            // Where it burns into the floor.
            if (b.y < -1e-4 && viewEnd < FAR) {
                vec3 hit = e + b * beamEnd;
                float d = length(floorPoint.xz - hit.xz);
                spots += tint * (exp(-d * d / (width * 8.0)) * 1.5 + 0.06 * exp(-d * 1.5));
            }
        }
        // The emitter's lens.
        vec3 toE = e - ro;
        float along = max(dot(toE, rd), 0.0);
        float miss = length(toE - rd * along);
        col += beamColor(i, count) * exp(-miss * miss / 0.003) * 1.2 * blink;
    }
    if (rd.y < -1e-4) {
        // A dark, slightly glossy floor with the beams' spots.
        float grid = 0.5 + 0.5 * smoothstep(0.96, 1.0, max(abs(cos(floorPoint.x * PI)), abs(cos(floorPoint.z * PI))));
        col += vec3(0.008, 0.008, 0.012) * grid + spots * exp(-viewEnd * 0.02);
    }
    // The haze itself, faintly lit by the room.
    col += mix(color_a, color_b, 0.5) * 0.012 * haze * (1.0 - exp(-viewEnd * 0.05));
    return col;
}

vec4 renderMain() {
    vec3 ro = strobe_VrOrigin();
    vec3 rd = strobe_VrDir();
    if (!strobe_VrActive()) {
        rd = yaw(TIME * 0.05 * screen_pan) * normalize(rd + vec3(0.0, 0.12, 0.0));
    }
    vec3 col = shade(ro, rd);
    col = col / (1.0 + col * 0.45);
    col = pow(col, vec3(0.9));
    return vec4(col, 1.0);
}
