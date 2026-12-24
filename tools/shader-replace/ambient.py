"""The grain of the indirect light while a pixel's history is short, with its neighbours' light (as we have it) and without.

    python -I tools/shader-replace/ambient.py

The title draws that light by chance in each pixel and frame and averages the frames (screen_probes_resolve.hlsli, which
34fb51b8a0312e82 and 2fc5d11ece80c884 include). What the source does with it, both sides of `#if LEONIDA_STEADY_AMBIENT`,
is read from it (`hlsl.py`) and run on a picture made here: a road seen from a car's height, a kerb beside it, and a car's
side standing on it. The picture and the draw are made up: a pixel of the road has 0.4 or 1.6 of its light, each as often as
the other. The title's draw is a blue noise, whose neighbours differ more than these do, so its mean over them is better
than the figures here.
"""

import math
import random
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import hlsl  # noqa: E402
from hlsl import V  # noqa: E402

SOURCE = Path(__file__).resolve().parents[2] / "shaders" / "replace" / "34fb51b8a0312e82.compute.hlsl"
SWITCH = "LEONIDA_STEADY_AMBIENT"
PARAMS = ("pix", "maxCoord", "expCur", "N", "classBits", "linearZ", "uv", "screenParams", "camBias", "cam8", "tileEnable",
          "effHistCount", "didBlend", "prevComp", "blendFactor")
WIDTH, HEIGHT = 96, 64
bits = hlsl.BUILT_IN["asuint"]


def forms(text):
    """The light of a pixel (as the blend has it, its exposure in it) with the switch off, and on."""
    made = []
    for on in (False, True):
        p = hlsl.Program(text, SWITCH, on, ("finite_or", "decode_oct", "class_bits", "light_compress", "light_beside"), ("NEAR",))
        made.append((p, p.block("light", PARAMS, "float3 diffOut = finite_or(", "// 6. Store diffuse GI", "diffOut")))
    return made


class View:
    """A texture the program loads from. It refuses a place beside the picture."""

    def __init__(self, texel, width=WIDTH, height=HEIGHT):
        self.texel, self.width, self.height = texel, width, height

    def Load(self, at):
        assert 0 <= at[0] < self.width and 0 <= at[1] < self.height and at[2] == 0, f"read at {tuple(at)}"
        return self.texel(at[0], at[1])


