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
