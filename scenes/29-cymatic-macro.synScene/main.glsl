// Cymatic Macro: water shaken into a standing wave, seen from a hair above
// the surface.
//
// LOOK. The liquid body is black and glossy: ridges, crests and droplet
// domes stack away to a soft horizon, and every scrap of colour is a
// specular highlight. Each ridge edge carries a thin line split by
// diffraction into a rainbow (oil-slick or holographic foil), red through
// violet along the edge, saturated on near-black; some crests hold a cool
// blue-white glow inside their dome. A stripped variant keeps only red, green
// and blue edge lines on black, like chromatic aberration of the contours.
// The depth of field is shallow: one sharp band across the frame, and the
// foreground and distance melt into big soft discs of the same spectral
// colours. A hand-placed droplet crown stands from the surface, black with a
// blue rim and a bright highlight in its tip.
// Stroke measure: crest lines are 0.003-0.008 frame heights in the focal band.
// Palette by area: black 80%, then the three channels roughly equal, blue a
// little ahead (dome glow), yellows only where red and green overlap.
//
// ARCHETYPE. Field, but a heightfield: the water is a plane projected to the
// screen by a grazing camera (one over-depth lookup, two parallax passes), the
// wave an analytic lattice of cosines with its gradient, the highlights three
// periodic lobes (R, G, B) of the surface slope, offset by `spread`. The
// 16:9 frame is natural: the plane runs the full width. The droplet crown is
// a hand-placed hero in screen space.
//
// MOTION. The standing wave breathes (each lattice term swells and falls at
// the wave phase) and the camera creeps slowly across the water, viscous as in
// slow motion. Kicks push the wave phase clock, bass raises the crests, mids
// turn and stretch the lattice (the pattern changes with pitch), highs make
// the diffraction sparkle. `splash` kicks a damped spring that lifts the crown
// and spreads rings around its foot.
//
// Two passes: a four-lane float clock integrates every rate and the crown
// spring, then the panel is drawn analytically in frame-height units
// centred on the middle.

const float TAU = 6.2831853;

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

// Texel 0 - x: scene time, y: flow time, z: wave phase, w: pattern turn.
// Texel 1 - x: crown spring position, y: velocity, z: last bang pulse.
// The crown rests at zero (gone) and only a bang lifts it.
vec4 clockPass() {
    vec4 prev0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 prev1 = texelFetch(clock, ivec2(1, 0), 0);
    float kick = kickLevel();
    float mid = clamp(syn_MidLevel, 0.0, 1.0) * reactivity;
    bool fresh = prev0.x <= 0.0;
    float dt = stepDt(prev0.x);
    if (_xy.x < 1.0) {
        if (fresh) {
            return vec4(TIME, TIME * speed, mod(TIME * speed * 0.9, TAU), 0.0);
        }
        float om = speed * (0.9 + 2.4 * kick);
        return vec4(TIME, prev0.y + dt * speed,
                    mod(prev0.z + dt * om, TAU),
                    mod(prev0.w + dt * speed * (0.05 + 0.6 * mid), TAU));
    }
    if (fresh) { return vec4(0.0); }
    float bp = bangPulse(splash);
    float imp = max(bp - prev1.z, 0.0);
    float vel = prev1.y + imp * 4.0;
    vel += dt * (55.0 * (0.95 * bp - prev1.x) - 6.5 * vel);
    float pos = clamp(prev1.x + vel * dt, -0.2, 1.25);
    return vec4(pos, vel, bp, 0.0);
}

mat2 rot(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat2(c, -s, s, c);
}

vec3 vnoiseD(vec2 x) {
    vec2 i = floor(x);
    vec2 f = x - i;
    vec2 u = f * f * (3.0 - 2.0 * f);
    vec2 du = 6.0 * f * (1.0 - f);
    float a = _hash12(i);
    float b = _hash12(i + vec2(1.0, 0.0));
    float c = _hash12(i + vec2(0.0, 1.0));
    float d = _hash12(i + vec2(1.0, 1.0));
    float k = a - b - c + d;
    return vec3(a + (b - a) * u.x + (c - a) * u.y + k * u.x * u.y,
                du * vec2(b - a + k * u.y, c - a + k * u.x));
}

