use fontdue::{Font as RasterFont, FontSettings};
use std::cell::RefCell;
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::ptr;
use std::sync::Arc;

const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;
const FBIOGET_FSCREENINFO: libc::c_ulong = 0x4602;
const FBIOPAN_DISPLAY: libc::c_ulong = 0x4606;
const TARGET_WIDTH: usize = 640;
const TARGET_HEIGHT: usize = 480;

pub const WHITE: Color = Color::new(1.0, 1.0, 1.0, 1.0);
pub const BLACK: Color = Color::new(0.0, 0.0, 0.0, 1.0);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    fn channels(self) -> [u8; 4] {
        [
            to_channel(self.r),
            to_channel(self.g),
            to_channel(self.b),
            to_channel(self.a),
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

pub const fn vec2(x: f32, y: f32) -> Vec2 {
    Vec2 { x, y }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct DrawTextureParams {
    pub dest_size: Option<Vec2>,
}

#[derive(Debug, Clone)]
pub struct Image {
    pub width: u16,
    pub height: u16,
    pub bytes: Vec<u8>,
}

impl Image {
    pub fn from_rgba8(width: u16, height: u16, bytes: Vec<u8>) -> Result<Self, String> {
        if width == 0 || height == 0 || bytes.len() != width as usize * height as usize * 4 {
            return Err("invalid RGBA image dimensions".to_owned());
        }
        Ok(Self {
            width,
            height,
            bytes,
        })
    }

    #[cfg(test)]
    pub fn solid(width: u16, height: u16, color: Color) -> Self {
        let pixel = color.channels();
        let mut bytes = vec![0; width as usize * height as usize * 4];
        for rgba in bytes.chunks_exact_mut(4) {
            rgba.copy_from_slice(&pixel);
        }
        Self {
            width,
            height,
            bytes,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Texture2D(Arc<Image>);

impl Texture2D {
    pub fn from_rgba8(width: u16, height: u16, bytes: &[u8]) -> Self {
        let image = Image::from_rgba8(width, height, bytes.to_vec())
            .expect("decoded texture must have valid RGBA dimensions");
        Self(Arc::new(image))
    }

    pub fn from_image(image: &Image) -> Self {
        Self(Arc::new(image.clone()))
    }

    pub fn width(&self) -> f32 {
        f32::from(self.0.width)
    }

    pub fn height(&self) -> f32 {
        f32::from(self.0.height)
    }
}

#[derive(Debug)]
pub struct Font(RasterFont);

pub fn load_ttf_font_from_bytes(bytes: &[u8]) -> Result<Font, String> {
    RasterFont::from_bytes(bytes, FontSettings::default())
        .map(Font)
        .map_err(|error| error.to_string())
}

#[derive(Debug, Clone, Copy)]
pub struct TextDimensions {
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy)]
pub struct TextParams<'a> {
    pub font: Option<&'a Font>,
    pub font_size: u16,
    pub color: Color,
}

impl Default for TextParams<'_> {
    fn default() -> Self {
        Self {
            font: None,
            font_size: 16,
            color: WHITE,
        }
    }
}

#[derive(Debug)]
struct Canvas {
    width: usize,
    height: usize,
    pixels: Vec<u8>,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; width * height * 4],
        }
    }

    fn clear(&mut self, color: Color) {
        let pixel = color.channels();
        for rgba in self.pixels.chunks_exact_mut(4) {
            rgba.copy_from_slice(&pixel);
        }
    }

    fn blend_pixel(&mut self, x: i32, y: i32, source: [u8; 4]) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return;
        }
        let offset = (y as usize * self.width + x as usize) * 4;
        let alpha = u32::from(source[3]);
        if alpha == 255 {
            self.pixels[offset..offset + 4].copy_from_slice(&source);
            return;
        }
        if alpha == 0 {
            return;
        }
        let inverse = 255 - alpha;
        for (index, channel) in source.iter().copied().enumerate().take(3) {
            let destination = u32::from(self.pixels[offset + index]);
            self.pixels[offset + index] =
                ((u32::from(channel) * alpha + destination * inverse + 127) / 255) as u8;
        }
        let destination_alpha = u32::from(self.pixels[offset + 3]);
        self.pixels[offset + 3] =
            (alpha + (destination_alpha * inverse + 127) / 255).min(255) as u8;
    }

    fn draw_rectangle(&mut self, x: f32, y: f32, width: f32, height: f32, color: Color) {
        if ![x, y, width, height].iter().all(|value| value.is_finite())
            || width <= 0.0
            || height <= 0.0
        {
            return;
        }
        let left = clamp_edge(x.floor(), self.width);
        let top = clamp_edge(y.floor(), self.height);
        let right = clamp_edge((x + width).ceil(), self.width);
        let bottom = clamp_edge((y + height).ceil(), self.height);
        let source = color.channels();
        for py in top..bottom {
            for px in left..right {
                self.blend_pixel(px as i32, py as i32, source);
            }
        }
    }

    fn draw_circle(&mut self, center_x: f32, center_y: f32, radius: f32, color: Color) {
        if ![center_x, center_y, radius]
            .iter()
            .all(|value| value.is_finite())
            || radius <= 0.0
        {
            return;
        }
        let top = clamp_edge((center_y - radius).floor(), self.height) as i32;
        let bottom = clamp_edge((center_y + radius).ceil(), self.height) as i32;
        let source = color.channels();
        let radius_squared = radius * radius;
        for y in top..bottom {
            let dy = y as f32 + 0.5 - center_y;
            let remaining = (radius_squared - dy * dy).max(0.0).sqrt();
            let left = clamp_edge((center_x - remaining).floor(), self.width) as i32;
            let right = clamp_edge((center_x + remaining).ceil(), self.width) as i32;
            for x in left..right {
                let dx = x as f32 + 0.5 - center_x;
                if dx * dx + dy * dy <= radius_squared {
                    self.blend_pixel(x, y, source);
                }
            }
        }
    }

    fn draw_line(&mut self, start: Vec2, end: Vec2, thickness: f32, color: Color) {
        if ![start.x, start.y, end.x, end.y, thickness]
            .iter()
            .all(|value| value.is_finite())
            || thickness <= 0.0
        {
            return;
        }
        let mut x0 = start.x.round() as i32;
        let mut y0 = start.y.round() as i32;
        let x1 = end.x.round() as i32;
        let y1 = end.y.round() as i32;
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut error = dx + dy;
        let source = color.channels();
        let radius = thickness / 2.0;
        loop {
            if thickness <= 1.0 {
                self.blend_pixel(x0, y0, source);
            } else {
                self.draw_circle(x0 as f32, y0 as f32, radius, color);
            }
            if x0 == x1 && y0 == y1 {
                break;
            }
            let doubled = 2 * error;
            if doubled >= dy {
                error += dy;
                x0 += sx;
            }
            if doubled <= dx {
                error += dx;
                y0 += sy;
            }
        }
    }

    fn draw_triangle(&mut self, a: Vec2, b: Vec2, c: Vec2, color: Color) {
        if ![a.x, a.y, b.x, b.y, c.x, c.y]
            .iter()
            .all(|value| value.is_finite())
        {
            return;
        }
        let area = edge(a, b, c);
        if area == 0.0 {
            return;
        }
        let min_x = clamp_edge(a.x.min(b.x).min(c.x).floor(), self.width) as i32;
        let max_x = clamp_edge(a.x.max(b.x).max(c.x).ceil(), self.width) as i32;
        let min_y = clamp_edge(a.y.min(b.y).min(c.y).floor(), self.height) as i32;
        let max_y = clamp_edge(a.y.max(b.y).max(c.y).ceil(), self.height) as i32;
        let positive = area > 0.0;
        let source = color.channels();
        for y in min_y..max_y {
            for x in min_x..max_x {
                let point = vec2(x as f32 + 0.5, y as f32 + 0.5);
                let wa = edge(b, c, point);
                let wb = edge(c, a, point);
                let wc = edge(a, b, point);
                if (positive && wa >= 0.0 && wb >= 0.0 && wc >= 0.0)
                    || (!positive && wa <= 0.0 && wb <= 0.0 && wc <= 0.0)
                {
                    self.blend_pixel(x, y, source);
                }
            }
        }
    }

    fn draw_texture(&mut self, texture: &Texture2D, target: Rect, tint: Color) {
        if !valid_rect(target) {
            return;
        }
        let start_x = clamp_edge(target.x.floor(), self.width);
        let start_y = clamp_edge(target.y.floor(), self.height);
        let end_x = clamp_edge((target.x + target.w).ceil(), self.width);
        let end_y = clamp_edge((target.y + target.h).ceil(), self.height);
        let tint = tint.channels();
        for y in start_y..end_y {
            let source_y = (((y as f32 + 0.5 - target.y) / target.h) * texture.height() - 0.5)
                .clamp(0.0, texture.height() - 1.0);
            for x in start_x..end_x {
                let source_x = (((x as f32 + 0.5 - target.x) / target.w) * texture.width() - 0.5)
                    .clamp(0.0, texture.width() - 1.0);
                let mut pixel = sample_bilinear(&texture.0, source_x, source_y);
                for channel in 0..4 {
                    pixel[channel] =
                        ((u16::from(pixel[channel]) * u16::from(tint[channel]) + 127) / 255) as u8;
                }
                self.blend_pixel(x as i32, y as i32, pixel);
            }
        }
    }

    fn draw_text(&mut self, text: &str, x: f32, y: f32, font_size: f32, color: Color, font: &Font) {
        if ![x, y, font_size].iter().all(|value| value.is_finite()) || font_size <= 0.0 {
            return;
        }
        let mut pen_x = x;
        let mut previous = None;
        for character in text.chars() {
            if let Some(previous) = previous {
                pen_x += font
                    .0
                    .horizontal_kern(previous, character, font_size)
                    .unwrap_or(0.0);
            }
            let (metrics, bitmap) = font.0.rasterize(character, font_size);
            let left = (pen_x + metrics.xmin as f32).round() as i32;
            let top = (y - metrics.ymin as f32 - metrics.height as f32).round() as i32;
            let tint = color.channels();
            for glyph_y in 0..metrics.height {
                for glyph_x in 0..metrics.width {
                    let coverage = bitmap[glyph_y * metrics.width + glyph_x];
                    if coverage == 0 {
                        continue;
                    }
                    self.blend_pixel(
                        left + glyph_x as i32,
                        top + glyph_y as i32,
                        [
                            tint[0],
                            tint[1],
                            tint[2],
                            ((u16::from(tint[3]) * u16::from(coverage) + 127) / 255) as u8,
                        ],
                    );
                }
            }
            pen_x += metrics.advance_width;
            previous = Some(character);
        }
    }
}

