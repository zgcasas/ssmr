mod aws;

use anyhow::{Context, Result, bail};
use aws::{Ctx, Instance};
use clap::{Parser, Subcommand};
use console::style;
use dialoguer::{FuzzySelect, Input, theme::ColorfulTheme};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set while a child (ssh/scp/session) owns the terminal so Ctrl-C reaches it
/// instead of killing us.
static CHILD_RUNNING: AtomicBool = AtomicBool::new(false);

const REGIONS: &[&str] = &[
    "us-east-1",
    "us-east-2",
    "us-west-1",
    "us-west-2",
    "ca-central-1",
    "sa-east-1",
    "eu-west-1",
    "eu-west-2",
    "eu-west-3",
    "eu-central-1",
    "eu-central-2",
    "eu-north-1",
    "eu-south-1",
    "eu-south-2",
    "me-south-1",
    "me-central-1",
    "il-central-1",
    "af-south-1",
    "ap-south-1",
    "ap-south-2",
    "ap-southeast-1",
    "ap-southeast-2",
    "ap-southeast-3",
    "ap-southeast-4",
    "ap-northeast-1",
    "ap-northeast-2",
    "ap-northeast-3",
    "ap-east-1",
];

#[derive(Parser)]
#[command(
    name = "ssmr",
    version,
    about = "Pick an AWS profile and instance with the arrow keys, then start-session, ssh or scp over SSM",
    after_help = "Run with no arguments for fully interactive mode.\n\
                  Examples:\n  ssmr\n  ssmr -p prod session\n  ssmr ssh -u ubuntu -i ~/.ssh/id_ed25519\n  \
                  ssmr scp ./app.tar.gz :/tmp/\n  ssmr scp :/var/log/syslog ./"
)]
struct Cli {
    /// AWS profile (skips the profile picker)
    #[arg(short, long, global = true)]
    profile: Option<String>,

    /// AWS region (defaults to the profile's region)
    #[arg(short, long, global = true)]
    region: Option<String>,

    /// Instance ID (skips the instance picker)
    #[arg(short, long, global = true)]
    target: Option<String>,

    /// Also list running instances that are not online in SSM
    #[arg(short, long, global = true)]
    all: bool,

    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand, Clone)]
enum Cmd {
    /// Open a shell with `aws ssm start-session`
    #[command(visible_alias = "s")]
    Session,
    /// SSH into the instance, tunneled through SSM
    Ssh {
        /// Remote user (default guessed from the OS, e.g. ec2-user / ubuntu)
        #[arg(short, long)]
        user: Option<String>,
        /// Private key file passed to ssh -i
        #[arg(short, long)]
        identity: Option<String>,
        /// Extra arguments for ssh, after `--` (e.g. `-- -L 8080:localhost:80`)
        #[arg(last = true)]
        extra: Vec<String>,
    },
    /// Copy files with scp through SSM. Prefix the remote path with ':'
    Scp {
        /// Remote user (default guessed from the OS)
        #[arg(short, long)]
        user: Option<String>,
        /// Private key file passed to scp -i
        #[arg(short, long)]
        identity: Option<String>,
        /// Source (local path, or :remote/path)
        src: Option<String>,
        /// Destination (local path, or :remote/path)
        dst: Option<String>,
    },
}

fn main() {
    let _ = ctrlc::set_handler(|| {
        if !CHILD_RUNNING.load(Ordering::SeqCst) {
            restore_cursor();
            std::process::exit(130);
        }
    });
    if let Err(e) = run() {
        restore_cursor();
        eprintln!("{} {e:#}", style("error:").red().bold());
        std::process::exit(1);
    }
}

fn theme() -> ColorfulTheme {
    ColorfulTheme::default()
}