class Picture:
    """The camera 1.5 m over a road, 0.25 down; a kerb of 15 cm from 1 m to the right on; a car's side 6 m ahead on the left,
    with a gap of 25 cm below it."""

    TAN = (0.9, 0.6)
    PITCH = 0.25

    def __init__(self):
        c, s = math.cos(self.PITCH), math.sin(self.PITCH)
        self.camera = [0.0, 0.0, 1.0, 0.0, self.TAN[0], 0.0, 0.0, 0.0, self.TAN[1] * s, c, 0.0, self.TAN[1] * c, -s]
        self.surfaces, self.skipped = {}, set()
        self.exposure, self.bias = 1.0, 0
        for y in range(HEIGHT):
            for x in range(WIDTH):
                self.surfaces[x, y] = self.surface(self.ray(x, y))

    def ray(self, x, y):
        a, b = 2 * (x + 0.5) / WIDTH - 1, 1 - 2 * (y + 0.5) / HEIGHT
        k = self.camera
        return V((k[4] * a, k[8] * b + k[9], k[11] * b + k[12]))

    def surface(self, ray):
        """What the ray meets: its name, depth, normal and material."""
        found = [("sky", math.inf, None, 0)]
        if ray[2] < 0:
            found.append(("road", -1.5 / ray[2], (0.0, 0.0, 1.0), 0))
            z = -1.35 / ray[2]
            if ray[0] * z > 1:
                found.append(("kerb", z, (0.0, 0.0, 1.0), 0))
        z = 6 / ray[1]
        if ray[0] * z < -0.5 and -1.25 < ray[2] * z < 0:
            found.append(("car", z, (0.0, -1.0, 0.0), 3))
        return min(found, key=lambda f: f[1])

    def look(self, form, light, x, y, frames, before=None):
        """The pixel's light with `frames` of history, `before` the light of the last one."""
        program, function = form
        _, z, normal, material = self.surfaces[x, y]
        flags = program.names["f_class_bits"]
        program.names.update(
            depthTex=View(lambda x, y: V((self.depth(x, y), 0, 0, 0))),
            gbufMatTex=View(lambda x, y: V((0, self.surfaces[x, y][3], 0, 0))),
            gbufNormTex=View(lambda x, y: self.packed(x, y)),
            curDiffTex=View(lambda x, y: V((*[light[x, y]] * 3, 0.0))),
            tileMaskTex=View(lambda x, y: V((int((x, y) in self.skipped), 0, 0, 0)), (WIDTH + 15) // 16, (HEIGHT + 15) // 16),
            camBuf=self)
        size = V((float(WIDTH), float(HEIGHT), 1 / WIDTH, 1 / HEIGHT))
        old = before[x, y] * self.exposure if frames > 1 else 0.0
        return function(pix=V((x, y)), maxCoord=V((WIDTH - 1.0, HEIGHT - 1.0)), expCur=V((self.exposure, 1 / self.exposure)), N=V(normal),
                        classBits=flags(material), linearZ=z, uv=V(((x + 0.5) / WIDTH, (y + 0.5) / HEIGHT)), screenParams=size,
                        camBias=self.bias, cam8=V(self.camera[2:6]), tileEnable=V((1, 1)), effHistCount=frames, didBlend=frames > 1,
                        prevComp=V([math.sqrt(old) if old > 1 else old] * 3), blendFactor=1 - 1 / frames)[0]

    def depth(self, x, y):
        z = self.surfaces[x, y][1]
        return 0.0 if z == math.inf else 1 - 1 / z

    def packed(self, x, y):
        """The normal as the G-buffer has it, two numbers of 12 bits in three bytes."""
        n = self.surfaces[x, y][2] or (0.0, 0.0, 1.0)
        size = sum(map(abs, n))
        a, b = n[0] / size, n[1] / size
        if n[2] < 0:
            a, b = (1 - abs(b)) * math.copysign(1, a), (1 - abs(a)) * math.copysign(1, b)
        word = round((a + 1) * 2047.5) | round((b + 1) * 2047.5) << 12
        return V([((word >> s & 255) + 0.01) / 255 for s in (0, 8, 16)] + [0.0])

    # (the camera's constants, by their place in bytes)
    def Load4(self, at):
        at = (at - self.bias) // 4   # (the view begins that many bytes before them)
        return V(bits(v) for v in self.camera[at:at + 4])

    def Load3(self, at):
        return V(self.Load4(at)[:3])


def road_patch(picture):
    """Pixels of open road, with nothing else within reach of what they read."""
    names = {k: v[0] for k, v in picture.surfaces.items()}
    near = [(i, j) for i in range(-2, 3) for j in range(-2, 3)]
    return [(x, y) for (x, y), name in names.items() if all(names.get((x + i, y + j)) == "road" for i, j in near)]


def grain(form, picture, patch, frames, seed=3):
    """The deviation of the light over the patch, in parts of its mean, behind each number of frames up to `frames`."""
    rng, before, said = random.Random(seed), None, []
    for n in range(1, frames + 1):
        light = {at: 0.2 * rng.choice((0.4, 1.6)) for at in picture.surfaces}
        now = dict(light)
        for x, y in patch:
            now[x, y] = picture.look(form, light, x, y, n, before)
        mean = sum(now[at] for at in patch) / len(patch)
        said.append((mean / 0.2, math.sqrt(sum((now[at] - mean) ** 2 for at in patch) / len(patch)) / mean))
        before = now
    return said


def main():
    without, ours = forms(hlsl.read(SOURCE))
    picture = Picture()
    patch = road_patch(picture)[::3]
    print(f"{len(patch)} pixels of road; the grain in parts of the light, and the light in parts of what it is")
    print(f"{'frames':>6} {'without':>8} {'ours':>6} {'left':>5} {'light without':>14} {'ours':>6}")
    for n, (a, b) in enumerate(zip(grain(without, picture, patch, 10), grain(ours, picture, patch, 10), strict=True), 1):
        print(f"{n:6} {a[1]:8.3f} {b[1]:6.3f} {b[1] / a[1]:5.0%} {a[0]:14.3f} {b[0]:6.3f}")


if __name__ == "__main__":
    main()
