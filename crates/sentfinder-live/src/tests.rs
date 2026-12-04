use super::*;
use crate::capture::encode_jpeg;
use image::{Rgba, RgbaImage};

fn meta(id: &str, updated_ms: i64) -> LiveMeta {
    LiveMeta {
        device_id: id.into(),
        device_name: id.into(),
        agent: None,
        started_ms: 1,
        updated_ms,
        active: true,
        width: 1280,
        height: 720,
        seq: 1,
        note: None,
    }
}

#[test]
fn metadata_roundtrip_overwrite_and_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(list_live(root).unwrap().is_empty());
    let a = meta("a", 2000);
    let mut b = meta("b", 5000);
    write_meta(root, &a).unwrap();
    write_meta(root, &b).unwrap();
    assert_eq!(list_live(root).unwrap(), [b.clone(), a.clone()]);
    b.active = false;
    b.updated_ms = 7000;
    write_meta(root, &b).unwrap();
    fs::write(live_dir(root).join("not-a-share.json"), b"{").unwrap();
    fs::write(
        live_dir(root).join("misnamed.json"),
        serde_json::to_vec(&a).unwrap(),
    )
    .unwrap();
    assert_eq!(list_live(root).unwrap(), [b, a]);
}

#[test]
fn staleness_uses_ten_second_boundary() {
    let m = meta("a", 1000);
    assert!(!m.is_stale(11_000));
    assert!(m.is_stale(11_001));
    assert!(!m.is_stale(0));
}

#[test]
fn encodes_synthetic_screen_as_bounded_jpeg() {
    let mut state = 42u32;
    let img = RgbaImage::from_fn(1280, 960, |_, _| {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let [r, g, b, _] = state.to_be_bytes();
        Rgba([r, g, b, 255])
    });
    let (jpeg, w, h) = encode_jpeg(img, 1000).unwrap();
    assert!(jpeg.len() < 200_000);
    let decoded = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
    assert_eq!((w, h), (decoded.width(), decoded.height()));
    assert!(w > 0 && w <= 1000 && h.abs_diff(w * 3 / 4) <= 1);
}

#[test]
fn signature_ignores_small_changes_but_preserves_material_changes() {
    let mut img = RgbaImage::from_pixel(640, 360, Rgba([100, 100, 100, 255]));
    let old = Signature::from_image(&img);
    img.put_pixel(0, 0, Rgba([10, 30, 50, 255]));
    assert!(old.similar(&Signature::from_image(&img)));
    img.pixels_mut()
        .for_each(|p| *p = Rgba([100, 100, 180, 255]));
    assert!(!old.similar(&Signature::from_image(&img)));
}

#[test]
fn capture_when_an_interactive_display_is_available() {
    let (jpeg, w, h) = match capture_jpeg(640) {
        Ok(frame) => frame,
        Err(e) => {
            eprintln!("Skipping desktop capture: {e:#}");
            return;
        }
    };
    let decoded = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (w, h));
    assert!((1..=640).contains(&w) && h > 0 && jpeg.len() < 200_000);
}
