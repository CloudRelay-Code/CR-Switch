//! One ephemeral P-256 key per pairing. The rendezvous service never gets the
//! Gateway invitation, the device's signing key or a decryption key.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::{
    aead, agreement, hkdf,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};

const LABEL: &[u8] = b"cr-code-account-pair-v1";

#[derive(Deserialize)]
pub(super) struct Request {
    pub request_id: String,
    pub public_key: String,
}

#[derive(Serialize)]
pub(super) struct Reply<'a> {
    pub host_key: &'a str,
    pub request_id: &'a str,
    pub public_key: String,
    pub blob: String,
}

fn key(secret: &[u8], request: &str) -> Result<aead::LessSafeKey, ring::error::Unspecified> {
    let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, request.as_bytes());
    let prk = salt.extract(secret);
    let material = prk.expand(&[LABEL], &aead::AES_256_GCM)?;
    Ok(aead::LessSafeKey::new(material.into()))
}

impl Request {
    pub fn seal<'a>(
        &'a self,
        host_key: &'a str,
        token: &str,
    ) -> Result<Reply<'a>, ring::error::Unspecified> {
        if self.request_id.len() != 32
            || !self.request_id.bytes().all(|v| v.is_ascii_hexdigit())
            || self.public_key.len() != 87
        {
            return Err(ring::error::Unspecified);
        }
        let rng = SystemRandom::new();
        let peer = agreement::UnparsedPublicKey::new(
            &agreement::ECDH_P256,
            URL_SAFE_NO_PAD
                .decode(&self.public_key)
                .map_err(|_| ring::error::Unspecified)?,
        );
        let ephemeral = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng)?;
        let public_key = URL_SAFE_NO_PAD.encode(ephemeral.compute_public_key()?);
        let key = agreement::agree_ephemeral(ephemeral, &peer, |s| key(s, &self.request_id))??;
        let mut nonce = [0; 12];
        rng.fill(&mut nonce)?;
        let mut bytes = token.as_bytes().to_vec();
        key.seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(self.request_id.as_bytes()),
            &mut bytes,
        )?;
        let mut wire = nonce.to_vec();
        wire.extend(bytes);
        Ok(Reply {
            host_key,
            request_id: &self.request_id,
            public_key,
            blob: URL_SAFE_NO_PAD.encode(wire),
        })
    }
}

#[test]
fn only_requesting_phone_can_open_this_invitation() {
    let privkey =
        agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &SystemRandom::new())
            .unwrap();
    let request = Request {
        request_id: "1".repeat(32),
        public_key: URL_SAFE_NO_PAD.encode(privkey.compute_public_key().unwrap()),
    };
    let reply = request.seal("desktop", "fixture-invitation").unwrap();
    let peer = agreement::UnparsedPublicKey::new(
        &agreement::ECDH_P256,
        URL_SAFE_NO_PAD.decode(reply.public_key).unwrap(),
    );
    let key = agreement::agree_ephemeral(privkey, &peer, |s| key(s, reply.request_id))
        .unwrap()
        .unwrap();
    let mut wire = URL_SAFE_NO_PAD.decode(reply.blob).unwrap();
    let iv: [u8; 12] = wire[..12].try_into().unwrap();
    let mut copy = wire[12..].to_vec();
    assert!(key
        .open_in_place(
            aead::Nonce::assume_unique_for_key(iv),
            aead::Aad::from(b"other-request"),
            &mut copy
        )
        .is_err());
    assert_eq!(
        key.open_in_place(
            aead::Nonce::assume_unique_for_key(iv),
            aead::Aad::from(reply.request_id.as_bytes()),
            &mut wire[12..]
        )
        .unwrap(),
        b"fixture-invitation"
    );
}
