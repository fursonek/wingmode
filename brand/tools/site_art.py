"""The pictures of the website: clouds and a desktop, both seen from straight above.

The clouds are volumes: a few spheres with noise on them, lit by one sun and marched through
on the graphics card. Every one is drawn by day, and those that need it by night.

    pip install moderngl numpy pillow
    python brand/tools/site_art.py            (everything, into site/img)
    python brand/tools/site_art.py a bank     (only these clouds)
    python brand/tools/site_art.py desktop    (only the windows)
"""
import math
import pathlib
import random
import sys

import moderngl
import numpy as np
from PIL import Image, ImageFilter

OUT = pathlib.Path(__file__).resolve().parents[2] / "site/img"

# ---------- shaders ----------

NOISE = """
uint hash(uvec3 v){
    v=v*1664525u+1013904223u;
    v.x+=v.y*v.z;
    v.y+=v.z*v.x;
    v.z+=v.x*v.y;
    v^=v>>16u;
    v.x+=v.y*v.z;
    v.y+=v.z*v.x;
    v.z+=v.x*v.y;
    return v.x^v.y^v.z;
}
vec3 h3(ivec3 p){
    uvec3 v=uvec3(p+ivec3(4096));
    v=v*1664525u+1013904223u;
    v.x+=v.y*v.z;
    v.y+=v.z*v.x;
    v.z+=v.x*v.y;
    v^=v>>16u;
    v.x+=v.y*v.z;
    v.y+=v.z*v.x;
    v.z+=v.x*v.y;
    return vec3(v)/4294967295.0;
}
float f1(vec3 p){
    ivec3 i=ivec3(floor(p));
    vec3 f=fract(p);
    float m=9.;
    for(int x=-1;x<=1;x++)for(int y=-1;y<=1;y++)for(int z=-1;z<=1;z++){
        ivec3 g=ivec3(x,y,z);
        vec3 r=vec3(g)+h3(i+g)-f;
        m=min(m,dot(r,r));
    }
    return sqrt(m);
}
float vn(vec3 p){
    ivec3 i=ivec3(floor(p));
    vec3 f=fract(p);
    f=f*f*f*(f*(f*6.-15.)+10.);
    float r=0.;
    for(int k=0;k<8;k++){
        ivec3 g=ivec3(k&1,(k>>1)&1,(k>>2)&1);
        vec3 w=mix(1.-f,f,vec3(g));
        r+=w.x*w.y*w.z*h3(i+g).x;
    }
    return r;
}
float fbm(vec3 p){
    float a=.5,s=0.;
    for(int i=0;i<5;i++){
        s+=a*vn(p);
        p=p*2.03+17.1;
        a*=.5;
    }
    return s;
}
"""

DENSITY = """#version 430
layout(local_size_x=8,local_size_y=8,local_size_z=8) in;
layout(r16f,binding=0) uniform writeonly image3D img;
layout(std430,binding=1) buffer B{
    vec4 blob[];
};
uniform vec3 ext;
uniform float seed;
uniform float rough;
uniform float soft;
uniform int z0;
""" + NOISE + """
float smin(float a,float b,float k){
    float h=max(k-abs(a-b),0.)/k;
    return min(a,b)-h*h*h*k/6.;
}
void main(){
    ivec3 id=ivec3(gl_GlobalInvocationID)+ivec3(0,0,z0);
    ivec3 n=imageSize(img);
    if(any(greaterThanEqual(id,n))) return;
    vec3 p=(vec3(id)+.5)/vec3(n)*ext;
    vec3 q=p+seed*7.31;
    vec3 w=vec3(fbm(q*1.6),fbm(q*1.6+31.7),fbm(q*1.6+77.3))-.5;
    vec3 pw=p+w*.42;
    float d=9.;
    for(int i=0;i<blob.length();i++) d=smin(d,length(pw-blob[i].xyz)-blob[i].w,.16);
    vec3 r=q+w*.22;
    float bumps = .30*(f1(r*2.6)-.55)+.155*(f1(r*5.6+3.)-.55)+.078*(f1(r*12.+9.)-.55)+.036*(f1(r*25.+5.)-.55);
    d+=bumps*rough;
    float wisp=fbm(q*7.+w*3.);
    float s=soft*mix(.35,3.6,smoothstep(.32,.68,wisp));
    float dens=clamp(-d/s,0.,1.);
    dens*=mix(.55,1.,smoothstep(.0,.25,-d));
    // thin veil just outside the body
    dens=max(dens,.10*smoothstep(.16,-.02,d)*smoothstep(.40,.72,wisp));
    imageStore(img,id,vec4(dens));
}
"""

