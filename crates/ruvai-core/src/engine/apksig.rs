//! Is this APK really Roblox's? Verifies APK Signature Scheme v2
//! (https://source.android.com/docs/security/features/apksigning/v2) with
//! Roblox's signing key pinned:
//!
//! 1. The signing block sits just before the zip's central directory.
//! 2. Its v2 signer's public key must be Roblox's (SHA-256 pinned below).
//! 3. The signer's signature over its signed data must verify with that key.
//! 4. The signed data's digest must equal the digest of the file itself:
//!    everything before the signing block, the central directory and the
//!    end record, hashed in 1 MiB chunks. One changed byte anywhere fails.
//!
//! Any APK from a mirror goes through this before it is installed or run.

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256, Sha512};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// SHA-256 of Roblox's signing key (its SubjectPublicKeyInfo), from the
/// certificate "O=Roblox Corporation, OU=Mobile" (SHA-1 f450e842…3b38) that
/// every Google Play build is signed with.
pub const ROBLOX_KEY_SHA256: &str = "ca8dde727caf292fcdad1526b5f3a8a3bd0f69128ace74b1287d4cd58fc2fa3b";

const SIG_BLOCK_MAGIC: &[u8; 16] = b"APK Sig Block 42";
const V2_BLOCK_ID: u32 = 0x7109_871a;
const RSA_PKCS1_SHA256: u32 = 0x0103;
const RSA_PKCS1_SHA512: u32 = 0x0104;
const CHUNK: usize = 1 << 20;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A length-prefixed (u32 LE) slice, and what follows it.
fn lp(b: &[u8]) -> Result<(&[u8], &[u8])> {
    let n = u32::from_le_bytes(b.get(..4).context("truncated signature data")?.try_into()?) as usize;
    let v = b.get(4..4 + n).context("truncated signature data")?;
    Ok((v, &b[4 + n..]))
}

/// Every length-prefixed item in a sequence.
fn items(mut b: &[u8]) -> Result<Vec<&[u8]>> {
    let mut out = vec![];
    while !b.is_empty() {
        let (v, rest) = lp(b)?;
        out.push(v);
        b = rest;
    }
    Ok(out)
}

/// One DER element: (tag, contents, rest).
fn der(b: &[u8]) -> Result<(u8, &[u8], &[u8])> {
    let tag = *b.first().context("bad key")?;
    let first = *b.get(1).context("bad key")? as usize;
    let (len, start) = if first < 0x80 {
        (first, 2)
    } else {
        let n = first & 0x7f;
        if n == 0 || n > 4 {
            bail!("bad key");
        }
        let mut len = 0usize;
        for i in 0..n {
            len = (len << 8) | *b.get(2 + i).context("bad key")? as usize;
        }
        (len, 2 + n)
    };
    let v = b.get(start..start + len).context("bad key")?;
    Ok((tag, v, &b[start + len..]))
}

/// The RSAPublicKey inside a SubjectPublicKeyInfo (what ring verifies with).
fn rsa_public_key(spki: &[u8]) -> Result<&[u8]> {
    let (tag, seq, _) = der(spki)?;
    if tag != 0x30 {
        bail!("bad key");
    }
    let (_, _algorithm, rest) = der(seq)?;
    let (tag, bits, _) = der(rest)?;
    if tag != 0x03 || bits.first() != Some(&0) {
        bail!("bad key");
    }
    Ok(&bits[1..])
}

/// The zip's end record: (its offset, central directory offset and size).
fn end_record(f: &mut std::fs::File, len: u64) -> Result<(u64, u64, u64, Vec<u8>)> {
    let tail_len = len.min(22 + 0xffff);
    f.seek(SeekFrom::Start(len - tail_len))?;
    let mut tail = vec![0u8; tail_len as usize];
    f.read_exact(&mut tail)?;
    for i in (0..=tail.len().saturating_sub(22)).rev() {
        if tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06] {
            let comment = u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize;
            if i + 22 + comment != tail.len() {
                continue;
            }
            let cd_size = u32::from_le_bytes(tail[i + 12..i + 16].try_into()?) as u64;
            let cd_off = u32::from_le_bytes(tail[i + 16..i + 20].try_into()?) as u64;
            let eocd = len - tail_len + i as u64;
            if cd_off == 0xffff_ffff || cd_off + cd_size != eocd {
                bail!("the APK's zip directory is malformed");
            }
            return Ok((eocd, cd_off, cd_size, tail[i..].to_vec()));
        }
    }
    bail!("not a zip file")
}

