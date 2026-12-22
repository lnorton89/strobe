// Orbital Nebula (VR) — Strobe, made for VR's immersive mode (D761).
//
// strobe_VrOrigin() and strobe_VrDir() give each pixel's ray in metres
// (-z ahead, +y up, the origin where your head was when the headset
// started), one per eye. The motes are near enough for the two eyes to
// disagree about them, which is what makes them float in front of you; the
// planet is 35 m out and the nebula and stars at infinity, as far as they
// should be. On a screen the rays are Strobe's forward camera, turned
// slowly by screen_pan.
//
// The motes: the ray is stepped cell by cell through a 1.6 m grid (a 3D
// DDA, at most MOTE_CELLS cells) and each cell may hold one mote. A mote's
// glow stays inside its own cell, so no cell edge ever shows. Pixels side by
// side pass the same few motes, so a half-size pass (`moteBuf`) does the
// stepping and lists the motes each 2x2 block of pixels can touch, and the
// full-size pass lights only those, exactly (D1151).

const float MOTE_CELL = 1.6;
const int MOTE_CELLS = 28;
const int MOTE_CELLS_MIN = 8;

// The planet: out ahead and to the left, planet_distance metres away.
vec3 planetCentre() {
    return normalize(vec3(-15.0, 5.0, -32.0)) * planet_distance;
}

mat3 yaw(float a) {
    float c = cos(a);
    float s = sin(a);
    return mat3(c, 0.0, -s, 0.0, 1.0, 0.0, s, 0.0, c);
}

// A cosine palette through cream, tan and rust (gas giant bands).
vec3 bandColor(float x) {
    vec3 phase = vec3(0.0, 0.07, 0.16) + planet_hue;
    return vec3(0.62, 0.47, 0.34) + vec3(0.32, 0.26, 0.2) * cos(2.0 * PI * (x * 0.8 + phase));
}

vec3 starDir() {
    return normalize(vec3(0.7, 0.35, 0.3));
}

// The nebula, at infinity: a function of direction only, and smooth, so it
// is drawn into a third-size buffer (pass 0) and the final pass reads it
// back bilinearly (G-13). The stars and the star's flare are sharp, so they
// stay at full resolution in space().
vec3 nebulaOnly(vec3 rd) {
    float breathe = 1.0 + 0.35 * syn_BassLevel * reactivity;
    vec3 q = rd * 2.2;
    vec3 warp = vec3(_fbm(q + vec3(0.0, 0.0, TIME * 0.01), 4.0),
                     _fbm(q + vec3(5.2, 1.3, 2.8), 4.0),
                     _fbm(q + vec3(1.7, 9.2, 4.1), 4.0));
    float n = _fbm(q * 1.4 + 2.5 * warp, 5.0);
    // Clear space: the wisps and the dust below only shape the cloud.
    if (n <= 0.35) {
        return vec3(0.0);
    }
    float m = _fbm(q * 3.1 - warp, 4.0);
    float cloud = smoothstep(0.35, 0.85, n);
    float wisps = smoothstep(0.5, 0.95, m) * cloud;
    vec3 col = mix(nebula_a, nebula_b, smoothstep(0.3, 0.8, warp.x));
    vec3 neb = col * cloud * 0.28 + mix(nebula_b, vec3(1.0, 0.85, 0.6), 0.4) * wisps * 0.35;
    // Dark dust lanes across the bright parts.
    neb *= 1.0 - 0.75 * smoothstep(0.55, 0.75, _fbm(q * 5.0 + warp * 3.0, 3.0));
    return neb * nebula * breathe;
}

// The ray for this pixel, the same in the nebula pass and the final pass.
vec3 viewDir() {
    vec3 rd = strobe_VrDir();
    if (!strobe_VrActive()) {
        rd = yaw(sin(TIME * 0.05 * screen_pan) * 0.9 + 0.25) * rd;
    }
    return rd;
}

