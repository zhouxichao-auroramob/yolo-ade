//! 哪几部手机能连这台电脑。中转服务器只转密文，但「连进来的是谁」不能听它的：
//! 手机用自己硬件里取不出来的密钥证明身份（双向 TLS），这里只认你允许过的那几部。
//! 就算中转被攻破、账号被人拿到，没有那部手机也进不来。
//! 扫码登录的自动认；用邮箱登录的，在电脑上点一次「允许」。

use rustls::client::danger::HandshakeSignatureValid;
use rustls::pki_types::{CertificateDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, Error, SignatureScheme};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// 二维码多久内有效（跟中转的登录票据一样）
const QR_MS: i64 = 90_000;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Phone {
    pub fp: String,
    pub name: String,
    /// ok 允许 | ask 等你点 | no 不许
    pub state: String,
    /// 状态什么时候改的（两台电脑合名单时新的为准）
    pub at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Book {
    /// 允许过任何一部以后就一直为真：没认过的一律进不来
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub phones: Vec<Phone>,
}

#[derive(Debug, PartialEq)]
pub enum Gate {
    Yes,
    /// 老用户刚升级、还没认过手机：先照旧能用，电脑上提示去点允许
    YesForNow,
    No(String),
}

impl Book {
    /// 这部手机能不能进。没见过的记下来等你点；返回名单变没变
    fn enter(&mut self, fp: Option<&str>, name: &str, now: i64) -> (Gate, bool) {
        let Some(fp) = fp else {
            return (if self.locked { Gate::No("手机上的 YOLO ADE 版本太旧，连不上这台电脑了，先更新手机 App".into()) } else { Gate::YesForNow }, false);
        };
        let known = self.phones.iter().find(|p| p.fp == fp).map(|p| p.state.clone());
        match known.as_deref() {
            Some("ok") => return (Gate::Yes, false),
            Some("no") => return (Gate::No("这台电脑不允许这部手机连接。要重新连：在电脑「多设备」里点「允许」，或者重新扫码".into()), false),
            _ => {}
        }
        let new = known.is_none();
        if new {
            // 有人反复拿新身份来敲门：只留最近的几个，名单不会被撑爆，也挤不掉你允许过的
            let waiting: Vec<String> = self.phones.iter().filter(|p| p.state == "ask").map(|p| p.fp.clone()).collect();
            if waiting.len() >= 5 {
                self.phones.retain(|p| p.fp != waiting[0]);
            }
            self.phones.push(Phone { fp: fp.into(), name: clean_name(name), state: "ask".into(), at: now });
        }
        let g = if self.locked { Gate::No("等电脑同意：到电脑上打开「多设备」，核对安全码后点「允许」；或者在这部手机上重新扫码登录".into()) } else { Gate::YesForNow };
        (g, new)
    }

    fn set(&mut self, fp: &str, name: &str, state: &str, now: i64) {
        match self.phones.iter_mut().find(|p| p.fp == fp) {
            Some(p) => {
                p.state = state.into();
                // 两台电脑的钟差一点也不会让旧的盖过新的：总比看到过的那次晚
                p.at = now.max(p.at + 1);
                if !name.is_empty() {
                    p.name = clean_name(name);
                }
            }
            None => self.phones.push(Phone { fp: fp.into(), name: clean_name(name), state: state.into(), at: now }),
        }
        self.locked |= state == "ok";
    }

    /// 两台电脑的名单合成一份：每部手机以后改的为准；等你点的不带过去（哪台收到哪台问）
    pub fn merge(&mut self, other: &Book) -> bool {
        let old = self.clone();
        self.locked |= other.locked;
        for o in other.phones.iter().filter(|p| p.state != "ask") {
            match self.phones.iter_mut().find(|p| p.fp == o.fp) {
                Some(p) if p.state == "ask" || o.at > p.at || (o.at == p.at && o.state == "no") => *p = o.clone(),
                Some(_) => {}
                None => self.phones.push(o.clone()),
            }
        }
        *self != old
    }
}

/// 手机报上来的名字：只当普通文字显示，限长、去掉换行和控制字符
fn clean_name(n: &str) -> String {
    let s: String = n.chars().filter(|c| !c.is_control()).take(40).collect();
    if s.trim().is_empty() { "手机".into() } else { s.trim().to_string() }
}

static LOCK: Mutex<()> = Mutex::new(());
/// 名单每变一次加一：连着的手机靠它知道要不要重新看一眼自己还让不让进
pub static REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn path() -> std::path::PathBuf {
    yade_core::store::workspace_root().join("run/phones.json")
}

/// 文件坏了不能当成「还没认过手机」放人进来：当成锁着、谁都不认
fn load() -> Book {
    match std::fs::read(path()) {
        Ok(b) => serde_json::from_slice(&b).unwrap_or(Book { locked: true, phones: vec![] }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Book::default(),
        Err(_) => Book { locked: true, phones: vec![] },
    }
}

fn save(b: &Book) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let p = path();
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let tmp = p.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(|e| e.to_string())?;
    std::io::Write::write_all(&mut f, &serde_json::to_vec(b).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
    REV.fetch_add(1, std::sync::atomic::Ordering::Release);
    Ok(())
}

/// 进门：返回能不能进、是不是刚冒出来一部要你点的
pub fn enter(fp: Option<&str>, name: &str) -> (Gate, bool) {
    let _g = LOCK.lock().unwrap();
    let mut b = load();
    let (g, new) = b.enter(fp, name, yade_core::now_ms());
    if new {
        let _ = save(&b);
    }
    (g, new)
}

/// 连着的时候再看一眼（你可能刚把它移除）
pub fn still(fp: Option<&str>) -> bool {
    let _g = LOCK.lock().unwrap();
    !matches!(load().enter(fp, "", 0).0, Gate::No(_))
}

/// 你在电脑上点的：允许 / 不许
pub fn decide(fp: &str, ok: bool) -> Result<(), String> {
    let _g = LOCK.lock().unwrap();
    let mut b = load();
    if !b.phones.iter().any(|p| p.fp == fp) {
        return Err("找不到这部手机".into());
    }
    b.set(fp, "", if ok { "ok" } else { "no" }, yade_core::now_ms());
    save(&b)
}

/// 给页面看的名单：带上核对码
pub fn list(mac_fp: &str) -> serde_json::Value {
    let _g = LOCK.lock().unwrap();
    let b = load();
    serde_json::json!({"locked": b.locked, "list": b.phones.iter().filter(|p| p.state != "no").map(|p| serde_json::json!({"fp": p.fp, "name": p.name, "state": p.state, "at": p.at, "code": pair_code(mac_fp, &p.fp)})).collect::<Vec<_>>()})
}

pub fn book() -> Book {
    let _g = LOCK.lock().unwrap();
    load()
}
pub fn merge(other: &Book) -> bool {
    let _g = LOCK.lock().unwrap();
    let mut b = load();
    b.merge(other) && save(&b).is_ok()
}

/// 两边都显示的核对码：由电脑和手机两张证书一起算。中间有人冒充，两边看到的就不一样
pub fn pair_code(mac_fp: &str, phone_fp: &str) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, format!("yade-pair:{mac_fp}:{phone_fp}").as_bytes());
    let h: String = d.as_ref().iter().take(12).map(|b| format!("{b:02X}")).collect();
    h.as_bytes().chunks(4).map(|x| String::from_utf8_lossy(x).to_string()).collect::<Vec<_>>().join(" ")
}

