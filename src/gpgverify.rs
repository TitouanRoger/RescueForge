use base64::Engine as _;
use crate::i18n::trn;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use rsa::{BigUint, Pkcs1v15Sign, RsaPublicKey};
use sha1::Sha1;
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};

#[derive(Debug)]
pub enum GpgErr {
    Bad(String),
    Unknown(String),
}

fn unk<T>(m: &str) -> Result<T, GpgErr> {
    Err(GpgErr::Unknown(m.to_string()))
}

pub fn dearmor(data: &[u8]) -> Vec<u8> {
    let head = &data[..data.len().min(300)];
    if !head.windows(14).any(|w| w == b"-----BEGIN PGP") {
        return data.to_vec();
    }
    let mut out = Vec::new();
    let mut state = 0;
    let text = String::from_utf8_lossy(data);
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("-----BEGIN PGP") {
            state = 1;
            continue;
        }
        if line.starts_with("-----END PGP") {
            state = 0;
            continue;
        }
        if state == 1 {
            if line.is_empty() {
                state = 2;
            }
            continue;
        }
        if state == 2 {
            if line.starts_with('=') {
                state = 3;
                continue;
            }
            if let Ok(b) = base64::engine::general_purpose::STANDARD.decode(line) {
                out.extend(b);
            }
        }
    }
    out
}

fn packets(buf: &[u8]) -> Result<Vec<(u8, &[u8])>, GpgErr> {
    let mut res = Vec::new();
    let mut i = 0usize;
    let get = |i: usize| -> Result<u8, GpgErr> { buf.get(i).copied().ok_or(GpgErr::Unknown(trn("truncated_packet").into())) };
    while i < buf.len() {
        let tag = buf[i];
        i += 1;
        let (t, n);
        if tag & 0x40 != 0 {
            t = tag & 0x3F;
            let l = get(i)? as usize;
            i += 1;
            if l < 192 {
                n = l;
            } else if l < 224 {
                n = ((l - 192) << 8) + get(i)? as usize + 192;
                i += 1;
            } else if l == 255 {
                let b = buf.get(i..i + 4).ok_or(GpgErr::Unknown(trn("truncated_packet").into()))?;
                n = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
                i += 4;
            } else {
                return unk(trn("partial_packet_not_supported"));
            }
        } else {
            t = (tag >> 2) & 0xF;
            match tag & 3 {
                0 => {
                    n = get(i)? as usize;
                    i += 1;
                }
                1 => {
                    let b = buf.get(i..i + 2).ok_or(GpgErr::Unknown(trn("truncated_packet").into()))?;
                    n = u16::from_be_bytes([b[0], b[1]]) as usize;
                    i += 2;
                }
                2 => {
                    let b = buf.get(i..i + 4).ok_or(GpgErr::Unknown(trn("truncated_packet").into()))?;
                    n = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
                    i += 4;
                }
                _ => n = buf.len() - i,
            }
        }
        let end = (i + n).min(buf.len());
        res.push((t, &buf[i..end]));
        i += n;
    }
    Ok(res)
}

fn mpi(b: &[u8], o: usize) -> Result<(&[u8], usize), GpgErr> {
    let h = b.get(o..o + 2).ok_or(GpgErr::Unknown(trn("truncated_mpi").into()))?;
    let n = ((((h[0] as usize) << 8) | h[1] as usize) + 7) / 8;
    let d = b.get(o + 2..o + 2 + n).ok_or(GpgErr::Unknown(trn("truncated_mpi").into()))?;
    Ok((d, o + 2 + n))
}

fn left_pad(b: &[u8], n: usize) -> Vec<u8> {
    let mut v = vec![0u8; n.saturating_sub(b.len())];
    v.extend_from_slice(if b.len() > n { &b[b.len() - n..] } else { b });
    v
}

pub enum PubKey {
    Rsa(RsaPublicKey),
    Ed25519(VerifyingKey),
}

pub struct Key {
    pub fp: String,
    pub keyid: String,
    pub pubk: PubKey,
}

