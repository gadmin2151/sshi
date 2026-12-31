#![cfg(unix)]

use std::{
    fs,
    io::Write,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    process::{Command, Stdio},
};

use anyhow::{Context, Result, ensure};
use iroh::{SecretKey, defaults::prod};
use iroh_ssh::invite::SharedInvitation;
use serde_json::Value;

struct Fixture(tempfile::TempDir);

impl Fixture {
    fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("config.toml"),
            "relay_url = 'https://base.example/'\n",
        )?;
        Ok(Self(dir))
    }

    fn dir(&self) -> &Path {
        self.0.path()
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_sshi"));
        cmd.env_remove("IROH_RELAY_URL")
            .env_remove("IROH_RELAY_ACCESS_TOKEN")
            .env_remove("SSHI_PROFILE_RELAY_URL")
            .env("HOME", self.dir())
            .env("SSHI_CONFIG", self.dir().join("config.toml"))
            .env("XDG_CONFIG_HOME", self.dir().join("config"))
            .env("XDG_STATE_HOME", self.dir().join("state"));
        cmd
    }

    fn run(&self, args: &[&str]) -> Result<String> {
        let out = self.command().args(args).output()?;
        ensure!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8(out.stdout)?.trim_end().to_owned())
    }

    fn json(&self, args: &[&str]) -> Result<Value> {
        Ok(serde_json::from_str(&self.run(args)?)?)
    }
}

#[test]
fn transport_inspection_is_local_and_never_starts_a_broker() -> Result<()> {
    let f = Fixture::new()?;
    let id = SecretKey::generate().public().to_string();
    assert_eq!(f.run(&["--transport", &id])?, "inactive");
    assert!(!f.dir().join("state").exists());
    f.run(&[
        "profile",
        "save",
        "--name",
        "transport",
        "--user",
        "user",
        "--endpoint",
        &id,
    ])?;
    assert_eq!(f.run(&["--transport", "transport"])?, "inactive");
    assert!(f.run(&["--transport", "missing"]).is_err());
    assert!(f.run(&["--transport", &id, "id"]).is_err());
    assert!(!f.dir().join("state/sshi/endpoint.key").exists());
    assert!(!f.dir().join("state/sshi/proxy.sock").exists());
    Ok(())
}

#[test]
fn public_relay_catalog_needs_no_configuration_or_identity() -> Result<()> {
    let f = Fixture::new()?;
    let out = f
        .command()
        .env("SSHI_CONFIG", f.dir().join("missing.toml"))
        .args(["config", "relays", "--json"])
        .output()?;
    assert!(out.status.success() && out.stderr.is_empty());
    let data: Value = serde_json::from_slice(&out.stdout)?;
    let regions = data.as_array().context("public relay list")?;
    let expected = [
        ("public-eu", prod::default_eu_relay()),
        ("public-us-east", prod::default_na_east_relay()),
        ("public-us-west", prod::default_na_west_relay()),
        ("public-ap", prod::default_ap_relay()),
    ];
    assert_eq!(regions.len(), expected.len());
    for (id, relay) in expected {
        let region = regions.iter().find(|item| item["id"] == id).context(id)?;
        assert_eq!(region["url"], relay.url.as_str());
    }
    assert_eq!(fs::read_dir(f.dir())?.count(), 1);
    assert!(f.dir().join("config.toml").is_file());
    Ok(())
}

fn assert_public_route(settings: &Value, url: &str, source: &str) {
    assert_eq!(settings["relay_url"], url);
    assert_eq!(settings["relay_source"], source);
    assert_eq!(settings["relay_public"], true);
    assert_eq!(settings["relay_token_source"], "unset");
    assert_eq!(settings.get("relay_token_file"), Some(&Value::Null));
}

