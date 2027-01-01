"""python drops.py SIMDIR FRAMES SCALE : spray, foam and bubbles, driven through the simulated water.
Writes SIMDIR/pts/<frame>.npy: x y z vx vy vz radius (f4), in metres and m/s."""
import sys, os, numpy as np
from numba import njit, prange, set_num_threads
set_num_threads(16)
d, N, K = sys.argv[1], int(sys.argv[2]), float(sys.argv[3])
os.makedirs(d + "/pts", exist_ok=True)
rng = np.random.default_rng(11)
LO, HI = np.array((-1.0, -1.25, -0.12), "f4"), np.array((1.0, 0.0, 1.06), "f4")
SUB, FPS = 4, 30; DT = 1 / FPS; STOP = 2.75
# hole, direction, speed, spread, start (s), share
JETS = [((0.97, -0.33, 0.60), (-1, -0.07, 0.02), 11, 0.075, 0.07, 1.0), ((-0.97, -0.39, 0.61), (1, -0.03, 0.05), 11, 0.075, 0.95, 1.0), ((0.17, -0.31, 1.05), (-0.16, -0.06, -1), 9, 0.07, 1.7, 0.7)]
RATE, TEAR, MOST = 2_600_000 * K, 9000 * K, 900_000 * K
CAP = int(14_000_000 * max(K, 0.2))

@njit(fastmath=True)
def tri(a, h, lo, x, y, z):
    i, j, k = (x - lo[0]) / h - 0.5, (y - lo[1]) / h - 0.5, (z - lo[2]) / h - 0.5
    nx, ny, nz = a.shape[:3]
    i = min(max(i, 0.0), nx - 1.001); j = min(max(j, 0.0), ny - 1.001); k = min(max(k, 0.0), nz - 1.001)
    i0, j0, k0 = int(i), int(j), int(k); u, v, w = i - i0, j - j0, k - k0
    r = np.zeros(4, np.float32)
    for di in range(2):
        for dj in range(2):
            for dk in range(2):
                q = (u if di else 1 - u) * (v if dj else 1 - v) * (w if dk else 1 - w)
                for c in range(4): r[c] += q * a[i0 + di, j0 + dj, k0 + dk, c]
    return r

@njit(parallel=True, fastmath=True)
def step(P, kind, age, life, n, A, h, lo, hi, dt):
    """One substep. kind: 0 spray, 1 foam, 2 bubble."""
    for q in prange(n):
        if life[q] <= age[q]: continue
        x, y, z = P[q, 0], P[q, 1], P[q, 2]; r = P[q, 6]
        f = tri(A, h, lo, x, y, z); ph = f[3]
        if kind[q] == 0 and ph < -0.2 * h and age[q] > 0.045:
            if np.random.random() < 0.8: kind[q] = 2; life[q] = age[q] + np.random.exponential(1.5) + 0.15
            else: life[q] = 0; continue
        elif kind[q] == 2 and ph > -0.3 * h:
            kind[q] = 1; life[q] = min(life[q], age[q] + np.random.exponential(0.9))
        elif kind[q] == 1 and ph > 1.5 * h: kind[q] = 0; life[q] = age[q] + 9
        elif kind[q] == 1 and ph < -1.2 * h: kind[q] = 2
        if kind[q] == 0:
            g = (0.25 + 0.0011 / r) * dt
            for c in range(3): P[q, 3 + c] -= g * P[q, 3 + c]
            P[q, 5] -= 9.8 * dt
        else:
            s = np.sqrt(f[0] ** 2 + f[1] ** 2 + f[2] ** 2)
            jig = 0.05 + 0.10 * s; a = min(1.0, 24 * dt); up = min(0.24, 110 * r) if kind[q] == 2 else 0.0
            for c in range(3): P[q, 3 + c] += (f[c] + np.random.normal() * jig - P[q, 3 + c] + (up if c == 2 else 0.0)) * a
        for c in range(3): P[q, c] += P[q, 3 + c] * dt
        if kind[q] == 1:
            # It clings to the surface.
            e = h; gx = tri(A, h, lo, x + e, y, z)[3] - tri(A, h, lo, x - e, y, z)[3]; gy = tri(A, h, lo, x, y + e, z)[3] - tri(A, h, lo, x, y - e, z)[3]; gz = tri(A, h, lo, x, y, z + e)[3] - tri(A, h, lo, x, y, z - e)[3]
            m = np.sqrt(gx * gx + gy * gy + gz * gz) + 1e-6; w = min(max(ph, -h), h) * 0.3 / m
            P[q, 0] -= gx * w; P[q, 1] -= gy * w; P[q, 2] -= gz * w
        age[q] += dt
        for c in range(3):
            for side in range(2):
                sg = 1.0 if side == 0 else -1.0; wall = lo[c] + 0.004 if side == 0 else hi[c] - 0.004
                if (P[q, c] - wall) * sg < 0:
                    if c == 2 and side == 1 : life[q] = 0
                    P[q, c] = wall + sg * 0.001 * np.random.random(); imp = abs(P[q, 3 + c])
                    for e2 in range(3): P[q, 3 + e2] = P[q, 3 + e2] * 0.35 + np.random.normal() * 0.28 * imp
                    P[q, 3 + c] = sg * abs(np.random.normal()) * 0.22 * imp
                    if kind[q] == 0:
                        P[q, 6] *= 0.95
                        if np.random.random() < 0.10: life[q] = 0

