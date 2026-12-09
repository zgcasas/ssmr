# ssmr

**Interactive AWS SSM connections from your terminal.** Pick an AWS profile, pick an instance, then open a shell, SSH or copy files. Every choice is made with the arrow keys.

```
? AWS profile ›  prod
? Instance (12 found) ›
❯ ● api-server-1   i-0a1b2c3d4e5f6a7b8  10.0.1.23  t3.medium  Amazon Linux
  ● bastion        i-0f9e8d7c6b5a4f3e2  10.0.0.10  t3.micro   Ubuntu
  ● worker-2       i-0123456789abcdef0  10.0.2.41  c6i.large  Amazon Linux
? Action ›
❯ Start session (aws ssm start-session)
  SSH
  SCP (copy files)
```

- **One static binary** for each platform. There's no runtime, no installer and no shared libraries to install. It runs on Linux (x86_64/arm64, fully static musl), macOS (Intel/Apple Silicon) and Windows (x64/arm64, static CRT).
- **Uses the AWS CLI in the background**, so your profiles, SSO, assume-role and MFA work exactly as they do in your shell.
- **Arrow-key menus with type-to-filter**. Press `Esc` to quit.
- **`start-session`, `ssh` and `scp`**, all tunneled through SSM. No open port 22 and no bastion host.
- Finds instances that are **online in SSM**, including hybrid `mi-…` nodes. Use `--all` to also list running EC2 instances that SSM doesn't report.
- If your SSO session has expired, it **offers to run `aws sso login`** and then retries.

## Install

### macOS / Linux

```sh
curl -fsSL https://raw.githubusercontent.com/zgcasas/ssmr/main/install.sh | sh
```

The script installs to `/usr/local/bin` if you can write there, otherwise to `~/.local/bin`. To choose the directory or version yourself, set `SSMR_INSTALL_DIR` or `SSMR_VERSION=v1.0.0`.

### Windows (PowerShell)

```powershell
irm https://raw.githubusercontent.com/zgcasas/ssmr/main/install.ps1 | iex
```

### Manual

Download the archive for your platform from [Releases](https://github.com/zgcasas/ssmr/releases/latest), extract it, and put `ssmr` (or `ssmr.exe`) somewhere on your `PATH`.

| Platform              | Asset                                    |
|-----------------------|------------------------------------------|
| Linux x86_64          | `ssmr-x86_64-unknown-linux-musl.tar.gz`  |
| Linux arm64           | `ssmr-aarch64-unknown-linux-musl.tar.gz` |
| macOS Intel           | `ssmr-x86_64-apple-darwin.tar.gz`        |
| macOS Apple Silicon   | `ssmr-aarch64-apple-darwin.tar.gz`       |
| Windows x64           | `ssmr-x86_64-pc-windows-msvc.zip`        |
| Windows arm64         | `ssmr-aarch64-pc-windows-msvc.zip`       |

On macOS, if Gatekeeper blocks a manually downloaded binary, run `xattr -d com.apple.quarantine ./ssmr`.

### From source

```sh
cargo install --git https://github.com/zgcasas/ssmr
```

## Prerequisites

`ssmr` drives these standard tools. You probably have them already:

1. [AWS CLI v2](https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html) with at least one profile (`aws configure` or `aws configure sso`).
2. [Session Manager plugin](https://docs.aws.amazon.com/systems-manager/latest/userguide/session-manager-working-with-install-plugin.html) for the AWS CLI.
3. OpenSSH client (`ssh`/`scp`), needed only for the SSH and SCP modes. It's built into macOS, most Linux distributions and Windows 10+.

The instances need the SSM Agent running and an instance profile with the `AmazonSSMManagedInstanceCore` policy.

## Usage

```sh
ssmr                      # fully interactive: profile → instance → action
ssmr session              # skip the action menu (alias: ssmr s)
ssmr ssh                  # SSH over SSM (user guessed from the OS, you can edit it)
ssmr scp                  # interactive upload/download
```

Flags skip their pickers, which is handy for scripts and aliases:

```sh
ssmr -p prod -r eu-west-1 session
ssmr -p prod -t i-0a1b2c3d4e5f6a7b8 ssh -u ubuntu -i ~/.ssh/prod.pem
ssmr ssh -- -L 5432:db.internal:5432          # extra ssh args after --
ssmr scp ./app.tar.gz :/tmp/                    # upload   (':' marks the remote side)
ssmr scp :/var/log/nginx/ ./logs/               # download (copies recursively)
```

| Option             | Description                                                  |
|--------------------|--------------------------------------------------------------|
| `-p, --profile`    | AWS profile (otherwise picked from `aws configure list-profiles`) |
| `-r, --region`     | Region. Default order: `AWS_REGION`, then `AWS_DEFAULT_REGION`, then the profile's region. If none is set, you pick one. |
| `-t, --target`     | Instance ID                                                  |
| `-a, --all`        | Also list running instances that aren't online in SSM        |
| `ssh/scp -u`       | Remote user (default: `ec2-user`, `ubuntu`, `admin`…, based on the OS) |
| `ssh/scp -i`       | Private key file                                             |

Before it runs, `ssmr` prints the exact command it will execute. You can reuse it or debug with it.

### How SSH/SCP work

`ssmr` runs your normal `ssh`/`scp` with a `ProxyCommand` that tunnels through SSM:

```
ssh -o ProxyCommand="aws ssm start-session --target %h --document-name AWS-StartSSHSession --parameters portNumber=%p --profile P --region R" user@i-0123…
```

You still need a key that the instance accepts, for example from your ssh-agent, `~/.ssh` or `-i`.

## Releases

GitHub Actions builds every target in `.github/workflows/release.yml`:

- **Automatic:** each push to `main` releases the version in `Cargo.toml` (it starts at **v1.0.0**) if that tag doesn't exist yet. To ship a new release, bump `version` in `Cargo.toml` and push.
- **Manual:** push a tag such as `git tag v1.2.3 && git push --tags`.

CI (`ci.yml`) runs fmt, clippy, tests and a build on Linux, macOS and Windows for every PR and every push to `main`.

## License

MIT
