// Event Horizon: a Schwarzschild black hole seen from 26 gravitational radii.
//
// SUBJECT. One black hole filling the frame, a thin hot disc seen nearly
// edge-on, and the whole sky bent around it.
//
// LENSING. Each pixel is a light ray with impact parameter b. Its path obeys
// u'' + u = 3u^2 (u = 1/r, the angle phi measured round the hole in the ray's
// own plane), integrated with 16 RK4 steps. Along the way the ray is tested
// against the disc plane (found analytically, so the disc is razor thin) and
// the primary and secondary images of the disc come out right: the far side
// bent up over the top, the underside hugging the shadow below. Where the ray
// ends gives the sky direction for the starfield, so stars stretch into arcs
// and slide round the shadow when the camera drifts. The shadow (b < 3 sqrt 3)
// is exactly zero light; the photon ring is the thin bright line at its edge.
//
// LIGHT. Disc temperature follows a thin-disc profile; the Doppler and
// gravitational shift g = sqrt(1-3/r) / (1 - r^-1.5 b sin(i) cos(a)) makes the
// approaching side brighter and bluer.
//
// MUSIC. Bass thickens and stirs the disc, a kick pushes the swirl clock and
// sends a bright clump round it, highs flicker the stars. A drop (the `bang`,
// or a big jump in bass after a quiet stretch) flares the disc, sends a
// shockwave through the lensed sky and lights the jets.

const float TAU = 6.2831853;
const float R_OBS = 26.0;
const float B_CRIT = 5.19615;
const float R_IN = 5.0;
const float R_OUT = 21.0;

float bangPulse(float counter) {
    float f = counter - floor(counter + 0.05);
    return f > 0.0 ? 1.0 - smoothstep(0.0, 0.95, f) : 0.0;
}

float stepDt(float prevTime) {
    float d = TIME - prevTime;
    return (d > 0.0 && d < 0.2) ? d : 1.0 / 60.0;
}

float kickLevel() {
    return clamp(syn_BassHits, 0.0, 1.0) * reactivity;
}

// Texel 0: x scene time, y flow time, z swirl clock (kick-pushed), w camera clock.
// Texel 1: x drop age, y clump clock, z slow level, w clump brightness.
vec4 clockPass() {
    vec4 p0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 p1 = texelFetch(clock, ivec2(1, 0), 0);
    bool fresh = p0.x <= 0.0;
    float dt = stepDt(p0.x);
    float kick = kickLevel();
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    float mid = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
    float lvl = clamp(syn_Level, 0.0, 1.0);
    if (fresh) {
        p0 = vec4(TIME, TIME * speed, TIME * speed, TIME * speed);
        p1 = vec4(1000.0, 0.0, lvl, 0.0);
    }
    if (_xy.x < 1.0) {
        float s = speed;
        return vec4(TIME,
                    p0.y + dt * s,
                    p0.z + dt * s * (1.0 + 0.6 * mid + 0.8 * bass + 2.5 * kick),
                    p0.w + dt * s);
    }
    float age = p1.x + dt;
    float slow = mix(p1.z, lvl, 1.0 - exp(-dt / 7.0));
    bool bangNow = bangPulse(bang) > 0.5;
    bool autoNow = kick > 0.8 && bass > slow * 1.7 + 0.2 && age > 14.0;
    if ((bangNow && age > 1.0) || autoNow) { age = 0.0; }
    float clump = p1.y + dt * speed * (0.7 + 0.8 * bass + 6.0 * p1.w);
    float env = max(p1.w * exp(-dt * 1.6), kick);
    return vec4(age, clump, slow, env);
}

mat2 rot(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
}