fn edge(a: Vec2, b: Vec2, point: Vec2) -> f32 {
    (point.x - a.x) * (b.y - a.y) - (point.y - a.y) * (b.x - a.x)
}

fn clamp_edge(value: f32, limit: usize) -> usize {
    value.clamp(0.0, limit as f32) as usize
}

fn valid_rect(rect: Rect) -> bool {
    [rect.x, rect.y, rect.w, rect.h]
        .iter()
        .all(|value| value.is_finite())
        && rect.w > 0.0
        && rect.h > 0.0
}

fn to_channel(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

fn sample_bilinear(image: &Image, x: f32, y: f32) -> [u8; 4] {
    let x0 = x.floor() as usize;
    let y0 = y.floor() as usize;
    let x1 = (x0 + 1).min(usize::from(image.width) - 1);
    let y1 = (y0 + 1).min(usize::from(image.height) - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let pixel = |px: usize, py: usize| {
        let offset = (py * usize::from(image.width) + px) * 4;
        [
            image.bytes[offset],
            image.bytes[offset + 1],
            image.bytes[offset + 2],
            image.bytes[offset + 3],
        ]
    };
    let top_left = pixel(x0, y0);
    let top_right = pixel(x1, y0);
    let bottom_left = pixel(x0, y1);
    let bottom_right = pixel(x1, y1);
    let mut result = [0; 4];
    for channel in 0..4 {
        let top = f32::from(top_left[channel]) * (1.0 - fx) + f32::from(top_right[channel]) * fx;
        let bottom =
            f32::from(bottom_left[channel]) * (1.0 - fx) + f32::from(bottom_right[channel]) * fx;
        result[channel] = (top * (1.0 - fy) + bottom * fy + 0.5) as u8;
    }
    result
}

fn measure_with_font(text: &str, font: &Font, font_size: f32, scale: f32) -> TextDimensions {
    let pixel_size = font_size * scale;
    let mut width = 0.0;
    let mut previous = None;
    for character in text.chars() {
        if let Some(previous) = previous {
            width += font
                .0
                .horizontal_kern(previous, character, pixel_size)
                .unwrap_or(0.0);
        }
        let metrics = font.0.metrics(character, pixel_size);
        width += metrics.advance_width;
        previous = Some(character);
    }
    let height = font
        .0
        .horizontal_line_metrics(pixel_size)
        .map(|metrics| metrics.ascent - metrics.descent)
        .unwrap_or(pixel_size);
    TextDimensions { width, height }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FbBitfield {
    offset: u32,
    length: u32,
    msb_right: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FbVarScreenInfo {
    xres: u32,
    yres: u32,
    xres_virtual: u32,
    yres_virtual: u32,
    xoffset: u32,
    yoffset: u32,
    bits_per_pixel: u32,
    grayscale: u32,
    red: FbBitfield,
    green: FbBitfield,
    blue: FbBitfield,
    transp: FbBitfield,
    nonstd: u32,
    activate: u32,
    height: u32,
    width: u32,
    accel_flags: u32,
    pixclock: u32,
    left_margin: u32,
    right_margin: u32,
    upper_margin: u32,
    lower_margin: u32,
    hsync_len: u32,
    vsync_len: u32,
    sync: u32,
    vmode: u32,
    rotate: u32,
    colorspace: u32,
    reserved: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FbFixScreenInfo {
    id: [libc::c_char; 16],
    smem_start: libc::c_ulong,
    smem_len: u32,
    fb_type: u32,
    type_aux: u32,
    visual: u32,
    xpanstep: u16,
    ypanstep: u16,
    ywrapstep: u16,
    line_length: u32,
    mmio_start: libc::c_ulong,
    mmio_len: u32,
    accel: u32,
    capabilities: u16,
    reserved: [u16; 2],
}

struct Framebuffer {
    _file: File,
    mapping: *mut u8,
    mapping_len: usize,
    variable: FbVarScreenInfo,
    fixed: FbFixScreenInfo,
    current_yoffset: u32,
    pan_failed: bool,
}

impl Framebuffer {
    fn open(path: &Path) -> Result<Self, String> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_CLOEXEC)
            .open(path)
            .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
        let mut variable = FbVarScreenInfo::default();
        let mut fixed = unsafe { std::mem::zeroed::<FbFixScreenInfo>() };
        if unsafe { libc::ioctl(file.as_raw_fd(), FBIOGET_VSCREENINFO as libc::c_int, &mut variable) } < 0 {
            return Err(format!("cannot query framebuffer mode: {}", io_error()));
        }
        if unsafe { libc::ioctl(file.as_raw_fd(), FBIOGET_FSCREENINFO as libc::c_int, &mut fixed) } < 0 {
            return Err(format!("cannot query framebuffer memory: {}", io_error()));
        }
        if variable.xres as usize != TARGET_WIDTH || variable.yres as usize != TARGET_HEIGHT {
            return Err(format!(
                "expected {}x{} framebuffer, found {}x{}",
                TARGET_WIDTH, TARGET_HEIGHT, variable.xres, variable.yres
            ));
        }
        let visible_row_end = (variable.xoffset as usize + TARGET_WIDTH) * 4;
        if variable.bits_per_pixel != 32 || (fixed.line_length as usize) < visible_row_end {
            return Err(format!(
                "unsupported framebuffer format: {} bpp, {} bytes per line",
                variable.bits_per_pixel, fixed.line_length
            ));
        }
        for field in [variable.red, variable.green, variable.blue, variable.transp] {
            if field.length > 8 || field.offset.saturating_add(field.length) > 32 {
                return Err("unsupported framebuffer channel layout".to_owned());
            }
        }
        let visible_end_y = variable
            .yoffset
            .checked_add(variable.yres)
            .ok_or_else(|| "framebuffer y-offset overflow".to_owned())?;
        if visible_end_y > variable.yres_virtual {
            return Err("visible framebuffer page exceeds virtual height".to_owned());
        }
        let mapping_len = fixed.smem_len as usize;
        let minimum_memory = (fixed.line_length as usize)
            .checked_mul(visible_end_y as usize)
            .ok_or_else(|| "framebuffer memory size overflow".to_owned())?;
        if mapping_len < minimum_memory {
            return Err("framebuffer memory is smaller than the visible screen".to_owned());
        }
        let mapping = unsafe {
            libc::mmap(
                ptr::null_mut(),
                mapping_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if mapping == libc::MAP_FAILED {
            return Err(format!("cannot map framebuffer memory: {}", io_error()));
        }
        Ok(Self {
            _file: file,
            mapping: mapping.cast(),
            mapping_len,
            current_yoffset: variable.yoffset,
            variable,
            fixed,
            pan_failed: false,
        })
    }

    fn can_flip(&self) -> bool {
        let two_pages = self.variable.yres.saturating_mul(2);
        self.fixed.ypanstep > 0
            && self.variable.yres_virtual >= two_pages
            && (self.fixed.line_length as usize).saturating_mul(two_pages as usize)
                <= self.mapping_len
    }

    fn present(&mut self, canvas: &Canvas) -> Result<(), String> {
        let next_yoffset = if self.can_flip() {
            if self.current_yoffset == 0 {
                self.variable.yres
            } else {
                0
            }
        } else {
            self.current_yoffset
        };
        self.write_page(canvas, next_yoffset)?;

        if next_yoffset != self.current_yoffset {
            let mut variable = self.variable;
            variable.yoffset = next_yoffset;
            if unsafe {
                libc::ioctl(
                    self._file.as_raw_fd(),
                    FBIOPAN_DISPLAY as libc::c_int,
                    &mut variable as *mut FbVarScreenInfo,
                )
            } == 0
            {
                self.variable.yoffset = next_yoffset;
                self.current_yoffset = next_yoffset;
                return Ok(());
            }
            if !self.pan_failed {
                crate::shared::system::debug::log(format!(
                    "framebuffer page flip unavailable: {}",
                    io_error()
                ));
                self.pan_failed = true;
            }
            self.write_page(canvas, self.current_yoffset)?;
        }
        Ok(())
    }

    fn write_page(&self, canvas: &Canvas, yoffset: u32) -> Result<(), String> {
        let bytes_per_pixel = (self.variable.bits_per_pixel / 8) as usize;
        for y in 0..canvas.height {
            let row = (y + yoffset as usize).saturating_mul(self.fixed.line_length as usize);
            for x in 0..canvas.width {
                let offset =
                    row.saturating_add((x + self.variable.xoffset as usize) * bytes_per_pixel);
                if offset + 4 > self.mapping_len {
                    return Err("framebuffer row exceeds mapped memory".to_owned());
                }
                let source = (y * canvas.width + x) * 4;
                let pixel = pack_pixel(
                    &canvas.pixels[source..source + 4],
                    self.variable.red,
                    self.variable.green,
                    self.variable.blue,
                    self.variable.transp,
                );
                unsafe {
                    ptr::write_volatile(self.mapping.add(offset).cast::<u32>(), pixel);
                }
            }
        }
        Ok(())
    }
}

impl Drop for Framebuffer {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.mapping.cast(), self.mapping_len);
        }
    }
}

fn pack_pixel(
    rgba: &[u8],
    red: FbBitfield,
    green: FbBitfield,
    blue: FbBitfield,
    alpha: FbBitfield,
) -> u32 {
    let channel = |value: u8, field: FbBitfield| {
        if field.length == 0 {
            return 0;
        }
        let maximum = (1u64 << field.length) - 1;
        (((u64::from(value) * maximum + 127) / 255) as u32) << field.offset
    };
    channel(rgba[0], red)
        | channel(rgba[1], green)
        | channel(rgba[2], blue)
        | channel(rgba[3], alpha)
}

fn io_error() -> String {
    std::io::Error::last_os_error().to_string()
}

struct RenderContext {
    framebuffer: Option<Framebuffer>,
    canvas: Canvas,
    default_font: Option<Font>,
}

thread_local! {
    static CONTEXT: RefCell<Option<RenderContext>> = const { RefCell::new(None) };
}

pub fn initialize(device: impl AsRef<Path>) -> Result<(), String> {
    let framebuffer = Framebuffer::open(device.as_ref())?;
    let context = RenderContext {
        framebuffer: Some(framebuffer),
        canvas: Canvas::new(TARGET_WIDTH, TARGET_HEIGHT),
        default_font: None,
    };
    CONTEXT.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_some() {
            return Err("framebuffer renderer is already initialized".to_owned());
        }
        *slot = Some(context);
        Ok(())
    })
}

