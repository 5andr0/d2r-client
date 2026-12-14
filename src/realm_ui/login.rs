//! The realm window's Battle.net sign-in screen (lobby).
//!
//! `d2r-client realm` without `--credentials-stdin` opens on this screen (after the start-up logo movie, clientui).
//! The screen is `d2r_ui::frontend::login` (plain black, the Bestiary search box widget, no installed layout).
//! - **Log In** starts the realm worker ([`Worker::spawn`], realm's session owner) with the typed account and
//!   password. A refused or failed sign-in comes back as `Reply::Closed` before `Reply::Account`; the screen stays
//!   with the reason. `Reply::Account` ends the screen, and character select follows from MCP_CHARLIST2 as before.
//! - **Create New Account** runs the BNCS account creation alone on a short session of its own (connect, version
//!   check, SID_CREATEACCOUNT2 or SID_AUTH_ACCOUNTCREATE, close) and shows the server's answer. It does not sign in.
//! - **Save password**: after a successful sign-in the account name is stored in plain text and, when checked, the
//!   password encrypted with Windows DPAPI (`CryptProtectData`, current-user scope, UI forbidden) in the client's
//!   settings folder ([`SAVE_FILE`] under `d2r_options::file::settings_dir`). Unchecked, a saved password is
//!   removed. The password is never logged or printed.
//! - `--credentials-stdin` keeps the console launcher prompts.
//!
//! Answer texts: installed keys where the game has them, else English.
//! - SOURCE (public documentation, BNETDocs SID_CREATEACCOUNT2 0x3D): 1 too short, 2 invalid characters, 3 banned
//!   word, 4 exists (`@strcharfailedduetoname`), 5 still being created, 6 too few alphanumerics.
//! - realmd answers a taken name with
//!   code 1 (also its extension refusals). The screen refuses names under two characters itself
//!   (`@stratleasttwochars`, the installed string) and sends nothing, so a code 1 for a sent name shows the taken-name
//!   text. A code 1 for an extension refusal shows the same text (UNRESOLVED: realmd sends no reason).
//! - SOURCE (public documentation, BNETDocs SID_AUTH_ACCOUNTCREATE 0x52): 4 exists, 9 banned word, 0x0A too few
//!   alphanumerics, 0x0B adjacent punctuation, 0x0C too much punctuation.
//! - SID_CREATEACCOUNT2 codes 7 and 8 mean adjacent or excessive punctuation. SID_AUTH_ACCOUNTCREATE
//!   uses them for a short name or invalid character. Use `BncsSession::logon_type` to choose
//!   the reply type (0 for SID_CREATEACCOUNT2, otherwise NLS).
//! - SOURCE (public documentation, BNETDocs SID_LOGONRESPONSE2 0x3A and SID_AUTH_ACCOUNTLOGON / LOGONPROOF): 1 no
//!   such account (`@straccountdoesnotexist`), 2 wrong password (`@strwrongpassword`), 6 closed (with the server's
//!   reason).
//! - A connection failure shows `@strcantconnectserver`; the success of a creation has no key: "Account created."

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use d2r_ui::assets::Assets;
use d2r_ui::frontend::login::{self, Login, LoginEvent, Message};
use d2r_ui::frontend::text_input::TextKey;
use d2r_ui::frontend::tree::Tree;
use d2r_ui::ui::Ui;
use d2_bnet::bncs_server::{account_create as ac, logon};
use d2_bnet::session::{BncsSession, ClassicAuth, Config, RealmError};

use super::account::{AccountStage, Then};
use super::worker::CloseCause;
use super::{Frontend, Reply, Worker};

/// The saved sign-in, in the settings folder (module note).
pub const SAVE_FILE: &str = "realm-login1300.json";
/// DPAPI optional entropy: ties the blob to this use (a blob from another program does not decrypt here).
const ENTROPY: &[u8] = b"d2rvs realm login1300";