# How much cloud lies between a point and the sun, and between it and the sky.
LIGHT = """#version 430
layout(local_size_x=8,local_size_y=8,local_size_z=8) in;
layout(rg16f,binding=0) uniform writeonly image3D img;
uniform sampler3D den;
uniform vec3 ext;
uniform vec3 sun;
uniform int z0;
float tau(vec3 p,vec3 dir,float len,int n){
    float s=0.,dt=len/float(n);
    for(int i=0;i<n;i++){
        vec3 u=(p+dir*dt*(float(i)+.5))/ext;
        if(any(lessThan(u,vec3(0)))||any(greaterThan(u,vec3(1)))) break;
        s+=texture(den,u).r*dt;
    }
    return s;
}
void main(){
    ivec3 id=ivec3(gl_GlobalInvocationID)+ivec3(0,0,z0);
    ivec3 n=imageSize(img);
    if(any(greaterThanEqual(id,n))) return;
    vec3 p=(vec3(id)+.5)/vec3(n)*ext;
    float up=tau(p,vec3(0,0,1),1.,20);
    for(int k=0;k<6;k++){
        float a=float(k)*1.0472;
        up+=tau(p,normalize(vec3(cos(a),sin(a),.75)),.7,14);
    }
    imageStore(img,id,vec4(tau(p,sun,1.6,64),up/7.,0,0));
}
"""

QUAD = """#version 430
in vec2 v;
out vec2 uv;
void main() {
    uv = v * .5 + .5;
    gl_Position = vec4(v, 0, 1);
}
"""

LOOK = """#version 430
in vec2 uv;
out vec4 o;
uniform sampler3D den,lig;
uniform vec3 ext;
uniform float seed,sigma;
uniform vec3 sunc,skyc,deep;
uniform float powder;
""" + NOISE + """
void main(){
    float T=1.;
    vec3 L=vec3(0);
    const int N=420;
    float dz=ext.z/float(N);
    float j=h3(ivec3(gl_FragCoord.xy,7)).x;
    for(int i=0;i<N;i++){
        float z=ext.z-(float(i)+j)*dz;
        vec3 p=vec3(uv*ext.xy,z);
        vec3 u=p/ext;
        float d=texture(den,u).r;
        if(d<=.0005) continue;
        vec3 pq=p+seed*7.31;
        pq+=(vec3(vn(pq*18.),vn(pq*18.+9.),vn(pq*18.+21.))-.5)*.05;
        float e=f1(pq*34.)*.45+f1(pq*78.)*.3+vn(pq*150.)*.2;
        d=max(0.,d-(1.-d)*e*.8);
        if(d<=0.) continue;
        vec2 t=texture(lig,u).rg*sigma;
        float s=0.,a=1.,b=1.;
        for(int k=0;k<5;k++){
            s+=a*exp(-t.x*b);
            a*=.58;
            b*=.36;
        }
        s/=2.05;
        float am=0.;
        a=1.;
        b=1.;
        for(int k=0;k<4;k++){
            am+=a*exp(-t.y*b);
            a*=.55;
            b*=.34;
        }
        am/=1.95;
        vec3 c=sunc*s*mix(1.,1.-exp(-d*sigma*.09),powder)+skyc*am+deep;
        float dt=exp(-d*sigma*dz);
        L+=T*(1.-dt)*c;
        T*=dt;
        if(T<.003) break;
    }
    float A=1.-T;
    vec3 c=A>0.?L/max(A,1e-4):vec3(0);
    o=vec4(c,A);
}
"""

# ---------- clouds ----------

DAY = dict(sunc=(1.16, .96, .80), skyc=(.24, .28, .32), deep=(.40, .565, .76))
NIGHT = dict(sunc=(.66, .78, .96), skyc=(.020, .036, .070), deep=(.016, .030, .058))

