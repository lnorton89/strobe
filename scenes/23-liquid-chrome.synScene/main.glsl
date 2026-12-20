// Liquid Chrome: heavy blobs of mercury drifting in zero gravity, merging and
// splitting, in a dark photographer's studio.
//
// SUBJECT. Four big bodies and six small droplets, all smooth-unioned into
// one signed-distance field that lives inside a bounding sphere, so a ray
// that misses the metal costs nothing. The metal is opaque: a perfect mirror
// of a bright photographer's studio, analytic and evaluated in the reflected
// direction (pale walls rising to a bright ceiling over a black glossy floor
// with a hard horizon, softboxes, neon tubes, black flags that cut hard bars
// through the reflection), with an edge width taken from the surface
// curvature, so a tube stays crisp on a big body and melts to a smear on a
// tiny droplet instead of crawling. Near the silhouette the reflection
// eases toward a soft room tone so no thin dark or coloured outline forms.
// The thin-film tint is off by default (`film`).
//
// MUSIC. Kicks push two springs that fling the droplets away from their
// bodies and let them fall back, overshooting; bass sets the amplitude of
// travelling surface waves and their speed; mids quicken the drift; highs
// shimmer the film. Nothing is jumped: the clock pass integrates every rate.
//
// THE DROP. The `slam` bang gathers every body into one perfect mirror
// sphere, holds it spinning in the studio, then bursts it outward on the
// same springs. Everything is a function of the seconds since the press.
//
// Two passes: a four-texel float clock (time, drop age, springs, wave phase),
// then the panel.

const float TAU = 6.2831853;
const int NB = 4;
const int ND = 6;
const float GATHER_T = 1.1;   // seconds for the bodies to slam together
const float BURST_T = 3.9;    // seconds after the press when the sphere bursts
const float CLOUD_R = 2.35;   // radius of the bounding sphere

float stepDt(float prevTime) {
    float d = TIME - prevTime;
    return (d > 0.0 && d < 0.2) ? d : 1.0 / 60.0;
}

float kickLevel() {
    return clamp(syn_BassHits, 0.0, 1.0) * reactivity;
}

mat2 rot(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
}

// The slam as numbers: how far the bodies have gathered (0 to 1) and how far
// the burst has pushed them out.
void slamShape(float age, out float g, out float push) {
    float inRamp = smoothstep(0.0, GATHER_T, age);
    inRamp = inRamp * inRamp * (3.0 - 2.0 * inRamp);
    float ar = age - BURST_T;
    g = inRamp * (1.0 - smoothstep(0.0, 0.18, ar));
    push = ar > 0.0 ? 0.85 * (1.0 - exp(-ar * 7.0)) * exp(-ar * 1.6) : 0.0;
}

vec4 bodyAt(int j, float t, float g, float push) {
    float fj = float(j);
    vec3 h = vec3(_hash12(vec2(fj, 1.7)), _hash12(vec2(fj, 5.3)), _hash12(vec2(fj, 9.1)));
    vec3 o = vec3((fj - 1.5) * 0.40 + 0.46 * sin(t * (0.50 + 0.40 * h.x) + h.x * TAU),
                  0.30 * sin(t * (0.60 + 0.50 * h.y) + h.y * TAU),
                  0.50 * sin(t * (0.40 + 0.40 * h.z) + h.z * TAU));
    vec3 c = o * (1.0 - g) + normalize(o + vec3(0.0, 0.0, 0.02)) * push;
    return vec4(c, (0.30 + 0.10 * h.x) * massAmt);
}

