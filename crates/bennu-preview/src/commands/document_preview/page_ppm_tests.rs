use super::*;
use crate::document_preview::DocumentScaleAxis;

fn plan(width: u32, height: u32) -> DocumentPageRenderPlan {
    DocumentPageRenderPlan {
        width,
        height,
        estimated_rgba_bytes: u64::from(width) * u64::from(height) * 4,
        scale_axis: DocumentScaleAxis::Width(width),
    }
}

fn ppm(header: &str, pixels: &[u8]) -> Vec<u8> {
    let mut bytes = header.as_bytes().to_vec();
    bytes.extend_from_slice(pixels);
    bytes
}

#[test]
fn pixels_come_back_as_opaque_rgba() {
    // 第一个像素的红是 10（换行符的值）：最大值后只跳一个空白，不能把像素当空白吃掉。
    let bytes = ppm("P6\n2 1\n255\n", &[10, 2, 3, 4, 5, 6]);
    let page = parse_page_ppm(&bytes, &plan(2, 1)).unwrap();
    assert_eq!((page.width, page.height), (2, 1));
    assert_eq!(page.rgba, [10, 2, 3, 255, 4, 5, 6, 255]);
}

#[test]
fn comments_and_extra_whitespace_in_the_header_are_allowed() {
    let bytes = ppm("P6 # pdftoppm\n 1\t1 # size\n255 ", &[1, 2, 3]);
    let page = parse_page_ppm(&bytes, &plan(1, 1)).unwrap();
    assert_eq!(page.rgba, [1, 2, 3, 255]);
}

#[test]
fn truncated_or_padded_pixels_are_rejected() {
    let short = ppm("P6\n2 2\n255\n", &[0; 11]);
    let long = ppm("P6\n2 2\n255\n", &[0; 13]);
    for bytes in [short, long] {
        assert!(matches!(
            parse_page_ppm(&bytes, &plan(2, 2)),
            Err(PagePpmError::Malformed(_))
        ));
    }
}

#[test]
fn a_page_larger_than_planned_is_rejected_before_touching_pixels() {
    let bytes = ppm("P6\n3 2\n255\n", &[0; 18]);
    assert_eq!(
        parse_page_ppm(&bytes, &plan(2, 2)).unwrap_err(),
        PagePpmError::OverBudget
    );
    // 宽高乘起来溢出、超过单页上限的也一样，不会去分配。
    let huge = ppm("P6\n4294967295 4294967295\n255\n", &[]);
    assert_eq!(
        parse_page_ppm(&huge, &plan(4096, 4096)).unwrap_err(),
        PagePpmError::OverBudget
    );
}

#[test]
fn other_formats_and_depths_are_rejected() {
    for bytes in [
        ppm("P5\n1 1\n255\n", &[0]),
        ppm("P6\n1 1\n65535\n", &[0; 6]),
        ppm("P6\n0 1\n255\n", &[]),
        ppm("P6\n1 1\n255", &[]),
        ppm("P6\n99999999999 1\n255\n", &[]),
        ppm(&format!("P6\n#{}\n1 1\n255\n", "x".repeat(80)), &[0; 3]),
        Vec::new(),
    ] {
        assert!(
            matches!(
                parse_page_ppm(&bytes, &plan(4, 4)),
                Err(PagePpmError::Malformed(_))
            ),
            "{:?}",
            String::from_utf8_lossy(&bytes)
        );
    }
}

#[test]
fn the_output_limit_fits_exactly_the_planned_page() {
    assert_eq!(page_ppm_limit(&plan(4, 3)), 4 * 3 * 3 + 64);
}
