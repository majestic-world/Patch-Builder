use std::sync::Arc;
use std::time::Duration;

use russh::MethodKind;
use russh::client::{self, AuthResult};
use russh::keys::{self, HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use tokio::time::timeout;

use super::{Error, Profile};

pub(super) struct HostVerifier {
    expected: String,
}

impl From<russh::Error> for Error {
    fn from(error: russh::Error) -> Self {
        Self::Failed(format!("SSH error: {error}"))
    }
}

impl client::Handler for HostVerifier {
    type Error = Error;

    async fn check_server_key(&mut self, server: &PublicKeyOrCertificate) -> Result<bool, Error> {
        let key = match server {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.key_data(),
            PublicKeyOrCertificate::Certificate(cert) => cert.public_key(),
        };
        let received = key.fingerprint(HashAlg::Sha256).to_string();
        if self.expected.is_empty() {
            return Err(Error::Trust(received));
        }
        if self.expected != received {
            return Err(Error::Failed(format!(
                "SSH host key changed. Expected {} but received {received}. Verify the host before reconnecting.",
                self.expected
            )));
        }
        Ok(true)
    }
}

pub(super) async fn connect(profile: &Profile) -> Result<client::Handle<HostVerifier>, Error> {
    let verifier = HostVerifier {
        expected: profile.fingerprint.clone(),
    };
    let address = (profile.host.as_str(), profile.port);
    let mut session = timeout(
        Duration::from_secs(20),
        client::connect(Arc::default(), address, verifier),
    )
    .await
    .map_err(|_| Error::Failed("SSH connection timed out. Check the host and port.".into()))??;

    timeout(Duration::from_secs(30), authenticate(&mut session, profile))
        .await
        .map_err(|_| Error::Failed("SSH authentication timed out.".into()))??;
    Ok(session)
}

async fn authenticate(
    session: &mut client::Handle<HostVerifier>,
    profile: &Profile,
) -> Result<(), Error> {
    let user = profile.user.as_str();
    if !profile.key_path.is_empty() {
        let key = load_key(profile).await?;
        let hash = if key.algorithm().is_rsa() {
            session.best_supported_rsa_hash().await?.flatten()
        } else {
            None
        };
        let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
        let AuthResult::Failure {
            remaining_methods,
            partial_success,
        } = session.authenticate_publickey(user, key).await?
        else {
            return Ok(());
        };
        // A password can be a second factor or an alternative to a rejected key.
        if !remaining_methods.contains(&MethodKind::Password) {
            let message = if partial_success {
                "SSH accepted the key but requires another authentication method instead of a password."
            } else {
                "SSH rejected the key and did not offer password authentication."
            };
            return Err(Error::Failed(message.into()));
        }
        if profile.password.is_empty() {
            let message = if partial_success {
                "SSH accepted the key but also requires a password."
            } else {
                "SSH rejected the key. Check the username and key or enter a password."
            };
            return Err(Error::Failed(message.into()));
        }
    } else if profile.password.is_empty() {
        return Err(Error::Failed(
            "Enter an SSH password or select a private key.".into(),
        ));
    }

    match session
        .authenticate_password(user, profile.password.as_str())
        .await?
    {
        AuthResult::Success => Ok(()),
        AuthResult::Failure {
            partial_success: true,
            ..
        } => Err(Error::Failed(
            "SSH accepted the password but requires another authentication method.".into(),
        )),
        AuthResult::Failure { .. } => Err(Error::Failed(
            "SSH authentication failed. Check the username and password.".into(),
        )),
    }
}

async fn load_key(profile: &Profile) -> Result<PrivateKey, Error> {
    let path = profile.key_path.clone();
    let passphrase = profile.passphrase.clone();
    tokio::task::spawn_blocking(move || {
        let password = (!passphrase.is_empty()).then_some(passphrase.as_str());
        keys::load_secret_key(path, password)
    })
    .await
    .map_err(|_| Error::Failed("Could not load the SSH private key.".into()))?
    .map_err(|error| {
        Error::Failed(match error {
            keys::Error::IO(error) => format!("Cannot read the SSH private key file: {error}"),
            keys::Error::KeyIsEncrypted => {
                "Enter the passphrase for the encrypted SSH private key.".into()
            }
            _ => "Cannot decode the SSH private key. Check the file format and passphrase.".into(),
        })
    })
}
