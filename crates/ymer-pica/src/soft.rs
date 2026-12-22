//! En efterlikning av det PICA200 gör med en [`Batch`], för tester och bilder på skrivbordet.
//!
//! Texturen läses som hårdvaran läser den: brickor i Morton-ordning, ABGR, och v = 0 i sidans
//! **sista** rad. Närmaste granne, textur gånger hörnfärg, alfablandning i sRGB-värden (PICA har
//! ingen linjär framebuffer). Trianglarna fylls efter pixelmitten. Det är en modell av
//! hårdvaran, inte ett bevis: bilden på konsolen avgör.

use std::collections::BTreeMap;

use crate::sprites::Batch;
use crate::{TILE, color_word, morton};

#[derive(Default)]
pub struct SoftGpu {
    pages: BTreeMap<usize, (u32, u32, Vec<u8>)>,
}

impl SoftGpu {
    pub fn upload(&mut self, page: usize, width: u32, height: u32, tiled: &[u8]) {
        self.pages.insert(page, (width, height, tiled.to_vec()));
    }

    fn sample(&self, page: usize, u: f32, v: f32) -> [f32; 4] {
        let Some((w, h, data)) = self.pages.get(&page) else {
            return [0.0; 4];
        };
        let wrap = |t: f32, n: u32| ((t * n as f32).floor() as i64).rem_euclid(n.into()) as usize;
        let (x, y) = (wrap(u, *w), *h as usize - 1 - wrap(v, *h));
        let tile = (y / TILE) * (*w as usize / TILE) + x / TILE;
        let at = (tile * TILE * TILE + morton(x % TILE, y % TILE)) * 4;
        [3, 2, 1, 0].map(|c| f32::from(data[at + c]) / 255.0)
    }

    /// Bunten på en skärm, som RGBA rad för rad uppifrån.
    pub fn draw(&self, batch: &Batch, width: u32, height: u32, clear: ymer_core::Color) -> Vec<u8> {
        let [r, g, b, _] = color_word(clear).to_be_bytes();
        let mut out = [r, g, b, 255].repeat((width * height) as usize);
        for run in &batch.runs {
            for tri in batch.vertices[run.first..run.first + run.count].chunks_exact(3) {
                let [a, b, c] = [tri[0], tri[1], tri[2]];
                let edge = |p: [f32; 2], q: [f32; 2], x: f32, y: f32| {
                    (q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0])
                };
                let area = edge(a.position, b.position, c.position[0], c.position[1]);
                if area == 0.0 {
                    continue;
                }
                let bound = |i: usize, n: u32| {
                    let v = [a.position[i], b.position[i], c.position[i]];
                    let lo = v.iter().copied().fold(f32::INFINITY, f32::min);
                    let hi = v.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                    (lo.floor().max(0.0) as u32)..(hi.ceil().clamp(0.0, n as f32) as u32)
                };
                for y in bound(1, height) {
                    for x in bound(0, width) {
                        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                        let weights = [
                            edge(b.position, c.position, px, py) / area,
                            edge(c.position, a.position, px, py) / area,
                            edge(a.position, b.position, px, py) / area,
                        ];
                        // En pixel på diagonalen hör till den ena triangeln: den vars kant
                        // vetter åt vänster eller uppåt.
                        let ends = [(b, c), (c, a), (a, b)];
                        let inside = weights.iter().zip(ends).all(|(&w, (p, q))| {
                            let (dx, dy) = (
                                (q.position[0] - p.position[0]) * area.signum(),
                                (q.position[1] - p.position[1]) * area.signum(),
                            );
                            w > 0.0 || (w == 0.0 && (dy < 0.0 || (dy == 0.0 && dx > 0.0)))
                        });
                        if !inside {
                            continue;
                        }
                        let mix = |i: usize| {
                            weights[0] * a.uv[i] + weights[1] * b.uv[i] + weights[2] * c.uv[i]
                        };
                        let texel = self.sample(run.page, mix(0), mix(1));
                        let src: [f32; 4] =
                            std::array::from_fn(|i| texel[i] * f32::from(a.color[i]) / 255.0);
                        let at = ((y * width + x) * 4) as usize;
                        for i in 0..3 {
                            let below = f32::from(out[at + i]) / 255.0;
                            let v = src[i] * src[3] + below * (1.0 - src[3]);
                            out[at + i] = (v * 255.0 + 0.5) as u8;
                        }
                    }
                }
            }
        }
        out
    }
}
