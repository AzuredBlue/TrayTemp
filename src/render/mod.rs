//! Icon renderer shared by every platform. Platform-neutral core.

use crate::sensor::Kind;
use crate::stats::Temp;

mod font;
mod glyphs;

/// Straight (non-premultiplied) ARGB, 0xAARRGGBB, row-major, top-down.
pub struct Canvas {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u32>,
}

/// How text and glyphs are coloured.
#[derive(Clone, Copy, PartialEq)]
pub struct TextStyle {
    /// Fill colour, 0xRRGGBB.
    pub fill: u32,
    /// A 1-px dark outline, so the text reads on light and dark backgrounds alike.
    pub outline: bool,
}

/// White with a dark outline.
pub const OUTLINED: TextStyle = TextStyle { fill: 0xFF_FFFF, outline: true };

/// 8-bit coverage, row-major, top-down.
pub struct AlphaMask {
    pub w: u32,
    pub h: u32,
    pub a: Vec<u8>,
}

impl AlphaMask {
    /// The w x h coverage buffer `a` cropped to its ink; 0 x 0 if it has none.
    pub fn cropped(a: &[u8], w: u32, h: u32) -> AlphaMask {
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for y in 0..h {
            for x in 0..w {
                if a[(y * w + x) as usize] != 0 {
                    (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
                }
            }
        }
        if x0 >= x1 {
            return AlphaMask { w: 0, h: 0, a: Vec::new() };
        }
        let mut out = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize);
        for y in y0..y1 {
            out.extend_from_slice(&a[(y * w + x0) as usize..(y * w + x1) as usize]);
        }
        AlphaMask { w: x1 - x0, h: y1 - y0, a: out }
    }
}

/// Draws text with an OS font.
pub trait TextRasterizer {
    /// `text` at font pixel size `px` (em height) as a coverage mask cropped to the ink;
    /// None if the OS font is unavailable.
    fn rasterize(&mut self, text: &str, px: u32) -> Option<AlphaMask>;
}

/// An OS font and the pixel size fitted per box and number length, so the size is searched once
/// and stays the same while the number changes. Make a new one when the font changes.
pub struct OsFont {
    raster: Box<dyn TextRasterizer>,
    /// (box width, box height, number length, px); px 0 means use the bitmap font.
    fits: Vec<(u32, u32, usize, u32)>,
    /// Largest em height in an icon, as a fraction of the icon's size.
    max_em: f32,
}

impl OsFont {
    pub fn new(raster: Box<dyn TextRasterizer>) -> OsFont {
        OsFont { raster, fits: Vec::new(), max_em: f32::INFINITY }
    }

    /// Limits icon numbers to an em height of `max_em` times the icon's size.
    pub fn with_max_em(self, max_em: f32) -> OsFont {
        OsFont { max_em, ..self }
    }

    /// Largest px at which every number of `len` characters fits in `max_w` x `max_h`: whole up
    /// to 3, and two digits with a decimal (`38.1`) at `DECIMAL_LEN`.
    /// None if the digits would be shorter than the bitmap font's.
    fn fit(&mut self, len: usize, max_w: u32, max_h: u32) -> Option<u32> {
        if let Some(&(.., px)) = self.fits.iter().find(|f| (f.0, f.1, f.2) == (max_w, max_h, len)) {
            return (px > 0).then_some(px);
        }
        // UI fonts give every digit the same advance, so a number's ink runs from its first
        // digit's left edge to its last digit's right edge: trying each first/last pair, with
        // zeros between, covers every number of that length.
        let sample = |a: u32, b: u32| match len {
            DECIMAL_LEN => format!("{a}0.{b}"),
            _ => format!("{a}{b:0rest$}", rest = len - 1),
        };
        // Digits are well under an em tall, so the search starts above any size that fits.
        let mut px = 2 * max_h;
        let mut ink_h = 0;
        'search: while px > 0 {
            ink_h = 0;
            for (a, b) in (0..10).flat_map(|a| (0..10).map(move |b| (a, b))) {
                let m = icon_text(self.raster.as_mut(), &sample(a, b), px)?;
                if m.w > max_w || m.h > max_h {
                    px -= 1;
                    continue 'search;
                }
                ink_h = ink_h.max(m.h);
            }
            break;
        }
        // Smaller digits read worse than the bitmap ones (three digits in a 16 px icon).
        // So does a decimal too small to be more than a smudge.
        let smudged = len == DECIMAL_LEN && tenths_px(px) < MIN_TENTHS_PX;
        if ink_h < font::DIGITS[0].len() as u32 || smudged {
            px = 0;
        }
        self.fits.push((max_w, max_h, len, px));
        (px > 0).then_some(px)
    }
}