#[test]
fn relay_selection_rejects_invalid_routes_without_touching_preferences() -> Result<()> {
    let f = Fixture::new()?;
    f.run(&["config", "set-relay", "https://private.example/"])?;
    let before = f.json(&["config", "show", "--json"])?;
    for invalid in [
        "public-unknown",
        "https://example.org/?token=fixture",
        "https://guest:fixture@example.org/",
        "ftp://example.org/",
    ] {
        let output = f.command().args(["relay", invalid]).output()?;
        assert!(!output.status.success());
        assert!(!String::from_utf8_lossy(&output.stderr).contains("fixture"));
    }
    for (key, value) in [
        ("IROH_RELAY_URL", "https://configured.example/"),
        ("IROH_RELAY_ACCESS_TOKEN", "private-fixture"),
    ] {
        let output = f
            .command()
            .env(key, value)
            .args(["relay", "https://other.example/"])
            .output()?;
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(key));
    }
    assert_eq!(f.json(&["config", "show", "--json"])?, before);
    assert!(!f.dir().join("state/sshi/endpoint.key").exists());
    Ok(())
}

fn assert_public_token_rejected(f: &Fixture, args: &[&str]) -> Result<()> {
    let out = f.command().args(args).output()?;
    assert!(!out.status.success() && out.stdout.is_empty());
    assert!(String::from_utf8(out.stderr)?.contains("public Iroh relays do not use a token"));
    Ok(())
}

fn public_ssh(f: &Fixture) -> Result<Command> {
    let stub = f.dir().join("ssh");
    fs::write(
        &stub,
        r#"#!/bin/sh
: > "$HOME/ssh-started"
if [ "${IROH_RELAY_ACCESS_TOKEN+x}" = x ]; then exit 42; fi
printf '%s\n' "$SSHI_PROFILE_RELAY_URL" "$@"
"#,
    )?;
    fs::set_permissions(stub, fs::Permissions::from_mode(0o700))?;
    let mut cmd = f.command();
    cmd.env("PATH", f.dir())
        .env("IROH_RELAY_URL", "https://private.example/")
        .env("IROH_RELAY_ACCESS_TOKEN", "private-fixture")
        .env("SSHI_PROFILE_RELAY_URL", "https://inherited.example/")
        .arg("public");
    Ok(cmd)
}

#[test]
fn public_login_defaults_to_europe_and_forwards_remote_arguments() -> Result<()> {
    let f = Fixture::new()?;
    let id = SecretKey::generate().public().to_string();
    let output = public_ssh(&f)?
        .args(["-i", "fixture path"])
        .arg(format!("operator@{id}"))
        .args(["printf", "--", "two words", "--region", "ap"])
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout)?;
    let args: Vec<_> = stdout.lines().collect();
    assert_eq!(args[0], prod::default_eu_relay().url.as_str());
    assert!(args.windows(2).any(|pair| pair == ["-i", "fixture path"]));
    assert!(
        args.iter()
            .any(|s| s.starts_with("ProxyCommand=") && s.ends_with(&format!("__proxy {id}")))
    );
    assert!(args.ends_with(&[
        "-l",
        "operator",
        "--",
        &id,
        "printf",
        "--",
        "two words",
        "--region",
        "ap"
    ]));
    assert!(!f.dir().join("config/sshi/relay.url").exists());
    Ok(())
}

#[test]
fn public_login_overrides_a_private_profile_for_one_session_only() -> Result<()> {
    let f = Fixture::new()?;
    let id = SecretKey::generate().public().to_string();
    f.run(&[
        "profile",
        "save",
        "--name",
        "Lab Mac",
        "--user",
        "worker",
        "--endpoint",
        &id,
        "--relay",
        "https://office.example/",
    ])?;
    let before = f.json(&["profile", "list", "--json"])?;
    for (region, expected) in [
        ("eu", prod::default_eu_relay()),
        ("us-east", prod::default_na_east_relay()),
        ("us-west", prod::default_na_west_relay()),
        ("ap", prod::default_ap_relay()),
    ] {
        let output = public_ssh(&f)?
            .args(["--region", region, "Lab Mac"])
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout)?;
        let args: Vec<_> = stdout.lines().collect();
        assert_eq!(args[0], expected.url.as_str());
        assert!(args.ends_with(&["-l", "worker", "--", &id]));
    }
    assert_eq!(f.json(&["profile", "list", "--json"])?, before);
    assert_eq!(
        f.json(&["config", "show", "--json"])?["relay_url"],
        "https://base.example/"
    );
    Ok(())
}

