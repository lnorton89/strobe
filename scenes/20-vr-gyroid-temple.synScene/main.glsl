// Gyroid Temple (VR) — Strobe, made for VR's immersive mode (D761).
//
// strobe_VrOrigin() and strobe_VrDir() give each pixel's ray in metres
// (-z ahead, +y up, the origin where your head was when the headset
// started), one per eye. The lattice is a gyroid surface thickened into
// walls, with a sphere of `chamber` metres carved out around the origin so
// you stand in open space and the walls rise around you at their true
// depth. On a screen the rays are Strobe's forward camera, turned slowly by
// screen_pan.
//
// Each beat, a ring of light leaves the origin and runs out through the
// walls; the bass hit that comes with it sets how bright.
//
// Two passes. Rays side by side cross the same open air in the same steps, so
// a quarter-size pass (`air`) marches one ray for each 4x4 block of pixels as
// far as the whole block is certainly clear, and the full-size pass carries
// on from there, with that ray's step count. The walls are still found, and
// shaded, pixel by pixel (D1152).

const int STEPS = 96;
const float FAR = 36.0;

mat3 yaw(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat3(c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c);
}

// The lattice's slow turn, about a tilted axis.
mat3 latticeTurn() {
    float a = TIME * 0.02 * turn;
    vec3 k = normalize(vec3(0.3, 1.0, 0.2));
    float c = cos(a);
    float s = sin(a);
    float t = 1.0 - c;
    return mat3(
        t * k.x * k.x + c, t * k.x * k.y + s * k.z, t * k.x * k.z - s * k.y,
        t * k.x * k.y - s * k.z, t * k.y * k.y + c, t * k.y * k.z + s * k.x,
        t * k.x * k.z + s * k.y, t * k.y * k.z - s * k.x, t * k.z * k.z + c);
}

float gyroid(vec3 p, float scale) {
    vec3 q = p * scale;
    return dot(sin(q), cos(q.zxy)) / scale;
}

// The lattice's surface: a gyroid, Schwarz's P surface or the diamond
// surface, by the `structure` control. All three are triply periodic and
// split space into two connected halves, so there is always a way through.
float surface(vec3 p, float scale) {
    vec3 q = p * scale;
    if (structure < 0.5) {
        return dot(sin(q), cos(q.zxy)) / scale;
    }
    if (structure < 1.5) {
        return (cos(q.x) + cos(q.y) + cos(q.z)) * 0.6 / scale;
    }
    vec3 s = sin(q);
    vec3 c = cos(q);
    return (s.x * s.y * s.z + s.x * c.y * c.z + c.x * s.y * c.z + c.x * c.y * s.z) / scale;
}

float wallThickness() {
    return thickness * (1.0 + 0.45 * syn_BassLevel * reactivity);
}

// Distance to the walls, a little under-estimated so the march is safe. `q`
// is in the lattice's own frame, which turns about the origin, so its length
// is the distance from you there too.
float map(vec3 q) {
    float g = abs(surface(q, lattice)) - wallThickness();
    // A second, finer gyroid etched into the first.
    g += 0.035 * gyroid(q + 1.7, lattice * 3.1);
    // Near you the walls thin away to nothing, so the chamber has rounded
    // ends rather than cut faces.
    g += (1.0 - smoothstep(chamber, chamber + 2.2, length(q))) * 0.9;
    return g * 0.55;
}

// The surface's normal in the lattice's frame, from four taps. The loop's
// start is always zero, but the compiler cannot see that, so it keeps one
// copy of map() rather than four (D1086).
vec3 normalAt(vec3 q) {
    vec3 n = vec3(0.0);
    for (int i = int(min(TIME, 0.0)); i < 4; i++) {
        vec3 k = i == 0 ? vec3(1.0, -1.0, -1.0)
               : (i == 1 ? vec3(-1.0, -1.0, 1.0)
               : (i == 2 ? vec3(-1.0, 1.0, -1.0) : vec3(1.0)));
        n += k * map(q + k * 0.003);
    }
    return normalize(n);
}

// The quarter-size pass: how far this block of pixels' rays are all clear of
// the walls (x), the steps that took (y) and the nearest miss on the way (z).
vec4 openAir(vec3 ro, vec3 rd) {
    // How far apart the block's corner rays and its middle one are, for each
    // metre out.
    float apart = 0.55 * (length(dFdx(rd)) + length(dFdy(rd)));
    mat3 turnM = latticeTurn();
    vec3 qo = turnM * ro;
    vec3 qd = turnM * rd;
    vec3 clear = vec3(0.0, 0.0, 1e3);
    vec3 here = clear;
    for (int i = 0; i < STEPS; i++) {
        float d = map(qo + qd * here.x);
        if (d <= here.x * apart || here.x > FAR) {
            break;
        }
        clear = here;
        here = vec3(here.x + d, here.y + 1.0, min(here.z, d / max(here.x, 0.3)));
    }
    return vec4(clear, 1.0);
}