/// Length of a two-digit number with a decimal.
const DECIMAL_LEN: usize = 4;

/// Em height of an icon's decimal, as a fraction of the whole number's.
const TENTHS_EM: f32 = 0.65;
/// Smallest readable em height of the decimal.
const MIN_TENTHS_PX: u32 = 8;

fn tenths_px(px: u32) -> u32 {
    (px as f32 * TENTHS_EM).round() as u32
}

/// Coverage before the outline is added.
struct Mask {
    w: u32,
    h: u32,
    a: Vec<u8>,
}

impl Mask {
    fn new(w: u32, h: u32) -> Mask {
        Mask { w, h, a: vec![0; (w * h) as usize] }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let inside = x >= 0 && y >= 0 && (x as u32) < self.w && (y as u32) < self.h;
        inside.then(|| (y as u32 * self.w + x as u32) as usize)
    }

    /// Draw a 1-bit bitmap (`width` columns, leftmost pixel is the highest bit)
    /// at (x, y), scaled by an integer factor. Pixels outside the mask are skipped.
    fn blit(&mut self, rows: &[u32], width: u32, x: i32, y: i32, scale: u32) {
        self.blit_at(rows, width, x, y, scale, 255);
    }

    /// `blit`, setting the drawn pixels' coverage to `value`.
    fn blit_at(&mut self, rows: &[u32], width: u32, x: i32, y: i32, scale: u32, value: u8) {
        for (r, &row) in rows.iter().enumerate() {
            for c in 0..width {
                if row >> (width - 1 - c) & 1 == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let px = x + (c * scale + dx) as i32;
                        let py = y + (r as u32 * scale + dy) as i32;
                        if let Some(i) = self.index(px, py) {
                            self.a[i] = value;
                        }
                    }
                }
            }
        }
    }

    /// Draw coverage with its top-left at (x, y). Pixels outside the mask are skipped.
    fn draw(&mut self, m: &AlphaMask, x: i32, y: i32) {
        for my in 0..m.h {
            for mx in 0..m.w {
                if let Some(i) = self.index(x + mx as i32, y + my as i32) {
                    self.a[i] = self.a[i].max(m.a[(my * m.w + mx) as usize]);
                }
            }
        }
    }

    fn get(&self, x: i32, y: i32) -> u32 {
        self.index(x, y).map_or(0, |i| self.a[i] as u32)
    }

    /// The fill colour where covered, with the style's outline made of the coverage spread
    /// 1 px to its 8 neighbours; transparent elsewhere. Partial coverage stays soft.
    fn into_canvas(self, style: TextStyle) -> Canvas {
        let mut px = vec![0; self.a.len()];
        for y in 0..self.h as i32 {
            for x in 0..self.w as i32 {
                let f = self.get(x, y);
                let o = if style.outline {
                    let around = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy)));
                    around.map(|(dx, dy)| self.get(x + dx, y + dy)).max().unwrap_or(0)
                } else {
                    0
                };
                // Fill with alpha f over black with alpha o.
                let a = f + o - f * o / 255;
                let channel = |shift: u32| ((style.fill >> shift & 0xFF) * f + a / 2).checked_div(a);
                if let (Some(r), Some(g), Some(b)) = (channel(16), channel(8), channel(0)) {
                    px[(y as u32 * self.w + x as u32) as usize] = a << 24 | r << 16 | g << 8 | b;
                }
            }
        }
        Canvas { w: self.w, h: self.h, px }
    }
}

fn widen(rows: &[u8]) -> [u32; 7] {
    let mut out = [0; 7];
    for (o, &r) in out.iter_mut().zip(rows) {
        *o = r as u32;
    }
    out
}