#[test]
fn public_login_rejects_unknown_regions_before_starting_ssh() -> Result<()> {
    let f = Fixture::new()?;
    let id = SecretKey::generate().public();
    let output = public_ssh(&f)?
        .args(["--region", "nowhere", &format!("operator@{id}")])
        .output()?;
    assert!(!output.status.success());
    assert!(String::from_utf8(output.stderr)?.contains("nowhere"));
    assert!(!f.dir().join("ssh-started").exists());
    assert!(!f.dir().join("state/sshi/endpoint.key").exists());
    Ok(())
}

#[test]
fn public_relay_ignores_stale_credentials_and_reset_restores_private_route() -> Result<()> {
    let f = Fixture::new()?;
    let dir = f.dir().join("config/sshi");
    fs::create_dir_all(&dir)?;
    let private = dir.join("relay.token");
    fs::write(&private, "private-fixture\n")?;
    let show = ["config", "show", "--json"];
    let base = f.json(&show)?;
    assert_eq!(base["relay_url"], "https://base.example/");
    assert_eq!(base["relay_public"], false);
    assert_eq!(base["relay_token_source"], "file");
    assert_eq!(base["relay_token_file"], private.to_str().unwrap());

    let eu = prod::default_eu_relay();
    let url = eu.url.as_str();
    // Simulate a route-specific token left by a version without public presets.
    let hash = blake3::hash(url.as_bytes()).to_hex();
    let stale = dir.join(format!("relay-{}.token", &hash[..32]));
    fs::write(&stale, "invalid fixture with spaces")?;
    for name in ["public", "public-eu"] {
        f.run(&["config", "set-relay", name])?;
        assert_eq!(fs::read_to_string(dir.join("relay.url"))?.trim(), url);
        assert_public_route(&f.json(&show)?, url, "user");
        assert_public_token_rejected(&f, &["config", "set-token"])?;
    }
    let from_env = |args: &[&str]| -> Result<Value> {
        let out = f
            .command()
            .env("IROH_RELAY_URL", "public")
            .env("IROH_RELAY_ACCESS_TOKEN", "invalid environment fixture")
            .args(args)
            .output()?;
        assert!(out.status.success() && out.stderr.is_empty());
        assert!(!String::from_utf8_lossy(&out.stdout).contains("invalid environment fixture"));
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    assert_public_route(&from_env(&show)?, url, "environment");

    f.run(&["config", "reset-relay"])?;
    assert_public_token_rejected(&f, &["config", "set-token", "--relay", url])?;
    assert!(!dir.join("relay.url").exists());
    assert_eq!(f.json(&show)?, base);
    assert_eq!(fs::read_to_string(private)?, "private-fixture\n");
    assert_eq!(fs::read_to_string(stale)?, "invalid fixture with spaces");
    Ok(())
}

#[test]
fn public_profile_and_shared_invitation_use_the_canonical_region() -> Result<()> {
    let f = Fixture::new()?;
    let guest = SecretKey::generate().public().to_string();
    let region = prod::default_na_east_relay();
    let url = region.url.as_str();
    f.run(&[
        "profile",
        "save",
        "--name",
        "East",
        "--user",
        "operator",
        "--endpoint",
        &guest,
        "--relay",
        "public-us-east",
    ])?;
    assert_eq!(f.json(&["profile", "list", "--json"])?[0]["relay"], url);
    let run = ["profile", "run", "--name", "East", "--"];
    let settings = f.json(&[&run[..], &["config", "show", "--json"]].concat())?;
    assert_public_route(&settings, url, "profile");
    assert_public_token_rejected(&f, &[&run[..], &["config", "set-token"]].concat())?;
    let invite = ["invite", &guest, "--share", "--user", "operator"];
    let link: SharedInvitation = f.run(&[&run[..], &invite].concat())?.parse()?;
    assert_eq!(link.route.relay.as_ref(), Some(&region.url));
    assert_eq!(link.route.user, "operator");
    assert_eq!(link.route.endpoint.to_string(), f.run(&["id"])?);
    assert_eq!(
        f.json(&["config", "show", "--json"])?["relay_source"],
        "system"
    );
    Ok(())
}

#[test]
fn relay_overrides_use_only_credentials_for_the_selected_route() -> Result<()> {
    let f = Fixture::new()?;
    let receiver = SecretKey::generate().public().to_string();
    let dir = f.dir().join("config/sshi");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("relay.token"), "test-fixture-value")?;
    let base = f.json(&["config", "show", "--json"])?;
    assert_eq!(
        base["relay_token_file"],
        dir.join("relay.token").to_str().unwrap()
    );
    f.run(&[
        "profile",
        "save",
        "--name",
        "-lab",
        "--user",
        "pi",
        "--endpoint",
        &receiver,
        "--relay",
        "https://secondary.example/",
    ])?;
    let args = [
        "profile", "run", "--name", "-lab", "--", "config", "show", "--json",
    ];
    let secondary = f.json(&args)?;
    assert_eq!(secondary["relay_url"], "https://secondary.example/");
    let scoped = Path::new(secondary["relay_token_file"].as_str().context("file")?);
    assert_ne!(scoped, dir.join("relay.token"));
    assert!(!scoped.exists());
    let standalone = f
        .command()
        .env("IROH_RELAY_URL", "https://base.example/")
        .env("IROH_RELAY_ACCESS_TOKEN", "ephemeral-test-value")
        .args(args)
        .output()?;
    assert!(standalone.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&standalone.stdout)?["relay_token_file"],
        secondary["relay_token_file"]
    );
    f.run(&["config", "set-relay", "https://secondary.example/"])?;
    let mut input = f
        .command()
        .args(["config", "set-token"])
        .stdin(Stdio::piped())
        .spawn()?;
    input
        .stdin
        .take()
        .unwrap()
        .write_all(b"other-fixture-value\n")?;
    assert!(input.wait()?.success());
    assert_eq!(fs::read_to_string(scoped)?, "other-fixture-value\n");
    assert_eq!(fs::metadata(scoped)?.mode() & 0o777, 0o600);
    Ok(())
}