// The nebula (from its buffer) and the stars, at infinity.
vec3 space(vec3 rd) {
    vec3 c = vec3(0.004, 0.004, 0.012) + texture(nebulaBuf, _uv).rgb;

    // Stars from a grid of directions on the cube, so none bunch at a pole.
    vec3 s = rd * 120.0;
    vec3 cell = floor(s);
    vec3 rnd = _hash33(cell);
    if (rnd.x > 1.0 - 0.14 * stars) {
        vec3 centre = cell + 0.3 + 0.4 * rnd;
        float d = length(s - centre - rd * dot(centre - s, rd));
        float twinkle = 0.7 + 0.3 * sin(TIME * (1.5 + 4.0 * rnd.y) + rnd.z * 60.0);
        float size = 0.08 + 0.12 * rnd.y;
        vec3 tint = mix(vec3(0.7, 0.8, 1.0), vec3(1.0, 0.85, 0.7), rnd.z);
        c += tint * smoothstep(size, 0.0, d) * twinkle * (0.6 + 1.4 * rnd.z);
    }
    // The star that lights the planet, flaring on hits.
    float sd = max(dot(rd, starDir()), 0.0);
    float flare = clamp(syn_BassHits * reactivity, 0.0, 1.5);
    c += vec3(1.0, 0.9, 0.75) * (pow(sd, 3000.0) * 6.0 + pow(sd, 90.0) * (0.25 + 0.35 * flare));
    return c;
}

// The planet's spin axis and the ring plane's normal.
vec3 planetAxis() {
    return normalize(vec3(0.25, 1.0, 0.2));
}

// Ray against a sphere: the near hit, or -1.
float sphereHit(vec3 ro, vec3 rd, vec3 c, float r) {
    vec3 oc = ro - c;
    float b = dot(oc, rd);
    float h = b * b - (dot(oc, oc) - r * r);
    if (h < 0.0) {
        return -1.0;
    }
    return -b - sqrt(h);
}

vec3 planetSurface(vec3 p, vec3 rd) {
    vec3 n = normalize(p - planetCentre());
    vec3 axis = planetAxis();
    float lat = dot(n, axis);
    float lon = atan(dot(n, normalize(cross(axis, vec3(0.0, 0.0, 1.0)))), dot(n, vec3(0.0, 0.0, 1.0)));
    float turb = _fbm(vec2(lon * 2.0 + TIME * 0.02 * spin, lat * 9.0), 4.0);
    float bands = lat * 6.0 + 0.6 * turb + 0.15 * sin(lon * 3.0 + lat * 20.0);
    vec3 albedo = bandColor(bands);
    // A storm, turning.
    vec2 storm = vec2(lon - 0.6 - TIME * 0.01 * spin, (lat + 0.25) * 3.0);
    float eye = exp(-dot(storm, storm) * 9.0);
    albedo = mix(albedo, vec3(0.95, 0.45, 0.25), eye * 0.8);
    float diffuse = max(dot(n, starDir()), 0.0);
    // The rings' shadow on the planet.
    float tRing = -dot(p - planetCentre(), axis) / dot(starDir(), axis);
    vec3 onRing = p + starDir() * tRing;
    float rr = length(onRing - planetCentre()) * (9.0 / planet_size);
    float ringShadow = tRing > 0.0 && rings > 0.5 ? 1.0 - 0.7 * smoothstep(11.5, 12.5, rr) * (1.0 - smoothstep(18.5, 19.5, rr)) : 1.0;
    vec3 col = albedo * (0.03 + diffuse * 1.25 * ringShadow);
    // Its atmosphere at the rim.
    float rim = pow(1.0 - max(dot(n, -rd), 0.0), 3.0);
    col += vec3(0.35, 0.55, 1.0) * rim * (0.2 + 0.8 * diffuse);
    return col;
}

// The rings: colour and coverage where the ray crosses the ring plane.
vec4 ringLayer(vec3 ro, vec3 rd, out float t) {
    vec3 axis = planetAxis();
    float denom = dot(rd, axis);
    t = -1.0;
    if (abs(denom) < 1e-4) {
        return vec4(0.0);
    }
    t = dot(planetCentre() - ro, axis) / denom;
    if (t <= 0.0) {
        return vec4(0.0);
    }
    vec3 p = ro + rd * t;
    float r = length(p - planetCentre()) * (9.0 / planet_size);
    float inside = smoothstep(11.5, 12.0, r) * (1.0 - smoothstep(19.0, 19.6, r));
    if (inside <= 0.0) {
        return vec4(0.0);
    }
    float fr = fwidth(r) + 1e-4;
    float grooves = 0.7 + 0.3 * sin(r * 9.0 + 2.0 * sin(r * 2.3));
    float gap = 1.0 - (1.0 - smoothstep(15.4 - fr, 15.4 + fr, r)) * smoothstep(14.9 - fr, 14.9 + fr, r);
    float density = inside * gap * mix(grooves, 0.55, smoothstep(0.3, 1.0, fr * 4.0));
    // The planet's shadow across the rings.
    vec3 toStar = starDir();
    float shadow = sphereHit(p, toStar, planetCentre(), planet_size) > 0.0 ? 0.08 : 1.0;
    vec3 col = bandColor(r * 0.1 + 0.3) * (0.25 + 0.9 * shadow) * (0.85 + 0.6 * syn_MidLevel * reactivity);
    return vec4(col, density * 0.85);
}

