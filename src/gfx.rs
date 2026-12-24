//! Drawing with Direct2D and DirectWrite, rendered by the CPU: no graphics driver is loaded into the process.
use crate::layout::{Seg, Style};
use std::{cell::RefCell, collections::HashMap};
use windows::core::{w, Interface, Result};
use windows::Win32::Graphics::{Direct2D::Common::*, Direct2D::*, DirectWrite::*, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, Imaging::*};
use windows::Win32::System::Com::{CoCreateInstance, StructuredStorage::*, CLSCTX_INPROC_SERVER, STATFLAG_NONAME, STREAM_SEEK_SET};
use windows_numerics::{Matrix3x2, Vector2};

/// 0xAARRGGBB.
pub type Color = u32;

pub fn hex(color: &str) -> Color { 0xff00_0000 | u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0) }
/// The same colour with `alpha` from 0 to 1.
pub fn fade(color: Color, alpha: f32) -> Color {
    let own = (color >> 24) as f32;
    color & 0xff_ffff | ((own * alpha.clamp(0.0, 1.0)).round() as u32) << 24
}
/// `share` of `a` mixed with the rest of `b`, as color-mix in CSS does.
pub fn mix(a: Color, b: Color, share: f32) -> Color {
    [16, 8, 0].iter().fold(0xff00_0000, |out, s| {
        let part = |c: Color| (c >> s & 255) as f32;
        out | ((part(a) * share + part(b) * (1.0 - share)).round() as u32) << s
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self { Self { x, y, w, h } }
    pub fn has(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
    pub fn grow(&self, by: f32) -> Self { Self::new(self.x - by, self.y - by, self.w + 2.0 * by, self.h + 2.0 * by) }
    fn d2d(&self) -> D2D_RECT_F { D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h } }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Font { pub tenths: u32, pub weight: u16, pub italic: bool, pub serif: bool }
impl Font {
    pub const fn new(tenths: u32, weight: u16) -> Self { Self { tenths, weight, italic: false, serif: false } }
    pub fn node(style: Style) -> Self {
        Self { tenths: if style.root { 190 } else { 140 }, weight: if style.bold { 700 } else if style.root { 600 } else { 400 }, italic: style.italic, serif: false }
    }
    pub fn px(&self) -> f32 { self.tenths as f32 / 10.0 }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Align { Left, Center, Right }

#[derive(Clone, Copy, PartialEq)]
pub enum Stroke { Solid, Dash }

pub struct Gfx {
    factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    round: ID2D1StrokeStyle,
    dash: ID2D1StrokeStyle,
    edge_dashes: [ID2D1StrokeStyle; 3],
    formats: RefCell<HashMap<Font, IDWriteTextFormat>>,
    icons: RefCell<HashMap<&'static str, ID2D1PathGeometry>>,
    /// Finished lines of text with their widths, by font and decoration: most of a frame repeats the last one.
    lines: RefCell<HashMap<(Font, bool, bool), HashMap<String, (IDWriteTextLayout, f32)>>>,
}

impl Gfx {
    pub fn new() -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let style = |dash, dashes: Option<&[f32]>| factory.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_FLAT, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, dashStyle: dash, dashOffset: 0.0,
            }, dashes);
            Ok(Self {
                dwrite: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                round: style(D2D1_DASH_STYLE_SOLID, None)?, dash: style(D2D1_DASH_STYLE_CUSTOM, Some(&[2.0, 1.6]))?,
                edge_dashes: [
                    style(D2D1_DASH_STYLE_CUSTOM, Some(&[5./2.6, 4./2.6]))?,
                    style(D2D1_DASH_STYLE_CUSTOM, Some(&[5./3., 4./3.]))?,
                    style(D2D1_DASH_STYLE_CUSTOM, Some(&[6./1.8, 4./1.8]))?,
                ],
                formats: RefCell::default(), icons: RefCell::default(), lines: RefCell::default(), factory,
            })
        }
    }

    fn format(&self, font: Font) -> Result<IDWriteTextFormat> {
        if let Some(f) = self.formats.borrow().get(&font) { return Ok(f.clone()); }
        let f = unsafe {
            let f = self.dwrite.CreateTextFormat(if font.serif { w!("Georgia") } else { w!("Segoe UI") }, None, DWRITE_FONT_WEIGHT(font.weight as i32),
                if font.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL }, DWRITE_FONT_STRETCH_NORMAL, font.px(), w!("zh-CN"))?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            f
        };
        self.formats.borrow_mut().insert(font, f.clone());
        Ok(f)
    }
    fn layout(&self, text: &str, font: Font) -> Result<IDWriteTextLayout> {
        let text: Vec<u16> = text.encode_utf16().collect();
        unsafe { self.dwrite.CreateTextLayout(&text, &self.format(font)?, 1e6, 1e6) }
    }

    pub fn width(&self, text: &str, font: Font) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        match self.layout(text, font) { Ok(l) if unsafe { l.GetMetrics(&mut m) }.is_ok() => m.widthIncludingTrailingWhitespace, _ => 0.0 }
    }

    /// The advance of every character; one drawn together with its predecessors has none of its own.
    pub fn advances(&self, text: &str, style: Style) -> Vec<f64> {
        let font = Font::node(style);
        let mut out = Vec::with_capacity(text.len());
        let Ok(layout) = self.layout(text, font) else { return text.chars().map(|_| font.px() as f64).collect() };
        let mut count = 0;
        unsafe {
            let _ = layout.GetClusterMetrics(None, &mut count);
            let mut clusters = vec![DWRITE_CLUSTER_METRICS::default(); count as usize];
            if layout.GetClusterMetrics(Some(&mut clusters), &mut count).is_ok() {
                let mut chars = text.chars();
                for c in &clusters {
                    let (mut left, mut width) = (c.length as usize, c.width as f64);
                    while left > 0 {
                        let Some(ch) = chars.next() else { break };
                        left = left.saturating_sub(ch.len_utf16());
                        out.push(std::mem::take(&mut width));
                    }
                }
            }
        }
        out.resize(text.chars().count(), 0.0);
        out
    }

    /// The part of `text` that fits into `width`, with an ellipsis when cut.
    pub fn fitted(&self, text: &str, font: Font, width: f32) -> String {
        if self.width(text, font) <= width { return text.into(); }
        let chars: Vec<char> = text.chars().take(400).collect();
        let (mut low, mut high) = (0, chars.len());
        while low < high {
            let mid = (low + high + 1) / 2;
            if self.width(&(chars[..mid].iter().collect::<String>() + "…"), font) <= width { low = mid } else { high = mid - 1 }
        }
        chars[..low].iter().collect::<String>() + "…"
    }

    /// The picture of a window. Drawing straight to its device context would first read the old picture back from the screen.
    pub fn surface(&self, width: i32, height: i32, dpi: f32) -> Result<Surface> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bitmap = wic.CreateBitmap(width as u32, height as u32, &GUID_WICPixelFormat32bppBGR, WICBitmapCacheOnLoad)?;
            let mut p = properties(dpi);
            p.pixelFormat.alphaMode = D2D1_ALPHA_MODE_IGNORE;
            let target = self.factory.CreateWicBitmapRenderTarget(&bitmap, &p)?;
            Ok(Surface { target, bitmap, width, height })
        }
    }

    pub fn painter<'a>(&'a self, target: &'a ID2D1RenderTarget) -> Result<Painter<'a>> {
        let brush = unsafe { target.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, None)? };
        Ok(Painter { gfx: self, target, brush })
    }

    /// Draws into memory and returns a PNG file.
    pub fn png(&self, width: u32, height: u32, draw: &mut dyn FnMut(&Painter)) -> Result<Vec<u8>> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bitmap = wic.CreateBitmap(width, height, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let target = self.factory.CreateWicBitmapRenderTarget(&bitmap, &properties(96.0))?;
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.BeginDraw();
            target.Clear(Some(&color(0xffff_ffff)));
            draw(&self.painter(&target)?);
            target.EndDraw(None, None)?;
            drop(target);
            let stream = CreateStreamOnHGlobal(Default::default(), true)?;
            let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.ok_or_else(windows::core::Error::empty)?;
            frame.Initialize(None)?;
            frame.SetSize(width, height)?;
            let mut format = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut format)?;
            let mut converted: IWICBitmapSource = bitmap.cast()?;
            if format == GUID_WICPixelFormat24bppBGR { converted = WICConvertBitmapSource(&format, &converted)?; }
            frame.WriteSource(&converted, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()?;
            let mut stat = Default::default();
            stream.Stat(&mut stat, STATFLAG_NONAME)?;
            let mut bytes = vec![0u8; stat.cbSize as usize];
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            let mut read = 0;
            stream.Read(bytes.as_mut_ptr().cast(), bytes.len() as u32, Some(&mut read)).ok()?;
            bytes.truncate(read as usize);
            Ok(bytes)
        }
    }

    fn geometry(&self, path: &[Seg]) -> Result<ID2D1PathGeometry> {
        unsafe {
            let g = self.factory.CreatePathGeometry()?;
            let sink = g.Open()?;
            let (mut at, mut open) = ((0.0, 0.0), false);
            for seg in path {
                at = match *seg {
                    Seg::Move(x, y) => {
                        if open { sink.EndFigure(D2D1_FIGURE_END_OPEN); }
                        open = true;
                        sink.BeginFigure(point(x, y), D2D1_FIGURE_BEGIN_FILLED);
                        (x, y)
                    }
                    Seg::Line(x, y) => { sink.AddLine(point(x, y)); (x, y) }
                    Seg::Horizontal(x) => { sink.AddLine(point(x, at.1)); (x, at.1) }
                    Seg::Vertical(y) => { sink.AddLine(point(at.0, y)); (at.0, y) }
                    Seg::Quad(a, b, x, y) => { sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: point(a, b), point2: point(x, y) }); (x, y) }
                    Seg::Cubic(a, b, c, d, x, y) => { sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: point(a, b), point2: point(c, d), point3: point(x, y) }); (x, y) }
                };
            }
            if open { sink.EndFigure(D2D1_FIGURE_END_OPEN); }
            sink.Close()?;
            Ok(g)
        }
    }

    /// The geometry of an SVG path, made once.
    fn icon(&self, data: &'static str) -> Result<ID2D1PathGeometry> {
        if let Some(g) = self.icons.borrow().get(data) { return Ok(g.clone()); }
        let g = unsafe { self.factory.CreatePathGeometry()? };
        unsafe {
            let sink = g.Open()?;
            svg_path(data, &sink);
            sink.Close()?;
        }
        self.icons.borrow_mut().insert(data, g.clone());
        Ok(g)
    }
}