// ---------- 扫码：二维码里带一个只有这台电脑和扫码的手机知道的一次性密钥（不经过中转） ----------

static QR: Mutex<Option<(String, i64)>> = Mutex::new(None);

pub fn new_secret() -> Result<String, String> {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut b).map_err(|_| "生成不了随机数".to_string())?;
    let s: String = b.iter().map(|x| format!("{x:02x}")).collect();
    *QR.lock().unwrap() = Some((s.clone(), yade_core::now_ms() + QR_MS));
    Ok(s)
}

/// 手机带着密钥来：对上就认下这部手机。用一次就作废
pub fn pair(fp: Option<&str>, name: &str, secret: &str) -> Result<(), String> {
    let fp = fp.ok_or("手机没有带身份证书，先更新手机 App")?;
    let mut qr = QR.lock().unwrap();
    let (want, until) = qr.clone().ok_or("二维码已过期或已使用，请在电脑上重新生成")?;
    // 比较摘要：花的时间跟猜对几位无关
    let h = |s: &str| ring::digest::digest(&ring::digest::SHA256, s.as_bytes()).as_ref().to_vec();
    if yade_core::now_ms() > until || h(&want) != h(secret) {
        return Err("二维码已过期或已使用，请在电脑上重新生成".into());
    }
    *qr = None;
    let _g = LOCK.lock().unwrap();
    let mut b = load();
    b.set(fp, name, "ok", yade_core::now_ms());
    save(&b)
}