/// The sign-in screen's state between frames.
pub struct LoginStage {
    pub form: Login,
    tree: Tree,
    server: String,
    classic: ClassicAuth,
    /// the account a sign-in is under way for
    signing_in: Option<String>,
    /// the worker a Log In started, for the host to take ([`take_worker`])
    worker: Option<Worker>,
    /// a Create New Account under way: its answer
    creating: Option<Receiver<Result<(), String>>>,
    /// the settings folder for [`SAVE_FILE`]; None: nothing is saved
    save_dir: Option<PathBuf>,
    /// the headless check's account and password (from the launcher pipe), typed in by `lobby_check`
    pub(super) script: Option<(String, String)>,
    /// Account Settings and the e-mail address request (`account`)
    pub(super) account: AccountStage,
}

impl LoginStage {
    pub(super) fn new(assets: &Assets, server: &str, classic: ClassicAuth, save_dir: Option<PathBuf>) -> Result<Self, String> {
        let saved = save_dir.as_deref().and_then(|d| load(d, server));
        let form = match &saved {
            Some(s) => Login::new(&s.account, s.password.as_deref()),
            None => Login::default(),
        };
        Self::with_form(assets, server, classic, save_dir, form)
    }

    /// Build a sign-in after the realm session has ended. The account name is the only prefill.
    pub(super) fn recover(assets: &Assets, server: &str, classic: ClassicAuth, account: &str, reason: &str) -> Result<Self, String> {
        let mut form = Login::new(account, None);
        form.message = Some(Message::Error(reason.into()));
        let save_dir = d2r_ui::options::store::file::settings_dir();
        Self::with_form(assets, server, classic, save_dir, form)
    }

    fn with_form(assets: &Assets, server: &str, classic: ClassicAuth, save_dir: Option<PathBuf>, form: Login) -> Result<Self, String> {
        Ok(Self { form, tree: login::layout(assets)?, server: server.into(), classic, signing_in: None, worker: None, creating: None, save_dir, script: None, account: AccountStage::new(assets)? })
    }

    /// One screen event (the window's or the check's).
    pub(super) fn event(&mut self, e: LoginEvent) -> bool {
        match e {
            LoginEvent::Quit => return true,
            LoginEvent::LogIn if self.form.can_submit() => {
                let account = self.form.account.text().to_string();
                self.form.busy = true;
                self.form.message = Some(Message::Info("@strConnecting".into()));
                let worker = Worker::spawn(self.server.clone(), account.clone(), self.form.take_password(), false, self.classic.clone());
                self.account.commands = Some(worker.commands.clone()); // The e-mail address request's answer
                self.account.registered = false;
                self.worker = Some(worker);
                self.signing_in = Some(account);
            }
            LoginEvent::CreateAccount if self.form.can_submit() && self.form.account.text().chars().count() < 2 => {
                self.form.message = Some(Message::Error("@stratleasttwochars".into())); // checked here; nothing is sent
            }
            LoginEvent::CreateAccount if self.form.can_submit() => {
                let (server, account, password, classic) = (self.server.clone(), self.form.account.text().to_string(), self.form.take_password(), self.classic.clone());
                let (tx, rx) = mpsc::channel();
                self.form.busy = true;
                self.form.message = Some(Message::Info("@strConnecting".into()));
                let spawned = std::thread::Builder::new().name("lobby account create".into()).spawn(move || {
                    let _ = tx.send(create_account(&server, &account, password, classic));
                });
                match spawned {
                    Ok(_) => self.creating = Some(rx),
                    Err(e) => {
                        self.form.busy = false;
                        self.form.message = Some(Message::Error(format!("The account creation could not start: {e}")));
                    }
                }
            }
            LoginEvent::AccountSettings => self.account.open_menu(self.form.account.text()),
            LoginEvent::LogIn | LoginEvent::CreateAccount => {}
        }
        false
    }

    /// The account creation's answer, once it is there.
    pub(super) fn poll(&mut self) {
        let Some(rx) = &self.creating else { return };
        let answer = match rx.try_recv() {
            Ok(a) => a,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("The account creation ended without an answer.".into()),
        };
        self.creating = None;
        self.form.busy = false;
        self.form.message = Some(match answer {
            Ok(()) => Message::Info("Account created.".into()),
            Err(e) => Message::Error(e),
        });
    }

    /// True while a request is under way.
    pub(super) fn busy(&self) -> bool {
        self.form.busy || self.account.busy() // Account requests
    }

    pub(super) fn server(&self) -> &str {
        &self.server
    }

    /// Where a successful sign-in is saved (None: not saved).
    pub(super) fn save_dir(&self) -> Option<&Path> {
        self.save_dir.as_deref()
    }