#[test]
fn backup_restores_named_connections_and_legacy_history_without_identity_files() -> Result<()> {
    let f = Fixture::new()?;
    let receiver = f.run(&["id"])?;
    f.run(&[
        "profile",
        "save",
        "--name",
        "Studio",
        "--user",
        "pi",
        "--endpoint",
        &receiver,
    ])?;
    f.run(&[
        "profile",
        "save",
        "--previous",
        "Studio",
        "--name",
        "Studio Mac",
        "--user",
        "worker",
        "--endpoint",
        &receiver,
    ])?;
    let state = f.dir().join("state/sshi");
    let first = format!("pi@{receiver}");
    let second = format!("worker@{receiver}");
    fs::write(
        state.join("history"),
        format!("{first}\n{first}\n{second}\n"),
    )?;
    let path = f.dir().join("connections.json");
    let backup = path.to_str().unwrap();
    f.run(&["backup", backup])?;
    let exported: Value = serde_json::from_slice(&fs::read(path.clone())?)?;
    assert_eq!(exported["version"], 1);
    assert_eq!(exported["history"], serde_json::json!([second, first]));
    assert_eq!(exported["connections"].as_array().unwrap().len(), 1);
    let fresh = Fixture::new()?;
    for _ in 0..2 {
        fresh.run(&["restore", backup])?;
    }
    assert_eq!(fresh.run(&["list"])?, format!("{second}\n{first}"));
    assert_eq!(
        fresh.json(&["profile", "list", "--json"])?,
        exported["connections"]
    );
    assert!(!fresh.dir().join("state/sshi/endpoint.key").exists());
    assert_ne!(fresh.run(&["id"])?, receiver);
    // Check that names containing spaces are forwarded as one argument and
    // that a profile command really selects the persisted SSH user and endpoint.
    let ssh = f.dir().join("ssh");
    fs::write(&ssh, "#!/bin/sh\nprintf '%s\\n' \"$@\"\n")?;
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700))?;
    let ssh_args = f
        .command()
        .env("PATH", f.dir())
        .args(["connect", "Studio Mac", "hostname"])
        .output()?;
    assert!(
        ssh_args.status.success(),
        "{}",
        String::from_utf8_lossy(&ssh_args.stderr)
    );
    assert!(
        String::from_utf8(ssh_args.stdout)?
            .ends_with(&format!("-l\nworker\n--\n{receiver}\nhostname\n"))
    );
    f.run(&["profile", "remove", "--name", "studio mac"])?;
    assert_eq!(
        f.json(&["profile", "list", "--json"])?,
        serde_json::json!([])
    );
    Ok(())
}

