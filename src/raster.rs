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

pub struct Raster {
    textures: HashMap<TextureId, Texture>,
    /// Zahl der Streifen, die parallel gezeichnet werden
    threads: usize,
}

impl Default for Raster {
    fn default() -> Self {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8);
        Raster { textures: HashMap::new(), threads }
    }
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
    /// Das Bild wird in waagerechte Streifen geteilt, die auf mehreren Kernen gleichzeitig entstehen.
    pub fn render(&self, prims: &[ClippedPrimitive], ppp: f32, buf: &mut [u32], w: usize, h: usize, clear: Color32) {
        let c = (u32::from(clear.r()) << 16) | (u32::from(clear.g()) << 8) | u32::from(clear.b());
        if w == 0 {
            return;
        }
        let h = h.min(buf.len() / w);
        let buf = &mut buf[..w * h];
        // kleine Bilder (und Tests) ohne Threads
        let n = if h >= 256 { self.threads } else { 1 };
        let streifen = h.div_ceil(n).max(1);
        if n == 1 {
            self.render_streifen(prims, ppp, buf, w, 0, c);
            return;
        }
        std::thread::scope(|s| {
            for (i, teil) in buf.chunks_mut(streifen * w).enumerate() {
                s.spawn(move || self.render_streifen(prims, ppp, teil, w, i * streifen, c));
            }
        });
    }

    /// Zeichnet die Zeilen ab `y0` in `buf` (enthält nur diesen Streifen).
    fn render_streifen(&self, prims: &[ClippedPrimitive], ppp: f32, buf: &mut [u32], w: usize, y0: usize, clear: u32) {
        buf.fill(clear);
        let h = y0 + buf.len() / w;
        for p in prims {
            let Primitive::Mesh(mesh) = &p.primitive else { continue };
            let Some(tex) = self.textures.get(&mesh.texture_id) else { continue };
            let clip = [
                (p.clip_rect.min.x * ppp).round().clamp(0.0, w as f32) as i32,
                (p.clip_rect.min.y * ppp).round().clamp(y0 as f32, h as f32) as i32,
                (p.clip_rect.max.x * ppp).round().clamp(0.0, w as f32) as i32,
                (p.clip_rect.max.y * ppp).round().clamp(y0 as f32, h as f32) as i32,
            ];
            if clip[0] >= clip[2] || clip[1] >= clip[3] {
                continue;
            }
            for tri in mesh.indices.chunks_exact(3) {
                let v = |i: u32| mesh.vertices.get(i as usize);
                let (Some(a), Some(b), Some(c)) = (v(tri[0]), v(tri[1]), v(tri[2])) else { continue };
                draw_triangle([a, b, c], ppp, tex, clip, buf, w, y0);
            }
        }
    }
}

/// Kante gehört zum Dreieck, wenn sie oben oder links liegt (Top-Left-Regel).
/// Verhindert doppelt gezeichnete Pixel an gemeinsamen Kanten (sichtbar bei Transparenz).
fn is_top_left(ax: f32, ay: f32, bx: f32, by: f32) -> bool {
    (ay == by && bx < ax) || by < ay
}