/// The bitmap and width in cells of a character of `number_text`.
fn bitmap_char(c: char, narrow: bool) -> ([u32; 7], u32) {
    match c.to_digit(10) {
        Some(d) if narrow => (widen(&font::DIGITS_NARROW[d as usize]), 3),
        Some(d) => (widen(&font::DIGITS[d as usize]), 5),
        None if c == '.' => (widen(&font::POINT), 1),
        None => (widen(&font::DASH), 5),
    }
}

/// Draw a number's text left to right with a `scale`-px gap, top-left at (x, y).
/// Returns the x just past the last character.
fn draw_number(m: &mut Mask, text: &str, x: i32, y: i32, scale: u32, narrow: bool) -> i32 {
    let mut cx = x;
    for (i, c) in text.chars().enumerate() {
        if i > 0 {
            cx += scale as i32;
        }
        let (rows, w) = bitmap_char(c, narrow);
        m.blit(&rows, w, cx, y, scale);
        cx += (w * scale) as i32;
    }
    cx
}

/// Width in digit-grid cells of the text as drawn by `draw_number` (unscaled, gaps included).
fn number_cells(text: &str, narrow: bool) -> u32 {
    text.chars().map(|c| bitmap_char(c, narrow).1 + 1).sum::<u32>().saturating_sub(1)
}

/// Square icon showing the temperature number (`--` for no value) in the given style.
/// Uses the OS font when there is one, else the bitmap font. From 100 on the decimal is left out,
/// as five characters are too small to read.
pub fn render_value(value: Option<Temp>, size: u32, font: Option<&mut OsFont>, style: TextStyle) -> Canvas {
    let value = match value {
        Some(Temp::Tenths(v)) if v >= 1000 => Some(Temp::new(f64::from(v) / 10.0, false)),
        v => v,
    };
    let text = number_text(value);
    let decimal = matches!(value, Some(Temp::Tenths(_)));
    let mut m = Mask::new(size, size);
    // Without an outline the text may use the whole icon.
    let room = if style.outline { size.saturating_sub(2) } else { size };
    if let Some(t) = font.and_then(|f| os_number(f, &text, decimal, size, room)) {
        m.draw(&t, (size as i32 - t.w as i32) / 2, (size as i32 - t.h as i32) / 2);
    } else {
        // Three digits are condensed, with a decimal or without.
        let narrow = decimal || text.len() > 2;
        // Largest scale whose digit block (11 x 7 cells, 13 x 7 with a decimal, plus the 1-px
        // outline) fits.
        let s = (size.saturating_sub(2) / if decimal { 13 } else { 11 }).min(size.saturating_sub(2) / 7).max(1);
        let w = number_cells(&text, narrow) * s;
        let x = (size as i32 - w as i32) / 2;
        let y = (size as i32 - (7 * s) as i32) / 2;
        draw_number(&mut m, &text, x, y, s, narrow);
    }
    m.into_canvas(style)
}

fn number_text(value: Option<Temp>) -> String {
    match value {
        Some(v) => v.to_string(),
        None => "--".to_string(),
    }
}

/// The number's `text` in the OS font, at the largest size, up to the font's limit for
/// a `size` px icon, where every value with as many digits fits a `room` x `room` square.
fn os_number(f: &mut OsFont, text: &str, decimal: bool, size: u32, room: u32) -> Option<AlphaMask> {
    // One digit uses the two-digit size, so the number doesn't jump in size.
    let px = f.fit(if decimal { DECIMAL_LEN } else { text.len().max(2) }, room, room)?;
    let px = px.min((f.max_em * size as f32).round() as u32).max(1);
    icon_text(f.raster.as_mut(), text, px)
}

/// `text` at `px`, with a decimal and its point smaller, on the same baseline: at one size, the
/// whole number would shrink too much to fit an icon.
fn icon_text(raster: &mut dyn TextRasterizer, text: &str, px: u32) -> Option<AlphaMask> {
    let Some(point) = text.find('.') else {
        return raster.rasterize(text, px);
    };
    let whole = raster.rasterize(&text[..point], px)?;
    let tenths = raster.rasterize(&text[point..], tenths_px(px))?;
    let (w, h) = (whole.w + 1 + tenths.w, whole.h.max(tenths.h));
    let mut m = Mask::new(w, h);
    m.draw(&whole, 0, (h - whole.h) as i32);
    m.draw(&tenths, whole.w as i32 + 1, (h - tenths.h) as i32);
    Some(AlphaMask { w, h, a: m.a })
}