    pub(super) fn draw(&mut self, ui: &mut Ui<'_>, keys: &[TextKey]) -> bool {
        self.poll();
        // An open account form draws instead of the sign-in form; a password change signs in
        if self.account_poll() {
            return false;
        }
        if self.account.open {
            let (server, classic) = (self.server.clone(), self.classic.clone());
            self.account.draw(ui, keys, &server, &classic);
            return false;
        }
        let tree = std::mem::replace(&mut self.tree, Tree { file: String::new(), nodes: Vec::new() });
        let e = self.form.draw(ui, &tree, keys);
        self.tree = tree;
        e.is_some_and(|e| self.event(e))
    }

    /// Finish an account request and report whether sign-in started this frame.
    /// A successful password change starts sign-in with the new password.
    pub(super) fn account_poll(&mut self) -> bool {
        match self.account.poll() {
            Then::Stay => false,
            Then::SignIn(account, password) => {
                self.form.account.set_text(&account);
                self.form.set_password(&password);
                drop(password);
                self.event(LoginEvent::LogIn);
                true
            }
        }
    }

    /// After `Reply::Account`: the account in plain text, the password with DPAPI or removed (module note).
    fn save(&self) -> Result<Option<PathBuf>, String> {
        let Some(dir) = &self.save_dir else { return Ok(None) };
        let password = if self.form.save_password { Some(self.form.take_password()) } else { None };
        store(dir, &self.server, self.form.account.text(), password.as_deref()).map(Some)
    }
}

/// The realm window's start: the earlier path with `--credentials-stdin` (`creds`, unless `screen`), else the sign-in
/// screen and a worker that waits for it. `screen` with `creds`: the headless check types them into the screen.
pub(super) fn start(assets: &Assets, server: &str, creds: Option<(String, String)>, create_account: bool, classic: ClassicAuth, screen: bool) -> Result<(Worker, Option<LoginStage>), String> {
    match creds {
        Some((account, password)) if !screen => Ok((Worker::spawn(server.into(), account, password, create_account, classic), None)),
        script => {
            // the headless check saves only into a moved settings folder (`D2R_SETTINGS_DIR`), never the user's
            let check = script.is_some();
            let moved = std::env::var_os(d2r_ui::options::store::file::DIR_ENV).is_some_and(|d| !d.is_empty());
            let save_dir = (!check || moved).then(d2r_ui::options::store::file::settings_dir).flatten();
            let mut stage = LoginStage::new(assets, server, classic, save_dir)?;
            stage.script = script;
            Ok((idle_worker(), Some(stage)))
        }
    }
}

/// A worker with no session: its replies end at once and its commands go nowhere (until Log In starts one).
pub(super) fn idle_worker() -> Worker {
    let (commands, _) = mpsc::channel();
    let (_, replies) = mpsc::channel();
    Worker { commands, replies, thread: None }
}

/// The sign-in screen while it is open; true when it drew the frame.
pub(super) fn draw(front: &mut Frontend, ui: &mut Ui<'_>, keys: &[TextKey]) -> bool {
    let Some(stage) = front.login.as_mut() else { return false };
    if stage.draw(ui, keys) {
        front.exit = true;
    }
    true
}

/// The replies of a sign-in under way. A failure before `Reply::Account` stays on
/// the screen with its reason; `Reply::Account` saves the sign-in and closes the screen. None: the reply was taken.
pub(super) fn reply(front: &mut Frontend, r: Reply) -> Option<Reply> {
    let Some(stage) = front.login.as_mut() else { return Some(r) };
    if stage.signing_in.is_none() {
        return Some(r);
    }
    match r {
        Reply::Closed(why, cause) => {
            stage.signing_in = None;
            stage.form.busy = false;
            stage.form.clear_password();
            // After REGISTER the sign-in ends with no message (account module note)
            stage.account.commands = None;
            stage.account.open = false;
            stage.form.message = if std::mem::take(&mut stage.account.registered) { None } else { Some(Message::Error(sign_in_text(&why, &cause))) };
            None
        }
        Reply::Email(r) => {
            stage.account.email_reply(r);
            None
        }
        Reply::Status(s) => {
            stage.form.message = Some(Message::Info(s.clone()));
            Some(Reply::Status(s))
        }
        Reply::Account(a) => {
            match stage.save() {
                Ok(Some(path)) => eprintln!("realm: sign-in saved to {} (password {})", path.display(), if stage.form.save_password { "encrypted with DPAPI" } else { "not saved" }),
                Ok(None) => {}
                Err(e) => eprintln!("realm: the sign-in was not saved: {e}"),
            }
            stage.form.clear_password();
            stage.account.commands = None;
            front.login = None;
            Some(Reply::Account(a))
        }
        other => Some(other),
    }
}

