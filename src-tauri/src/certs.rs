use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose, SanType,
};
use rustls::crypto::ring::sign::any_supported_type;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, RwLock};

pub const ROOT_CA_CN: &str = "Celestial Local MITM Root CA";

#[derive(Clone)]
pub struct MitmCertAuthority {
    ca_cert_path: PathBuf,
    ca_cert_der: CertificateDer<'static>,
    ca_cert: Arc<Certificate>,
    ca_key: Arc<KeyPair>,
    leaf_cache: Arc<RwLock<HashMap<String, Arc<CertifiedKey>>>>,
}

impl std::fmt::Debug for MitmCertAuthority {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let cached = self
            .leaf_cache
            .read()
            .map_or(0, |guard| guard.len());
        f.debug_struct("MitmCertAuthority")
            .field("ca_cert_path", &self.ca_cert_path)
            .field("cached_leaves", &cached)
            .finish()
    }
}

fn root_ca_params() -> CertificateParams {
    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, ROOT_CA_CN);
    dn.push(DnType::OrganizationName, "Celestial Local MITM");
    params.distinguished_name = dn;
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    params
}

impl MitmCertAuthority {
    pub fn load_or_generate(ca_dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(ca_dir)
            .map_err(|e| format!("failed creating CA dir {}: {e}", ca_dir.display()))?;
        let cert_path = ca_dir.join("rootCA.crt");
        let key_path = ca_dir.join("rootCA.key");
        let params = root_ca_params();

        let (ca_cert_pem, ca_cert, ca_key) = if cert_path.exists() && key_path.exists() {
            let cert_pem = fs::read_to_string(&cert_path)
                .map_err(|e| format!("failed reading {}: {e}", cert_path.display()))?;
            let key_pem = fs::read_to_string(&key_path)
                .map_err(|e| format!("failed reading {}: {e}", key_path.display()))?;
            let key = KeyPair::from_pem(&key_pem)
                .map_err(|e| format!("failed parsing CA key: {e}"))?;
            let cert = params
                .self_signed(&key)
                .map_err(|e| format!("failed reconstructing CA cert: {e}"))?;
            (cert_pem, cert, key)
        } else {
            let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
                .map_err(|e| format!("failed generating CA key: {e}"))?;
            let cert = params
                .self_signed(&key)
                .map_err(|e| format!("failed signing CA cert: {e}"))?;
            let cert_pem = cert.pem();
            let key_pem = key.serialize_pem();
            fs::write(&cert_path, &cert_pem)
                .map_err(|e| format!("failed writing {}: {e}", cert_path.display()))?;
            fs::write(&key_path, &key_pem)
                .map_err(|e| format!("failed writing {}: {e}", key_path.display()))?;
            (cert_pem, cert, key)
        };

        let ca_der = pem_first_cert_der(&ca_cert_pem).unwrap_or_else(|| ca_cert.der().to_vec());
        Ok(Self {
            ca_cert_path: cert_path,
            ca_cert_der: CertificateDer::from(ca_der),
            ca_cert: Arc::new(ca_cert),
            ca_key: Arc::new(ca_key),
            leaf_cache: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    #[must_use]
    pub fn ca_cert_path(&self) -> &Path {
        &self.ca_cert_path
    }

    pub fn certified_key_for_host(&self, sni_host: &str) -> Result<Arc<CertifiedKey>, String> {
        let normalized = sni_host.trim().to_ascii_lowercase();
        let host = if normalized.is_empty() {
            "daily-cloudcode-pa.googleapis.com".to_owned()
        } else {
            normalized
        };
        if let Ok(guard) = self.leaf_cache.read()
            && let Some(cached) = guard.get(&host)
        {
            return Ok(Arc::clone(cached));
        }

        let leaf_key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
            .map_err(|e| format!("failed generating leaf key: {e}"))?;
        let mut params = CertificateParams::new(vec![host.clone()])
            .map_err(|e| format!("invalid SNI host '{host}': {e}"))?;
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, host.clone());
        params.distinguished_name = dn;
        params.is_ca = IsCa::NoCa;
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyEncipherment,
        ];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        if let Ok(ip) = host.parse::<std::net::IpAddr>() {
            params.subject_alt_names = vec![SanType::IpAddress(ip)];
        }

        let leaf_cert = params
            .signed_by(&leaf_key, &self.ca_cert, &self.ca_key)
            .map_err(|e| format!("failed signing leaf cert for '{host}': {e}"))?;
        let pkcs8 = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(leaf_key.serialize_der()));
        let signing_key =
            any_supported_type(&pkcs8).map_err(|e| format!("rustls leaf key error: {e}"))?;
        let certified = Arc::new(CertifiedKey::new(
            vec![
                CertificateDer::from(leaf_cert.der().to_vec()),
                self.ca_cert_der.clone(),
            ],
            signing_key,
        ));
        if let Ok(mut guard) = self.leaf_cache.write() {
            guard.insert(host, Arc::clone(&certified));
        }
        Ok(certified)
    }