fn widen16(src: &[u16; 16]) -> [u32; 16] {
    let mut out = [0; 16];
    for (o, &r) in out.iter_mut().zip(src) {
        *o = r as u32;
    }
    out
}

/// Draws `kind`'s glyph at (x, y), scaled by `s`, with its dimmed pixels at `glyphs::DIM`.
fn blit_glyph(m: &mut Mask, kind: Kind, x: i32, y: i32, s: u32) {
    let (rows, dim) = match kind {
        Kind::Cpu => (&glyphs::CPU, &glyphs::CPU_DIM),
        Kind::Gpu => (&glyphs::GPU, &glyphs::GPU_DIM),
    };
    m.blit(&widen16(rows), 16, x, y, s);
    m.blit_at(&widen16(dim), 16, x, y, s, glyphs::DIM);
}

fn glyph_scale(size: u32) -> u32 {
    (size / 16).max(1)
}

/// Square CPU or GPU glyph, drawn white with a 1-px dark outline so it stays visible on light backgrounds.
pub fn render_glyph(kind: Kind, size: u32) -> Canvas {
    let s = glyph_scale(size);
    let mut m = Mask::new(size, size);
    let off = (size as i32 - (16 * s) as i32) / 2;
    blit_glyph(&mut m, kind, off, off, s);
    m.into_canvas(OUTLINED)
}

/// The strip's `54` (`--` without a value) in the OS font at `px`.
fn os_label(f: &mut OsFont, value: Option<Temp>, px: u32) -> Option<AlphaMask> {
    f.raster.rasterize(&number_text(value), px)
}

/// A taskbar-text strip and where each sensor's segment lies in it.
pub struct Strip {
    pub canvas: Canvas,
    /// Half-open x-range of each sensor's icon and label, indexed by `Kind::index()`;
    /// `None` for a disabled sensor.
    pub spans: [Option<(u32, u32)>; 2],
}

/// Padding at each end of a strip span, for text at `px`: the room a hover highlight needs.
pub fn strip_pad(px: u32) -> u32 {
    px / 2
}

/// Taskbar-text strip: `[icon] number` per enabled sensor (outer `None` = disabled), text at
/// `px` (em height) in a canvas `height` tall; width 0 if none are enabled. Every span has
/// `strip_pad(px)` of room at both ends, and the gap between spans is shortened to match, so the
/// text sits where it would without padding.
/// `font` draws the labels; without it the bitmap digits are used. The sensor icons are always
/// the bitmap glyphs: they stay pixel-sharp, where an icon font's thin strokes blur.
pub fn render_text_strip(
    cpu: Option<Option<Temp>>,
    gpu: Option<Option<Temp>>,
    px: u32,
    height: u32,
    mut font: Option<&mut OsFont>,
    style: TextStyle,
) -> Strip {
    let groups: [(Kind, Option<Option<Temp>>); 2] = [(Kind::Cpu, cpu), (Kind::Gpu, gpu)];
    let labels = groups.map(|(_, v)| os_label(font.as_deref_mut()?, v?, px));
    // Bitmap glyphs, and the bitmap digits' fallback scale.
    let s = (px * 2 / 3 / 7).max(1);
    let gs = (px / 12).max(1);
    let glyph_w = 16 * gs;
    // At px 12 (96 DPI) the ink gaps are 5 from glyph to number and 16 between groups, the
    // tray icons' own spacing; the glyphs' blank edge column adds the 1.
    let gap = px / 3;
    let pad = strip_pad(px);
    let group_gap = (px * 5 / 4).saturating_sub(2 * pad);
    let margin = u32::from(style.outline);

    let mut width = 0;
    let mut count = 0;
    for (i, (_, v)) in groups.iter().enumerate() {
        let Some(v) = v else { continue };
        if count > 0 {
            width += group_gap;
        }
        count += 1;
        width += 2 * pad;
        width += glyph_w + gap;
        width += labels[i].as_ref().map_or(number_cells(&number_text(*v), false) * s, |t| t.w);
    }
    let mut spans = [None; 2];
    if count == 0 {
        return Strip { canvas: Canvas { w: 0, h: height, px: Vec::new() }, spans };
    }

    let mut m = Mask::new(width + 2 * margin, height);
    let mut x = margin as i32;
    let mut first = true;
    for (i, (kind, v)) in groups.iter().enumerate() {
        let Some(v) = v else { continue };
        if !first {
            x += group_gap as i32;
        }
        first = false;
        let start = x;
        x += pad as i32;
        let gy = (height as i32 - (16 * gs) as i32) / 2;
        blit_glyph(&mut m, *kind, x, gy, gs);
        x += glyph_w as i32;
        x += gap as i32;
        if let Some(t) = &labels[i] {
            m.draw(t, x, (height as i32 - t.h as i32) / 2);
            x += t.w as i32;
        } else {
            let ty = (height as i32 - (7 * s) as i32) / 2;
            x = draw_number(&mut m, &number_text(*v), x, ty, s, false);
        }
        x += pad as i32;
        spans[i] = Some((start as u32, x as u32));
    }
    Strip { canvas: m.into_canvas(style), spans }
}