float vnoise(vec2 x) {
    return vnoiseD(x).x;
}

float sdTaper(vec2 p, vec2 a, vec2 b, float w0, float w1) {
    vec2 pa = p - a;
    vec2 ba = b - a;
    float h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-8), 0.0, 1.0);
    return length(pa - ba * h) - mix(w0, w1, h);
}

float sdBox(vec2 p, vec2 b) {
    vec2 d = abs(p) - b;
    return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0);
}

float sparkle(vec2 q, float r) {
    vec2 a = abs(q);
    if (a.y > a.x) { a = a.yx; }
    return sdTaper(a, vec2(0.0), vec2(r, 0.0), 0.2 * r, 0.004 * r);
}

float smin(float a, float b, float k) {
    float h = max(k - abs(a - b), 0.0) / k;
    return min(a, b) - h * h * k * 0.25;
}

vec3 shoulder(vec3 c) {
    const float knee = 0.82;
    vec3 over = knee + (1.0 - knee) * (1.0 - exp(-(c - knee) / (1.0 - knee)));
    return mix(c, over, step(knee, c));
}

vec3 spectrum(float h) {
    return clamp(abs(fract(vec3(h) + vec3(0.0, 0.6666667, 0.3333333)) * 6.0 - 3.0) - 1.0, 0.0, 1.0);
}

// ------------------------------------------------------------------ water

const float HORIZON = 0.62;
const float CAM_H = 0.10;
const float WORLD_S = 18.0;

// Five wave trains at incommensurate angles and pitches, each swelling and
// falling at its own rate, under a slow low-frequency amplitude noise.
// `lattice` moves them toward three trains at 60 degrees. x: height, yz:
// gradient, hess: (huu, huv, hvv).
vec3 lattice5(vec2 xin, float ph, float tt, float rotA, float k, float dis, float fw, out vec3 hess) {
    vec2 x = xin + warp * 0.35 * (vec2(vnoise(xin * 0.6 + 4.0), vnoise(xin * 0.6 + 13.0)) - 0.5);
    vec3 n2 = vnoiseD(x * 0.9 + 21.3);
    float pw = warp * 3.0 * (n2.x - 0.5);
    vec2 dpw = warp * 3.0 * n2.yz * 0.9;
    float h = 0.0;
    vec2 g = vec2(0.0);
    vec3 hs = vec3(0.0);
    float sw = 0.0;
    for (int i = 0; i < 7; i++) {
        float fi = float(i);
        float a = rotA + mix(fi * 1.0471976, fi * 2.399 + 0.3, dis);
        float kf = k * (1.0 + dis * 0.55 * sin(fi * 2.7 + 0.8)) * (i >= 5 ? 3.0 : 1.0);
        float reg = i < 3 ? 1.0 : 0.0;
        float cha = i >= 5 ? 0.2 * fw : 1.0 - 0.14 * fi;
        float wgt = mix(reg, cha, dis);
        vec2 d = vec2(cos(a), sin(a));
        float arg = kf * dot(d, x) + pw + fi * 1.7 + tt * 0.05 * (fi - 1.5);
        float m = 0.55 + 0.45 * cos(ph * (1.0 + 0.21 * fi) + fi * 2.1);
        float w = wgt * m;
        float c = cos(arg);
        float sn = sin(arg);
        h += w * c;
        g += -w * sn * (kf * d + dpw);
        hs += -w * c * kf * kf * vec3(d.x * d.x, d.x * d.y, d.y * d.y);
        sw += wgt;
    }
    vec3 nz = vnoiseD(xin * 0.3 + 40.0);
    float md = 0.12 + 1.5 * smoothstep(0.25, 0.75, nz.x);
    float nrm = md / (0.3 + 0.5 * sw);
    hess = hs * nrm;
    return vec3(h * nrm, g * nrm + h * 1.5 * 6.0 * nz.x * (1.0 - nz.x) * nz.yz * 0.3 / (0.3 + 0.5 * sw));
}