    pub fn build_server_config(&self) -> Result<Arc<rustls::ServerConfig>, String> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let resolver = Arc::new(DynamicSniResolver {
            ca: self.clone(),
        });
        let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("rustls protocol versions error: {e}"))?
            .with_no_client_auth()
            .with_cert_resolver(resolver);
        cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        Ok(Arc::new(cfg))
    }
}

#[derive(Debug)]
struct DynamicSniResolver {
    ca: MitmCertAuthority,
}

impl ResolvesServerCert for DynamicSniResolver {
    fn resolve(&self, client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let sni = client_hello
            .server_name()
            .unwrap_or("daily-cloudcode-pa.googleapis.com");
        self.ca.certified_key_for_host(sni).ok()
    }
}

fn pem_first_cert_der(pem: &str) -> Option<Vec<u8>> {
    let mut in_block = false;
    let mut b64 = String::new();
    for line in pem.lines() {
        let trimmed = line.trim();
        if trimmed == "-----BEGIN CERTIFICATE-----" {
            in_block = true;
            b64.clear();
        } else if trimmed == "-----END CERTIFICATE-----" {
            break;
        } else if in_block {
            b64.push_str(trimmed);
        }
    }
    if b64.is_empty() {
        return None;
    }
    base64_decode(&b64).ok()
}