/// Arrow-key picker with type-to-filter. Esc quits cleanly.
fn pick(prompt: &str, items: &[String]) -> Result<usize> {
    if items.is_empty() {
        bail!("nothing to choose from for: {prompt}");
    }
    match FuzzySelect::with_theme(&theme())
        .with_prompt(prompt)
        .items(items)
        .default(0)
        .max_length(15)
        .interact_opt()?
    {
        Some(i) => Ok(i),
        None => std::process::exit(0),
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let aws = aws::find_aws()?;

    // 1. Profile
    let profile = match cli.profile {
        Some(p) => p,
        None => {
            let profiles = aws::list_profiles(&aws)?;
            match profiles.len() {
                0 => {
                    bail!("no AWS profiles found. Run `aws configure` or `aws configure sso` first")
                }
                1 => profiles[0].clone(),
                _ => profiles[pick("AWS profile", &profiles)?].clone(),
            }
        }
    };

    // 2. Region: flag > env > profile config > picker
    let region = cli
        .region
        .or_else(|| std::env::var("AWS_REGION").ok().filter(|s| !s.is_empty()))
        .or_else(|| {
            std::env::var("AWS_DEFAULT_REGION")
                .ok()
                .filter(|s| !s.is_empty())
        })
        .or_else(|| aws::profile_region(&aws, &profile));
    let region = match region {
        Some(r) => r,
        None => {
            let items: Vec<String> = REGIONS.iter().map(|s| s.to_string()).collect();
            items[pick(&format!("Region for '{profile}'"), &items)?].clone()
        }
    };

    let ctx = Ctx {
        aws,
        profile,
        region,
    };

    // 3. Instance
    let instance = match cli.target {
        Some(id) => Instance {
            id,
            name: String::new(),
            ip: String::new(),
            kind: String::new(),
            platform: String::new(),
            ssm_online: true,
        },
        None => pick_instance(&ctx, cli.all)?,
    };

    // 4. Action
    let cmd = match cli.cmd {
        Some(c) => c,
        None => {
            let items = vec![
                "Start session (aws ssm start-session)".to_string(),
                "SSH".to_string(),
                "SCP (copy files)".to_string(),
            ];
            match pick("Action", &items)? {
                0 => Cmd::Session,
                1 => Cmd::Ssh {
                    user: None,
                    identity: None,
                    extra: vec![],
                },
                _ => Cmd::Scp {
                    user: None,
                    identity: None,
                    src: None,
                    dst: None,
                },
            }
        }
    };

    if aws::which("session-manager-plugin").is_none() {
        eprintln!(
            "{} `session-manager-plugin` not found on PATH; the AWS CLI needs it for SSM sessions.\n  \
             https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-working-with-install-plugin.html",
            style("warning:").yellow().bold()
        );
    }

    match cmd {
        Cmd::Session => {
            let mut c = ctx.cmd();
            c.args(["ssm", "start-session", "--target", &instance.id]);
            launch(c)
        }
        Cmd::Ssh {
            user,
            identity,
            extra,
        } => {
            let user = resolve_user(user, &instance)?;
            let mut c = ssh_like("ssh", &ctx, identity.as_deref())?;
            c.arg(format!("{user}@{}", instance.id)).args(extra);
            launch(c)
        }
        Cmd::Scp {
            user,
            identity,
            src,
            dst,
        } => {
            let (src, dst) = match (src, dst) {
                (Some(s), Some(d)) => (s, d),
                (None, None) => scp_prompt()?,
                _ => bail!("scp needs both SRC and DST (or neither, for interactive mode)"),
            };
            if !src.starts_with(':') && !dst.starts_with(':') {
                bail!("prefix the remote path with ':' (e.g. `ssmr scp ./file :/tmp/`)");
            }
            let user = resolve_user(user, &instance)?;
            let remote = |p: String| match p.strip_prefix(':') {
                Some(path) => format!("{user}@{}:{path}", instance.id),
                None => p,
            };
            let mut c = ssh_like("scp", &ctx, identity.as_deref())?;
            c.arg("-r").arg(remote(src)).arg(remote(dst));
            launch(c)
        }
    }
}

fn pick_instance(ctx: &Ctx, all: bool) -> Result<Instance> {
    eprintln!(
        "{}",
        style(format!(
            "Fetching instances ({} / {})…",
            ctx.profile, ctx.region
        ))
        .dim()
    );
    let mut instances = aws::list_instances(ctx)?;
    let any_online = instances.iter().any(|i| i.ssm_online);
    if !all && any_online {
        instances.retain(|i| i.ssm_online);
    }
    if instances.is_empty() {
        bail!(
            "no running instances found in {} for profile '{}'",
            ctx.region,
            ctx.profile
        );
    }

    let w = |f: fn(&Instance) -> &str| {
        instances
            .iter()
            .map(|i| f(i).chars().count())
            .max()
            .unwrap_or(0)
    };
    let (wn, wi, wp, wk) = (
        w(|i| &i.name).max(4),
        w(|i| &i.id),
        w(|i| &i.ip),
        w(|i| &i.kind),
    );
    let rows: Vec<String> = instances
        .iter()
        .map(|i| {
            format!(
                "{} {:wn$}  {:wi$}  {:wp$}  {:wk$}  {}",
                if i.ssm_online { "●" } else { "○" },
                if i.name.is_empty() { "-" } else { &i.name },
                i.id,
                i.ip,
                i.kind,
                i.platform,
            )
        })
        .collect();
    let idx = pick(&format!("Instance ({} found)", instances.len()), &rows)?;
    Ok(instances.swap_remove(idx))
}

fn default_user(platform: &str) -> &'static str {
    let p = platform.to_lowercase();
    if p.contains("ubuntu") {
        "ubuntu"
    } else if p.contains("debian") {
        "admin"
    } else if p.contains("windows") {
        "Administrator"
    } else if p.contains("centos") {
        "centos"
    } else if p.contains("fedora") {
        "fedora"
    } else {
        "ec2-user"
    }
}