// Thin-film colours: a cosine palette across the view angle.
vec3 iridescent(float x) {
    return 0.5 + 0.5 * cos(2.0 * PI * (x + vec3(0.0, 0.33, 0.67) + tint));
}

vec3 shade(vec3 ro, vec3 rd) {
    mat3 turnM = latticeTurn();
    vec3 fogColor = mix(vec3(0.01, 0.02, 0.04), iridescent(0.6) * 0.06, 0.5);
    vec3 qo = turnM * ro;
    vec3 qd = turnM * rd;
    vec4 clear = texelFetch(air, ivec2(_uv * vec2(textureSize(air, 0))), 0);
    float t = clear.x;
    float steps = clear.y;
    float nearest = clear.z;
    bool hit = false;
    float rest = 0.0;
    for (int i = int(clear.y); i < STEPS; i++) {
        float d = map(qo + qd * t);
        nearest = min(nearest, d / max(t, 0.3));
        if (d < 0.0008 * (1.0 + t)) {
            // What the threshold left between here and the wall.
            rest = d;
            hit = true;
            break;
        }
        t += d;
        steps += 1.0;
        if (t > FAR) {
            break;
        }
    }
    // The ring of light: out from the origin once a beat.
    float beat = fract(syn_BeatTime);
    float ringRadius = chamber + beat * 14.0;
    float ringPower = (1.0 - beat) * (0.35 + 1.2 * clamp(syn_BassHits * reactivity, 0.0, 1.5)) * ring_power;

    vec3 col;
    if (hit) {
        vec3 n = normalAt(qo + qd * t) * turnM;
        float facing = max(dot(n, -rd), 0.0);
        // Rest the point on the wall, not wherever the threshold caught it, so
        // blocks that started at different depths agree. Not at a grazing
        // angle, where that would run on past the rim.
        t += rest * smoothstep(0.15, 0.4, facing);
        vec3 p = ro + rd * t;
        vec3 q = qo + qd * t;
        vec3 film = iridescent(facing * 0.9 + 0.12 * length(p) + (0.05 * syn_MidTime + 0.02 * TIME) * color_speed);
        // Light from where you stand, falling off, plus a cool fill.
        vec3 toEye = normalize(ro - p);
        float key = max(dot(n, toEye), 0.0) / (1.0 + 0.07 * t * t);
        float fill = 0.5 + 0.5 * n.y;
        float occlusion = 1.0 - steps / float(STEPS);
        float spec = pow(facing, 48.0) / (1.0 + 0.08 * t * t);
        col = film * (0.03 + 0.95 * key) * occlusion * occlusion + vec3(0.012, 0.025, 0.045) * fill;
        col += vec3(1.0, 0.95, 0.9) * spec * 0.6 * glint * occlusion;
        // Rim light catches every edge.
        col += film * pow(1.0 - facing, 4.0) * 0.3;
        // Veins: where a second field crosses zero on the surface.
        float vein = abs(dot(cos(q * lattice * 2.0), sin(q.yzx * lattice * 2.0)));
        float fv = fwidth(vein) + 1e-3;
        float line = 1.0 - smoothstep(0.0, 0.06 + fv, vein);
        float pulse = 0.55 + 0.45 * sin(length(p) * 1.5 - (TIME * 2.0 + syn_BassTime * 2.0) * vein_speed);
        col += iridescent(0.15 + length(p) * 0.03) * line * pulse * veins * (0.8 + 1.2 * syn_HighLevel * reactivity);
        // The beat's ring, lighting the walls it passes.
        float shell = exp(-abs(length(p) - ringRadius) * 1.6);
        col += iridescent(0.8 + beat * 0.3) * shell * ringPower * 2.4;
        // Into the fog with distance.
        float haze = 1.0 - exp(-t * t * 0.0025 * (0.2 + 2.0 * fog));
        col = mix(col, fogColor, haze);
    } else {
        col = fogColor;
    }
    // A soft glow near the walls the ray grazed.
    col += iridescent(0.5) * 0.04 * exp(-nearest * 40.0) * (1.0 - float(hit));
    return col;
}

vec4 renderMain() {
    vec3 ro = strobe_VrOrigin();
    vec3 rd = strobe_VrDir();
    if (!strobe_VrActive()) {
        rd = yaw(TIME * 0.05 * screen_pan) * rd;
    }
    if (PASSINDEX == 0) {
        return openAir(ro, rd);
    }
    vec3 col = shade(ro, rd);
    col = col / (1.0 + col * 0.5);
    col = pow(col, vec3(0.9));
    return vec4(col, 1.0);
}