pub fn initialize_software() -> Result<(), String> {
    let context = RenderContext {
        framebuffer: None,
        canvas: Canvas::new(TARGET_WIDTH, TARGET_HEIGHT),
        default_font: None,
    };
    CONTEXT.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_some() {
            return Err("renderer is already initialized".to_owned());
        }
        *slot = Some(context);
        Ok(())
    })
}

pub fn canvas_rgba() -> Vec<u8> {
    with_context(|context| context.canvas.pixels.clone())
}

fn with_context<R>(operation: impl FnOnce(&mut RenderContext) -> R) -> R {
    CONTEXT.with(|slot| {
        let mut slot = slot.borrow_mut();
        operation(
            slot.as_mut()
                .expect("framebuffer renderer used before initialization"),
        )
    })
}

pub fn set_default_font(font: Font) {
    with_context(|context| context.default_font = Some(font));
}

pub fn clear_background(color: Color) {
    with_context(|context| context.canvas.clear(color));
}

pub fn present() -> Result<(), String> {
    with_context(|context| match context.framebuffer.as_mut() {
        Some(framebuffer) => framebuffer.present(&context.canvas),
        None => Ok(()),
    })
}

pub fn draw_rectangle(x: f32, y: f32, width: f32, height: f32, color: Color) {
    with_context(|context| context.canvas.draw_rectangle(x, y, width, height, color));
}

