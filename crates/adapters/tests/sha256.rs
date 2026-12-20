//! SHA-256 against the NIST test vectors, plus streaming equivalence.
use verify_core::sha256::{Sha256, sha256_hex};

#[test]
fn empty_message() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn abc() {
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn nist_448_bit_message() {
    assert_eq!(
        sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

#[test]
fn one_million_a() {
    assert_eq!(
        sha256_hex(&vec![b'a'; 1_000_000]),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
}

#[test]
fn multi_block_boundary_cases() {
    // Padding edge: 55 bytes fit one block, 56 force a second, 64 is a full block.
    let known = [
        (
            55,
            "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318",
        ),
        (
            56,
            "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a",
        ),
        (
            64,
            "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb",
        ),
    ];
    for (n, want) in known {
        assert_eq!(sha256_hex(&vec![b'a'; n]), want, "{n} bytes");
    }
}

#[test]
fn streaming_matches_one_shot_for_any_split() {
    let data: Vec<u8> = (0..300u32).map(|i| (i * 7 % 251) as u8).collect();
    let whole = sha256_hex(&data);
    for cut in [0, 1, 55, 56, 63, 64, 65, 128, 299, 300] {
        let mut h = Sha256::new();
        h.update(&data[..cut]);
        h.update(&data[cut..]);
        assert_eq!(h.finalize_hex(), whole, "cut at {cut}");
    }
    let mut h = Sha256::new();
    for b in &data {
        h.update(std::slice::from_ref(b));
    }
    assert_eq!(h.finalize_hex(), whole);
}

#[test]
fn finalize_returns_raw_digest_bytes() {
    let mut h = Sha256::new();
    h.update(b"abc");
    let d = h.finalize();
    assert_eq!(d.len(), 32);
    assert_eq!(&d[..4], &[0xba, 0x78, 0x16, 0xbf]);
}