#[test]
fn notes_survive_edits_and_merge_with_backups_without_overwriting_other_notes() -> Result<()> {
    let f = Fixture::new()?;
    let peer = SecretKey::generate().public().to_string();
    for name in ["-lab", "Office"] {
        f.run(&[
            "profile",
            "save",
            "--name",
            name,
            "--user",
            "pi",
            "--endpoint",
            &peer,
        ])?;
    }
    let notes = "Проверить журнал\n\n  Check after restart.\n";
    let set = |fixture: &Fixture, name: &str, notes: &str| -> Result<()> {
        let mut child = fixture
            .command()
            .args(["profile", "notes", "--name", name, "--set"])
            .stdin(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .context("open note input")?
            .write_all(notes.as_bytes())?;
        ensure!(child.wait()?.success(), "save profile notes");
        Ok(())
    };
    set(&f, "-lab", notes)?;
    assert!(f.run(&["profile", "notes", "--name", "Office"])?.is_empty());
    f.run(&["profile", "rename", "--name", "-lab", "--to", "Lab A"])?;
    f.run(&[
        "profile",
        "save",
        "--previous",
        "Lab A",
        "--name",
        "Lab B",
        "--user",
        "worker",
        "--endpoint",
        &peer,
    ])?;
    let printed = f
        .command()
        .args(["profile", "notes", "--name", "Lab B"])
        .output()?;
    assert!(printed.status.success());
    assert_eq!(printed.stdout, notes.as_bytes());

    let backup = f.dir().join("notes.json");
    let old_backup = f.dir().join("legacy.json");
    f.run(&["backup", backup.to_str().unwrap()])?;
    let mut legacy: Value = serde_json::from_slice(&fs::read(&backup)?)?;
    legacy["connections"][0]
        .as_object_mut()
        .unwrap()
        .remove("notes");
    fs::write(&old_backup, serde_json::to_vec(&legacy)?)?;
    let restored = Fixture::new()?;
    for source in [&old_backup, &backup, &old_backup] {
        restored.run(&["restore", source.to_str().unwrap()])?;
    }
    let profiles = restored.json(&["profile", "list", "--json"])?;
    assert_eq!(profiles[0]["notes"], notes);
    assert!(profiles[1].get("notes").is_none());
    set(&restored, "Lab B", "A different note")?;
    let conflict = restored
        .command()
        .args(["restore", backup.to_str().unwrap()])
        .output()?;
    assert!(!conflict.status.success());
    assert_eq!(
        restored.run(&["profile", "notes", "--name", "Lab B"])?,
        "A different note"
    );
    set(&restored, "Lab B", "")?;
    assert!(
        restored.json(&["profile", "list", "--json"])?[0]
            .get("notes")
            .is_none()
    );
    Ok(())
}

#[test]
fn rename_changes_only_the_profile_name_and_rejects_conflicts_atomically() -> Result<()> {
    let f = Fixture::new()?;
    let id = SecretKey::generate().public().to_string();
    for name in ["Office", "Studio"] {
        f.run(&[
            "profile",
            "save",
            "--name",
            name,
            "--user",
            "operator",
            "--endpoint",
            &id,
            "--relay",
            "https://office.example/",
        ])?;
    }
    let args = ["profile", "list", "--json"];
    let mut expected = f.json(&args)?;
    for invalid in ["sTUDIO", "", " trailing "] {
        let out = f
            .command()
            .args(["profile", "rename", "--name", "office", "--to", invalid])
            .output()?;
        assert!(!out.status.success());
        assert_eq!(f.json(&args)?, expected);
    }
    for (old, new) in [("Office", "OFFICE"), ("office", "-Рабочий ПК")] {
        f.run(&["profile", "rename", "--name", old, "--to", new])?;
        expected[0]["name"] = new.into();
        assert_eq!(f.json(&args)?, expected);
    }
    Ok(())
}

#[test]
fn gui_forward_uses_the_saved_route_and_native_ssh_arguments() -> Result<()> {
    let f = Fixture::new()?;
    let id = SecretKey::generate().public().to_string();
    f.run(&[
        "profile",
        "save",
        "--name",
        "GUI profile",
        "--user",
        "operator",
        "--endpoint",
        &id,
        "--relay",
        "https://work.example/",
    ])?;
    let ssh = f.dir().join("ssh");
    fs::write(
        &ssh,
        "#!/bin/sh\nprintf '%s\\n' \"$SSHI_PROFILE_RELAY_URL\" \"$@\"\n",
    )?;
    fs::set_permissions(ssh, fs::Permissions::from_mode(0o700))?;
    for (kind, flag, rule) in [
        ("local", "-L", "[::1]:8080:db.example:80"),
        ("remote", "-R", "[::1]:8080:db.example:80"),
        ("dynamic", "-D", "[::1]:8080"),
    ] {
        let mut cmd = f.command();
        cmd.env("PATH", f.dir()).args([
            "forward",
            "--profile",
            "GUI profile",
            "--kind",
            kind,
            "--bind-host",
            "::1",
            "--bind-port",
            "8080",
        ]);
        if kind != "dynamic" {
            cmd.args(["--target-host", "db.example", "--target-port", "80"]);
        }
        let output = cmd.output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout)?;
        let args: Vec<_> = stdout.lines().collect();
        assert_eq!(args[0], "https://work.example/");
        assert!(args.contains(&"ExitOnForwardFailure=yes"));
        assert!(args.contains(&"-N"));
        assert!(args.windows(2).any(|w| w == [flag, rule]));
        assert!(args.ends_with(&["-l", "operator", "--", &id]));
        assert!(
            args.iter()
                .any(|s| s.contains("ProxyCommand=") && s.contains("__proxy"))
        );
    }
    Ok(())
}

#[test]
fn simultaneous_profile_saves_and_key_install_are_idempotent() -> Result<()> {
    let f = Fixture::new()?;
    let id = SecretKey::generate().public().to_string();
    let mut saves = Vec::new();
    for i in 0..8 {
        saves.push(
            f.command()
                .args([
                    "profile",
                    "save",
                    "--name",
                    &format!("work {i}"),
                    "--user",
                    "pi",
                    "--endpoint",
                    &id,
                ])
                .spawn()?,
        );
    }
    for mut save in saves {
        assert!(save.wait()?.success());
    }
    assert_eq!(
        f.json(&["profile", "list", "--json"])?
            .as_array()
            .unwrap()
            .len(),
        8
    );
    let key = f.dir().join("test_key");
    assert!(
        Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&key)
            .status()?
            .success()
    );
    let public = fs::read(key.with_extension("pub"))?;
    let mut installs = Vec::new();
    for _ in 0..3 {
        let mut child = f
            .command()
            .arg("__install-key")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        child.stdin.take().unwrap().write_all(&public)?;
        installs.push(child);
    }
    for mut job in installs {
        assert!(job.wait()?.success());
    }
    assert_eq!(fs::read(f.dir().join(".ssh/authorized_keys"))?, public);
    Ok(())
}