pub fn draw_rectangle_lines(x: f32, y: f32, width: f32, height: f32, thickness: f32, color: Color) {
    if !valid_rect(Rect::new(x, y, width, height)) || thickness <= 0.0 {
        return;
    }
    draw_rectangle(x, y, width, thickness, color);
    draw_rectangle(x, y + height - thickness, width, thickness, color);
    draw_rectangle(x, y + thickness, thickness, height - 2.0 * thickness, color);
    draw_rectangle(
        x + width - thickness,
        y + thickness,
        thickness,
        height - 2.0 * thickness,
        color,
    );
}

pub fn draw_circle(x: f32, y: f32, radius: f32, color: Color) {
    with_context(|context| context.canvas.draw_circle(x, y, radius, color));
}

pub fn draw_line(x1: f32, y1: f32, x2: f32, y2: f32, thickness: f32, color: Color) {
    with_context(|context| {
        context
            .canvas
            .draw_line(vec2(x1, y1), vec2(x2, y2), thickness, color)
    });
}

pub fn draw_triangle(a: Vec2, b: Vec2, c: Vec2, color: Color) {
    with_context(|context| context.canvas.draw_triangle(a, b, c, color));
}

pub fn draw_texture_ex(
    texture: &Texture2D,
    x: f32,
    y: f32,
    tint: Color,
    params: DrawTextureParams,
) {
    let size = params
        .dest_size
        .unwrap_or_else(|| vec2(texture.width(), texture.height()));
    with_context(|context| {
        context
            .canvas
            .draw_texture(texture, Rect::new(x, y, size.x, size.y), tint)
    });
}

