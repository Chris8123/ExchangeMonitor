//! Reiner Software-Renderer für egui: zeichnet die Dreiecke von egui direkt in einen
//! Pixelpuffer. Braucht weder GPU noch DirectX/OpenGL und läuft damit auf jeder
//! Server-VM und über RDP.

use egui::epaint::{ClippedPrimitive, ImageDelta, Primitive, TextureId, Vertex};
use egui::{Color32, ImageData, TextureFilter};
use std::collections::HashMap;

struct Texture {
    w: usize,
    h: usize,
    px: Vec<Color32>, // vormultipliertes sRGBA
    linear: bool,
}

#[derive(Default)]
pub struct Raster {
    textures: HashMap<TextureId, Texture>,
}

/// Größte zulässige Texturkante (Schutz vor unsinnigen Größen).
const MAX_TEX: usize = 8192;

impl Raster {
    pub fn set_texture(&mut self, id: TextureId, delta: &ImageDelta) {
        let ImageData::Color(img) = &delta.image;
        let [w, h] = img.size;
        if w == 0 || h == 0 || w > MAX_TEX || h > MAX_TEX || img.pixels.len() != w * h {
            return;
        }
        let linear = delta.options.magnification == TextureFilter::Linear;
        match delta.pos {
            None => {
                self.textures.insert(id, Texture { w, h, px: img.pixels.clone(), linear });
            }
            Some([x0, y0]) => {
                let Some(t) = self.textures.get_mut(&id) else { return };
                // Der Schrift-Atlas wächst: Teil-Updates können über die bisherige Größe hinausgehen
                let (nw, nh) = (t.w.max(x0.saturating_add(w)), t.h.max(y0.saturating_add(h)));
                if nw > MAX_TEX || nh > MAX_TEX {
                    return;
                }
                if nw != t.w || nh != t.h {
                    let mut px = vec![Color32::TRANSPARENT; nw * nh];
                    for y in 0..t.h {
                        px[y * nw..y * nw + t.w].copy_from_slice(&t.px[y * t.w..(y + 1) * t.w]);
                    }
                    t.px = px;
                    t.w = nw;
                    t.h = nh;
                }
                for y in 0..h {
                    let ty = y0 + y;
                    if ty >= t.h {
                        break;
                    }
                    for x in 0..w {
                        let tx = x0 + x;
                        if tx < t.w {
                            t.px[ty * t.w + tx] = img.pixels[y * w + x];
                        }
                    }
                }
            }
        }
    }

    pub fn free_texture(&mut self, id: &TextureId) {
        self.textures.remove(id);
    }

    /// Zeichnet alle Primitive in `buf` (Format 0x00RRGGBB, Zeilenlänge `w`).
    pub fn render(&self, prims: &[ClippedPrimitive], ppp: f32, buf: &mut [u32], w: usize, h: usize, clear: Color32) {
        let c = (u32::from(clear.r()) << 16) | (u32::from(clear.g()) << 8) | u32::from(clear.b());
        buf.fill(c);
        for p in prims {
            let Primitive::Mesh(mesh) = &p.primitive else { continue };
            let Some(tex) = self.textures.get(&mesh.texture_id) else { continue };
            let clip = [
                (p.clip_rect.min.x * ppp).round().clamp(0.0, w as f32) as i32,
                (p.clip_rect.min.y * ppp).round().clamp(0.0, h as f32) as i32,
                (p.clip_rect.max.x * ppp).round().clamp(0.0, w as f32) as i32,
                (p.clip_rect.max.y * ppp).round().clamp(0.0, h as f32) as i32,
            ];
            if clip[0] >= clip[2] || clip[1] >= clip[3] {
                continue;
            }
            for tri in mesh.indices.chunks_exact(3) {
                let v = |i: u32| mesh.vertices.get(i as usize);
                let (Some(a), Some(b), Some(c)) = (v(tri[0]), v(tri[1]), v(tri[2])) else { continue };
                draw_triangle([a, b, c], ppp, tex, clip, buf, w);
            }
        }
    }
}

