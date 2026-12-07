//! VAPID key pair (RFC 8292). The private scalar is generated once, stored in the secret store, and never leaves this
//! module except as the signing key of [`super::crypto::vapid_authorization`]. `Debug` omits it.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use dirigent_store::{SecretError, SecretStore};
use zeroize::Zeroizing;

use super::crypto::ephemeral_private;
use crate::SchedError;

/// Secret-store scope and name of the private scalar.
const SCOPE: &str = "push";
const NAME: &str = "vapid_private";

/// The VAPID key pair. The private scalar is zeroised on drop.
#[derive(Clone)]
pub struct VapidKeys {
    private: Zeroizing<[u8; 32]>,
    public_b64: String,
}

impl VapidKeys {
    /// The public key, base64url of the uncompressed P-256 point (65 bytes). Browsers subscribe with it.
    #[must_use]
    pub fn public_key(&self) -> &str {
        &self.public_b64
    }

    /// The private scalar, for signing. Crate-internal: nothing public returns it.
    pub(crate) fn private(&self) -> &[u8; 32] {
        &self.private
    }
}

impl std::fmt::Debug for VapidKeys {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VapidKeys").field("public_key", &self.public_b64).finish_non_exhaustive()
    }
}

/// Loads the VAPID key pair from `secrets`, generating and storing it on first use.
///
/// # Errors
///
/// [`SchedError::Io`] if the secret store cannot read or write, or the stored value is not a P-256 scalar.
pub fn ensure_vapid(secrets: &SecretStore) -> Result<VapidKeys, SchedError> {
    let private = match secrets.get(SCOPE, NAME) {
        Ok(value) => {
            let mut bytes = [0u8; 32];
            if value.len() != 32 {
                return Err(SchedError::Io("stored VAPID key has the wrong length".to_owned()));
            }
            bytes.copy_from_slice(&value);
            bytes
        }
        Err(SecretError::NotFound) => {
            let fresh = ephemeral_private().map_err(|e| SchedError::Io(e.to_string()))?;
            secrets.put(SCOPE, NAME, &fresh).map_err(|e| SchedError::Io(format!("store VAPID key: {e}")))?;
            fresh
        }
        Err(other) => return Err(SchedError::Io(format!("read VAPID key: {other}"))),
    };
    let secret =
        p256::SecretKey::from_slice(&private).map_err(|_| SchedError::Io("invalid VAPID key".to_owned()))?;
    // Uncompressed SEC1 point: 0x04 || x || y, 65 bytes (the form browsers expect as `applicationServerKey`).
    let public = secret.public_key().to_sec1_bytes();
    Ok(VapidKeys { private: Zeroizing::new(private), public_b64: URL_SAFE_NO_PAD.encode(&public[..]) })
}
