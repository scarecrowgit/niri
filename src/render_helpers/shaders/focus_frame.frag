precision highp float;

#if defined(DEBUG_FLAGS)
uniform float niri_tint;
#endif

uniform float niri_alpha;

varying vec2 niri_v_coords;

// ashd: the frame around the focused window, or its glow.
//
// Positions are relative to the box that the colours run through: the outer edge of the frame, or
// the rectangle that is blurred.

uniform vec2 elem_offset; // where this element starts in the box
uniform vec2 elem_size;
uniform vec2 box_size;
uniform vec4 box_radius;
uniform float px; // size of a pixel

uniform float width; // of the frame
uniform float sigma; // of the blur; 0 draws the frame

// What the glow does not cover: the window, relative to the box.
uniform vec4 hole;
uniform vec4 hole_radius;

uniform vec2 fade; // opacity at the top and at the bottom
uniform float reveal; // only what is to the left of this is there

uniform vec2 grad_vec;
uniform vec4 at0;
uniform vec4 at1;
uniform vec4 color0;
uniform vec4 color1;
uniform vec4 color2;
uniform vec4 color3;
uniform vec4 color4;
uniform vec4 color5;
uniform vec4 color6;
uniform vec4 color7;

vec4 step_to(vec4 color, vec4 next, float from, float to, float t) {
    return mix(color, next, clamp((t - from) / max(to - from, 1e-5), 0.0, 1.0));
}

vec4 gradient(vec2 p) {
    float t = dot(p - box_size * 0.5, grad_vec) + 0.5;
    vec4 color = color0;
    color = step_to(color, color1, at0.x, at0.y, t);
    color = step_to(color, color2, at0.y, at0.z, t);
    color = step_to(color, color3, at0.z, at0.w, t);
    color = step_to(color, color4, at0.w, at1.x, t);
    color = step_to(color, color5, at1.x, at1.y, t);
    color = step_to(color, color6, at1.y, at1.z, t);
    color = step_to(color, color7, at1.z, at1.w, t);
    return color;
}

// How much of the pixel at p is in a rectangle.
float rect_coverage(vec2 p, vec2 size, vec4 radius) {
    vec2 mid = size * 0.5;
    float r = p.y < mid.y ? (p.x < mid.x ? radius.x : radius.y)
                          : (p.x < mid.x ? radius.w : radius.z);
    // Distances to the closest edges, positive inside.
    vec2 q = mid - abs(p - mid);
    if (q.x >= r || q.y >= r) {
        vec2 c = clamp(q / px + 0.5, 0.0, 1.0);
        return c.x * c.y;
    }
    return clamp((r - distance(q, vec2(r))) / px + 0.5, 0.0, 1.0);
}

// The same polynomial as in shadow.frag.
vec2 erf(vec2 x) {
    vec2 s = sign(x), a = abs(x);
    x = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
    x *= x;
    return s - s / (x * x);
}

void main() {
    vec2 p = elem_offset + niri_v_coords * elem_size;

    vec4 color;
    float value;
    if (sigma > 0.0) {
        // A blurred rectangle is the product of a blurred step in each direction.
        float k = sqrt(0.5) / sigma;
        vec2 v = 0.5 * (erf(p * k) - erf((p - box_size) * k));
        value = v.x * v.y;
        value *= 1.0 - rect_coverage(p - hole.xy, hole.zw, hole_radius);
        color = gradient(clamp(p, vec2(0.0), box_size));
    } else {
        vec2 inner_size = box_size - 2.0 * width;
        vec4 inner_radius = max(box_radius - width, 0.0);
        value = rect_coverage(p, box_size, box_radius)
            - rect_coverage(p - width, inner_size, inner_radius);
        color = gradient(p);
    }

    value *= mix(fade.x, fade.y, clamp(p.y / box_size.y, 0.0, 1.0));
    value *= clamp((reveal - p.x) / px + 0.5, 0.0, 1.0);

    color = color * (max(value, 0.0) * niri_alpha);

#if defined(DEBUG_FLAGS)
    if (niri_tint == 1.0)
        color = vec4(0.0, 0.2, 0.0, 0.2) + color * 0.8;
#endif

    gl_FragColor = color;
}
