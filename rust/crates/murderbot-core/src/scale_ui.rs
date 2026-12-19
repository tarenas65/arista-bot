//! Resolution-independent coordinate and box scaling (1080x1920 reference -> any resolution, e.g. 540x960).

pub const BASE_W: u32 = 1080;
pub const BASE_H: u32 = 1920;

pub fn scale_x(x: i32, fw: u32) -> i32 {
    if fw == BASE_W {
        x
    } else {
        ((x as f64) * (fw as f64) / (BASE_W as f64)).round() as i32
    }
}

pub fn scale_y(y: i32, fh: u32) -> i32 {
    if fh == BASE_H {
        y
    } else {
        ((y as f64) * (fh as f64) / (BASE_H as f64)).round() as i32
    }
}

pub fn scale_pt(pt: (i32, i32), wh: (u32, u32)) -> (i32, i32) {
    (scale_x(pt.0, wh.0), scale_y(pt.1, wh.1))
}

pub fn scale_box(b: (i32, i32, i32, i32), wh: (u32, u32)) -> [i32; 4] {
    [
        scale_x(b.0, wh.0).max(0),
        scale_y(b.1, wh.1).max(0),
        scale_x(b.2, wh.0).min(wh.0 as i32),
        scale_y(b.3, wh.1).min(wh.1 as i32),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_half_for_540x960() {
        assert_eq!(scale_pt((810, 1830), (540, 960)), (405, 915));
        assert_eq!(scale_box((760, 1400, 1080, 1920), (540, 960)), [380, 700, 540, 960]);
    }
}