// Sphere number idx: the bodies first, then the droplets that ride them.
vec4 sphereAt(int idx, float t, float g, float push, float x1, float x2) {
    if (idx < NB) { return bodyAt(idx, t, g, push); }
    int j = idx - NB;
    float fj = float(j) + 11.0;
    int a = j - (j / NB) * NB;
    vec4 body = bodyAt(a, t, g, push);
    vec3 h = vec3(_hash12(vec2(fj, 2.9)), _hash12(vec2(fj, 6.1)), _hash12(vec2(fj, 8.3)));
    float th = h.x * TAU + t * 0.3 * (h.y - 0.5);
    float ph = (h.y - 0.5) * 2.4;
    vec3 dir = vec3(cos(ph) * cos(th), sin(ph), cos(ph) * sin(th));
    float sp = h.y > 0.5 ? x2 : x1;
    float ext = 0.5 * (max(sp, 0.0) + 0.3 * min(sp, 0.0)) * (0.6 + 0.8 * h.z) * (1.0 - g);
    float base = body.w + 0.01 + 0.30 * h.z;
    return vec4(body.xyz + dir * (base + ext * dropletAmt), (0.045 + 0.06 * h.x) * dropletAmt * (1.0 - g));
}

// Texel 0: x last scene time, y drift time, z seconds since the slam, w the
//          bang counter's target.
// Texel 1: x, y first droplet spring (position, velocity); z, w a stiffer one.
// Texel 2: x wave phase, y studio yaw.
// Texels 3 to 12: the ten spheres, centre and radius, worked out once
// here instead of once per pixel.
vec4 clockPass() {
    vec4 prev0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 prev1 = texelFetch(clock, ivec2(1, 0), 0);
    vec4 prev2 = texelFetch(clock, ivec2(2, 0), 0);
    float bangCounter = slam;
    float tgt = ceil(bangCounter - 0.02);
    int i = int(_xy.x);
    bool fresh = prev0.x <= 0.0;
    float dt = fresh ? 1.0 / 60.0 : stepDt(prev0.x);
    float sdt = min(dt, 0.033);
    float mid = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    float age = fresh ? 100.0 : (tgt > prev0.w + 0.5 ? 0.0 : min(prev0.z + dt, 100.0));
    float flowT = fresh ? TIME * speed * 0.5 : prev0.y + dt * speed * (1.0 + 0.8 * mid);
    if (i == 0) { return vec4(TIME, flowT, age, tgt); }
    float kick = kickLevel();
    float burst = (!fresh && prev0.z < BURST_T && age >= BURST_T) ? 1.0 : 0.0;
    float x1 = prev1.x;
    float v1 = prev1.y;
    float x2 = prev1.z;
    float v2 = prev1.w;
    if (!fresh) {
        v1 += (-70.0 * x1 - 5.0 * v1 + 80.0 * kick) * sdt + 9.0 * burst;
        v2 += (-150.0 * x2 - 7.5 * v2 + 55.0 * kick) * sdt + 6.0 * burst;
        x1 = clamp(x1 + v1 * sdt, -1.0, 2.2);
        x2 = clamp(x2 + v2 * sdt, -1.0, 2.2);
    }
    if (i == 1) { return vec4(x1, v1, x2, v2); }
    if (i == 2) {
        if (fresh) { return vec4(0.0, TIME * 0.04, 0.0, 0.0); }
        return vec4(prev2.x + dt * speed * (1.4 + 7.0 * bass),
                    prev2.y + dt * speed * 0.045, 0.0, 0.0);
    }
    float g;
    float push;
    slamShape(age, g, push);
    return sphereAt(i - 3, flowT * 0.35, g, push, x1, x2);
}

// ----------------------------------------------------------------- the field

// The ten spheres as plain variables, not arrays: Intel's GL compiler puts a
// global array in scratch memory, and filling and reading these two cost the
// UHD 620 about 40 ms a frame before a single step was marched (D1085).
vec4 gB0, gB1, gB2, gB3;                 // body centre and radius
vec4 gD0, gD1, gD2, gD3, gD4, gD5;       // droplet centre and radius
int gNd;            // droplets in play
float gSph;         // 0 loose blobs, 1 one perfect sphere
float gRh;          // radius of that sphere
float gAmp;         // surface wave amplitude
float gPh;          // wave phase
float gYaw;         // studio rotation
vec3 gW1;
vec3 gW2;
vec3 gKey;
vec3 gFill;
vec3 gTubeA;
vec3 gTubeB;
vec3 gMetal;