float vnoise(vec2 x) {
    vec2 i = floor(x);
    vec2 f = x - i;
    vec2 u = f * f * (3.0 - 2.0 * f);
    float a = _hash12(i);
    float b = _hash12(i + vec2(1.0, 0.0));
    float c = _hash12(i + vec2(0.0, 1.0));
    float d = _hash12(i + vec2(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

float vnoise3(vec3 x) {
    vec3 i = floor(x);
    vec3 f = x - i;
    f = f * f * (3.0 - 2.0 * f);
    float n000 = _hash13(i);
    float n100 = _hash13(i + vec3(1.0, 0.0, 0.0));
    float n010 = _hash13(i + vec3(0.0, 1.0, 0.0));
    float n110 = _hash13(i + vec3(1.0, 1.0, 0.0));
    float n001 = _hash13(i + vec3(0.0, 0.0, 1.0));
    float n101 = _hash13(i + vec3(1.0, 0.0, 1.0));
    float n011 = _hash13(i + vec3(0.0, 1.0, 1.0));
    float n111 = _hash13(i + vec3(1.0, 1.0, 1.0));
    return mix(mix(mix(n000, n100, f.x), mix(n010, n110, f.x), f.y),
               mix(mix(n001, n101, f.x), mix(n011, n111, f.x), f.y), f.z);
}

// ------------------------------------------------------------ colour

// Temperature ramp for the disc: x is observed temperature, about 0 to 2.
vec3 heat(float x) {
    int pal = int(floor(palette + 0.5));
    vec3 c0, c1, c2, c3, c4;
    if (pal == 0) {          // ember
        c0 = vec3(0.35, 0.03, 0.0); c1 = vec3(1.0, 0.24, 0.03); c2 = vec3(1.0, 0.58, 0.16);
        c3 = vec3(1.0, 0.88, 0.62); c4 = vec3(0.85, 0.93, 1.0);
    } else if (pal == 1) {   // azure
        c0 = vec3(0.02, 0.06, 0.35); c1 = vec3(0.1, 0.35, 1.0); c2 = vec3(0.35, 0.75, 1.0);
        c3 = vec3(0.8, 0.95, 1.0); c4 = vec3(1.0, 1.0, 1.0);
    } else if (pal == 2) {   // molten gold
        c0 = vec3(0.3, 0.12, 0.0); c1 = vec3(0.95, 0.5, 0.05); c2 = vec3(1.0, 0.8, 0.25);
        c3 = vec3(1.0, 0.96, 0.7); c4 = vec3(1.0, 1.0, 0.95);
    } else if (pal == 3) {   // rose and violet
        c0 = vec3(0.2, 0.0, 0.25); c1 = vec3(0.75, 0.1, 0.6); c2 = vec3(1.0, 0.38, 0.55);
        c3 = vec3(1.0, 0.8, 0.8); c4 = vec3(0.9, 0.9, 1.0);
    } else {                 // toxic green
        c0 = vec3(0.0, 0.15, 0.05); c1 = vec3(0.1, 0.8, 0.25); c2 = vec3(0.55, 1.0, 0.35);
        c3 = vec3(0.9, 1.0, 0.7); c4 = vec3(1.0, 1.0, 1.0);
    }
    float t = clamp(x, 0.0, 2.0) * 2.0;
    vec3 c = mix(vec3(0.0), c0, smoothstep(0.0, 0.5, t));
    c = mix(c, c1, smoothstep(0.4, 1.2, t));
    c = mix(c, c2, smoothstep(1.0, 2.0, t));
    c = mix(c, c3, smoothstep(1.8, 3.0, t));
    c = mix(c, c4, smoothstep(2.8, 4.0, t));
    return c;
}

// ------------------------------------------------------------ the sky

// Stars on the celestial sphere: one star per lattice cell, kept clear of the
// cell's walls so a single lookup suffices. A wide spread of brightness and
// colour; the brightest get a soft halo.
vec3 starLayer(vec3 d, float n, float rad, float density, float gain, float spread, float halo, float high) {
    vec3 q = d * n;
    vec3 id = floor(q);
    vec4 h = _hash43(id);
    if (h.w > density) { return vec3(0.0); }
    vec3 pos = id + 0.3 + 0.4 * h.xyz;
    float dist = length(q - pos);
    float core = exp(-dist * dist / (rad * rad));
    float mag = pow(_hash13(id + 7.3), spread);
    float tw = 1.0 + high * 1.6 * (sin(TIME * (5.0 + 9.0 * h.x) + h.y * TAU));
    float t = _hash13(id + 3.1);
    vec3 col = t < 0.18 ? vec3(1.0, 0.45, 0.25) : (t < 0.5 ? vec3(0.6, 0.75, 1.0) : (t < 0.62 ? vec3(1.0, 0.85, 0.5) : vec3(1.0, 0.96, 0.92)));
    float glowK = halo * exp(-dist * 1.4 / rad) * mag * mag;
    return col * (core * mag * 1.6 + glowK * 0.25) * gain * max(tw, 0.15);
}

vec3 sky(vec3 d, float high, int q) {
    vec3 c = starLayer(d, 160.0, 0.2, 0.08, 1.7, 4.0, 0.0, high);
    if (q >= 1) { c += starLayer(d, 100.0, 0.22, 0.035, 5.5, 1.6, 1.0, high); }
    if (q >= 1) {
        c += starLayer(d, 52.0, 0.25, 0.03, 3.0, 2.0, 1.0, high);
        // A galaxy band with dust lanes, so the bending has something broad
        // to bend: warm core, blue rim, dark lanes cut across it.
        float lat = dot(d, normalize(vec3(0.35, 0.93, 0.08)));
        float band = exp(-pow(lat / 0.22, 2.0));
        float g1 = vnoise3(d * 3.2);
        float g2 = vnoise3(d * 7.5 + 4.0);
        float g3 = vnoise3(d * 17.0 + 9.0);
        float gas = 0.7 * g1 + 0.3 * g2 + 0.05 * g3;
        float lane = smoothstep(0.42, 0.62, vnoise3(d * 5.0 + 1.0 + vec3(0.0, lat * 6.0, 0.0)));
        vec3 gcol = mix(vec3(0.07, 0.12, 0.30), vec3(0.20, 0.26, 0.50), smoothstep(0.1, 1.0, band * g2 + 0.2 * g1));
        c += gcol * band * gas * gas * (1.0 - 0.8 * lane) * 1.5 * nebula;
        c += vec3(0.025, 0.04, 0.08) * band * nebula;
    }
    return c * stars;
}

// ------------------------------------------------------------ the disc

int gQ;
float gEnergy;

float omegaVis(float r) { return 14.0 * pow(r, -1.5); }

// Disc emission at radius r, disc azimuth ph, with Doppler/redshift factor g.
// Returns the colour, and writes the opacity.
vec3 discLight(float r, float ph, float g, vec4 c0, vec4 c1, float bass, float drop, float flare, float rayK, out float alpha) {
    float x = r / 6.0;
    float f = pow(x, -3.0) * (1.0 - pow(R_IN / r, 0.5));
    float temp = pow(max(f, 0.0) / 0.06, 0.25);
    // Swirling gas: streaks stretched along the orbit, sheared by the
    // differential rotation, with two phases crossfaded so the winding never
    // grows without bound.
    float cyc = 9.0;
    float tph = c0.z / cyc;
    float w1 = abs(fract(tph) * 2.0 - 1.0);
    float ta = fract(tph) * cyc;
    float tb = fract(tph + 0.5) * cyc;
    float om = omegaVis(r);
    float arc = r * 0.55;
    float ra = r * 2.1;
    float n1 = vnoise(vec2(ra, (ph + om * ta) * arc));
    float n2 = n1;
    if (gQ > 0) {
        n1 = n1 * 0.65 + vnoise(vec2(ra * 2.3 + 5.0, (ph + om * ta) * arc * 2.3)) * 0.35;
        n2 = vnoise(vec2(ra, (ph + om * tb) * arc + 40.0)) * 0.65 + vnoise(vec2(ra * 2.3 + 5.0, (ph + om * tb) * arc * 2.3 + 40.0)) * 0.35;
    }
    float turb = mix(n2, n1, smoothstep(0.0, 1.0, w1));
    float ringBand = 0.5 + 0.5 * sin(r * 6.0 + 5.0 * turb);
    float tex = 0.45 + 0.8 * turb * (0.7 + 0.3 * ringBand) + 0.25 * bass * (turb - 0.4);
    // The kick's clump, sheared round the disc.
    float ca = ph + omegaVis(r) * c1.y * 0.0 + om * (c1.y);
    float dA = abs(mod(ca - 1.0 + PI, TAU) - PI);
    float clump = exp(-dA * dA / 0.12) * smoothstep(5.0, 7.0, r) * (1.0 - smoothstep(12.0, 17.0, r));
    tex += clump * (0.8 + 1.4 * c1.w) ;
    temp *= 1.0 + 0.3 * flare;
    float xo = g * temp * (0.62 + 0.3 * gEnergy + 0.5 * bass + 0.3 * flare);
    float I = pow(max(xo, 0.0), 2.2) * tex * 1.5;
    float edge = smoothstep(R_IN + 0.9, R_IN + 2.4, r) * (1.0 - smoothstep(R_OUT * 0.55, R_OUT, r));
    alpha = clamp(edge * (0.55 + 0.45 * tex), 0.0, 1.0) * rayK;
    return heat(min(xo * 0.85 + 0.12 * clump, 1.55)) * I * edge * disc;
}

// ------------------------------------------------------------ panel

vec4 panel() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c1 = texelFetch(clock, ivec2(1, 0), 0);
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
    float kick = kickLevel();
    float age = c1.x;
    float energy = smoothstep(0.06, 0.38, c1.z);
    float drop = exp(-age / 4.0) * (1.0 - exp(-age * 7.0));
    float flare = drop;
    int q = int(floor(quality + 0.5));
    gQ = q;
    gEnergy = energy;
    int nSteps = q == 0 ? 6 : 16;
    float h = q == 0 ? 1.05 : 0.4;

    // Camera: the black hole wanders a little in the frame, rolls, and the
    // viewing angle breathes between a thin and a more open disc.
    float T = c0.w;
    float incl = radians(81.0 + 4.0 * sin(T * 0.045) + 3.0 * (tilt - 0.5) * 2.0 + 1.5 * sin(T * 0.11 + 1.0));
    float roll = 0.1 * sin(T * 0.037) + 0.0;
    vec2 p = _uvc;
    p -= vec2(0.035 * sin(T * 0.052), 0.02 * sin(T * 0.071 + 2.0)) * drift;
    p = rot(roll) * p;
    float zoomK = size * (1.0 + 0.012 * c1.w * reactivity + 0.05 * drop);
    float px = 1.0 / RENDERSIZE.y;
    float pr = length(p);
    float b = R_OBS * pr / (zoomK * sqrt(1.0 + pr * pr * 0.2));
    float alpha = atan(p.y, p.x);
    float ca = cos(alpha);
    float sa = sin(alpha);
    float sI = sin(incl);
    float cI = cos(incl);
    // b units per pixel, for the razor edge of the shadow and the ring.
    float bpx = R_OBS * px / zoomK;

    // Where this ray's plane meets the disc plane.
    float A = sI * sa;
    float phi1 = atan(-cI, A) + PI;
    float phi2 = phi1 + PI;

    // Integrate u(phi) with RK4.
    float u = 1.0 / R_OBS;
    float v = sqrt(max(1.0 / (b * b) - u * u * (1.0 - 2.0 * u), 0.0));
    float phi = 0.0;
    float sinp = 0.0;
    float cosp = 1.0;
    float ch = cos(h);
    float sh = sin(h);
    float Lz = b * ca * sI;

    vec3 col = vec3(0.0);
    float tr = 1.0;
    bool captured = false;
    float uEnd = u;
    float phiEnd = -1.0;
    float haze = 0.0;
    float Hc = 0.10 + 0.07 * bass + 0.05 * flare;
    for (int i = 0; i < 16; i++) {
        if (i >= nSteps) { break; }
        float k1u = v;
        float k1v = -u + 3.0 * u * u;
        float u2 = u + 0.5 * h * k1u;
        float v2 = v + 0.5 * h * k1v;
        float k2u = v2;
        float k2v = -u2 + 3.0 * u2 * u2;
        float u3 = u + 0.5 * h * k2u;
        float v3 = v + 0.5 * h * k2v;
        float k3u = v3;
        float k3v = -u3 + 3.0 * u3 * u3;
        float u4 = u + h * k3u;
        float v4 = v + h * k3v;
        float k4u = v4;
        float k4v = -u4 + 3.0 * u4 * u4;
        float un = u + h / 6.0 * (k1u + 2.0 * k2u + 2.0 * k3u + k4u);
        float vn = v + h / 6.0 * (k1v + 2.0 * k2v + 2.0 * k3v + k4v);
        float phin = phi + h;

        // Corona haze: soft hot gas above and below the plane.
        if (q > 0) {
            float zc = (cosp * cI + sinp * A) / max(u, 0.02);
            float rr = 1.0 / max(u, 0.02);
            float hz = exp(-pow(zc / (Hc * rr + 0.25), 2.0)) * smoothstep(R_IN + 0.8, R_IN + 2.5, rr) * (1.0 - smoothstep(9.0, 20.0, rr));
            haze += hz * h * u * u * 90.0 * tr;
        }

        // Disc crossings inside this step.
        for (int k = 0; k < 2; k++) {
            float pk = k == 0 ? phi1 : phi2;
            if (phi <= pk && pk < phin) {
                float t = (pk - phi) / h;
                float t2 = t * t;
                float t3 = t2 * t;
                float uc = (2.0 * t3 - 3.0 * t2 + 1.0) * u + (t3 - 2.0 * t2 + t) * h * v
                         + (-2.0 * t3 + 3.0 * t2) * un + (t3 - t2) * h * vn;
                float rc = 1.0 / max(uc, 0.01);
                if (rc > R_IN && rc < R_OUT) {
                    float sp = sin(pk);
                    float cp = cos(pk);
                    float dx = sp * ca;
                    float dy = sp * sa;
                    float dz = cp;
                    float py = dy * cI - dz * sI;
                    float ph = atan(py, dx);
                    float g = sqrt(max(1.0 - 3.0 * uc, 0.05)) / max(1.0 - Lz * pow(uc, 1.5), 0.25);
                    float al;
                    vec3 e = discLight(rc, ph, g, c0, c1, bass, drop, flare, k == 0 ? 0.96 : 0.9, al);
                    float inner = b < B_CRIT ? smoothstep(7.0, 9.5, rc) : 1.0;
                    col += tr * e * al * inner;
                    tr *= 1.0 - al;
                }
            }
        }
        if (un > 0.5) { captured = true; break; }
        if (un < 0.0) {
            float te = u / max(u - un, 1e-5);
            for (int j = 0; j < 2; j++) {
                float te2 = te * te;
                float te3 = te2 * te;
                float hv = (2.0 * te3 - 3.0 * te2 + 1.0) * u + (te3 - 2.0 * te2 + te) * h * v
                         + (-2.0 * te3 + 3.0 * te2) * un + (te3 - te2) * h * vn;
                float dh = (6.0 * te2 - 6.0 * te) * u + (3.0 * te2 - 4.0 * te + 1.0) * h * v
                         + (-6.0 * te2 + 6.0 * te) * un + (3.0 * te2 - 2.0 * te) * h * vn;
                te = clamp(te - hv / (abs(dh) > 1e-5 ? dh : -1e-5), 0.0, 1.0);
            }
            phiEnd = phi + h * te;
            uEnd = 0.0;
            break;
        }
        // Advance the direction vector by a rotation.
        float cn = cosp * ch - sinp * sh;
        sinp = sinp * ch + cosp * sh;
        cosp = cn;
        u = un;
        v = vn;
        phi = phin;
    }
    if (phiEnd < 0.0 && !captured) { phiEnd = phi + 0.5; }

    // Haze takes the disc's colours.
    float gH = sqrt(0.7) / max(1.0 - Lz * 0.035, 0.4);
    if (haze > 0.0 && b > B_CRIT) { col += tr * heat(0.55 * gH + 0.2 * flare) * haze * 0.07 * (1.0 + 0.8 * bass + 1.2 * flare); }

    // Sky: the direction where the ray ends, in the frame of the hole.
    float shadow = smoothstep(B_CRIT - 0.5 * bpx, B_CRIT + 0.5 * bpx, b);
    if (!captured) {
        float pe = mix(phiEnd, PI - asin(clamp(b / R_OBS, 0.0, 1.0)), 0.8 * smoothstep(6.5, 13.0, b));
        // Shockwave through the lensing: pushes the ray's exit angle.
        float rw = age * 4.2;
        float wv = (b - rw) / 3.0;
        float wave = exp(-wv * wv) * exp(-age / 3.5) * (1.0 - exp(-age * 5.0));
        pe += 1.1 * wave * sin(wv * 3.0 + 1.0) * reactivity;
        vec3 o = vec3(0.0, 0.0, 1.0);
        vec3 e = vec3(ca, sa, 0.0);
        vec3 d = cos(pe) * o + sin(pe) * e;
        // Camera drift: the sky turns about the hole.
        float ya = T * 0.012 * drift * (0.5 + 0.5 * energy);
        float xa = 0.5 + 0.1 * sin(T * 0.03);
        d.xz = rot(ya) * d.xz;
        d.yz = rot(xa) * d.yz;
        d.xy = rot(0.6) * d.xy;
        vec3 s = sky(d, high, q);
        col += tr * s * shadow * (1.0 + 3.0 * wave);
        // The shock's rim glows faintly.
        float rim = exp(-pow((b - rw) / 0.45, 2.0)) * exp(-age / 3.0) * (1.0 - exp(-age * 5.0));
        col += tr * vec3(0.3, 0.6, 1.0) * (wave * 0.5 + rim * 1.4) * shadow * reactivity;
    }

    // Photon ring: a razor-thin line at the edge of the shadow, brighter on
    // the approaching side, with a faint halo that swells on the bass.
    float dr = (b - B_CRIT * 1.003) / bpx;
    float ring = exp(-dr * dr / 1.1) * 1.7 + exp(-abs(dr) / 14.0) * 0.07 * (1.0 + 1.5 * bass + 2.0 * flare);
    ring *= step(-1.5, dr + 1.0) * (0.55 + 0.6 * smoothstep(-1.0, 1.0, ca)) * (1.0 + 0.6 * flare);
    float ringInside = smoothstep(-0.2, 1.2, (b - B_CRIT * 0.995) / bpx);
    if (ring * ringInside * tr > 0.002) { col += heat(1.35 + 0.4 * flare) * ring * ringInside * tr; }

    // Jets along the spin axis, lit by the drop.
    vec2 ax = vec2(0.0, 1.0);
    vec2 pr2 = p * R_OBS / zoomK;
    float s = dot(pr2, ax);
    float cc = dot(pr2, vec2(1.0, 0.0));
    float as = abs(s);
    float jw = 0.16 + 0.035 * as;
    float jetFade = smoothstep(4.2, 6.0, as) * exp(-as / 28.0);
    float travel = 0.5 + 0.5 * sin(as * 0.55 - c0.y * 6.0);
    float jetE = jets * drop * 1.4;
    float jet = exp(-cc * cc / (jw * jw)) * jetFade * (0.5 + 0.7 * travel) * jetE;
    float jhalo = exp(-cc * cc / (jw * jw * 18.0)) * jetFade * jetE * 0.12;
    if (jetE > 0.003 && as > 4.0) {
        vec3 jc = mix(heat(1.1 + 0.5 * drop), vec3(0.55, 0.78, 1.0), 0.55);
        col += jc * (jet * 3.0 + jhalo * 2.0) * tr * shadow;
    }

    // Tone: a soft shoulder, with the bloom of anything very bright.
    col *= brightness;
    // Compress by luminance so highlights keep their colour and their streaks.
    float lum = max(dot(col, vec3(0.3, 0.55, 0.15)), 1e-4);
    float lumT = 1.0 - exp(-lum * 0.6);
    lumT = lumT / (1.0 + 0.12 * lumT);
    col = col * (lumT / lum);
    col = min(col, vec3(1.0) - 0.04 * exp(-col * 2.0));
    float vig = 1.0 - 0.28 * dot(_uvc, _uvc);
    // A little dither stops banding in the dark sky.
    float dith = (_hash12(_xy + fract(TIME) * 11.0) - 0.5) / 255.0;
    return vec4(max(col * vig + dith, 0.0), 1.0);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) { return clockPass(); }
    return panel();
}