fn point(x: f64, y: f64) -> Vector2 { Vector2 { X: x as f32, Y: y as f32 } }
fn color(c: Color) -> D2D1_COLOR_F {
    let part = |s: u32| (c >> s & 255) as f32 / 255.0;
    D2D1_COLOR_F { r: part(16), g: part(8), b: part(0), a: part(24) }
}
fn properties(dpi: f32) -> D2D1_RENDER_TARGET_PROPERTIES {
    D2D1_RENDER_TARGET_PROPERTIES {
        r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
        dpiX: dpi, dpiY: dpi, usage: D2D1_RENDER_TARGET_USAGE_NONE, minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
    }
}

/// Feeds the path syntax our icons use (M L H V C Q A Z, absolute and relative) to a geometry.
fn svg_path(data: &str, sink: &ID2D1GeometrySink) {
    let b = data.as_bytes();
    let mut i = 0;
    let mut number = |flag: bool| -> Option<f64> {
        while i < b.len() && (b[i] == b' ' || b[i] == b',') { i += 1; }
        let start = i;
        if flag { i += 1; return Some((*b.get(start)? == b'1') as u8 as f64); }
        if i < b.len() && b[i] == b'-' { i += 1; }
        let mut dot = false;
        while i < b.len() && (b[i].is_ascii_digit() || (b[i] == b'.' && !dot)) { dot |= b[i] == b'.'; i += 1; }
        if i == start && i < b.len() && b[i].is_ascii_alphabetic() { i += 1; return Some(-1e9 - b[start] as f64); }
        data[start..i].parse().ok()
    };
    // A command letter comes back as a number below -1e9.
    let (mut command, mut at, mut start, mut open) = (b'M', (0.0, 0.0), (0.0, 0.0), false);
    let mut pending = number(false);
    unsafe {
        while let Some(first) = pending {
            let mut value = Some(first);
            if first <= -1e9 {
                command = (-1e9 - first) as u8;
                if command | 32 == b'z' {
                    if open { sink.EndFigure(D2D1_FIGURE_END_CLOSED); open = false; }
                    at = start;
                    pending = number(false);
                    continue;
                }
                value = number(false);
            }
            let Some(a) = value else { break };
            let base = if command.is_ascii_lowercase() { at } else { (0.0, 0.0) };
            let kind = command.to_ascii_uppercase();
            if kind != b'M' && !open {
                sink.BeginFigure(point(at.0, at.1), D2D1_FIGURE_BEGIN_FILLED);
                open = true;
                start = at;
            }
            let next = match kind {
                b'H' => Some((base.0 + a, at.1)).inspect(|p| sink.AddLine(point(p.0, p.1))),
                b'V' => Some((at.0, base.1 + a)).inspect(|p| sink.AddLine(point(p.0, p.1))),
                b'A' => (|| {
                    let (ry, turn, large, sweep) = (number(false)?, number(false)?, number(true)?, number(true)?);
                    let p = (base.0 + number(false)?, base.1 + number(false)?);
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: point(p.0, p.1), size: D2D_SIZE_F { width: a as f32, height: ry as f32 }, rotationAngle: turn as f32,
                        sweepDirection: if sweep == 1.0 { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                        arcSize: if large == 1.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
                    });
                    Some(p)
                })(),
                b'C' | b'Q' => (|| {
                    let (x1, y1) = (base.0 + a, base.1 + number(false)?);
                    let (x2, y2) = (base.0 + number(false)?, base.1 + number(false)?);
                    if kind == b'Q' {
                        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: point(x1, y1), point2: point(x2, y2) });
                        return Some((x2, y2));
                    }
                    let p = (base.0 + number(false)?, base.1 + number(false)?);
                    sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: point(x1, y1), point2: point(x2, y2), point3: point(p.0, p.1) });
                    Some(p)
                })(),
                _ => number(false).map(|y| (base.0 + a, base.1 + y)).inspect(|p| {
                    if kind == b'M' {
                        if open { sink.EndFigure(D2D1_FIGURE_END_OPEN); }
                        sink.BeginFigure(point(p.0, p.1), D2D1_FIGURE_BEGIN_FILLED);
                        open = true;
                        start = *p;
                    } else { sink.AddLine(point(p.0, p.1)); }
                }),
            };
            let Some(next) = next else { break };
            at = next;
            // More pairs after a move are lines.
            command = match command { b'M' => b'L', b'm' => b'l', c => c };
            pending = number(false);
        }
        if open { sink.EndFigure(D2D1_FIGURE_END_OPEN); }
    }
}