// Droplet domes on a jittered grid: one lookup per scale, so seams cannot show.
vec3 domeLayer(vec2 x, float ph, float cell, float r0, float rv, float seed, float prob) {
    vec2 id = floor(x / cell);
    vec2 f = x / cell - id;
    float hs = _hash12(id + seed);
    float on = step(1.0 - prob, hs) * droplets;
    vec2 c = vec2(0.36 + 0.28 * _hash12(id + seed + 1.3), 0.36 + 0.28 * _hash12(id + seed + 8.8));
    vec2 dd = (f - c) * cell;
    float r = (r0 + rv * _hash12(id + seed + 5.5)) * cell;
    float e = exp(-dot(dd, dd) / (r * r));
    float a = on * (0.5 + 0.5 * cos(ph * 0.7 + hs * 6.0)) * 0.6 * (0.6 + 0.8 * _hash12(id + seed + 2.2));
    return vec3(a * e, -2.0 * a * e * dd / (r * r));
}

vec3 domes(vec2 x, float ph) {
    return domeLayer(x, ph, 1.15, 0.11, 0.07, 3.7, 0.55) + domeLayer(x, ph, 2.6, 0.08, 0.1, 11.1, 0.5);
}

// The footage's palette: red, orange, yellow, green, saturated blue, little
// magenta. t wraps; blue returns to red through a short dim purple.
vec3 ramp(float t) {
    t = fract(t);
    vec3 c = mix(vec3(1.0, 0.08, 0.04), vec3(1.0, 0.42, 0.04), smoothstep(0.0, 0.1, t));
    c = mix(c, vec3(1.0, 0.88, 0.1), smoothstep(0.1, 0.2, t));
    c = mix(c, vec3(0.1, 0.85, 0.2), smoothstep(0.2, 0.28, t));
    c = mix(c, vec3(0.08, 0.2, 1.0), smoothstep(0.28, 0.4, t));
    c = mix(c, vec3(0.5, 0.2, 1.0), smoothstep(0.62, 0.74, t));
    c = mix(c, vec3(0.9, 0.1, 0.5), smoothstep(0.74, 0.84, t));
    c = mix(c, vec3(1.0, 0.08, 0.04), smoothstep(0.84, 0.95, t));
    return c;
}

// One narrow specular line across `u` pixels (1080p scale): a white-hot core
// with the palette split to either side, or red/green/blue lobes.
vec3 lineProfile(float u, float wd, float sK, float hueC, float cw, bool rgb) {
    if (rgb) {
        float o = 3.2 * sK;
        vec3 q = (u - vec3(-o, 0.0, o)) / (wd * 0.9);
        return exp(-q * q);
    }
    float core = exp(-pow(u / (0.7 * wd), 2.0));
    float env = exp(-pow(u / (2.4 * wd), 2.0));
    float x = u / wd;
    float t = hueC + (x < 0.0 ? 0.14 : 0.3) * x * sK / 0.9;
    return ramp(t) * env * 2.0 + vec3(1.0) * core * cw;
}

float n3y(vec3 v) { return clamp(v.y, 0.0, 1.0); }

