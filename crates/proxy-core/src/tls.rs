//! Local certificate authority used to intercept HTTPS (FR-018 to FR-020).
//!
//! The CA and its private key live in `<config_dir>/ca/`, never in the cache
//! of responses, and never leave the machine.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::ServerConfig;
use time::{Duration, OffsetDateTime};

use crate::error::{CoreError, Result};

const CA_DIR: &str = "ca";
const CERT_FILE: &str = "ca-cert.pem";
const KEY_FILE: &str = "ca-key.pem";
const LOCK_FILE: &str = ".lock";
const CA_VALID_DAYS: i64 = 3650;
// Some clients reject leaf certificates valid for more than ~398 days.
const LEAF_VALID_DAYS: i64 = 397;

fn tls_error(e: impl std::fmt::Display) -> CoreError {
    CoreError::Tls(e.to_string())
}

/// Writes `bytes` to `path`; on Unix the file is readable by the owner only.
fn write_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// The local CA plus a cache of per-host server configurations.
pub struct LocalCa {
    cert_pem: String,
    cert_path: PathBuf,
    issuer: Issuer<'static, KeyPair>,
    configs: Mutex<HashMap<String, Arc<ServerConfig>>>,
}

impl std::fmt::Debug for LocalCa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalCa")
            .field("cert_path", &self.cert_path)
            .finish_non_exhaustive()
    }
}

impl LocalCa {
    /// Loads the CA from `<config_dir>/ca/`, creating it the first time.
    pub fn load_or_create(config_dir: &Path) -> Result<Self> {
        let dir = config_dir.join(CA_DIR);
        let cert_path = dir.join(CERT_FILE);
        let key_path = dir.join(KEY_FILE);
        if !(cert_path.is_file() && key_path.is_file()) {
            fs::create_dir_all(&dir)?;
            // Instances starting for the first time at once (CLI and GUI, or
            // parallel tests) must not each write their own key/certificate
            // pair: the first one in creates the CA, the others reuse it. The
            // lock is released when `lock` is dropped, or when the process dies.
            let lock = fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .open(dir.join(LOCK_FILE))?;
            lock.lock()?;
            if !(cert_path.is_file() && key_path.is_file()) {
                Self::create(&key_path, &cert_path)?;
            }
        }
        let cert_pem = fs::read_to_string(&cert_path)?;
        let key = KeyPair::from_pem(&fs::read_to_string(&key_path)?).map_err(tls_error)?;
        let issuer = Issuer::from_ca_cert_pem(&cert_pem, key).map_err(tls_error)?;
        Ok(Self {
            cert_pem,
            cert_path,
            issuer,
            configs: Mutex::new(HashMap::new()),
        })
    }

    /// Generates a new CA and writes it; the caller holds the creation lock.
    fn create(key_path: &Path, cert_path: &Path) -> Result<()> {
        let key = KeyPair::generate().map_err(tls_error)?;
        let mut params = CertificateParams::new(Vec::<String>::new()).map_err(tls_error)?;
        let mut name = DistinguishedName::new();
        name.push(DnType::CommonName, "HTTP cache proxy local CA");
        name.push(
            DnType::OrganizationName,
            "http-proxy (local, generated on this machine)",
        );
        params.distinguished_name = name;
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params.not_before = OffsetDateTime::now_utc() - Duration::days(1);
        params.not_after = OffsetDateTime::now_utc() + Duration::days(CA_VALID_DAYS);
        let cert = params.self_signed(&key).map_err(tls_error)?;
        // The key is written first: a certificate without a key is useless.
        write_private(key_path, key.serialize_pem().as_bytes())?;
        write_private(cert_path, cert.pem().as_bytes())?;
        Ok(())
    }

    /// Public certificate in PEM, the only part that is ever exported.
    pub fn cert_pem(&self) -> &str {
        &self.cert_pem
    }

    /// Where the certificate lives on disk.
    pub fn cert_path(&self) -> &Path {
        &self.cert_path
    }

    /// Writes the public certificate to `path`.
    pub fn export(&self, path: &Path) -> Result<()> {
        fs::write(path, self.cert_pem.as_bytes())?;
        Ok(())
    }

    /// TLS server configuration presenting a certificate for `host`, signed
    /// by this CA. Cached per host.
    pub fn server_config(&self, host: &str) -> Result<Arc<ServerConfig>> {
        let mut configs = self.configs.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(config) = configs.get(host) {
            return Ok(Arc::clone(config));
        }
        let config = Arc::new(self.build_config(host)?);
        configs.insert(host.to_string(), Arc::clone(&config));
        Ok(config)
    }

    fn build_config(&self, host: &str) -> Result<ServerConfig> {
        let leaf_key = KeyPair::generate().map_err(tls_error)?;
        let mut params = CertificateParams::new(vec![host.to_string()]).map_err(tls_error)?;
        let mut name = DistinguishedName::new();
        name.push(DnType::CommonName, host);
        params.distinguished_name = name;
        params.is_ca = IsCa::NoCa;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.not_before = OffsetDateTime::now_utc() - Duration::days(1);
        params.not_after = OffsetDateTime::now_utc() + Duration::days(LEAF_VALID_DAYS);
        let leaf = params
            .signed_by(&leaf_key, &self.issuer)
            .map_err(tls_error)?;

        let chain = vec![CertificateDer::from(leaf.der().to_vec())];
        let key = PrivateKeyDer::from(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(tls_error)?
            .with_no_client_auth()
            .with_single_cert(chain, key)
            .map_err(tls_error)?;
        // Only HTTP/1.1 is spoken inside the tunnel.
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(config)
    }
}
