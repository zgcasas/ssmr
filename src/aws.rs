//! Thin wrapper around the AWS CLI. Every AWS call is delegated to `aws`,
//! so credentials, SSO, assume-role, MFA caching etc. behave exactly as they
//! do in your shell.

use anyhow::{Context, Result, bail};
use dialoguer::{Confirm, theme::ColorfulTheme};
use serde::{Deserialize, de::DeserializeOwned};
use std::collections::HashMap;
use std::env;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Profile + region every AWS call runs with.
#[derive(Clone, Debug)]
pub struct Ctx {
    pub aws: PathBuf,
    pub profile: String,
    pub region: String,
}

impl Ctx {
    pub fn cmd(&self) -> Command {
        let mut c = Command::new(&self.aws);
        c.args(["--profile", &self.profile, "--region", &self.region]);
        c
    }
}

#[derive(Clone, Debug)]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub ip: String,
    pub kind: String,
    pub platform: String,
    pub ssm_online: bool,
}

/// Find an executable on PATH (handles `.exe`/`.cmd` on Windows).
pub fn which(bin: &str) -> Option<PathBuf> {
    let exts: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ".bat", ""]
    } else {
        &[""]
    };
    env::split_paths(&env::var_os("PATH")?).find_map(|dir| {
        exts.iter()
            .map(|ext| dir.join(format!("{bin}{ext}")))
            .find(|p| p.is_file())
    })
}

pub fn find_aws() -> Result<PathBuf> {
    which("aws").context(
        "the AWS CLI (`aws`) was not found on your PATH.\n  \
         Install it: https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html",
    )
}

pub fn list_profiles(aws: &PathBuf) -> Result<Vec<String>> {
    let out = Command::new(aws)
        .args(["configure", "list-profiles"])
        .output()
        .context("failed to run `aws configure list-profiles`")?;
    if !out.status.success() {
        bail!(
            "aws configure list-profiles failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let mut profiles: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect();
    profiles.sort();
    profiles.dedup();
    Ok(profiles)
}

/// Region configured for a profile in ~/.aws/config, if any.
pub fn profile_region(aws: &PathBuf, profile: &str) -> Option<String> {
    let out = Command::new(aws)
        .args(["configure", "get", "region", "--profile", profile])
        .output()
        .ok()?;
    let r = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !r.is_empty()).then_some(r)
}

fn looks_like_expired_sso(err: &str) -> bool {
    let e = err.to_lowercase();
    (e.contains("sso") && (e.contains("expired") || e.contains("token") || e.contains("login")))
        || e.contains("aws sso login")
}

/// Run an AWS CLI command and parse its JSON output. If the SSO session is
/// expired, offer to run `aws sso login` and retry once.
fn run_json<T: DeserializeOwned>(ctx: &Ctx, args: &[&str]) -> Result<T> {
    for attempt in 0..2 {
        let out = ctx
            .cmd()
            .args(args)
            .args(["--output", "json"])
            .stdin(Stdio::inherit())
            .output()
            .with_context(|| format!("failed to run `aws {}`", args[..2].join(" ")))?;
        if out.status.success() {
            return serde_json::from_slice(&out.stdout)
                .with_context(|| format!("unexpected output from `aws {}`", args[..2].join(" ")));
        }
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        if attempt == 0
            && looks_like_expired_sso(&err)
            && Confirm::with_theme(&ColorfulTheme::default())
                .with_prompt(format!(
                    "SSO session for '{}' looks expired. Run `aws sso login` now?",
                    ctx.profile
                ))
                .default(true)
                .interact()?
        {
            let st = Command::new(&ctx.aws)
                .args(["sso", "login", "--profile", &ctx.profile])
                .status()?;
            if !st.success() {
                bail!("aws sso login failed");
            }
            continue;
        }
        bail!("`aws {}` failed:\n{err}", args[..2].join(" "));
    }
    unreachable!()
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Ec2Instance {
    instance_id: String,
    instance_type: Option<String>,
    private_ip_address: Option<String>,
    platform_details: Option<String>,
    tags: Option<Vec<Tag>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Tag {
    key: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SsmResp {
    instance_information_list: Vec<SsmInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct SsmInfo {
    instance_id: String,
    ping_status: Option<String>,
    platform_name: Option<String>,
    computer_name: Option<String>,
    #[serde(rename = "IPAddress")]
    ip_address: Option<String>,
}

/// Running EC2 instances joined with SSM managed-node info. Hybrid (`mi-…`)
/// managed nodes that aren't EC2 instances are included too.
pub fn list_instances(ctx: &Ctx) -> Result<Vec<Instance>> {
    let ec2: Vec<Ec2Instance> = run_json(
        ctx,
        &[
            "ec2",
            "describe-instances",
            "--filters",
            "Name=instance-state-name,Values=running",
            "--query",
            "Reservations[].Instances[].{InstanceId:InstanceId,InstanceType:InstanceType,\
             PrivateIpAddress:PrivateIpAddress,PlatformDetails:PlatformDetails,Tags:Tags}",
        ],
    )?;

    let ssm: HashMap<String, SsmInfo> =
        match run_json::<SsmResp>(ctx, &["ssm", "describe-instance-information"]) {
            Ok(r) => r
                .instance_information_list
                .into_iter()
                .map(|i| (i.instance_id.clone(), i))
                .collect(),
            Err(e) => {
                eprintln!(
                    "{} could not query SSM managed nodes ({e:#}); showing all running instances",
                    console::style("warning:").yellow().bold()
                );
                HashMap::new()
            }
        };

    let mut out: Vec<Instance> = ec2
        .into_iter()
        .map(|i| {
            let info = ssm.get(&i.instance_id);
            let name = i
                .tags
                .unwrap_or_default()
                .into_iter()
                .find(|t| t.key == "Name")
                .map(|t| t.value)
                .unwrap_or_default();
            Instance {
                ssm_online: info.is_some_and(|s| s.ping_status.as_deref() == Some("Online")),
                platform: info
                    .and_then(|s| s.platform_name.clone())
                    .or(i.platform_details)
                    .unwrap_or_default(),
                id: i.instance_id,
                name,
                ip: i.private_ip_address.unwrap_or_default(),
                kind: i.instance_type.unwrap_or_default(),
            }
        })
        .collect();

    // Hybrid / on-prem managed nodes.
    for (id, s) in &ssm {
        if id.starts_with("mi-") {
            out.push(Instance {
                id: id.clone(),
                name: s.computer_name.clone().unwrap_or_default(),
                ip: s.ip_address.clone().unwrap_or_default(),
                kind: "managed".into(),
                platform: s.platform_name.clone().unwrap_or_default(),
                ssm_online: s.ping_status.as_deref() == Some("Online"),
            });
        }
    }

    out.sort_by(|a, b| {
        (a.name.is_empty(), a.name.to_lowercase(), &a.id).cmp(&(
            b.name.is_empty(),
            b.name.to_lowercase(),
            &b.id,
        ))
    });
    Ok(out)
}