class Field:
    def __init__(s, f):
        z = np.load(f"{d}/npz/{max(1, f):04d}.npz"); s.h = float(z["h"]); phi = z["phi"].astype("f4"); v = np.nan_to_num(z["vel"].astype("f4")) * (FPS * s.h * 0.1 * 25 / FPS)  # cells per Mantaflow second
        s.a = np.ascontiguousarray(np.concatenate([v, phi[..., None]], -1)); sp = np.linalg.norm(v, axis=-1)
        g = np.sqrt(sum(np.gradient(v[..., k], s.h, axis=a) ** 2 for k in range(3) for a in range(3)))
        w = (np.where(phi < 0.02, np.maximum(g - 12, 0), 0) * np.minimum(sp, 6)).ravel(); s.tot = float(w.sum()); s.cdf = np.cumsum(w, dtype="f8"); s.shape = phi.shape

P = np.zeros((CAP, 7), "f4"); kind = np.zeros(CAP, "i1"); age = np.zeros(CAP, "f4"); life = np.zeros(CAP, "f4"); n = 0
def add(p, v, r, k, l):
    global n
    m = min(len(p), CAP - n)
    if m <= 0: return
    P[n : n + m, :3] = p[:m]; P[n : n + m, 3:6] = v[:m]; P[n : n + m, 6] = r[:m]; kind[n : n + m] = k if np.isscalar(k) else k[:m]; age[n : n + m] = 0; life[n : n + m] = l[:m]; n += m

LAST = len(os.listdir(d + "/npz")); B = Field(1)
for f in range(1, N + 1):
    B = Field(min(f, LAST)); dt = DT / SUB; h = B.h
    for s in range(SUB):
        t = (f - 1) * DT + s * dt
        for hole, dirn, speed, spread, start, share in JETS:
            if not start <= t < STOP: continue
            gust = 0.8 + 0.3 * np.sin(41 * t + 9 * start) * np.sin(23 * t)
            m = int(RATE * share * dt * gust); u = np.array(dirn, "f4"); u /= np.linalg.norm(u)
            # A dense core in a veil of mist.
            wide = rng.choice([0.45, 1.0, 2.6], m, p=[0.58, 0.36, 0.06])[:, None] * spread
            v = u * speed * (0.6 + 0.45 * rng.random((m, 1)) ** 0.5) + rng.normal(size=(m, 3)) * wide * speed
            p = np.array(hole, "f4") + rng.normal(size=(m, 3)) * 0.014 + v * dt * rng.random((m, 1))
            add(p, v, 0.0005 + 0.0015 * rng.random(m) ** 4, 0, np.full(m, 9.0))
        if B.tot > 0:
            m = int(min(B.tot * h**3 * TEAR * 60 * dt, MOST * dt * 8))
            c = np.minimum(np.searchsorted(B.cdf, rng.random(m) * B.tot), len(B.cdf) - 1)
            ijk = np.stack(np.unravel_index(c, B.shape), 1); p = LO + (ijk + rng.random((m, 3))) * h
            cell = B.a[ijk[:, 0], ijk[:, 1], ijk[:, 2]]; v = cell[:, :3].copy(); out = (cell[:, 3] > -0.5 * h) & (rng.random(m) < 0.3)
            v[out] = v[out] * (0.6 + 0.7 * rng.random((out.sum(), 1))) + rng.normal(size=(out.sum(), 3)) * 0.9 + np.array((0, 0, 0.8))
            add(p, v, 0.0005 + 0.0022 * rng.random(m) ** 6, np.where(out, 0, 2).astype("i1"), np.where(out, 9.0, rng.exponential(1.9, m) + 0.2))
        step(P, kind, age, life, n, B.a, h, LO, HI, dt)
        if t > 2.8: age[:n] += dt * 1.6  # It clears.
        k = np.flatnonzero((life[:n] > age[:n]) & (P[:n, 6] > 0.0003)); 
        for q in (P, kind, age, life): q[: len(k)] = q[k]
        n = len(k)
    np.save(f"{d}/pts/{f:04d}.npy", P[:n])
    if f % 10 == 0: print(f, n, "spray/foam/bubble", [int((kind[:n] == k).sum()) for k in range(3)], flush=True)