/// `c` with a rounded rectangle of colour `argb` (0xAARRGGBB, straight alpha) drawn *under* its
/// pixels: columns `a..z` of `span`, rows `inset..h - inset`, corners of `radius` px with
/// anti-aliased edges. Same size as `c`.
pub fn under_highlight(c: &Canvas, span: (u32, u32), inset: u32, radius: f32, argb: u32) -> Canvas {
    let (x0, x1) = (span.0 as f32, span.1 as f32);
    let (y0, y1) = (inset as f32, c.h.saturating_sub(inset) as f32);
    let (hw, hh) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let (cx, cy) = (x0 + hw, y0 + hh);
    let r = radius.min(hw).min(hh).max(0.0);
    let hl = argb >> 24;
    let mut px = c.px.clone();
    for y in 0..c.h {
        for x in 0..c.w {
            // Distance from the pixel centre to the rounded rectangle's edge, negative inside.
            let qx = ((x as f32 + 0.5 - cx).abs() - (hw - r)).max(0.0);
            let qy = ((y as f32 + 0.5 - cy).abs() - (hh - r)).max(0.0);
            let inside = (x as f32 + 0.5 - cx).abs() <= hw && (y as f32 + 0.5 - cy).abs() <= hh;
            if !inside {
                continue;
            }
            let cover = (0.5 - ((qx * qx + qy * qy).sqrt() - r)).clamp(0.0, 1.0);
            let ba = (hl as f32 * cover + 0.5) as u32;
            let i = (y * c.w + x) as usize;
            let top = px[i];
            let ta = top >> 24;
            // `top` over the highlight, straight alpha.
            let a = ta + (ba * (255 - ta) + 127) / 255;
            if a == 0 {
                continue;
            }
            let channel = |shift: u32| {
                let t = (top >> shift & 0xFF) * ta;
                let b = (argb >> shift & 0xFF) * ((ba * (255 - ta) + 127) / 255);
                (t + b + a / 2) / a
            };
            px[i] = a << 24 | channel(16) << 16 | channel(8) << 8 | channel(0);
        }
    }
    Canvas { w: c.w, h: c.h, px }
}

