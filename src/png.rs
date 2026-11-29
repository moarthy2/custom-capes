use std::fmt;
use std::io::Cursor;

pub const MAX_DOWNLOAD: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum PngError {
    TooLarge,
    Header,
    Dimensions,
    Decode(String),
    HashMismatch,
    Color,
}

impl fmt::Display for PngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge => f.write_str("PNG is too large"),
            Self::Header => f.write_str("invalid PNG header"),
            Self::Dimensions => f.write_str("PNG must be 64x32 or 128x64"),
            Self::Decode(error) => write!(f, "PNG decode failed: {error}"),
            Self::HashMismatch => f.write_str("PNG hash does not match"),
            Self::Color => f.write_str("unsupported PNG color type"),
        }
    }
}

pub fn header(bytes: &[u8]) -> Result<(u32, u32), PngError> {
    const SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if bytes.len() < 24 || bytes[..8] != SIGNATURE {
        return Err(PngError::Header);
    }
    if u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) != 13
        || &bytes[12..16] != b"IHDR"
    {
        return Err(PngError::Header);
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if width == 0 || height == 0 {
        return Err(PngError::Header);
    }
    Ok((width, height))
}

pub fn decode_cape(bytes: &[u8], hash16: &str) -> Result<Vec<u8>, PngError> {
    if bytes.len() > MAX_DOWNLOAD {
        return Err(PngError::TooLarge);
    }
    let (width, height) = header(bytes)?;
    if !((width == 64 && height == 32) || (width == 128 && height == 64)) {
        return Err(PngError::Dimensions);
    }
    if !crate::sha256::hash16(bytes).eq_ignore_ascii_case(hash16) {
        return Err(PngError::HashMismatch);
    }

    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|error| PngError::Decode(error.to_string()))?;
    let buffer_size = reader.output_buffer_size().ok_or(PngError::Header)?;
    let mut buffer = vec![0u8; buffer_size];
    let info = reader
        .next_frame(&mut buffer)
        .map_err(|error| PngError::Decode(error.to_string()))?;
    if info.width != width || info.height != height {
        return Err(PngError::Dimensions);
    }
    let data = &buffer[..info.buffer_size()];
    let rgba = to_rgba(data, info.color_type, width, height)?;

    let mut out = vec![0u8; 64 * 64 * 4];
    if width == 64 {
        out[..64 * 32 * 4].copy_from_slice(&rgba[..64 * 32 * 4]);
    } else {
        for y in 0..32 {
            for x in 0..64 {
                let source = ((y * 2) * 128 + x * 2) * 4;
                let target = (y * 64 + x) * 4;
                out[target..target + 4].copy_from_slice(&rgba[source..source + 4]);
            }
        }
    }
    Ok(out)
}

fn to_rgba(
    data: &[u8],
    color: png::ColorType,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, PngError> {
    let pixels = width as usize * height as usize;
    let mut out = Vec::with_capacity(pixels * 4);
    match color {
        png::ColorType::Rgba => {
            if data.len() < pixels * 4 {
                return Err(PngError::Decode("short RGBA buffer".into()));
            }
            out.extend_from_slice(&data[..pixels * 4]);
        }
        png::ColorType::Rgb => {
            if data.len() < pixels * 3 {
                return Err(PngError::Decode("short RGB buffer".into()));
            }
            for pixel in data[..pixels * 3].as_chunks::<3>().0 {
                out.extend_from_slice(&[pixel[0], pixel[1], pixel[2], 255]);
            }
        }
        png::ColorType::Grayscale => {
            if data.len() < pixels {
                return Err(PngError::Decode("short grayscale buffer".into()));
            }
            for value in &data[..pixels] {
                out.extend_from_slice(&[*value, *value, *value, 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            if data.len() < pixels * 2 {
                return Err(PngError::Decode("short grayscale alpha buffer".into()));
            }
            for pixel in data[..pixels * 2].as_chunks::<2>().0 {
                out.extend_from_slice(&[pixel[0], pixel[0], pixel[0], pixel[1]]);
            }
        }
        png::ColorType::Indexed => return Err(PngError::Color),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{MAX_DOWNLOAD, PngError, decode_cape, header};

    fn encode(width: u32, height: u32) -> Vec<u8> {
        let mut data = vec![0u8; width as usize * height as usize * 4];
        for y in 0..height as usize {
            for x in 0..width as usize {
                let i = (y * width as usize + x) * 4;
                data[i] = x as u8;
                data[i + 1] = y as u8;
                data[i + 2] = 7;
                data[i + 3] = 255;
            }
        }
        let mut bytes = Vec::new();
        {
            let mut encoder = ::png::Encoder::new(&mut bytes, width, height);
            encoder.set_color(::png::ColorType::Rgba);
            encoder.set_depth(::png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&data).unwrap();
        }
        bytes
    }

    #[test]
    fn accepts_both_cape_sizes() {
        for (width, height) in [(64, 32), (128, 64)] {
            let bytes = encode(width, height);
            let hash = crate::sha256::hash16(&bytes);
            let rgba = decode_cape(&bytes, &hash).unwrap();
            assert_eq!(rgba.len(), 64 * 64 * 4);
            assert_eq!(&rgba[..4], &[0, 0, 7, 255]);
            assert_eq!(&rgba[64 * 32 * 4..64 * 32 * 4 + 4], &[0, 0, 0, 0]);
        }
    }

    #[test]
    fn rejects_wrong_size_hash_and_data() {
        let bytes = encode(32, 32);
        let hash = crate::sha256::hash16(&bytes);
        assert_eq!(decode_cape(&bytes, &hash), Err(PngError::Dimensions));
        let bytes = encode(64, 32);
        assert_eq!(
            decode_cape(&bytes, "0000000000000000"),
            Err(PngError::HashMismatch)
        );
        assert_eq!(
            decode_cape(b"not a png", "0000000000000000"),
            Err(PngError::Header)
        );
        assert_eq!(
            decode_cape(&vec![0; MAX_DOWNLOAD + 1], "0000000000000000"),
            Err(PngError::TooLarge)
        );
    }

    #[test]
    fn reads_header() {
        let bytes = encode(128, 64);
        assert_eq!(header(&bytes), Ok((128, 64)));
    }
}