/// Hash one section in 1 MiB chunks, adding each chunk's digest to `out`.
fn chunk_digests<H: Digest>(r: &mut impl Read, mut len: u64, out: &mut Vec<u8>, count: &mut u32) -> Result<()> {
    let mut buf = vec![0u8; CHUNK];
    while len > 0 {
        let n = (len as usize).min(CHUNK);
        r.read_exact(&mut buf[..n])?;
        let mut h = H::new();
        h.update([0xa5]);
        h.update((n as u32).to_le_bytes());
        h.update(&buf[..n]);
        out.extend_from_slice(&h.finalize());
        *count += 1;
        len -= n as u64;
    }
    Ok(())
}

fn content_digest<H: Digest>(f: &mut std::fs::File, block_start: u64, cd_off: u64, cd_size: u64, mut eocd: Vec<u8>) -> Result<Vec<u8>> {
    let (mut digests, mut count) = (vec![], 0u32);
    f.seek(SeekFrom::Start(0))?;
    chunk_digests::<H>(&mut std::io::BufReader::new(&mut *f).take(block_start), block_start, &mut digests, &mut count)?;
    f.seek(SeekFrom::Start(cd_off))?;
    chunk_digests::<H>(&mut std::io::BufReader::new(&mut *f).take(cd_size), cd_size, &mut digests, &mut count)?;
    // The end record is hashed as if the central directory began where the
    // signing block does.
    eocd[16..20].copy_from_slice(&(block_start as u32).to_le_bytes());
    let len = eocd.len() as u64;
    chunk_digests::<H>(&mut eocd.as_slice(), len, &mut digests, &mut count)?;
    let mut top = H::new();
    top.update([0x5a]);
    top.update(count.to_le_bytes());
    top.update(&digests);
    Ok(top.finalize().to_vec())
}

/// Check that `apk` is signed by Roblox and unchanged since. Takes a second
/// or two for a 250 MB APK.
pub fn verify_roblox(apk: &Path) -> Result<()> {
    verify(apk, ROBLOX_KEY_SHA256)
}

