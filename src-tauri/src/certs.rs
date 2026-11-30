use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose, SanType, date_time_ymd,
};
use ring::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};
use rustls::crypto::ring::sign::any_supported_type;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls_pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const ROOT_CA_CN: &str = "Celestial Local MITM Root CA";

#[derive(Clone)]
pub struct MitmCertAuthority {
    ca_cert_path: PathBuf,
    ca_cert_der: CertificateDer<'static>,
    ca_thumbprint_sha1: String,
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
            .field("ca_thumbprint_sha1", &self.ca_thumbprint_sha1)
            .field("cached_leaves", &cached)
            .finish()
    }
}

fn root_ca_params() -> CertificateParams {
    let mut params = CertificateParams::default();
    params.not_before = date_time_ymd(2025, 1, 1);
    params.not_after = date_time_ymd(2036, 1, 1);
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
        let ca_thumbprint_sha1 = sha1_upper_hex(&ca_der);
        Ok(Self {
            ca_cert_path: cert_path,
            ca_cert_der: CertificateDer::from(ca_der),
            ca_thumbprint_sha1,
            ca_cert: Arc::new(ca_cert),
            ca_key: Arc::new(ca_key),
            leaf_cache: Arc::new(RwLock::new(HashMap::new())),
        })
    }

    #[must_use]
    pub fn ca_cert_path(&self) -> &Path {
        &self.ca_cert_path
    }

    #[must_use]
    pub fn ca_cert_der(&self) -> &[u8] {
        self.ca_cert_der.as_ref()
    }

    #[must_use]
    pub fn ca_thumbprint_sha1(&self) -> &str {
        &self.ca_thumbprint_sha1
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
        let now = SystemTime::now();
        let not_before_secs = now
            .checked_sub(Duration::from_secs(86_400))
            .unwrap_or(UNIX_EPOCH)
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let not_after_secs = now
            .checked_add(Duration::from_secs(365 * 86_400))
            .unwrap_or(now)
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let (nb_y, nb_m, nb_d) = days_to_ymd(i64::try_from(not_before_secs / 86_400).unwrap_or(20_454));
        let (na_y, na_m, na_d) = days_to_ymd(i64::try_from(not_after_secs / 86_400).unwrap_or(20_819));
        params.not_before = date_time_ymd(nb_y, nb_m, nb_d);
        params.not_after = date_time_ymd(na_y, na_m, na_d);
        params.use_authority_key_identifier_extension = true;
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, host.clone());
        params.distinguished_name = dn;
        params.is_ca = IsCa::NoCa;
        // ECDSA keys only assert digitalSignature under RFC 5480 Section 4.2.1.3.
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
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

/// Converts days since Unix epoch (1970-01-01) to UTC `(year, month, day)`.
fn days_to_ymd(days_since_epoch: i64) -> (i32, u8, u8) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    (
        i32::try_from(year).unwrap_or(2026),
        u8::try_from(m).unwrap_or(1),
        u8::try_from(d).unwrap_or(1),
    )
}

fn sha1_upper_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let d = digest(&SHA1_FOR_LEGACY_USE_ONLY, bytes);
    let mut out = String::with_capacity(40);
    for b in d.as_ref() {
        let _ = write!(out, "{b:02X}");
    }
    out
}

