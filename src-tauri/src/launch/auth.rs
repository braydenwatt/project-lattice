use super::{Coordinator, Phase};
use anyhow::{bail, ensure, Context, Result};
use reqwest::blocking::{Client, RequestBuilder};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prompt {
    pub user_code: String,
    pub verification_uri: String,
}

#[derive(Deserialize)]
struct Device {
    user_code: String,
    verification_uri: String,
    device_code: String,
    expires_in: u64,
    interval: u64,
}

#[derive(Clone)]
pub struct Account {
    pub name: String,
    pub id: String,
    pub token: String,
    pub client_id: String,
    pub xuid: String,
    pub(super) expires_at: Instant,
}

impl Account {
    pub fn valid(&self, client: &str) -> bool {
        self.client_id == client && self.expires_at > Instant::now() + Duration::from_secs(60)
    }
}

pub fn client_id() -> Result<String> {
    let value = std::env::var("STRATA_MICROSOFT_CLIENT_ID").ok()
        .or_else(|| option_env!("STRATA_MICROSOFT_CLIENT_ID").map(str::to_owned))
        .context("Project Lattice needs its own Microsoft client ID approved for Minecraft Java access. See the launcher setup guide.")?;
    ensure!(
        uuid::Uuid::parse_str(&value).is_ok_and(|id| !id.is_nil()),
        "Project Lattice’s Microsoft client ID is invalid."
    );
    Ok(value)
}

const LOGIN: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0";
const MC: &str = "https://api.minecraftservices.com";