fn base64_decode(s: &str) -> Result<Vec<u8>, ()> {
    let val = |c: u8| -> Option<u8> {
        match c {
            b'A'..=b'Z' => Some(c - b'A'),
            b'a'..=b'z' => Some(c - b'a' + 26),
            b'0'..=b'9' => Some(c - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let mut out = Vec::with_capacity(clean.len() * 3 / 4);
    for chunk in clean.chunks(4) {
        if chunk.len() < 4 {
            break;
        }
        let a = val(chunk[0]).ok_or(())?;
        let b = val(chunk[1]).ok_or(())?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2]).ok_or(())?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3]).ok_or(())?;
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

#[cfg(target_os = "windows")]
fn hidden_certutil() -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = Command::new("certutil");
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[must_use]
pub fn is_ca_trusted() -> bool {
    #[cfg(target_os = "windows")]
    {
        hidden_certutil()
            .args(["-user", "-verifystore", "Root", ROOT_CA_CN])
            .output()
            .is_ok_and(|o| o.status.success())
            || hidden_certutil()
                .args(["-verifystore", "Root", ROOT_CA_CN])
                .output()
                .is_ok_and(|o| o.status.success())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("security")
            .args(["find-certificate", "-c", ROOT_CA_CN])
            .output()
            .is_ok_and(|o| o.status.success())
    }
    #[cfg(target_os = "linux")]
    {
        Path::new("/usr/local/share/ca-certificates/celestial-mitm.crt").exists()
            || Path::new("/etc/pki/ca-trust/source/anchors/celestial-mitm.crt").exists()
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        false
    }
}

pub fn install_ca_cert(cert_path: &Path) -> Result<String, String> {
    #[cfg(target_os = "windows")]
    {
        let path_str = cert_path.to_string_lossy().into_owned();
        let lm_out = hidden_certutil()
            .args(["-addstore", "-f", "Root", &path_str])
            .output()
            .map_err(|e| format!("failed invoking certutil: {e}"))?;
        if lm_out.status.success() {
            return Ok(format!(
                "Installed Root CA ({path_str}) into Windows LocalMachine Root store"
            ));
        }
        let cu_out = hidden_certutil()
            .args(["-user", "-addstore", "-f", "Root", &path_str])
            .output()
            .map_err(|e| format!("failed invoking certutil: {e}"))?;
        if cu_out.status.success() {
            return Ok(format!(
                "Installed Root CA ({path_str}) into Windows CurrentUser Root store"
            ));
        }
        let err = String::from_utf8_lossy(&lm_out.stderr).trim().to_owned();
        let msg = String::from_utf8_lossy(&lm_out.stdout).trim().to_owned();
        Err(format!("certutil failed: {err} {msg}"))
    }
    #[cfg(target_os = "macos")]
    {
        let path_str = cert_path.to_string_lossy().into_owned();
        let sys_out = Command::new("security")
            .args([
                "add-trusted-cert",
                "-d",
                "-r",
                "trustRoot",
                "-k",
                "/Library/Keychains/System.keychain",
                &path_str,
            ])
            .output()
            .map_err(|e| format!("failed invoking macOS security CLI: {e}"))?;
        if sys_out.status.success() {
            return Ok(format!(
                "Installed Root CA ({path_str}) into macOS System keychain"
            ));
        }
        let usr_out = Command::new("security")
            .args(["add-trusted-cert", "-d", "-r", "trustRoot", &path_str])
            .output()
            .map_err(|e| format!("failed invoking macOS security CLI: {e}"))?;
        if usr_out.status.success() {
            return Ok(format!(
                "Installed Root CA ({path_str}) into macOS login keychain"
            ));
        }
        let err = String::from_utf8_lossy(&sys_out.stderr).trim().to_owned();
        Err(format!("macOS security add-trusted-cert failed: {err}"))
    }
    #[cfg(target_os = "linux")]
    {
        if Path::new("/usr/local/share/ca-certificates").is_dir() {
            let dest = Path::new("/usr/local/share/ca-certificates/celestial-mitm.crt");
            fs::copy(cert_path, dest).map_err(|e| {
                format!(
                    "failed copying Root CA to {} (run with root/sudo): {e}",
                    dest.display()
                )
            })?;
            let out = Command::new("update-ca-certificates")
                .output()
                .map_err(|e| format!("failed running update-ca-certificates: {e}"))?;
            if out.status.success() {
                return Ok(format!(
                    "Installed Root CA into {} and updated trust store",
                    dest.display()
                ));
            }
            let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            return Err(format!("update-ca-certificates failed: {err}"));
        }
        if Path::new("/etc/pki/ca-trust/source/anchors").is_dir() {
            let dest = Path::new("/etc/pki/ca-trust/source/anchors/celestial-mitm.crt");
            fs::copy(cert_path, dest).map_err(|e| {
                format!(
                    "failed copying Root CA to {} (run with root/sudo): {e}",
                    dest.display()
                )
            })?;
            let out = Command::new("update-ca-trust")
                .arg("extract")
                .output()
                .map_err(|e| format!("failed running update-ca-trust: {e}"))?;
            if out.status.success() {
                return Ok(format!(
                    "Installed Root CA into {} and updated trust store",
                    dest.display()
                ));
            }
            let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
            return Err(format!("update-ca-trust failed: {err}"));
        }
        Err(format!(
            "no supported Linux CA anchor directory found; import {} manually",
            cert_path.display()
        ))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Err(format!(
            "automatic Root CA installation is not supported on this OS; import {} manually",
            cert_path.display()
        ))
    }
}