// ---------- TLS：要手机出示证书并证明手里有私钥；是不是你的手机由名单决定 ----------

#[derive(Debug)]
pub struct AnyPhone(pub Arc<rustls::crypto::CryptoProvider>);

impl ClientCertVerifier for AnyPhone {
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    /// 老版本手机没有证书：握手先过，进不进得来由名单说了算
    fn client_auth_mandatory(&self) -> bool {
        false
    }
    fn verify_client_cert(&self, _cert: &CertificateDer<'_>, _chain: &[CertificateDer<'_>], _now: UnixTime) -> Result<ClientCertVerified, Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, message: &[u8], cert: &CertificateDer<'_>, dss: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strangers_stay_out_once_a_phone_is_trusted() {
        let mut b = Book::default();
        // 刚升级：照旧能用，记下来等你点
        assert_eq!(b.enter(Some("aa"), "我的手机", 1), (Gate::YesForNow, true));
        assert_eq!(b.enter(None, "", 1), (Gate::YesForNow, false));
        b.set("aa", "", "ok", 2);
        assert_eq!(b.enter(Some("aa"), "", 3).0, Gate::Yes);
        // 认过一部以后：没证书的、没见过的都进不来
        assert!(matches!(b.enter(None, "", 3).0, Gate::No(_)));
        assert!(matches!(b.enter(Some("bb"), "x\ny", 3).0, Gate::No(_)));
        assert_eq!(b.phones.last().unwrap().name, "xy");
        // 全移除了也不会变回谁都能进
        b.set("aa", "", "no", 4);
        assert!(matches!(b.enter(Some("aa"), "", 5).0, Gate::No(_)));
        assert!(matches!(b.enter(None, "", 5).0, Gate::No(_)));
    }

    #[test]
    fn knocking_many_times_never_pushes_out_a_trusted_phone() {
        let mut b = Book::default();
        b.set("mine", "", "ok", 1);
        for i in 0..50 {
            b.enter(Some(&format!("x{i}")), "", 2);
        }
        assert_eq!(b.phones.len(), 6);
        assert_eq!(b.enter(Some("mine"), "", 3).0, Gate::Yes);
    }

    #[test]
    fn two_macs_share_one_list() {
        let (mut a, mut b) = (Book::default(), Book::default());
        a.set("p", "手机", "ok", 5);
        b.enter(Some("p"), "手机", 9);
        b.enter(Some("q"), "别的", 9);
        assert!(b.merge(&a) && b.locked);
        assert_eq!(b.enter(Some("p"), "", 10).0, Gate::Yes);
        // 等你点的不带过去
        a.merge(&b);
        assert_eq!(a.phones.len(), 1);
        // 后来移除了：另一台也移除
        a.set("p", "", "no", 20);
        b.merge(&a);
        assert!(matches!(b.enter(Some("p"), "", 21).0, Gate::No(_)));
    }

    #[test]
    fn code_changes_when_either_side_is_someone_else() {
        assert_ne!(pair_code("m", "p"), pair_code("m2", "p"));
        assert_ne!(pair_code("m", "p"), pair_code("m", "p2"));
        assert_eq!(pair_code("m", "p"), "EA25 76F8 4F11 1D00 F8D2 8432");
    }
}