/// `buf` beginnt bei Zeile `y0`; `clip` muss innerhalb von `buf` liegen.
#[allow(clippy::too_many_arguments)]
fn draw_triangle(v: [&Vertex; 3], ppp: f32, tex: &Texture, clip: [i32; 4], buf: &mut [u32], w: usize, y0: usize) {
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
    // Noch häufiger: Farbe und Texel überall gleich -> Quellfarbe für das ganze Dreieck konstant
    let konst = match (flat_color, uniform_texel) {
        (true, Some(t)) => {
            let s = quelle(cols[0], t);
            if leer(s) {
                return;
            }
            Some(s)
        }
        _ => None,
    };
    // Deckend: Ergebnis hängt nicht vom Hintergrund ab -> Zeilenstück einfach füllen
    let deckend = konst.filter(|s| s[3] >= 255.0).map(|s| blend(s, 0));

    let inside = |i: usize, val: f32| val > 0.0 || (val == 0.0 && tl[i]);
    for y in miny..maxy {
        let py = y as f32 + 0.5;
        let c = [e[0].1 * py + e[0].2, e[1].1 * py + e[1].2, e[2].1 * py + e[2].2];
        // Spanne dieser Zeile direkt aus den drei Kanten berechnen statt jeden Pixel des
        // umgebenden Rechtecks zu prüfen. Grob schätzen, dann an den Enden exakt nachprüfen –
        // das Dreieck ist konvex, die Spanne also zusammenhängend.
        let (mut lo, mut hi) = (minx as f32, maxx as f32);
        let mut leer_zeile = false;
        for i in 0..3 {
            let a = e[i].0;
            if a > 0.0 {
                lo = lo.max(-c[i] / a - 0.5);
            } else if a < 0.0 {
                hi = hi.min(-c[i] / a - 0.5);
            } else if !inside(i, c[i]) {
                leer_zeile = true;
            }
        }
        if leer_zeile || lo.is_nan() || hi.is_nan() {
            continue;
        }
        let test = |x: i32| {
            let px = x as f32 + 0.5;
            (0..3).all(|i| inside(i, e[i].0 * px + c[i]))
        };
        let mut xs = (lo.max(minx as f32).floor() as i32 - 1).max(minx);
        let mut xe = (hi.min(maxx as f32).ceil() as i32 + 2).min(maxx);
        while xs < xe && !test(xs) {
            xs += 1;
        }
        while xe > xs && !test(xe - 1) {
            xe -= 1;
        }
        if xs >= xe {
            continue;
        }
        let start = (y as usize - y0) * w;
        let zeile = &mut buf[start + xs as usize..start + xe as usize];
        if let Some(px) = deckend {
            zeile.fill(px);
            continue;
        }
        if let Some(s) = konst {
            for d in zeile {
                *d = blend(s, *d);
            }
            continue;
        }
        for (x, d) in (xs..xe).zip(zeile) {
            let px = x as f32 + 0.5;
            let l = [(e[0].0 * px + c[0]) * inv, (e[1].0 * px + c[1]) * inv, (e[2].0 * px + c[2]) * inv];
            let cc = if flat_color {
                cols[0]
            } else {
                let mut cc = [0.0; 4];
                for k in 0..4 {
                    cc[k] = cols[0][k] * l[0] + cols[1][k] * l[1] + cols[2][k] * l[2];
                }
                cc
            };
            let t = match uniform_texel {
                Some(t) => t,
                None => sample(
                    tex,
                    uvs[0].0 * l[0] + uvs[1].0 * l[1] + uvs[2].0 * l[2],
                    uvs[0].1 * l[0] + uvs[1].1 * l[1] + uvs[2].1 * l[2],
                ),
            };
            let s = quelle(cc, t);
            if !leer(s) {
                *d = blend(s, *d);
            }
        }
    }
}

/// Vertexfarbe * Texel (beide vormultipliert)
fn quelle(c: [f32; 4], t: [f32; 4]) -> [f32; 4] {
    [c[0] * t[0] / 255.0, c[1] * t[1] / 255.0, c[2] * t[2] / 255.0, c[3] * t[3] / 255.0]
}

fn leer(s: [f32; 4]) -> bool {
    s[3] <= 0.0 && s[0] <= 0.0 && s[1] <= 0.0 && s[2] <= 0.0
}

/// "source over" auf einen Pixel 0x00RRGGBB
fn blend(s: [f32; 4], d: u32) -> u32 {
    let k = 1.0 - s[3] / 255.0;
    // entspricht round().clamp(0, 255) (Werte sind nie negativ-halb), aber ohne die langsamen
    // Rundungsfunktionen der Laufzeitbibliothek; `as u32` kappt negative Werte und NaN auf 0
    let b = |src: f32, dst: u32| ((src + dst as f32 * k + 0.5) as u32).min(255);
    (b(s[0], (d >> 16) & 0xff) << 16) | (b(s[1], (d >> 8) & 0xff) << 8) | b(s[2], d & 0xff)
}

fn texel(t: &Texture, x: i64, y: i64) -> [f32; 4] {
    let x = x.clamp(0, t.w as i64 - 1) as usize;
    let y = y.clamp(0, t.h as i64 - 1) as usize;
    let c = t.px[y * t.w + x];
    [c.r() as f32, c.g() as f32, c.b() as f32, c.a() as f32]
}

/// floor() ohne Aufruf der Laufzeitbibliothek (gleiches Ergebnis für alle Werte, NaN -> 0)
fn abrunden(x: f32) -> i64 {
    let i = x as i64;
    if (i as f32) > x { i - 1 } else { i }
}