/// The worker a Log In started.
pub(super) fn take_worker(front: &mut Frontend) -> Option<Worker> {
    front.login.as_mut().and_then(|s| s.worker.take())
}

/// The BNCS account creation alone (module note): Ok when the server created the account.
fn create_account(server: &str, account: &str, password: String, classic: ClassicAuth) -> Result<(), String> {
    let run = || -> Result<(), (RealmError, bool)> {
        let mut config = Config::resolve(server).map_err(|e| (e, false))?;
        config.classic = classic;
        let mut bncs = BncsSession::connect(config).map_err(|e| (e, false))?;
        let nls = bncs.logon_type() != 0; // 0 selects SID_CREATEACCOUNT2, otherwise SID_AUTH_ACCOUNTCREATE.
        bncs.create_account(account, &password).map(|_| ()).map_err(|e| (e, nls))
    };
    run().map_err(|(e, nls)| create_text(&e, nls))
}

/// `nls`: the session's logon type is NLS (SID_AUTH_ACCOUNTCREATE), where codes 7 and 8 mean other things.
fn create_text(e: &RealmError, nls: bool) -> String {
    match e {
        // A refused version check, whose codes overlap the account-creation codes
        RealmError::Refused { step: "version check", .. } => super::worker::describe(e),
        RealmError::Refused { code, .. } => match *code {
            ac::NLS_NAME_TOO_SHORT if nls => "@stratleasttwochars".into(),
            ac::NLS_INVALID_CHARACTERS if nls => "The account name contains invalid characters.".into(),
            ac::ADJACENT_PUNCTUATION => "The account name contains adjacent punctuation.".into(),
            ac::TOO_MUCH_PUNCTUATION => "The account name contains too much punctuation.".into(),
            // 1: BNETDocs "too short", realmd "name taken"; names under two characters are not sent (module note)
            ac::NAME_TOO_SHORT | ac::EXISTS => "@strcharfailedduetoname".into(),
            ac::INVALID_CHARACTERS => "The account name contains invalid characters.".into(),
            ac::BANNED_WORD | ac::NLS_BANNED_WORD => "The account name contains a banned word.".into(),
            ac::STILL_BEING_CREATED => "The account is still being created.".into(),
            ac::TOO_FEW_ALPHANUMERICS | ac::NLS_TOO_FEW_ALPHANUMERICS => "The account name has too few letters or digits.".into(),
            ac::NLS_ADJACENT_PUNCTUATION => "The account name contains adjacent punctuation.".into(),
            ac::NLS_TOO_MUCH_PUNCTUATION => "The account name contains too much punctuation.".into(),
            _ => super::worker::describe(e),
        },
        RealmError::Io(_) | RealmError::Timeout { .. } | RealmError::Closed => "@strcantconnectserver".into(),
        other => super::worker::describe(other),
    }
}

/// The text of a failed sign-in (`worker::describe` of the session's error).
fn sign_in_text(why: &str, cause: &CloseCause) -> String {
    match cause {
        CloseCause::AccountLogon { code: logon::NO_ACCOUNT, .. } => "@straccountdoesnotexist".into(),
        CloseCause::AccountLogon { code: logon::WRONG_PASSWORD, .. } => "@strwrongpassword".into(),
        CloseCause::AccountLogon { code: logon::CLOSED, info } => format!("This account has been closed. {}", info.as_deref().unwrap_or("")).trim_end().to_string(),
        CloseCause::Connection => "@strcantconnectserver".into(),
        _ => why.to_string(),
    }
}

/// One server's saved sign-in.
#[derive(Debug, PartialEq, Eq)]
pub struct Saved {
    pub account: String,
    pub password: Option<String>,
}

