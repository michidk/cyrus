//! Lossless local pixel transport; material dimensions remain owned by Surface.
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Pixels {
    Raw(Vec<u8>),
    Png { png: Vec<u8> },
}

pub(super) fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    #[cfg(feature = "parsers")]
    if !bytes.is_empty() && bytes.len().is_multiple_of(4) && bytes.len() <= 4096 * 4096 * 4 {
        use image::ImageEncoder;
        let count = bytes.len() / 4;
        let width = if count.is_multiple_of(4096) { 4096 } else { 1 };
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                bytes,
                width,
                (count / width as usize) as u32,
                image::ExtendedColorType::Rgba8,
            )
            .map_err(serde::ser::Error::custom)?;
        return Pixels::Png { png }.serialize(serializer);
    }
    bytes.serialize(serializer)
}

pub(super) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
    match Pixels::deserialize(deserializer)? {
        Pixels::Raw(bytes) => Ok(bytes),
        Pixels::Png { png } => decode(&png).map_err(serde::de::Error::custom),
    }
}

#[cfg(feature = "parsers")]
fn decode(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use image::ImageDecoder;
    let decoder = image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes))
        .map_err(|error| error.to_string())?;
    if decoder.total_bytes() > 4096 * 4096 * 4 || decoder.color_type() != image::ColorType::Rgba8 {
        return Err("model pack: encoded pixels exceed RGBA8 decoding budget".into());
    }
    image::DynamicImage::from_decoder(decoder)
        .map(|image| image.into_rgba8().into_raw())
        .map_err(|error| error.to_string())
}

#[cfg(not(feature = "parsers"))]
fn decode(_: &[u8]) -> Result<Vec<u8>, String> {
    Err("model pack: PNG pixel transport requires the parsers feature".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize)]
    struct Fixture {
        #[serde(with = "super")]
        pixels: Vec<u8>,
    }

    #[test]
    fn legacy_pixels_remain_readable() {
        let decoded: Fixture = serde_json::from_str(r#"{"pixels":[1,2,3,4]}"#).unwrap();
        assert_eq!(decoded.pixels, [1, 2, 3, 4]);
    }

    #[cfg(feature = "parsers")]
    #[test]
    fn encoded_pixels_roundtrip_exactly_including_normal_alpha() {
        for pixels in [
            vec![],
            vec![128, 128, 255, 37],
            [128, 128, 255, 37].repeat(4096),
        ] {
            let encoded = serde_json::to_vec(&Fixture {
                pixels: pixels.clone(),
            })
            .unwrap();
            let decoded: Fixture = serde_json::from_slice(&encoded).unwrap();
            assert_eq!(pixels, decoded.pixels);
        }
        let decoded: Result<Fixture, _> = serde_json::from_str(r#"{"pixels":{"png":[1,2,3]}}"#);
        assert!(decoded.is_err());
    }
}