fn resolve_user(user: Option<String>, instance: &Instance) -> Result<String> {
    match user {
        Some(u) => Ok(u),
        None => Ok(Input::with_theme(&theme())
            .with_prompt("SSH user")
            .default(default_user(&instance.platform).to_string())
            .interact_text()?),
    }
}

fn scp_prompt() -> Result<(String, String)> {
    let dir = pick(
        "Direction",
        &[
            "Upload   (local → instance)".into(),
            "Download (instance → local)".into(),
        ],
    )?;
    let ask = |prompt: &str, default: &str| -> Result<String> {
        Ok(Input::<String>::with_theme(&theme())
            .with_prompt(prompt)
            .default(default.to_string())
            .interact_text()?)
    };
    Ok(if dir == 0 {
        let local = ask("Local path", "")?;
        let remote = ask("Remote path", "~/")?;
        (local, format!(":{remote}"))
    } else {
        let remote = ask("Remote path", "")?;
        let local = ask("Local path", ".")?;
        (format!(":{remote}"), local)
    })
}

/// Quote a ProxyCommand argument if needed (works for both `sh -c` on
/// Unix and CreateProcess on Windows OpenSSH).
fn q(s: &str) -> String {
    if s.chars()
        .any(|c| c.is_whitespace() || c == '"' || c == '\'')
    {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

/// `ssh`/`scp` command with an SSM ProxyCommand already configured.
fn ssh_like(bin: &str, ctx: &Ctx, identity: Option<&str>) -> Result<Command> {
    let exe = aws::which(bin)
        .with_context(|| format!("`{bin}` was not found on your PATH (install OpenSSH client)"))?;
    let proxy = format!(
        "{} ssm start-session --target %h --document-name AWS-StartSSHSession \
         --parameters portNumber=%p --profile {} --region {}",
        q(&ctx.aws.to_string_lossy()),
        q(&ctx.profile),
        q(&ctx.region),
    );
    let mut c = Command::new(exe);
    c.arg("-o").arg(format!("ProxyCommand={proxy}"));
    if let Some(key) = identity {
        let key = expand_home(key);
        if !Path::new(&key).is_file() {
            bail!("identity file not found: {key}");
        }
        c.arg("-i").arg(key);
    }
    Ok(c)
}

fn expand_home(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        let home = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE"));
        if let Ok(h) = home {
            return Path::new(&h).join(rest).to_string_lossy().into_owned();
        }
    }
    p.to_string()
}

/// Print and run the final command, handing it the terminal.
fn launch(mut c: Command) -> Result<()> {
    let shown: Vec<String> = std::iter::once(c.get_program())
        .chain(c.get_args())
        .map(|a| q(&a.to_string_lossy()))
        .collect();
    eprintln!("{} {}", style("$").dim(), style(shown.join(" ")).dim());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = c.exec(); // replaces this process; only returns on error
        Err(err).with_context(|| format!("failed to run {:?}", c.get_program()))
    }
    #[cfg(not(unix))]
    {
        CHILD_RUNNING.store(true, Ordering::SeqCst);
        let status = c
            .status()
            .with_context(|| format!("failed to run {:?}", c.get_program()))?;
        std::process::exit(status.code().unwrap_or(1));
    }
}

fn restore_cursor() {
    let term = console::Term::stderr();
    if term.is_term() {
        let _ = term.show_cursor();
    }
}
