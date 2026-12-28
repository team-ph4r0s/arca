//! The sterile copy of a picture file (`sanitize_picture`): a plain PNG written from the pixels.

use arca_image::{ImageFormat, Limits, flag};
use arca_xray::sanitize::ActionKind;

use super::{PictureError, sanitize_picture};

fn fixture(name: &str) -> Vec<u8> {
    let p = format!("{}/../arca-image/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&p).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32(kind, data).to_be_bytes());
}

fn crc32(kind: &[u8; 4], data: &[u8]) -> u32 {
    // Bitwise CRC-32 (the test needs no speed).
    let mut crc = 0xFFFF_FFFFu32;
    for &b in kind.iter().chain(data) {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

/// A little-endian TIFF block with a maker name, a serial number, an orientation and a GPS
/// position (10° N, 20.5° E).
fn exif_block() -> Vec<u8> {
    let mut t = b"II*\0".to_vec();
    t.extend_from_slice(&8u32.to_le_bytes());
    let entry = |t: &mut Vec<u8>, tag: u16, typ: u16, count: u32, value: [u8; 4]| {
        t.extend_from_slice(&tag.to_le_bytes());
        t.extend_from_slice(&typ.to_le_bytes());
        t.extend_from_slice(&count.to_le_bytes());
        t.extend_from_slice(&value);
    };
    // IFD0 at 8: Make, Orientation, GPS pointer. 2 + 3 × 12 + 4 = 42 bytes, so the data follows
    // at 50: the Make string (10 bytes), then the GPS IFD at 60.
    t.extend_from_slice(&3u16.to_le_bytes());
    entry(&mut t, 0x010F, 2, 10, 50u32.to_le_bytes());
    entry(&mut t, 0x0112, 3, 1, [6, 0, 0, 0]);
    entry(&mut t, 0x8825, 4, 1, 60u32.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(t.len(), 50);
    t.extend_from_slice(b"Acme Cam!\0");
    // GPS IFD at 60: 2 + 4 × 12 + 4 = 54 bytes; the rationals follow at 114 and 138.
    assert_eq!(t.len(), 60);
    t.extend_from_slice(&4u16.to_le_bytes());
    entry(&mut t, 1, 2, 2, *b"N\0\0\0");
    entry(&mut t, 2, 5, 3, 114u32.to_le_bytes());
    entry(&mut t, 3, 2, 2, *b"E\0\0\0");
    entry(&mut t, 4, 5, 3, 138u32.to_le_bytes());
    t.extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(t.len(), 114);
    for (a, b) in [(10u32, 1u32), (0, 1), (0, 1), (20, 1), (30, 1), (0, 1)] {
        t.extend_from_slice(&a.to_le_bytes());
        t.extend_from_slice(&b.to_le_bytes());
    }
    t
}

/// A JPEG with EXIF (position, camera, orientation 6), a comment and a payload after the end.
fn jpeg_with_everything() -> Vec<u8> {
    let base = fixture("img-444.jpg");
    let mut app1 = b"Exif\0\0".to_vec();
    app1.extend_from_slice(&exif_block());
    let mut data = vec![0xFF, 0xD8, 0xFF, 0xE1];
    data.extend_from_slice(&u16::try_from(app1.len() + 2).unwrap().to_be_bytes());
    data.extend_from_slice(&app1);
    let comment = b"drafted by Alice for the secret project";
    data.extend_from_slice(&[0xFF, 0xFE]);
    data.extend_from_slice(&u16::try_from(comment.len() + 2).unwrap().to_be_bytes());
    data.extend_from_slice(comment);
    data.extend_from_slice(&base[2..]);
    data.extend_from_slice(b"PK\x03\x04 hidden payload");
    data
}

fn targets(actions: &[arca_xray::sanitize::SanitizeAction], kind: ActionKind) -> Vec<&str> {
    actions.iter().filter(|a| a.kind == kind).map(|a| a.target.as_str()).collect()
}

fn same_pixels(a: &arca_image::Image, b: &arca_image::Image) -> bool {
    a.width == b.width && a.height == b.height && a.rgba == b.rgba
}

#[test]
fn a_photo_with_everything_in_it_becomes_a_clean_png() {
    let original = jpeg_with_everything();
    let (png, actions) = sanitize_picture(&original, false).unwrap();
    // A new PNG, with the same pixels (turned upright by the orientation).
    assert_eq!(arca_image::sniff(&png), Some(ImageFormat::Png));
    let before = arca_image::decode(&original, &Limits::default()).unwrap();
    assert!(before.facts.has(flag::ORIENTED));
    let after = arca_image::decode(&png, &Limits::default()).unwrap();
    assert!(same_pixels(&before, &after));
    assert_eq!((after.width, after.height), (37, 61));
    // Nothing of the original is left in it.
    let facts = arca_image::inspect(&png, &Limits::default()).unwrap();
    assert_eq!((facts.exif.is_none(), facts.trailing, facts.metadata_bytes), (true, 0, 0));
    for secret in [&b"Acme"[..], b"Alice", b"hidden payload", b"Exif", b"PK\x03\x04"] {
        assert!(!png.windows(secret.len()).any(|w| w == secret), "{secret:?}");
    }
    // The copy says what it left out.
    let converted = targets(&actions, ActionKind::ConvertedContentType);
    assert!(converted.iter().any(|t| t.starts_with("JPEG → PNG")), "{converted:?}");
    let stripped = targets(&actions, ActionKind::StrippedMetadata);
    assert!(
        stripped.iter().any(|t| t.starts_with("EXIF")
            && t.contains("GPS position")
            && t.contains("camera make and model")),
        "{stripped:?}"
    );
    assert!(stripped.contains(&"comment"), "{stripped:?}");
    assert!(stripped.iter().any(|t| t.starts_with("orientation")), "{stripped:?}");
    let removed = targets(&actions, ActionKind::RemovedElement);
    assert!(removed.iter().any(|t| t.contains("19 bytes after the end")), "{removed:?}");
}

#[test]
fn a_png_with_text_and_trailing_data_is_written_anew() {
    let mut png = fixture("img-420.ref.png");
    // Text chunks go before IEND, the payload after it.
    let iend = png.len() - 12;
    let mut with_text = png[..iend].to_vec();
    chunk(&mut with_text, b"tEXt", b"Author\0Mallory");
    chunk(&mut with_text, b"tEXt", b"Comment\0meet at the usual place");
    with_text.extend_from_slice(&png[iend..]);
    with_text.extend_from_slice(b"MZ\x90\0 not a program");
    png = with_text;
    let (copy, actions) = sanitize_picture(&png, false).unwrap();
    let before = arca_image::decode(&png, &Limits::default()).unwrap();
    let after = arca_image::decode(&copy, &Limits::default()).unwrap();
    assert!(same_pixels(&before, &after));
    for secret in [&b"Mallory"[..], b"usual place", b"MZ\x90"] {
        assert!(!copy.windows(secret.len()).any(|w| w == secret), "{secret:?}");
    }
    assert!(targets(&actions, ActionKind::StrippedMetadata).contains(&"text chunks"));
    assert!(
        targets(&actions, ActionKind::RemovedElement).iter().any(|t| t.contains("after the end"))
    );
}

#[test]
fn every_fixture_picture_comes_back_with_the_same_pixels() {
    for name in [
        "img-420.jpg",
        "img-411-prog.jpg",
        "img-444-rst.jpg",
        "img-gray.jpg",
        "img-cmyk.jpg",
        "img-ycck.jpg",
        "img-java-prog.jpg",
        "img-420.ref.png",
        "img-gray.ref.png",
    ] {
        let original = fixture(name);
        let (copy, actions) = sanitize_picture(&original, false).unwrap();
        let before = arca_image::decode(&original, &Limits::default()).unwrap();
        let after = arca_image::decode(&copy, &Limits::default()).unwrap();
        assert!(same_pixels(&before, &after), "{name}");
        assert!(!actions.is_empty(), "{name}: the copy always says what it is");
        // Writing the copy again changes nothing: it is already what the sandbox would write.
        let (again, _) = sanitize_picture(&copy, false).unwrap();
        assert!(again == copy, "{name}: the copy is stable");
    }
}

#[test]
fn a_picture_beyond_the_size_of_a_copy_is_reduced_and_says_so() {
    // 61 × 37 = 2 257 pixels: with room for 1 000, a factor of two (31 × 19) is the first fit.
    let side = super::copy_side_for(61, 37, 1_000);
    assert_eq!(side, 31);
    let original = fixture("img-420.ref.png");
    let (copy, actions) = super::sanitize_picture_within(&original, 1_000).unwrap();
    let after = arca_image::decode(&copy, &Limits::default()).unwrap();
    assert_eq!((after.width, after.height), (31, 19));
    let removed = targets(&actions, ActionKind::RemovedElement);
    assert!(removed.iter().any(|t| t.contains("reduced from 61×37 to 31×19")), "{removed:?}");
    // Room enough: nothing is reduced.
    assert_eq!(super::copy_side_for(61, 37, 1 << 40), 61);
    assert_eq!(super::copy_side_for(4000, 3000, super::COPY_MAX_PIXELS_FULL), 4000);
    assert!(super::copy_side_for(8000, 6000, super::COPY_MAX_PIXELS_FULL) <= 4000);
    assert!(super::copy_side_for(30_000, 30_000, super::COPY_MAX_PIXELS_FULL) <= 4_000);
    // By default a 12-megapixel photograph is halved (3 megapixels), an 8000 × 6000 one quartered.
    assert_eq!(super::copy_side_for(4000, 3000, super::COPY_MAX_PIXELS), 2000);
    assert_eq!(super::copy_side_for(8000, 6000, super::COPY_MAX_PIXELS), 2000);
    let original = fixture("img-420.jpg");
    assert!(
        sanitize_picture(&original, true).unwrap().0
            == sanitize_picture(&original, false).unwrap().0
    );
}

#[test]
fn what_is_not_a_picture_is_refused() {
    for (data, wanted) in
        [(&b"just some text"[..], "not a picture"), (&b"\0\0\0\x18ftypavif\0\0\0\0"[..], "AVIF")]
    {
        match sanitize_picture(data, false) {
            Err(PictureError::Unsupported(m)) => assert!(m.contains(wanted), "{m}"),
            other => panic!("{other:?}"),
        }
    }
    // A picture cut off in the middle: what could be read is kept, the rest is blank, and the
    // copy says so.
    let jpeg = fixture("img-java-base.jpg");
    let cut = &jpeg[..jpeg.len() * 6 / 10];
    let (copy, actions) = sanitize_picture(cut, false).unwrap();
    assert_eq!(arca_image::sniff(&copy), Some(ImageFormat::Png));
    assert!(targets(&actions, ActionKind::RemovedElement).iter().any(|t| t.contains("damaged")));
}

// ---------------------------------------------------------------------------------------------
// OLE2 legacy embedded picture extraction tests
// ---------------------------------------------------------------------------------------------

mod ole_tests {
    use arca_container::cfb::writer::CfbBuilder;
    use arca_image::{ImageFormat, Limits};

    use super::{fixture, same_pixels};
    use crate::PreviewPolicy;
    use crate::picture::ole_blips::{
        OlePicture, decode_blip_payload, dib_to_bmp, extract_escher_blip_by_id, find_doc_blip,
        reassemble_biff_drawing_group,
    };
    use crate::picture::{PictureError, picture};

    fn escher_rec(ver: u8, inst: u16, rec_type: u16, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + body.len());
        let ver_inst = (inst << 4) | u16::from(ver & 0x0F);
        out.extend_from_slice(&ver_inst.to_le_bytes());
        out.extend_from_slice(&rec_type.to_le_bytes());
        out.extend_from_slice(&u32::try_from(body.len()).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    fn blip_rec(rec_type: u16, inst: u16, two_uids: bool, payload: &[u8]) -> Vec<u8> {
        let uid_len = if two_uids { 32 } else { 16 };
        let mut body = vec![0xAA; uid_len];
        body.push(0xFF); // tag byte
        body.extend_from_slice(payload);
        escher_rec(0, inst, rec_type, &body)
    }

    fn fbse_rec(name_bytes: &[u8], size_override: Option<u32>, embedded: &[u8]) -> Vec<u8> {
        let mut body = vec![0u8; 36];
        let size = size_override.unwrap_or_else(|| u32::try_from(embedded.len()).unwrap_or(0));
        body[20..24].copy_from_slice(&size.to_le_bytes());
        body[33] = u8::try_from(name_bytes.len()).unwrap_or(0);
        body.extend_from_slice(name_bytes);
        body.extend_from_slice(embedded);
        escher_rec(0x2, 0x005, 0xF007, &body)
    }

    fn biff_rec(id: u16, body: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(4 + body.len());
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&u16::try_from(body.len()).unwrap_or(0).to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    /// Minimal valid 2×2 24-bit bottom-up Windows DIB (no 14-byte BMP file header).
    fn sample_dib_2x2() -> Vec<u8> {
        let mut dib = Vec::with_capacity(56);
        dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
        dib.extend_from_slice(&2i32.to_le_bytes()); // biWidth
        dib.extend_from_slice(&2i32.to_le_bytes()); // biHeight (bottom-up)
        dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
        dib.extend_from_slice(&24u16.to_le_bytes()); // biBitCount
        dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
        dib.extend_from_slice(&16u32.to_le_bytes()); // biSizeImage (2 rows * 8 bytes)
        dib.extend_from_slice(&[0u8; 16]); // pels/m + clrUsed + clrImportant
        // Bottom row: red, green + 2 pad bytes.
        dib.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
        // Top row: blue, white + 2 pad bytes.
        dib.extend_from_slice(&[255, 0, 0, 255, 255, 255, 0, 0]);
        dib
    }

    #[test]
    fn escher_blip_headers_png_jpeg_dib_and_uid_variants() {
        let png = fixture("img-420.ref.png");
        let jpeg = fixture("img-444.jpg");
        let dib = sample_dib_2x2();

        let mut stream = Vec::new();
        // #1: EMF metafile (1-UID) -> counted, reported unsupported.
        stream.extend(blip_rec(0xF01A, 0x3D4, false, &[1, 2, 3, 4]));
        // #2: PNG 1-UID (0x6E0)
        stream.extend(blip_rec(0xF01E, 0x6E0, false, &png));
        // #3: PNG 2-UID (0x6E1)
        stream.extend(blip_rec(0xF01E, 0x6E1, true, &png));
        // #4: JPEG 1-UID (0x46A)
        stream.extend(blip_rec(0xF01D, 0x46A, false, &jpeg));
        // #5: JPEG 2-UID (0x46B)
        stream.extend(blip_rec(0xF01D, 0x46B, true, &jpeg));
        // #6: JPEG2 2-UID (0x6E3)
        stream.extend(blip_rec(0xF02A, 0x6E3, true, &jpeg));
        // #7: DIB 1-UID (0x7A8)
        stream.extend(blip_rec(0xF01F, 0x7A8, false, &dib));
        // #8: DIB 2-UID (0x7A9)
        stream.extend(blip_rec(0xF01F, 0x7A9, true, &dib));
        // #9: TIFF 2-UID (0x6E5) — header round-trip only.
        stream.extend(blip_rec(0xF029, 0x6E5, true, b"II*\0"));

        assert_eq!(extract_escher_blip_by_id(&stream, 0), Err(PictureError::Missing));
        assert!(matches!(
            extract_escher_blip_by_id(&stream, 1),
            Ok(OlePicture::UnsupportedMetafile(_))
        ));
        assert_eq!(extract_escher_blip_by_id(&stream, 2), Ok(OlePicture::Raster(png.clone())));
        assert_eq!(extract_escher_blip_by_id(&stream, 3), Ok(OlePicture::Raster(png)));
        assert_eq!(extract_escher_blip_by_id(&stream, 4), Ok(OlePicture::Raster(jpeg.clone())));
        assert_eq!(extract_escher_blip_by_id(&stream, 5), Ok(OlePicture::Raster(jpeg.clone())));
        assert_eq!(extract_escher_blip_by_id(&stream, 6), Ok(OlePicture::Raster(jpeg)));

        let expected_bmp = dib_to_bmp(&dib).unwrap();
        assert_eq!(
            extract_escher_blip_by_id(&stream, 7),
            Ok(OlePicture::Raster(expected_bmp.clone()))
        );
        assert_eq!(
            extract_escher_blip_by_id(&stream, 8),
            Ok(OlePicture::Raster(expected_bmp.clone()))
        );
        assert_eq!(
            extract_escher_blip_by_id(&stream, 9),
            Ok(OlePicture::Raster(b"II*\0".to_vec()))
        );
        assert_eq!(extract_escher_blip_by_id(&stream, 10), Err(PictureError::Missing));

        // Verify the synthesized BMP decodes cleanly via arca-image.
        let decoded = arca_image::decode(&expected_bmp, &Limits::default()).unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 2));
        assert_eq!(arca_image::sniff(&expected_bmp), Some(ImageFormat::Bmp));
        assert_eq!(&decoded.rgba[0..4], &[0, 0, 255, 255]); // top-left blue
        assert_eq!(&decoded.rgba[8..12], &[255, 0, 0, 255]); // bottom-left red
    }

    #[test]
    fn escher_truncated_and_oversized_bounds_fail_safely() {
        // Truncated record header (< 8 bytes).
        assert_eq!(extract_escher_blip_by_id(&[0xE0, 0x6E, 0x1E], 1), Err(PictureError::Missing));

        // Declared length exceeds buffer.
        let mut bad_len = vec![0x00, 0x6E, 0x1E, 0xF0];
        bad_len.extend_from_slice(&100u32.to_le_bytes());
        bad_len.extend_from_slice(&[0u8; 8]);
        assert_eq!(extract_escher_blip_by_id(&bad_len, 1), Err(PictureError::Missing));

        // Maximum u32 record length does not overflow.
        let mut max_len = vec![0x00, 0x6E, 0x1E, 0xF0];
        max_len.extend_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(extract_escher_blip_by_id(&max_len, 1), Err(PictureError::Missing));

        // Truncated raster BLIP payload (shorter than 16-byte UID + 1-byte tag).
        assert!(matches!(
            decode_blip_payload(0xF01E, 0x6E0, &[0u8; 17]),
            Err(PictureError::Malformed(_))
        ));
        assert!(matches!(
            decode_blip_payload(0xF01E, 0x6E1, &[0u8; 32]),
            Err(PictureError::Malformed(_))
        ));

        // Invalid DIB header fails cleanly.
        assert!(dib_to_bmp(&[99, 0, 0, 0]).is_none());
        assert!(dib_to_bmp(&[40, 0, 0, 0]).is_none());

        // Deeply nested containers beyond MAX_ESCHER_DEPTH stop without recursing forever.
        let png = fixture("img-420.ref.png");
        let mut nested = blip_rec(0xF01E, 0x6E0, false, &png);
        for _ in 0..24 {
            nested = escher_rec(0xF, 0, 0xF004, &nested);
        }
        assert_eq!(extract_escher_blip_by_id(&nested, 1), Err(PictureError::Missing));

        // FBSE with size == 0 is skipped; FBSE with cbName + embedded BLIP is extracted.
        let empty_fbse = fbse_rec(b"ab", Some(0), &blip_rec(0xF01E, 0x6E0, false, &png));
        assert_eq!(extract_escher_blip_by_id(&empty_fbse, 1), Err(PictureError::Missing));
        let named_fbse = fbse_rec(b"a\0b\0", None, &blip_rec(0xF01E, 0x6E0, false, &png));
        let bstore = escher_rec(0xF, 1, 0xF001, &[empty_fbse, named_fbse].concat());
        assert_eq!(extract_escher_blip_by_id(&bstore, 1), Ok(OlePicture::Raster(png)));
    }

    #[test]
    fn doc_stream_order_and_table_fallback() {
        let png = fixture("img-420.ref.png");
        let jpeg = fixture("img-444.jpg");
        let policy = PreviewPolicy::default();

        // Data stream with non-Escher PICF-like padding between BLIPs.
        let mut data_stream = vec![0x44u8; 68];
        data_stream.extend(blip_rec(0xF01E, 0x6E0, false, &png));
        data_stream.extend(vec![0x55u8; 32]);
        data_stream.extend(blip_rec(0xF01D, 0x46B, true, &jpeg));

        let (count, first) = find_doc_blip(&data_stream, 1);
        assert_eq!(count, 1);
        assert_eq!(first, Ok(OlePicture::Raster(png.clone())));

        let mut b = CfbBuilder::new();
        b.add_stream("WordDocument", vec![0xEC, 0xA5]).unwrap();
        b.add_stream("Data", data_stream).unwrap();
        let doc = b.finish().unwrap();

        let p1 = picture(&doc, 1, &policy).unwrap();
        let p2 = picture(&doc, 2, &policy).unwrap();
        assert!(same_pixels(&p1, &arca_image::decode(&png, &Limits::default()).unwrap()));
        assert!(same_pixels(&p2, &arca_image::decode(&jpeg, &Limits::default()).unwrap()));
        assert_eq!(picture(&doc, 0, &policy), Err(PictureError::Missing));
        assert_eq!(picture(&doc, 3, &policy), Err(PictureError::Missing));

        // Empty Data stream falls back to 1Table.
        let mut b = CfbBuilder::new();
        b.add_stream("WordDocument", vec![0xEC, 0xA5]).unwrap();
        b.add_stream("Data", vec![0u8; 64]).unwrap();
        b.add_stream("1Table", blip_rec(0xF01E, 0x6E0, false, &png)).unwrap();
        let doc_t1 = b.finish().unwrap();
        let decoded_t1 = picture(&doc_t1, 1, &policy).unwrap();
        assert!(same_pixels(&decoded_t1, &arca_image::decode(&png, &Limits::default()).unwrap()));

        // Missing Data and 1Table falls back to 0Table.
        let mut b = CfbBuilder::new();
        b.add_stream("WordDocument", vec![0xEC, 0xA5]).unwrap();
        b.add_stream("0Table", blip_rec(0xF01D, 0x46A, false, &jpeg)).unwrap();
        let doc_t0 = b.finish().unwrap();
        let decoded_t0 = picture(&doc_t0, 1, &policy).unwrap();
        assert!(same_pixels(&decoded_t0, &arca_image::decode(&jpeg, &Limits::default()).unwrap()));
    }

    #[test]
    fn xls_biff8_mso_drawing_group_continue_reassembly() {
        let png = fixture("img-420.ref.png");
        let policy = PreviewPolicy::default();

        let blip = blip_rec(0xF01E, 0x6E0, false, &png);
        let fbse = fbse_rec(b"i\0m\0", None, &blip);
        let bstore = escher_rec(0xF, 1, 0xF001, &fbse);
        let dgg = escher_rec(0xF, 0, 0xF000, &bstore);

        // Split dgg across MsoDrawingGroup (0x00EB) + two CONTINUE (0x003C) records.
        let split1 = dgg.len() / 3;
        let split2 = (dgg.len() * 2) / 3;
        let mut wb = Vec::new();
        wb.extend(biff_rec(0x00FC, b"sst-bytes"));
        wb.extend(biff_rec(0x003C, b"ignored-sst-continue"));
        wb.extend(biff_rec(0x00EB, &dgg[..split1]));
        wb.extend(biff_rec(0x003C, &dgg[split1..split2]));
        wb.extend(biff_rec(0x003C, &dgg[split2..]));
        wb.extend(biff_rec(0x000A, &[])); // EOF
        wb.extend(biff_rec(0x003C, b"ignored-after-eof"));

        assert_eq!(reassemble_biff_drawing_group(&wb), dgg);

        let mut b = CfbBuilder::new();
        b.add_stream("Workbook", wb.clone()).unwrap();
        let xls = b.finish().unwrap();
        let decoded = picture(&xls, 1, &policy).unwrap();
        assert!(same_pixels(&decoded, &arca_image::decode(&png, &Limits::default()).unwrap()));
        assert_eq!(picture(&xls, 0, &policy), Err(PictureError::Missing));
        assert_eq!(picture(&xls, 2, &policy), Err(PictureError::Missing));

        // Legacy `Book` stream name fallback works too.
        let mut b_book = CfbBuilder::new();
        b_book.add_stream("Book", wb).unwrap();
        let xls_book = b_book.finish().unwrap();
        let decoded_book = picture(&xls_book, 1, &policy).unwrap();
        assert!(same_pixels(&decoded_book, &arca_image::decode(&png, &Limits::default()).unwrap()));
    }

    #[test]
    fn ppt_pictures_stream_sequential_order() {
        let png = fixture("img-420.ref.png");
        let jpeg = fixture("img-444.jpg");
        let dib = sample_dib_2x2();
        let policy = PreviewPolicy::default();

        let mut pictures = Vec::new();
        pictures.extend(blip_rec(0xF01A, 0x3D4, false, &[0u8; 34])); // #1 EMF
        pictures.extend(blip_rec(0xF01E, 0x6E0, false, &png)); // #2 PNG 1-UID
        pictures.extend(blip_rec(0xF02A, 0x6E3, true, &jpeg)); // #3 JPEG2 2-UID
        pictures.extend(blip_rec(0xF01F, 0x7A9, true, &dib)); // #4 DIB 2-UID

        let mut b = CfbBuilder::new();
        b.add_stream("PowerPoint Document", vec![0u8; 16]).unwrap();
        b.add_stream("Pictures", pictures).unwrap();
        let ppt = b.finish().unwrap();

        assert_eq!(picture(&ppt, 0, &policy), Err(PictureError::Missing));
        assert!(matches!(picture(&ppt, 1, &policy), Err(PictureError::Unsupported(_))));
        assert!(same_pixels(
            &picture(&ppt, 2, &policy).unwrap(),
            &arca_image::decode(&png, &Limits::default()).unwrap()
        ));
        assert!(same_pixels(
            &picture(&ppt, 3, &policy).unwrap(),
            &arca_image::decode(&jpeg, &Limits::default()).unwrap()
        ));
        let p4 = picture(&ppt, 4, &policy).unwrap();
        assert_eq!((p4.width, p4.height), (2, 2));
        assert_eq!(picture(&ppt, 5, &policy), Err(PictureError::Missing));
    }

    #[test]
    fn msg_image_attachments_sorted_by_storage_name() {
        let png = fixture("img-420.ref.png");
        let jpeg = fixture("img-444.jpg");
        let ico = vec![0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 16, 16, 0, 0, 1, 0, 32, 0];
        let policy = PreviewPolicy::default();

        // Add attachments out of sorted storage-name order.
        let mut b = CfbBuilder::new();
        b.add_stream("__substg1.0_0037001F", b"H\0i\0\0\0".to_vec()).unwrap();
        b.add_stream("__attach_version1.0_#00000003/__substg1.0_37010102", jpeg.clone()).unwrap();
        b.add_stream(
            "__attach_version1.0_#00000001/__substg1.0_37010102",
            b"plain text note".to_vec(),
        )
        .unwrap();
        b.add_stream("__attach_version1.0_#00000004/__substg1.0_37010102", ico).unwrap();
        b.add_stream("__attach_version1.0_#00000002/__substg1.0_37010102", png.clone()).unwrap();
        let msg = b.finish().unwrap();

        assert_eq!(picture(&msg, 0, &policy), Err(PictureError::Missing));
        // #00000001 is non-image text (skipped).
        // #00000002 is PNG -> id 1.
        assert!(same_pixels(
            &picture(&msg, 1, &policy).unwrap(),
            &arca_image::decode(&png, &Limits::default()).unwrap()
        ));
        // #00000003 is JPEG -> id 2.
        assert!(same_pixels(
            &picture(&msg, 2, &policy).unwrap(),
            &arca_image::decode(&jpeg, &Limits::default()).unwrap()
        ));
        // #00000004 is ICO -> id 3 (unsupported format).
        match picture(&msg, 3, &policy) {
            Err(PictureError::Unsupported(m)) => assert!(m.contains("ICO"), "{m}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(picture(&msg, 4, &policy), Err(PictureError::Missing));
    }
}