pub struct Painter<'a> { gfx: &'a Gfx, target: &'a ID2D1RenderTarget, brush: ID2D1SolidColorBrush }
impl Painter<'_> {
    fn ink(&self, c: Color) -> &ID2D1SolidColorBrush { unsafe { self.brush.SetColor(&color(c)) }; &self.brush }
    fn style(&self, s: Stroke) -> &ID2D1StrokeStyle { if s == Stroke::Dash { &self.gfx.dash } else { &self.gfx.round } }
    pub fn gfx(&self) -> &Gfx { self.gfx }
    pub fn clear(&self, c: Color) { unsafe { self.target.Clear(Some(&color(c))) } }
    /// Scales by `z`, then moves by `x`,`y`.
    pub fn view(&self, x: f32, y: f32, z: f32) { unsafe { self.target.SetTransform(&Matrix3x2 { M11: z, M12: 0.0, M21: 0.0, M22: z, M31: x, M32: y }) } }
    pub fn clip(&self, r: Rect) { unsafe { self.target.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) } }
    pub fn unclip(&self) { unsafe { self.target.PopAxisAlignedClip() } }

    pub fn fill(&self, r: Rect, radius: f32, c: Color) {
        unsafe {
            if radius <= 0.0 { self.target.FillRectangle(&r.d2d(), self.ink(c)); } else { self.target.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, self.ink(c)); }
        }
    }
    /// A border drawn inside `r`, as CSS does.
    pub fn border(&self, r: Rect, radius: f32, width: f32, c: Color, s: Stroke) {
        let half = width / 2.0;
        let radius = (radius - half).max(0.0);
        unsafe { self.target.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.grow(-half).d2d(), radiusX: radius, radiusY: radius }, self.ink(c), width, self.style(s)); }
    }
    /// A soft shadow below `r`: a few rings instead of a blur, which would need a bitmap.
    pub fn shadow(&self, r: Rect, radius: f32, dy: f32, spread: f32, c: Color) {
        let rings = (spread / 2.0).ceil().clamp(1.0, 12.0);
        for i in 0..rings as u32 {
            let by = spread * (1.0 - i as f32 / rings);
            let moved = Rect::new(r.x, r.y + dy, r.w, r.h).grow(by - spread * 0.35);
            if moved.w > 0.0 && moved.h > 0.0 { self.fill(moved, radius + by * 0.65, fade(c, 1.6 / rings * (i + 1) as f32 / rings)); }
        }
    }
    /// Repeats what `draw` paints into a square of `step` over `r`, the first square starting at `x`,`y`.
    pub fn tiles(&self, r: Rect, step: f32, x: f32, y: f32, draw: impl FnOnce(&Painter)) -> Result<()> {
        unsafe {
            let tile = self.target.CreateCompatibleRenderTarget(Some(&D2D_SIZE_F { width: step, height: step }), None, None, D2D1_COMPATIBLE_RENDER_TARGET_OPTIONS_NONE)?;
            tile.BeginDraw();
            draw(&self.gfx.painter(&tile.cast()?)?);
            tile.EndDraw(None, None)?;
            let brush = self.target.CreateBitmapBrush(&tile.GetBitmap()?, Some(&D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_WRAP, extendModeY: D2D1_EXTEND_MODE_WRAP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR }), None)?;
            brush.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: 1.0, M31: x, M32: y });
            self.target.FillRectangle(&r.d2d(), &brush);
        }
        Ok(())
    }
    pub fn image(&self, b: &ID2D1Bitmap, r: Rect, opacity: f32) { unsafe { self.target.DrawBitmap(b, Some(&r.d2d()), opacity, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None) } }
    pub fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, width: f32, c: Color) {
        unsafe { self.target.DrawLine(Vector2 { X: x1, Y: y1 }, Vector2 { X: x2, Y: y2 }, self.ink(c), width, None::<&ID2D1StrokeStyle>) }
    }
    pub fn circle(&self, x: f32, y: f32, radius: f32, fill: Option<Color>, line: Option<(Color, f32)>) {
        let e = D2D1_ELLIPSE { point: Vector2 { X: x, Y: y }, radiusX: radius, radiusY: radius };
        unsafe {
            if let Some(c) = fill { self.target.FillEllipse(&e, self.ink(c)); }
            if let Some((c, width)) = line { self.target.DrawEllipse(&e, self.ink(c), width, None::<&ID2D1StrokeStyle>); }
        }
    }
    pub fn path(&self, path: &[Seg], width: f32, c: Color, s: Stroke) {
        if let Ok(g) = self.gfx.geometry(path) { unsafe { self.target.DrawGeometry(&g, self.ink(c), width, self.style(s)) } }
    }
    /// SVG edge dashes have fixed lengths, while Direct2D uses multiples of stroke width.
    pub(crate) fn edge(&self, path: &[Seg], width: f32, c: Color, dashed: bool) {
        if !dashed { return self.path(path, width, c, Stroke::Solid); }
        let i = if width == 1.8 { 2 } else if width == 3.0 { 1 } else { 0 };
        if let Ok(g) = self.gfx.geometry(path) { unsafe { self.target.DrawGeometry(&g, self.ink(c), width, &self.gfx.edge_dashes[i]) } }
    }
    /// An SVG path scaled so that `box_size` units become `w`×`h` at `x`,`y`. The line keeps `width`.
    pub fn shape(&self, data: &'static str, box_size: f32, r: Rect, fill: Option<Color>, line: Option<(Color, f32)>) {
        let Ok(g) = self.gfx.icon(data) else { return };
        let by = Matrix3x2 { M11: r.w / box_size, M12: 0.0, M21: 0.0, M22: r.h / box_size, M31: r.x, M32: r.y };
        unsafe {
            let Ok(g) = self.gfx.factory.CreateTransformedGeometry(&g, &by) else { return };
            if let Some(c) = fill { self.target.FillGeometry(&g, self.ink(c), None::<&ID2D1Brush>); }
            if let Some((c, width)) = line { self.target.DrawGeometry(&g, self.ink(c), width, &self.gfx.round); }
        }
    }
    /// A 24-unit line icon in a square of `size`.
    pub fn icon(&self, data: &'static str, x: f32, y: f32, size: f32, c: Color) {
        self.shape(data, 24.0, Rect::new(x, y, size, size), None, Some((c, 1.7 * size / 24.0)));
    }
    /// One line of text, vertically centred on `y`; `x` is its left end, middle or right end.
    pub fn text(&self, text: &str, x: f32, y: f32, font: Font, align: Align, c: Color) { self.styled(text, x, y, font, align, c, false, false) }
    #[allow(clippy::too_many_arguments)]
    pub fn styled(&self, text: &str, x: f32, y: f32, font: Font, align: Align, c: Color, underline: bool, strike: bool) {
        if text.is_empty() { return; }
        let height = font.px() * 1.5;
        let draw = |(layout, width): &(IDWriteTextLayout, f32)| {
            let left = match align { Align::Left => x, Align::Center => x - width / 2.0, Align::Right => x - width };
            unsafe { self.target.DrawTextLayout(Vector2 { X: left, Y: y - height / 2.0 }, layout, self.ink(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT); }
        };
        let mut lines = self.gfx.lines.borrow_mut();
        if let Some(line) = lines.get(&(font, underline, strike)).and_then(|l| l.get(text)) { return draw(line); }
        let Ok(layout) = self.gfx.layout(text, font) else { return };
        unsafe {
            let all = DWRITE_TEXT_RANGE { startPosition: 0, length: u32::MAX };
            if underline { let _ = layout.SetUnderline(true, all); }
            if strike { let _ = layout.SetStrikethrough(true, all); }
            // One spacing for every script: Chinese fallback fonts would otherwise move the baseline.
            let _ = layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, height, height * 0.5 + font.px() * 0.37);
            let mut m = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut m).is_err() { return; }
            let line = (layout, m.widthIncludingTrailingWhitespace);
            draw(&line);
            if text.len() > 2000 { return; }
            if lines.values().map(HashMap::len).sum::<usize>() >= 800 { lines.clear(); }
            lines.entry((font, underline, strike)).or_default().insert(text.into(), line);
        }
    }
}

