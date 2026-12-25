precision highp float;

#if defined(DEBUG_FLAGS)
uniform float niri_tint;
#endif

uniform float niri_alpha;

varying vec2 niri_v_coords;

// ashd: a line of light. It runs from `start` to the right, turns up or down at x = run_x, and
// turns to the right again to get to `end`.

uniform vec2 elem_offset;
uniform vec2 elem_size;
uniform float px; // size of a pixel

uniform vec2 start;
uniform vec2 end;
uniform float run_x;
uniform float bend; // radius of the turns

uniform vec4 color;
uniform float width;
uniform float opacity;
uniform vec3 glow; // width, sigma, opacity
uniform float ramp; // length over which it gets bright

float to_segment(vec2 p, vec2 a, vec2 b) {
    vec2 ab = b - a;
    float t = clamp(dot(p - a, ab) / max(dot(ab, ab), 1e-6), 0.0, 1.0);
    return distance(p, a + ab * t);
}

// A quarter of a circle at the corner v, between a line that comes in direction `i` and one that
// goes on in direction `o`.
float to_turn(vec2 p, vec2 v, vec2 i, vec2 o) {
    vec2 q = p - (v + (o - i) * bend);
    if (dot(q, i) < 0.0 || dot(q, o) > 0.0)
        return 1e6;
    return abs(length(q) - bend);
}

float to_path(vec2 p) {
    vec2 right = vec2(1.0, 0.0);
    vec2 down = vec2(0.0, end.y < start.y ? -1.0 : 1.0);
    vec2 v1 = vec2(run_x, start.y);
    vec2 v2 = vec2(run_x, end.y);

    float d = to_segment(p, start, v1 - right * bend);
    d = min(d, to_segment(p, v1 + down * bend, v2 - down * bend));
    d = min(d, to_segment(p, v2 + right * bend, end));
    if (bend > 0.0) {
        d = min(d, to_turn(p, v1, right, down));
        d = min(d, to_turn(p, v2, down, right));
    }
    return d;
}

vec2 erf(vec2 x) {
    vec2 s = sign(x), a = abs(x);
    x = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    x *= x;
    return s - s / (x * x);
}

void main() {
    vec2 p = elem_offset + niri_v_coords * elem_size;
    float d = to_path(p);

    // Below the size of a pixel a line gets fainter, not thinner.
    float core = clamp((width * 0.5 - d) / px + 0.5, 0.0, min(width / px, 1.0)) * opacity;

    vec2 edges = vec2(d + glow.x * 0.5, d - glow.x * 0.5);
    float soft = 0.0;
    if (glow.y > 0.0) {
        vec2 e = erf(edges * (sqrt(0.5) / glow.y));
        soft = 0.5 * (e.x - e.y) * glow.z;
    } else {
        soft = clamp(0.5 - edges.y / px, 0.0, 1.0) * glow.z;
    }

    // The line is over its glow.
    float value = core + soft * (1.0 - core);
    value *= clamp((p.x - start.x) / max(ramp, 1e-3), 0.0, 1.0);

    vec4 result = color * (value * niri_alpha);

#if defined(DEBUG_FLAGS)
    if (niri_tint == 1.0)
        result = vec4(0.0, 0.2, 0.0, 0.2) + result * 0.8;
#endif

    gl_FragColor = result;
}