// How many cells a ray steps. mote_quality 1 steps all MOTE_CELLS; lower
// stops sooner, so the farthest motes go first and the near ones, which carry
// the depth, stay.
int moteCells() {
    return MOTE_CELLS_MIN + int(floor(float(MOTE_CELLS - MOTE_CELLS_MIN) * mote_quality + 0.5));
}

// Where a ray from `ro` starts in the drifting grid, in cells.
vec3 moteStart(vec3 ro) {
    return (ro + vec3(0.13, -0.22, 0.09) * TIME * drift) / MOTE_CELL;
}

// The ray's walk through the grid: how far to the next wall on each axis,
// moved on past the nearest one.
struct Walk {
    vec3 cell;
    vec3 stepDir;
    vec3 delta;
    vec3 tMax;
};

Walk walkFrom(vec3 pos, vec3 rd) {
    Walk w;
    w.cell = floor(pos);
    w.stepDir = sign(rd);
    w.delta = abs(1.0 / max(abs(rd), vec3(1e-5)));
    w.tMax = (w.stepDir * (w.cell - pos) + w.stepDir * 0.5 + 0.5) * w.delta;
    return w;
}

void walkOn(inout Walk w) {
    if (w.tMax.x < w.tMax.y && w.tMax.x < w.tMax.z) {
        w.cell.x += w.stepDir.x;
        w.tMax.x += w.delta.x;
    } else if (w.tMax.y < w.tMax.z) {
        w.cell.y += w.stepDir.y;
        w.tMax.y += w.delta.y;
    } else {
        w.cell.z += w.stepDir.z;
        w.tMax.z += w.delta.z;
    }
}

// The half-size pass: up to four motes this block of pixels' rays can touch,
// each as its cell's place from the first cell, packed into one number of at
// least 2. An empty slot is 0. A first slot of exactly 1 means there are more
// than four, and the full-size pass steps the grid itself (as it would if the
// driver could only give this buffer 8 bits, where every number becomes 1).
vec4 motesNear(vec3 ro, vec3 rd) {
    vec4 list = vec4(0.0);
    if (motes <= 0.0) {
        return list;
    }
    // How far apart the block's corner rays and its middle one are, for each
    // cell out.
    float apart = 0.55 * (length(dFdx(rd)) + length(dFdy(rd)));
    vec3 pos = moteStart(ro);
    Walk w = walkFrom(pos, rd);
    vec3 first = w.cell - 32.0;
    int cells = moteCells();
    int found = 0;
    for (int i = 0; i < MOTE_CELLS; i++) {
        if (i >= cells) {
            break;
        }
        if (_hash33(w.cell + 17.0).x < motes * 0.7) {
            vec3 to = w.cell + 0.3 + 0.4 * _hash33(w.cell + 91.0) - pos;
            float along = dot(to, rd);
            vec3 off = rd * along - to;
            float reach = 0.28 + along * apart;
            if (along > 0.0 && dot(off, off) < reach * reach) {
                vec3 at = w.cell - first;
                float id = at.x + 64.0 * at.y + 4096.0 * at.z;
                if (found == 0) {
                    list.x = id;
                } else if (found == 1) {
                    list.y = id;
                } else if (found == 2) {
                    list.z = id;
                } else if (found == 3) {
                    list.w = id;
                } else {
                    return vec4(1.0);
                }
                found++;
            }
        }
        walkOn(w);
    }
    return list;
}