pub fn parse_keys(buf: &[u8]) -> Vec<Key> {
    let mut keys = Vec::new();
    let pk = match packets(buf) {
        Ok(p) => p,
        Err(_) => return keys,
    };
    for (t, body) in pk {
        if t != 6 || body.len() < 6 || body[0] != 4 {
            continue;
        }
        let algo = body[5];
        let mut o = 6usize;
        let pubk = (|| -> Result<PubKey, GpgErr> {
            match algo {
                1 | 2 | 3 => {
                    let (n, o2) = mpi(body, o)?;
                    let (e, _) = mpi(body, o2)?;
                    let k = RsaPublicKey::new(BigUint::from_bytes_be(n), BigUint::from_bytes_be(e))
                        .map_err(|e| GpgErr::Unknown(e.to_string()))?;
                    Ok(PubKey::Rsa(k))
                }
                22 => {
                    o += 1 + *body.get(o).ok_or(GpgErr::Unknown(trn("truncated_key").into()))? as usize;
                    let (pt, _) = mpi(body, o)?;
                    let p = left_pad(pt, 33);
                    let arr: [u8; 32] = p[1..].try_into().map_err(|_| GpgErr::Unknown(trn("invalid_eddsa_key").into()))?;
                    VerifyingKey::from_bytes(&arr).map(PubKey::Ed25519).map_err(|e| GpgErr::Unknown(e.to_string()))
                }
                _ => unk(trn("unsupported_key_algorithm")),
            }
        })();
        let Ok(pubk) = pubk else { continue };
        let mut h = Sha1::new();
        h.update([0x99u8]);
        h.update((body.len() as u16).to_be_bytes());
        h.update(body);
        let fp = hex::encode_upper(h.finalize());
        let keyid = fp[fp.len() - 16..].to_string();
        keys.push(Key { fp, keyid, pubk });
    }
    keys
}

fn issuers(sp: &[u8]) -> Vec<String> {
    let mut res = Vec::new();
    let mut i = 0usize;
    while i < sp.len() {
        let mut l = sp[i] as usize;
        i += 1;
        if (192..255).contains(&l) {
            let Some(&b) = sp.get(i) else { break };
            l = ((l - 192) << 8) + b as usize + 192;
            i += 1;
        } else if l == 255 {
            let Some(b) = sp.get(i..i + 4) else { break };
            l = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize;
            i += 4;
        }
        let Some(&ty) = sp.get(i) else { break };
        let end = (i + l).min(sp.len());
        let body = &sp[(i + 1).min(end)..end];
        i += l;
        match ty & 0x7F {
            16 => res.push(hex::encode_upper(body)),
            33 if body.len() == 21 => res.push(hex::encode_upper(&body[1..])),
            _ => {}
        }
    }
    res
}

fn hash_with(halgo: u8, parts: &[&[u8]]) -> Option<Vec<u8>> {
    fn run<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
        let mut d = D::new();
        for p in parts {
            d.update(p);
        }
        d.finalize().to_vec()
    }
    Some(match halgo {
        8 => run::<Sha256>(parts),
        9 => run::<Sha384>(parts),
        10 => run::<Sha512>(parts),
        11 => run::<Sha224>(parts),
        _ => return None,
    })
}

fn rsa_verify(k: &RsaPublicKey, halgo: u8, digest: &[u8], sig: &[u8]) -> bool {
    let padded = left_pad(sig, rsa::traits::PublicKeyParts::size(k));
    let scheme = match halgo {
        8 => Pkcs1v15Sign::new::<Sha256>(),
        9 => Pkcs1v15Sign::new::<Sha384>(),
        10 => Pkcs1v15Sign::new::<Sha512>(),
        11 => Pkcs1v15Sign::new::<Sha224>(),
        _ => return false,
    };
    k.verify(scheme, digest, &padded).is_ok()
}