vec3 macroWater(vec2 p0, float T, float ph, float turn, float bass, float high, bool edges) {
    float ypx = 1.0 / RENDERSIZE.y;
    float pxs = RENDERSIZE.y / 1080.0;
    float amp = amplitude * (0.75 + 0.7 * bass);
    float k = (TAU / 0.8) * pitch * (1.0 + 0.1 * sin(turn));
    float rotA = turn * 0.2;
    float dis = 1.0 - lattice;
    float hsc = 0.05;
    float drift = T * 0.05;
    vec3 hess;

    float z = CAM_H / max(HORIZON - p0.y, 0.005);
    vec2 wp = vec2(p0.x * z * WORLD_S, z * WORLD_S + drift);
    vec3 f = lattice5(wp, ph, T, rotA, k, dis, 1.0, hess) * amp;
    z = CAM_H / max(HORIZON - p0.y + hsc * f.x * 0.5, 0.004);
    wp = vec2(p0.x * z * WORLD_S, z * WORLD_S + drift);
    float fwz = smoothstep(60.0, 200.0, (0.8 / pitch) / (WORLD_S * z * z / CAM_H * ypx));
    f = lattice5(wp, ph, T, rotA, k, dis, fwz, hess) * amp + domes(wp, ph) * amp;
    hess *= amp;

    float dvpx = WORLD_S * z * z / CAM_H * ypx;
    float dupx = z * WORLD_S * ypx;
    float lamPx = (0.8 / pitch) / dvpx;
    float gf = smoothstep(25.0, 140.0, lamPx);
    vec2 g = f.yz * 0.2 * gf;
    float sT = g.y + 0.35 * g.x;
    float gm = length(g);

    float coc = dof * abs(p0.y - focus) * 2.6 * 1.7;
    vec3 col = vec3(0.0);

    if (!edges) {
        // The glossy black mirror: Fresnel-weighted reflection of a dim room.
        vec3 nn = normalize(vec3(-g.x * 1.2, 1.0, -g.y * 1.2));
        float el = 0.25 / (1.0 + z * 3.0);
        vec3 vv = normalize(vec3(0.0, el, -1.0));
        float fres = 0.04 + 0.96 * pow(1.0 - clamp(dot(nn, vv), 0.0, 1.0), 4.0);
        vec3 rr = reflect(-vv, nn);
        float lb = exp(-pow((rr.y - 0.38) / 0.22, 2.0)) * exp(-rr.x * rr.x / 0.9) * smoothstep(-0.1, 0.5, rr.z);
        float wb = exp(-pow((rr.y - 0.1) / 0.12, 2.0)) * exp(-pow((rr.x + 0.55) / 0.45, 2.0));
        vec3 envc = mix(vec3(0.07, 0.06, 0.08), vec3(0.24, 0.21, 0.27), clamp(rr.y * 1.6, 0.0, 1.0));
        envc += vec3(0.55, 0.55, 0.62) * lb * 0.35 + vec3(0.5, 0.25, 0.3) * wb * 0.18;
        col += envc * (0.15 + 0.6 * fres) * (0.3 + 0.7 * smoothstep(-0.3, 0.7, sT)) * smoothstep(-1.3, -0.4, sT) * (1.0 - smoothstep(2.0, 3.2, sT)) * 1.4;
        float crest = smoothstep(0.5, 1.1, f.x / max(amplitude, 0.1));
        float dome = crest * (1.0 - smoothstep(0.1, 0.7, gm));
        col += dome_color * dome * (0.06 + 0.35 * fres) * gf;
        col += vec3(0.2, 0.17, 0.34) * (0.4 + 0.6 * vnoise(wp * 0.25 + 8.0)) * smoothstep(0.1, 0.4, z) * (1.0 - smoothstep(0.38, 0.5, p0.y) * 0.5);
        // Smoky grey on slopes that face the light; troughs stay black.
        float lit = smoothstep(0.05, 0.9, sT) * (1.0 - smoothstep(1.6, 3.0, sT));
        float smoke = 0.35 + 0.65 * vnoise(wp * 0.35 + 2.0);
        col += vec3(0.5, 0.43, 0.52) * 0.75 * lit * smoke * (0.35 + 0.65 * fres) * gf;
        // Blue eyes on real domes: the dome grid's own cells, a saturated blue disc with a white point.
        vec2 eid = floor(wp / 1.15);
        float ehs = _hash12(eid + 3.7);
        vec2 ec = (vec2(0.36 + 0.28 * _hash12(eid + 4.8), 0.36 + 0.28 * _hash12(eid + 12.5)) + eid) * 1.15;
        float eon = step(0.45, ehs) * step(0.2, _hash12(eid + 88.0)) * droplets * (0.5 + 0.5 * cos(ph * 0.7 + ehs * 6.0));
        vec2 ed = wp - ec;
        float er0 = (0.11 + 0.07 * _hash12(eid + 8.5)) * 1.15;
        float eg = smoothstep(1.0, 0.55, length(ed) / er0) * eon / (1.0 + coc * 0.4);
        vec2 ep = ed - vec2(-0.3, 0.35) * er0;
        col += (dome_color * 1.5 * eg * (0.7 + 0.3 * n3y(nn)) + vec3(0.85, 0.92, 1.0) * exp(-dot(ep, ep) / (0.006 * er0 * er0)) * eon * 1.0) * (1.0 - smoothstep(0.12, 0.35, abs(p0.y - focus))) * gf * (1.0 - smoothstep(0.25, 0.5, z));
    }

    // Thin specular lines: one key light, so only the lit side of a crest
    // catches it, broken along its length; a faint thin rim on the far side.
    float qa = (sT - 0.35) / 0.85;
    float n = clamp(floor(qa + 0.5), 0.0, 3.0);
    float dq = qa - n;
    vec2 dgs = 0.2 * vec2(hess.y + 0.35 * hess.x, hess.z + 0.35 * hess.y);
    float gradpx = length(vec2(dgs.x * dupx, dgs.y * dvpx));
    float gi = 1.0 / max(gradpx, 1e-4);
    float u = dq * 0.85 * gi / pxs;
    float wd = 1.2 * (1.0 + coc * 10.0) * (edges ? 0.7 : 1.0) * clamp(0.012 * gi, 0.8, 2.2);
    wd = clamp(wd, 0.6, 70.0);
    float ig = smoothstep(0.004, 0.015, gradpx) * max(smoothstep(14.0, 50.0, lamPx), smoothstep(0.15, 0.4, wd / lamPx));
    float seg = smoothstep(0.3, 0.62, 0.5 * vnoise(wp * vec2(1.6, 0.9) + n * 7.0 + vec2(0.0, T * 0.04)) + 0.5 * vnoise(wp * vec2(5.5, 2.2) + n * 3.0));
    float glint = smoothstep(0.8, 0.95, vnoise(wp * 2.7 + n * 11.0));
    float cool = smoothstep(0.15, 0.5, z);
    float flk = smoothstep(0.78, 0.92, vnoise(wp * 0.9 + n * 7.0 + 20.0));
    cool *= 1.0 - flk * 0.85;
    float hueC = hue + 0.1 + 0.04 * (vnoise(wp * 0.5 + n * 5.0) - 0.5);
    float sK = edges ? 1.0 : mix(0.3, 1.5, spread);
    float uu = mod(n, 2.0) > 0.5 ? -u : u;
    float cwid = 0.9 / (1.0 + coc * 0.8);
    vec3 ln = lineProfile(uu, wd, sK, hueC, cwid, edges);
    if (cool > 0.01) ln = mix(ln, lineProfile(uu, wd, sK, 0.6 + 0.12 * (vnoise(wp * 0.6 + 9.0) - 0.5), cwid, edges), cool * 0.85);
    float spark = 1.0 + high * 2.5 * smoothstep(0.7, 1.0, vnoise(wp * 4.0 + vec2(T * 3.0, 0.0)));
    float fade = 1.0 / (1.0 + coc * 0.6) / (1.0 + 3.0 * wd / lamPx);
    float keyL = smoothstep(1.4, -0.5, g.x);
    float lm = keyL * seg * (1.0 + 2.5 * glint) * spark * ig * fade;
    col += ln * lm * (edges ? 1.0 : 1.9);
    float gl2 = smoothstep(0.84, 0.96, vnoise(wp * 7.0 + n * 3.0 + 50.0));
    col += vec3(1.0, 0.97, 0.92) * gl2 * exp(-pow(u / (wd * 0.8), 2.0)) * keyL * ig * fade * (edges ? 1.0 : 3.0);
    // The far-side rim.
    float qb = (-sT - 1.1) / 1.6;
    float nb = clamp(floor(qb + 0.5), 0.0, 1.0);
    float ub = (qb - nb) * 1.6 * gi / pxs;
    float segb = smoothstep(0.45, 0.75, vnoise(wp * 1.7 + nb * 5.0 + 20.0));
    col += lineProfile(ub, wd * 0.8, sK, hueC + 0.4, 0.5, edges) * 0.3 * segb * ig * fade * step(0.0, -sT - 0.5);
    // Bloom around the line, wider than it, stronger where out of focus.
    vec3 bl = lineProfile(u, wd * 5.0, sK, hueC, 0.0, edges);
    col += bl * (0.03 + 0.07 * clamp(coc, 0.0, 2.0)) * glow * keyL * seg * ig * fade;
    // Soften the very top rows.
    col *= 1.0 - 0.15 * smoothstep(0.34, 0.5, p0.y);
    return col;
}

