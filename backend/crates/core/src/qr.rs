use std::fmt::Write as _;

use qrcode::{Color, EcLevel, QrCode};
use thiserror::Error;

pub const MIN_QR_SIZE: u32 = 128;
pub const MAX_QR_SIZE: u32 = 1024;
pub const DEFAULT_QR_SIZE: u32 = 256;

const QUIET_ZONE_MODULES: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QrFormat {
    Svg,
    Png,
}

impl QrFormat {
    pub fn parse(raw: &str) -> Result<Self, QrError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "svg" => Ok(Self::Svg),
            "png" => Ok(Self::Png),
            other => Err(QrError::InvalidFormat(other.to_string())),
        }
    }

    pub fn content_type(self) -> &'static str {
        match self {
            Self::Svg => "image/svg+xml",
            Self::Png => "image/png",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Svg => "svg",
            Self::Png => "png",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QrPattern {
    #[default]
    Square,
    Rounded,
    Dots,
}

impl QrPattern {
    pub fn parse(raw: &str) -> Result<Self, QrError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "square" => Ok(Self::Square),
            "rounded" => Ok(Self::Rounded),
            "dots" => Ok(Self::Dots),
            other => Err(QrError::InvalidPattern(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QrCorners {
    #[default]
    Square,
    Rounded,
}

impl QrCorners {
    pub fn parse(raw: &str) -> Result<Self, QrError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "square" => Ok(Self::Square),
            "rounded" => Ok(Self::Rounded),
            other => Err(QrError::InvalidCorners(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QrFrame {
    #[default]
    None,
    Border,
    ScanMe,
}

impl QrFrame {
    pub fn parse(raw: &str) -> Result<Self, QrError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" => Ok(Self::None),
            "border" => Ok(Self::Border),
            "scan_me" => Ok(Self::ScanMe),
            other => Err(QrError::InvalidFrame(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    pub fn parse_hex(raw: &str) -> Result<Self, QrError> {
        let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(QrError::InvalidColor(raw.to_string()));
        }
        let r = u8::from_str_radix(&hex[0..2], 16)
            .map_err(|_| QrError::InvalidColor(raw.to_string()))?;
        let g = u8::from_str_radix(&hex[2..4], 16)
            .map_err(|_| QrError::InvalidColor(raw.to_string()))?;
        let b = u8::from_str_radix(&hex[4..6], 16)
            .map_err(|_| QrError::InvalidColor(raw.to_string()))?;
        Ok(Self { r, g, b })
    }

    pub fn to_hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct QrStyle {
    pub color: RgbColor,
    pub pattern: QrPattern,
    pub corners: QrCorners,
    pub frame: QrFrame,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum QrError {
    #[error("unsupported QR format '{0}': expected 'svg' or 'png'")]
    InvalidFormat(String),
    #[error("QR size must be between {min} and {max} pixels")]
    InvalidSize { min: u32, max: u32 },
    #[error("unsupported QR pattern '{0}': expected 'square', 'rounded', or 'dots'")]
    InvalidPattern(String),
    #[error("unsupported QR corners '{0}': expected 'square' or 'rounded'")]
    InvalidCorners(String),
    #[error("unsupported QR frame '{0}': expected 'none', 'border', or 'scan_me'")]
    InvalidFrame(String),
    #[error("invalid QR color '{0}': expected 6-digit hex")]
    InvalidColor(String),
    #[error("failed to encode QR code: {0}")]
    EncodeFailed(String),
}

pub fn generate_qr(content: &str, format: QrFormat, size: u32) -> Result<Vec<u8>, QrError> {
    generate_qr_styled(content, format, size, QrStyle::default())
}

pub fn generate_qr_styled(
    content: &str,
    format: QrFormat,
    size: u32,
    style: QrStyle,
) -> Result<Vec<u8>, QrError> {
    if !(MIN_QR_SIZE..=MAX_QR_SIZE).contains(&size) {
        return Err(QrError::InvalidSize {
            min: MIN_QR_SIZE,
            max: MAX_QR_SIZE,
        });
    }

    let code = QrCode::with_error_correction_level(content.as_bytes(), EcLevel::M)
        .map_err(|err| QrError::EncodeFailed(err.to_string()))?;

    match format {
        QrFormat::Svg => Ok(render_svg(&code, size, style).into_bytes()),
        QrFormat::Png => render_png(&code, size, style),
    }
}

fn is_in_finder(mx: u32, my: u32, module_count: u32) -> bool {
    let top_left = mx < 7 && my < 7;
    let top_right = mx >= module_count.saturating_sub(7) && my < 7;
    let bottom_left = mx < 7 && my >= module_count.saturating_sub(7);
    top_left || top_right || bottom_left
}

fn render_svg(code: &QrCode, size: u32, style: QrStyle) -> String {
    let module_count = code.width() as u32;
    let total = module_count + QUIET_ZONE_MODULES * 2;
    let extra_h: f32 = match style.frame {
        QrFrame::None | QrFrame::Border => 0.0,
        QrFrame::ScanMe => 6.0,
    };
    let view_h = total as f32 + extra_h;
    let svg_h = ((size as f32) * (view_h / total as f32)).round() as u32;
    let fg = style.color.to_hex();

    let mut out = String::with_capacity((module_count * module_count * 16) as usize);
    let _ = write!(
        out,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {total} {view_h:.1}" width="{size}" height="{svg_h}" shape-rendering="geometricPrecision"><rect width="{total}" height="{view_h:.1}" fill="#ffffff"/>"##
    );

    // Draw the 3 finder eyes with the requested corner style.
    let finders = [
        (QUIET_ZONE_MODULES, QUIET_ZONE_MODULES),
        (
            QUIET_ZONE_MODULES + module_count.saturating_sub(7),
            QUIET_ZONE_MODULES,
        ),
        (
            QUIET_ZONE_MODULES,
            QUIET_ZONE_MODULES + module_count.saturating_sub(7),
        ),
    ];
    let (outer_rx, inner_rx) = match style.corners {
        QrCorners::Square => ("0", "0"),
        QrCorners::Rounded => ("1.6", "0.9"),
    };
    for (fx, fy) in finders {
        let _ = write!(
            out,
            r##"<rect x="{fx}" y="{fy}" width="7" height="7" rx="{outer_rx}" fill="{fg}"/><rect x="{ix}" y="{iy}" width="5" height="5" rx="{inner_rx}" fill="#ffffff"/><rect x="{cx}" y="{cy}" width="3" height="3" rx="{inner_rx}" fill="{fg}"/>"##,
            ix = fx + 1,
            iy = fy + 1,
            cx = fx + 2,
            cy = fy + 2
        );
    }

    // Draw non-finder data modules with the requested pattern.
    for my in 0..module_count {
        for mx in 0..module_count {
            if is_in_finder(mx, my, module_count) {
                continue;
            }
            if code[(mx as usize, my as usize)] != Color::Dark {
                continue;
            }
            let x = mx + QUIET_ZONE_MODULES;
            let y = my + QUIET_ZONE_MODULES;
            match style.pattern {
                QrPattern::Square => {
                    let _ = write!(
                        out,
                        r#"<rect x="{x}" y="{y}" width="1" height="1" fill="{fg}"/>"#
                    );
                }
                QrPattern::Rounded => {
                    let _ = write!(
                        out,
                        r#"<rect x="{x}.06" y="{y}.06" width="0.88" height="0.88" rx="0.28" fill="{fg}"/>"#
                    );
                }
                QrPattern::Dots => {
                    let _ = write!(
                        out,
                        r#"<circle cx="{x}.5" cy="{y}.5" r="0.42" fill="{fg}"/>"#
                    );
                }
            }
        }
    }

    let box_span = total as f32 - 2.4;
    let center_x = total as f32 / 2.0;
    match style.frame {
        QrFrame::None => {}
        QrFrame::Border => {
            let _ = write!(
                out,
                r#"<rect x="1.2" y="1.2" width="{box_span:.1}" height="{box_span:.1}" rx="1.6" fill="none" stroke="{fg}" stroke-width="0.9"/>"#
            );
        }
        QrFrame::ScanMe => {
            let text_y = total as f32 + 4.1;
            let _ = write!(
                out,
                r#"<rect x="1.2" y="1.2" width="{box_span:.1}" height="{box_span:.1}" rx="1.6" fill="none" stroke="{fg}" stroke-width="0.9"/><text x="{center_x:.1}" y="{text_y:.1}" text-anchor="middle" font-family="system-ui, sans-serif" font-size="3.6" font-weight="700" letter-spacing="0.35" fill="{fg}">SCAN ME</text>"#
            );
        }
    }

    out.push_str("</svg>");
    out
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        'S' => [
            0b01110, 0b10001, 0b10000, 0b01110, 0b00001, 0b10001, 0b01110,
        ],
        'C' => [
            0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110,
        ],
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        _ => [0; 7],
    }
}

fn set_pixel(pixels: &mut [u8], w: u32, h: u32, x: u32, y: u32, fg: RgbColor) {
    if x < w && y < h {
        let idx = ((y * w + x) * 3) as usize;
        pixels[idx] = fg.r;
        pixels[idx + 1] = fg.g;
        pixels[idx + 2] = fg.b;
    }
}

fn draw_border_rect(pixels: &mut [u8], w: u32, h: u32, margin: u32, thickness: u32, fg: RgbColor) {
    let right = w.saturating_sub(margin);
    let bottom = w.saturating_sub(margin);
    for t in 0..thickness {
        for x in margin..right {
            set_pixel(pixels, w, h, x, margin + t, fg);
            set_pixel(pixels, w, h, x, bottom.saturating_sub(1 + t), fg);
        }
        for y in margin..bottom {
            set_pixel(pixels, w, h, margin + t, y, fg);
            set_pixel(pixels, w, h, right.saturating_sub(1 + t), y, fg);
        }
    }
}

fn draw_scan_me_label(pixels: &mut [u8], w: u32, h: u32, top_y: u32, banner_h: u32, fg: RgbColor) {
    let text = "SCAN ME";
    let scale = (banner_h / 11).max(2);
    let char_w = 5 * scale;
    let gap = 2 * scale;
    let total_w = text.len() as u32 * char_w + (text.len() as u32 - 1) * gap;
    let start_x = w.saturating_sub(total_w) / 2;
    let start_y = top_y + banner_h.saturating_sub(7 * scale) / 2;

    for (i, ch) in text.chars().enumerate() {
        let rows = glyph_5x7(ch);
        let ox = start_x + i as u32 * (char_w + gap);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5u32 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    for sy in 0..scale {
                        for sx in 0..scale {
                            set_pixel(
                                pixels,
                                w,
                                h,
                                ox + rx * scale + sx,
                                start_y + ry as u32 * scale + sy,
                                fg,
                            );
                        }
                    }
                }
            }
        }
    }
}

fn render_png(code: &QrCode, target_size: u32, style: QrStyle) -> Result<Vec<u8>, QrError> {
    let module_count = code.width() as u32;
    let total_modules = module_count + QUIET_ZONE_MODULES * 2;
    let scale = (target_size / total_modules).max(1);
    let qr_px = total_modules * scale;
    let img_w = target_size.max(qr_px);
    let banner_h = match style.frame {
        QrFrame::None | QrFrame::Border => 0,
        QrFrame::ScanMe => (img_w / 5).max(28),
    };
    let img_h = img_w + banner_h;
    let pad = (img_w - qr_px) / 2;

    let mut pixels = vec![255u8; (img_w * img_h * 3) as usize];
    let fg = style.color;

    for my in 0..module_count {
        for mx in 0..module_count {
            if code[(mx as usize, my as usize)] != Color::Dark {
                continue;
            }
            let in_finder = is_in_finder(mx, my, module_count);
            let start_x = pad + (mx + QUIET_ZONE_MODULES) * scale;
            let start_y = pad + (my + QUIET_ZONE_MODULES) * scale;
            let center = (scale as f32 - 1.0) / 2.0;
            let dot_radius = (scale as f32) * 0.44;
            let round_inset = ((scale as f32) * 0.14).max(0.0);

            for dy in 0..scale {
                for dx in 0..scale {
                    let draw = if in_finder {
                        true
                    } else {
                        match style.pattern {
                            QrPattern::Square => true,
                            QrPattern::Dots => {
                                let fx = dx as f32 - center;
                                let fy = dy as f32 - center;
                                (fx * fx + fy * fy).sqrt() <= dot_radius
                            }
                            QrPattern::Rounded => {
                                let fx = dx as f32;
                                let fy = dy as f32;
                                let max = (scale - 1) as f32;
                                let corner = (fx < round_inset || fx > max - round_inset)
                                    && (fy < round_inset || fy > max - round_inset);
                                !corner
                            }
                        }
                    };
                    if draw {
                        set_pixel(&mut pixels, img_w, img_h, start_x + dx, start_y + dy, fg);
                    }
                }
            }
        }
    }

    let border_margin = (img_w / 28).max(4);
    let border_thickness = (img_w / 64).max(2);
    match style.frame {
        QrFrame::None => {}
        QrFrame::Border => {
            draw_border_rect(
                &mut pixels,
                img_w,
                img_h,
                border_margin,
                border_thickness,
                fg,
            );
        }
        QrFrame::ScanMe => {
            draw_border_rect(
                &mut pixels,
                img_w,
                img_h,
                border_margin,
                border_thickness,
                fg,
            );
            draw_scan_me_label(&mut pixels, img_w, img_h, img_w, banner_h, fg);
        }
    }

    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, img_w, img_h);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|err| QrError::EncodeFailed(err.to_string()))?;
        writer
            .write_image_data(&pixels)
            .map_err(|err| QrError::EncodeFailed(err.to_string()))?;
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_parser_accepts_svg_and_png_case_insensitively() {
        assert_eq!(QrFormat::parse("svg"), Ok(QrFormat::Svg));
        assert_eq!(QrFormat::parse("PNG"), Ok(QrFormat::Png));
        assert_eq!(QrFormat::parse("  Svg "), Ok(QrFormat::Svg));
        assert!(matches!(
            QrFormat::parse("jpeg"),
            Err(QrError::InvalidFormat(_))
        ));
    }

    #[test]
    fn parses_valid_hex_color_pattern_corners_and_frame() {
        assert_eq!(
            RgbColor::parse_hex("#e85d2a"),
            Ok(RgbColor {
                r: 0xe8,
                g: 0x5d,
                b: 0x2a
            })
        );
        assert_eq!(
            RgbColor::parse_hex("000000"),
            Ok(RgbColor { r: 0, g: 0, b: 0 })
        );
        assert!(matches!(
            RgbColor::parse_hex("xyz"),
            Err(QrError::InvalidColor(_))
        ));
        assert_eq!(QrPattern::parse("dots"), Ok(QrPattern::Dots));
        assert_eq!(QrCorners::parse("rounded"), Ok(QrCorners::Rounded));
        assert_eq!(QrFrame::parse("scan_me"), Ok(QrFrame::ScanMe));
        assert!(matches!(
            QrFrame::parse("invalid"),
            Err(QrError::InvalidFrame(_))
        ));
    }

    #[test]
    fn generates_valid_high_contrast_svg_and_styled_variants() {
        let bytes = generate_qr("http://localhost:80/demo-link", QrFormat::Svg, 256)
            .expect("SVG generation should succeed");
        let svg = String::from_utf8(bytes).expect("SVG should be valid UTF-8");
        assert!(svg.contains("<svg"));
        assert!(svg.contains("#000000"));
        assert!(svg.contains("#ffffff"));

        let styled = generate_qr_styled(
            "http://localhost:80/demo-link",
            QrFormat::Svg,
            256,
            QrStyle {
                color: RgbColor::parse_hex("e85d2a").unwrap(),
                pattern: QrPattern::Dots,
                corners: QrCorners::Rounded,
                frame: QrFrame::ScanMe,
            },
        )
        .expect("styled SVG generation should succeed");
        let styled_svg = String::from_utf8(styled).expect("styled SVG should be valid UTF-8");
        assert!(styled_svg.contains("#e85d2a"));
        assert!(styled_svg.contains("<circle"));
        assert!(styled_svg.contains("rx=\"1.6\""));
        assert!(styled_svg.contains("SCAN ME"));
    }

    #[test]
    fn generates_valid_png_with_expected_dimensions() {
        let bytes = generate_qr("http://localhost:80/demo-link", QrFormat::Png, 256)
            .expect("PNG generation should succeed");
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");

        let decoder = png::Decoder::new(bytes.as_slice());
        let reader = decoder.read_info().expect("PNG header should decode");
        assert_eq!(reader.info().width, 256);
        assert_eq!(reader.info().height, 256);
    }

    #[test]
    fn rejects_sizes_outside_allowed_bounds() {
        assert_eq!(
            generate_qr("https://example.com", QrFormat::Svg, MIN_QR_SIZE - 1),
            Err(QrError::InvalidSize {
                min: MIN_QR_SIZE,
                max: MAX_QR_SIZE,
            })
        );
        assert_eq!(
            generate_qr("https://example.com", QrFormat::Png, MAX_QR_SIZE + 1),
            Err(QrError::InvalidSize {
                min: MIN_QR_SIZE,
                max: MAX_QR_SIZE,
            })
        );
    }
}