fn path(dir: &Path) -> PathBuf {
    dir.join(SAVE_FILE)
}

/// The saved sign-in for `server`; a password that does not decrypt (another user, another machine) is dropped.
pub fn load(dir: &Path, server: &str) -> Option<Saved> {
    let text = std::fs::read_to_string(path(dir)).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let entry = v.get("servers")?.get(server)?;
    let account = entry.get("account")?.as_str()?.to_string();
    let password = entry.get("password_dpapi").and_then(|p| p.as_str()).and_then(|hex| {
        let blob = from_hex(hex)?;
        match dpapi::unprotect(&blob) {
            Ok(bytes) => String::from_utf8(bytes).ok(),
            Err(e) => {
                eprintln!("realm: the saved password could not be decrypted ({e}); type it again");
                None
            }
        }
    });
    Some(Saved { account, password })
}

/// Stores `server`'s sign-in (module note) and returns the file.
pub fn store(dir: &Path, server: &str, account: &str, password: Option<&str>) -> Result<PathBuf, String> {
    let file = path(dir);
    let mut v: serde_json::Value = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| serde_json::json!({}));
    if !v.get("servers").is_some_and(serde_json::Value::is_object) {
        v["servers"] = serde_json::json!({});
    }
    let mut entry = serde_json::json!({ "account": account });
    if let Some(p) = password {
        entry["password_dpapi"] = serde_json::Value::String(to_hex(&dpapi::protect(p.as_bytes())?));
    }
    v["servers"][server] = entry;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    std::fs::write(&file, text).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(file)
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// Windows DPAPI, current-user scope (module note).
pub mod dpapi {
    #[cfg(windows)]
    use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
    #[cfg(windows)]
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

