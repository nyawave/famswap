pub struct SpriteGeom {
    pub at: usize,
    pub verts: Vec<[f64; 4]>,
}

const VERT: usize = 32;

fn read_vert(d: &[u8], at: usize) -> [f64; 4] {
    let mut v = [0.0; 4];
    for (i, x) in v.iter_mut().enumerate() {
        *x = f64::from_le_bytes(d[at + i * 8..at + i * 8 + 8].try_into().unwrap());
    }
    v
}

fn mapping(verts: &[[f64; 4]]) -> Option<(f64, f64, f64, f64)> {
    let fit = |c: usize, t: usize| -> Option<(f64, f64)> {
        let (lo, hi) = verts.iter().fold((verts[0], verts[0]), |(lo, hi), v| {
            (
                if v[t] < lo[t] { *v } else { lo },
                if v[t] > hi[t] { *v } else { hi },
            )
        });
        if hi[t] - lo[t] < 1e-6 {
            return None;
        }
        let a = (hi[c] - lo[c]) / (hi[t] - lo[t]);
        let b = lo[c] - a * lo[t];
        verts
            .iter()
            .all(|v| (a * v[t] + b - v[c]).abs() < 0.5)
            .then_some((a, b))
    };
    let (ax, bx) = fit(0, 2)?;
    let (ay, by) = fit(1, 3)?;
    Some((ax, bx, ay, by))
}

pub fn find(d: &[u8]) -> Option<SpriteGeom> {
    for at in 0..d.len().saturating_sub(4 + 3 * VERT) {
        let n = u32::from_le_bytes(d[at..at + 4].try_into().unwrap()) as usize;
        if n == 0 || n % 3 != 0 || n > 3000 || at + 4 + n * VERT > d.len() {
            continue;
        }
        let verts: Vec<[f64; 4]> = (0..n).map(|i| read_vert(d, at + 4 + i * VERT)).collect();
        let sane = verts.iter().all(|v| {
            v.iter().all(|x| x.is_finite())
                && (-1e-4..=1.0001).contains(&v[2])
                && (-1e-4..=1.0001).contains(&v[3])
                && v[0].abs() < 1e5
                && v[1].abs() < 1e5
        });
        if sane && mapping(&verts).is_some() {
            return Some(SpriteGeom { at: at + 4, verts });
        }
    }
    None
}

impl SpriteGeom {
    pub fn uv_rect(&self) -> (f64, f64, f64, f64) {
        self.verts.iter().fold((1.0, 1.0, 0.0, 0.0), |r, v| {
            (r.0.min(v[2]), r.1.min(v[3]), r.2.max(v[2]), r.3.max(v[3]))
        })
    }

    pub fn pixel_rect(&self, w: u32, h: u32) -> [u32; 4] {
        let (u0, v0, u1, v1) = self.uv_rect();
        let lo = |t: f64, s: u32| ((t * s as f64) + 1e-3).floor().clamp(0.0, s as f64) as u32;
        let hi = |t: f64, s: u32| ((t * s as f64) - 1e-3).ceil().clamp(0.0, s as f64) as u32;
        [lo(u0, w), lo(v0, h), hi(u1, w), hi(v1, h)]
    }

    pub fn is_full(&self) -> bool {
        let (u0, v0, u1, v1) = self.uv_rect();
        u0 <= 1e-4 && v0 <= 1e-4 && u1 >= 1.0 - 1e-4 && v1 >= 1.0 - 1e-4
    }

    pub fn widen(&self, d: &mut [u8]) {
        let Some((ax, bx, ay, by)) = mapping(&self.verts) else {
            return;
        };
        let vert = |u: f64, v: f64| [ax * u + bx, ay * v + by, u, v];
        let (u0, v0, u1, v1) = self.uv_rect();
        let simple_quad = self.verts.iter().all(|v| {
            ((v[2] - u0).abs() < 1e-6 || (v[2] - u1).abs() < 1e-6)
                && ((v[3] - v0).abs() < 1e-6 || (v[3] - v1).abs() < 1e-6)
        });
        let new: Vec<[f64; 4]> = if simple_quad {
            self.verts
                .iter()
                .map(|v| {
                    vert(
                        if (v[2] - u0).abs() < 1e-6 { 0.0 } else { 1.0 },
                        if (v[3] - v0).abs() < 1e-6 { 0.0 } else { 1.0 },
                    )
                })
                .collect()
        } else {
            let w = &self.verts;
            let cross = (w[1][0] - w[0][0]) * (w[2][1] - w[0][1])
                - (w[1][1] - w[0][1]) * (w[2][0] - w[0][0]);
            let (a, b, c, e) = (
                vert(0.0, 0.0),
                vert(1.0, 0.0),
                vert(1.0, 1.0),
                vert(0.0, 1.0),
            );
            let quad_cross = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            let mut q = if (cross > 0.0) == (quad_cross > 0.0) {
                vec![a, b, c, a, c, e]
            } else {
                vec![a, c, b, a, e, c]
            };
            q.resize(w.len(), a);
            q
        };
        for (i, v) in new.iter().enumerate() {
            for (k, x) in v.iter().enumerate() {
                let at = self.at + i * VERT + k * 8;
                d[at..at + 8].copy_from_slice(&x.to_le_bytes());
            }
        }
    }
}

pub fn sprite_key(texture_key: &str) -> String {
    format!("{texture_key}_Sprite")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(verts: &[[f64; 4]]) -> Vec<u8> {
        let mut d = vec![0xAB; 7];
        d.extend_from_slice(&(verts.len() as u32).to_le_bytes());
        for v in verts {
            for x in v {
                d.extend_from_slice(&x.to_le_bytes());
            }
        }
        d.extend_from_slice(&[0; 5]);
        d
    }

    #[test]
    fn widen_quad() {
        let orig = [
            [1035.0, 665.0, 0.769531, 0.192130],
            [-994.0, 665.0, 0.241146, 0.192130],
            [-994.0, -1080.0, 0.241146, 1.0],
            [1035.0, -1080.0, 0.769531, 1.0],
            [1035.0, 665.0, 0.769531, 0.192130],
            [-994.0, -1080.0, 0.241146, 1.0],
        ];
        let mut d = pack(&orig);
        let g = find(&d).unwrap();
        assert_eq!(g.at, 11);
        assert_eq!(g.pixel_rect(1920, 1080), [463, 207, 1478, 1080]);
        assert!(!g.is_full());
        g.widen(&mut d);
        let g2 = find(&d).unwrap();
        assert!(g2.is_full());
        let r = |x: f64| x.round();
        let v: Vec<[f64; 4]> = g2
            .verts
            .iter()
            .map(|v| [r(v[0]), r(v[1]), v[2], v[3]])
            .collect();
        assert_eq!(v[0], [1920.0, 1080.0, 1.0, 0.0]);
        assert_eq!(v[1], [-1920.0, 1080.0, 0.0, 0.0]);
        assert_eq!(v[2], [-1920.0, -1080.0, 0.0, 1.0]);
        assert_eq!(v[3], [1920.0, -1080.0, 1.0, 1.0]);
        assert_eq!(d.len(), pack(&orig).len());
    }
}
