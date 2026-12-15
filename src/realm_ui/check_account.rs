//! The live pass of the account screens (`realm --check DIR --login-screen` with
//! `D2R_ACCOUNT_CHECK=1`). CPU and network only: the frames are the check's CPU raster. The piped account is a
//! disposable one the check creates; its password and the new one are never logged. In this order:
//! 1. Create New Account on the sign-in screen;
//! 2. Account Settings: the menu, Get New Password (SID_RESETPASSWORD, the `strAccountRecoverDone` box) and Change
//!    Email (SID_CHANGEEMAIL) before any logon;
//! 3. Change Password: a mismatched verify box (`strpassnotmatch`, nothing is sent), then the real change. 1.14d
//!    signs in after a change; a server that answers the 1.14d client's success differently shows a refusal, and
//!    the new password is then tried on the sign-in screen;
//! 4. the e-mail address request, where the server asks (PvPGN for an account without an address): mismatched
//!    boxes, an invalid address, DON'T REGISTER then CANCEL, then REGISTER (the sign-in ends with no message), and
//!    Log In again, which must not ask again;
//! 5. character select is reached with the new password.
//! Each step logs a `verdict:` line.

use super::*;
use d2r_ui::frontend::account::{AccountEvent, Form, Request};
use d2r_ui::frontend::login::{LoginEvent, Message};

fn stage(front: &mut Frontend) -> Result<&mut login::LoginStage, String> {
    front.login.as_mut().ok_or_else(|| "the sign-in screen closed".to_string())
}