/// Kante gehört zum Dreieck, wenn sie oben oder links liegt (Top-Left-Regel).
/// Verhindert doppelt gezeichnete Pixel an gemeinsamen Kanten (sichtbar bei Transparenz).
fn is_top_left(ax: f32, ay: f32, bx: f32, by: f32) -> bool {
    (ay == by && bx < ax) || by < ay
}

fn draw_triangle(v: [&Vertex; 3], ppp: f32, tex: &Texture, clip: [i32; 4], buf: &mut [u32], w: usize) {
    let mut p = [(0.0f32, 0.0f32); 3];
    for i in 0..3 {
        p[i] = (v[i].pos.x * ppp, v[i].pos.y * ppp);
    }
    let mut area = (p[1].0 - p[0].0) * (p[2].1 - p[0].1) - (p[1].1 - p[0].1) * (p[2].0 - p[0].0);
    if !area.is_finite() || area.abs() < 1e-6 {
        return;
    }
    // Einheitliche Orientierung herstellen
    let mut v = v;
    if area < 0.0 {
        p.swap(1, 2);
        v.swap(1, 2);
        area = -area;
    }
    let minx = p.iter().map(|q| q.0).fold(f32::MAX, f32::min).floor().max(clip[0] as f32) as i32;
    let maxx = p.iter().map(|q| q.0).fold(f32::MIN, f32::max).ceil().min(clip[2] as f32) as i32;
    let miny = p.iter().map(|q| q.1).fold(f32::MAX, f32::min).floor().max(clip[1] as f32) as i32;
    let maxy = p.iter().map(|q| q.1).fold(f32::MIN, f32::max).ceil().min(clip[3] as f32) as i32;
    if minx >= maxx || miny >= maxy {
        return;
    }

    // Kantenfunktionen: e_i(x,y) für Kante gegenüber Vertex i
    let edge = |a: (f32, f32), b: (f32, f32)| (a.1 - b.1, b.0 - a.0, a.0 * b.1 - a.1 * b.0);
    let e = [edge(p[1], p[2]), edge(p[2], p[0]), edge(p[0], p[1])];
    let tl = [
        is_top_left(p[1].0, p[1].1, p[2].0, p[2].1),
        is_top_left(p[2].0, p[2].1, p[0].0, p[0].1),
        is_top_left(p[0].0, p[0].1, p[1].0, p[1].1),
    ];
    let inv = 1.0 / area;

    let col = |c: Color32| [c.r() as f32, c.g() as f32, c.b() as f32, c.a() as f32];
    let cols = [col(v[0].color), col(v[1].color), col(v[2].color)];
    let uvs = [(v[0].uv.x, v[0].uv.y), (v[1].uv.x, v[1].uv.y), (v[2].uv.x, v[2].uv.y)];
    // Häufiger Fall: einfarbige Fläche auf weißem Texel -> kein Texturzugriff nötig
    let flat_color = cols[0] == cols[1] && cols[1] == cols[2];
    let uniform_uv = uvs[0] == uvs[1] && uvs[1] == uvs[2];
    let uniform_texel = uniform_uv.then(|| sample(tex, uvs[0].0, uvs[0].1));

    for y in miny..maxy {
        let py = y as f32 + 0.5;
        let row = y as usize * w;
        for x in minx..maxx {
            let px = x as f32 + 0.5;
            let mut l = [0.0f32; 3];
            let mut inside = true;
            for i in 0..3 {
                let val = e[i].0 * px + e[i].1 * py + e[i].2;
                if val < 0.0 || (val == 0.0 && !tl[i]) {
                    inside = false;
                    break;
                }
                l[i] = val * inv;
            }
            if !inside {
                continue;
            }
            let c = if flat_color {
                cols[0]
            } else {
                let mut c = [0.0; 4];
                for k in 0..4 {
                    c[k] = cols[0][k] * l[0] + cols[1][k] * l[1] + cols[2][k] * l[2];
                }
                c
            };
            let t = match uniform_texel {
                Some(t) => t,
                None => sample(
                    tex,
                    uvs[0].0 * l[0] + uvs[1].0 * l[1] + uvs[2].0 * l[2],
                    uvs[0].1 * l[0] + uvs[1].1 * l[1] + uvs[2].1 * l[2],
                ),
            };
            // Vertexfarbe * Texel (beide vormultipliert), dann "source over"
            let s = [c[0] * t[0] / 255.0, c[1] * t[1] / 255.0, c[2] * t[2] / 255.0, c[3] * t[3] / 255.0];
            if s[3] <= 0.0 && s[0] <= 0.0 && s[1] <= 0.0 && s[2] <= 0.0 {
                continue;
            }
            let idx = row + x as usize;
            let d = buf[idx];
            let k = 1.0 - s[3] / 255.0;
            let blend = |src: f32, dst: u32| (src + dst as f32 * k).round().clamp(0.0, 255.0) as u32;
            let r = blend(s[0], (d >> 16) & 0xff);
            let g = blend(s[1], (d >> 8) & 0xff);
            let b = blend(s[2], d & 0xff);
            buf[idx] = (r << 16) | (g << 8) | b;
        }
    }
}

