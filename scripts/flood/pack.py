"""python pack.py SIMDIR OUT.bin [QUALITY] : the two renders of every frame as the game's film (console/flood.rs)."""
import sys, glob, io, struct, subprocess
import numpy as np
from PIL import Image
from scipy.ndimage import gaussian_filter
from concurrent.futures import ThreadPoolExecutor
d, out = sys.argv[1:3]; q = int(sys.argv[3]) if len(sys.argv) > 3 else 82
W, H, FPS, REACH = 768, 432, 30, 0.5
def exr(p):
    b = subprocess.run(["ffmpeg", "-loglevel", "error", "-i", p, "-f", "rawvideo", "-pix_fmt", "gbrpf32le", "-"], capture_output=True, check=True).stdout
    g, bl, r = np.frombuffer(b, "<f4").reshape(3, H, W); return np.stack([r, g, bl], -1)
yy, xx = np.mgrid[0:H, 0:W]; U, V = (xx + 0.5) / W, 1 - (yy + 0.5) / H
def half(a): return a.reshape(H // 2, 2, W // 2, 2).mean((1, 3))
def clean(c, guide, r=6, eps=0.0008):
    """The coverage without its render noise: a guided filter that keeps the edges of the (denoised) light."""
    k = lambda a: gaussian_filter(a, r)
    mg, mc = k(guide), k(c); a = (k(guide * c) - mg * mc) / (k(guide * guide) - mg * mg + eps)
    return np.clip(k(a) * guide + k(mc - a * mg), 0, 1)
def frame(i):
    light = exr(f"{d}/light/{i:04d}.exr"); m = exr(f"{d}/uv/{i:04d}.exr")
    w = gaussian_filter(m[..., 2], 1.2); ok = w > 0.015
    dx = np.where(ok, gaussian_filter(m[..., 0], 1.2) / np.maximum(w, 1e-4) - gaussian_filter(U, 1.2), 0); dy = np.where(ok, -(gaussian_filter(m[..., 1], 1.2) / np.maximum(w, 1e-4) - gaussian_filter(V, 1.2)), 0)
    # Between the bubbles it is not black: they light one another, more often than the render follows.
    clear = clean(np.clip(m[..., 2], 0, 1), np.clip(light, 0, 1).mean(-1) ** (1 / 2.2)); haze = np.stack([gaussian_filter(light[..., k], 9) for k in range(3)], -1)
    light = light + 0.55 * np.maximum(haze - light, 0) * (1 - clear)[..., None]
    page = np.zeros((1080, W, 3), "u1")
    # A soft shoulder instead of burnt out white.
    x = np.maximum(light, 0); x = np.where(x > 0.6, 0.6 + 0.4 * (1 - np.exp(-(x - 0.6) / 0.4)), x)
    page[:H] = (x ** (1 / 2.2) * 255 + 0.5).astype("u1")
    for k, a in enumerate((dx, dy)): page[H : H + 216, k * 384 : (k + 1) * 384] = np.clip(128 + 127 * half(a) / REACH, 1, 255).round().astype("u1")[..., None]
    page[H + 216 :] = (clear * 255 + 0.5).astype("u1")[..., None]
    b = io.BytesIO(); Image.fromarray(page).save(b, "JPEG", quality=q, subsampling=0, optimize=True); return b.getvalue(), page
n = len(glob.glob(d + "/uv/[0-9]*.exr")); ids = [i for i in range(1, 151) if glob.glob(f"{d}/uv/{i:04d}.exr") and glob.glob(f"{d}/light/{i:04d}.exr")]
with ThreadPoolExecutor(12) as ex: fr = list(ex.map(frame, ids))
if len(ids) < 150: print("only", len(ids), "frames:", ids[:12]); Image.fromarray(fr[min(3, len(fr) - 1)][1]).save(d + "/page.png")
js = [f[0] for f in fr]
open(out, "wb").write(b"PFL1" + struct.pack(f"<II{len(js)}I", FPS, len(js), *map(len, js)) + b"".join(js))
print(len(js), "frames", sum(map(len, js)) // 1024, "KB")
