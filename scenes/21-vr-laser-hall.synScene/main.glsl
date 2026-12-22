// Laser Hall (VR) — Strobe, made for VR's immersive mode (D761).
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

// Turns the pair (sin x, cos x) on by the angle whose pair is `by`.
vec2 turnBy(vec2 sc, vec2 by) {
    return vec2(sc.x * by.y + sc.y * by.x, sc.y * by.y - sc.x * by.x);
}

vec2 sinCos(float x) {
    return vec2(sin(x), cos(x));
}

// What every emitter's beams share, worked out once a pixel. The emitters'
// places on the ring and the pattern's phase both advance by a fixed angle
// from one emitter to the next, so the loop turns a (sin, cos) pair on
// instead of calling sin and cos for each beam (D1151).
struct Aim {
    vec2 phase;      // the first emitter's phase
    vec2 phaseStep;  // from one emitter to the next
    vec2 first;      // beam 0's own angle
    vec2 second;     // beam 1's own angle
};

Aim aimFor(float count) {
    float t = clock();
    Aim aim;
    if (pattern < 0.5) {
        aim.phase = sinCos(t);
        aim.phaseStep = sinCos(0.7);
        aim.second = sinCos(0.15 + 0.35 * spread);
        aim.first = vec2(-aim.second.x, aim.second.y);
    } else if (pattern < 1.5) {
        aim.phase = vec2(0.0, 1.0);
        aim.phaseStep = vec2(0.0, 1.0);
        aim.second = sinCos(t * 0.5);
        aim.first = vec2(-aim.second.x, aim.second.y);
    } else if (pattern < 2.5) {
        aim.phase = sinCos(t);
        aim.phaseStep = sinCos(1.0);
        float across = floor(mod(syn_BeatTime * 0.5, count)) + count * 0.5;
        float apart = 1.0 + 3.0 * spread;
        aim.first = sinCos(2.0 * PI * (across - apart) / count);
        aim.second = sinCos(2.0 * PI * (across + apart) / count);
    } else {
        aim.phase = sinCos(t * 1.3);
        aim.phaseStep = sinCos(0.9);
        aim.second = sinCos(1.0);
        aim.first = vec2(-aim.second.x, aim.second.y);
    }
    return aim;
}

// The two beams of the emitter at angle `ring` (sin, cos) on the ring, by
// the pattern: their directions, `phase` being this emitter's.
void beamDirs(vec2 ring, vec2 phase, Aim aim, out vec3 b0, out vec3 b1) {
    vec3 inward = vec3(-ring.x, 0.0, ring.y);
    vec3 side = vec3(-ring.y, 0.0, -ring.x);
    if (pattern < 0.5) {
        // Fan: two beams swing across the room, tilted down onto the floor.
        vec2 swing = sinCos(phase.x * spread * 1.1);
        vec2 s0 = turnBy(swing, aim.first);
        vec2 s1 = turnBy(swing, aim.second);
        b0 = inward * s0.y + side * s0.x + vec3(0.0, -0.28, 0.0);
        b1 = inward * s1.y + side * s1.x + vec3(0.0, -0.28, 0.0);
    } else if (pattern < 1.5) {
        // Tunnel: beams aim at a turning ring above you and one at your feet,
        // closing a cone of light around you.
        float r = 0.4 + 1.6 * spread;
        vec2 a0 = turnBy(ring, aim.first) * r;
        vec2 a1 = turnBy(ring, aim.second) * r * 1.5;
        vec3 e = vec3(hall_radius * ring.x, emitterY(), -hall_radius * ring.y);
        b0 = vec3(a0.x, 3.2, -a0.y) - e;
        b1 = vec3(-a1.x, floorY(), -a1.y) - e;
    } else if (pattern < 2.5) {
        // Cross: each emitter aims across the hall at one the beat moves on.
        vec2 o0 = (turnBy(ring, aim.first) - ring) * hall_radius;
        vec2 o1 = (turnBy(ring, aim.second) - ring) * hall_radius;
        float dip = -1.8 - 0.6 * phase.x;
        b0 = vec3(o0.x, dip, -o0.y);
        b1 = vec3(o1.x, dip, -o1.y);
    } else {
        // Scan: beams sweep up and down the walls in a travelling wave.
        float reach = 0.25 + 0.45 * spread;
        vec3 out1 = side * (0.1 + 0.5 * spread);
        b0 = inward - out1 + vec3(0.0, turnBy(phase, aim.first).x * reach - 0.2, 0.0);
        b1 = inward + out1 + vec3(0.0, turnBy(phase, aim.second).x * reach - 0.2, 0.0);
    }
    b0 = normalize(b0);
    b1 = normalize(b1);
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
    bool onFloor = rd.y < -1e-4 && viewEnd < FAR;
    Aim aim = aimFor(count);
    vec2 phase = aim.phase;
    vec2 ring = sinCos(PI / count);
    vec2 ringStep = sinCos(2.0 * PI / count);
    for (int n = 0; n < MAX_EMITTERS; n++) {
        float i = float(n);
        if (i >= count) {
            break;
        }
        vec3 e = vec3(hall_radius * ring.x, emitterY(), -hall_radius * ring.y);
        vec3 lens = beamColor(i, count) * blink;
        vec3 tint = lens * brightness;
        vec3 b0;
        vec3 b1;
        beamDirs(ring, phase, aim, b0, b1);
        vec3 w0 = ro - e;
        float dw = dot(rd, w0);
        for (int kk = 0; kk < 2; kk++) {
            vec3 b = kk == 0 ? b0 : b1;
            float beamEnd = b.y < -1e-4 ? (fy - e.y) / b.y : FAR;
            beamEnd = min(beamEnd, FAR);
            // Closest approach of the eye's ray (ro + s rd) and the beam
            // (e + t b), both unit directions.
            float bd = dot(rd, b);
            float bw = dot(b, w0);
            float denom = max(1.0 - bd * bd, 1e-5);
            float t = clamp((bw - bd * dw) / denom, 0.0, beamEnd);
            float s = clamp(t * bd - dw, 0.0, viewEnd);
            // Behind you there is no light to add.
            if (s > 0.0) {
                vec3 apart = w0 + rd * s - b * t;
                float dist2 = dot(apart, apart);
                // Never thinner than a pixel at that distance.
                float wide = max(width * (1.0 + 0.02 * t), s * 0.0014);
                float light = haze * 0.0002 / (dist2 + 0.0025);
                // Past four widths the core is under 2e-7: skip it.
                if (dist2 < 16.0 * wide * wide) {
                    light += exp(-dist2 / (wide * wide)) * (width / wide) * 1.8;
                }
                col += tint * light * exp(-t * 0.03);
            }
            // Where it burns into the floor.
            if (onFloor && b.y < -1e-4) {
                vec2 off = floorPoint.xz - e.xz - b.xz * beamEnd;
                float d2 = dot(off, off);
                float spot = 0.06 * exp(-sqrt(d2) * 1.5);
                if (d2 < width * 128.0) {
                    spot += exp(-d2 / (width * 8.0)) * 1.5;
                }
                spots += tint * spot;
            }
        }
        // The emitter's lens, nothing past 22 cm from its middle.
        vec3 miss = w0 + rd * max(-dw, 0.0);
        float miss2 = dot(miss, miss);
        if (miss2 < 0.048) {
            col += lens * exp(-miss2 / 0.003) * 1.2;
        }
        ring = turnBy(ring, ringStep);
        phase = turnBy(phase, aim.phaseStep);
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