fn texel(t: &Texture, x: i64, y: i64) -> [f32; 4] {
    let x = x.clamp(0, t.w as i64 - 1) as usize;
    let y = y.clamp(0, t.h as i64 - 1) as usize;
    let c = t.px[y * t.w + x];
    [c.r() as f32, c.g() as f32, c.b() as f32, c.a() as f32]
}

fn sample(t: &Texture, u: f32, v: f32) -> [f32; 4] {
    let (u, v) = (if u.is_finite() { u } else { 0.0 }, if v.is_finite() { v } else { 0.0 });
    let fx = u * t.w as f32 - 0.5;
    let fy = v * t.h as f32 - 0.5;
    if !t.linear {
        return texel(t, (fx + 0.5).floor() as i64, (fy + 0.5).floor() as i64);
    }
    let (x0, y0) = (fx.floor(), fy.floor());
    let (ax, ay) = (fx - x0, fy - y0);
    let (x0, y0) = (x0 as i64, y0 as i64);
    let a = texel(t, x0, y0);
    let b = texel(t, x0 + 1, y0);
    let c = texel(t, x0, y0 + 1);
    let d = texel(t, x0 + 1, y0 + 1);
    let mut o = [0.0; 4];
    for k in 0..4 {
        let top = a[k] + (b[k] - a[k]) * ax;
        let bot = c[k] + (d[k] - c[k]) * ax;
        o[k] = top + (bot - top) * ay;
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::epaint::{Mesh, Pos2, Rect};

    fn white_tex(r: &mut Raster) {
        let img = egui::ColorImage::new([1, 1], vec![Color32::WHITE]);
        r.set_texture(TextureId::default(), &ImageDelta::full(ImageData::Color(img.into()), egui::TextureOptions::NEAREST));
    }

    #[test]
    fn rect_with_alpha_has_no_seam() {
        let mut r = Raster::default();
        white_tex(&mut r);
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(10.0, 10.0)), Color32::from_rgba_premultiplied(100, 0, 0, 100));
        let prims = vec![ClippedPrimitive { clip_rect: Rect::EVERYTHING, primitive: Primitive::Mesh(mesh) }];
        let mut buf = vec![0u32; 100];
        r.render(&prims, 1.0, &mut buf, 10, 10, Color32::BLACK);
        // Jeder Pixel genau einmal geblendet -> überall derselbe Wert, auch auf der Diagonale
        assert!(buf.iter().all(|&p| p == buf[0]), "{buf:x?}");
        assert_eq!(buf[0], 100 << 16);
    }

    #[test]
    fn garbage_is_safe() {
        let mut r = Raster::default();
        white_tex(&mut r);
        let mut mesh = Mesh::default();
        for (x, y) in [(f32::NAN, 0.0), (1e30, -1e30), (5.0, 5.0)] {
            mesh.vertices.push(Vertex { pos: Pos2::new(x, y), uv: Pos2::new(f32::INFINITY, 2.0), color: Color32::RED });
        }
        mesh.indices = vec![0, 1, 2, 0, 1, 99];
        let prims = vec![ClippedPrimitive { clip_rect: Rect::EVERYTHING, primitive: Primitive::Mesh(mesh) }];
        let mut buf = vec![0u32; 64];
        r.render(&prims, 1.0, &mut buf, 8, 8, Color32::BLACK);
    }
}