pub fn draw_text(text: &str, x: f32, y: f32, font_size: f32, color: Color) {
    with_context(|context| {
        if let Some(font) = context.default_font.as_ref() {
            context.canvas.draw_text(text, x, y, font_size, color, font);
        }
    });
}

pub fn draw_text_ex(text: &str, x: f32, y: f32, params: TextParams<'_>) {
    with_context(|context| {
        if let Some(font) = params.font.or(context.default_font.as_ref()) {
            context
                .canvas
                .draw_text(text, x, y, f32::from(params.font_size), params.color, font);
        }
    });
}

pub fn measure_text(text: &str, font: Option<&Font>, font_size: u16, scale: f32) -> TextDimensions {
    let font_size = f32::from(font_size);
    if let Some(font) = font {
        return measure_with_font(text, font, font_size, scale);
    }
    with_context(|context| {
        context
            .default_font
            .as_ref()
            .map(|font| measure_with_font(text, font, font_size, scale))
            .unwrap_or(TextDimensions {
                width: 0.0,
                height: 0.0,
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canvas_clips_and_blends_transparent_pixels() {
        let mut canvas = Canvas::new(2, 2);
        canvas.clear(BLACK);
        canvas.blend_pixel(-1, 0, [255, 0, 0, 255]);
        canvas.blend_pixel(1, 1, [255, 0, 0, 128]);
        let untouched = 0;
        let blended = (canvas.width + 1) * 4;
        assert_eq!(&canvas.pixels[untouched..untouched + 4], &[0, 0, 0, 255]);
        assert_eq!(&canvas.pixels[blended..blended + 4], &[128, 0, 0, 255]);
    }

    #[test]
    fn pixel_channels_follow_framebuffer_offsets() {
        let pixel = pack_pixel(
            &[0x12, 0x34, 0x56, 0xff],
            FbBitfield {
                offset: 16,
                length: 8,
                msb_right: 0,
            },
            FbBitfield {
                offset: 8,
                length: 8,
                msb_right: 0,
            },
            FbBitfield {
                offset: 0,
                length: 8,
                msb_right: 0,
            },
            FbBitfield {
                offset: 24,
                length: 8,
                msb_right: 0,
            },
        );
        assert_eq!(pixel, 0xff12_3456);
    }

    #[test]
    fn texture_sampling_preserves_single_pixel_rgba() {
        let image = Image::solid(1, 1, Color::new(0.25, 0.5, 0.75, 1.0));
        assert_eq!(sample_bilinear(&image, 0.0, 0.0), [64, 128, 191, 255]);
    }

    #[test]
    fn text_metrics_use_embedded_font_data() {
        let font =
            load_ttf_font_from_bytes(include_bytes!("../../../../fonts/AdwaitaSans-Regular.ttf"))
                .expect("embedded font should load");
        let measured = measure_with_font("muOS", &font, 14.0, 1.0);
        assert!(measured.width > 0.0);
        assert!(measured.height > 0.0);
    }
}
