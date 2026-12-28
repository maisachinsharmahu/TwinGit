//! Signing in to GitHub with a code: shown here, typed on github.com. The app
//! never sees a password and needs no secret of its own.

use crate::error::fail;
use crate::github::{agent, offline};
use crate::Result;
use serde::Serialize;
use serde_json::Value;

/// `repo` is the only way GitHub lets an app read private repositories. It
/// also allows writing, which this app never does; the sign-in page says so.
const RIGHTS: &str = "repo read:org gist";
pub const SITE: &str = "https://github.com";

#[derive(Debug, Serialize)]
pub struct Code {
    /// What the person types.
    pub code: String,
    pub page: String,
    #[serde(skip)]
    pub secret: String,
    /// Seconds between two questions.
    pub every: u64,
    pub ends: u64,
}

pub enum Answer {
    Token(String),
    Wait,
    /// Ask less often: this many seconds from now on.
    Slower(u64),
}

/// Our own client ID, put in while building. Empty in a build from the source.
pub fn client() -> Option<&'static str> {
    option_env!("TWINGIT_GITHUB_CLIENT_ID").filter(|s| !s.is_empty())
}

fn post(url: &str, form: &[(&str, &str)]) -> Result<Value> {
    let a = agent()
        .post(url)
        .header("Accept", "application/json")
        .send_form(form.iter().copied());
    a.map_err(offline)?.into_body().read_json().map_err(offline)
}

pub fn begin(site: &str, client: &str) -> Result<Code> {
    let v = post(
        &format!("{site}/login/device/code"),
        &[("client_id", client), ("scope", RIGHTS)],
    )?;
    let (Some(code), Some(secret)) = (v["user_code"].as_str(), v["device_code"].as_str()) else {
        return fail("GitHub did not give a code. Try again in a minute.");
    };
    Ok(Code {
        code: code.into(),
        secret: secret.into(),
        page: "https://github.com/login/device".into(),
        every: v["interval"].as_u64().unwrap_or(5),
        ends: v["expires_in"].as_u64().unwrap_or(900),
    })
}

pub fn ask(site: &str, client: &str, secret: &str) -> Result<Answer> {
    let v = post(
        &format!("{site}/login/oauth/access_token"),
        &[
            ("client_id", client),
            ("device_code", secret),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ],
    )?;
    if let Some(t) = v["access_token"].as_str() {
        return Ok(Answer::Token(t.into()));
    }
    match v["error"].as_str().unwrap_or("") {
        "authorization_pending" => Ok(Answer::Wait),
        "slow_down" => Ok(Answer::Slower(v["interval"].as_u64().unwrap_or(10))),
        "expired_token" => fail("The code is too old. Start again."),
        "access_denied" => fail("You said no on GitHub."),
        _ => fail("GitHub did not accept the sign-in. Start again."),
    }
}