# kind, seed, size of the volume, pixels rendered, pixels kept, the lights, voxels per unit
CLOUDS = {
    "a": ("puff", 3, (3.0, 1.9), 1500, {"day": 1300, "night": 1200}, 300),
    "b": ("puff", 11, (2.8, 1.9), 1400, {"day": 900, "night": 900}, 300),
    "c": ("field", 5, (3.4, 2.2), 1500, {"day": 1100}, 300),
    "d": ("scud", 8, (3.4, 1.7), 1500, {"day": 1200}, 300),
    "bank": ("bank", 4, (5.2, 2.3), 2400, {"day": 2200, "night": 2200}, 230),
}
SHADES = ("a", "c")  # those that throw a shadow on the desktop
HEIGHT = .92


def spheres(kind, seed, ex, ey):
    r, out = random.Random(seed), []
    if kind == "puff":  # one body with towers
        cx, cy, turn = ex / 2, ey / 2, r.uniform(-.5, .3)
        for _ in range(26):
            t, s = r.gauss(0, .30), r.gauss(0, .13)
            x = cx + (t * math.cos(turn) - s * math.sin(turn)) * ex * .62
            y = cy + (t * math.sin(turn) + s * math.cos(turn)) * ey * 1.05
            k = max(0, 1 - abs(t) * 1.5)
            out.append((x, y, .16 + .30 * k * r.random() + .05 * r.random(), .09 + .17 * k * r.uniform(.6, 1.1)))
    elif kind == "bank":  # a long front, thick in the middle
        for _ in range(120):
            x = r.uniform(-.1, ex + .1)
            mid = ey * .5 + .16 * math.sin(x * 1.3 + seed) + .08 * math.sin(x * 3.1)
            y = r.gauss(mid, ey * .115)
            k = max(0, 1 - abs(y - mid) / (ey * .30))
            out.append((x, y, .16 + .34 * k * r.random(), .08 + .20 * k * r.uniform(.5, 1.1)))
        return np.array(out, "f4")
    elif kind == "field":  # many small ones
        for _ in range(9):
            cx, cy, big = r.uniform(.18, .82) * ex, r.uniform(.2, .8) * ey, r.uniform(.45, 1)
            for _ in range(9):
                out.append((cx + r.gauss(0, .17 * big), cy + r.gauss(0, .09 * big), .13 + .12 * r.random() * big, r.uniform(.05, .13) * big))
    elif kind == "scud":  # a loose trail
        for i in range(34):
            t = i / 33
            out.append((ex * (.12 + .76 * t), ey * (.62 - .26 * t) + r.gauss(0, .10), .15 + .12 * r.random(), r.uniform(.03, .13) * (1 - .5 * abs(t - .4))))
    # Nothing may touch the edge of the picture.
    return np.array([(x, y, z, w) for x, y, z, w in out if w + .13 < x < ex - w - .13 and w + .13 < y < ey - w - .13], "f4")


def put(program, **values):
    for name, value in values.items():
        program[name] = value