pub fn verify_detached(data: &[u8], sig_raw: &[u8], keys_raw: &[u8], fingerprints: Option<&[String]>) -> Result<String, GpgErr> {
    let sig_buf = dearmor(sig_raw);
    let pk = packets(&sig_buf)?;
    let sig = match pk.iter().find(|(t, _)| *t == 2) {
        Some((_, b)) if b.len() > 6 && b[0] == 4 => *b,
        _ => return unk(trn("openpgp_v4_signature_not_found")),
    };
    let (sigtype, pkalgo, halgo) = (sig[1], sig[2], sig[3]);
    let hl = u16::from_be_bytes([sig[4], sig[5]]) as usize;
    let hashed = sig.get(6..6 + hl).ok_or(GpgErr::Unknown(trn("truncated_signature").into()))?;
    let mut o = 6 + hl;
    let ul = {
        let b = sig.get(o..o + 2).ok_or(GpgErr::Unknown(trn("truncated_signature").into()))?;
        u16::from_be_bytes([b[0], b[1]]) as usize
    };
    let unhashed = sig.get(o + 2..o + 2 + ul).ok_or(GpgErr::Unknown(trn("truncated_signature").into()))?;
    o += 2 + ul;
    let left = sig.get(o..o + 2).ok_or(GpgErr::Unknown(trn("truncated_signature").into()))?;
    o += 2;
    let mut iss = issuers(hashed);
    iss.extend(issuers(unhashed));

    let mut keys = parse_keys(&dearmor(keys_raw));
    if let Some(f) = fingerprints {
        if !f.is_empty() {
            let want: Vec<String> = f.iter().map(|x| x.replace(' ', "").to_uppercase()).collect();
            keys.retain(|k| want.contains(&k.fp));
        }
    }
    if keys.is_empty() {
        return unk(trn("expected_signing_key_not_found"));
    }
    let cands: Vec<&Key> = keys.iter().filter(|k| iss.is_empty() || iss.contains(&k.keyid) || iss.contains(&k.fp)).collect();
    if cands.is_empty() {
        return unk(trn("signature_made_by_an_unrecognised"));
    }
    let normalized;
    let d: &[u8] = if sigtype == 1 {
        let s = String::from_utf8_lossy(data).replace("\r\n", "\n").replace('\n', "\r\n");
        normalized = s.into_bytes();
        &normalized
    } else {
        data
    };
    let hdr = &sig[..6 + hl];
    let trailer = {
        let mut t = vec![0x04u8, 0xff];
        t.extend((hdr.len() as u32).to_be_bytes());
        t
    };
    let Some(digest) = hash_with(halgo, &[d, hdr, &trailer]) else {
        return unk(trn("unsupported_hash_algorithm"));
    };
    if digest[..2] != *left {
        return Err(GpgErr::Bad(trn("the_content_does_not_match").into()));
    }
    for k in cands {
        let ok = match (&k.pubk, pkalgo) {
            (PubKey::Rsa(pk), 1 | 3) => match mpi(sig, o) {
                Ok((s, _)) => rsa_verify(pk, halgo, &digest, s),
                Err(_) => false,
            },
            (PubKey::Ed25519(pk), 22) => (|| -> Option<bool> {
                let (r, o2) = mpi(sig, o).ok()?;
                let (s, _) = mpi(sig, o2).ok()?;
                let mut raw = left_pad(r, 32);
                raw.extend(left_pad(s, 32));
                let arr: [u8; 64] = raw.try_into().ok()?;
                Some(pk.verify(&digest, &Signature::from_bytes(&arr)).is_ok())
            })()
            .unwrap_or(false),
            _ => continue,
        };
        if ok {
            return Ok(k.fp.clone());
        }
    }
    Err(GpgErr::Bad(trn("invalid_signature").into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dearmor_passthrough() {
        assert_eq!(dearmor(b"abc"), b"abc");
    }

    #[test]
    fn dearmor_basic() {
        let t = b"-----BEGIN PGP SIGNATURE-----\n\nAQID\n=abcd\n-----END PGP SIGNATURE-----\n";
        assert_eq!(dearmor(t), vec![1, 2, 3]);
    }

    #[test]
    fn garbage_is_unknown_not_panic() {
        assert!(matches!(verify_detached(b"x", b"\x89\x01", b"", None), Err(GpgErr::Unknown(_))));
    }
}