impl Check<'_> {
    pub(super) fn account(&mut self) -> Result<(), String> {
        let Some((account, password)) = self.front.login.as_mut().and_then(|s| s.script.take()) else { return Err("account check: no piped account".into()) };
        let new_password = format!("{}N", password.chars().take(18).collect::<String>());
        // 1. the account (via mandatory-email Create Account form)
        let address = format!("{}@realm.invalid", account.to_lowercase());
        let (server, classic) = (self.server(), self.classic());
        {
            let s = stage(&mut self.front)?;
            s.form.account.set_text(&account);
            s.form.set_password(&password);
            s.event(LoginEvent::CreateAccount);
            if s.account.form.submit().is_some() {
                return Err("account check: create account allowed empty email".into());
            }
            s.account.form.set_text(2, &address);
            let ev = s.account.form.submit().ok_or_else(|| "account check: create account did not submit with valid email".to_string())?;
            s.account.event(ev, &server, &classic);
        }
        self.settle_login("create")?;
        let m = {
            let s = stage(&mut self.front)?;
            if s.account.open { s.account.form.message.clone() } else { s.form.message.clone() }
        };
        self.log.push(format!("verdict: create account: {m:?}"));
        if m != Some(Message::Info("Account created.".into())) {
            return Err(format!("account check: the account was not created: {m:?}"));
        }
        // 2. the menu, Get New Password and Change Email
        stage(&mut self.front)?.event(LoginEvent::AccountSettings);
        self.shot("account-menu.png")?;
        self.account_form(Form::GetNewPassword, &account, &[&address])?;
        self.shot("account-get-new-password.png")?;
        self.account_submit("get new password")?;
        let prompt = stage(&mut self.front)?.account.form.popup_prompt().map(str::to_string);
        self.log.push(format!("verdict: get new password: answer box {prompt:?}"));
        self.shot("account-get-new-password-done.png")?;
        self.account_press(true)?;
        if prompt.as_deref() != Some("@strAccountRecoverDone") {
            return Err(format!("account check: get new password answered {prompt:?}"));
        }
        let other = format!("{}@realm-other.invalid", account.to_lowercase());
        stage(&mut self.front)?.event(LoginEvent::AccountSettings);
        self.account_form(Form::ChangeEmail, &account, &[&address, &other, &address])?;
        self.account_submit_refused("change email, verify differs")?;
        self.account_form(Form::ChangeEmail, &account, &[&address, &other, &other])?;
        self.account_submit("change email")?;
        let open = stage(&mut self.front)?.account.open;
        self.log.push(format!("verdict: change email: sent, form {}", if open { "still open" } else { "closed (1.14d: back to the main menu, no message)" }));
        // 3. Change Password
        stage(&mut self.front)?.event(LoginEvent::AccountSettings);
        self.account_form(Form::ChangePassword, &account, &[&password, &new_password, &format!("{new_password}x")])?;
        self.shot("account-change-password.png")?;
        self.account_submit_refused("change password, verify differs")?;
        self.account_form(Form::ChangePassword, &account, &[&password, &new_password, &new_password])?;
        let signed = self.account_send("change password")?;
        let s = stage(&mut self.front)?;
        let refusal = s.account.form.message.clone();
        if signed {
            self.log.push("verdict: change password: accepted; the sign-in starts with the new password (1.14d)".into());
        } else {
            self.log.push(format!("verdict: change password: the window shows {refusal:?}; the new password is tried on the sign-in screen"));
            self.shot("account-change-password-answer.png")?;
            let s = stage(&mut self.front)?;
            s.account.open = false;
            s.form.set_password(&new_password);
            s.event(LoginEvent::LogIn);
            self.take_login_worker("log in with the new password")?;
        }
        // 4. the address request, where the server asks
        self.wait("sign-in", |f| f.login.as_ref().is_none_or(|s| !s.form.busy || s.account.open))?;
        if self.front.login.as_ref().is_some_and(|s| s.account.open && s.account.form.form == Form::BindEmail) {
            self.log.push("verdict: e-mail request: the server asked; the address form opens".into());
            self.shot("account-bind-email.png")?;
            self.account_typed(&[&address, &other])?;
            self.account_submit_refused("e-mail request, boxes differ")?;
            self.account_typed(&["realm@x", "realm@x"])?;
            self.account_submit_refused("e-mail request, invalid address")?;
            let a = &mut stage(&mut self.front)?.account;
            let e = a.form.cancel();
            let prompt = a.form.popup_prompt().map(str::to_string);
            self.log.push(format!("verdict: DON'T REGISTER asks {prompt:?} (event {e:?})"));
            self.shot("account-bind-email-skip.png")?;
            self.account_press(false)?;
            self.account_typed(&[&other, &other])?;
            let e = stage(&mut self.front)?.account.form.submit();
            if !matches!(e, Some(AccountEvent::Submit(Request::Register(_)))) {
                return Err(format!("account check: REGISTER gave {e:?}"));
            }
            let (server, classic) = (self.server(), self.classic());
            stage(&mut self.front)?.account.event(e.expect("checked"), &server, &classic);
            self.wait("register", |f| f.login.as_ref().is_some_and(|s| !s.form.busy))?;
            let m = stage(&mut self.front)?.form.message.clone();
            self.log.push(format!("verdict: REGISTER: the sign-in ended, message {m:?}"));
            self.shot("account-bind-email-registered.png")?;
            let s = stage(&mut self.front)?;
            s.form.set_password(&new_password);
            s.event(LoginEvent::LogIn);
            self.take_login_worker("log in after REGISTER")?;
            self.wait("sign-in after REGISTER", |f| f.login.as_ref().is_none_or(|s| !s.form.busy || s.account.open))?;
            if self.front.login.as_ref().is_some_and(|s| s.account.open) {
                return Err("account check: the server asked for an address again after REGISTER".into());
            }
        } else {
            self.log.push("verdict: e-mail request: the server did not ask".into());
        }
        // 5. character select
        if let Some(s) = self.front.login.as_ref() {
            return Err(format!("account check: the sign-in with the new password stayed on the screen: {:?}", s.form.message));
        }
        self.wait("character list", |f| f.screen != Screen::Connecting)?;
        self.log.push(format!("verdict: signed in with the new password as {}; screen {:?}", self.front.account, self.front.screen));
        self.shot("account-signed-in.png")?;
        Ok(())
    }

    fn server(&self) -> String {
        self.friend_auth.0.clone()
    }

    fn classic(&self) -> ClassicAuth {
        self.friend_auth.1.clone()
    }

    /// The sign-in screen's own short session (Create Account) until it answers.
    fn settle_login(&mut self, what: &str) -> Result<(), String> {
        let end = Instant::now() + Duration::from_secs(30);
        while stage(&mut self.front)?.busy() {
            if Instant::now() > end {
                return Err(format!("account check: {what}: no answer in 30 s"));
            }
            let st = stage(&mut self.front)?;
            st.poll();
            st.account_poll();
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    /// Opens `form` and types `texts` into its boxes after the account box.
    fn account_form(&mut self, form: Form, account: &str, texts: &[&str]) -> Result<(), String> {
        let a = &mut stage(&mut self.front)?.account;
        a.open = true;
        a.form.open(form, account);
        self.account_typed_from(1, texts)
    }

    fn account_typed(&mut self, texts: &[&str]) -> Result<(), String> {
        self.account_typed_from(0, texts)
    }

    fn account_typed_from(&mut self, first: usize, texts: &[&str]) -> Result<(), String> {
        let f = &mut stage(&mut self.front)?.account.form;
        for (i, t) in texts.iter().enumerate() {
            f.set_text(first + i, t);
            if f.text(first + i) != *t {
                return Err(format!("account check: box {} of {:?} holds {} of {} characters", first + i, f.form, f.text(first + i).chars().count(), t.chars().count()));
            }
        }
        Ok(())
    }

    /// OK on a form whose check must refuse: the refusal box shows, nothing is sent, and it is dismissed.
    fn account_submit_refused(&mut self, what: &str) -> Result<(), String> {
        let f = &mut stage(&mut self.front)?.account.form;
        let e = f.submit();
        let prompt = f.popup_prompt().map(str::to_string);
        self.log.push(format!("verdict: {what}: box {prompt:?}, event {e:?}"));
        self.shot(&format!("account-{}.png", what.replace([',', ' '], "-").replace("--", "-")))?;
        if e.is_some() || prompt.is_none() {
            return Err(format!("account check: {what}: the check did not refuse"));
        }
        self.account_press(true)
    }

    /// OK on a form that sends: the request's answer (or the form's close).
    fn account_submit(&mut self, what: &str) -> Result<(), String> {
        if self.account_send(what)? {
            return Err(format!("account check: {what} started a sign-in"));
        }
        if let Some(Message::Error(e)) = stage(&mut self.front)?.account.form.message.clone() {
            return Err(format!("account check: {what}: {e}"));
        }
        Ok(())
    }

    /// OK on a form that sends, until the request answers; true when it started a sign-in.
    fn account_send(&mut self, what: &str) -> Result<bool, String> {
        let e = stage(&mut self.front)?.account.form.submit().ok_or_else(|| format!("account check: {what}: OK did not submit"))?;
        let (server, classic) = (self.server(), self.classic());
        stage(&mut self.front)?.account.event(e, &server, &classic);
        self.account_wait(what)
    }

    /// Polls the account request until it answers; true when it started a sign-in (taken into `self.worker`).
    fn account_wait(&mut self, what: &str) -> Result<bool, String> {
        let end = Instant::now() + Duration::from_secs(30);
        while stage(&mut self.front)?.account.busy() {
            if Instant::now() > end {
                return Err(format!("account check: {what}: no answer in 30 s"));
            }
            if stage(&mut self.front)?.account_poll() {
                self.take_login_worker(what)?;
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(false)
    }

    fn account_press(&mut self, confirm: bool) -> Result<(), String> {
        let (server, classic) = (self.server(), self.classic());
        let a = &mut stage(&mut self.front)?.account;
        if let Some(e) = a.form.press_popup(confirm) {
            a.event(e, &server, &classic);
        }
        Ok(())
    }

    fn take_login_worker(&mut self, what: &str) -> Result<(), String> {
        self.worker = login::take_worker(&mut self.front).ok_or_else(|| format!("account check: {what}: Log In started no session"))?;
        Ok(())
    }
}
