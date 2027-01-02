use clipboardman::thumbnail::{dimensions, fit, resample};

#[test]
fn reads_the_size_of_every_format() {
    let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x07\x80\0\0\x04\x38";
    let gif = b"GIF89a\x80\x07\x38\x04";
    let bmp = b"BM\0\0\0\0\0\0\0\0\0\0\0\0\x28\0\0\0\x80\x07\0\0\xc8\xfb\xff\xff";
    let jpeg = b"\xff\xd8\xff\xe0\0\x04ab\xff\xc2\0\x11\x08\x04\x38\x07\x80";
    let webp = b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x7f\x07\0\x37\x04\0";
    let tiff = b"II*\0\x08\0\0\0\x02\0\0\x01\x03\0\x01\0\0\0\x80\x07\0\0\x01\x01\x04\0\x01\0\0\0\x38\x04\0\0";
    let images: [&[u8]; 6] = [png, gif, bmp, jpeg, webp, tiff];
    for image in images {
        assert_eq!(dimensions(image), Some((1920, 1080)));
        for length in 0..image.len() {
            dimensions(&image[..length]);
        }
    }
    assert_eq!(dimensions(b"not an image"), None);
}

#[test]
fn images_keep_their_proportions_and_are_never_enlarged() {
    assert_eq!(fit(1920, 1080, 320, 180), (320, 180));
    assert_eq!(fit(100, 1000, 320, 180), (18, 180));
    assert_eq!(fit(50, 40, 320, 180), (50, 40));
    assert_eq!(fit(10_000, 1, 320, 180), (320, 1));
}

#[test]
fn pixels_are_weighted_by_the_area_they_cover() {
    let gray = |values: &[u8]| values.iter().flat_map(|v| [*v; 4]).collect::<Vec<u8>>();
    assert_eq!(resample(&gray(&[0, 90, 240]), 3, 1, 2, 1), gray(&[30, 190]));
    assert_eq!(resample(&gray(&[255; 35]), 7, 5, 3, 2), gray(&[255; 6]));
}
