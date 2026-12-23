use super::*;

fn render(code: &Code) -> String {
    let mut out = String::new();
    for y in 0..code.size {
        for x in 0..code.size {
            out.push(if code.dark(x, y) { '1' } else { '0' });
        }
        out.push('\n');
    }
    out
}

#[test]
fn sizes_follow_the_text_length() {
    assert_eq!(encode(b"x").unwrap().size, 21);
    assert_eq!(encode(&[b'a'; 17]).unwrap().size, 21);
    assert_eq!(encode(&[b'a'; 18]).unwrap().size, 25);
    assert_eq!(encode(&[b'a'; 67]).unwrap().size, 33);
    assert_eq!(encode(&[b'a'; 134]).unwrap().size, 41);
    assert!(encode(&[b'a'; 135]).is_none());
}

#[test]
fn the_fixed_patterns_are_in_place() {
    let code = encode(b"indiemesh").unwrap();
    for (x, y) in [
        (0, 0),
        (6, 6),
        (3, 3),
        (code.size - 1, 0),
        (0, code.size - 1),
    ] {
        assert!(code.dark(x, y));
    }
    assert!(!code.dark(1, 1) && !code.dark(7, 7));
    assert!(code.dark(8, code.size - 8));
}

/// Writes codes for the scanner check in tools (see `tools/qrcheck.py`).
#[test]
#[ignore = "writes files for tools/qrcheck.py"]
fn write_samples() {
    let dir = std::env::var("QR_OUT").unwrap();
    for (i, text) in [
        "x".repeat(10),
        "indiemesh:".to_string() + &"a".repeat(56),
        "indiemesh:".to_string() + &"7".repeat(56) + ".indie",
        "y".repeat(120),
        "z".repeat(134),
    ]
    .iter()
    .enumerate()
    {
        let code = encode(text.as_bytes()).unwrap();
        std::fs::write(
            format!("{dir}/{i}.txt"),
            format!("{text}\n{}", render(&code)),
        )
        .unwrap();
    }
}

fn picture(code: &Code, scale: usize, quiet: usize) -> (usize, Vec<u8>) {
    let side = (code.size + 2 * quiet) * scale;
    let mut luma = vec![255u8; side * side];
    for y in 0..code.size {
        for x in 0..code.size {
            if code.dark(x, y) {
                for dy in 0..scale {
                    for dx in 0..scale {
                        luma[((y + quiet) * scale + dy) * side + (x + quiet) * scale + dx] = 20;
                    }
                }
            }
        }
    }
    (side, luma)
}

#[test]
fn a_picture_of_the_own_link_is_read_back() {
    let link = "indiemesh:kueaobydqt3xr3uwqv5npidxwy4a22bkhizw4ybhooympgbwb774vvqb";
    let code = encode(link.as_bytes()).unwrap();
    for (scale, quiet) in [(3, 4), (6, 4), (5, 2)] {
        let (side, luma) = picture(&code, scale, quiet);
        assert_eq!(decode(side, side, &luma).as_deref(), Some(link), "{scale}");
    }
}

#[test]
fn nothing_or_nonsense_is_no_code() {
    assert_eq!(decode(100, 100, &vec![255; 10_000]), None);
    assert_eq!(decode(100, 100, &vec![0; 10_000]), None);
    assert_eq!(decode(100, 100, &[0; 5]), None);
    assert_eq!(decode(0, 0, &[]), None);
    assert_eq!(decode(usize::MAX, 2, &[]), None);
    let noise: Vec<u8> = (0..40_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    assert_eq!(decode(200, 200, &noise), None);
}