// --------------------------------------------------------------- top view

const float RATE = 1.0;

vec3 rainbow3(float s, float off0, float kk, float wl) {
    vec3 ph = fract(vec3(s + off0) + vec3(0.0, 0.33, 0.66) * kk * 0.3) - 0.5;
    vec3 q = ph / wl;
    return exp(-q * q);
}


vec3 ringsView(vec2 p0, float T, float ph, float turn, float bass, float high) {
    vec3 col = vec3(0.004, 0.005, 0.009);
    vec2 tq = rot(0.52) * (p0 - vec2(0.12, 0.0));
    float d1 = abs(sdBox(tq, vec2(0.80, 0.50)));
    float d2 = abs(sdBox(tq, vec2(0.775, 0.475)));
    col += vec3(0.45, 0.62, 0.8) * (exp(-d1 / 0.0035) * 0.5 + exp(-d2 / 0.003) * 0.28);
    col += vec3(0.5, 0.62, 0.8) * 0.5 * exp(-length(p0 - vec2(0.52, 0.3)) / 0.03);
    if (sdBox(tq, vec2(0.80, 0.50)) < 0.0) { col += vec3(0.006, 0.008, 0.012); }

    vec2 q = p0 - vec2(0.0, -0.03);
    float r = length(q);
    float R = 0.38;
    if (r < R + 0.03) {
        float amp = amplitude * (0.75 + 0.7 * bass);
        float kr = (TAU / 0.07) * pitch;
        float rr = cos(kr * r - ph * 1.3);
        vec2 dirr = q / max(r, 1e-4);
        vec3 hq;
        vec3 sf = lattice5(q * 20.0, ph, T, turn * 0.2, TAU / 0.8 * pitch, 0.0, 1.0, hq);
        float envl = 0.8 + 0.2 * cos(5.0 * atan(q.y, q.x) + turn);
        vec2 g = (envl * amp * (-kr * sin(kr * r - ph * 1.3)) * dirr + 0.08 * amp * sf.yz * 20.0) * 0.012;
        float sT = dot(g, vec2(0.7, 0.7));
        float gm = length(g);
        float mask = smoothstep(0.1, 0.5, gm);
        float kk = mix(0.35, 1.2, spread * (0.4 + 0.6 * r / R));
        float spark = 1.0 + high * 2.0 * smoothstep(0.7, 1.0, vnoise(q * 90.0 + T * 4.0));
        vec3 rb = rainbow3(sT * RATE, hue + 0.2 * r / R, kk * 3.0, 0.09);
        vec3 rbW = rainbow3(sT * RATE, hue + 0.2 * r / R, kk * 3.0, 0.3);
        vec3 disc = (rb * 1.5 + rbW * 0.35 * glow) * mask * spark;
        float core = exp(-r * r / 0.004);
        disc = mix(disc, vec3(dot(disc, vec3(0.33))), core * 0.6) + dome_color * core * 0.5;
        col += disc * (1.0 - smoothstep(R - 0.015, R + 0.02, r));
    }
    // Ripple speckle beyond the disc, lower right.
    vec2 id = floor(p0 * 40.0);
    float h = _hash12(id);
    float inT = smoothstep(0.0, 0.3, p0.x - 0.1) * smoothstep(0.1, -0.3, p0.y);
    vec2 fc = fract(p0 * 40.0) - 0.5;
    col += vec3(0.7, 0.85, 1.0) * step(0.93, h) * inT * (1.0 - smoothstep(0.05, 0.15, length(fc))) * 0.5 * (0.6 + 0.4 * sin(T * 2.0 + h * 40.0));
    return col;
}