pub(crate) struct Wrapped(IDWriteTextLayout, pub f32);

impl Gfx {
    pub(crate) fn wrap(&self, text: &str, font: Font, width: f32) -> Result<Wrapped> {
        let layout = self.layout(text, font)?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe {
            layout.SetMaxWidth(width)?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            layout.GetMetrics(&mut metrics)?;
        }
        Ok(Wrapped(layout, metrics.height))
    }
}

impl Painter<'_> {
    pub(crate) fn wrapped(&self, text: &Wrapped, x: f32, y: f32, c: Color) {
        unsafe { self.target.DrawTextLayout(Vector2 { X: x, Y: y }, &text.0, self.ink(c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT); }
    }
}

/// The colour picture of an icon handle.
pub fn bitmap(target: &ID2D1RenderTarget, icon: windows::Win32::UI::WindowsAndMessaging::HICON) -> Result<ID2D1Bitmap> {
    use windows::Win32::Graphics::Gdi::*;
    unsafe {
        let mut info = windows::Win32::UI::WindowsAndMessaging::ICONINFO::default();
        windows::Win32::UI::WindowsAndMessaging::GetIconInfo(icon, &mut info)?;
        let mut b = BITMAP::default();
        GetObjectW(info.hbmColor.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as *mut _));
        let (w, h) = (b.bmWidth.clamp(1, 512), b.bmHeight.clamp(1, 512));
        let mut head = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let dc = GetDC(None);
        let rows = GetDIBits(dc, info.hbmColor, 0, h as u32, Some(pixels.as_mut_ptr() as *mut _), &mut head, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        if rows == 0 { return Err(windows::core::Error::from_thread()); }
        for p in pixels.chunks_exact_mut(4) { for i in 0..3 { p[i] = (p[i] as u32 * p[3] as u32 / 255) as u8; } }
        target.CreateBitmap(D2D_SIZE_U { width: w as u32, height: h as u32 }, Some(pixels.as_ptr() as *const _), w as u32 * 4,
            &D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 })
    }
}

pub struct Surface { pub target: ID2D1RenderTarget, bitmap: IWICBitmap, pub width: i32, pub height: i32 }
impl Surface {
    /// Copies the finished picture to a device context of the same size.
    pub fn show(&self, dc: windows::Win32::Graphics::Gdi::HDC) -> Result<()> {
        use windows::Win32::Graphics::Gdi::*;
        let head = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: self.width, biHeight: -self.height, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        unsafe {
            let lock = self.bitmap.Lock(std::ptr::null(), WICBitmapLockRead.0 as u32)?;
            let (mut size, mut data) = (0, std::ptr::null_mut());
            lock.GetDataPointer(&mut size, &mut data)?;
            SetDIBitsToDevice(dc, 0, 0, self.width as u32, self.height as u32, 0, 0, 0, self.height as u32, data as *const _, &head, DIB_RGB_COLORS);
        }
        Ok(())
    }
}