float smin(float a, float b, float k) {
    // Cubic: the surface is curvature-continuous where two bodies blend, so
    // a reflected line bends smoothly across the join instead of kinking.
    float kk = k * 1.4;
    float h = max(kk - abs(a - b), 0.0) / kk;
    return min(a, b) - h * h * h * kk * (1.0 / 6.0);
}

float map(vec3 p) {
    float d = length(p - gB0.xyz) - gB0.w;
    d = smin(d, length(p - gB1.xyz) - gB1.w, 0.34);
    d = smin(d, length(p - gB2.xyz) - gB2.w, 0.34);
    d = smin(d, length(p - gB3.xyz) - gB3.w, 0.34);
    d = smin(d, length(p - gD0.xyz) - gD0.w, 0.11);
    d = smin(d, length(p - gD1.xyz) - gD1.w, 0.11);
    if (gNd > 2) {
        d = smin(d, length(p - gD2.xyz) - gD2.w, 0.11);
        d = smin(d, length(p - gD3.xyz) - gD3.w, 0.11);
        d = smin(d, length(p - gD4.xyz) - gD4.w, 0.11);
        d = smin(d, length(p - gD5.xyz) - gD5.w, 0.11);
    }
    d = mix(d, length(p) - gRh, gSph);
    if (quality < 0.3) { return d; }
    float w = sin(10.0 * dot(p, gW1) - gPh) + 0.6 * sin(6.5 * dot(p, gW2) - 0.8 * gPh + 1.3);
    return d + gAmp * w;
}

// ------------------------------------------------------------ the studio

float rbox(vec2 q, vec2 hb, float rad) {
    vec2 d = abs(q) - hb + rad;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0) - rad;
}

// A lit rectangle in azimuth/elevation: soft-edged by w, brighter at its heart.
float lbox(vec2 ae, vec2 c, vec2 hb, float ang, float rad, float w) {
    float sd = rbox(rot(ang) * (ae - c), hb, rad);
    float m = 1.0 - smoothstep(-w, w, sd);
    return m * (0.30 + 0.70 * smoothstep(0.0, 0.32, -sd));
}

// A loop start the compiler cannot see is zero, so it keeps the loop rolled
// and inlines map() once per loop instead of once per tap (D1086).
int zeroLoop() {
    return int(min(TIME, 0.0));
}

// The tetrahedral normal: taps (1,-1,-1), (-1,-1,1), (-1,1,-1), (1,1,1).
vec3 surfNormal(vec3 p, float e) {
    vec3 n = vec3(0.0);
    for (int i = zeroLoop(); i < 4; i++) {
        vec3 k = 2.0 * vec3(float(((i + 3) >> 1) & 1), float((i >> 1) & 1), float(i & 1)) - 1.0;
        n += k * map(p + k * e);
    }
    return normalize(n);
}