// ------------------------------------------------------------------ crown

float crownSdf(vec2 q, float Hc, float rx, float lean, float bid, float ps) {
    float dCol = sdTaper(q, vec2(0.0, -0.01), vec2(lean, Hc), 0.035 + 0.02 * min(ps, 1.0), 0.016);
    dCol += 0.003 * sin(q.y * 70.0 + bid * 3.0) * smoothstep(0.0, 0.1, q.y);
    float dBall = length(q - vec2(lean, Hc + 0.004)) - (0.022 + 0.008 * _hash12(vec2(bid, 9.0)));
    float dFlare = (length(q * vec2(1.0 / rx, 1.0 / 0.032)) - 1.0) * 0.032;
    float d = smin(smin(dCol, dBall, 0.025), dFlare, 0.035);
    for (int i = 0; i < 5; i++) {
        float fi = float(i);
        float hh = (0.25 + 0.55 * _hash12(vec2(fi + bid * 7.0, 2.0))) * Hc * 0.42 * (1.0 - 0.12 * abs(fi - 2.0));
        float xx = (fi - 2.0) * 0.36 * rx * (0.9 + 0.2 * _hash12(vec2(fi, bid)));
        d = smin(d, sdTaper(q, vec2(xx, 0.0), vec2(xx * 1.12, hh), 0.02, 0.005), 0.02);
    }
    return d;
}