#[must_use]
pub fn cert_pem_sha1_hex(pem: &str) -> Option<String> {
    pem_first_cert_der(pem).map(|der| sha1_upper_hex(&der))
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

fn normalize_hex_digits(raw: &str) -> String {
    raw.bytes()
        .filter(|b| b.is_ascii_hexdigit())
        .map(|b| (b as char).to_ascii_uppercase())
        .collect()
}

fn is_sha1_trusted(sha1_hex: &str) -> bool {
    let target = normalize_hex_digits(sha1_hex);
    if target.len() != 40 {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        for args in [
            ["-store", "Root", target.as_str()].as_slice(),
            ["-user", "-store", "Root", target.as_str()].as_slice(),
        ] {
            if let Ok(out) = hidden_certutil().args(args).output()
                && out.status.success()
            {
                let hay = normalize_hex_digits(&String::from_utf8_lossy(&out.stdout));
                if hay.contains(&target) {
                    return true;
                }
            }
        }
        false
    }
    #[cfg(target_os = "macos")]
    {
        let Ok(out) = Command::new("security")
            .args(["find-certificate", "-a", "-Z", "-c", ROOT_CA_CN])
            .output()
        else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let hay = normalize_hex_digits(&String::from_utf8_lossy(&out.stdout));
        hay.contains(&target)
    }
    #[cfg(target_os = "linux")]
    {
        [
            "/usr/local/share/ca-certificates/celestial-mitm.crt",
            "/etc/pki/ca-trust/source/anchors/celestial-mitm.crt",
        ]
        .iter()
        .any(|p| {
            fs::read_to_string(p)
                .ok()
                .and_then(|pem| cert_pem_sha1_hex(&pem))
                .is_some_and(|installed| installed.eq_ignore_ascii_case(&target))
        })
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        false
    }
}

#[must_use]
pub fn is_ca_cert_trusted(ca: &MitmCertAuthority) -> bool {
    is_sha1_trusted(ca.ca_thumbprint_sha1())
}

#[must_use]
pub fn is_ca_dir_trusted(ca_dir: &Path) -> bool {
    let cert_path = ca_dir.join("rootCA.crt");
    let Ok(pem) = fs::read_to_string(cert_path) else {
        return false;
    };
    let Some(sha1) = cert_pem_sha1_hex(&pem) else {
        return false;
    };
    is_sha1_trusted(&sha1)
}

pub fn install_ca_cert(ca: &MitmCertAuthority) -> Result<String, String> {
    let cert_path = ca.ca_cert_path();
    #[cfg(target_os = "windows")]
    {
        let path_str = cert_path.to_string_lossy().into_owned();
        if !is_ca_cert_trusted(ca) {
            let _ = hidden_certutil()
                .args(["-delstore", "Root", ROOT_CA_CN])
                .output();
            let _ = hidden_certutil()
                .args(["-user", "-delstore", "Root", ROOT_CA_CN])
                .output();
        }
        let lm_out = hidden_certutil()
            .args(["-addstore", "-f", "Root", &path_str])
            .output()
            .map_err(|e| format!("failed invoking certutil: {e}"))?;
        if lm_out.status.success() {
            return Ok(format!(
                "Installed Root CA ({path_str}, sha1={}) into Windows LocalMachine Root store",
                ca.ca_thumbprint_sha1()
            ));
        }
        let cu_out = hidden_certutil()
            .args(["-user", "-addstore", "-f", "Root", &path_str])
            .output()
            .map_err(|e| format!("failed invoking certutil: {e}"))?;
        if cu_out.status.success() {
            return Ok(format!(
                "Installed Root CA ({path_str}, sha1={}) into Windows CurrentUser Root store",
                ca.ca_thumbprint_sha1()
            ));
        }
        let lm_err = String::from_utf8_lossy(&lm_out.stderr).trim().to_owned();
        let lm_msg = String::from_utf8_lossy(&lm_out.stdout).trim().to_owned();
        let cu_err = String::from_utf8_lossy(&cu_out.stderr).trim().to_owned();
        let cu_msg = String::from_utf8_lossy(&cu_out.stdout).trim().to_owned();
        Err(format!(
            "certutil failed (LocalMachine: {lm_msg} {lm_err}; CurrentUser: {cu_msg} {cu_err})"
        ))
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn days_to_ymd_converts_epoch_and_leap_day() {
        assert_eq!(days_to_ymd(0), (1970, 1, 1));
        assert_eq!(days_to_ymd(19_782), (2024, 2, 29));
        assert_eq!(days_to_ymd(20_454), (2026, 1, 1));
    }

    #[test]
    fn root_ca_thumbprint_and_leaf_aki_are_consistent() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "celestial-ca-test-{}-{nanos}",
            std::process::id()
        ));
        assert!(!is_ca_dir_trusted(&dir));

        let ca1 = MitmCertAuthority::load_or_generate(&dir).unwrap();
        let pem = fs::read_to_string(ca1.ca_cert_path()).unwrap();
        assert_eq!(ca1.ca_thumbprint_sha1().len(), 40);
        assert_eq!(
            cert_pem_sha1_hex(&pem).as_deref(),
            Some(ca1.ca_thumbprint_sha1())
        );

        let ca2 = MitmCertAuthority::load_or_generate(&dir).unwrap();
        assert_eq!(ca1.ca_thumbprint_sha1(), ca2.ca_thumbprint_sha1());

        let leaf = ca2
            .certified_key_for_host("daily-cloudcode-pa.googleapis.com")
            .unwrap();
        assert_eq!(leaf.cert.len(), 2);
        assert!(
            leaf.cert[0].as_ref().windows(3).any(|w| w == [0x55, 0x1D, 0x23]),
            "leaf cert missing AuthorityKeyIdentifier extension"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