vec3 studio(vec3 d, float w) {
    d.xz = rot(gYaw) * d.xz;
    float el = asin(clamp(d.y, -1.0, 1.0));
    float az = atan(d.x, d.z);
    vec2 ae = vec2(az, abs(el));
    // A bright room: pale walls that brighten toward the ceiling over a dark,
    // glossy floor, with a hard horizon between them. The metal reflects this
    // everywhere, so no part of it is ever see-through dark.
    float wall = smoothstep(-0.015 - w, 0.015 + w, el);
    vec3 sky = mix(vec3(0.62, 0.66, 0.74), vec3(1.25, 1.28, 1.38), smoothstep(0.1, 1.1, el));
    vec3 flo = vec3(0.012, 0.014, 0.020) + vec3(0.28, 0.30, 0.34) * exp(-pow(el * 4.5, 2.0));
    vec3 c = mix(flo, sky, wall);
    // A bright strip along the foot of the wall, the horizon's crisp line.
    c += vec3(1.2, 1.25, 1.35) * (1.0 - smoothstep(0.004, 0.020 + w, abs(el - 0.035)));
    // Big softboxes and strips, tinted by the palette.
    c += gKey * 3.2 * lbox(ae, vec2(-1.0, 0.62), vec2(0.70, 0.34), 0.28, 0.10, w + 0.012);
    c += gKey * 1.5 * lbox(ae, vec2(0.35, 1.18), vec2(1.00, 0.30), 0.0, 0.2, w * 2.0 + 0.02);
    c += gFill * 2.6 * lbox(ae, vec2(1.25, 0.40), vec2(0.20, 0.60), 0.0, 0.12, w + 0.012);
    c += gFill * 1.6 * lbox(ae, vec2(-2.45, 0.30), vec2(0.30, 0.55), 0.0, 0.12, w + 0.012);
    // Neon tubes: thin and strong.
    c += gTubeA * 5.0 * lbox(ae, vec2(2.35, 0.40), vec2(0.026, 0.85), 0.0, 0.026, w + 0.008);
    c += gTubeB * 4.5 * lbox(ae, vec2(-1.85, 0.55), vec2(0.60, 0.022), 0.6, 0.022, w + 0.008);
    c += gTubeA * 3.5 * lbox(ae, vec2(0.05, 0.92), vec2(0.50, 0.026), 0.0, 0.026, w + 0.008);
    c += gTubeB * 4.0 * lbox(ae, vec2(0.62, 0.30), vec2(0.020, 0.45), 0.0, 0.020, w + 0.008);
    // Black flags: dark panels that give the mirror its hard graphic bars.
    float f1 = (1.0 - smoothstep(-w - 0.01, w + 0.01, abs(az - 0.00) - 0.16)) * smoothstep(-0.35, -0.2 + w, el) * (1.0 - smoothstep(0.65, 0.8 + w, el));
    float f2 = (1.0 - smoothstep(-w - 0.01, w + 0.01, abs(az + 2.15) - 0.22)) * (1.0 - smoothstep(0.9, 1.0 + w, el));
    float f3 = (1.0 - smoothstep(-w - 0.01, w + 0.01, abs(az - 2.30) - 0.12)) * (1.0 - smoothstep(0.7, 0.8 + w, el));
    c *= 1.0 - 0.93 * max(f1, max(f2, f3));
    return c;
}

// ------------------------------------------------------------- the picture

vec3 aces(vec3 x) {
    return clamp((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14), 0.0, 1.0);
}

void palettes(float sel, float hold) {
    int s = int(floor(sel + 0.5));
    if (s == 0) {        // gallery: warm key, cool fill, magenta and cyan tubes
        gKey = vec3(1.0, 0.78, 0.52); gFill = vec3(0.22, 0.60, 1.0);
        gTubeA = vec3(1.0, 0.16, 0.50); gTubeB = vec3(0.15, 0.85, 1.0);
    } else if (s == 1) { // neon noir: all violets and cyans
        gKey = vec3(0.45, 0.30, 1.0); gFill = vec3(0.10, 0.55, 1.0);
        gTubeA = vec3(1.0, 0.10, 0.75); gTubeB = vec3(0.10, 1.0, 0.85);
    } else if (s == 2) { // sodium: amber key, red tube, teal accents
        gKey = vec3(1.0, 0.62, 0.22); gFill = vec3(0.10, 0.70, 0.75);
        gTubeA = vec3(1.0, 0.12, 0.08); gTubeB = vec3(0.12, 0.95, 0.80);
    } else {             // ice: white, blue, a pale tube
        gKey = vec3(0.85, 0.92, 1.0); gFill = vec3(0.35, 0.55, 1.0);
        gTubeA = vec3(0.55, 0.80, 1.0); gTubeB = vec3(1.0, 1.0, 1.0);
    }
    int m = int(floor(metal + 0.5));
    if (m == 0) { gMetal = vec3(0.93, 0.94, 0.97); }
    else if (m == 1) { gMetal = vec3(1.00, 0.78, 0.36); }
    else if (m == 2) { gMetal = vec3(0.97, 0.56, 0.44); }
    else { gMetal = vec3(0.40, 0.45, 0.56); }
    float k = 1.0 + 0.25 * hold;
    gKey *= k;
    gFill *= k;
}