    #[cfg(windows)]
    fn call(data: &[u8], protect: bool) -> Result<Vec<u8>, String> {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let entropy = CRYPT_INTEGER_BLOB { cbData: super::ENTROPY.len() as u32, pbData: super::ENTROPY.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        // SAFETY: the input blobs point at live slices for the call; the output blob is LocalAlloc'd by the system,
        // copied out and freed once.
        let ok = unsafe {
            if protect {
                CryptProtectData(&input, std::ptr::null(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            } else {
                CryptUnprotectData(&input, std::ptr::null_mut(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            }
        };
        if ok == 0 {
            let code = unsafe { GetLastError() };
            return Err(format!("{} failed (Windows error {code})", if protect { "CryptProtectData" } else { "CryptUnprotectData" }));
        }
        let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
        unsafe { LocalFree(out.pbData as _) };
        Ok(bytes)
    }

    /// Encrypts for the current Windows user.
    pub fn protect(data: &[u8]) -> Result<Vec<u8>, String> {
        #[cfg(windows)]
        return call(data, true);
        #[cfg(not(windows))]
        {
            let _ = data;
            Err("Save password needs Windows DPAPI".into())
        }
    }

    /// Decrypts a [`protect`] blob of the current Windows user.
    pub fn unprotect(blob: &[u8]) -> Result<Vec<u8>, String> {
        #[cfg(windows)]
        return call(blob, false);
        #[cfg(not(windows))]
        {
            let _ = blob;
            Err("Save password needs Windows DPAPI".into())
        }
    }
}

#[cfg(test)]
pub(super) fn bare_login(server: &str) -> LoginStage {
    LoginStage {
        form: Login::default(),
        tree: Tree { file: String::new(), nodes: Vec::new() },
        server: server.into(),
        classic: ClassicAuth::default(),
        signing_in: None,
        worker: None,
        creating: None,
        save_dir: None,
        script: None,
        account: AccountStage::empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::worker;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lobby-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trip_and_the_file_holds_no_plain_password() {
        let secret = "Pässw0rd-lobby";
        let blob = dpapi::protect(secret.as_bytes()).expect("protect");
        assert!(!blob.windows(secret.len()).any(|w| w == secret.as_bytes()));
        assert_eq!(dpapi::unprotect(&blob).expect("unprotect"), secret.as_bytes());
        // another entropy or a changed blob does not decrypt
        let mut bad = blob.clone();
        let last = bad.len() - 1;
        bad[last] ^= 0x55;
        assert!(dpapi::unprotect(&bad).is_err());

        let dir = temp("save");
        store(&dir, "realm.test", "acc", Some(secret)).expect("store");
        store(&dir, "other", "acc2", None).expect("store");
        let text = std::fs::read_to_string(dir.join(SAVE_FILE)).unwrap();
        assert!(!text.contains(secret) && !text.contains(&to_hex(secret.as_bytes())), "plain password in the file");
        assert!(text.contains("\"acc\""));
        assert_eq!(load(&dir, "realm.test"), Some(Saved { account: "acc".into(), password: Some(secret.into()) }));
        assert_eq!(load(&dir, "other"), Some(Saved { account: "acc2".into(), password: None }));
        // unchecking Save password removes it
        store(&dir, "realm.test", "acc", None).expect("store");
        assert_eq!(load(&dir, "realm.test"), Some(Saved { account: "acc".into(), password: None }));
        assert_eq!(load(&dir, "missing"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn answer_texts() {
        let text = |e: RealmError| sign_in_text(&worker::describe(&e), &CloseCause::of(&e));
        let refused_logon = |code, info: Option<&str>| RealmError::Refused { step: "account logon", code, info: info.map(Into::into) };
        assert_eq!(text(refused_logon(logon::WRONG_PASSWORD, None)), "@strwrongpassword");
        assert_eq!(text(refused_logon(logon::NO_ACCOUNT, None)), "@straccountdoesnotexist");
        assert_eq!(text(refused_logon(logon::CLOSED, Some("banned"))), "This account has been closed. banned");
        assert_eq!(text(refused_logon(logon::CLOSED, None)), "This account has been closed.");
        assert_eq!(text(RealmError::Io(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))), "@strcantconnectserver");
        assert_eq!(text(RealmError::Timeout { step: "account logon" }), "@strcantconnectserver");
        assert_eq!(text(RealmError::Closed), "@strcantconnectserver");
        // the same code at another step is the worker's text
        let realm = RealmError::Refused { step: "realm logon", code: 2, info: None };
        assert_eq!(text(realm), "The realm refused the realm logon (code 0x02).");
        // an installed notice text does not hide a connection failure
        assert_eq!(sign_in_text("Connection lost", &CloseCause::Connection), "@strcantconnectserver");
        let refused = |code| RealmError::Refused { step: "account creation", code, info: None };
        assert_eq!(create_text(&refused(4), false), "@strcharfailedduetoname");
        assert_eq!(create_text(&refused(1), false), "@strcharfailedduetoname");
        assert_eq!(create_text(&refused(7), false), "The account name contains adjacent punctuation.");
        assert_eq!(create_text(&refused(8), false), "The account name contains too much punctuation.");
        assert_eq!(create_text(&refused(7), true), "@stratleasttwochars");
        assert_eq!(create_text(&refused(8), true), "The account name contains invalid characters.");
        assert_eq!(create_text(&refused(0x30), false), "The realm refused the account creation (code 0x30).");
        assert_eq!(create_text(&RealmError::Closed, false), "@strcantconnectserver");
        // A refused version check with a low code is not an account-name refusal
        let version = RealmError::Refused { step: "version check", code: 1, info: None };
        assert_eq!(create_text(&version, false), "The realm did not accept this client's Diablo II 1.14d version answer. (code 0x001)");
        assert_eq!(text(RealmError::Refused { step: "version check", code: 0x200, info: None }), "The realm asks for a valid classic CD key. This client does not send CD keys. (code 0x200)");
    }

    /// The screen's state flow over the realm worker's replies (no server: the replies are fed in).
    #[test]
    fn state_flow_failure_stays_success_closes() {
        use super::super::{Frontend, Screen};
        let mut f = Frontend { login: Some(bare_login("realm.test")), ..Frontend::default() };
        // nothing typed: Log In and Create New Account start nothing
        let st = f.login.as_mut().unwrap();
        assert!(!st.event(LoginEvent::LogIn) && !st.event(LoginEvent::CreateAccount));
        assert!(st.worker.is_none() && st.creating.is_none() && !st.busy());
        assert!(st.event(LoginEvent::Quit));
        // a one-character name is refused on the screen; no session starts
        st.form.account.set_text("a");
        st.form.set_password("pw");
        assert!(!st.event(LoginEvent::CreateAccount));
        assert!(st.creating.is_none() && !st.busy());
        assert_eq!(st.form.message, Some(Message::Error("@stratleasttwochars".into())));
        st.form.account.set_text("");
        st.form.clear_password();
        // a sign-in under way (as Log In leaves it)
        let under_way = |f: &mut Frontend| {
            let st = f.login.as_mut().unwrap();
            st.form.account.set_text("acc");
            st.form.set_password("pw");
            st.form.busy = true;
            st.signing_in = Some("acc".into());
        };
        under_way(&mut f);
        f.reply(Reply::Status("Connecting to realm.test".into()));
        assert_eq!(f.login.as_ref().unwrap().form.message, Some(Message::Info("Connecting to realm.test".into())));
        let wrong = RealmError::Refused { step: "account logon", code: logon::WRONG_PASSWORD, info: None };
        f.reply(Reply::Closed(worker::describe(&wrong), CloseCause::of(&wrong)));
        let st = f.login.as_ref().expect("a refused sign-in stays on the screen");
        assert_eq!((st.busy(), st.form.message.clone()), (false, Some(Message::Error("@strwrongpassword".into()))));
        assert!(f.notice.is_none() && f.screen == Screen::Connecting && !f.exit);
        // the right password: Account closes the screen, the list opens character select
        under_way(&mut f);
        f.reply(Reply::Motd(String::new()));
        assert!(f.login.is_some());
        f.reply(Reply::Account("acc".into()));
        assert!(f.login.is_none());
        assert_eq!(f.account, "acc");
        f.reply(Reply::Characters(Vec::new()));
        assert_eq!(f.screen, Screen::Select);
        // with no screen, replies pass unchanged (the --credentials-stdin path)
        let mut f = Frontend::default();
        f.reply(Reply::Closed("gone".into(), CloseCause::Other));
        assert_eq!(f.screen, Screen::Closed);
    }

    #[test]
    fn news_motd_draws_mixed_colours_across_lines_after_realm_reply() {
        use super::super::{Frontend, GameReader, Input, Layouts, Overlay, Screen};
        use d2r_ui::{draw::Tex, frontend::tree};

        d2r_assets::gamefiles::require();
        let mut overlay = Overlay::new(Box::new(GameReader::new().unwrap()), None).unwrap();
        overlay.assets.set_large_font(false);
        crate::ui::menu::configure_realm(&mut overlay);
        let layouts = Layouts::load(&overlay.assets).unwrap();
        let mut front = Frontend { screen: Screen::Select, busy: false, ..Frontend::default() };
        let style = layouts.ribbon.get("MotDBodyText").unwrap().style("style");
        let input = Input { cursor: [-1., -1.], ..Input::default() };
        let mut draw = |news: String| {
            front.reply(Reply::Motd(news));
            front.reply(Reply::RealmMotd("Other".into()));
            let mut ink = Vec::new();
            overlay.custom(&input, 1920, 1080, |ui| {
                front.draw(ui, &layouts, &[]);
                let view = tree::rect(ui, layouts.ribbon.get("MotDScrollView").unwrap(), [0., 0.]);
                for q in &ui.list.quads {
                    let [x, y, w, h] = q.dst;
                    if matches!(q.tex, Tex::Glyphs) && view.contains([x + w / 2., y + h / 2.])
                        && !style.shadow.is_some_and(|(s, _)| s[..3] == q.tint[..3])
                    {
                        ink.push((q.src, q.tint));
                    }
                }
            });
            ink
        };
        // Same atlas, plain reference. Pipe alpha is ignored, the colour crosses CRLF,
        // inline 7 replaces it, and reset returns to the installed ribbon style.
        let mut expected = draw("A\r\nBCD".into());
        assert_eq!(expected.len(), 4);
        assert!(expected.iter().all(|(_, tint)| *tint == style.color));
        expected[0].1 = [54. / 255., 169. / 255., 196. / 255., 1.];
        expected[1].1 = expected[0].1;
        expected[2].1 = [208. / 255., 194. / 255., 125. / 255., 1.];
        let news = d2_bnet::wire::bytes_text(b"|c8036a9C4A\r\nB\xffc7C|rD");
        assert_eq!(draw(news), expected);
    }

    /// The exact Asgard (PvPGN 1.99.7.2.1-PRO) message of the day from a realm
    /// screenshot. No code is drawn as text: the drawn glyphs equal those of the stripped text,
    /// the six template colours and the final white appear in order, and white lasts into the user count.
    /// Writes the CPU raster `realm-motd-asgard.png` (`D2R_UI_DUMP_DIR`, else TEMP) for the visual check.
    #[test]
    fn asgard_motd_draws_its_pipe_colours_and_never_the_codes() {
        use super::super::{Frontend, GameReader, Input, Layouts, Overlay, Screen};
        use d2r_ui::{draw::Tex, frontend::tree};

        const CODED: &str = "|c00FF0000Welcome |c00FF9933to |c0000CCFFthe |c00FF66FFPvPGN Custom |c0000CC00Version \
            |c009999FFPvPGN 1.99.7.2.1-PRO |c00FFFFFF\r\n\r\nThere are currently 1 user(s) in 0 games of Diablo II \
            Lord of Destruction, and 1 user(s) playing 0 games and chatting in 44 channels.";
        d2r_assets::gamefiles::require();
        let mut overlay = Overlay::new(Box::new(GameReader::new().unwrap()), None).unwrap();
        overlay.assets.set_large_font(false);
        crate::ui::menu::configure_realm(&mut overlay);
        let layouts = Layouts::load(&overlay.assets).unwrap();
        let mut front = Frontend { screen: Screen::Select, busy: false, ..Frontend::default() };
        let style = layouts.ribbon.get("MotDBodyText").unwrap().style("style");
        let input = Input { cursor: [-1., -1.], ..Input::default() };
        let mut draw = |news: &str| {
            front.reply(Reply::Motd(news.into()));
            let mut ink = Vec::new();
            let out = overlay.custom(&input, 1920, 1080, |ui| {
                front.draw(ui, &layouts, &[]);
                let view = tree::rect(ui, layouts.ribbon.get("MotDScrollView").unwrap(), [0., 0.]);
                for q in &ui.list.quads {
                    let [x, y, w, h] = q.dst;
                    if matches!(q.tex, Tex::Glyphs) && view.contains([x + w / 2., y + h / 2.])
                        && !style.shadow.is_some_and(|(s, _)| s[..3] == q.tint[..3])
                    {
                        ink.push((q.src, q.tint));
                    }
                }
            });
            (ink, out.list)
        };
        let plain: String = {
            let mut rest = CODED;
            let mut s = String::new();
            while let Some(c) = rest.chars().next() {
                if let Some(after) = rest.strip_prefix("|c") {
                    rest = &after[8..];
                    continue;
                }
                s.push(c);
                rest = &rest[c.len_utf8()..];
            }
            s
        };
        assert!(!plain.contains('|'));
        let (reference, _) = draw(&plain);
        let (coloured, list) = draw(CODED);
        assert!(reference.len() > 40, "the message of the day draws: {} glyphs", reference.len());
        let glyphs: Vec<_> = coloured.iter().map(|(src, _)| *src).collect();
        let plain_glyphs: Vec<_> = reference.iter().map(|(src, _)| *src).collect();
        assert_eq!(glyphs, plain_glyphs, "the same glyphs as the stripped text: no code is drawn");
        let rgb = |v: u32| [((v >> 16) & 0xFF) as f32 / 255., ((v >> 8) & 0xFF) as f32 / 255., (v & 0xFF) as f32 / 255., 1.];
        let expected: Vec<[f32; 4]> =
            [0xFF0000, 0xFF9933, 0x00CCFF, 0xFF66FF, 0x00CC00, 0x9999FF, 0xFFFFFF].into_iter().map(rgb).collect();
        let mut order: Vec<[f32; 4]> = Vec::new();
        for (_, tint) in &coloured {
            if order.last() != Some(tint) {
                order.push(*tint);
            }
        }
        assert_eq!(order, expected, "each template colour once, in order, then white to the end");
        let dir = std::env::var_os("D2R_UI_DUMP_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("realm-motd-asgard.png");
        d2r_ui::frontend::write_png(&path, &list, overlay.glyphs(), 1920, 1080).expect("png");
        println!("realm-color-codes: CPU raster {}", path.display());
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(from_hex(&to_hex(&[0, 1, 0xab, 0xff])), Some(vec![0, 1, 0xab, 0xff]));
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
    }
}