// A tiny glossy bead of the same black liquid.
void bead(inout vec3 col, vec2 q, vec2 c, float r, float px) {
    float d = length(q - c) - r;
    float a = 1.0 - smoothstep(-px, px, d);
    vec2 t = q - c - vec2(-0.3, 0.4) * r;
    float hi = exp(-dot(t, t) / (0.1 * r * r));
    float rim = exp(-pow((d + 0.0012) / 0.0014, 2.0)) * smoothstep(0.2, -0.5, (q.x - c.x) / r);
    vec3 b = vec3(0.01, 0.014, 0.025) + dome_color * 0.12 * smoothstep(0.0, -r, q.y - c.y);
    col = mix(col, b, a) + (vec3(0.9, 0.95, 1.0) * hi + ramp(0.1 + q.x * 30.0) * rim) * a;
}

// A droplet crown of black liquid, standing only while the spring lifts it.
void crown(inout vec3 col, vec2 p, float pos, float bid, float high, float T) {
    if (pos < 0.03) { return; }
    float ps = clamp(pos, 0.0, 1.2);
    float Hc = 0.05 + 0.36 * ps;
    vec2 base = vec2((_hash12(vec2(bid, 1.7)) - 0.5) * 1.1, focus - 0.05 + (_hash12(vec2(bid, 4.1)) - 0.5) * 0.1);
    vec2 q = p - base;
    float rx = 0.07 + 0.1 * min(ps, 1.0);
    if (abs(q.x) > rx + 0.3 || q.y > Hc + 0.12 || q.y < -0.14) { return; }
    float px = 0.75 / RENDERSIZE.y;
    float lean = 0.01 * sin(T * 0.7 + bid);
    float appear = smoothstep(0.03, 0.2, ps);

    // The splash ring as raised water: a ridge with its lit lip on the left.
    float er = length(vec2(q.x, q.y * 4.2));
    float Ra = 0.08 + 0.2 * ps;
    float ru = (er - Ra) * 1080.0;
    float litR = smoothstep(0.6, -0.7, q.x / Ra);
    col *= 1.0 - 0.45 * exp(-pow((ru - 7.0) / 10.0, 2.0)) * appear;
    col += (ramp(0.08 + ru * 0.03 + q.x * 2.0) * exp(-pow((ru + 2.0) / 4.5, 2.0)) + vec3(1.0) * exp(-pow((ru + 3.0) / 1.4, 2.0)) * 0.4) * 0.6 * litR * appear;

    float d = crownSdf(q, Hc, rx, lean, bid, ps);
    float e = 0.004;
    vec2 n2 = normalize(vec2(crownSdf(q + vec2(e, 0.0), Hc, rx, lean, bid, ps) - crownSdf(q - vec2(e, 0.0), Hc, rx, lean, bid, ps),
                             crownSdf(q + vec2(0.0, e), Hc, rx, lean, bid, ps) - crownSdf(q - vec2(0.0, e), Hc, rx, lean, bid, ps)) + 1e-5);
    float dep = clamp(-d / 0.035, 0.0, 1.0);
    vec3 n3 = normalize(vec3(n2 * (1.0 - dep), max(dep, 0.05)));
    vec3 rr = reflect(vec3(0.0, 0.0, -1.0), n3);
    float key = exp(-pow(length(rr.xy - vec2(-0.5, 0.6)) / 0.5, 2.0));
    vec3 envc = mix(vec3(0.01, 0.012, 0.025), vec3(0.07, 0.08, 0.12), clamp(rr.y * 0.5 + 0.5, 0.0, 1.0)) + vec3(0.34, 0.34, 0.36) * 0.8 * key;
    float fr = 0.15 + 0.85 * pow(1.0 - n3.z, 3.0);
    float belly = exp(-pow((q.y - 0.25 * Hc) / (0.25 * Hc + 0.03), 2.0));
    vec3 body = envc * fr + dome_color * 0.4 * belly * n3.z * (0.5 + 0.5 * cos(q.x * 10.0 + 1.0));

    float u = d * 1080.0;
    float lit = smoothstep(0.3, -0.6, n2.x);
    float lip = smoothstep(0.0, 0.05, q.y);
    vec3 hl = (ramp(0.08 + (u + 5.0) * 0.05 + q.y * 3.0) * exp(-pow((u + 5.0) / 4.0, 2.0)) * 1.5
               + vec3(1.0) * exp(-pow((u + 2.5) / 1.3, 2.0)) * 1.2) * lit;
    hl += ramp(0.55 + q.y * 4.0) * exp(-pow((u + 2.0) / 1.2, 2.0)) * 0.4 * (1.0 - lit);
    body += hl * lip * (0.7 + 0.5 * spread);

    float a = (1.0 - smoothstep(-px, px, d)) * smoothstep(-0.03, 0.02, q.y);
    float shade = mix(1.0, 0.5, exp(-max(d, 0.0) / 0.012));
    col = mix(col * shade, body, a);

    for (int i = 0; i < 5; i++) {
        float fi = float(i);
        float hh = (0.25 + 0.55 * _hash12(vec2(fi + bid * 7.0, 2.0))) * Hc * 0.42 * (1.0 - 0.12 * abs(fi - 2.0));
        float xx = (fi - 2.0) * 0.36 * rx * (0.9 + 0.2 * _hash12(vec2(fi, bid)));
        bead(col, q, vec2(xx * 1.12, hh + 0.007), 0.008, px);
    }
    bead(col, q, vec2(0.14 * sin(T * 0.5 + 1.0 + bid), 0.55 * Hc + 0.02), 0.007, px);
    bead(col, q, vec2(-0.12 * cos(T * 0.4), 0.35 * Hc + 0.02), 0.006, px);

    vec2 t = q - vec2(lean - 0.006, Hc + 0.008);
    float hi = exp(-dot(t, t) / 0.00004) * 1.4;
    hi += 0.5 * (1.0 + high) * exp(-max(sparkle(t, 0.03), 0.0) / 0.0012);
    col += vec3(0.85, 0.92, 1.0) * hi * appear;
}

// ------------------------------------------------------------------ panel

vec4 panel() {
    vec4 c0 = texelFetch(clock, ivec2(0, 0), 0);
    vec4 c1 = texelFetch(clock, ivec2(1, 0), 0);
    float T = c0.y;
    float ph = c0.z;
    float turn = c0.w;
    float bass = clamp(syn_BassLevel, 0.0, 1.0) * reactivity;
    float high = clamp(syn_HighLevel, 0.0, 1.0) * reactivity;
    float cpos = c1.x * (1.0 + 0.15 * bass);
    float bid = floor(splash + 0.05);

    vec2 p0 = _uvc;
    int vw = int(floor(view + 0.5));
    vec3 col;
    if (vw == 1) {
        col = ringsView(p0, T, ph, turn, bass, high);
    } else {
        col = macroWater(p0, T, ph, turn, bass, high, vw == 2);
    }
    if (vw == 0) { crown(col, p0, cpos, bid, high, T); }

    float vig = 1.0 - 0.3 * dot(p0, p0);
    return vec4(shoulder(col * vig * brightness), 1.0);
}

vec4 renderMain(void) {
    if (PASSINDEX == 0) { return clockPass(); }
    return panel();
}