// Widens [tIn, tOut] to the ray's span through sphere s4 inflated by reach.
void bound(vec4 s4, float reach, vec3 ro, vec3 rd, inout float tIn, inout float tOut) {
    float rad = s4.w + reach + gAmp * 2.0;
    vec3 oc = s4.xyz - ro;
    float bb = dot(oc, rd);
    float dd = bb * bb - dot(oc, oc) + rad * rad;
    if (dd > 0.0 && s4.w > 0.001) {
        float sq = sqrt(dd);
        tIn = min(tIn, bb - sq);
        tOut = max(tOut, bb + sq);
    }
}

// 1 when the ray, past the hit at ts, still passes through sphere s4 (a body
// behind this rim), else 0.
float behind(vec4 s4, vec3 ro, vec3 rd, vec3 p, float ts) {
    vec3 oc = s4.xyz - ro;
    float bb = dot(oc, rd);
    float rr = s4.w + 0.03;
    float dd = bb * bb - dot(oc, oc) + rr * rr;
    return (s4.w > 0.001 && dd > 0.0 && bb + sqrt(dd) > ts + 0.02 && length(p - s4.xyz) > rr + 0.01) ? 1.0 : 0.0;
}

vec4 panel() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c2 = texelFetch(clock, ivec2(2, 0), 0);
    float T = c0.y;
    float age = c0.z;
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;

    float g;
    float push;
    slamShape(age, g, push);
    float ar = age - BURST_T;
    float hold = g * (1.0 - smoothstep(BURST_T - 0.3, BURST_T, age));

    palettes(palette, hold);
    gYaw = c2.y + 0.22 * hold * (age - GATHER_T);
    gPh = c2.x;
    float calm = 1.0 - smoothstep(0.55, 1.0, g);
    gAmp = waveAmt * (0.006 + 0.020 * bass) * calm * (1.0 + 2.5 * smoothstep(0.0, 0.5, ar) * exp(-max(ar, 0.0)));
    gSph = smoothstep(0.55, 0.95, g);
    gRh = 0.74 * massAmt;
    gW1 = normalize(vec3(0.8, 0.35, 0.5));
    gW2 = normalize(vec3(-0.4, 0.2, 0.9));
    gNd = quality > 0.5 ? ND : 2;
    gB0 = texelFetch(clock, ivec2(3, 0), 0);
    gB1 = texelFetch(clock, ivec2(4, 0), 0);
    gB2 = texelFetch(clock, ivec2(5, 0), 0);
    gB3 = texelFetch(clock, ivec2(6, 0), 0);
    gD0 = texelFetch(clock, ivec2(7, 0), 0);
    gD1 = texelFetch(clock, ivec2(8, 0), 0);
    gD2 = texelFetch(clock, ivec2(9, 0), 0);
    gD3 = texelFetch(clock, ivec2(10, 0), 0);
    gD4 = texelFetch(clock, ivec2(11, 0), 0);
    gD5 = texelFetch(clock, ivec2(12, 0), 0);

    vec2 p0 = _uvc;
    float pxAng = 0.56 / RENDERSIZE.y;
    vec3 ro = vec3(0.0, 0.0, 3.2);
    vec3 rd = normalize(vec3(p0 * 0.56, -1.0));

    // Background: nearly black, with the lights' faint haze.
    vec3 bg = vec3(0.010, 0.010, 0.016) + (gFill * 0.35 + gKey * 0.25) * 0.05 * (1.0 - smoothstep(-0.5, 0.5, p0.y))
            + gTubeA * 0.030 * exp(-dot(p0, p0) * 1.8)
            + gKey * 0.090 * exp(-dot(p0 - vec2(-0.60, 0.32), p0 - vec2(-0.60, 0.32)) * 2.6)
            + gFill * 0.070 * exp(-dot(p0 - vec2(0.75, 0.05), p0 - vec2(0.75, 0.05)) * 3.0)
            + gTubeB * 0.012 * exp(-dot(p0 - vec2(-0.2, -0.45), p0 - vec2(-0.2, -0.45)) * 4.0);

    // Where could the metal be along this ray? Inflated spheres round every
    // body and droplet bound the march, so empty pixels cost nothing.
    float tIn = 1e3;
    float tOut = 0.0;
    bound(gB0, 0.36, ro, rd, tIn, tOut);
    bound(gB1, 0.36, ro, rd, tIn, tOut);
    bound(gB2, 0.36, ro, rd, tIn, tOut);
    bound(gB3, 0.36, ro, rd, tIn, tOut);
    bound(gD0, 0.14, ro, rd, tIn, tOut);
    bound(gD1, 0.14, ro, rd, tIn, tOut);
    if (gNd > 2) {
        bound(gD2, 0.14, ro, rd, tIn, tOut);
        bound(gD3, 0.14, ro, rd, tIn, tOut);
        bound(gD4, 0.14, ro, rd, tIn, tOut);
        bound(gD5, 0.14, ro, rd, tIn, tOut);
    }
    if (gSph > 0.5) {
        float bb = dot(-ro, rd);
        float dd = bb * bb - dot(ro, ro) + (gRh + 0.2) * (gRh + 0.2);
        if (dd > 0.0) {
            tIn = min(tIn, bb - sqrt(dd));
            tOut = max(tOut, bb + sqrt(dd));
        }
    }
    bg += (gKey * 0.6 + gFill * 0.4) * 0.040 * exp(-pow((p0.y + 0.22) * 3.2, 2.0)) * (1.0 - 0.4 * abs(p0.x));
    vec3 col = bg;
    if (tOut > tIn) {
        float t = max(tIn, 0.0);
        float tEnd = tOut;
        float tMin = t;
        float rMin = 1e3;
        bool hit = false;
        float lastD = 1e3;
        int maxSteps = int(mix(12.0, 40.0, quality));
        for (int i = 0; i < 40; i++) {
            if (i >= maxSteps) { break; }
            float d = map(ro + rd * t);
            lastD = d;
            float r = d / t;
            if (r < rMin) { rMin = r; tMin = t; }
            if (d < pxAng * mix(2.8, 0.5, quality) * t) { hit = true; break; }
            // Short steps near the silhouette, so the closest approach is found.
            t += d * (d < 3.0 * pxAng * t ? mix(0.9, 0.7, quality) : mix(1.0, 0.85, quality));
            if (t > tEnd) { break; }
        }
        // A ray that ran out of steps close to the metal is a hit, so a slow
        // setting never slices a body at a grazing edge.
        if (!hit && quality < 0.3 && t <= tEnd && lastD < 0.06) { hit = true; lastD = 0.0; }
        float f0 = 0.0;
        if (hit) { f0 = map(ro + rd * t); t += f0; }
        // Pixel coverage from the distance field: half at the silhouette, falling
        // to nothing one pixel outside it. A hit is refined below.
        float cov = hit ? 1.0 - 0.5 * min(lastD / (t * pxAng), 1.0) : clamp(0.5 - rMin / pxAng, 0.0, 1.0);
        if (cov > 0.002) {
            float ts = hit ? t : tMin;
            vec3 p = ro + rd * ts;
            float e = clamp(ts * pxAng * 1.2, 0.003, 0.016);
            vec3 n = surfNormal(p, e);
            vec3 vr = reflect(rd, n);
            // How fast the reflected direction turns across one pixel, from
            // the normals one pixel to the right and above. It is the true
            // filter width at a saddle or a pinched neck as well as on a
            // dome, which a mean-curvature estimate is not.
            float turn = 3.0 * ts * pxAng;
            if (quality > 0.3) {
                float dp = ts * pxAng;
                vec3 nx = surfNormal(p + vec3(dp, 0.0, 0.0), e);
                vec3 ny = surfNormal(p + vec3(0.0, dp, 0.0), e);
                turn = 0.5 * (length(reflect(rd, nx) - vr) + length(reflect(rd, ny) - vr));
            }
            float nv = clamp(dot(n, -rd), 0.0, 1.0);
            float w = 0.004 + 1.6 * turn / max(nv, 0.35);
            vec3 r = vr;
            vec3 env = studio(r, min(w, 0.6));
            env = mix(env, vec3(0.34, 0.35, 0.38), (1.0 - smoothstep(0.0, 0.22, nv)) * 0.55);
            // Crevices see other metal, not the studio.
            float ao = 1.0;
            if (quality > 0.3) {
                float occ = 0.0;
                float sc = 1.0;
                for (int q = zeroLoop(); q < 2; q++) {
                    float hq = 0.06 + 0.12 * float(q);
                    occ += (hq - map(p + n * hq)) * sc;
                    sc *= 0.6;
                }
                ao = clamp(1.0 - 1.5 * occ, 0.15, 1.0);
            }
            float gr = smoothstep(0.30, 1.0, 1.0 - nv);
            float th = 0.22 + 1.7 * (1.0 - nv) + 0.25 * high + 0.08 * sin(p.x * 3.0 + T);
            vec3 filmc = 0.5 + 0.5 * cos(TAU * (th + vec3(0.0, 0.33, 0.67)));
            vec3 F = mix(gMetal, vec3(1.0), pow(1.0 - nv, 5.0) * 0.2);
            F = mix(F, F * filmc * 1.7, clamp(film * 0.6, 0.0, 1.0));
            F = mix(F, filmc * 1.3, clamp(film * gr, 0.0, 1.0));
            vec3 shaded = env * F * ao;
            // Coverage of a ray that hit, from the surface itself: how far
            // inside the silhouette it is, in pixels, for a sphere of the
            // local radius.
            float rc = min(ts * pxAng / max(turn * 0.5, 0.0005), 2.0);
            float inside = rc * (1.0 - sqrt(max(1.0 - nv * nv, 0.0))) / (ts * pxAng);
            float cv = hit ? clamp(0.5 + inside, 0.0, 1.0) : cov;
            if (hit && cv < 1.0) {
                // The rim of a body in front of another body is not an edge
                // against the backdrop: if the ray goes on to pass through
                // other metal, the pixel is fully covered.
                cv = max(cv, behind(gB0, ro, rd, p, ts));
                cv = max(cv, behind(gB1, ro, rd, p, ts));
                cv = max(cv, behind(gB2, ro, rd, p, ts));
                cv = max(cv, behind(gB3, ro, rd, p, ts));
                cv = max(cv, behind(gD0, ro, rd, p, ts));
                cv = max(cv, behind(gD1, ro, rd, p, ts));
                if (gNd > 2) {
                    cv = max(cv, behind(gD2, ro, rd, p, ts));
                    cv = max(cv, behind(gD3, ro, rd, p, ts));
                    cv = max(cv, behind(gD4, ro, rd, p, ts));
                    cv = max(cv, behind(gD5, ro, rd, p, ts));
                }
            }
            col = mix(bg, shaded, cv);
        }
    }
    col *= brightness;
    col = aces(col * 0.9);
    float vig = 1.0 - 0.35 * dot(p0, p0);
    col *= vig;
    col += (_hash12(_xy + fract(TIME) * 61.0) - 0.5) / 255.0;
    return vec4(max(col, 0.0), 1.0);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) { return clockPass(); }
    return panel();
}