// The motes: glow summed over the block's list, or, where that ran over,
// along the ray through the grid.
vec3 motesAlong(vec3 ro, vec3 rd, float limit) {
    vec4 list = texelFetch(moteBuf, ivec2(_uv * vec2(textureSize(moteBuf, 0))), 0);
    if (list.x <= 0.0) {
        return vec3(0.0);
    }
    bool listed = list.x > 1.5;
    vec3 pos = moteStart(ro);
    Walk w = walkFrom(pos, rd);
    vec3 first = floor(pos) - 32.0;
    vec3 glow = vec3(0.0);
    float sparkle = 1.0 + 1.5 * syn_HighLevel * reactivity;
    float swell = 1.0 + 0.6 * syn_BassHits * reactivity;
    int cells = listed ? 4 : moteCells();
    for (int i = 0; i < MOTE_CELLS; i++) {
        if (i >= cells || list.x <= 0.0) {
            break;
        }
        vec3 cell = w.cell;
        if (listed) {
            float id = list.x;
            float z = floor(id / 4096.0);
            float y = floor((id - z * 4096.0) / 64.0);
            cell = first + vec3(id - z * 4096.0 - y * 64.0, y, z);
            list = vec4(list.yzw, 0.0);
        } else {
            walkOn(w);
        }
        vec3 rnd = _hash33(cell + 17.0);
        if (rnd.x < motes * 0.7) {
            vec3 centre = cell + 0.3 + 0.4 * _hash33(cell + 91.0);
            float along = dot(centre - pos, rd);
            float far = along * MOTE_CELL;
            vec3 off = pos + rd * along - centre;
            float d2 = dot(off, off);
            // A mote's glow ends 0.28 of a cell from its middle, and its core
            // well before that.
            if (along > 0.0 && far < limit && d2 < 0.0784) {
                float d = sqrt(d2);
                // Never smaller than a pixel, so far motes do not shimmer.
                float core = max(0.02 * mote_size * swell, far * 0.0016 / MOTE_CELL);
                float energy = (0.02 * mote_size / core) * (0.02 * mote_size / core);
                float shape = exp(-d2 / (core * core)) * energy + 0.09 * pow(max(1.0 - d / 0.28, 0.0), 3.0);
                vec3 tint = mix(nebula_a, nebula_b, rnd.y) + 0.35;
                float twinkle = 0.6 + 0.4 * sin(TIME * (2.0 + 5.0 * rnd.z) + rnd.y * 30.0);
                // Nearer than 30 cm is inside your head: fade it.
                float near = smoothstep(0.15, 0.45, far);
                glow += tint * shape * twinkle * sparkle * near * exp(-far * 0.035);
            }
        }
    }
    return glow;
}

vec4 renderMain() {
    vec3 ro = strobe_VrOrigin();
    vec3 rd = viewDir();
    if (PASSINDEX == 0) {
        // Behind the planet there is nothing to draw, but for a rim wide
        // enough that no sample at the planet's edge reaches past it.
        if (sphereHit(ro, rd, planetCentre(), planet_size - 0.012 * planet_distance) > 0.0) {
            return vec4(0.0, 0.0, 0.0, 1.0);
        }
        return vec4(nebulaOnly(rd), 1.0);
    }
    if (PASSINDEX == 1) {
        return motesNear(ro, rd);
    }
    vec3 col;
    float limit = 1e5;
    float tPlanet = sphereHit(ro, rd, planetCentre(), planet_size);
    float tRing;
    vec4 ring = ringLayer(ro, rd, tRing);
    if (tPlanet > 0.0) {
        col = planetSurface(ro + rd * tPlanet, rd);
        limit = tPlanet;
    } else {
        col = space(rd);
        // A faint halo of atmosphere around the disc.
        vec3 oc = planetCentre() - ro;
        float miss = length(oc - rd * dot(oc, rd)) - planet_size;
        if (dot(oc, rd) > 0.0) {
            col += vec3(0.3, 0.5, 1.0) * 0.25 * exp(-max(miss, 0.0) * 1.2);
        }
    }
    if (rings > 0.5 && tRing > 0.0 && (tPlanet < 0.0 || tRing < tPlanet)) {
        col = mix(col, ring.rgb, ring.a);
    }
    col += motesAlong(ro, rd, limit);
    col = col / (1.0 + col * 0.6);
    col = pow(col, vec3(0.9));
    return vec4(col, 1.0);
}