def render(ctx, name):
    """The cloud as one picture per light."""
    kind, seed, (ex, ey), wide, lights, voxels = CLOUDS[name]
    ext = (ex, ey, HEIGHT)
    n = [int(e * voxels) // 8 * 8 for e in ext]
    density, light = ctx.texture3d(n, 1, dtype="f2"), ctx.texture3d(n, 2, dtype="f2")
    for t in (density, light):
        t.filter = (moderngl.LINEAR, moderngl.LINEAR)
        t.repeat_x = t.repeat_y = t.repeat_z = False
    ctx.buffer(spheres(kind, seed, ex, ey).tobytes()).bind_to_storage_buffer(1)
    sun = np.array([-.72, .62, .62])
    sun /= np.linalg.norm(sun)

    def fill(source, target, **values):
        shader = ctx.compute_shader(source)
        target.bind_to_image(0, read=False, write=True)
        put(shader, ext=ext, **values)
        for z in range(0, n[2], 16):  # in slices, so that the driver does not give up on it
            shader["z0"] = z
            shader.run(n[0] // 8, n[1] // 8, 2)
            ctx.finish()

    fill(DENSITY, density, seed=float(seed), rough=1.0, soft=.05)
    density.use(0)
    fill(LIGHT, light, den=0, sun=tuple(sun))
    light.use(1)

    high = round(wide * ey / ex)
    look = ctx.program(QUAD, LOOK)
    quad = ctx.vertex_array(look, [(ctx.buffer(np.array([-1, -1, 1, -1, -1, 1, 1, 1], "f4").tobytes()), "2f", "v")])
    put(look, den=0, lig=1, ext=ext, seed=float(seed), sigma=46.0, powder=.35)
    for when in lights:
        put(look, **(DAY if when == "day" else NIGHT))
        target = ctx.framebuffer([ctx.texture((wide, high), 4, dtype="f4")])
        target.use()
        target.clear(0, 0, 0, 0)
        for y in range(0, high, 128):
            for x in range(0, wide, 256):
                ctx.scissor = (x, y, 256, 128)
                quad.render(moderngl.TRIANGLE_STRIP)
                ctx.finish()
        ctx.scissor = None
        px = np.frombuffer(target.read(components=4, dtype="f4"), "f4").reshape(high, wide, 4)[::-1]
        rgb = np.clip(px[..., :3], 0, None)
        rgb = np.where(rgb < .75, rgb, .75 + .25 * (1 - np.exp(-(rgb - .75) / .25)))
        alpha = np.clip(px[..., 3:] * 1.004 - .003, 0, 1)
        yield when, Image.fromarray((np.concatenate([rgb, alpha], -1) * 255 + .5).astype("u1"), "RGBA")


def trim(im, pad=6):
    seen = np.asarray(im)[..., 3] > 6
    ys, xs = np.where(seen.any(1))[0], np.where(seen.any(0))[0]
    return im.crop((max(0, xs[0] - pad), max(0, ys[0] - pad), min(im.width, xs[-1] + pad), min(im.height, ys[-1] + pad)))


def cloud(ctx, name):
    for when, im in render(ctx, name):
        if name == "bank":  # it goes on past the sides, where the light has nothing to hold on to
            im = im.crop((70, 0, im.width - 70, im.height))
        im = trim(im)
        wide = min(im.width, CLOUDS[name][4][when])
        im.resize((wide, round(im.height * wide / im.width)), Image.LANCZOS).save(OUT / f"cloud-{name}-{when}.webp", quality=74, alpha_quality=80, method=6)
        if name in SHADES and when == "day":
            small = im.getchannel("A").resize((320, round(im.height * 320 / im.width)))
            soft = Image.new("L", (400, small.height + 80), 0)
            soft.paste(small, (40, 40))
            shade = Image.new("RGBA", soft.size, (20, 70, 130, 0))
            shade.putalpha(soft.filter(ImageFilter.GaussianBlur(9)).point(lambda v: int(v * .30)))
            shade.save(OUT / f"shade-{name}.webp", quality=60, method=6)


# ---------- the desktop ----------

WHITE, DARK, FIELD, BLUE, ICE, GREY = "#fff", "#17498a", "#e7ebf0", "#1d5aa6", "#a8d8ff", "#b4c0ce"


class Desktop:
    def __init__(self):
        self.r, self.out = random.Random(7), []

    def rect(self, x, y, w, h, c, rx=0, more=""):
        self.out.append(f'<rect x="{x:g}" y="{y:g}" width="{w:g}" height="{h:g}" rx="{rx:g}" fill="{c}"{more}/>')

    def bar(self, x, y, w, c, h=3):
        self.rect(round(x, 1), y, round(w, 1), h, c, h / 2)

    def window(self, x, y, w, h, dark=False):
        self.rect(x + 4, y + 7, w, h, BLUE, 7, ' opacity=".16"')
        self.rect(x, y, w, h, DARK if dark else WHITE, 7)

    def sheet(self, x, y, w, h):
        self.window(x, y, w, h)
        self.bar(x + 9, y + 9, 34, BLUE)
        for j in range((h - 26) // 9):
            for i in range((w - 16) // 22):
                c = self.r.random()
                self.rect(x + 9 + i * 22, y + 20 + j * 9, 20, 7, BLUE if c > .97 else ICE if c > .80 else FIELD, 1)

    def text(self, x, y, w, h):
        self.window(x, y, w, h)
        self.bar(x + 10, y + 11, w * .42, BLUE, 5)
        for j in range((h - 32) // 8):
            self.bar(x + 10, y + 25 + j * 8, (w - 20) * (.45 if j % 5 == 4 else self.r.uniform(.82, 1)), GREY, 2.6)

    def code(self, x, y, w, h):
        self.window(x, y, w, h, True)
        indent = 0
        for j in range((h - 20) // 7):
            indent = max(0, min(4, indent + self.r.choice((-1, 0, 0, 1))))
            at = x + 10 + indent * 7
            for _ in range(self.r.randint(1, 3)):
                wide = self.r.uniform(8, 30)
                if at + wide > x + w - 10:
                    break
                self.bar(at, y + 11 + j * 7, wide, self.r.choice((ICE, "#4f86c6", "#7fb2e6", "#f2f5f9")), 2.6)
                at += wide + 4

    def chat(self, x, y, w, h):
        self.window(x, y, w, h)
        at = y + 12
        while at < y + h - 20:
            mine, wide, high = self.r.random() > .5, round(self.r.uniform(.3, .62) * w), self.r.choice((10, 10, 18))
            self.rect(x + w - wide - 9 if mine else x + 9, at, wide, high, BLUE if mine else FIELD, 5)
            at += high + 6

    def calendar(self, x, y, w, h):
        self.window(x, y, w, h)
        self.bar(x + 10, y + 10, 40, BLUE, 5)
        cw, ch = (w - 20) / 7, (h - 34) / 5
        for j in range(5):
            for i in range(7):
                self.rect(round(x + 10 + i * cw, 1), round(y + 24 + j * ch, 1), round(cw - 3, 1), round(ch - 3, 1), BLUE if (i, j) == (2, 2) else ICE if self.r.random() > .8 else FIELD, 2)

    def picture(self, x, y, w, h):
        self.window(x, y, w, h)
        self.out.append(f'<svg x="{x + 6}" y="{y + 6}" width="{w - 12}" height="{h - 12}" viewBox="0 0 120 80" preserveAspectRatio="xMidYMid slice"><rect width="120" height="80" fill="{ICE}"/><circle cx="86" cy="22" r="9" fill="#fff"/><path d="M0 62 34 28 58 54 78 36 120 74V80H0Z" fill="{BLUE}"/><path d="M0 74 40 54 120 80H0Z" fill="#123c74"/></svg>')

    def chart(self, x, y, w, h):
        self.window(x, y, w, h)
        self.bar(x + 10, y + 10, 46, BLUE, 5)
        n = (w - 20) // 13
        for i in range(n):
            high = round((h - 36) * (.25 + .7 * (i / n) * self.r.uniform(.7, 1)))
            self.rect(x + 10 + i * 13, y + h - 10 - high, 9, high, BLUE if i == n - 1 else ICE, 2)

    def files(self, x, y, w, h):
        self.window(x, y, w, h)
        self.rect(x, y, round(w * .28), h, FIELD, 7)
        cw = (w * .72 - 14) / 4
        for j in range((h - 14) // 28):
            for i in range(4):
                self.rect(round(x + w * .28 + 10 + i * cw, 1), y + 12 + j * 28, round(cw - 8, 1), 17, self.r.choice((ICE, FIELD, GREY, ICE)), 2)

    def music(self, x, y, w, h):
        self.window(x, y, w, h, True)
        self.rect(x + 9, y + 9, h - 18, h - 18, ICE, 4)
        for i in range((w - h - 12) // 5):
            high = round(self.r.uniform(.15, .8) * (h - 26), 1)
            self.rect(x + h + 4 + i * 5, round(y + h / 2 - high / 2, 1), 2.6, high, "#f2f5f9" if i < 9 else "#4f86c6", 1.3)


def desktop():
    # The middle stays free: the two windows of the flight are there.
    d = Desktop()
    d.sheet(70, 80, 270, 180), d.code(520, 40, 230, 150), d.chart(960, 60, 220, 140), d.text(1380, 90, 160, 220)
    d.chat(90, 400, 130, 200), d.picture(330, 330, 220, 140), d.files(1080, 330, 230, 140), d.calendar(1340, 440, 200, 160)
    d.sheet(600, 690, 250, 160), d.picture(930, 610, 210, 136), d.code(1250, 720, 230, 160), d.music(890, 860, 200, 54)
    svg = '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 1000" preserveAspectRatio="xMidYMid slice">'
    (OUT / "desktop.svg").write_text(svg + "".join(d.out) + "</svg>\n", newline="\n")


def main():
    wanted = sys.argv[1:] or [*CLOUDS, "desktop"]
    if "desktop" in wanted:
        desktop()
    names = [n for n in wanted if n in CLOUDS]
    if names:
        ctx = moderngl.create_standalone_context(require=430)
        for name in names:
            cloud(ctx, name)
    print(", ".join(wanted), "in", OUT)


main()