#[cfg(test)]
mod ico;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_digits_fit() {
        let c = render_value(Some(Temp::Whole(100)), 16, None, OUTLINED);
        // no white pixel in the outermost column on either side => not clipped
        for y in 0..16 {
            assert_ne!(c.px[(y * 16) as usize], 0xFFFFFFFF);
            assert_ne!(c.px[(y * 16 + 15) as usize], 0xFFFFFFFF);
        }
    }

    #[test]
    fn bitmap_decimals_fit() {
        let c = render_value(Some(Temp::Tenths(888)), 16, None, OUTLINED);
        let inked = |x: usize| (0..16).any(|y| c.px[y * 16 + x] & 0xFF_FFFF != 0);
        assert!(!inked(0) && !inked(15), "no room for the outline");
        assert_eq!((1..15).filter(|&x| inked(x)).count(), 10, "three 3-px digits and a point");
    }

    /// Solid boxes, 7/10 px tall: '1' is px/5 wide, other digits 2/5 px.
    struct BoxFont;

    impl TextRasterizer for BoxFont {
        fn rasterize(&mut self, text: &str, px: u32) -> Option<AlphaMask> {
            let w = text.chars().map(|c| if c == '1' { px / 5 } else { px * 2 / 5 }).sum::<u32>();
            let h = px * 7 / 10;
            Some(AlphaMask { w, h, a: vec![255; (w * h) as usize] })
        }
    }

    #[test]
    fn os_font_numbers_fit_at_one_size_per_digit_count() {
        let mut font = OsFont::new(Box::new(BoxFont));
        // Height of the white ink.
        let mut ink_h = |v| {
            let c = render_value(Some(v), 16, Some(&mut font), OUTLINED);
            let white = |x: u32, y: u32| c.px[(y * 16 + x) as usize] & 0xFF_FFFF != 0;
            for i in 0..16 {
                let ring = [(i, 0), (i, 15), (0, i), (15, i)];
                assert!(!ring.iter().any(|&(x, y)| white(x, y)), "{v} leaves no room for the outline");
            }
            (0..16).filter(|&y| (0..16).any(|x| white(x, y))).count()
        };
        // px 19 is the largest at which "00".."99" fit in 14 x 14; its digits are 13 tall.
        assert_eq!(ink_h(Temp::Whole(54)), 13);
        assert_eq!(ink_h(Temp::Whole(11)), 13);
        assert_eq!(ink_h(Temp::Whole(100)), 8);
        // Without its decimal.
        assert_eq!(ink_h(Temp::Tenths(1004)), 8);
    }

    #[test]
    fn small_decimal_leaves_the_whole_number_larger() {
        let mut font = BoxFont;
        let mut fitted = OsFont::new(Box::new(BoxFont));
        let px = fitted.fit(DECIMAL_LEN, 22, 22).unwrap();
        let m = icon_text(&mut font, "88.8", px).unwrap();
        assert!(m.w <= 22 && m.h <= 22);
        assert!(font.rasterize("88.8", px).unwrap().w > 22, "no larger than at one size");
        assert_eq!(fitted.fit(DECIMAL_LEN, 14, 14), None, "smudged decimal");
    }

    #[test]
    fn strip_spans_cover_the_drawn_segments() {
        let mut font = OsFont::new(Box::new(BoxFont));
        let style = TextStyle { fill: 0xFF_FFFF, outline: false };
        let temp = |v: Option<Option<i32>>| v.map(|v| v.map(Temp::Whole));
        for (cpu, gpu) in [(Some(Some(5)), Some(Some(54))), (Some(Some(100)), Some(None)), (None, Some(Some(61)))].map(|(c, g)| (temp(c), temp(g))) {
            let strip = render_text_strip(cpu, gpu, 12, 20, Some(&mut font), style);
            let c = &strip.canvas;
            assert_eq!(strip.spans[0].is_some(), cpu.is_some());
            assert_eq!(strip.spans[1].is_some(), gpu.is_some());
            let inked = |x: u32| (0..c.h).any(|y| c.px[(y * c.w + x) as usize] >> 24 != 0);
            for x in 0..c.w {
                let inside = strip.spans.iter().flatten().any(|&(a, b)| (a..b).contains(&x));
                assert!(inside || !inked(x), "ink outside the spans at {x}");
            }
            let pad = strip_pad(12);
            for &(a, b) in strip.spans.iter().flatten() {
                assert!((a..b).any(inked), "empty span");
                // The padding at both ends is clear, and the label fills right up to it.
                assert!((a..a + pad).all(|x| !inked(x)) && (b - pad..b).all(|x| !inked(x)));
                assert!(inked(b - pad - 1));
            }
        }
    }

    #[test]
    fn highlight_goes_under_the_ink() {
        let mut c = Canvas { w: 20, h: 20, px: vec![0; 400] };
        c.px[10 * 20 + 10] = 0xFF_FF0000;
        let h = under_highlight(&c, (2, 18), 4, 4.0, 0x0F_FFFFFF);
        assert_eq!((h.w, h.h, h.px.len()), (20, 20, 400));
        assert_eq!(h.px[10 * 20 + 10], 0xFF_FF0000, "ink survives");
        assert_eq!(h.px[8 * 20 + 6], 0x0F_FFFFFF, "interior is filled");
        assert_eq!(h.px[4 * 20 + 2] >> 24, 0, "corner stays clear");
        assert_eq!(h.px[2 * 20 + 10], 0, "outside the rows stays clear");
    }
}