pub fn sign_in(http: &Client, client_id: String, job: &Coordinator) -> Result<Account> {
    let device: Device = response(
        http.post(format!("{LOGIN}/devicecode")).form(&[
            ("client_id", client_id.as_str()),
            ("scope", "XboxLive.signin"),
        ]),
        "Microsoft device sign-in",
    )?;
    ensure!(
        device.verification_uri == "https://www.microsoft.com/link"
            || device.verification_uri == "https://microsoft.com/devicelogin"
            || device.verification_uri == "https://www.microsoft.com/devicelogin",
        "Microsoft returned an unrecognized sign-in address."
    );
    job.update(Phase::SigningIn, "Microsoft OAuth device authorization succeeded (HTTP 200). Complete sign-in in your browser.");
    job.set_prompt(Some(Prompt {
        user_code: device.user_code,
        verification_uri: device.verification_uri,
    }));
    let access_token = poll_token(
        http,
        &client_id,
        &device.device_code,
        device.expires_in,
        device.interval,
        job,
    );
    job.set_prompt(None);
    let access_token = access_token?;
    job.update(
        Phase::SigningIn,
        "Microsoft OAuth token exchange succeeded.",
    );
    let xbox: Value = response(http.post("https://user.auth.xboxlive.com/user/authenticate")
        .header("x-xbl-contract-version", "1")
        .json(&json!({
            "RelyingParty": "http://auth.xboxlive.com", "TokenType": "JWT",
            "Properties": {"AuthMethod":"RPS","SiteName":"user.auth.xboxlive.com","RpsTicket":format!("d={access_token}")}
        })), "Xbox Live authentication")?;
    job.check()?;
    let token = xbox["Token"]
        .as_str()
        .context("Xbox did not return a user token.")?;
    job.update(Phase::SigningIn, "Xbox Live authentication succeeded.");
    let xsts: Value = response(
        http.post("https://xsts.auth.xboxlive.com/xsts/authorize")
            .header("x-xbl-contract-version", "1")
            .json(&json!({
                "RelyingParty":"rp://api.minecraftservices.com/","TokenType":"JWT",
                "Properties":{"SandboxId":"RETAIL","UserTokens":[token]}
            })),
        "XSTS authorization",
    )?;
    let hash = xsts["DisplayClaims"]["xui"][0]["uhs"]
        .as_str()
        .context("Xbox did not return a user identity.")?;
    let xuid = xsts["DisplayClaims"]["xui"][0]["xid"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let token = xsts["Token"]
        .as_str()
        .context("Xbox did not return Minecraft authorization.")?;
    job.update(Phase::SigningIn, "XSTS authorization succeeded.");
    let reply = http
        .post(format!("{MC}/authentication/login_with_xbox"))
        .json(&json!({"identityToken":format!("XBL3.0 x={hash};{token}")}))
        .send()
        .map_err(|_| anyhow::anyhow!("Minecraft Services could not be reached."))?;
    let minecraft: Value = checked_response(reply, "Minecraft Services authentication")?;
    let token = minecraft["access_token"]
        .as_str()
        .context("Minecraft Services did not return an access token.")?
        .to_owned();
    let duration = minecraft["expires_in"]
        .as_u64()
        .context("Minecraft Services did not return a token expiry.")?;
    job.update(
        Phase::SigningIn,
        "Minecraft Services authentication succeeded.",
    );
    job.check()?;
    let ownership: Value = response(
        http.get(format!("{MC}/entitlements/mcstore"))
            .bearer_auth(&token),
        "Minecraft ownership verification",
    )?;
    ensure!(
        ownership["items"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| {
                matches!(
                    item["name"].as_str(),
                    Some("game_minecraft" | "product_minecraft")
                )
            })),
        "This Microsoft account did not return an entitlement for Minecraft: Java Edition."
    );
    job.update(
        Phase::SigningIn,
        "Minecraft Java ownership verification succeeded.",
    );
    let profile: Value = response(
        http.get(format!("{MC}/minecraft/profile"))
            .bearer_auth(&token),
        "Minecraft Java profile verification",
    )?;
    let id = profile["id"]
        .as_str()
        .filter(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        .context("This account has no valid Minecraft Java profile ID.")?
        .to_owned();
    let name = profile["name"]
        .as_str()
        .filter(|n| {
            !n.is_empty()
                && n.len() <= 16
                && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .context("This account has no valid Minecraft Java player name.")?
        .to_owned();
    job.update(
        Phase::SigningIn,
        "Minecraft Java profile retrieval succeeded.",
    );
    Ok(Account {
        name,
        id,
        token,
        client_id,
        xuid,
        expires_at: Instant::now() + Duration::from_secs(duration.min(86400)),
    })
}

fn poll_token(
    http: &Client,
    id: &str,
    code: &str,
    expires: u64,
    interval: u64,
    job: &Coordinator,
) -> Result<String> {
    let end = Instant::now() + Duration::from_secs(expires.min(900));
    let mut delay = Duration::from_secs(interval.max(1));
    while Instant::now() < end {
        let next = Instant::now() + delay;
        while Instant::now() < next && Instant::now() < end {
            job.check()?;
            thread::sleep(Duration::from_millis(200));
        }
        if Instant::now() >= end {
            break;
        }
        let reply = http
            .post(format!("{LOGIN}/token"))
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", id),
                ("device_code", code),
            ])
            .send()
            .map_err(|_| {
                anyhow::anyhow!("Microsoft OAuth token exchange could not reach the service.")
            })?;
        let status = reply.status();
        let value: Value = reply.json().map_err(|_| {
            anyhow::anyhow!(
                "Microsoft OAuth token exchange returned an invalid response (HTTP {}).",
                status.as_u16()
            )
        })?;
        if let Some(token) = value["access_token"]
            .as_str()
            .filter(|_| status.is_success())
        {
            return Ok(token.to_owned());
        }
        match value["error"].as_str() {
            Some("authorization_pending") => {}
            Some("slow_down") => delay += Duration::from_secs(5),
            _ => {
                return Err(service_error(
                    "Microsoft OAuth token exchange",
                    status,
                    &value,
                ))
            }
        }
    }
    bail!("Microsoft sign-in expired. Press Play to start a new sign-in.")
}

fn response<T: DeserializeOwned>(request: RequestBuilder, stage: &str) -> Result<T> {
    let response = request
        .send()
        .map_err(|_| anyhow::anyhow!("{stage} could not reach the service."))?;
    checked_response(response, stage)
}

fn checked_response<T: DeserializeOwned>(
    reply: reqwest::blocking::Response,
    stage: &str,
) -> Result<T> {
    let status = reply.status();
    if !status.is_success() {
        let value = reply.json::<Value>().unwrap_or(Value::Null);
        return Err(service_error(stage, status, &value));
    }
    reply.json().map_err(|_| {
        anyhow::anyhow!(
            "{stage} returned an invalid response (HTTP {}).",
            status.as_u16()
        )
    })
}

// Report structured provider codes, never the raw OAuth/Xbox/Minecraft response.
fn service_error(stage: &str, status: reqwest::StatusCode, value: &Value) -> anyhow::Error {
    let mut details = Vec::new();
    if let Some(error) = value["error"].as_str().filter(|error| {
        matches!(
            *error,
            "invalid_client"
                | "unauthorized_client"
                | "invalid_scope"
                | "invalid_request"
                | "invalid_grant"
                | "access_denied"
                | "interaction_required"
                | "authorization_declined"
                | "expired_token"
                | "bad_verification_code"
                | "server_error"
                | "temporarily_unavailable"
                | "FORBIDDEN"
                | "UNAUTHORIZED"
                | "NOT_FOUND"
                | "BAD_REQUEST"
                | "Forbidden"
                | "Unauthorized"
                | "Not Found"
                | "Bad Request"
        )
    }) {
        details.push(error.to_owned());
    }
    if let Some(codes) = value["error_codes"].as_array() {
        details.extend(
            codes
                .iter()
                .filter_map(Value::as_u64)
                .take(5)
                .map(|code| format!("AADSTS{code}")),
        );
    }
    if let Some(code) = value["XErr"]
        .as_u64()
        .or_else(|| value["XErr"].as_str().and_then(|text| text.parse().ok()))
    {
        details.push(format!("XErr={code}"));
    }
    if let Some(message) = value["errorMessage"].as_str() {
        match message
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .as_str()
        {
            "Invalid app registration, see https://aka.ms/AppRegInfo for more information" => {
                details.push(
                    "Invalid app registration, see https://aka.ms/AppRegInfo for more information"
                        .into(),
                )
            }
            "Invalid app registration" => details.push("Invalid app registration".into()),
            _ => {}
        }
    }
    anyhow::anyhow!(
        "{stage} failed (HTTP {}){}.",
        status.as_u16(),
        if details.is_empty() {
            String::new()
        } else {
            format!(": {}", details.join(", "))
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_diagnostics_omit_secrets_and_keep_provider_codes() {
        let reply = json!({
            "error": "invalid_client",
            "error_codes": [7000218],
            "error_description": "private-response-detail",
            "access_token": "private-token",
            "device_code": "private-code"
        });
        let observed = service_error(
            "Microsoft OAuth token exchange",
            reqwest::StatusCode::BAD_REQUEST,
            &reply,
        )
        .to_string();
        assert_eq!(
            observed,
            "Microsoft OAuth token exchange failed (HTTP 400): invalid_client, AADSTS7000218."
        );
        let reply = json!({"error": "FORBIDDEN", "errorMessage": "Invalid app registration"});
        assert_eq!(service_error("Minecraft Services authentication", reqwest::StatusCode::FORBIDDEN, &reply).to_string(),
            "Minecraft Services authentication failed (HTTP 403): FORBIDDEN, Invalid app registration.");
        let reply = json!({"path":"/authentication/login_with_xbox", "errorMessage":
            "Invalid app registration, see https://aka.ms/AppRegInfo  for more information"});
        assert_eq!(service_error("Minecraft Services authentication", reqwest::StatusCode::FORBIDDEN, &reply).to_string(),
            "Minecraft Services authentication failed (HTTP 403): Invalid app registration, see https://aka.ms/AppRegInfo for more information.");
        let reply = json!({"XErr": 2148916238u64, "Message": "private-response-detail"});
        assert_eq!(
            service_error(
                "XSTS authorization",
                reqwest::StatusCode::UNAUTHORIZED,
                &reply
            )
            .to_string(),
            "XSTS authorization failed (HTTP 401): XErr=2148916238."
        );
    }
}
