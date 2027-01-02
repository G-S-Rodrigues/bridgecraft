// JPEGs with pictures behind them, as cameras write them: listed in APP2 "MPF" (CIPA DC-007).
// Included by the tests of core and of the app.

/// A JPEG of one colour.
#[allow(dead_code)]
pub(crate) fn plain(w: u32, h: u32, [r, g, b]: [u8; 3]) -> Vec<u8> { encoded(&image::RgbImage::from_pixel(w, h, image::Rgb([r, g, b]))) }

#[allow(dead_code)]
pub(crate) fn encoded(img: &image::RgbImage) -> Vec<u8> {
    let mut b = vec![];
    img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut b, 100)).unwrap();
    b
}

/// The same with a segment right at its start.
#[allow(dead_code)]
pub(crate) fn with_segment(jpeg: &[u8], marker: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8, 0xFF, marker];
    out.extend((body.len() as u16 + 2).to_be_bytes());
    out.extend(body);
    out.extend(&jpeg[2..]);
    out
}

/// With an Exif part that says how to turn it and, as cameras set to Adobe RGB do, that it is Adobe RGB.
#[allow(dead_code)]
pub(crate) fn with_exif_saying(jpeg: &[u8], turn: u16, adobe: bool) -> Vec<u8> {
    let entry = |tag: u16, kind: u16, value: [u8; 4]| [&tag.to_le_bytes()[..], &kind.to_le_bytes(), &1u32.to_le_bytes(), &value].concat();
    let mut b = b"Exif\0\0II*\0\x08\0\0\0\x02\0".to_vec();
    b.extend(entry(0x0112, 3, (turn as u32).to_le_bytes()));
    b.extend(entry(0x8769, 4, 38u32.to_le_bytes()));
    b.extend([0; 4]);
    b.extend(1u16.to_le_bytes());
    b.extend(entry(0xA005, 4, 56u32.to_le_bytes()));
    b.extend([0; 4]);
    b.extend(1u16.to_le_bytes());
    let mut name = entry(0x0001, 2, *if adobe { b"R03\0" } else { b"R98\0" });
    name[4..8].copy_from_slice(&4u32.to_le_bytes());
    b.extend(name);
    b.extend([0; 4]);
    with_segment(jpeg, 0xE1, &b)
}

/// A JPEG with pictures behind it, each with its attribute (0x010002 is a large thumbnail). The list
/// stands where a camera has it, after APP0 and APP1. Also where the list's TIFF begins: its entries,
/// 16 bytes each, are 50 bytes on, and the first of them is the photo itself.
#[allow(dead_code)]
pub(crate) fn with_inside(photo: &[u8], inside: &[(u32, &[u8])]) -> (Vec<u8>, usize) {
    let mut at = 2;
    while photo[at] == 0xFF && matches!(photo[at + 1], 0xE0 | 0xE1) { at += 2 + u16::from_be_bytes([photo[at + 2], photo[at + 3]]) as usize }
    let count = inside.len() + 1;
    let tiff_len = 50 + 16 * count;
    let (tiff_at, whole) = (at + 8, photo.len() + 8 + tiff_len);
    let mut tiff = b"II*\0\x08\0\0\0\x03\0".to_vec();
    for (tag, kind, n, value) in [(0xB000u16, 7u16, 4u32, *b"0100"), (0xB001, 4, 1, (count as u32).to_le_bytes()), (0xB002, 7, 16 * count as u32, 50u32.to_le_bytes())] {
        tiff.extend([&tag.to_le_bytes()[..], &kind.to_le_bytes(), &n.to_le_bytes(), &value].concat());
    }
    tiff.extend([0; 4]);
    let mut put = |attribute: u32, len: usize, offset: usize| tiff.extend([attribute, len as u32, offset as u32, 0].map(u32::to_le_bytes).concat());
    put(0x2003_0000, whole, 0);
    let mut start = whole;
    for (attribute, picture) in inside {
        put(*attribute, picture.len(), start - tiff_at);
        start += picture.len();
    }
    let mut segment = vec![0xFF, 0xE2];
    segment.extend((tiff_len as u16 + 6).to_be_bytes());
    segment.extend(b"MPF\0");
    segment.extend(tiff);
    let mut out = [&photo[..at], &segment, &photo[at..]].concat();
    for (_, picture) in inside { out.extend(*picture) }
    (out, tiff_at)
}