fn sample(t: &Texture, u: f32, v: f32) -> [f32; 4] {
    let (u, v) = (if u.is_finite() { u } else { 0.0 }, if v.is_finite() { v } else { 0.0 });
    let fx = u * t.w as f32 - 0.5;
    let fy = v * t.h as f32 - 0.5;
    if !t.linear {
        return texel(t, abrunden(fx + 0.5), abrunden(fy + 0.5));
    }
    let (x0, y0) = (abrunden(fx), abrunden(fy));
    let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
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

    /// Bisheriger Rasterizer (Pixel für Pixel) als Referenz für den Vergleich
    #[allow(clippy::needless_range_loop)]
    fn draw_triangle_ref(v: [&Vertex; 3], ppp: f32, tex: &Texture, clip: [i32; 4], buf: &mut [u32], w: usize) {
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

    #[test]
    fn gleiches_bild_wie_bisher() {
        // Zufällige Dreiecke (Flächen, Verläufe, Text-ähnlich mit Textur, halbtransparent):
        // die schnelle Fassung muss Pixel für Pixel dasselbe Bild liefern
        let mut r = Raster::default();
        let px: Vec<Color32> = (0..64u32).map(|i| Color32::from_rgba_premultiplied((i * 4) as u8, 255 - (i * 4) as u8, 128, (i * 4) as u8)).collect();
        r.set_texture(TextureId::default(), &ImageDelta::full(ImageData::Color(egui::ColorImage::new([8, 8], px).into()), egui::TextureOptions::LINEAR));
        let tex = r.textures.get(&TextureId::default()).unwrap();
        let mut zufall = 12345u32;
        let mut z = |max: f32| {
            zufall ^= zufall << 13;
            zufall ^= zufall >> 17;
            zufall ^= zufall << 5;
            (zufall % 10_000) as f32 / 10_000.0 * max
        };
        let (w, h) = (97usize, 61usize);
        let (mut a, mut b) = (vec![0x123456u32; w * h], vec![0x123456u32; w * h]);
        for n in 0..3000 {
            let farbe = |z: &mut dyn FnMut(f32) -> f32| Color32::from_rgba_premultiplied(z(255.0) as u8, z(255.0) as u8, z(255.0) as u8, 255);
            let mut vs = [Vertex::default(); 3];
            let einfarbig = n % 3 == 0;
            let c0 = farbe(&mut z);
            for vtx in vs.iter_mut() {
                vtx.pos = Pos2::new(z(110.0) - 6.0, z(75.0) - 6.0);
                vtx.uv = if n % 2 == 0 { Pos2::new(0.0, 0.0) } else { Pos2::new(z(1.0), z(1.0)) };
                vtx.color = if einfarbig { c0 } else { farbe(&mut z) };
                if n % 5 == 0 {
                    vtx.color = vtx.color.gamma_multiply(0.5);
                }
            }
            // gemeinsame Kanten wie bei egui-Rechtecken
            if n % 7 == 0 {
                vs[1].pos = Pos2::new(vs[0].pos.x, vs[2].pos.y);
            }
            let clip = [z(20.0) as i32, z(20.0) as i32, 60 + z(37.0) as i32, 40 + z(21.0) as i32];
            let ppp = if n % 4 == 0 { 1.25 } else { 1.0 };
            draw_triangle([&vs[0], &vs[1], &vs[2]], ppp, tex, clip, &mut a, w, 0);
            draw_triangle_ref([&vs[0], &vs[1], &vs[2]], ppp, tex, clip, &mut b, w);
        }
        assert!(a == b, "Bilder unterscheiden sich an {} Pixeln", a.iter().zip(&b).filter(|(x, y)| x != y).count());
    }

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
    fn streifen_gleich_wie_am_stueck() {
        let mut r = Raster::default();
        white_tex(&mut r);
        let mut mesh = Mesh::default();
        mesh.add_colored_rect(Rect::from_min_max(Pos2::new(3.0, 1.0), Pos2::new(250.0, 600.0)), Color32::from_rgba_premultiplied(0, 90, 0, 120));
        mesh.add_colored_rect(Rect::from_min_max(Pos2::new(40.0, 100.0), Pos2::new(90.0, 700.0)), Color32::BLUE);
        let prims = vec![ClippedPrimitive { clip_rect: Rect::from_min_max(Pos2::new(0.0, 50.0), Pos2::new(300.0, 650.0)), primitive: Primitive::Mesh(mesh) }];
        let (w, h) = (300, 700);
        let mut a = vec![0u32; w * h];
        r.threads = 1;
        r.render(&prims, 1.0, &mut a, w, h, Color32::WHITE);
        let mut b = vec![0u32; w * h];
        r.threads = 7;
        r.render(&prims, 1.0, &mut b, w, h, Color32::WHITE);
        assert!(a == b);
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