pub fn verify(apk: &Path, key_sha256: &str) -> Result<()> {
    let mut f = std::fs::File::open(apk).with_context(|| format!("can't open {}", apk.display()))?;
    let len = f.metadata()?.len();
    let (_eocd_off, cd_off, cd_size, eocd) = end_record(&mut f, len)?;

    // The signing block: [size u64][pairs…][size u64]["APK Sig Block 42"].
    if cd_off < 32 {
        bail!("the APK isn't signed (no signing block)");
    }
    f.seek(SeekFrom::Start(cd_off - 24))?;
    let mut footer = [0u8; 24];
    f.read_exact(&mut footer)?;
    if &footer[8..] != SIG_BLOCK_MAGIC {
        bail!("the APK isn't signed with APK Signature Scheme v2");
    }
    let size = u64::from_le_bytes(footer[..8].try_into()?);
    if size < 24 || size > cd_off - 8 || size > 64 << 20 {
        bail!("the APK's signing block is malformed");
    }
    let block_start = cd_off - size - 8;
    f.seek(SeekFrom::Start(block_start))?;
    let mut block = vec![0u8; (size + 8) as usize];
    f.read_exact(&mut block)?;
    if u64::from_le_bytes(block[..8].try_into()?) != size {
        bail!("the APK's signing block is malformed");
    }
    let mut pairs = &block[8..block.len() - 24];
    let mut v2 = None;
    while pairs.len() >= 12 {
        let n = u64::from_le_bytes(pairs[..8].try_into()?) as usize;
        let value = pairs.get(8..8 + n).context("the APK's signing block is malformed")?;
        if n >= 4 && u32::from_le_bytes(value[..4].try_into()?) == V2_BLOCK_ID {
            v2 = Some(&value[4..]);
        }
        pairs = &pairs[8 + n..];
    }
    let v2 = v2.context("the APK has no v2 signature")?;

    let (signers, _) = lp(v2)?;
    let signers = items(signers)?;
    if signers.len() != 1 {
        bail!("the APK has {} signers; Roblox's has one", signers.len());
    }
    let (signed_data, rest) = lp(signers[0])?;
    let (signatures, rest) = lp(rest)?;
    let (public_key, _) = lp(rest)?;
    if hex(&Sha256::digest(public_key)) != key_sha256 {
        bail!("the APK isn't signed by Roblox (signing key {})", hex(&Sha256::digest(public_key)));
    }

    // The strongest signature we can check.
    let mut chosen = None;
    for s in items(signatures)? {
        let alg = u32::from_le_bytes(s.get(..4).context("bad signature")?.try_into()?);
        let (sig, _) = lp(&s[4..])?;
        if matches!(alg, RSA_PKCS1_SHA256 | RSA_PKCS1_SHA512) && chosen.is_none_or(|(a, _)| alg > a) {
            chosen = Some((alg, sig));
        }
    }
    let (alg, sig) = chosen.context("the APK's signature uses an algorithm Ruvai can't check")?;
    let scheme: &dyn ring::signature::VerificationAlgorithm = if alg == RSA_PKCS1_SHA512 {
        &ring::signature::RSA_PKCS1_1024_8192_SHA512_FOR_LEGACY_USE_ONLY
    } else {
        &ring::signature::RSA_PKCS1_1024_8192_SHA256_FOR_LEGACY_USE_ONLY
    };
    ring::signature::UnparsedPublicKey::new(scheme, rsa_public_key(public_key)?)
        .verify(signed_data, sig)
        .map_err(|_| anyhow::anyhow!("the APK's signature doesn't verify"))?;

    // The digest the signature covers, for the same algorithm.
    let (digests, _) = lp(signed_data)?;
    let mut expected = None;
    for d in items(digests)? {
        let a = u32::from_le_bytes(d.get(..4).context("bad digest")?.try_into()?);
        if a == alg {
            expected = Some(lp(&d[4..])?.0.to_vec());
        }
    }
    let expected = expected.context("the APK's signed data has no digest")?;
    let actual = if alg == RSA_PKCS1_SHA512 {
        content_digest::<Sha512>(&mut f, block_start, cd_off, cd_size, eocd)?
    } else {
        content_digest::<Sha256>(&mut f, block_start, cd_off, cd_size, eocd)?
    };
    if actual != expected {
        bail!("the APK has been changed since Roblox signed it");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `RUVAI_TEST_APK=<a Roblox .apk>` checks a real one, then a copy with
    /// one byte changed.
    #[test]
    fn verifies_roblox_and_rejects_a_changed_copy() {
        let Some(apk) = std::env::var_os("RUVAI_TEST_APK") else { return };
        let apk = std::path::PathBuf::from(apk);
        verify_roblox(&apk).unwrap();
        let copy = std::env::temp_dir().join(format!("ruvai-apksig-{}.apk", std::process::id()));
        std::fs::copy(&apk, &copy).unwrap();
        {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().write(true).open(&copy).unwrap();
            f.seek(SeekFrom::Start(4096)).unwrap();
            let mut b = [0u8; 1];
            let mut src = std::fs::File::open(&apk).unwrap();
            src.seek(SeekFrom::Start(4096)).unwrap();
            src.read_exact(&mut b).unwrap();
            f.write_all(&[b[0] ^ 1]).unwrap();
        }
        let err = verify_roblox(&copy).unwrap_err().to_string();
        let _ = std::fs::remove_file(&copy);
        assert!(err.contains("changed"), "{err}");
        assert!(verify(&apk, &"0".repeat(64)).unwrap_err().to_string().contains("isn't signed by Roblox"));
    }

    #[test]
    fn rejects_a_non_apk() {
        let p = std::env::temp_dir().join(format!("ruvai-apksig-junk-{}", std::process::id()));
        std::fs::write(&p, b"not a zip").unwrap();
        assert!(verify_roblox(&p).is_err());
        let _ = std::fs::remove_file(&p);
    }
}
