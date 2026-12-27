/// Picture loader & C64 bitmap/charset converter (`LoadPicture`).
/// Uses the pure-Rust `image` crate so it works identically on native and WASM.
#[derive(Debug, Clone)]
pub struct PictureData {
    pub width: usize,
    pub height: usize,
    /// RGB pixels packed as `0x00RRGGBB` in row-major order.
    pub pixels: Vec<u32>,
    /// Optional explicit color palette mapping (e.g. `List().add($000000, $ffffff)`).
    pub palette: Vec<u32>,
}

/// Maximum decoded pixels allowed for `LoadPicture` (guards against decompression bombs).
const MAX_PICTURE_PIXELS: u64 = 16 * 1024 * 1024; // e.g. 4096x4096

impl PictureData {
    pub fn decode(bytes: &[u8], palette: Option<Vec<u32>>) -> Result<Self, String> {
        let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| format!("Failed to detect picture format: {e}"))?;
        let (w, h) = reader
            .into_dimensions()
            .map_err(|e| format!("Failed to read picture dimensions: {e}"))?;
        let total_px = (w as u64).saturating_mul(h as u64);
        if total_px > MAX_PICTURE_PIXELS {
            return Err(format!(
                "Picture dimensions ({w}x{h}) exceed safety limit of {MAX_PICTURE_PIXELS} pixels"
            ));
        }
        let img = image::load_from_memory(bytes)
            .map_err(|e| format!("Failed to decode picture: {e}"))?
            .to_rgb8();
        let width = img.width() as usize;
        let height = img.height() as usize;
        let mut pixels = Vec::with_capacity(width * height);
        for p in img.pixels() {
            let rgb = ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | (p[2] as u32);
            pixels.push(rgb);
        }
        let palette = match palette {
            Some(p) => p,
            _ => {
                // 5.25 reserves index zero for black, then takes the first three
                // distinct non-black colors in scan order.
                let mut pal = vec![0];
                for &rgb in &pixels {
                    if !pal.contains(&rgb) {
                        pal.push(rgb);
                        if pal.len() == 4 {
                            break;
                        }
                    }
                }
                pal
            }
        };
        Ok(Self {
            width,
            height,
            pixels,
            palette,
        })
    }

    pub fn get_pixel(&self, x: i64, y: i64) -> Result<u32, String> {
        if x < 0 || y < 0 || (x as usize) >= self.width || (y as usize) >= self.height {
            return Err(format!(
                "Pixel coordinates ({x}, {y}) out of bounds ({}x{})",
                self.width, self.height
            ));
        }
        Ok(self.pixels[(y as usize) * self.width + (x as usize)])
    }

    fn color_index(&self, rgb: u32) -> u8 {
        self.palette.iter().position(|&c| c == rgb).unwrap_or(0) as u8
    }

    /// The last byte can straddle the right edge. 5.25 maps the missing
    /// pixels through the palette as black, even with an explicit palette.
    fn packed_byte(&self, x: i64, y: i64, bits: usize) -> Result<u8, String> {
        if !(0..self.width.div_ceil(8) as i64).contains(&x) {
            return Err(format!("byte x coordinate out of range : {x}"));
        }
        if !(0..self.height as i64).contains(&y) {
            return Err(format!("y coordinate out of range : {y}"));
        }
        let start = y as usize * self.width;
        let row = &self.pixels[start..start + self.width];
        Ok((0..8).step_by(bits).fold(0, |byte, i| {
            let rgb = row.get(x as usize * 8 + i).copied().unwrap_or(0);
            (byte << bits) | (self.color_index(rgb) & ((1 << bits) - 1))
        }))
    }

    pub fn get_singlecolor_byte(&self, x_byte: i64, y_pixel: i64) -> Result<u8, String> {
        self.packed_byte(x_byte, y_pixel, 1)
    }

    pub fn get_multicolor_byte(&self, x_byte: i64, y_pixel: i64) -> Result<u8, String> {
        self.packed_byte(x_byte, y_pixel, 2)
    }
}
