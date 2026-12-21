/// Interpolate straight RGBA in premultiplied space so transparent pixels
/// cannot contribute a fringe of their own color.
#[inline]
pub(crate) fn bilinear(rgba: &[u8], offsets: [usize; 4], x: f32, y: f32) -> [u8; 4] {
    let mut weights = [(1.0 - x) * (1.0 - y), x * (1.0 - y), (1.0 - x) * y, x * y];
    let mut pixel = [0; 4];
    if offsets.iter().all(|&i| rgba[i + 3] == 255) {
        pixel[3] = 255;
    } else {
        for i in 0..4 {
            weights[i] *= rgba[offsets[i] + 3] as f32;
        }
        let alpha: f32 = weights.iter().sum();
        pixel[3] = alpha.round() as u8;
        if pixel[3] == 0 {
            return pixel;
        }
        for weight in &mut weights {
            *weight /= alpha;
        }
    }
    for c in 0..3 {
        let mut value = 0.0;
        for i in 0..4 {
            value += weights[i] * rgba[offsets[i] + c] as f32;
        }
        pixel[c] = value.round() as u8;
    }
    pixel
}

#[test]
fn transparent_neighbors_do_not_tint_edges() {
    let data = [255, 0, 0, 255, 0, 0, 255, 0];
    assert_eq!(bilinear(&data, [0, 4, 0, 4], 0.5, 0.0), [255, 0, 0, 128]);
}
